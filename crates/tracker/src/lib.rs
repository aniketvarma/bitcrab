//! # Tracker Communication Module
//!
//! This module handles communication with BitTorrent trackers using the HTTP protocol.
//! It implements the tracker announce protocol as defined in BEP 3.
//!
//! ## Overview
//!
//! Trackers are central servers that help peers discover each other. When a client
//! wants to download a torrent, it contacts the tracker to get a list of peers
//! that have (or are downloading) the same torrent.
//!
//! ## Main Functions
//!
//! - [`generate_peer_id`] - Creates a unique 20-byte peer identifier
//! - [`build_tracker_url`] - Constructs the announce URL with required parameters
//! - [`make_http_request`] - Sends HTTP GET request to the tracker
//! - [`parse_tracker_response`] - Parses the bencode-encoded tracker response
//! - [`get_peers`] - High-level function that combines all steps to get peer list

use bitcrab_bencode::{BencodeValue, parse_bencode};
use bitcrab_torrent::TorrentFile;
use rand::Rng;
use std::net::Ipv4Addr;
use std::time::Duration;

/// Represents a peer in the BitTorrent swarm.
///
/// Each peer is identified by their IP address and port number.
/// The compact peer format from trackers encodes this as 6 bytes:
/// 4 bytes for IPv4 address + 2 bytes for port (big-endian).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Peer {
    /// The IPv4 address of the peer
    ip: Ipv4Addr,
    /// The port number the peer is listening on
    port: u16,
}

/// Response received from a BitTorrent tracker.
///
/// Contains the list of peers and the recommended re-announce interval.
#[derive(Debug)]
pub struct TrackerResponse {
    /// Time in seconds the client should wait before re-announcing to the tracker.
    /// Typical values range from 1800 (30 min) to 3600 (1 hour).
    interval: i64,
    /// List of peers currently in the swarm for this torrent.
    peers: Vec<Peer>,
}

/// Generates a unique 20-byte peer ID for this client.
///
/// The peer ID follows the Azureus-style convention:
/// - First 8 bytes: Client identifier "-AV0001-" (AV = Aniket Varma, version 0.0.1)
/// - Last 12 bytes: Random alphanumeric characters for uniqueness
///
/// # Returns
///
/// A 20-character string that uniquely identifies this client instance.
///
/// # Example
///
/// ```
/// let peer_id = tracker::generate_peer_id();
/// assert_eq!(peer_id.len(), 20);
/// assert!(peer_id.starts_with("-AV0001-"));
/// ```
pub fn generate_peer_id() -> String {
    // Azureus-style peer ID: -XX0000- where XX is client ID, 0000 is version
    let client_prefix = "-AV0001-"; // 'AV' for Aniket Varma, version 0.0.1

    // Generate 12 random alphanumeric characters to fill the remaining bytes
    let random_suffix: String = rand::rng()
        .sample_iter(rand::distr::Alphanumeric)
        .take(12)
        .map(char::from) // sample_iter gives u8, we use map to convert to char
        .collect();

    format!("{}{}", client_prefix, random_suffix)
}

/// Builds the tracker announce URL with all required query parameters.
///
/// Constructs a URL following the BitTorrent tracker protocol (BEP 3).
/// The URL includes all mandatory parameters for the tracker to process the announce.
///
/// # Arguments
///
/// * `torrent_file_struct` - Parsed torrent file containing announce URL and info hash
/// * `peer_id` - This client's unique 20-byte identifier
/// * `port` - Port number this client is listening on for incoming peer connections
/// * `left` - Number of bytes left to download (total size for new downloads)
///
/// # Returns
///
/// * `Ok(String)` - The complete tracker URL with query parameters
/// * `Err(String)` - Error message if URL construction fails
///
/// # Query Parameters
///
/// | Parameter | Description |
/// |-----------|-------------|
/// | info_hash | URL-encoded 20-byte SHA1 hash of the torrent's info dictionary |
/// | peer_id | URL-encoded 20-byte unique client identifier |
/// | port | Port number for incoming connections |
/// | uploaded | Bytes uploaded so far (0 for new downloads) |
/// | downloaded | Bytes downloaded so far (0 for new downloads) |
/// | left | Bytes remaining to download |
/// | compact | Set to 1 to request compact peer list format |
/// | event | "started" for initial announce |
pub fn build_tracker_url(
    torrent_file_struct: &TorrentFile,
    peer_id: &str,
    port: u16,
    left: i64,
) -> Result<String, String> {
    // URL-encode the binary info hash (contains non-ASCII bytes)
    let info_hash_encoded = urlencoding::encode_binary(torrent_file_struct.info_hash.as_ref());

    // URL-encode the peer ID (may contain special characters)
    let peer_id_encoded = urlencoding::encode(peer_id);

    // Determine if announce URL already has query parameters
    // Some trackers include passkeys or other params in the announce URL
    let separator = if torrent_file_struct.announce.contains('?') {
        "&"
    } else {
        "?"
    };

    // Construct the full announce URL with all required parameters
    let url = format!(
        "{}{}info_hash={}&peer_id={}&port={}&uploaded=0&downloaded=0&left={}&compact=1&event=started",
        torrent_file_struct.announce,
        separator,
        info_hash_encoded,
        peer_id_encoded,
        port,
        left
    );

    Ok(url)
}

