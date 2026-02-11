use bitcrab_torrent::FileInfo;
use std::collections::HashMap;
use std::path::PathBuf;
use thiserror::Error;
use tokio::sync::{mpsc, oneshot};
use tracing::{debug, error, info, warn};

#[derive(Error, Debug)]

/// Represents errors that can occur in the DownloadManager.
///  such as file creation failures or missing pieces during the file writing process.
pub enum ManagerError {
    #[error("Failed to create file: {0}")]
    FileCreate(#[from] std::io::Error),

    #[error("Missing piece {0}")]
    MissingPiece(u32),
}

pub const BLOCK_SIZE: u32 = 16 * 1024;

#[cfg(test)]
mod tests;

#[derive(Debug, Clone)]

/// Represents a bitfield, which is a compact way to track which pieces of a torrent have been downloaded.
/// Each bit in the bitfield corresponds to a piece, where a value of 1 indicates that the piece is available and 0 indicates that it is not.
/// The `has_piece` method allows checking if a specific piece is available by calculating the corresponding byte and bit positions in the underlying vector of bytes.
pub struct Bitfield(pub Vec<u8>);

impl Bitfield {
    pub fn has_piece(&self, index: usize) -> bool {
        let byte_index = index / 8;
        let bit_index_in_byte = 7 - (index % 8);

        if byte_index < self.0.len() {
            (self.0[byte_index] >> bit_index_in_byte) & 1 != 0
        } else {
            false
        }
    }
}

#[derive(Debug)]
/// Represents a job for downloading a specific piece of a torrent.
pub struct PieceJob {
    /// The index of the piece to be downloaded.
    pub piece_index: u32,
    /// The length of the piece in bytes.
    pub piece_length: u32,
}

#[derive(Debug)]

/// Represents messages that can be sent from peers to the DownloadManager, including requests for piece jobs and submissions of completed pieces.
pub enum PeerToManagerMsg {
    RequestJob {
        bitfield: Bitfield,
        reply_channel: oneshot::Sender<Option<PieceJob>>,
    },

    SubmitPiece {
        piece_index: u32,
        data: Vec<u8>,
        reply_channel: oneshot::Sender<bool>,
    },
}
/// The DownloadManager is responsible for managing the state of the torrent download, including tracking pending and in-progress pieces, verifying completed pieces, and writing the final file to disk once all pieces have been downloaded.
/// It maintains a list of pending pieces that need to be downloaded, a map of in-progress pieces with their start times for timeout handling, and a map of completed pieces with their data.
/// The manager also handles incoming messages from peers, assigning piece jobs based on the peer's bitfield and verifying submitted pieces against their expected hashes before saving them. Once all pieces are downloaded, it writes the complete file to disk, handling both single-file and multi-file torrents.
pub struct DownloadManager {
    /// Piece indices waiting to be downloaded.
    pending_pieces: Vec<u32>,
    /// Pieces currently being downloaded, mapped to when they started.
    in_progress: HashMap<u32, std::time::Instant>,
    /// Number of pieces downloaded so far.
    completed: u32,
    /// Downloaded piece data, keyed by piece index.
    pieces: HashMap<u32, Vec<u8>>,
    /// Total number of pieces in the torrent.
    total_pieces: u32,
    /// Size of each piece in bytes.
    piece_length: u32,
    /// Total file size in bytes.
    total_size: u64,
    /// Expected SHA-1 hash for each piece, used for verification.
    piece_hashes: Vec<[u8; 20]>,
    /// Channel to receive messages from peers.
    rx: mpsc::Receiver<PeerToManagerMsg>,
    /// Where to write the downloaded file(s).
    output_path: PathBuf,
    /// File layout info for multi-file torrents.
    file_info: Option<Vec<FileInfo>>,
    /// Whether the final file write succeeded.
    file_write_success: bool,
}

impl DownloadManager {
    /// Creates a new DownloadManager and returns it along with a sender for peers to communicate.
    pub fn new(
        total_pieces: u32,
        piece_length: u32,
        total_size: u64,
        piece_hashes: Vec<[u8; 20]>,
        output_path: PathBuf,
        file_info: Option<Vec<FileInfo>>,
    ) -> (Self, mpsc::Sender<PeerToManagerMsg>) {
        // All pieces start as pending.
        let pending_pieces: Vec<u32> = (0..total_pieces).collect();
        // Create a channel for peers to send messages to the manager.
        let (tx, rx) = mpsc::channel(100);

        let manager = DownloadManager {
            pending_pieces,
            in_progress: HashMap::new(),
            completed: 0,
            total_pieces,
            piece_length,
            total_size,
            piece_hashes,
            rx,
            pieces: HashMap::new(),
            output_path,
            file_info,
            file_write_success: false,
        };

        // Return the manager and the sender so peers can talk to it.
        (manager, tx)
    }

