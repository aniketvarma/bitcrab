//! # BitCrab - BitTorrent Client
//!
//! A simple BitTorrent client that downloads files from peers.
//! Supports both HTTP and UDP trackers.
//!
//! ## Workflow
//! 1. Load and parse `.torrent` file
//! 2. Contact tracker(s) to get peer list
//! 3. Connect to peers and download pieces in parallel
//! 4. Verify pieces with SHA1 hash and validate data length
//! 5. Write completed file(s) to disk (single-file or multi-file with directory structure)

use bitcrab_torrent::TorrentFile;
use manager::DownloadManager;
use peer_protocol::PeerConnection;
use std::env;
use std::path::PathBuf;
use tracing::{debug, error, info, info_span, warn, Instrument};
use tracing_subscriber::EnvFilter;

/// Load and parse a torrent file.
///
/// Reads a `.torrent` file and extracts metadata including
/// torrent name, file size, piece length, and piece hashes.
///
/// # Arguments
/// * `path` - Path to the `.torrent` file
///
/// # Returns
/// * `Ok(TorrentFile)` - Parsed torrent metadata
/// * `Err(...)` - If file doesn't exist or is malformed
fn load_torrent(path: PathBuf) -> Result<TorrentFile, Box<dyn std::error::Error>> {
    info!(path = %path.display(), "Parsing torrent file");
    let torrent = TorrentFile::from_file(path)?;

    info!(
        name = %torrent.name,
        file_size = torrent.total_size(),
        piece_length = torrent.piece_length,
        num_pieces = torrent.pieces.len(),
        "Torrent loaded"
    );

    Ok(torrent)
}

/// Get peer list from tracker with fallback support.
///
/// Contacts the tracker(s) to retrieve a list of peers.
/// If announce-list is available, tries each tracker until one succeeds.
///
/// # Arguments
/// * `torrent` - Torrent file with tracker URLs
/// * `peer_id` - Client's unique identifier (must be same for tracker and peers)
///
/// # Returns
/// * `Ok(peers)` - Vector of peer addresses
/// * `Err(...)` - If all trackers fail or no peers available
async fn get_peers_from_tracker(
    torrent: &TorrentFile,
    peer_id: &str,
) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    info!("Contacting trackers");

    let tracker_response = tracker::get_peers_with_fallback(torrent, &peer_id, 6881).await?;

    if tracker_response.peers().is_empty() {
        Err("No peers available for this torrent".into())
    } else {
        let peers: Vec<String> = tracker_response
            .peers()
            .iter()
            .map(|p| format!("{}:{}", p.ip(), p.port()))
            .collect();
        info!(peer_count = peers.len(), "Found peers from tracker");
        Ok(peers)
    }
}

/// Download and save the torrent to disk.
///
/// Connects to peers, downloads pieces in parallel, verifies them,
/// and writes the completed file(s) to disk.
/// For multi-file torrents, creates directory structure and splits data across files.
///
/// # Arguments
/// * `torrent` - Torrent metadata (info hash, piece hashes, file info, etc.)
/// * `peer_addresses` - List of peer addresses to connect to
/// * `peer_id` - Client's unique identifier (must be same for tracker and peers)
///
/// # Returns
/// * `Ok(())` - If download completes successfully and file(s) written
/// * `Err(...)` - If download fails or file write fails
async fn download_and_save(
    torrent: &TorrentFile,
    peer_addresses: Vec<String>,
    peer_id: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    // Convert peer_id to bytes (required by peer protocol)
    let peer_id_bytes: [u8; 20] = {
        let bytes = peer_id.as_bytes();
        let mut arr = [0u8; 20];
        let len = bytes.len().min(20);
        arr[..len].copy_from_slice(&bytes[..len]);
        arr
    };

    // Create download manager
    let (mut manager, manager_tx) = DownloadManager::new(
        torrent.pieces.len() as u32,
        torrent.piece_length as u32,
        torrent.total_size() as u64,
        torrent.pieces.clone(),
        std::path::PathBuf::from(&torrent.name),
        torrent.files.clone(),
    );

    // Start manager background task
    let manager_handle = tokio::spawn(async move {
        manager.run().await;
        manager
    });

    // Connect to all peers and start downloading
    info!(peer_count = peer_addresses.len(), "Starting download");
    let mut tasks = vec![];

    for peer_addr in peer_addresses {
        let manager_tx_clone = manager_tx.clone();
        let info_hash = torrent.info_hash;
        let peer_id_clone = peer_id_bytes;
        let num_pieces = torrent.pieces.len();

        let task = tokio::spawn(async move {
            let span = info_span!("peer", addr = %peer_addr);
            async {
                match PeerConnection::connect(&peer_addr, &info_hash, &peer_id_clone, num_pieces)
                    .await
                {
                    Ok((mut conn, _handshake)) => {
                        info!("Connected");
                        if let Err(e) = conn.run(manager_tx_clone).await {
                            warn!(error = %e, "Peer session ended with error");
                        }
                    }
                    Err(e) => {
                        debug!(error = %e, "Failed to connect");
                    }
                }
            }
            .instrument(span)
            .await
        });

        tasks.push(task);
    }

    // Drop our copy of manager_tx so manager can exit when done
    drop(manager_tx);

    // Wait for manager to complete (don't wait for all peer tasks)
    let manager_result = manager_handle.await;

    // Abort remaining peer tasks since download is complete
    for task in tasks {
        task.abort();
    }

    // Check if download completed successfully
    if let Ok(manager) = manager_result {
        if manager.is_complete() {
            if manager.file_written_successfully() {
                Ok(())
            } else {
                error!("Download completed but file write FAILED");
                Err("File could not be written to disk".into())
            }
        } else {
            warn!("Download incomplete");
            Err("Download did not complete all pieces".into())
        }
    } else {
        Err("Manager task panicked".into())
    }
}

/// Main entry point for the BitCrab BitTorrent client.
///
/// # Usage
/// ```bash
/// bitcrab <torrent_file>
/// ```
///
/// Orchestrates the entire download workflow:
/// 1. Load torrent metadata
/// 2. Get peers from tracker(s)
/// 3. Download and verify all pieces in parallel
/// 4. Write file(s) to disk (single or multi-file)
/// 5. Exit cleanly after completion
#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Initialize structured logging
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_target(false)
        .init();

    let args: Vec<String> = env::args().collect();

    if args.len() != 2 {
        error!(usage = %format!("Usage: {} <torrent_file>", args[0]), "Invalid arguments");
        std::process::exit(1);
    }

    let torrent_path = PathBuf::from(&args[1]);

    // Step 1: Load torrent
    let torrent = load_torrent(torrent_path)?;

    // Step 2: Generate peer_id once (used by both tracker and peers)
    let peer_id = tracker::generate_peer_id();

    // Step 3: Get peers from tracker(s)
    let peers = get_peers_from_tracker(&torrent, &peer_id).await?;

    // Step 4: Download and save
    download_and_save(&torrent, peers, &peer_id).await?;

    Ok(())
}
