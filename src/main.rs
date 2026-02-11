use bitcrab_torrent::TorrentFile;
use manager::DownloadManager;
use peer_protocol::PeerConnection;
use std::env;
use std::path::PathBuf;
use std::time::Duration;
use tracing::{debug, error, info, info_span, warn, Instrument};
use tracing_subscriber::EnvFilter;

/// Wrapper  around TorrentFile::from_file that adds logging before and after parsing.
fn load_torrent(path: PathBuf) -> Result<TorrentFile, Box<dyn std::error::Error>> {
    info!(path = %path.display(), "Parsing torrent file");
    // Parse the .torrent file into a TorrentFile struct.
    let torrent = TorrentFile::from_file(path)?;

    // Log basic torrent info for debugging.
    info!(
        name = %torrent.name,
        file_size = torrent.total_size(),
        piece_length = torrent.piece_length,
        num_pieces = torrent.pieces.len(),
        "Torrent loaded"
    );

    Ok(torrent)
}

/// Get peers from tracker. Uses Box<dyn Error> since tracker can fail in different ways.
async fn get_peers_from_tracker(
    torrent: &TorrentFile,
    peer_id: &str,
) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    info!("Contacting trackers");

    // Try all trackers in the torrent until one works.
    let tracker_response = tracker::get_peers_with_fallback(torrent, &peer_id, 6881).await?;

    if tracker_response.peers().is_empty() {
        Err("No peers available for this torrent".into())
    } else {
        // Convert peer structs to "ip:port" strings.
        let peers: Vec<String> = tracker_response
            .peers()
            .iter()
            .map(|p| format!("{}:{}", p.ip(), p.port()))
            .collect();
        info!(peer_count = peers.len(), "Found peers from tracker");
        Ok(peers)
    }
}

/// Download pieces from peers and write to disk. Uses Box<dyn Error> since manager, peers, and IO can all fail.
async fn download_and_save(
    torrent: &TorrentFile,
    peer_addresses: Vec<String>,
    peer_id: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    // Convert peer_id string to a fixed 20-byte array (BitTorrent protocol requires this).
    let peer_id_bytes: [u8; 20] = {
        let bytes = peer_id.as_bytes();
        let mut arr = [0u8; 20];
        let len = bytes.len().min(20);
        arr[..len].copy_from_slice(&bytes[..len]);
        arr
    };

    // Create the download manager and get a sender for peers to communicate with it.
    let (mut manager, manager_tx) = DownloadManager::new(
        torrent.pieces.len() as u32,
        torrent.piece_length as u32,
        torrent.total_size() as u64,
        torrent.pieces.clone(),
        std::path::PathBuf::from(&torrent.name),
        torrent.files.clone(),
    );

    // Run the manager on its own task so it can process messages concurrently.
    let manager_handle = tokio::spawn(async move {
        manager.run().await;
        manager
    });

    info!(peer_count = peer_addresses.len(), "Starting download");
    let mut tasks = vec![];

    // Spawn a task for each peer to download pieces concurrently.
    for peer_addr in peer_addresses {
        let manager_tx_clone = manager_tx.clone();
        let info_hash = torrent.info_hash;
        let peer_id_clone = peer_id_bytes;
        let num_pieces = torrent.pieces.len();

        let task = tokio::spawn(async move {
            // Each peer gets its own tracing span for cleaner logs.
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

    // Drop our copy of the sender so the manager knows when all peers are done.
    drop(manager_tx);

    // Wait for the manager to finish (all pieces downloaded or all peers gone).
    let manager_result = manager_handle.await;

    // Clean up any remaining peer tasks.
    for task in tasks {
        task.abort();
    }

    // Check final status.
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

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Initialize structured logging with env filter (default to "info" level).
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_target(false)
        .init();

    // Parse command line arguments.
    let args: Vec<String> = env::args().collect();

    // Expect exactly one argument: the torrent file path.
    if args.len() != 2 {
        error!(usage = %format!("Usage: {} <torrent_file>", args[0]), "Invalid arguments");
        std::process::exit(1);
    }

    let torrent_path = PathBuf::from(&args[1]);

    // Step 1: Load and parse the torrent file.
    let torrent = load_torrent(torrent_path)?;

    // Step 2: Generate a random peer ID for this client.
    let peer_id = tracker::generate_peer_id();

    // Step 3: Contact tracker and get a list of peers.
    let peers = get_peers_from_tracker(&torrent, &peer_id).await?;

    // Step 4: Download all pieces from peers and write to disk with retries.
    let max_retries = 3;
    for attempt in 1..=max_retries {
        info!(attempt, max_retries, "Download attempt starting");

        match download_and_save(&torrent, peers.clone(), &peer_id).await {
            Ok(()) => {
                info!("Download completed successfully");
                return Ok(());
            }
            Err(e) => {
                warn!(error = %e, attempt, "Download attempt failed");
                if attempt < max_retries {
                    info!(wait_secs = 5, "Waiting before retry");
                    tokio::time::sleep(Duration::from_secs(5)).await;
                }
            }
        }
    }

    Err("Failed to complete download after all retry attempts".into())
}
