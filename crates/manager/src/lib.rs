//! # Download Manager
//!
//! Coordinates piece distribution across multiple peer workers.
//! Handles piece assignment, verification, timeout, and file writing.

use bitcrab_torrent::FileInfo;
use std::collections::HashMap;
use thiserror::Error;
use tokio::sync::{mpsc, oneshot};

/// Errors that can occur during download management
#[derive(Error, Debug)]
pub enum ManagerError {
    #[error("Failed to create file: {0}")]
    FileCreate(#[from] std::io::Error),

    #[error("Missing piece {0}")]
    MissingPiece(u32),
}

/// Standard block size for piece requests (16 KB)
pub const BLOCK_SIZE: u32 = 16 * 1024; // 16 KB

#[cfg(test)]
mod tests;

/// Represents which pieces a peer has available.
///
/// Uses a compact bit representation where each bit indicates
/// whether the peer has the piece at that index.
#[derive(Debug, Clone)]
pub struct Bitfield(pub Vec<u8>);

impl Bitfield {
    /// Checks if the peer has the specified piece.
    ///
    /// # Arguments
    /// * `index` - Piece index to check
    ///
    /// # Returns
    /// `true` if peer has the piece, `false` otherwise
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

/// Represents a piece download assignment for a peer.
#[derive(Debug)]
pub struct PieceJob {
    /// Index of the piece to download
    pub piece_index: u32,
    /// Length of this piece in bytes (last piece may be smaller)
    pub piece_length: u32,
}

/// Messages sent from peer workers to the download manager.
#[derive(Debug)]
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

/// Manages piece distribution across peer workers.
///
/// Coordinates downloading by:
/// - Assigning pieces to available peers based on their bitfield
/// - Tracking in-progress pieces with timestamps for timeout detection
/// - Verifying downloaded pieces against SHA1 hashes
/// - Requeuing failed or stale pieces
/// - Writing completed pieces to disk
pub struct DownloadManager {
    /// Pieces waiting to be downloaded
    pending_pieces: Vec<u32>,
    /// Pieces currently being downloaded (track timestamp for timeout)
    in_progress: HashMap<u32, std::time::Instant>,
    /// Completed pieces count
    completed: u32,
    /// Storage for downloaded pieces
    pieces: HashMap<u32, Vec<u8>>,
    /// Total number of pieces
    total_pieces: u32,
    /// Standard piece length (from torrent metadata)
    piece_length: u32,
    /// Total file size (to calculate last piece length)
    total_size: u64,
    /// Piece hashes for verification
    piece_hashes: Vec<[u8; 20]>,
    /// Channel to receive messages from peers
    rx: mpsc::Receiver<PeerToManagerMsg>,
    /// Output file name (or directory name for multi-file)
    output_file_name: String,
    /// File list for multi-file torrents (None for single-file)
    file_info: Option<Vec<FileInfo>>,
    /// Track if file was successfully written
    file_write_success: bool,
}

impl DownloadManager {
    pub fn new(
        total_pieces: u32,
        piece_length: u32,
        total_size: u64,
        piece_hashes: Vec<[u8; 20]>,
        output_file_name: String,
        file_info: Option<Vec<FileInfo>>,
    ) -> (Self, mpsc::Sender<PeerToManagerMsg>) {
        let pending_pieces: Vec<u32> = (0..total_pieces).collect();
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
            output_file_name,
            file_info,
            file_write_success: false,
        };

        (manager, tx)
    }

