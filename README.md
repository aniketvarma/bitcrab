# BitCrab 🦀

**BitCrab** is a functional BitTorrent client CLI built from scratch in **Rust**. It implements the core BitTorrent protocol (BEP 3) for downloading files from peers.

## ✨ Features

- 📄 Parse `.torrent` files (Bencode format)
- 🔍 Communicate with HTTP and UDP trackers (BEP 15)
- 🌐 Support for `announce-list` fallback with automatic retry
- 🤝 Connect to peers using BitTorrent protocol
- 📦 Download pieces in parallel from multiple peers
- ✅ Verify downloaded pieces with SHA1 hashing
- 🔄 Automatic piece distribution across peer workers
- ⏱️ Timeout detection and piece requeuing
- 💾 Write completed downloads to disk
- � Multi-file torrent support with directory structure creation
- �🔒 Security validations (transaction IDs, response validation)
- 🎯 Detailed error reporting for debugging tracker/protocol issues

## 🚀 Quick Start

### Build

```bash
cargo build --release
```

### Run

```bash
cargo run --release <path/to/torrent/file>
```

## 📁 Project Structure

```
bitcrab/
├── crates/
│   ├── bitcrab-bencode/    # Bencode format parser
│   ├── bitcrab-torrent/    # .torrent file parser
│   ├── tracker/            # Tracker communication (HTTP & UDP)
│   ├── peer-protocol/      # Peer protocol implementation
│   └── manager/            # Download manager (piece distribution & file I/O)
└── src/
    └── main.rs             # CLI application
```

## 🏗️ Architecture

### Core Components

- **Bencode Parser**: Decodes `.torrent` files into structured data
- **Tracker Client**: Contacts trackers to get peer lists
- **Download Manager**: Coordinates piece downloads across multiple peers
- **Peer Connection**: Handles BitTorrent protocol handshake and messaging
- **Piece Verification**: Validates downloaded pieces using SHA1 hashes

### How It Works

1. **Parse torrent**: Extract metadata (announce URLs, info hash, pieces) from `.torrent` file
2. **Contact trackers**: Try primary tracker, fallback to announce-list if needed
   - Supports HTTP/HTTPS (BEP 3) and UDP (BEP 15) protocols
   - Validates responses and provides detailed error messages
3. **Handshake with peers**: Connect to peers from tracker response
4. **Piece assignment**: Manager distributes pieces to available peers based on their bitfield
5. **Download blocks**: Each peer downloads pieces block-by-block (16KB blocks)
6. **Verify pieces**: SHA1 hash validation for each completed piece
   - Piece index bounds checking to prevent malicious data
   - Data length validation before hashing
   - Invalid pieces automatically requeued
7. **Retry mechanism**: Automatic timeout detection and piece requeuing (30-second timeout per block)
8. **Write to disk**: Save completed file(s) when all pieces downloaded and verified
   - Single-file: writes all pieces to one file
   - Multi-file: creates directory structure and splits pieces across files

## 🧪 Testing Strategy

This project focuses on integration testing through actual torrent downloads.
Unit tests are included for:
- Bencode encoding/decoding (`bitcrab-bencode`)
- Torrent file parsing (`bitcrab-torrent`)
- Tracker response parsing (`tracker`)
- Bitfield operations (`manager`)

Complex async networking and state management are verified through
end-to-end testing with real torrents.

## 🛠️ Technologies

- **Rust** - Systems programming language
- **Tokio** - Async runtime for concurrent networking
- **SHA1** - Cryptographic hashing for piece verification
- **Reqwest** - HTTP client for tracker communication
- **Thiserror** - Ergonomic error handling
- **Tokio-util** - Codec utilities for framed message parsing

## 📚 BitTorrent Protocol Implementation

Implements core features from:
- **BEP 3**: The BitTorrent Protocol Specification (HTTP trackers, peer protocol)
- **BEP 15**: UDP Tracker Protocol
  - Connection handshake with magic constant
  - Announce requests with transaction ID validation
  - Binary peer list parsing (compact format)
  - Error response handling (action=3)
- **Peer Wire Protocol**:
  - Handshake with info hash verification
  - Keep-alive, choke/unchoke, interested/not interested
  - Have, bitfield, request, piece, cancel messages
- **Security & Validation**:
  - Transaction ID verification to prevent spoofing
  - Response length validation before parsing
  - SHA1 hash verification for all downloaded pieces
  - Piece index bounds checking to prevent out-of-bounds access
  - Piece data length validation before hashing
  - Timeout handling for stalled downloads (30s per block, 10s requeue check)
  - Automatic abort of peer connections when download completes


## 📝 License

MIT

## 👤 Author

Aniket Varma