/// Sends an HTTP GET request to the tracker and returns the raw response bytes.
///
/// Uses a blocking HTTP client with a 30-second timeout to prevent hanging
/// on unresponsive trackers.
///
/// # Arguments
///
/// * `url` - The complete tracker announce URL
///
/// # Returns
///
/// * `Ok(Vec<u8>)` - Raw response bytes (bencode-encoded tracker response)
/// * `Err(String)` - Error message describing the failure
///
/// # Errors
///
/// Returns an error if:
/// - HTTP client fails to build
/// - Network request fails (timeout, DNS, connection refused, etc.)
/// - Tracker returns non-2xx HTTP status code
/// - Failed to read response body
pub fn make_http_request(url: &str) -> Result<Vec<u8>, String> {
    // Build HTTP client with timeout to avoid hanging indefinitely
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| format!("Failed to build HTTP client: {}", e))?;

    // Send GET request to tracker
    let response = client
        .get(url)
        .send()
        .map_err(|e| format!("HTTP request failed: {}", e))?;

    // Verify successful HTTP status (2xx)
    if !response.status().is_success() {
        return Err(format!(
            "HTTP request returned non-success status: {}",
            response.status()
        ));
    }

    // Read and return the raw response bytes
    Ok(response
        .bytes()
        .map_err(|e| format!("Failed to read response bytes: {}", e))?
        .to_vec())
}

/// Parses a bencode-encoded tracker response into a `TrackerResponse` struct.
///
/// Handles both successful responses (with peer list) and failure responses
/// (with failure reason). Uses the compact peer format where each peer is
/// represented as 6 bytes.
///
/// # Arguments
///
/// * `bencode` - Parsed bencode value (should be a dictionary)
///
/// # Returns
///
/// * `Ok(TrackerResponse)` - Parsed response with interval and peer list
/// * `Err(String)` - Error message (including tracker-reported failures)
///
/// # Response Format
///
/// Successful response dictionary contains:
/// - `interval` (integer): Re-announce interval in seconds
/// - `peers` (string): Compact peer list (6 bytes per peer)
///
/// Failure response contains:
/// - `failure reason` (string): Human-readable error message
///
/// # Compact Peer Format
///
/// Each peer is encoded as 6 bytes:
/// - Bytes 0-3: IPv4 address (network byte order)
/// - Bytes 4-5: Port number (big-endian)
pub fn parse_tracker_response(bencode: &BencodeValue) -> Result<TrackerResponse, String> {
    // Tracker response must be a dictionary
    let dict = bencode
        .get_dict()
        .ok_or("Tracker response must be a dictionary")?;

    // Check for failure response first
    // Trackers return "failure reason" key when request is rejected
    if let Some(BencodeValue::String(reason)) = dict.get("failure reason") {
        let reason_str = std::str::from_utf8(reason)
            .map_err(|_| "Invalid UTF-8 in failure reason")?;
        return Err(format!("Tracker failure reason: {}", reason_str));
    }

    // Extract interval (time until next announce)
    // Default to 30 minutes if not specified or invalid type
    let interval = dict
        .get("interval")
        .and_then(|v| v.get_integer()) // If field exists AND is int, get it
        .unwrap_or(1800);              // Otherwise (missing OR wrong type), use default

    // Extract compact peer list
    // Format: concatenated 6-byte entries (4 bytes IP + 2 bytes port)
    let peers_bytes = dict
        .get("peers")
        .ok_or("Missing 'peers' field")?
        .get_string()
        .ok_or("Invalid 'peers' field")?;

    // Validate peer list length (must be multiple of 6)
    if peers_bytes.len() % 6 != 0 {
        return Err("Invalid peers binary string length".to_string());
    }

    // Parse each 6-byte chunk into a Peer struct
    let peers: Vec<Peer> = peers_bytes
        .chunks_exact(6)
        .map(|chunk| {
            // First 4 bytes: IPv4 address
            let ip = Ipv4Addr::new(chunk[0], chunk[1], chunk[2], chunk[3]);
            // Last 2 bytes: Port in big-endian (network byte order)
            let port = u16::from_be_bytes([chunk[4], chunk[5]]);
            Peer { ip, port }
        })
        .collect();

    Ok(TrackerResponse {
        interval,
        peers,
    })
}

/// High-level function to contact a tracker and retrieve the peer list.
///
/// This is the main entry point for tracker communication. It combines all
/// the lower-level functions to perform a complete tracker announce:
///
/// 1. Build the announce URL with all required parameters
/// 2. Send HTTP request to the tracker
/// 3. Parse the bencode response
/// 4. Extract peer list and interval
///
/// # Arguments
///
/// * `torrent_metadata` - Parsed torrent file with announce URL and info hash
/// * `peer_id` - This client's unique identifier (from `generate_peer_id`)
/// * `port` - Port number this client is listening on
///
/// # Returns
///
/// * `Ok(TrackerResponse)` - Contains peer list and re-announce interval
/// * `Err(String)` - Error message if any step fails
///
/// # Example
///
/// ```ignore
/// let torrent = TorrentFile::from_file("example.torrent")?;
/// let peer_id = generate_peer_id();
/// let response = get_peers(&torrent, &peer_id, 6881)?;
/// println!("Found {} peers", response.peers.len());
/// ```
pub fn get_peers(torrent_metadata: &TorrentFile, peer_id: &str, port: u16) -> Result<TrackerResponse, String> {
    // Step 1: Build the tracker announce URL
    let tracker_url = build_tracker_url(
        torrent_metadata,
        peer_id,
        port,
        torrent_metadata.total_size(),
    )?;

    // Step 2: Send HTTP request to tracker
    let response_bytes = make_http_request(&tracker_url)?;

    // Step 3: Parse bencode response
    let parsed_bencode = parse_bencode(&response_bytes)?;

    // Step 4: Extract tracker response data
    let parsed_tracker_response = parse_tracker_response(&parsed_bencode)?;

    Ok(parsed_tracker_response)
}

#[cfg(test)]
mod tests;

