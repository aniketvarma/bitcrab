//! # BitCrab Torrent
//!
//! A `.torrent` file parser for the BitTorrent protocol.
//!
//! This crate provides functionality to parse `.torrent` files and extract
//! metadata such as tracker URLs, file information, and piece hashes.

use bitcrab_bencode::*;
use sha1::digest::typenum::{array, Length};
use std::{collections::HashMap, path::PathBuf};

/// Represents a parsed `.torrent` file.
///
/// A torrent file contains metadata about files to be distributed,
/// including piece hashes for verification and tracker information.
#[derive(Debug, Clone)]
pub struct TorrentFile {
    /// URL of the tracker server.
    pub announce: String,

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
    /// * `Err(String)` - An error message if parsing fails
    ///
    /// # Example
    /// ```ignore
    /// use bitcrab_torrent::TorrentFile;
    /// use std::path::PathBuf;
    ///
    /// let torrent = TorrentFile::from_file(PathBuf::from("example.torrent")).unwrap();
    /// println!("Tracker: {}", torrent.announce);
    /// ```
    pub fn from_file(file_path: PathBuf) -> Result<Self, String> {
        let file_bytes =
            std::fs::read(file_path).map_err(|e| format!("Failed to read file: {}", e))?;

        let parsed_bencode = parse_bencode(&file_bytes)?;

        let dict: &HashMap<String, BencodeValue> = match parsed_bencode.get_dict() {
            Some(d) => d,
            None => return Err("Top-level bencode is not a dictionary".to_string()),
        };

        let announce: String = {
            let announce_bytes = dict
                .get("announce")
                .ok_or("Missing 'announce' field")?
                .get_string()
                .ok_or("Missing 'announce' string field")?;

            String::from_utf8(announce_bytes.to_vec()).map_err(|e| {
                format!(
                    "Invalid tracker url string bytes for utf-8 encoding : {}",
                    e
                )
            })?
        };

        let info_dict = dict
            .get("info")
            .ok_or("No Info Dict Found")?
            .get_dict()
            .ok_or("Info key's value is not a dictionary")?;

        let name: String = {
            let name_bytes = info_dict
                .get("name")
                .ok_or("Name filed's value not found ")?
                .get_string()
                .ok_or("Name field's value is not a string")?;
            String::from_utf8(name_bytes.to_vec())
                .map_err(|e| format!("Invalid name string bytes for utf-8 encoding : {}", e))?
        };

        let piece_length = {
            info_dict
                .get("piece length")
                .ok_or("Piece length key has no value data")?
                .get_integer()
                .ok_or("Piece length value is not an integer")?
        };

        let pieces: Vec<[u8; 20]> = {
            let hash_bytes = info_dict
                .get("pieces")
                .ok_or("Pieces key has no value data")?
                .get_string()
                .ok_or("Pieces value is not a string")?;
            if hash_bytes.len() % 20 != 0 {
                return Err("Each piece hash should be of 20 bytes each".to_string());
            }

            hash_bytes
                .chunks(20)
                .map(|chunk| {
                    let mut array = [0u8; 20];
                    array.copy_from_slice(chunk);
                    array
                })
                .collect()
        };

        if info_dict.get("length").is_some() {
            let length = info_dict
                .get("length")
                .unwrap()
                .get_integer()
                .ok_or("Length value is not an integer")?;

            Ok(TorrentFile {
                announce,
                name,
                piece_length,
                pieces,
                length: Some(length),
                files: None,
            })
        } else {
            let list = info_dict
                .get("files")
                .ok_or("Files key not found")?
                .get_list()
                .ok_or("Files value is not a list")?;

            let files: Vec<FileInfo> = list
                .iter()
                .map(|item| {
                    let file_dict = item.get_dict().ok_or("File entry is not a dictionary")?;

                    let length = file_dict
                        .get("length")
                        .ok_or("File missing length")?
                        .get_integer()
                        .ok_or("File length is not an integer")?;

                    let path_list = file_dict
                        .get("path")
                        .ok_or("File missing path")?
                        .get_list()
                        .ok_or("File path is not a list")?;

                    let path: PathBuf = path_list
                        .iter()
                        .map(|p| {
                            let bytes = p.get_string().ok_or("Path component is not a string")?;
                            String::from_utf8(bytes.to_vec())
                                .map_err(|e| format!("Invalid path encoding: {}", e))
                        })
                        .collect::<Result<Vec<String>, String>>()?
                        .iter()
                        .collect();

                    Ok(FileInfo { length, path })
                })
                .collect::<Result<Vec<FileInfo>, String>>()?;

            Ok(TorrentFile {
                announce,
                name,
                piece_length,
                pieces,
                length: None,
                files: Some(files),
            })
        }
    }
}
