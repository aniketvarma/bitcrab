use std::collections::HashMap;
use tokio::sync::{mpsc, oneshot};
use thiserror::Error;

#[derive(Error, Debug)]
pub enum ManagerError {
    #[error("Failed to create file: {0}")]
    FileCreate(#[from] std::io::Error),
    
    #[error("Missing piece {0}")]
    MissingPiece(u32),
}

pub const BLOCK_SIZE: u32 = 16 * 1024; // 16 KB

#[cfg(test)]
mod tests;

#[derive(Debug, Clone)]
pub struct Bitfield(pub Vec<u8>);

impl Bitfield {
    /// Checks if the peer has the specified piece.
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
pub struct PieceJob {
    pub piece_index: u32,
    pub piece_length: u32,
}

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

/// Manages piece distribution across peer workers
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
}

impl DownloadManager {
    pub fn new(
        total_pieces: u32,
        piece_length: u32,
        total_size: u64,
        piece_hashes: Vec<[u8; 20]>,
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
        };
        
        (manager, tx)
    }

    pub async fn run(&mut self) {
        let mut requeue_interval = tokio::time::interval(std::time::Duration::from_secs(10));
        
        loop {
            tokio::select! {
                Some(msg) = self.rx.recv() => {
                    match msg {
                        PeerToManagerMsg::RequestJob { bitfield, reply_channel } => {
                            let job = self.assign_piece(&bitfield);
                            let _ = reply_channel.send(job);
                        }
                        
                        PeerToManagerMsg::SubmitPiece { piece_index, data, reply_channel } => {
                            let is_valid = self.verify_and_save_piece(piece_index, data);
                            let _ = reply_channel.send(is_valid);
                            
                            // Check if complete - but keep running for cleanup
                            if self.is_complete() {
                                println!("\n✓ All pieces downloaded!");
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
    
    /// Find a piece the peer can download
    fn assign_piece(&mut self, bitfield: &Bitfield) -> Option<PieceJob> {
        // Find first pending piece that peer has
        let piece_index = self.pending_pieces
            .iter()
            .find(|&&idx| bitfield.has_piece(idx as usize))
            .copied()?;
        
        // Remove from pending and mark as in-progress with timestamp
        self.pending_pieces.retain(|&x| x != piece_index);
        self.in_progress.insert(piece_index, std::time::Instant::now());
        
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
    
    /// Verify piece hash and save it
    fn verify_and_save_piece(&mut self, piece_index: u32, data: Vec<u8>) -> bool {
        // Calculate hash of downloaded data
        use sha1::{Sha1, Digest};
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
            
            println!("Piece {} verified! ({}/{})", piece_index, self.completed, self.total_pieces);
            
            true
        } else {
            // Hash mismatch - put piece back in queue
            self.in_progress.remove(&piece_index);
            self.pending_pieces.push(piece_index);
            
            eprintln!("Piece {} failed verification", piece_index);
            
            false
        }
    }
    
    /// Write all downloaded pieces to file
    pub fn write_to_file(&self, file_path: &std::path::Path) -> Result<(), String> {
        use std::fs::File;
        use std::io::Write;
        
        let mut file = File::create(file_path)
            .map_err(|e| format!("Failed to create file: {}", e))?;
        
        // Write pieces in order
        for i in 0..self.total_pieces {
            if let Some(piece_data) = self.pieces.get(&i) {
                file.write_all(piece_data)
                    .map_err(|e| format!("Failed to write piece {}: {}", i, e))?;
            } else {
                return Err(format!("Missing piece {}", i));
            }
        }
        
        file.flush()
            .map_err(|e| format!("Failed to flush file: {}", e))?;
        
        Ok(())
    }
    
    /// Check if download is complete
    pub fn is_complete(&self) -> bool {
        self.completed == self.total_pieces
    }
    
    /// Requeue pieces that have been in progress too long (timeout)
    pub fn requeue_stale_pieces(&mut self, timeout_secs: u64) {
        let now = std::time::Instant::now();
        let timeout = std::time::Duration::from_secs(timeout_secs);
        
        let stale: Vec<u32> = self.in_progress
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