    /// Main event loop. Listens for peer messages and periodically reassigns
    /// pieces from peers that are taking too long. Exits when all pieces are
    /// downloaded or all peers disconnect.
    pub async fn run(&mut self) {
        // Every 10s, check for pieces that peers took but never finished.
        let mut requeue_interval = tokio::time::interval(std::time::Duration::from_secs(10));

        loop {
            // Race two futures: recv() listening for peer messages, and tick() firing every 10s.
            // Whichever completes first runs its branch; the other is dropped and recreated next loop.
            tokio::select! {
                Some(msg) = self.rx.recv() => {
                    match msg {
                        // Peer is asking for a piece to download.
                        PeerToManagerMsg::RequestJob { bitfield, reply_channel } => {
                            let job = if self.is_complete() {
                                None
                            } else {
                                self.assign_piece(&bitfield)
                            };
                            let _ = reply_channel.send(job);
                        }

                        // Peer finished downloading a piece, verify and store it.
                        PeerToManagerMsg::SubmitPiece { piece_index, data, reply_channel } => {
                            let is_valid = self.verify_and_save_piece(piece_index, data);
                            let _ = reply_channel.send(is_valid);

                            // If that was the last piece, write to disk and we're done.
                            if self.is_complete() {
                                info!("All pieces downloaded");
                                info!("Writing file to disk");
                                match self.write_to_file(&self.output_path) {
                                    Ok(_) => {
                                        self.file_write_success = true;
                                        info!(path = %self.output_path.display(), "File saved");
                                    }
                                    Err(e) => {
                                        self.file_write_success = false;
                                        error!(error = %e, "Failed to write file");
                                    }
                                }
                                break;
                            }
                        }
                    }
                }

                // Reclaim pieces stuck in progress for too long (dead/slow peers).
                _ = requeue_interval.tick() => {
                    self.requeue_stale_pieces(30);
                }

                // All peer senders dropped, no one left to talk to.
                else => {
                    break;
                }
            }
        }
    }

    /// Find a pending piece that the peer has, then transition it from pending to in_progress.
    fn assign_piece(&mut self, bitfield: &Bitfield) -> Option<PieceJob> {
        // Find the first pending piece that this peer has.
        let piece_index = self
            .pending_pieces
            .iter()
            .find(|&&idx| bitfield.has_piece(idx as usize))
            .copied()?;

        // Remove this piece from pending.
        self.pending_pieces.retain(|&x| x != piece_index);
        // Mark it as in progress with a timestamp.
        self.in_progress
            .insert(piece_index, std::time::Instant::now());

        // Calculate the actual piece size (last piece might be smaller).
        let piece_length = if piece_index == self.total_pieces - 1 {
            let last_piece_size = self.total_size - (piece_index as u64 * self.piece_length as u64);
            last_piece_size as u32
        } else {
            self.piece_length
        };

        // Return the job for the peer to download.
        Some(PieceJob {
            piece_index,
            piece_length,
        })
    }


    
    /// Verify a piece against its hash and store it if valid. Returns whether it was accepted.
    fn verify_and_save_piece(&mut self, piece_index: u32, data: Vec<u8>) -> bool {
        // If we already have this piece, nothing to do.
        if self.pieces.contains_key(&piece_index) {
            return true;
        }

        // Check the piece index is valid.
        if piece_index as usize >= self.piece_hashes.len() {
            warn!(
                piece_index,
                max = self.piece_hashes.len() - 1, // highest valid piece index
                "Invalid piece index"
            );
            return false;
        }

        // Calculate what this piece's size should be.
        let expected_length = if piece_index == self.total_pieces - 1 {
            let last_piece_size = self.total_size - (piece_index as u64 * self.piece_length as u64);
            last_piece_size as usize
        } else {
            self.piece_length as usize
        };

        // Check the data size matches what we expect.
        if data.len() != expected_length {
            warn!(
                piece_index,
                got = data.len(),
                expected = expected_length, // what we expected to receive
                "Piece has wrong length"
            );
            // Piece failed size check, give it back to pending.
            self.in_progress.remove(&piece_index);
            self.pending_pieces.push(piece_index);
            return false;
        }

        // Compute SHA-1 hash of the data.
        use sha1::{Digest, Sha1};
        let mut hasher = Sha1::new();
        hasher.update(&data);
        let hash: [u8; 20] = hasher.finalize().into();

        let expected_hash = &self.piece_hashes[piece_index as usize];

        // Check if the hash matches. If yes, store it. If no, requeue it.
        if &hash == expected_hash {
            // Hash is good, piece is valid.
            self.in_progress.remove(&piece_index);
            self.completed += 1;

            self.pieces.insert(piece_index, data);

            info!(
                piece_index,
                completed = self.completed,
                total = self.total_pieces,
                "Piece verified"
            );

            true
        } else {
            // Hash mismatch, data is corrupted. Put it back in pending.
            self.in_progress.remove(&piece_index);
            self.pending_pieces.push(piece_index);

            warn!(piece_index, "Piece failed verification");

            false
        }
    }

