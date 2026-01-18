//! # BitCrab Torrent
//!
//! A `.torrent` file parser for the BitTorrent protocol.
//!
//! This crate provides functionality to parse `.torrent` files and extract
//! metadata such as tracker URLs, file information, and piece hashes.

use bitcrab_bencode::*;
use sha1::{Digest, Sha1};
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
        // Step 1: Read raw bytes from the .torrent file
        let file_bytes =
            std::fs::read(file_path).map_err(|e| format!("Failed to read file: {}", e))?;

        // Step 2: Parse the bencode data into a structured BencodeValue
        let parsed_bencode = parse_bencode(&file_bytes)?;

        // Step 3: Verify the top-level structure is a dictionary
        let dict: &HashMap<String, BencodeValue> = match parsed_bencode.get_dict() {
            Some(d) => d,
            None => return Err("Top-level bencode is not a dictionary".to_string()),
        };

        // Step 4: Extract raw bytes of info dictionary for computing info_hash
        // The info_hash is SHA1(info_dict_bytes) and is used to identify the torrent
        let info_bytes = extract_info_bytes(&file_bytes)?;

        // Step 5: Compute SHA1 hash of info dictionary bytes
        // This 20-byte hash uniquely identifies the torrent across the network
        let info_hash: [u8; 20] = {
            let mut hasher = Sha1::new();
            hasher.update(&info_bytes);
            hasher.finalize().into()
        };

        // Step 6: Extract the tracker URL (announce)
        // This is the HTTP/HTTPS URL of the tracker server that coordinates peers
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

        // Step 7: Get the info dictionary containing file metadata
        let info_dict = dict
            .get("info")
            .ok_or("No Info Dict Found")?
            .get_dict()
            .ok_or("Info key's value is not a dictionary")?;

        // Step 8: Extract the torrent name
        // For single-file torrents: this is the filename
        // For multi-file torrents: this is the root directory name
        let name: String = {
            let name_bytes = info_dict
                .get("name")
                .ok_or("Name filed's value not found ")?
                .get_string()
                .ok_or("Name field's value is not a string")?;
            String::from_utf8(name_bytes.to_vec())
                .map_err(|e| format!("Invalid name string bytes for utf-8 encoding : {}", e))?
        };

        // Step 9: Extract piece length
        // This is the number of bytes in each piece (typically 256KB, 512KB, or 1MB)
        // All pieces except the last one have this exact size
        let piece_length = {
            info_dict
                .get("piece length")
                .ok_or("Piece length key has no value data")?
                .get_integer()
                .ok_or("Piece length value is not an integer")?
        };

        // Step 10: Extract piece hashes
        // The "pieces" field is a concatenated string of 20-byte SHA1 hashes
        // Each hash corresponds to one piece of the file(s)
        // Used to verify data integrity after downloading each piece
        let pieces: Vec<[u8; 20]> = {
            let hash_bytes = info_dict
                .get("pieces")
                .ok_or("Pieces key has no value data")?
                .get_string()
                .ok_or("Pieces value is not a string")?;

            // Validate that total length is a multiple of 20 bytes
            if hash_bytes.len() % 20 != 0 {
                return Err("Each piece hash should be of 20 bytes each".to_string());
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
                .ok_or("Length value is not an integer")?;

            Ok(TorrentFile {
                announce,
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
                .ok_or("Files key not found")?
                .get_list()
                .ok_or("Files value is not a list")?;

            // Parse each file entry in the files list
            let files: Vec<FileInfo> = list
                .iter()
                .map(|item| {
                    let file_dict = item.get_dict().ok_or("File entry is not a dictionary")?;

                    // Extract file length in bytes
                    let length = file_dict
                        .get("length")
                        .ok_or("File missing length")?
                        .get_integer()
                        .ok_or("File length is not an integer")?;

                    // Extract file path as a list of path components
                    // e.g., ["subdir", "file.txt"] -> "subdir/file.txt"
                    let path_list = file_dict
                        .get("path")
                        .ok_or("File missing path")?
                        .get_list()
                        .ok_or("File path is not a list")?;

                    // Join path components into a PathBuf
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
                info_hash,
            })
        }
    }


    fn total_size(&self) ->i64 {
        if let Some(i) = self.length{
            return i;
        }else {
            let total_size = self.files.as_ref().unwrap().iter().map(|file| file.length).sum();
            return total_size;
        }
    }
}



#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::NamedTempFile;

    /// Helper to create a temporary torrent file with given bencode data
    fn create_temp_torrent(data: &[u8]) -> NamedTempFile {
        let mut file = NamedTempFile::new().unwrap();
        file.write_all(data).unwrap();
        file.flush().unwrap();
        file
    }

    #[test]
    fn test_parse_single_file_torrent() {
        // http://tracker.com = 18 chars
        let data = b"d8:announce18:http://tracker.com4:infod6:lengthi1024e4:name8:test.txt12:piece lengthi16384e6:pieces20:AAAAAAAAAAAAAAAAAAAAee";
        let file = create_temp_torrent(data);

        let torrent = TorrentFile::from_file(file.path().to_path_buf()).unwrap();

        assert_eq!(torrent.announce, "http://tracker.com");
        assert_eq!(torrent.name, "test.txt");
        assert_eq!(torrent.piece_length, 16384);
        assert_eq!(torrent.length, Some(1024));
        assert!(torrent.files.is_none());
        assert_eq!(torrent.pieces.len(), 1);
        assert_eq!(torrent.pieces[0], *b"AAAAAAAAAAAAAAAAAAAA");
    }

    #[test]
    fn test_parse_multi_file_torrent() {
        // Multi-file torrent with "files" list instead of "length"
        let data = b"d8:announce18:http://tracker.com4:infod5:filesld6:lengthi100e4:pathl5:a.txteed6:lengthi200e4:pathl3:sub5:b.txteee4:name7:my_data12:piece lengthi16384e6:pieces20:BBBBBBBBBBBBBBBBBBBBee";
        let file = create_temp_torrent(data);

        let torrent = TorrentFile::from_file(file.path().to_path_buf()).unwrap();

        assert_eq!(torrent.announce, "http://tracker.com");
        assert_eq!(torrent.name, "my_data");
        assert_eq!(torrent.piece_length, 16384);
        assert!(torrent.length.is_none());

        let files = torrent.files.unwrap();
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].length, 100);
        assert_eq!(files[0].path, PathBuf::from("a.txt"));
        assert_eq!(files[1].length, 200);
        assert_eq!(files[1].path, PathBuf::from("sub/b.txt"));
    }

    #[test]
    fn test_info_hash_is_computed() {
        let data = b"d8:announce18:http://tracker.com4:infod6:lengthi1024e4:name8:test.txt12:piece lengthi16384e6:pieces20:AAAAAAAAAAAAAAAAAAAAee";
        let file = create_temp_torrent(data);

        let torrent = TorrentFile::from_file(file.path().to_path_buf()).unwrap();

        // Info hash should be 20 bytes
        assert_eq!(torrent.info_hash.len(), 20);
        // Info hash should not be all zeros
        assert_ne!(torrent.info_hash, [0u8; 20]);
    }

    #[test]
    fn test_missing_announce_field() {
        let data = b"d4:infod6:lengthi1024e4:name8:test.txt12:piece lengthi16384e6:pieces20:AAAAAAAAAAAAAAAAAAAAee";
        let file = create_temp_torrent(data);

        let result = TorrentFile::from_file(file.path().to_path_buf());
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("announce"));
    }

    #[test]
    fn test_missing_info_dict() {
        let data = b"d8:announce18:http://tracker.come";
        let file = create_temp_torrent(data);

        let result = TorrentFile::from_file(file.path().to_path_buf());
        assert!(result.is_err());
    }

    #[test]
    fn test_invalid_pieces_length() {
        // Pieces should be multiple of 20 bytes, here it's 19
        let data = b"d8:announce18:http://tracker.com4:infod6:lengthi1024e4:name8:test.txt12:piece lengthi16384e6:pieces19:AAAAAAAAAAAAAAAAAAAee";
        let file = create_temp_torrent(data);

        let result = TorrentFile::from_file(file.path().to_path_buf());
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("20 bytes"));
    }

    #[test]
    fn test_file_not_found() {
        let result = TorrentFile::from_file(PathBuf::from("nonexistent.torrent"));
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("Failed to read file"));
    }

    #[test]
    fn test_invalid_bencode() {
        let data = b"not valid bencode";
        let file = create_temp_torrent(data);

        let result = TorrentFile::from_file(file.path().to_path_buf());
        assert!(result.is_err());
    }
}
