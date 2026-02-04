//! # BitCrab Torrent
//!
//! A `.torrent` file parser for the BitTorrent protocol.
//!
//! This crate provides functionality to parse `.torrent` files and extract
//! metadata such as tracker URLs, file information, and piece hashes.

use bitcrab_bencode::*;
use sha1::{Digest, Sha1};
use std::{collections::HashMap, path::PathBuf};
use thiserror::Error;

#[derive(Error, Debug)]
pub enum TorrentError {
    #[error("Failed to read torrent file: {0}")]
    FileRead(#[from] std::io::Error),

    #[error("Failed to parse bencode: {0}")]
    BencodeParse(String),

    #[error("Invalid torrent structure: {0}")]
    InvalidStructure(String),

    #[error("Invalid UTF-8 encoding: {0}")]
    InvalidEncoding(#[from] std::string::FromUtf8Error),

    #[error("Missing required field: {0}")]
    MissingField(String),
}

/// Represents a parsed `.torrent` file.
///
/// A torrent file contains metadata about files to be distributed,
/// including piece hashes for verification and tracker information.
#[derive(Debug, Clone)]
pub struct TorrentFile {
    /// URL of the tracker server.
    pub announce: String,

    /// List of backup tracker URLs.
    pub announce_list: Vec<String>,

    /// Name of the file or directory.
    pub name: String,

    /// Number of bytes in each piece.
    pub piece_length: i64,

    /// SHA1 hashes of each piece (20 bytes each).
    pub pieces: Vec<[u8; 20]>,

    /// Total length in bytes (for single-file torrents).
    pub length: Option<i64>,

    /// List of files (for multi-file torrents).
    pub files: Option<Vec<FileInfo>>,

    /// SHA1 info hash of the torrent.
    pub info_hash: [u8; 20],
}

/// Represents a single file in a multi-file torrent.
#[derive(Debug, Clone)]
pub struct FileInfo {
    /// Length of the file in bytes.
    pub length: i64,

    /// Path components for the file (relative to torrent name).
    pub path: PathBuf,
}

impl TorrentFile {
    /// Parses a `.torrent` file from the given path.
    ///
    /// # Arguments
    /// * `file_path` - Path to the `.torrent` file
    ///
    /// # Returns
    /// * `Ok(TorrentFile)` - The parsed torrent metadata
    /// * `Err(TorrentError)` - Error if file reading, parsing, or validation fails
    ///
    /// # Example
    /// ```ignore
    /// use bitcrab_torrent::TorrentFile;
    /// use std::path::PathBuf;
    ///
    /// let torrent = TorrentFile::from_file(PathBuf::from("example.torrent")).unwrap();
    /// println!("Tracker: {}", torrent.announce);
    /// ```
    pub fn from_file(file_path: PathBuf) -> Result<Self, TorrentError> {
        // Step 1: Read raw bytes from the .torrent file
        // Torrent files are bencode-encoded binary data
        let file_bytes = std::fs::read(file_path)?;

        // Step 2: Parse the bencode data into a structured BencodeValue
        // Bencode is the encoding format used by BitTorrent
        let parsed_bencode = parse_bencode(&file_bytes).map_err(TorrentError::BencodeParse)?;

        // Step 3: Verify the top-level structure is a dictionary
        // All .torrent files must have a dictionary root
        let dict: &HashMap<String, BencodeValue> = match parsed_bencode.get_dict() {
            Some(d) => d,
            None => {
                return Err(TorrentError::InvalidStructure(
                    "Top-level bencode is not a dictionary".into(),
                ))
            }
        };

        // Step 4: Extract raw bytes of info dictionary for computing info_hash
        // The info_hash is SHA1(info_dict_bytes) and is used to identify the torrent
        let info_bytes = extract_info_bytes(&file_bytes).map_err(TorrentError::BencodeParse)?;

        // Step 5: Compute SHA1 hash of info dictionary bytes
        // This 20-byte hash uniquely identifies the torrent across the network
        let info_hash: [u8; 20] = {
            let mut hasher = Sha1::new();
            hasher.update(&info_bytes);
            hasher.finalize().into()
        };

        // Step 6: Extract tracker URLs (announce and announce-list)
        let (announce, announce_list): (String, Vec<String>) = {
            let mut trackers = Vec::new();

            // Try 'announce' first
            let primary = if let Some(announce_value) = dict.get("announce") {
                let announce_bytes = announce_value.get_string().ok_or_else(|| {
                    TorrentError::InvalidStructure("'announce' field is not a string".into())
                })?;
                let url = String::from_utf8(announce_bytes.to_vec())?;
                Some(url)
            } else {
                None
            };

            // Collect all trackers from announce-list
            if let Some(announce_list_value) = dict.get("announce-list") {
                if let Some(list) = announce_list_value.get_list() {
                    for tier in list {
                        if let Some(tier_list) = tier.get_list() {
                            for tracker in tier_list {
                                if let Some(tracker_bytes) = tracker.get_string() {
                                    if let Ok(url) = String::from_utf8(tracker_bytes.to_vec()) {
                                        trackers.push(url);
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // Use primary or first from list
            let announce = if let Some(url) = primary {
                url
            } else if let Some(first) = trackers.first() {
                first.clone()
            } else {
                return Err(TorrentError::MissingField(
                    "Missing both 'announce' and 'announce-list' fields".into(),
                ));
            };

            (announce, trackers)
        };

        // Step 7: Get the info dictionary containing file metadata
        let info_dict = dict
            .get("info")
            .ok_or_else(|| TorrentError::MissingField("No Info Dict Found".into()))?
            .get_dict()
            .ok_or_else(|| {
                TorrentError::InvalidStructure("Info key's value is not a dictionary".into())
            })?;

        // Step 8: Extract the torrent name
        // For single-file torrents: this is the filename
        // For multi-file torrents: this is the root directory name
        let name: String = {
            let name_bytes = info_dict
                .get("name")
                .ok_or_else(|| TorrentError::MissingField("Name field's value not found".into()))?
                .get_string()
                .ok_or_else(|| {
                    TorrentError::InvalidStructure("Name field's value is not a string".into())
                })?;
            String::from_utf8(name_bytes.to_vec())?
        };

        // Step 9: Extract piece length
        // This is the number of bytes in each piece (typically 256KB, 512KB, or 1MB)
        // All pieces except the last one have this exact size
        let piece_length = {
            info_dict
                .get("piece length")
                .ok_or_else(|| {
                    TorrentError::MissingField("Piece length key has no value data".into())
                })?
                .get_integer()
                .ok_or_else(|| {
                    TorrentError::InvalidStructure("Piece length value is not an integer".into())
                })?
        };

        // Step 10: Extract piece hashes
        // The "pieces" field is a concatenated string of 20-byte SHA1 hashes
        // Each hash corresponds to one piece of the file(s)
        // Used to verify data integrity after downloading each piece
        let pieces: Vec<[u8; 20]> = {
            let hash_bytes = info_dict
                .get("pieces")
                .ok_or_else(|| TorrentError::MissingField("Pieces key has no value data".into()))?
                .get_string()
                .ok_or_else(|| {
                    TorrentError::InvalidStructure("Pieces value is not a string".into())
                })?;

            // Validate that total length is a multiple of 20 bytes
            if hash_bytes.len() % 20 != 0 {
                return Err(TorrentError::InvalidStructure(
                    "Each piece hash should be of 20 bytes each".into(),
                ));
            }

            // Split the byte string into individual 20-byte hash arrays
            hash_bytes
                .chunks(20)
                .map(|chunk| {
                    let mut array = [0u8; 20];
                    array.copy_from_slice(chunk);
                    array
                })
                .collect()
        };

        // Step 11: Handle single-file vs multi-file torrents
        // Single-file torrent: has "length" field (total file size in bytes)
        // Multi-file torrent: has "files" field (list of file info dictionaries)
        if info_dict.get("length").is_some() {
            // Single-file torrent: extract the file length
            let length = info_dict
                .get("length")
                .unwrap()
                .get_integer()
                .ok_or_else(|| {
                    TorrentError::InvalidStructure("Length value is not an integer".into())
                })?;

            Ok(TorrentFile {
                announce,
                announce_list,
                name,
                piece_length,
                pieces,
                length: Some(length),
                files: None,
                info_hash,
            })
        } else {
            // Multi-file torrent: extract the list of files
            let list = info_dict
                .get("files")
                .ok_or_else(|| TorrentError::MissingField("Files key not found".into()))?
                .get_list()
                .ok_or_else(|| {
                    TorrentError::InvalidStructure("Files value is not a list".into())
                })?;

            // Parse each file entry in the files list
            let files: Vec<FileInfo> = list
                .iter()
                .map(|item| {
                    let file_dict = item.get_dict().ok_or_else(|| {
                        TorrentError::InvalidStructure("File entry is not a dictionary".into())
                    })?;

                    // Extract file length in bytes
                    let length = file_dict
                        .get("length")
                        .ok_or_else(|| TorrentError::MissingField("File missing length".into()))?
                        .get_integer()
                        .ok_or_else(|| {
                            TorrentError::InvalidStructure("File length is not an integer".into())
                        })?;

                    // Extract file path as a list of path components
                    // e.g., ["subdir", "file.txt"] -> "subdir/file.txt"
                    let path_list = file_dict
                        .get("path")
                        .ok_or_else(|| TorrentError::MissingField("File missing path".into()))?
                        .get_list()
                        .ok_or_else(|| {
                            TorrentError::InvalidStructure("File path is not a list".into())
                        })?;

                    // Join path components into a PathBuf
                    let path: PathBuf = path_list
                        .iter()
                        .map(|p| {
                            let bytes = p.get_string().ok_or_else(|| {
                                TorrentError::InvalidStructure(
                                    "Path component is not a string".into(),
                                )
                            })?;
                            String::from_utf8(bytes.to_vec()).map_err(TorrentError::InvalidEncoding)
                        })
                        .collect::<Result<Vec<String>, TorrentError>>()?
                        .iter()
                        .collect();

                    Ok(FileInfo { length, path })
                })
                .collect::<Result<Vec<FileInfo>, TorrentError>>()?;

            Ok(TorrentFile {
                announce,
                announce_list,
                name,
                piece_length,
                pieces,
                length: None,
                files: Some(files),
                info_hash,
            })
        }
    }

    pub fn total_size(&self) -> i64 {
        if let Some(i) = self.length {
            i
        } else {
            self.files
                .as_ref()
                .unwrap()
                .iter()
                .map(|file| file.length)
                .sum()
        }
    }
}

#[cfg(test)]
mod tests;
