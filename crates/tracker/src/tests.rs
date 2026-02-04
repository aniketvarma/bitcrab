//! Unit tests for the tracker crate

use super::*;

// ============================================================================
// Tests for generate_peer_id()
// ============================================================================

#[test]
fn test_generate_peer_id_length() {
    let peer_id = generate_peer_id();
    assert_eq!(peer_id.len(), 20, "Peer ID must be exactly 20 characters");
}

#[test]
fn test_generate_peer_id_prefix() {
    let peer_id = generate_peer_id();
    assert!(
        peer_id.starts_with("-AV0001-"),
        "Peer ID must start with client prefix"
    );
}

#[test]
fn test_generate_peer_id_uniqueness() {
    let peer_id1 = generate_peer_id();
    let peer_id2 = generate_peer_id();
    assert_ne!(peer_id1, peer_id2, "Each peer ID should be unique");
}

#[test]
fn test_generate_peer_id_alphanumeric_suffix() {
    let peer_id = generate_peer_id();
    let suffix = &peer_id[8..]; // After "-AV0001-"
    assert!(
        suffix.chars().all(|c| c.is_alphanumeric()),
        "Suffix should only contain alphanumeric characters"
    );
}

// ============================================================================
// Tests for build_tracker_url()
// ============================================================================

#[test]
fn test_build_tracker_url_basic() {
    // Create a mock TorrentFile for testing
    let torrent = create_mock_torrent("http://tracker.example.com/announce");
    let peer_id = "-AV0001-123456789012";
    let port = 6881;
    let left = 1024;

    let url = build_tracker_url(&torrent, peer_id, port, left).unwrap();

    assert!(url.starts_with("http://tracker.example.com/announce?"));
    assert!(url.contains("info_hash="));
    assert!(url.contains("peer_id="));
    assert!(url.contains("port=6881"));
    assert!(url.contains("uploaded=0"));
    assert!(url.contains("downloaded=0"));
    assert!(url.contains("left=1024"));
    assert!(url.contains("compact=1"));
    assert!(url.contains("event=started"));
}

#[test]
fn test_build_tracker_url_with_existing_query_params() {
    // Tracker URL already has query parameters
    let torrent = create_mock_torrent("http://tracker.example.com/announce?passkey=abc123");
    let peer_id = "-AV0001-123456789012";
    let port = 6881;
    let left = 1024;

    let url = build_tracker_url(&torrent, peer_id, port, left).unwrap();

    // Should use '&' instead of '?' since URL already has query params
    assert!(url.contains("?passkey=abc123&info_hash="));
}

// ============================================================================
// Tests for parse_tracker_response()
// ============================================================================

#[test]
fn test_parse_tracker_response_valid() {
    // Create a valid tracker response in bencode
    // d8:intervali1800e5:peers6:<6 bytes for one peer>e
    let mut response_data = b"d8:intervali1800e5:peers6:".to_vec();
    // Add one peer: IP 192.168.1.1, port 6881
    response_data.extend_from_slice(&[192, 168, 1, 1]); // IP
    response_data.extend_from_slice(&6881u16.to_be_bytes()); // Port
    response_data.push(b'e');

    let bencode = parse_bencode(&response_data).unwrap();
    let tracker_response = parse_tracker_response(&bencode).unwrap();

    assert_eq!(tracker_response.interval, 1800);
    assert_eq!(tracker_response.peers.len(), 1);
    assert_eq!(tracker_response.peers[0].ip, Ipv4Addr::new(192, 168, 1, 1));
    assert_eq!(tracker_response.peers[0].port, 6881);
}

#[test]
fn test_parse_tracker_response_multiple_peers() {
    let mut response_data = b"d8:intervali900e5:peers12:".to_vec();
    // Peer 1: 10.0.0.1:6881
    response_data.extend_from_slice(&[10, 0, 0, 1]);
    response_data.extend_from_slice(&6881u16.to_be_bytes());
    // Peer 2: 10.0.0.2:6882
    response_data.extend_from_slice(&[10, 0, 0, 2]);
    response_data.extend_from_slice(&6882u16.to_be_bytes());
    response_data.push(b'e');

    let bencode = parse_bencode(&response_data).unwrap();
    let tracker_response = parse_tracker_response(&bencode).unwrap();

    assert_eq!(tracker_response.interval, 900);
    assert_eq!(tracker_response.peers.len(), 2);
    assert_eq!(tracker_response.peers[0].ip, Ipv4Addr::new(10, 0, 0, 1));
    assert_eq!(tracker_response.peers[0].port, 6881);
    assert_eq!(tracker_response.peers[1].ip, Ipv4Addr::new(10, 0, 0, 2));
    assert_eq!(tracker_response.peers[1].port, 6882);
}

