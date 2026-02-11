use bitcrab_bencode::{parse_bencode, BencodeValue};
use bitcrab_torrent::TorrentFile;
use rand::Rng;
use std::net::Ipv4Addr;
use std::time::Duration;
use thiserror::Error;
use tokio::net::UdpSocket;
use tracing::{info, warn};

#[derive(Error, Debug)]

/// Represents errors that can occur during tracker communication and processing.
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

#[derive(Debug, Clone, PartialEq, Eq, Hash)]

/// Represents a peer returned by the tracker, containing its IP address and port number.
pub struct Peer {
    ip: Ipv4Addr,
    port: u16,
}

#[derive(Debug)]
/// Represents the response from a tracker, including the interval for re-announcing and the list of peers.
pub struct TrackerResponse {
    interval: i64,
    peers: Vec<Peer>,
}

impl TrackerResponse {
    pub fn peers(&self) -> &[Peer] {
        &self.peers
    }

    pub fn interval(&self) -> i64 {
        self.interval
    }
}

impl Peer {
    pub fn ip(&self) -> &Ipv4Addr {
        &self.ip
    }

    pub fn port(&self) -> u16 {
        self.port
    }
}

/// this fn generates a unique peer ID for the client, which is required by the BitTorrent protocol when communicating with trackers and peers.
/// Peer is of type String and is typically 20 bytes long.
/// It consistes of a client prefix followed by a random alphanumeric suffix.
pub fn generate_peer_id() -> String {
    let client_prefix = "-AV0001-";

    let random_suffix: String = rand::rng()
        .sample_iter(rand::distr::Alphanumeric)
        .take(12)
        .map(char::from)
        .collect();

    format!("{}{}", client_prefix, random_suffix)
}