    /// Write all downloaded pieces to disk. Single file or multiple files depending on torrent type.
    pub fn write_to_file(&self, file_path: &std::path::Path) -> Result<(), ManagerError> {
        use std::io::Write;

        // Multi-file torrent: delegate to write_multifile.
        if let Some(files) = &self.file_info {
            self.write_multifile(file_path, files)?;
        } else {
            // Single file: write all pieces sequentially.
            use std::fs::File;
            let mut file = File::create(file_path)?;

            for i in 0..self.total_pieces {
                if let Some(piece_data) = self.pieces.get(&i) {
                    file.write_all(piece_data)?;
                } else {
                    return Err(ManagerError::MissingPiece(i));
                }
            }

            file.flush()?;
        }

        Ok(())
    }

    /// Write multiple files. Concatenate all pieces, then split into individual files.
    fn write_multifile(
        &self,
        base_dir: &std::path::Path,
        files: &[FileInfo],
    ) -> Result<(), ManagerError> {
        use std::fs;
        use std::fs::File;
        use std::io::Write;

        fs::create_dir_all(base_dir)?;

        // Combine all pieces into one big buffer.
        let mut all_data = Vec::new();
        for i in 0..self.total_pieces {
            if let Some(piece_data) = self.pieces.get(&i) {
                all_data.extend_from_slice(piece_data);
            } else {
                return Err(ManagerError::MissingPiece(i));
            }
        }

        // Split the data according to file layout.
        let mut offset = 0usize;
        for file_info in files {
            let file_path = base_dir.join(&file_info.path);

            // Create parent directories if needed.
            if let Some(parent) = file_path.parent() {
                fs::create_dir_all(parent)?;
            }

            let file_len = file_info.length as usize;
            let end = offset + file_len;

            // Sanity check: make sure we have enough data.
            if end > all_data.len() {
                return Err(ManagerError::FileCreate(std::io::Error::new(
                    std::io::ErrorKind::UnexpectedEof,
                    format!(
                        "Insufficient data for file {:?}: need {} bytes but only {} available",
                        file_path,
                        file_len,
                        all_data.len() - offset
                    ),
                )));
            }

            // Write this file's chunk.
            let mut file = File::create(&file_path)?;
            file.write_all(&all_data[offset..end])?;
            file.flush()?;

            offset = end;
        }

        Ok(())
    }

    pub fn is_complete(&self) -> bool {
        self.completed == self.total_pieces
    }

    pub fn file_written_successfully(&self) -> bool {
        self.file_write_success
    }

    /// Find pieces that have been in progress for too long and move them back to pending.
    pub fn requeue_stale_pieces(&mut self, timeout_secs: u64) {
        let now = std::time::Instant::now();
        let timeout = std::time::Duration::from_secs(timeout_secs);

        // Collect piece indices that took too long.
        let stale: Vec<u32> = self
            .in_progress
            .iter()
            .filter(|(_, &start_time)| now.duration_since(start_time) > timeout)
            .map(|(&idx, _)| idx)
            .collect();

        // Move them back to pending so another peer can try.
        for piece_index in stale {
            self.in_progress.remove(&piece_index);
            self.pending_pieces.push(piece_index);
            debug!(piece_index, "Piece timed out, requeuing");
        }
    }
}
