//! # Peer Protocol Implementation
//!
//! Implements the BitTorrent peer wire protocol (BEP 3).
//! Handles peer connections, message exchange, and piece downloading.

use bytes::{Buf, BufMut, BytesMut};
use futures::{SinkExt, StreamExt};
use manager::{Bitfield, PeerToManagerMsg, PieceJob, BLOCK_SIZE};
use std::io;
use thiserror::Error;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio_util::codec::{Decoder, Encoder, Framed};
use tracing::{debug, instrument, warn};

/// Errors that can occur during peer communication
#[derive(Error, Debug)]
pub enum PeerError {
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Invalid handshake: {0}")]
    InvalidHandshake(String),

    #[error("Info hash mismatch")]
    InfoHashMismatch,

    #[error("Connection closed")]
    ConnectionClosed,

    #[error("Peer choked us")]
    PeerChoked,

    #[error("Invalid message format")]
    InvalidMessage,

    #[error("Timeout waiting for block")]
    BlockTimeout,
}

#[cfg(test)]
mod tests;

/// BitTorrent protocol handshake message.
///
/// The handshake is the first message sent when connecting to a peer.
/// Format: <pstrlen><pstr><reserved><info_hash><peer_id>
/// Total: 68 bytes (1 + 19 + 8 + 20 + 20)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Handshake {
    lenpstr: u8,
    pstr: [u8; 19],
    reserved: [u8; 8],
    info_hash: [u8; 20],
    peer_id: [u8; 20],
}

impl Handshake {
    pub fn new(peer_id: &[u8; 20], info_hash: &[u8; 20]) -> Self {
        Handshake {
            lenpstr: 19,
            pstr: *b"BitTorrent protocol",
            reserved: [0; 8],
            info_hash: *info_hash,
            peer_id: *peer_id,
        }
    }

