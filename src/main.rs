use bitcrab_torrent::TorrentFile;
use manager::{DownloadManager};
use peer_protocol::PeerConnection;
use std::env;
use std::path::PathBuf;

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
    
    // Get peers from tracker
    println!("\nContacting tracker: {}", torrent.announce);
    let peer_id = tracker::generate_peer_id();
    
    let tracker_response = if torrent.announce.starts_with("udp://") {
        // UDP tracker (async)
        tracker::get_peers_udp(
            &torrent.announce,
            &torrent.info_hash,
            &peer_id,
            6881,
            torrent.total_size(),
        )
        .await?
    } else if torrent.announce.starts_with("http://") || torrent.announce.starts_with("https://") {
        // HTTP tracker (blocking, run in separate thread)
        let torrent_clone = torrent.clone();
        let peer_id_clone = peer_id.clone();
        tokio::task::spawn_blocking(move || {
            tracker::get_peers(&torrent_clone, &peer_id_clone, 6881)
        })
        .await
        .map_err(|e| format!("Task join error: {}", e))??
    } else {
        eprintln!("Error: Unsupported tracker protocol");
        std::process::exit(1);
    };
    
    println!("Found {} peers", tracker_response.peers().len());
    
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
            match PeerConnection::connect(
                &peer_addr,
                &info_hash,
                &peer_id_clone,
                num_pieces,
            ).await {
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
