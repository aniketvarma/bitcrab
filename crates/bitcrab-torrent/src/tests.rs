//! Unit tests for the bitcrab-torrent crate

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
    assert!(matches!(result.unwrap_err(), TorrentError::MissingField(_)));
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
    assert!(matches!(
        result.unwrap_err(),
        TorrentError::InvalidStructure(_)
    ));
}

#[test]
fn test_file_not_found() {
    let result = TorrentFile::from_file(PathBuf::from("nonexistent.torrent"));
    assert!(result.is_err());
    assert!(matches!(result.unwrap_err(), TorrentError::FileRead(_)));
}

#[test]
fn test_invalid_bencode() {
    let data = b"not valid bencode";
    let file = create_temp_torrent(data);

    let result = TorrentFile::from_file(file.path().to_path_buf());
    assert!(result.is_err());
}

#[test]
fn test_total_size_single_file() {
    let data = b"d8:announce18:http://tracker.com4:infod6:lengthi1024e4:name8:test.txt12:piece lengthi16384e6:pieces20:AAAAAAAAAAAAAAAAAAAAee";
    let file = create_temp_torrent(data);

    let torrent = TorrentFile::from_file(file.path().to_path_buf()).unwrap();
    assert_eq!(torrent.total_size(), 1024);
}

#[test]
fn test_total_size_multi_file() {
    let data = b"d8:announce18:http://tracker.com4:infod5:filesld6:lengthi100e4:pathl5:a.txteed6:lengthi200e4:pathl3:sub5:b.txteee4:name7:my_data12:piece lengthi16384e6:pieces20:BBBBBBBBBBBBBBBBBBBBee";
    let file = create_temp_torrent(data);

    let torrent = TorrentFile::from_file(file.path().to_path_buf()).unwrap();
    assert_eq!(torrent.total_size(), 300); // 100 + 200
}
