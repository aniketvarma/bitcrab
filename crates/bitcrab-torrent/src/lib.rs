use bitcrab_bencode::*;
use sha1::{Digest, Sha1};
use std::{collections::HashMap, path::PathBuf};
use thiserror::Error;

#[derive(Error, Debug)]
/// Custom Error types for torrent file operations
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

/// Represents the parsed contents of a .torrent file, including metadata and piece information.
#[derive(Debug, Clone)]
pub struct TorrentFile {
    /// The primary announce URL for the torrent, used to contact the tracker.
    pub announce: String,

    /// An optional list of additional announce URLs, which may be used as fallbacks if the primary tracker is unavailable.
    pub announce_list: Vec<String>,

    /// The name of the file or directory being shared, as specified in the torrent's info dictionary.
    pub name: String,

    /// The length of each piece in bytes
    pub piece_length: i64,

    /// A vector of 20-byte SHA-1 hashes, each representing the hash of a piece of the file(s) being shared.
    pub pieces: Vec<[u8; 20]>,

    /// For single-file torrents, this field contains the length of the file. For multi-file torrents, this field is None and the lengths are specified in the `files` vector.
    pub length: Option<i64>,

    /// For multi-file torrents, this vector contains information about each file, including its length and path. For single-file torrents, this field is None.
    pub files: Option<Vec<FileInfo>>,

    /// The 20-byte SHA-1 hash of the torrent's info dictionary, used to uniquely identify the torrent and verify piece integrity.
    pub info_hash: [u8; 20],
}

#[derive(Debug, Clone)]

/// This struct contains information of a single file which belongs to a multi file torrent
pub struct FileInfo {
    /// length of the file in bytes
    pub length: i64,

    /// path of the file
    pub path: PathBuf,
}

impl TorrentFile {
    /// Parses a bencode format torrent file from the given path and constructs a TorrentFile struct containing the torrent's metadata and piece information.
    pub fn from_file(file_path: PathBuf) -> Result<Self, TorrentError> {
        // Read the entire torrent file/directory into memory as bytes
        let file_bytes = std::fs::read(file_path)?;

        // parse the file bytes into a bencode type(dict in this case) and handle any parsing errors
        let parsed_bencode =
            parse_bencode(&file_bytes).map_err(|e| TorrentError::BencodeParse(format!("{}", e)))?;

        // we get the top-level dictionary from the parsed bencode, if it's not a dictionary we return an error since it's an invalid torrent structure
        let dict: &HashMap<String, BencodeValue> = match parsed_bencode.get_dict() {
            Some(d) => d,
            None => {
                return Err(TorrentError::InvalidStructure(
                    "Top-level bencode is not a dictionary".into(),
                ))
            }
        };

        // Extract the raw bytes of the info dictionary for hashing
        let info_bytes = extract_info_bytes(&file_bytes)
            .map_err(|e| TorrentError::BencodeParse(e.to_string()))?;

        //converting info info dict bytes into a fixed size sha-1 hash array of 20 bytes
        let info_hash: [u8; 20] = {
            let mut hasher = Sha1::new();
            hasher.update(&info_bytes);
            hasher.finalize().into()
        };

        let (announce, announce_list): (String, Vec<String>) = {
            // The primary announce URL is determined by the presence of the "announce" field.
            //If it exists, we use its value as the primary tracker URL.
            // If it doesn't exist, we look for the "announce-list" field and use the first URL from the list as the primary tracker.
            //If neither field is present, we return an error indicating that both fields are missing.

            let mut trackers = Vec::new();

            let primary = if let Some(announce_value) = dict.get("announce") {
                let announce_bytes = announce_value.get_string().ok_or_else(|| {
                    TorrentError::InvalidStructure("'announce' field is not a string".into())
                })?;
                let url = String::from_utf8(announce_bytes.to_vec())?;
                Some(url)
            } else {
                None
            };

            if let Some(announce_list_value) = dict.get("announce-list") {
                if let Some(list) = announce_list_value.get_list() {
                    trackers.extend(
                        list.iter()
                            .filter_map(|tier| tier.get_list())
                            .flat_map(|tier_list| tier_list.iter())
                            .filter_map(|tracker| tracker.get_string())
                            .filter_map(|bytes| String::from_utf8(bytes.to_vec()).ok()),
                    );
                }
            }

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

        // The info dictionary contains critical metadata about the torrent, including the name, piece length, piece hashes, and file information.
        //We extract this dictionary from the top-level dictionary and parse its contents to populate the corresponding fields in the TorrentFile struct.
        // If any required fields are missing or have invalid types, we return an error indicating the specific issue with the torrent structure.
        let info_dict = dict
            .get("info")
            .ok_or_else(|| TorrentError::MissingField("No Info Dict Found".into()))?
            .get_dict()
            .ok_or_else(|| {
                TorrentError::InvalidStructure("Info key's value is not a dictionary".into())
            })?;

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

        let pieces: Vec<[u8; 20]> = {
            let hash_bytes = info_dict
                .get("pieces")
                .ok_or_else(|| TorrentError::MissingField("Pieces key has no value data".into()))?
                .get_string()
                .ok_or_else(|| {
                    TorrentError::InvalidStructure("Pieces value is not a string".into())
                })?;

            if hash_bytes.len() % 20 != 0 {
                return Err(TorrentError::InvalidStructure(
                    "Each piece hash should be of 20 bytes each".into(),
                ));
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
            let list = info_dict
                .get("files")
                .ok_or_else(|| TorrentError::MissingField("Files key not found".into()))?
                .get_list()
                .ok_or_else(|| {
                    TorrentError::InvalidStructure("Files value is not a list".into())
                })?;

            let files: Vec<FileInfo> = list
                .iter()
                .map(|item| {
                    let file_dict = item.get_dict().ok_or_else(|| {
                        TorrentError::InvalidStructure("File entry is not a dictionary".into())
                    })?;

                    let length = file_dict
                        .get("length")
                        .ok_or_else(|| TorrentError::MissingField("File missing length".into()))?
                        .get_integer()
                        .ok_or_else(|| {
                            TorrentError::InvalidStructure("File length is not an integer".into())
                        })?;

                    let path_list = file_dict
                        .get("path")
                        .ok_or_else(|| TorrentError::MissingField("File missing path".into()))?
                        .get_list()
                        .ok_or_else(|| {
                            TorrentError::InvalidStructure("File path is not a list".into())
                        })?;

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

    /// Calculates the total size of the torrent in bytes.
    ///  For single-file torrents, it returns the length of the file.
    ///  For multi-file torrents, it sums the lengths of all files in the `files` vector and returns the total.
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
