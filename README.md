# BitCrab 🦀

**BitCrab** is a functional BitTorrent client CLI built from scratch in **Rust**. It implements the core BitTorrent protocol (BEP 3) for downloading files from peers.

## ✨ Features

- 📄 Parse `.torrent` files (Bencode format)
- 🔍 Communicate with HTTP and UDP trackers (BEP 15)
- 🌐 Support for `announce-list` fallback
- 🤝 Connect to peers using BitTorrent protocol
- 📦 Download pieces in parallel from multiple peers
- ✅ Verify downloaded pieces with SHA1 hashing
- 🔄 Automatic piece distribution across peer workers
- ⏱️ Timeout detection and piece requeuing
- 💾 Write completed downloads to disk
- 🔒 Security validations (transaction IDs, buffer checks)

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

1. Parse the `.torrent` file to extract metadata
2. Contact the tracker (HTTP or UDP) to get list of available peers
3. Connect to peers and perform protocol handshake
4. Manager assigns pieces to available peers
5. Each peer downloads pieces block-by-block (16KB blocks)
6. Verify each piece with SHA1 hash
7. Retry failed pieces automatically
8. Write completed file to disk when all pieces downloaded

## 🧪 Testing Strategy

This project focuses on integration testing through actual torrent downloads.
Unit tests are included for:
- Bencode encoding/decoding (`bitcrab-bencode`)
- Torrent file parsing (`bitcrab-torrent`)
- Tracker communication (`tracker`)

Complex async networking and state management are verified through
end-to-end testing with real torrents.

## 🛠️ Technologies

- **Rust** - Systems programming language
- **Tokio** - Async runtime for concurrent networking
- **SHA1** - Cryptographic hashing for piece verification
- **Reqwest** - HTTP client for tracker communication

## 📚 BitTorrent Protocol Implementation

Implements core features from:
- **BEP 3**: The BitTorrent Protocol Specification
- **BEP 15**: UDP Tracker Protocol
- Peer handshake and message exchange
- Piece selection and download
- Multi-peer coordination
- Timeout handling and piece requeuing


## 📝 License

MIT

## 👤 Author

Aniket Varma
