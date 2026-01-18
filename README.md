# BitCrab 🦀

**BitCrab** is a fully functional fast BitTorrent client Cli . It is being built from scratch in **Rust**.

## 🚧 Current Status
**Week 3:** Implement BitTorrent peer protocol

## 📁 Project Structure

```
bitcrab/
├── crates/
│   ├── bencode/      # Bencode format parser
│   ├── torrent/      # .torrent file parser
│   ├── tracker/      # Tracker communication (HTTP)
│   ├── peer/         # Peer protocol (TCP)
│   └── download/     # Download manager (async)
└── cli/              # Command-line interface
```

## 🎯 Goals & Roadmap

This project is structured around a 4-week development plan:

- [ ] **Week 1:** Parse `.torrent` files (Bencode) 
- [ ] **Week 2:** Contact trackers and get peer lists
- [x] **Week 3:** Implement BitTorrent peer protocol👈 *Currently working on this*
- [ ] **Week 4:** Download files from multiple peers
