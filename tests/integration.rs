use std::path::PathBuf;

use bitcrab_torrent::TorrentFile;
use manager::DownloadManager;
use peer_protocol::PeerConnection;
use tempfile::TempDir;

const UBUNTU_TORRENT_URL: &str =
    "https://releases.ubuntu.com/noble/ubuntu-24.04.3-desktop-amd64.iso.torrent";

const SINTEL_TORRENT_URL: &str = "https://webtorrent.io/torrents/sintel.torrent";

async fn fetch_torrent(url: &str, dir: &std::path::Path) -> PathBuf {
    let resp = reqwest::get(url)
        .await
        .expect("HTTP GET for .torrent failed");
    assert!(
        resp.status().is_success(),
        "Non-200 status fetching torrent: {}",
        resp.status()
    );
    let bytes = resp.bytes().await.expect("Failed to read .torrent body");
    let filename = url.rsplit('/').next().unwrap_or("test.torrent");
    let path = dir.join(filename);
    std::fs::write(&path, &bytes).expect("Failed to write .torrent to disk");
    path
}

fn peer_id_to_bytes(peer_id: &str) -> [u8; 20] {
    let mut arr = [0u8; 20];
    let b = peer_id.as_bytes();
    let len = b.len().min(20);
    arr[..len].copy_from_slice(&b[..len]);
    arr
}

#[tokio::test]
#[ignore]
async fn test_parse_real_torrent_file() {
    let tmp = TempDir::new().unwrap();
    let path = fetch_torrent(UBUNTU_TORRENT_URL, tmp.path()).await;

    let torrent = TorrentFile::from_file(path).expect("Should parse a real Ubuntu torrent");

    assert!(!torrent.name.is_empty(), "name must not be empty");
    assert!(torrent.piece_length > 0, "piece_length must be positive");
    assert!(!torrent.pieces.is_empty(), "piece hashes must exist");
    assert!(torrent.total_size() > 0, "total_size must be positive");
    assert!(!torrent.announce.is_empty(), "announce URL must exist");
    assert_eq!(torrent.info_hash.len(), 20, "info_hash must be 20 bytes");

    let expected_pieces =
        (torrent.total_size() as f64 / torrent.piece_length as f64).ceil() as usize;
    assert_eq!(
        torrent.pieces.len(),
        expected_pieces,
        "piece count should match ceil(total_size / piece_length)"
    );
}

#[tokio::test]
#[ignore]
async fn test_tracker_returns_peers() {
    let tmp = TempDir::new().unwrap();
    let path = fetch_torrent(SINTEL_TORRENT_URL, tmp.path()).await;
    let torrent = TorrentFile::from_file(path).unwrap();

    let peer_id = tracker::generate_peer_id();
    assert_eq!(peer_id.len(), 20, "peer_id must be exactly 20 chars");

    let response = tracker::get_peers_with_fallback(&torrent, &peer_id, 6881)
        .await
        .expect("at least one tracker should respond");

    assert!(
        !response.peers().is_empty(),
        "Ubuntu torrent should always have active seeders"
    );
    assert!(
        response.interval() > 0,
        "tracker interval should be positive"
    );

    println!(
        "Tracker returned {} peers (re-announce in {}s)",
        response.peers().len(),
        response.interval()
    );
}

#[tokio::test]
#[ignore]
async fn test_peer_handshake() {
    let tmp = TempDir::new().unwrap();
    let path = fetch_torrent(SINTEL_TORRENT_URL, tmp.path()).await;
    let torrent = TorrentFile::from_file(path).unwrap();

    let peer_id = tracker::generate_peer_id();
    let pid_bytes = peer_id_to_bytes(&peer_id);

    let response = tracker::get_peers_with_fallback(&torrent, &peer_id, 6881)
        .await
        .expect("tracker should respond");
    assert!(!response.peers().is_empty(), "need at least one peer");

    let peers: Vec<String> = response
        .peers()
        .iter()
        .map(|p| format!("{}:{}", p.ip(), p.port()))
        .collect();

    let mut handshake_ok = false;
    for addr in peers.iter().take(10) {
        match tokio::time::timeout(
            std::time::Duration::from_secs(10),
            PeerConnection::connect(addr, &torrent.info_hash, &pid_bytes, torrent.pieces.len()),
        )
        .await
        {
            Ok(Ok((_conn, _handshake))) => {
                println!("Handshake succeeded with peer {addr}");
                handshake_ok = true;
                break;
            }
            Ok(Err(e)) => {
                println!("Peer {addr} rejected handshake: {e}");
            }
            Err(_) => {
                println!("Peer {addr} timed out");
            }
        }
    }

    assert!(
        handshake_ok,
        "should complete a handshake with at least one peer"
    );
}