#[test]
fn test_parse_tracker_response_empty_peers() {
    let response_data = b"d8:intervali1800e5:peers0:e";

    let bencode = parse_bencode(response_data).unwrap();
    let tracker_response = parse_tracker_response(&bencode).unwrap();

    assert_eq!(tracker_response.interval, 1800);
    assert_eq!(tracker_response.peers.len(), 0);
}

#[test]
fn test_parse_tracker_response_default_interval() {
    // Response without interval field
    let response_data = b"d5:peers0:e";

    let bencode = parse_bencode(response_data).unwrap();
    let tracker_response = parse_tracker_response(&bencode).unwrap();

    assert_eq!(tracker_response.interval, 1800); // Default value
}

#[test]
fn test_parse_tracker_response_failure_reason() {
    let response_data = b"d14:failure reason15:Torrent unknowne";

    let bencode = parse_bencode(response_data).unwrap();
    let result = parse_tracker_response(&bencode);

    assert!(result.is_err());
    let err = result.unwrap_err();
    assert!(matches!(err, TrackerError::TrackerFailure(_)));
    assert!(err.to_string().contains("Torrent unknown"));
}

#[test]
fn test_parse_tracker_response_invalid_peers_length() {
    // Peers length is 7, which is not divisible by 6
    let response_data = b"d8:intervali1800e5:peers7:1234567e";

    let bencode = parse_bencode(response_data).unwrap();
    let result = parse_tracker_response(&bencode);

    assert!(result.is_err());
    assert!(matches!(
        result.unwrap_err(),
        TrackerError::InvalidPeerData(_)
    ));
}

#[test]
fn test_parse_tracker_response_missing_peers() {
    let response_data = b"d8:intervali1800ee";

    let bencode = parse_bencode(response_data).unwrap();
    let result = parse_tracker_response(&bencode);

    assert!(result.is_err());
    assert!(matches!(
        result.unwrap_err(),
        TrackerError::ParseResponse(_)
    ));
}

// ============================================================================
// Tests for Peer struct
// ============================================================================

#[test]
fn test_peer_equality() {
    let peer1 = Peer {
        ip: Ipv4Addr::new(192, 168, 1, 1),
        port: 6881,
    };
    let peer2 = Peer {
        ip: Ipv4Addr::new(192, 168, 1, 1),
        port: 6881,
    };
    let peer3 = Peer {
        ip: Ipv4Addr::new(192, 168, 1, 2),
        port: 6881,
    };

    assert_eq!(peer1, peer2);
    assert_ne!(peer1, peer3);
}

#[test]
fn test_peer_debug() {
    let peer = Peer {
        ip: Ipv4Addr::new(192, 168, 1, 1),
        port: 6881,
    };
    let debug_str = format!("{:?}", peer);
    assert!(debug_str.contains("192.168.1.1"));
    assert!(debug_str.contains("6881"));
}

// ============================================================================
// Helper functions for tests
// ============================================================================

/// Creates a mock TorrentFile for testing tracker URL building
fn create_mock_torrent(announce_url: &str) -> TorrentFile {
    TorrentFile {
        announce: announce_url.to_string(),
        announce_list: vec![],
        name: "test_file.txt".to_string(),
        piece_length: 16384,
        pieces: vec![[0u8; 20]], // One piece with zeros
        length: Some(1024),
        files: None,
        info_hash: [
            0x12, 0x34, 0x56, 0x78, 0x9a, 0xbc, 0xde, 0xf0, 0x12, 0x34, 0x56, 0x78, 0x9a, 0xbc,
            0xde, 0xf0, 0x12, 0x34, 0x56, 0x78,
        ],
    }
}
