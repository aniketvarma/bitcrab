# BitCrab

A command-line BitTorrent client written in Rust. Implements the peer wire protocol, bencode parsing, and both HTTP and UDP tracker support from scratch.

## Usage

```bash
cargo build --release
./target/release/bitcrab path/to/file.torrent
```

BitCrab contacts the tracker, connects to peers, downloads and verifies all pieces, then writes to disk.

## How it works

```
.torrent file
     │
     ▼
Parse torrent (name, piece hashes, tracker URLs)
     │
     ▼
Contact tracker ──► get list of peers (ip:port)
     │
     ▼
Spawn one task per peer ──────────────────────────────┐
     │                                                 │
     ▼                                                 ▼
TCP handshake                               DownloadManager (single task)
     │                                                 │
     ▼                                                 │
RequestJob ─────────────────────────────────► assign piece + mark in_progress
     │                                                 │
     ▼                                         (every 10s: move pieces
Download piece data                            stuck > 30s back to pending)
     │                                                 │
     ▼                                                 ▼
SubmitPiece ────────────────────────────────► verify SHA1
                                                       │
                                                ┌──────┴──────┐
                                              pass           fail
                                                │              │
                                             save it       back to pending

all pieces done ──► write to disk ──► exit
```

## What it does

- Downloads torrents from `.torrent` files
- Supports HTTP, HTTPS, and UDP trackers (falls back automatically if one fails)
- Connects to multiple peers concurrently
- Verifies each piece with SHA1 before saving
- Handles multi-file torrents with proper directory layout
- Requeues pieces from peers that stall or disconnect
- Automatically retries failed downloads (up to 3 attempts) with exponential backoff

## Protocols

**BEP 3 — Peer wire protocol**
Peers communicate over TCP. After a handshake that exchanges info hash and peer ID, they send messages like `bitfield` (what pieces you have), `request` (ask for a 16KB block), and `piece` (the actual data). BitCrab implements these to download piece by piece from multiple peers simultaneously.

**BEP 3 — Bencode**
The `.torrent` file format uses bencode — a simple encoding for strings, integers, lists, and dicts. BitCrab parses this from scratch to extract the tracker URLs, piece hashes, and file layout.

**BEP 15 — UDP tracker protocol**
Most trackers use UDP for efficiency. The protocol has two steps: a connect request (to get a connection ID) followed by an announce request (to get peers). Transaction IDs are used to match responses to requests and prevent spoofing.

## What it doesn't do

- No seeding — download only
- No DHT — needs a tracker
- No magnet links — needs a `.torrent` file
- No selective downloads — downloads everything

## Project structure

```
bitcrab/
├── crates/
│   ├── bitcrab-bencode/    # Bencode parser
│   ├── bitcrab-torrent/    # Torrent file parser
│   ├── tracker/            # HTTP & UDP tracker client
│   ├── peer-protocol/      # Peer wire protocol
│   └── manager/            # Download coordinator
└── src/
    └── main.rs
```

## Running tests

```bash
cargo test
```

## License

MIT
