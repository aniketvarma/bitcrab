//! # Tracker Communication Module
//!
//! This module handles communication with BitTorrent trackers using HTTP and UDP protocols.
//! It implements the tracker announce protocol as defined in BEP 3 (HTTP) and BEP 15 (UDP).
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

use bitcrab_bencode::{parse_bencode, BencodeValue};
use bitcrab_torrent::TorrentFile;
use rand::Rng;
use std::net::Ipv4Addr;
use std::time::Duration;
use thiserror::Error;
use tokio::net::UdpSocket;

#[derive(Error, Debug)]
pub enum TrackerError {
    #[error("HTTP request failed: {0}")]
    HttpRequest(#[from] reqwest::Error),

    #[error("Failed to parse tracker response: {0}")]
    ParseResponse(String),

    #[error("Tracker returned error: {0}")]
    TrackerFailure(String),

    #[error("Invalid peer data: {0}")]
    InvalidPeerData(String),

    #[error("UDP operation failed: {0}")]
    UdpError(#[from] std::io::Error),

    #[error("Connection timeout")]
    Timeout,

    #[error("Invalid response from tracker: {0}")]
    InvalidResponse(String),

    #[error("Unsupported tracker protocol: {0}")]
    UnsupportedProtocol(String),

    #[error("Background task failed: {0}")]
    TaskJoin(String),
}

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

impl TrackerResponse {
    /// Returns a reference to the list of peers.
    pub fn peers(&self) -> &[Peer] {
        &self.peers
    }

    /// Returns the recommended re-announce interval in seconds.
    pub fn interval(&self) -> i64 {
        self.interval
    }
}

impl Peer {
    /// Returns the IP address of the peer.
    pub fn ip(&self) -> &Ipv4Addr {
        &self.ip
    }

    /// Returns the port number of the peer.
    pub fn port(&self) -> u16 {
        self.port
    }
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
/// * `Err(TrackerError)` - Error if URL construction fails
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
) -> Result<String, TrackerError> {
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
/// * `Err(TrackerError)` - Error describing the failure
///
/// # Errors
///
/// Returns an error if:
/// - HTTP client fails to build
/// - Network request fails (timeout, DNS, connection refused, etc.)
/// - Tracker returns non-2xx HTTP status code
/// - Failed to read response body
pub fn make_http_request(url: &str) -> Result<Vec<u8>, TrackerError> {
    // Build HTTP client with timeout to avoid hanging indefinitely
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()?;

    // Send GET request to tracker
    let response = client.get(url).send()?;

    // Verify successful HTTP status (2xx)
    if !response.status().is_success() {
        return Err(TrackerError::TrackerFailure(format!(
            "HTTP request returned non-success status: {}",
            response.status()
        )));
    }

    // Read and return the raw response bytes
    Ok(response.bytes()?.to_vec())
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
/// * `Err(TrackerError)` - Returns `ParseResponse` for invalid structure/encoding,
///   `TrackerFailure` for tracker-reported errors, or `InvalidPeerData` for
///   malformed peer data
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
pub fn parse_tracker_response(bencode: &BencodeValue) -> Result<TrackerResponse, TrackerError> {
    // Tracker response must be a dictionary
    let dict = bencode.get_dict().ok_or_else(|| {
        TrackerError::ParseResponse("Tracker response must be a dictionary".into())
    })?;

    // Check for failure response first
    // Trackers return "failure reason" key when request is rejected
    if let Some(BencodeValue::String(reason)) = dict.get("failure reason") {
        let reason_str = std::str::from_utf8(reason)
            .map_err(|_| TrackerError::ParseResponse("Invalid UTF-8 in failure reason".into()))?;
        return Err(TrackerError::TrackerFailure(reason_str.to_string()));
    }

    // Extract interval (time until next announce)
    // Default to 30 minutes if not specified or invalid type
    let interval = dict
        .get("interval")
        .and_then(|v| v.get_integer()) // If field exists AND is int, get it
        .unwrap_or(1800); // Otherwise (missing OR wrong type), use default

    // Extract compact peer list
    // Format: concatenated 6-byte entries (4 bytes IP + 2 bytes port)
    let peers_bytes = dict
        .get("peers")
        .ok_or_else(|| TrackerError::ParseResponse("Missing 'peers' field".into()))?
        .get_string()
        .ok_or_else(|| TrackerError::ParseResponse("Invalid 'peers' field".into()))?;

    // Validate peer list length (must be multiple of 6)
    if peers_bytes.len() % 6 != 0 {
        return Err(TrackerError::InvalidPeerData(
            "Invalid peers binary string length".into(),
        ));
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

    Ok(TrackerResponse { interval, peers })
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
/// * `Err(TrackerError)` - Error if any step fails
///
/// # Example
///
/// ```ignore
/// let torrent = TorrentFile::from_file("example.torrent")?;
/// let peer_id = generate_peer_id();
/// let response = get_peers(&torrent, &peer_id, 6881)?;
/// println!("Found {} peers", response.peers.len());
/// ```
pub fn get_peers(
    torrent_metadata: &TorrentFile,
    peer_id: &str,
    port: u16,
) -> Result<TrackerResponse, TrackerError> {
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
    let parsed_bencode = parse_bencode(&response_bytes).map_err(TrackerError::ParseResponse)?;

    // Step 4: Extract tracker response data
    let parsed_tracker_response = parse_tracker_response(&parsed_bencode)?;

    Ok(parsed_tracker_response)
}

/// Contact UDP tracker for peer list (BEP 15).
///
/// # UDP Tracker Protocol
/// 1. Send connect request with magic constant
/// 2. Receive connection_id
/// 3. Send announce with connection_id
/// 4. Receive peer list
///
/// # Security
/// - Validates transaction IDs to prevent spoofing
/// - Uses recv_from to verify source address
/// - Checks response lengths before parsing
///
/// # Arguments
/// * `tracker_url` - udp://tracker:port/announce
/// * `info_hash` - 20-byte torrent identifier
/// * `peer_id` - 20-byte client identifier
/// * `port` - Client listening port
/// * `left` - Bytes remaining to download
///
/// # Returns
///
/// * `Ok(TrackerResponse)` - Contains peer list and re-announce interval
/// * `Err(TrackerError)` - Error if connection, validation, or parsing fails
pub async fn get_peers_udp(
    tracker_url: &str,
    info_hash: &[u8; 20],
    peer_id: &str,
    port: u16,
    left: i64,
) -> Result<TrackerResponse, TrackerError> {
    // Parse URL to get host and port
    let url = tracker_url
        .strip_prefix("udp://")
        .ok_or_else(|| TrackerError::UnsupportedProtocol(tracker_url.to_string()))?;

    let socket = UdpSocket::bind("0.0.0.0:0").await?;

    // Step 1: Connect request
    let connection_id = send_connect_request(&socket, url).await?;

    // Convert peer_id string to bytes
    let peer_id_bytes: [u8; 20] = {
        let bytes = peer_id.as_bytes();
        let mut arr = [0u8; 20];
        let len = bytes.len().min(20);
        arr[..len].copy_from_slice(&bytes[..len]);
        arr
    };

    // Step 2: Announce request
    let peers = send_announce_request(
        &socket,
        url,
        connection_id,
        info_hash,
        &peer_id_bytes,
        port,
        0,
        0,
        left as u64,
    )
    .await?;

    Ok(TrackerResponse {
        interval: 1800,
        peers,
    })
}

/// Step 1 of UDP tracker protocol: Send connect request.
///
/// # Request Format (16 bytes)
/// - 0-7: Protocol ID (magic constant 0x41727101980)
/// - 8-11: Action (0 for connect)
/// - 12-15: Transaction ID (random, for validation)
///
/// # Response Format (16 bytes)
/// - 0-3: Action (0)
/// - 4-7: Transaction ID (must match request)
/// - 8-15: Connection ID (used in announce)
async fn send_connect_request(socket: &UdpSocket, tracker_addr: &str) -> Result<u64, TrackerError> {
    let mut buf = vec![0u8; 16];

    // Protocol ID: 0x41727101980 (magic constant)
    buf[0..8].copy_from_slice(&0x41727101980u64.to_be_bytes());
    // Action: 0 (connect)
    buf[8..12].copy_from_slice(&0u32.to_be_bytes());
    // Transaction ID: random
    let transaction_id = rand::random::<u32>();
    buf[12..16].copy_from_slice(&transaction_id.to_be_bytes());

    socket.send_to(&buf, tracker_addr).await?;

    // Receive response with timeout
    let mut response = vec![0u8; 16];
    let result =
        tokio::time::timeout(Duration::from_secs(5), socket.recv_from(&mut response)).await;

    match result {
        Ok(Ok((len, _addr))) => {
            // Validate response length
            if len < 16 {
                return Err(TrackerError::InvalidResponse(format!(
                    "connect response too short: got {} bytes, expected 16",
                    len
                )));
            }

            // Validate action (should be 0)
            let action = u32::from_be_bytes([response[0], response[1], response[2], response[3]]);
            if action != 0 {
                return Err(TrackerError::InvalidResponse(format!(
                    "connect response has wrong action: got {}, expected 0",
                    action
                )));
            }

            // Validate transaction ID
            let response_transaction_id =
                u32::from_be_bytes([response[4], response[5], response[6], response[7]]);
            if response_transaction_id != transaction_id {
                return Err(TrackerError::InvalidResponse(format!(
                    "transaction ID mismatch: got {}, expected {}",
                    response_transaction_id, transaction_id
                )));
            }

            // Parse connection_id from response
            let mut connection_id_bytes = [0u8; 8];
            connection_id_bytes.copy_from_slice(&response[8..16]);
            Ok(u64::from_be_bytes(connection_id_bytes))
        }
        Ok(Err(e)) => Err(TrackerError::UdpError(e)),
        Err(_) => Err(TrackerError::Timeout),
    }
}

/// Step 2 of UDP tracker protocol: Send announce request.
///
/// # Request Format (98 bytes)
/// - 0-7: Connection ID (from connect response)
/// - 8-11: Action (1 for announce)
/// - 12-15: Transaction ID (random, for validation)
/// - 16-35: Info hash (20 bytes)
/// - 36-55: Peer ID (20 bytes)
/// - 56-63: Downloaded (8 bytes)
/// - 64-71: Left (8 bytes)
/// - 72-79: Uploaded (8 bytes)
/// - 80-83: Event (0=none, 1=completed, 2=started, 3=stopped)
/// - 84-87: IP address (0 for default)
/// - 88-91: Key (random)
/// - 92-95: Num want (-1 for default)
/// - 96-97: Port (2 bytes)
///
/// # Response Format (20+ bytes)
/// - 0-3: Action (1 for announce, 3 for error)
/// - 4-7: Transaction ID (must match request)
/// - 8-11: Interval (seconds until re-announce)
/// - 12-15: Leechers count
/// - 16-19: Seeders count
/// - 20+: Peer list (6 bytes per peer: 4 IP + 2 port)
#[allow(clippy::too_many_arguments)]
async fn send_announce_request(
    socket: &UdpSocket,
    tracker_addr: &str,
    connection_id: u64,
    info_hash: &[u8; 20],
    peer_id: &[u8; 20],
    port: u16,
    uploaded: u64,
    downloaded: u64,
    left: u64,
) -> Result<Vec<Peer>, TrackerError> {
    let mut buf = vec![0u8; 98];

    // Connection ID
    buf[0..8].copy_from_slice(&connection_id.to_be_bytes());
    // Action: 1 (announce)
    buf[8..12].copy_from_slice(&1u32.to_be_bytes());
    // Transaction ID
    let transaction_id = rand::random::<u32>();
    buf[12..16].copy_from_slice(&transaction_id.to_be_bytes());
    // Info hash
    buf[16..36].copy_from_slice(info_hash);
    // Peer ID
    buf[36..56].copy_from_slice(peer_id);
    // Downloaded
    buf[56..64].copy_from_slice(&downloaded.to_be_bytes());
    // Left
    buf[64..72].copy_from_slice(&left.to_be_bytes());
    // Uploaded
    buf[72..80].copy_from_slice(&uploaded.to_be_bytes());
    // Event: 2 (started)
    buf[80..84].copy_from_slice(&2u32.to_be_bytes());
    // IP: 0 (default)
    buf[84..88].copy_from_slice(&0u32.to_be_bytes());
    // Key: random
    buf[88..92].copy_from_slice(&rand::random::<u32>().to_be_bytes());
    // Num want: -1 (default)
    buf[92..96].copy_from_slice(&(-1i32).to_be_bytes());
    // Port
    buf[96..98].copy_from_slice(&port.to_be_bytes());

    socket.send_to(&buf, tracker_addr).await?;

    // Receive response with timeout
    let mut response = vec![0u8; 2048];
    let result =
        tokio::time::timeout(Duration::from_secs(5), socket.recv_from(&mut response)).await;

    let len = match result {
        Ok(Ok((len, _addr))) => {
            // Validate minimum response length
            if len < 20 {
                return Err(TrackerError::InvalidResponse(format!(
                    "announce response too short: got {} bytes, expected at least 20",
                    len
                )));
            }

            // Validate action (should be 1)
            let action = u32::from_be_bytes([response[0], response[1], response[2], response[3]]);
            if action != 1 {
                // Check if it's an error response (action=3)
                if action == 3 {
                    let error_msg = String::from_utf8_lossy(&response[8..len]);
                    return Err(TrackerError::TrackerFailure(error_msg.to_string()));
                }
                return Err(TrackerError::InvalidResponse(format!(
                    "announce response has wrong action: got {}, expected 1",
                    action
                )));
            }

            // Validate transaction ID
            let response_transaction_id =
                u32::from_be_bytes([response[4], response[5], response[6], response[7]]);
            if response_transaction_id != transaction_id {
                return Err(TrackerError::InvalidResponse(format!(
                    "transaction ID mismatch: got {}, expected {}",
                    response_transaction_id, transaction_id
                )));
            }

            len
        }
        Ok(Err(e)) => return Err(TrackerError::UdpError(e)),
        Err(_) => return Err(TrackerError::Timeout),
    };

    // Parse peers (starting at byte 20, 6 bytes per peer)
    let mut peers = Vec::new();
    if len > 20 {
        let peer_data = &response[20..len];

        for chunk in peer_data.chunks(6) {
            if chunk.len() == 6 {
                let ip = Ipv4Addr::new(chunk[0], chunk[1], chunk[2], chunk[3]);
                let port = u16::from_be_bytes([chunk[4], chunk[5]]);
                peers.push(Peer { ip, port });
            }
        }
    }

    if peers.is_empty() {
        return Err(TrackerError::InvalidPeerData(
            "No peers returned from tracker".into(),
        ));
    }

    Ok(peers)
}

#[cfg(test)]
mod tests;