    /// Main event loop for download management.
    ///
    /// # Workflow
    /// 1. Listen for peer messages (job requests, piece submissions)
    /// 2. Assign pieces to peers based on their bitfield
    /// 3. Verify and save completed pieces (with bounds and length validation)
    /// 4. Check every 10 seconds for stale pieces (timeout)
    /// 5. Write file(s) to disk when complete and exit loop
    /// 6. Return None for job requests after completion to signal peer exit
    ///
    /// # Timeout Strategy
    /// tokio::select! checks:
    /// - Incoming messages from peers
    /// - 10-second interval timer for requeue checks (30s timeout per piece)
    /// - Exits when download completes and file written
    pub async fn run(&mut self) {
        let mut requeue_interval = tokio::time::interval(std::time::Duration::from_secs(10));

        loop {
            tokio::select! {
                Some(msg) = self.rx.recv() => {
                    match msg {
                        PeerToManagerMsg::RequestJob { bitfield, reply_channel } => {
                            // If download is complete, return None to signal workers to exit
                            let job = if self.is_complete() {
                                None
                            } else {
                                self.assign_piece(&bitfield)
                            };
                            let _ = reply_channel.send(job);
                        }

                        PeerToManagerMsg::SubmitPiece { piece_index, data, reply_channel } => {
                            let is_valid = self.verify_and_save_piece(piece_index, data);
                            let _ = reply_channel.send(is_valid);

                            // Exit loop when download completes
                            if self.is_complete() {
                                println!("\n✓ All pieces downloaded!");
                                println!("Writing file to disk...");
                                match self.write_to_file(std::path::Path::new(&self.output_file_name)) {
                                    Ok(_) => {
                                        self.file_write_success = true;
                                        println!("✓ File saved: {}", self.output_file_name);
                                    }
                                    Err(e) => {
                                        self.file_write_success = false;
                                        eprintln!("❌ CRITICAL: Failed to write file: {}", e);
                                        eprintln!("❌ Download completed but file could not be saved!");
                                    }
                                }
                                break;
                            }
                        }
                    }
                }

                _ = requeue_interval.tick() => {
                    // Requeue stale pieces every 10 seconds
                    if !self.is_complete() {
                        self.requeue_stale_pieces(30);
                    }
                }

                else => {
                    // All channels closed, exit
                    break;
                }
            }
        }
    }

    /// Assigns a piece to a peer based on availability.
    ///
    /// # Selection Algorithm
    /// 1. Find first pending piece that peer has (from bitfield)
    /// 2. Remove from pending queue
    /// 3. Add to in-progress with current timestamp
    /// 4. Calculate piece length (last piece may be smaller)
    ///
    /// # Returns
    /// Some(PieceJob) if assignment successful, None if no suitable piece
    fn assign_piece(&mut self, bitfield: &Bitfield) -> Option<PieceJob> {
        // Find first pending piece that peer has
        let piece_index = self
            .pending_pieces
            .iter()
            .find(|&&idx| bitfield.has_piece(idx as usize))
            .copied()?;

        // Remove from pending and mark as in-progress with timestamp
        self.pending_pieces.retain(|&x| x != piece_index);
        self.in_progress
            .insert(piece_index, std::time::Instant::now());

        // Calculate piece length (last piece might be smaller)
        let piece_length = if piece_index == self.total_pieces - 1 {
            // Last piece: total_size - (all previous pieces)
            let last_piece_size = self.total_size - (piece_index as u64 * self.piece_length as u64);
            last_piece_size as u32
        } else {
            self.piece_length
        };

        Some(PieceJob {
            piece_index,
            piece_length,
        })
    }