    pub fn into_bytes(&self) -> BytesMut {
        let mut bytes: BytesMut = BytesMut::with_capacity(68);
        bytes.put_u8(self.lenpstr);
        bytes.extend_from_slice(&self.pstr);
        bytes.extend_from_slice(&self.reserved);
        bytes.extend_from_slice(&self.info_hash);
        bytes.extend_from_slice(&self.peer_id);
        bytes
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, PeerError> {
        if bytes.len() != 68 {
            return Err(PeerError::InvalidHandshake(
                "Invalid handshake length".into(),
            ));
        }

        let pstrlen = bytes[0];
        if pstrlen != 19 {
            return Err(PeerError::InvalidHandshake(
                "Invalid protocol string length".into(),
            ));
        }

        let mut pstr = [0u8; 19];
        pstr.copy_from_slice(&bytes[1..20]);

        let mut reserved = [0u8; 8];
        reserved.copy_from_slice(&bytes[20..28]);

        let mut info_hash = [0u8; 20];
        info_hash.copy_from_slice(&bytes[28..48]);

        let mut peer_id = [0u8; 20];
        peer_id.copy_from_slice(&bytes[48..68]);

        Ok(Handshake {
            lenpstr: pstrlen,
            pstr,
            reserved,
            info_hash,
            peer_id,
        })
    }
}

/// Performs BitTorrent handshake with a peer.
///
/// # Handshake Process
/// 1. Connect to peer via TCP
/// 2. Send our handshake (68 bytes)
/// 3. Receive peer's handshake (68 bytes)
/// 4. Verify info_hash matches
///
/// # Arguments
/// * `peer_addr` - Peer's IP:port
/// * `info_hash` - Torrent identifier (must match)
/// * `peer_id` - Our 20-byte client ID
///
/// # Returns
/// Tuple of (TcpStream, peer's Handshake) on success
#[instrument(skip(info_hash, peer_id), fields(addr = %peer_addr))]
pub async fn perform_handshake(
    peer_addr: &str,
    info_hash: &[u8; 20],
    peer_id: &[u8; 20],
) -> Result<(TcpStream, Handshake), PeerError> {
    let mut stream = TcpStream::connect(peer_addr).await?;

    let my_handshake = Handshake::new(peer_id, info_hash);

    let handshake_bytes = my_handshake.into_bytes();

    stream.write_all(&handshake_bytes).await?;

    let mut response_bytes = [0u8; 68];

    stream.read_exact(&mut response_bytes).await?;

    let peer_handshake = Handshake::from_bytes(&response_bytes)?;

    if info_hash != &peer_handshake.info_hash {
        return Err(PeerError::InfoHashMismatch);
    }

    Ok((stream, peer_handshake))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub index: u32,
    pub begin: u32,
    pub length: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Piece {
    pub index: u32,
    pub begin: u32,
    pub block: Vec<u8>,
}

/// BitTorrent peer wire protocol messages (BEP 3).
///
/// # Message Format
/// Each message: <length><id><payload>
/// - length: 4 bytes (u32 big-endian, includes id + payload)
/// - id: 1 byte (message type 0-8)
/// - payload: variable
///
/// # Message Types
/// - Choke/Unchoke: Flow control (prevents download)
/// - Interested/NotInterested: Download intent
/// - Have: Announce piece completion
/// - Bitfield: Announce all available pieces
/// - Request: Request block download
/// - Piece: Deliver block data
/// - Cancel: Cancel pending request
pub enum PeerMessage {
    KeepAlive,
    Choke,
    Unchoke,
    Interested,
    NotInterested,
    Have(u32),
    Bitfield(Vec<u8>),
    Request(Request),
    Piece(Piece),
    Cancel(Request),
}

/// Tracks state of connection with a peer.
///
/// Maintains both our state and the peer's state according
/// to the BitTorrent protocol.
pub struct PeerState {
    /// Our state with respect to the peer.
    pub am_choking: bool,
    pub am_interested: bool,

    /// The peer's state with respect to us.
    pub peer_choking: bool,
    pub peer_interested: bool,

    /// The pieces the peer has advertised.
    pub bitfield: Bitfield,
}

impl PeerState {
    /// Creates a new PeerState with the default initial values.
    /// `num_pieces` is the total number of pieces in the torrent.
    pub fn new(num_pieces: usize) -> Self {
        // The bitfield vector must be large enough to hold all piece flags.
        let bitfield_len = num_pieces.div_ceil(8);
        Self {
            am_choking: true,
            am_interested: false,
            peer_choking: true,
            peer_interested: false,
            // We initialize the bitfield to all zeros, assuming the peer has no pieces
            // until they send us their actual bitfield message.
            bitfield: Bitfield(vec![0; bitfield_len]),
        }
    }
}

/// Tokio codec for encoding/decoding BitTorrent peer messages.
///
/// Handles framing of variable-length messages over TCP stream.
pub struct PeerCodec;

impl Decoder for PeerCodec {
    type Item = PeerMessage;
    type Error = std::io::Error;

    fn decode(&mut self, src: &mut BytesMut) -> Result<Option<Self::Item>, Self::Error> {
        if src.len() < 4 {
            return Ok(None);
        }

        let mut msg_len_bytes = &src[..4];
        let msg_len = msg_len_bytes.get_u32() as usize;

        if src.len() < 4 + msg_len {
            src.reserve(4 + msg_len - src.len());
            return Ok(None);
        }

        src.advance(4);

        if msg_len == 0 {
            return Ok(Some(PeerMessage::KeepAlive));
        }

        let msg_id = src.get_u8();

        let payload_len = msg_len - 1;

        let msg = match msg_id {
            0 => PeerMessage::Choke,
            1 => PeerMessage::Unchoke,
            2 => PeerMessage::Interested,
            3 => PeerMessage::NotInterested,
            4 => {
                let piece_index = src.get_u32();
                PeerMessage::Have(piece_index)
            }
            5 => {
                let bitfield = src.split_to(payload_len).to_vec();
                PeerMessage::Bitfield(bitfield)
            }
            6 => {
                let index = src.get_u32();
                let begin = src.get_u32();
                let len = src.get_u32();
                PeerMessage::Request(Request {
                    index,
                    begin,
                    length: len,
                })
            }
            7 => {
                let index = src.get_u32();
                let begin = src.get_u32();
                // Block is whatever is left in the payload
                let block = src.split_to(payload_len - 8).to_vec();
                PeerMessage::Piece(Piece {
                    index,
                    begin,
                    block,
                })
            }
            8 => {
                let index = src.get_u32();
                let begin = src.get_u32();
                let len = src.get_u32();
                PeerMessage::Cancel(Request {
                    index,
                    begin,
                    length: len,
                })
            }
            _ => {
                // Unknown ID: consume bytes to stay in sync
                src.advance(payload_len);
                return Err(io::Error::new(io::ErrorKind::InvalidData, "Unknown Opcode"));
            }
        };

        Ok(Some(msg))
    }
}

impl Encoder<PeerMessage> for PeerCodec {
    type Error = io::Error;

    fn encode(&mut self, item: PeerMessage, dst: &mut BytesMut) -> Result<(), Self::Error> {
        match item {
            // KeepAlive: Special case. Just 4 bytes of zeros.
            PeerMessage::KeepAlive => {
                dst.put_u32(0);
            }

            // Simple Messages (Length 1, Payload None)
            PeerMessage::Choke => {
                dst.put_u32(1);
                dst.put_u8(0);
            }
            PeerMessage::Unchoke => {
                dst.put_u32(1);
                dst.put_u8(1);
            }
            PeerMessage::Interested => {
                dst.put_u32(1);
                dst.put_u8(2);
            }
            PeerMessage::NotInterested => {
                dst.put_u32(1);
                dst.put_u8(3);
            }

            // Have: Payload is piece index (u32).
            // Length = 1 (ID) + 4 (u32) = 5
            PeerMessage::Have(piece_index) => {
                dst.put_u32(5);
                dst.put_u8(4);
                dst.put_u32(piece_index);
            }

            // Bitfield: Payload is the bitfield vector.
            // Length = 1 (ID) + vector length
            PeerMessage::Bitfield(bitfield) => {
                dst.put_u32(1 + bitfield.len() as u32);
                dst.put_u8(5);
                dst.extend_from_slice(&bitfield);
            }

            // Request: Payload is Index(u32) + Begin(u32) + Length(u32).
            // Length = 1 (ID) + 4 + 4 + 4 = 13
            PeerMessage::Request(req) => {
                dst.put_u32(13);
                dst.put_u8(6);
                dst.put_u32(req.index);
                dst.put_u32(req.begin);
                dst.put_u32(req.length);
            }

            // Piece: Payload is Index(u32) + Begin(u32) + Data(Vec<u8>).
            // Length = 1 (ID) + 4 + 4 + block length
            PeerMessage::Piece(piece) => {
                dst.put_u32(9 + piece.block.len() as u32);
                dst.put_u8(7);
                dst.put_u32(piece.index);
                dst.put_u32(piece.begin);
                dst.extend_from_slice(&piece.block);
            }

            // Cancel: Same payload structure as Request.
            // Length = 1 (ID) + 12 = 13
            PeerMessage::Cancel(req) => {
                dst.put_u32(13);
                dst.put_u8(8);
                dst.put_u32(req.index);
                dst.put_u32(req.begin);
                dst.put_u32(req.length);
            }
        }
        Ok(())
    }
}

pub struct PeerConnection {
    pub socket: Framed<TcpStream, PeerCodec>,
    pub state: PeerState,
}

impl PeerConnection {
    pub fn new(stream: TcpStream, num_pieces: usize) -> Self {
        Self {
            socket: Framed::new(stream, PeerCodec),
            state: PeerState::new(num_pieces),
        }
    }

    pub async fn connect(
        peer_addr: &str,
        info_hash: &[u8; 20],
        peer_id: &[u8; 20],
        num_pieces: usize,
    ) -> Result<(Self, Handshake), PeerError> {
        // perform handshake

        let (stream, peer_handshake) = perform_handshake(peer_addr, info_hash, peer_id).await?;

        // create PeerConnection struct

        let connection = PeerConnection::new(stream, num_pieces);

        Ok((connection, peer_handshake))
    }

    pub async fn next(&mut self) -> Option<Result<PeerMessage, io::Error>> {
        self.socket.next().await
    }

    pub async fn send(&mut self, msg: PeerMessage) -> Result<(), io::Error> {
        self.socket.send(msg).await
    }

    #[instrument(skip(self, manager_tx))]
    pub async fn run(
        &mut self,
        manager_tx: mpsc::Sender<PeerToManagerMsg>,
    ) -> Result<(), PeerError> {
        // Wait for bitfield
        loop {
            match self.next().await {
                Some(Ok(PeerMessage::Bitfield(bits))) => {
                    self.state.bitfield = Bitfield(bits);
                    debug!("Received bitfield");
                    break;
                }
                Some(Ok(_)) => continue,
                Some(Err(e)) => return Err(PeerError::Io(e)),
                None => return Err(PeerError::ConnectionClosed),
            }
        }

        // Send interested message
        self.send(PeerMessage::Interested).await?;
        self.state.am_interested = true;
        debug!("Sent Interested");

        // Wait for unchoke
        loop {
            match self.next().await {
                Some(Ok(PeerMessage::Unchoke)) => {
                    self.state.peer_choking = false;
                    debug!("Peer unchoked us");
                    break;
                }
                Some(Ok(_)) => continue,
                Some(Err(e)) => return Err(PeerError::Io(e)),
                None => return Err(PeerError::ConnectionClosed),
            }
        }

        // Main download loop
        loop {
            // Request job from manager
            let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();

            manager_tx
                .send(PeerToManagerMsg::RequestJob {
                    bitfield: self.state.bitfield.clone(),
                    reply_channel: reply_tx,
                })
                .await
                .map_err(|_| PeerError::ConnectionClosed)?;

            let job: Option<PieceJob> = reply_rx.await.map_err(|_| PeerError::ConnectionClosed)?;

            // If no job available, download is likely complete - exit gracefully
            let job = match job {
                Some(j) => j,
                None => {
                    // No more pieces to download
                    return Ok(());
                }
            };

            // Download the piece
            let piece_data = self.download_piece(&job).await?;

            // Submit piece to manager for verification
            let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();

            manager_tx
                .send(PeerToManagerMsg::SubmitPiece {
                    piece_index: job.piece_index,
                    data: piece_data,
                    reply_channel: reply_tx,
                })
                .await
                .map_err(|_| PeerError::ConnectionClosed)?;

            // Wait for verification result
            let _is_valid = reply_rx.await.map_err(|_| PeerError::ConnectionClosed)?;
        }
    }

    async fn download_piece(&mut self, job: &PieceJob) -> Result<Vec<u8>, PeerError> {
        // Buffer to collect all blocks
        let mut piece_data = Vec::with_capacity(job.piece_length as usize);

        // Start at the beginning of the piece
        let mut offset = 0u32;

        // Keep downloading until we have the whole piece
        while offset < job.piece_length {
            // Calculate how many bytes to request in this block
            // (last block might be smaller than BLOCK_SIZE)
            let block_size = std::cmp::min(BLOCK_SIZE, job.piece_length - offset);

            // Request this block from the peer
            let request = Request {
                index: job.piece_index,
                begin: offset,
                length: block_size,
            };

            self.send(PeerMessage::Request(request)).await?;

            // Wait for the peer to send us the block
            let block_data = self.wait_for_block(job.piece_index, offset).await?;

            // Add this block to our piece data
            piece_data.extend_from_slice(&block_data);

            // Move to the next block
            offset += block_size;
        }

        Ok(piece_data)
    }

    async fn wait_for_block(
        &mut self,
        expected_index: u32,
        expected_offset: u32,
    ) -> Result<Vec<u8>, PeerError> {
        // Add 30-second timeout to prevent infinite waiting
        let timeout = tokio::time::Duration::from_secs(30);
        let wait_future = async {
            loop {
                match self.next().await {
                    Some(Ok(PeerMessage::Piece(piece))) => {
                        // Check if this is the block we requested
                        if piece.index == expected_index && piece.begin == expected_offset {
                            return Ok(piece.block);
                        }
                        // Otherwise, ignore and keep waiting
                    }
                    Some(Ok(PeerMessage::Choke)) => {
                        self.state.peer_choking = true;
                        warn!("Peer choked us mid-download");
                        return Err(PeerError::PeerChoked);
                    }
                    Some(Ok(_)) => continue, // Ignore other messages
                    Some(Err(e)) => return Err(PeerError::Io(e)),
                    None => return Err(PeerError::ConnectionClosed),
                }
            }
        };

        match tokio::time::timeout(timeout, wait_future).await {
            Ok(result) => result,
            Err(_) => Err(PeerError::BlockTimeout),
        }
    }
}