/// This fn builds the url for contacting the tracker for peers.
/// It takes the torrent metadata, peer ID, port number, and the amount of data left to download as parameters.
pub fn build_tracker_url(
    torrent_file_struct: &TorrentFile,
    peer_id: &str,
    port: u16,
    left: i64,
) -> Result<String, TrackerError> {
    let info_hash_encoded = urlencoding::encode_binary(torrent_file_struct.info_hash.as_ref());

    let peer_id_encoded = urlencoding::encode(peer_id);

    let separator = if torrent_file_struct.announce.contains('?') {
        "&"
    } else {
        "?"
    };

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

/// This fn makes an HTTP GET request to http tracker and returns the response body as a vector of bytes.
///
pub fn make_http_request(url: &str) -> Result<Vec<u8>, TrackerError> {
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()?;

    let response = client.get(url).send()?;

    if !response.status().is_success() {
        return Err(TrackerError::TrackerFailure(format!(
            "HTTP request returned non-success status: {}",
            response.status()
        )));
    }

    Ok(response.bytes()?.to_vec())
}

/// Parses the bencoded response from the tracker and extracts the interval and peers information.
/// In case of a failure response, it extracts the failure reason and returns it as an error.
pub fn parse_tracker_response(bencode: &BencodeValue) -> Result<TrackerResponse, TrackerError> {
    let dict = bencode.get_dict().ok_or_else(|| {
        TrackerError::ParseResponse("Tracker response must be a dictionary".into())
    })?;

    if let Some(BencodeValue::String(reason)) = dict.get("failure reason") {
        let reason_str = std::str::from_utf8(reason)
            .map_err(|_| TrackerError::ParseResponse("Invalid UTF-8 in failure reason".into()))?;
        return Err(TrackerError::TrackerFailure(reason_str.to_string()));
    }

    let interval = dict
        .get("interval")
        .and_then(|v| v.get_integer())
        .unwrap_or(1800);

    let peers_bytes = dict
        .get("peers")
        .ok_or_else(|| TrackerError::ParseResponse("Missing 'peers' field".into()))?
        .get_string()
        .ok_or_else(|| TrackerError::ParseResponse("Invalid 'peers' field".into()))?;

    // each peer is represented by 6 bytes (4 for IP and 2 for port)
    // so the total length of the peers string must be a multiple of 6.
    if peers_bytes.len() % 6 != 0 {
        return Err(TrackerError::InvalidPeerData(
            "Invalid peers binary string length".into(),
        ));
    }

    // popoulate the list of peers by iterating over the peers string in chunks of 6 bytes,
    // extracting the IP address and port for each peer,
    // and creating a Peer struct for each one.
    let peers: Vec<Peer> = peers_bytes
        .chunks_exact(6)
        .map(|chunk| {
            let ip = Ipv4Addr::new(chunk[0], chunk[1], chunk[2], chunk[3]);
            let port = u16::from_be_bytes([chunk[4], chunk[5]]);
            Peer { ip, port }
        })
        .collect();

    Ok(TrackerResponse { interval, peers })
}

/// This function attempts to contact a tracker using the HTTP protocol.
///  It constructs the appropriate URL with query parameters based on the torrent metadata and peer information,
///  makes an HTTP GET request to the tracker, and parses the response to extract the list of peers and the interval for re-announcing.
///  If any step fails (e.g., network error, invalid response format, or tracker error), it returns a TrackerError with details about the failure.
pub fn try_http_tracker(
    tracker_url: &str,
    torrent_metadata: &TorrentFile,
    peer_id: &str,
    port: u16,
) -> Result<TrackerResponse, TrackerError> {
    // We create a temporary TorrentFile struct with the announce URL set to the tracker URL we want to contact.
    let mut temp_torrent = torrent_metadata.clone();
    temp_torrent.announce = tracker_url.to_string();

    //
    let url = build_tracker_url(&temp_torrent, peer_id, port, temp_torrent.total_size())?;

    let response_bytes = make_http_request(&url)?;
    let parsed_bencode =
        parse_bencode(&response_bytes).map_err(|e| TrackerError::ParseResponse(e.to_string()))?;
    parse_tracker_response(&parsed_bencode)
}

/// This function attempts to contact a tracker using the UDP protocol.
/// It performs the necessary handshake and announce requests according to the UDP tracker protocol,
/// and returns the list of peers and the interval for re-announcing if successful.
/// If any step fails (e.g., network error, timeout, invalid response format, or tracker error), it returns a TrackerError with details about the failure.
pub async fn try_udp_tracker(
    tracker_url: &str,
    info_hash: &[u8; 20],
    peer_id: &str,
    port: u16,
    left: i64,
) -> Result<TrackerResponse, TrackerError> {
    get_peers_udp(tracker_url, info_hash, peer_id, port, left).await
}

/// This function attempts to contact all trackers listed in the torrent metadata (including the main announce URL and any additional announce URLs in the announce list).
/// It tries each tracker in order, first attempting to contact it using the appropriate protocol (HTTP or UDP) based on the URL scheme.
/// If a tracker responds successfully with a list of peers, it returns that list immediately. If a tracker fails (e.g., network error, invalid response, or tracker error), it logs the error and moves on to the next tracker in the list.
/// If all trackers fail, it returns a TrackerError indicating that all trackers have failed, along with the last
pub async fn get_peers_with_fallback(
    torrent_metadata: &TorrentFile,
    peer_id: &str,
    port: u16,
) -> Result<TrackerResponse, TrackerError> {
    let trackers: Vec<String> = if torrent_metadata.announce_list.is_empty() {
        vec![torrent_metadata.announce.clone()]
    } else {
        torrent_metadata.announce_list.clone()
    };

    let mut last_error = String::from("No trackers available");

    for tracker_url in &trackers {
        info!(tracker = %tracker_url, "Trying tracker");

        let result = try_single_tracker(tracker_url, torrent_metadata, peer_id, port).await;

        match result {
            Ok(response) if !response.peers().is_empty() => {
                info!(peer_count = response.peers().len(), "Found peers");
                return Ok(response);
            }
            Ok(_) => {
                last_error = "No peers returned".to_string();
                warn!(tracker = %tracker_url, "No peers available");
            }
            Err(e) => {
                last_error = e.to_string();
                warn!(tracker = %tracker_url, error = %e, "Tracker failed");
            }
        }
    }

    Err(TrackerError::TrackerFailure(format!(
        "All trackers failed. Last error: {}",
        last_error
    )))
}

/// This function attempts to contact a single tracker using the appropriate protocol (HTTP or UDP) based on the URL scheme.
/// It calls either `try_http_tracker` or `try_udp_tracker` depending on whether the tracker URL starts with "http://" or "udp://".
/// If the tracker URL uses an unsupported protocol, it returns a TrackerError indicating that the protocol is not supported.
async fn try_single_tracker(
    tracker_url: &str,
    torrent_metadata: &TorrentFile,
    peer_id: &str,
    port: u16,
) -> Result<TrackerResponse, TrackerError> {
    if tracker_url.starts_with("udp://") {
        try_udp_tracker(
            tracker_url,
            &torrent_metadata.info_hash,
            peer_id,
            port,
            torrent_metadata.total_size(),
        )
        .await
    } else if tracker_url.starts_with("http://") || tracker_url.starts_with("https://") {
        let torrent_clone = torrent_metadata.clone();
        let peer_id_clone = peer_id.to_string();
        let url_clone = tracker_url.to_string();

        tokio::task::spawn_blocking(move || {
            try_http_tracker(&url_clone, &torrent_clone, &peer_id_clone, port)
        })
        .await
        .map_err(|e| TrackerError::TaskJoin(e.to_string()))?
    } else {
        Err(TrackerError::UnsupportedProtocol(tracker_url.to_string()))
    }
}

/// This function attempts to contact a tracker using the HTTP protocol.
pub fn get_peers(
    torrent_metadata: &TorrentFile,
    peer_id: &str,
    port: u16,
) -> Result<TrackerResponse, TrackerError> {
    try_http_tracker(&torrent_metadata.announce, torrent_metadata, peer_id, port)
}

/// This function initiates a UDP tracker handshake by sending a connect request and receiving a connection ID.
pub async fn get_peers_udp(
    tracker_url: &str,
    info_hash: &[u8; 20],
    peer_id: &str,
    port: u16,
    left: i64,
) -> Result<TrackerResponse, TrackerError> {
    // The tracker URL is expected to start with "udp://". We strip this prefix to get the actual address of the tracker.
    let url = tracker_url
        .strip_prefix("udp://")
        .ok_or_else(|| TrackerError::UnsupportedProtocol(tracker_url.to_string()))?;

    // 0.0.0:0 means we bind to an ephemeral port on all interfaces. The actual local port will be assigned by the OS.
    let socket = UdpSocket::bind("0.0.0.0:0").await?;

    // We perform the UDP tracker handshake by sending a connect request to the tracker and waiting for a response that contains a connection ID.
    //connection ID is a unique identifier that the tracker assigns to the client for the duration of the session.
    // It is required for subsequent announce requests to the tracker.
    let connection_id = send_connect_request(&socket, url).await?;

    let peer_id_bytes: [u8; 20] = {
        let bytes = peer_id.as_bytes();
        let mut arr = [0u8; 20];
        let len = bytes.len().min(20);
        arr[..len].copy_from_slice(&bytes[..len]);
        arr
    };

    let peers = send_announce_request(
        &socket,
        url,
        connection_id,
        info_hash,
        &peer_id_bytes,
        port,
        0,
        0,
        // left is the amount of data (in bytes) that the client has left to download.
        // This is calculated as the total size of the torrent minus the amount of data already downloaded.
        left as u64,
    )
    .await?;

    Ok(TrackerResponse {
        interval: 1800,
        peers,
    })
}

/// This function attempts to contact a single tracker using Udp protocol.
/// It sends a connect request to the  udp tracker and waits for a response that contains a connection ID.
async fn send_connect_request(socket: &UdpSocket, tracker_addr: &str) -> Result<u64, TrackerError> {
    let mut buf = vec![0u8; 16];

    // The connect request consists of a fixed 8-byte protocol ID (0x41727101980),
    // a 4-byte action (0 for connect),
    // and a 4-byte transaction ID (randomly generated).
    // we use to_be_bytes() to convert the protocol ID and action into big-endian byte arrays
    // we generate a random transaction ID using rand::random::<u32>().
    buf[0..8].copy_from_slice(&0x41727101980u64.to_be_bytes());
    buf[8..12].copy_from_slice(&0u32.to_be_bytes());
    let transaction_id = rand::random::<u32>();
    buf[12..16].copy_from_slice(&transaction_id.to_be_bytes());

    // We send the connect request to the tracker using the UDP socket and wait for a response.
    // We use tokio::time::timeout to set a timeout for receiving the response,
    // we handle different error cases (e.g., timeout, invalid response format, or tracker error) by returning appropriate TrackerError variants.
    socket.send_to(&buf, tracker_addr).await?;

    let mut response = vec![0u8; 16];
    let result =
        tokio::time::timeout(Duration::from_secs(5), socket.recv_from(&mut response)).await;

    match result {
        Ok(Ok((len, _addr))) => {
            // The response to a connect request should be exactly 16 bytes long, containing the action, transaction ID, and connection ID.
            if len < 16 {
                return Err(TrackerError::InvalidResponse(format!(
                    "connect response too short: got {} bytes, expected 16",
                    len
                )));
            }

            // The response to a connect request should have an action of 0 (indicating a connect response)
            let action = u32::from_be_bytes([response[0], response[1], response[2], response[3]]);
            if action != 0 {
                return Err(TrackerError::InvalidResponse(format!(
                    "connect response has wrong action: got {}, expected 0",
                    action
                )));
            }

            //verify that the transaction ID in the response matches the one we sent in the request.
            // This is important to ensure that the response corresponds to our request
            //and is not a response to a different client's request.
            let response_transaction_id =
                u32::from_be_bytes([response[4], response[5], response[6], response[7]]);
            if response_transaction_id != transaction_id {
                return Err(TrackerError::InvalidResponse(format!(
                    "transaction ID mismatch: got {}, expected {}",
                    response_transaction_id, transaction_id
                )));
            }

            let mut connection_id_bytes = [0u8; 8];
            connection_id_bytes.copy_from_slice(&response[8..16]);

            // we used from_be_bytes to convert the connection ID from big-endian byte array to a u64 integer before returning it.
            Ok(u64::from_be_bytes(connection_id_bytes))
        }

        // we recieve response before timeout but response is an error, we return a UdpError with the details of the error.
        Ok(Err(e)) => Err(TrackerError::UdpError(e)),

        // if we do not receive a response before the timeout expires, we return a Timeout error.
        Err(_) => Err(TrackerError::Timeout),
    }
}

/// This struct represents anounce request packet that we send to the UDP tracker after successfully completing the connect handshake.
struct AnnounceRequest {
    connection_id: [u8; 8],
    action: [u8; 4],
    transaction_id: [u8; 4],
    info_hash: [u8; 20],
    peer_id: [u8; 20],
    downloaded: [u8; 8],
    left: [u8; 8],
    uploaded: [u8; 8],
    event: [u8; 4],
    ip_address: [u8; 4],
    key: [u8; 4],
    num_want: [u8; 4],
    port: [u8; 2],
}

impl AnnounceRequest {
    fn new(
        connection_id: u64,
        info_hash: &[u8; 20],
        peer_id: &[u8; 20],
        port: u16,
        uploaded: u64,
        downloaded: u64,
        left: u64,
    ) -> (Self, u32) {
        let transaction_id = rand::random::<u32>();

        (
            Self {
                connection_id: connection_id.to_be_bytes(),
                action: 1u32.to_be_bytes(),
                transaction_id: transaction_id.to_be_bytes(),
                info_hash: *info_hash,
                peer_id: *peer_id,
                downloaded: downloaded.to_be_bytes(),
                left: left.to_be_bytes(),
                uploaded: uploaded.to_be_bytes(),
                event: 2u32.to_be_bytes(),

                // this ip address field is set to 0, which tells the tracker to use the sender's IP address from the UDP packet as the client's IP address.
                ip_address: 0u32.to_be_bytes(),
                key: rand::random::<u32>().to_be_bytes(),

                //-1 means "Give me as many peers as you have" (unlimited)
                num_want: (-1i32).to_be_bytes(),

                // this port is different from the local temporary port we bound to for connect request.
                // This is the port that we are telling the tracker we are listening on for incoming peer connections.
                port: port.to_be_bytes(),
            },
            transaction_id,
        )
    }

    fn as_bytes(&self) -> Vec<u8> {
        let mut buf = Vec::with_capacity(98);
        buf.extend_from_slice(&self.connection_id);
        buf.extend_from_slice(&self.action);
        buf.extend_from_slice(&self.transaction_id);
        buf.extend_from_slice(&self.info_hash);
        buf.extend_from_slice(&self.peer_id);
        buf.extend_from_slice(&self.downloaded);
        buf.extend_from_slice(&self.left);
        buf.extend_from_slice(&self.uploaded);
        buf.extend_from_slice(&self.event);
        buf.extend_from_slice(&self.ip_address);
        buf.extend_from_slice(&self.key);
        buf.extend_from_slice(&self.num_want);
        buf.extend_from_slice(&self.port);
        buf
    }
}

#[allow(clippy::too_many_arguments)]

/// This function sends an announce request to the UDP tracker using the connection ID obtained from the connect handshake.
/// It return the list of peers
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
    let (request, transaction_id) = AnnounceRequest::new(
        connection_id,
        info_hash,
        peer_id,
        port,
        uploaded,
        downloaded,
        left,
    );

    socket.send_to(&request.as_bytes(), tracker_addr).await?;

    let mut response = vec![0u8; 2048];
    let result =
        tokio::time::timeout(Duration::from_secs(5), socket.recv_from(&mut response)).await;

    let len = match result {
        Ok(Ok((len, _addr))) => {
            if len < 20 {
                return Err(TrackerError::InvalidResponse(format!(
                    "announce response too short: got {} bytes, expected at least 20",
                    len
                )));
            }

            let action = u32::from_be_bytes([response[0], response[1], response[2], response[3]]);
            if action != 1 {
                if action == 3 {
                    let error_msg = String::from_utf8_lossy(&response[8..len]);
                    return Err(TrackerError::TrackerFailure(error_msg.to_string()));
                }
                return Err(TrackerError::InvalidResponse(format!(
                    "announce response has wrong action: got {}, expected 1",
                    action
                )));
            }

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

    //if len is exactly 20, it means the tracker responded with no peers, which is a valid response but indicates that there are currently no peers available for the torrent.
    // In this case, we return error
    if peers.is_empty() {
        return Err(TrackerError::InvalidPeerData(
            "No peers returned from tracker".into(),
        ));
    }

    Ok(peers)
}

#[cfg(test)]
mod tests;