    /// Verifies piece integrity and stores if valid.
    ///
    /// # Verification Process
    /// 1. Check if piece already completed (prevent duplicates)
    /// 2. Validate piece index is within bounds (security check)
    /// 3. Validate data length matches expected piece length
    /// 4. Calculate SHA1 hash of downloaded data
    /// 5. Compare with expected hash from .torrent
    /// 6. If match: save piece and increment counter
    /// 7. If mismatch: requeue piece for retry
    ///
    /// # Returns
    /// true if piece is valid, false otherwise
    fn verify_and_save_piece(&mut self, piece_index: u32, data: Vec<u8>) -> bool {
        // Skip if already completed (prevent duplicate counting)
        if self.pieces.contains_key(&piece_index) {
            return true;
        }

        // Validate piece index is within bounds
        if piece_index as usize >= self.piece_hashes.len() {
            eprintln!(
                "Invalid piece index: {} (max: {})",
                piece_index,
                self.piece_hashes.len() - 1
            );
            return false;
        }

        // Calculate expected piece length for validation
        let expected_length = if piece_index == self.total_pieces - 1 {
            // Last piece may be smaller
            let last_piece_size = self.total_size - (piece_index as u64 * self.piece_length as u64);
            last_piece_size as usize
        } else {
            self.piece_length as usize
        };

        // Validate data length matches expected
        if data.len() != expected_length {
            eprintln!(
                "Piece {} has wrong length: got {}, expected {}",
                piece_index,
                data.len(),
                expected_length
            );
            self.in_progress.remove(&piece_index);
            self.pending_pieces.push(piece_index);
            return false;
        }

        // Calculate hash of downloaded data
        use sha1::{Digest, Sha1};
        let mut hasher = Sha1::new();
        hasher.update(&data);
        let hash: [u8; 20] = hasher.finalize().into();

        // Compare with expected hash
        let expected_hash = &self.piece_hashes[piece_index as usize];

        if &hash == expected_hash {
            // Hash matches - piece is valid
            self.in_progress.remove(&piece_index);
            self.completed += 1;

            // Save piece data
            self.pieces.insert(piece_index, data);

            println!(
                "Piece {} verified! ({}/{})",
                piece_index, self.completed, self.total_pieces
            );

            true
        } else {
            // Hash mismatch - put piece back in queue
            self.in_progress.remove(&piece_index);
            self.pending_pieces.push(piece_index);

            eprintln!("Piece {} failed verification", piece_index);

            false
        }
    }

    /// Assembles downloaded pieces into complete file or multi-file structure.
    ///
    /// # Process
    /// Single-file: Write all pieces sequentially to one file
    /// Multi-file: Split pieces across files based on byte offsets, create directory structure
    ///
    /// Pieces are stored as HashMap during download,
    /// then written in correct order to produce final file(s).
    pub fn write_to_file(&self, file_path: &std::path::Path) -> Result<(), ManagerError> {
        use std::io::Write;

        // Check if this is a multi-file torrent
        if let Some(files) = &self.file_info {
            // Multi-file torrent: create directory and split pieces
            self.write_multifile(file_path, files)?;
        } else {
            // Single-file torrent: write all pieces to one file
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

    /// Writes multi-file torrent by splitting pieces across multiple files.
    fn write_multifile(
        &self,
        base_dir: &std::path::Path,
        files: &[FileInfo],
    ) -> Result<(), ManagerError> {
        use std::fs;
        use std::fs::File;
        use std::io::Write;

        // Create base directory
        fs::create_dir_all(base_dir)?;

        // Collect all piece data into one buffer
        let mut all_data = Vec::new();
        for i in 0..self.total_pieces {
            if let Some(piece_data) = self.pieces.get(&i) {
                all_data.extend_from_slice(piece_data);
            } else {
                return Err(ManagerError::MissingPiece(i));
            }
        }

        // Split data across files
        let mut offset = 0usize;
        for file_info in files {
            let file_path = base_dir.join(&file_info.path);

            // Create parent directories if needed
            if let Some(parent) = file_path.parent() {
                fs::create_dir_all(parent)?;
            }

            // Write this file's portion of data
            let file_len = file_info.length as usize;
            let end = offset + file_len;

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

            let mut file = File::create(&file_path)?;
            file.write_all(&all_data[offset..end])?;
            file.flush()?;

            offset = end;
        }

        Ok(())
    }

    /// Check if download is complete
    pub fn is_complete(&self) -> bool {
        self.completed == self.total_pieces
    }

    /// Check if file was successfully written to disk
    pub fn file_written_successfully(&self) -> bool {
        self.file_write_success
    }

    /// Requeue pieces that have been in progress too long (timeout)
    pub fn requeue_stale_pieces(&mut self, timeout_secs: u64) {
        let now = std::time::Instant::now();
        let timeout = std::time::Duration::from_secs(timeout_secs);

        let stale: Vec<u32> = self
            .in_progress
            .iter()
            .filter(|(_, &start_time)| now.duration_since(start_time) > timeout)
            .map(|(&idx, _)| idx)
            .collect();

        for piece_index in stale {
            self.in_progress.remove(&piece_index);
            self.pending_pieces.push(piece_index);
            eprintln!("Piece {} timed out, requeuing", piece_index);
        }
    }
}
