# BitCrab 🦀

> A blazingly fast, lightweight BitTorrent client written in Rust

**BitCrab** is a high-performance command-line BitTorrent client built from the ground up in Rust. Engineered for speed, reliability, and simplicity—download your torrents with zero bloat.

## Why BitCrab?

🚀 **Lightning Fast** - Built on async Rust with Tokio for maximum concurrency  
⚡ **Zero Dependencies Overhead** - Lean architecture, no GUI bloat  
🔒 **Secure by Design** - SHA1 verification, bounds checking, and transaction validation  
🌐 **Multi-Tracker Support** - HTTP, HTTPS, and UDP trackers with automatic fallback  
📦 **Multi-File Ready** - Handles complex torrents with proper directory structures  

Perfect for servers, automation scripts, or anyone who prefers the elegance of the terminal.

---

## 🎯 Features

### Core Functionality
- ⚡ **Parallel Downloads** - Simultaneous connections to multiple peers for maximum throughput
- 🔄 **Smart Piece Selection** - Intelligent distribution and automatic requeuing on timeout
- ✅ **Integrity Verification** - SHA1 hash checking ensures every piece is perfect
- 🌐 **Robust Tracker Support** - HTTP/HTTPS and UDP protocols with fallback mechanisms
- 📂 **Multi-File Torrents** - Automatic directory structure creation and file splitting

### Reliability & Security
- 🛡️ **Transaction Validation** - Prevents spoofing and malicious responses
- ⏱️ **Timeout Handling** - Automatic detection and recovery from stalled peers
- 🔍 **Bounds Checking** - Protects against malformed data and out-of-bounds access
- 🎯 **Error Transparency** - Detailed diagnostics for troubleshooting

---

## 🚀 Quick Start

### Installation

Build from source:
```bash
git clone https://github.com/yourusername/bitcrab.git
cd bitcrab
cargo build --release
```

### Usage

Download a torrent:
```bash
./target/release/bitcrab path/to/file.torrent
```

That's it! BitCrab handles the rest—tracker communication, peer discovery, downloading, and verification.

### Example

```bash
$ ./target/release/bitcrab ubuntu-22.04.torrent
[INFO] Parsing torrent file...
[INFO] Contacting tracker...
[INFO] Connected to 47 peers
[INFO] Downloading 2048 pieces...
[INFO] Progress: 2048/2048 pieces complete
[INFO] Download complete! File saved: ubuntu-22.04.iso
```

---

## 🏗️ How It Works

BitCrab orchestrates the entire download process with minimal user intervention:

1. **📄 Parse Torrent** - Extracts metadata, tracker URLs, and piece hashes
2. **🔍 Discover Peers** - Contacts trackers (with automatic fallback) to find available peers
3. **🤝 Establish Connections** - Handshakes with peers and exchanges capabilities
4. **📦 Download Intelligently** - Distributes pieces across peers for optimal speed
5. **✅ Verify Integrity** - SHA1 validation ensures corrupted pieces are re-downloaded
6. **💾 Assemble Files** - Writes complete, verified data to disk

All happening concurrently with automatic error recovery and retry logic.

---

## 🛠️ Built With

- **Rust** - Memory safety and fearless concurrency
- **Tokio** - High-performance async runtime
- **Reqwest** - Modern HTTP client for tracker communication
- **SHA1** - Cryptographic verification
- **Custom Implementations** - Bencode parser, UDP tracker protocol, peer wire protocol

---

## 📦 Project Architecture

BitCrab is architected as a modular workspace for maintainability and clarity:

```
bitcrab/
├── crates/
│   ├── bitcrab-bencode/    # Bencode format encoder/decoder
│   ├── bitcrab-torrent/    # Torrent metainfo parser
│   ├── tracker/            # HTTP & UDP tracker client
│   ├── peer-protocol/      # BitTorrent peer wire protocol
│   └── manager/            # Download coordinator & file I/O
└── src/
    └── main.rs             # CLI entry point
```

Each crate is independently tested and can be used as a library.

---

## 🧪 Quality Assurance

BitCrab employs a comprehensive testing strategy:

- ✅ **Unit Tests** - Bencode parsing, torrent metadata, bitfield operations
- ✅ **Integration Tests** - End-to-end download validation with real torrents
- ✅ **Protocol Compliance** - Implements BEP 3 and BEP 15 specifications
- ✅ **Security Testing** - Transaction validation, bounds checking, timeout handling

---

## 🎓 Technical Details

### Protocol Support

**BEP 3 - The BitTorrent Protocol**
- Complete peer wire protocol implementation
- Message types: handshake, keep-alive, choke, unchoke, interested, have, bitfield, request, piece, cancel
- Block-level downloading (16KB blocks)

**BEP 15 - UDP Tracker Protocol**
- Connection handshake with magic constants
- Announce requests with cryptographic transaction IDs
- Compact binary peer list parsing
- Comprehensive error handling

### Performance Characteristics

- **Concurrency**: Async I/O with Tokio for non-blocking operations
- **Parallelism**: Multiple peer connections downloading simultaneously
- **Memory Efficiency**: Streams data directly to disk as pieces complete
- **Timeout Management**: 30-second block timeout with automatic requeuing

### Security Features

- SHA1 hash verification for every downloaded piece
- Transaction ID validation to prevent UDP spoofing
- Piece index bounds checking against malicious peers
- Response length validation before parsing
- Automatic peer disconnection on completion

---

## 🚧 Current Scope

BitCrab focuses on core downloading functionality. The following features are intentionally out of scope for this version:

- **Seeding** - BitCrab is download-only (leecher mode)
- **DHT** - Uses tracker-based peer discovery only
- **Magnet Links** - Requires `.torrent` files
- **Selective Downloads** - Downloads all files in a torrent

These design decisions keep BitCrab lightweight and focused on what it does best: fast, reliable downloads.

---
## 🤝 Contributing

Contributions are welcome! Whether it's bug reports, feature requests, or code contributions, feel free to open an issue or submit a pull request.

### Development Setup

```bash
# Clone the repository
git clone https://github.com/yourusername/bitcrab.git
cd bitcrab

# Run tests
cargo test

# Build in debug mode
cargo build

# Check code
cargo check
```

---

## 📝 License

This project is licensed under the MIT License - see the [LICENSE](LICENSE) file for details.

---

## 👨‍💻 Author

**Aniket Varma**

Built with 🦀 and a passion for systems programming.

---

## 🙏 Acknowledgments

- BitTorrent protocol specifications (BEP 3, BEP 15)
- The Rust community for excellent async tooling
- All the peers sharing their pieces

---

<div align="center">

**⭐ Star this repo if you find it useful! ⭐**

</div>