#[tokio::test]
#[ignore]
async fn test_download_public_domain_torrent() {
    let torrent_url = std::env::var("BITCRAB_TEST_TORRENT_URL")
        .unwrap_or_else(|_| SINTEL_TORRENT_URL.to_string());

    let torrent_dir = TempDir::new().unwrap();
    let output_dir = TempDir::new().unwrap();

    let torrent_path = fetch_torrent(&torrent_url, torrent_dir.path()).await;
    let torrent = TorrentFile::from_file(torrent_path).expect("failed to parse .torrent");
    let peer_id = tracker::generate_peer_id();
    let pid_bytes = peer_id_to_bytes(&peer_id);

    println!(
        "Torrent : {}\nSize    : {} bytes ({:.1} MB)\nPieces  : {} x {} bytes",
        torrent.name,
        torrent.total_size(),
        torrent.total_size() as f64 / 1_048_576.0,
        torrent.pieces.len(),
        torrent.piece_length,
    );

    let tracker_resp = tracker::get_peers_with_fallback(&torrent, &peer_id, 6881)
        .await
        .expect("tracker should return peers");
    let peers: Vec<String> = tracker_resp
        .peers()
        .iter()
        .map(|p| format!("{}:{}", p.ip(), p.port()))
        .collect();
    assert!(!peers.is_empty(), "need at least one seeder");
    println!("Peers   : {}", peers.len());

    let output_path = output_dir.path().join(&torrent.name);
    let (mut manager, manager_tx) = DownloadManager::new(
        torrent.pieces.len() as u32,
        torrent.piece_length as u32,
        torrent.total_size() as u64,
        torrent.pieces.clone(),
        output_path.clone(),
        torrent.files.clone(),
    );

    let manager_handle = tokio::spawn(async move {
        manager.run().await;
        manager
    });

    let mut tasks = Vec::with_capacity(peers.len());
    for addr in peers {
        let tx = manager_tx.clone();
        let info_hash = torrent.info_hash;
        let pid = pid_bytes;
        let num_pieces = torrent.pieces.len();

        tasks.push(tokio::spawn(async move {
            if let Ok((mut conn, _hs)) =
                PeerConnection::connect(&addr, &info_hash, &pid, num_pieces).await
            {
                let _ = conn.run(tx).await;
            }
        }));
    }

    drop(manager_tx);

    let timeout = std::time::Duration::from_secs(600);
    let mgr = tokio::time::timeout(timeout, manager_handle)
        .await
        .expect("download timed out — increase timeout or use a smaller torrent")
        .expect("manager task panicked");

    for t in &tasks {
        t.abort();
    }

    assert!(mgr.is_complete(), "all pieces must be downloaded");
    assert!(
        mgr.file_written_successfully(),
        "file(s) must be written to disk"
    );
    assert!(
        output_path.exists(),
        "output path must exist on disk: {}",
        output_path.display()
    );

    if torrent.files.is_none() {
        let meta =
            std::fs::metadata(&output_path).expect("should be able to stat the downloaded file");
        assert_eq!(
            meta.len(),
            torrent.total_size() as u64,
            "downloaded file size must match torrent metadata"
        );
    } else {
        assert!(
            output_path.is_dir(),
            "multi-file torrent should produce a directory"
        );
    }

    println!("Download complete and verified.");
}
