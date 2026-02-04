//! # BitCrab - BitTorrent Client
//!
//! A simple BitTorrent client that downloads files from peers.
//! Supports both HTTP and UDP trackers.

use bitcrab_torrent::TorrentFile;
use manager::DownloadManager;
use peer_protocol::PeerConnection;
use std::env;
use std::path::PathBuf;

/// Main entry point for the BitCrab BitTorrent client.
///
/// # Usage
/// ```bash
/// bitcrab <torrent_file>
/// ```
///
/// # Workflow
/// 1. Parse the .torrent file to extract metadata
/// 2. Contact tracker(s) to get peer list
/// 3. Connect to multiple peers concurrently
/// 4. Download pieces in parallel from peers
/// 5. Verify each piece with SHA1 hash
/// 6. Write completed file to disk
#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = env::args().collect();

    if args.len() != 2 {
        eprintln!("Usage: {} <torrent_file>", args[0]);
        std::process::exit(1);
    }

    let torrent_path = PathBuf::from(&args[1]);

    // Parse torrent file
    println!("Parsing torrent file: {}", args[1]);
    let torrent = TorrentFile::from_file(torrent_path)?;

    println!("Torrent: {}", torrent.name);
    println!("File size: {} bytes", torrent.total_size());
    println!("Piece length: {} bytes", torrent.piece_length);
    println!("Number of pieces: {}", torrent.pieces.len());

    // Get peers from tracker with fallback support
    // Try each tracker in announce-list until one succeeds
    let peer_id = tracker::generate_peer_id();

    let tracker_response = {
        let mut last_error = String::new();
        let mut found_peers = None;

        // Build list of trackers to try (primary + fallbacks)
        let trackers_to_try = if torrent.announce_list.is_empty() {
            vec![torrent.announce.clone()]
        } else {
            torrent.announce_list.clone()
        };

        for tracker_url in &trackers_to_try {
            println!("\nContacting tracker: {}", tracker_url);

            let result = if tracker_url.starts_with("udp://") {
                tracker::get_peers_udp(
                    tracker_url,
                    &torrent.info_hash,
                    &peer_id,
                    6881,
                    torrent.total_size(),
                )
                .await
            } else if tracker_url.starts_with("http://") || tracker_url.starts_with("https://") {
                let torrent_clone = torrent.clone();
                let peer_id_clone = peer_id.clone();
                let tracker_url_clone = tracker_url.clone();

                tokio::task::spawn_blocking(move || {
                    // Temporarily update announce for this request
                    let mut temp_torrent = torrent_clone;
                    temp_torrent.announce = tracker_url_clone;
                    tracker::get_peers(&temp_torrent, &peer_id_clone, 6881)
                })
                .await
                .map_err(|e| tracker::TrackerError::TaskJoin(e.to_string()))?
            } else {
                Err(tracker::TrackerError::UnsupportedProtocol(
                    tracker_url.clone(),
                ))
            };

            match result {
                Ok(response) if !response.peers().is_empty() => {
                    println!("✓ Found {} peers", response.peers().len());
                    found_peers = Some(response);
                    break;
                }
                Ok(_) => {
                    last_error = "No peers returned".to_string();
                    println!("✗ No peers available");
                }
                Err(e) => {
                    last_error = e.to_string();
                    println!("✗ Error: {}", e);
                }
            }
        }

        found_peers.ok_or_else(|| {
            tracker::TrackerError::TrackerFailure(format!(
                "All trackers failed. Last error: {}",
                last_error
            ))
        })?
    };

    if tracker_response.peers().is_empty() {
        eprintln!("No peers available for this torrent");
        std::process::exit(1);
    }

    // Convert peer_id string to [u8; 20] safely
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
    );

    // Start manager and track completion
    let manager_handle = tokio::spawn(async move {
        manager.run().await;
        manager
    });

    // Connect to peers and start downloading
    println!("\nStarting download...\n");
    let mut tasks = vec![];

    for peer in tracker_response.peers() {
        let peer_addr = format!("{}:{}", peer.ip(), peer.port());
        let manager_tx_clone = manager_tx.clone();
        let info_hash = torrent.info_hash;
        let peer_id_clone = peer_id_bytes;
        let num_pieces = torrent.pieces.len();

        let task = tokio::spawn(async move {
            match PeerConnection::connect(&peer_addr, &info_hash, &peer_id_clone, num_pieces).await
            {
                Ok((mut conn, _handshake)) => {
                    println!("Connected to peer: {}", peer_addr);
                    if let Err(e) = conn.run(manager_tx_clone).await {
                        eprintln!("Peer {} error: {}", peer_addr, e);
                    }
                }
                Err(e) => {
                    eprintln!("Failed to connect to {}: {}", peer_addr, e);
                }
            }
        });

        tasks.push(task);
    }

    // Wait for all peers to finish
    for task in tasks {
        let _ = task.await;
    }

    // Drop manager_tx to signal completion
    drop(manager_tx);

    // Wait for manager and write file
    if let Ok(manager) = manager_handle.await {
        if manager.is_complete() {
            let output_path = std::path::Path::new(&torrent.name);
            match manager.write_to_file(output_path) {
                Ok(_) => println!("\n✅ Download complete! File saved: {}", torrent.name),
                Err(e) => eprintln!("\n❌ Failed to write file: {}", e),
            }
        } else {
            eprintln!("\n⚠️  Download incomplete");
        }
    }

    Ok(())
}
