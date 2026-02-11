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

#[derive(Error, Debug)]

/// Represents various errors that can occur during peer communication and message handling in the BitTorrent protocol implementation.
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

#[derive(Debug, Clone, PartialEq, Eq)]

/// Handshake struct represents the structure of the handshake message exchanged between peers in the BitTorrent protocol.
pub struct Handshake {
    // The length of the protocol string, which is always 19 for the standard BitTorrent protocol.
    lenpstr: u8,

    // The protocol string itself, which is "BitTorrent protocol" in ASCII.
    pstr: [u8; 19],

    // Reserved bytes for future use, typically set to zero.
    reserved: [u8; 8],

    // The info hash of the torrent, which is a 20-byte SHA-1 hash of the torrent's info dictionary.
    // This is used to identify the torrent and ensure that peers are sharing the same file.
    info_hash: [u8; 20],

    // The peer ID, which is a 20-byte string used to identify the client to other peers.
    peer_id: [u8; 20],
}

impl Handshake {
    /// Creates a new Handshake instance with the given peer ID and info hash,
    /// initializing the protocol string and reserved bytes according to the BitTorrent protocol specifications.
    pub fn new(peer_id: &[u8; 20], info_hash: &[u8; 20]) -> Self {
        Handshake {
            lenpstr: 19,
            pstr: *b"BitTorrent protocol",
            reserved: [0; 8],
            info_hash: *info_hash,
            peer_id: *peer_id,
        }
    }

    /// Converts the Handshake instance into a BytesMut buffer suitable for transmission over a network.
    pub fn into_bytes(&self) -> BytesMut {
        let mut bytes: BytesMut = BytesMut::with_capacity(68);
        bytes.put_u8(self.lenpstr);
        bytes.extend_from_slice(&self.pstr);
        bytes.extend_from_slice(&self.reserved);
        bytes.extend_from_slice(&self.info_hash);
        bytes.extend_from_slice(&self.peer_id);
        bytes
    }

    /// Parses a Handshake instance from a given byte slice, validating the length and structure of the handshake message.
    /// Returns a Result containing the Handshake instance if successful, or a PeerError if the handshake is invalid.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, PeerError> {
        // The handshake message must be exactly 68 bytes long
        if bytes.len() != 68 {
            return Err(PeerError::InvalidHandshake(
                "Invalid handshake length".into(),
            ));
        }

        let pstrlen = bytes[0];

        // Protocol string length must be 19 for standard BitTorrent.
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

#[instrument(skip(info_hash, peer_id), fields(addr = %peer_addr))]
/// Performs the handshake with a peer, ensuring the info hash matches and returning the established TCP stream and handshake.
pub async fn perform_handshake(
    peer_addr: &str,
    info_hash: &[u8; 20],
    peer_id: &[u8; 20],
) -> Result<(TcpStream, Handshake), PeerError> {
    // connecting to the peer's TCP address
    debug!("Connecting to peer");
    let mut stream = TcpStream::connect(peer_addr).await?;

    // creating our handshake message with the provided peer ID and info hash

    let my_handshake = Handshake::new(peer_id, info_hash);

    // converting the handshake message into bytes for transmission

    let handshake_bytes = my_handshake.into_bytes();

    // sending the handshake message to the peer
    stream.write_all(&handshake_bytes).await?;
    debug!("Sent handshake, waiting for response");

    let mut response_bytes = [0u8; 68];

    stream.read_exact(&mut response_bytes).await?;
    debug!("Received handshake response");

    let peer_handshake = Handshake::from_bytes(&response_bytes)?;

    if info_hash != &peer_handshake.info_hash {
        return Err(PeerError::InfoHashMismatch);
    }

    Ok((stream, peer_handshake))
}

#[derive(Debug, Clone, PartialEq, Eq)]

///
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

/// Represents the state of a peer connection
pub struct PeerState {
    /// Whether we are currently choking the peer (i.e., not sending them pieces)
    pub am_choking: bool,
    /// Whether we are currently interested in the peer's pieces
    pub am_interested: bool,

    /// Whether the peer is currently choking us (i.e., not sending us pieces)
    pub peer_choking: bool,
    /// Whether the peer is currently interested in our pieces
    pub peer_interested: bool,

    /// The bitfield representing which pieces the peer has available for download
    pub bitfield: Bitfield,
}

impl PeerState {
    /// Creates a new PeerState with the given number of pieces, initializing the bitfield and default states for choking and interest.
    /// The bitfield is initialized to all zeros, indicating that the peer has no pieces available until we receive a bitfield message from them.
    /// The choking and interested states are set to their default values, with us choking the peer and not being interested until we receive messages that change these states.
    pub fn new(num_pieces: usize) -> Self {
        let bitfield_len = num_pieces.div_ceil(8);
        Self {
            am_choking: true,
            am_interested: false,
            peer_choking: true,
            peer_interested: false,
            bitfield: Bitfield(vec![0; bitfield_len]),
        }
    }
}

/// PeerCodec is a object that implements the Encoder and Decoder traits for encoding and decoding PeerMessage instances to and from byte streams according to the BitTorrent protocol specifications.
///  It handles the serialization and deserialization of messages, ensuring that they are correctly formatted for transmission over a network connection between peers.
pub struct PeerCodec;

impl Decoder for PeerCodec {
    type Item = PeerMessage;
    type Error = std::io::Error;

    // src is a buffer that contains the raw bytes received from the peer.
    // src is automatically created by the Framed object that wraps the TcpStream, and it accumulates incoming data until a complete message can be decoded according to the protocol specifications.
    fn decode(&mut self, src: &mut BytesMut) -> Result<Option<Self::Item>, Self::Error> {
        if src.len() < 4 {
            return Ok(None);
        }

        let mut msg_len_bytes = &src[..4];

        // we do not have to worry about little-endian vs big-endian here because the BitTorrent protocol specifies that all integers are in big-endian format, and the get_u32 method from the bytes crate reads integers in big-endian order by default.
        // Therefore, we can directly use get_u32 without any additional handling for endianness. This applies to all multi-byte integers.
        let msg_len = msg_len_bytes.get_u32() as usize;

        // not enough data to read the full message, so we reserve more space and wait for more data to arrive before trying to decode again
        if src.len() < 4 + msg_len {
            src.reserve(4 + msg_len - src.len());
            return Ok(None);
        }

        // we have enough data to read the full message, so we can advance the buffer to consume the length prefix and then read the message ID and payload according to the protocol specifications
        src.advance(4);

        // A message length of 0 indicates a keep-alive message, which has no payload and is used to maintain the connection between peers.
        // We can return a PeerMessage::KeepAlive variant in this case without needing to read any further data from the buffer.
        if msg_len == 0 {
            return Ok(Some(PeerMessage::KeepAlive));
        }

        // again we do not have to worry about endianness here because the get_u8 method reads a single byte, which is not affected by endianness.
        let msg_id = src.get_u8();

        //  msg_len = payload_len + 1 (for the message ID byte)
        let payload_len = msg_len - 1;

        // returning the appropriate PeerMessage variant based on the message ID and payload, following the structure defined by the BitTorrent protocol for each message type.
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
            PeerMessage::KeepAlive => {
                dst.put_u32(0);
            }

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

            PeerMessage::Have(piece_index) => {
                dst.put_u32(5);
                dst.put_u8(4);
                dst.put_u32(piece_index);
            }

            PeerMessage::Bitfield(bitfield) => {
                dst.put_u32(1 + bitfield.len() as u32);
                dst.put_u8(5);
                dst.extend_from_slice(&bitfield);
            }

            PeerMessage::Request(req) => {
                dst.put_u32(13);
                dst.put_u8(6);
                dst.put_u32(req.index);
                dst.put_u32(req.begin);
                dst.put_u32(req.length);
            }

            PeerMessage::Piece(piece) => {
                dst.put_u32(9 + piece.block.len() as u32);
                dst.put_u8(7);
                dst.put_u32(piece.index);
                dst.put_u32(piece.begin);
                dst.extend_from_slice(&piece.block);
            }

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

/// Represents a connection to a peer.
/// socket is a frame which wraps a TcpStream and uses the PeerCodec to encode and decode messages according to the BitTorrent protocol.
pub struct PeerConnection {
    pub socket: Framed<TcpStream, PeerCodec>,
    pub state: PeerState,
}

impl PeerConnection {
    /// Creates a new PeerConnection
    ///  num_pieces is used to initialize the PeerState with the correct size for the bitfield
    pub fn new(stream: TcpStream, num_pieces: usize) -> Self {
        Self {
            socket: Framed::new(stream, PeerCodec),
            state: PeerState::new(num_pieces),
        }
    }

    /// Connects to a peer and performs the BitTorrent handshake.
    /// Returns a tuple containing the PeerConnection and the Handshake received from the peer.
    pub async fn connect(
        peer_addr: &str,
        info_hash: &[u8; 20],
        peer_id: &[u8; 20],
        num_pieces: usize,
    ) -> Result<(Self, Handshake), PeerError> {
        let (stream, peer_handshake) = perform_handshake(peer_addr, info_hash, peer_id).await?;

        let connection = PeerConnection::new(stream, num_pieces);

        Ok((connection, peer_handshake))
    }

    /// Waits for the next message from the peer and returns it as a PeerMessage.
    /// Returns an error if the connection is closed or if there is an IO error while reading from the socket.
    pub async fn next(&mut self) -> Option<Result<PeerMessage, io::Error>> {
        self.socket.next().await
    }

    /// Sends a message to the peer.
    /// Returns an error if there is an IO error while writing to the socket.
    pub async fn send(&mut self, msg: PeerMessage) -> Result<(), io::Error> {
        self.socket.send(msg).await
    }

    #[instrument(skip(self, manager_tx))]

    /// Main loop for handling communication with the peer.
    ///  It waits for the initial bitfield message, sends an interested message, waits for an unchoke message, and then continuously requests pieces from the manager
    ///  and downloads them from the peer until there are no more pieces to download or the connection is closed.
    pub async fn run(
        &mut self,
        manager_tx: mpsc::Sender<PeerToManagerMsg>,
    ) -> Result<(), PeerError> {
        // loop for waiting for the initial bitfield message from the peer
        loop {
            match self.next().await {
                Some(Ok(PeerMessage::Bitfield(bits))) => {
                    self.state.bitfield = Bitfield(bits);
                    debug!("Received bitfield");
                    break;
                }

                // we can receive other messages before the bitfield, but we will ignore them until we get the bitfield since we need it to determine which pieces the peer has available for download.
                Some(Ok(_)) => continue,

                Some(Err(e)) => return Err(PeerError::Io(e)),

                None => return Err(PeerError::ConnectionClosed),
            }
        }

        // after receiving the bitfield, we can send an interested message to the peer to indicate that we want to download pieces from them.
        // This will typically cause the peer to unchoke us if they are willing to share pieces with us.
        self.send(PeerMessage::Interested).await?;

        // we update our state to reflect that we are now interested in the peer's pieces.
        self.state.am_interested = true;
        debug!("Sent Interested");

        // loop for waiting for the unchoke message from the peer, which indicates that they are willing to share pieces with us and we can start requesting pieces.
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

        // loop for continuously requesting pieces from the manager
        // and downloading them from the peer until there are no more pieces to download or the connection is closed.
        loop {
            // we create a oneshot channel to receive the piece job from the manager after we send the request for a job.
            // reply_tx is used by manager to send the piece job to our worker task
            //  reply_rx is used by our worker task to receive the piece job from the manager after we send the request for a job.
            let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();

            //manager_tx is used by our worker task to send a request for a piece job to the manager, along with our current bitfield and the reply channel for receiving the piece job.
            //manager tx is a mpsc channel, we can send multiple request unlike oneshot channel
            // this channel is crated in the download manager and passed to the peer connection when it is created, allowing the peer connection to communicate with the manager to request piece jobs and submit completed pieces for validation and writing to disk.
            manager_tx
                .send(PeerToManagerMsg::RequestJob {
                    bitfield: self.state.bitfield.clone(),
                    reply_channel: reply_tx,
                })
                .await
                .map_err(|_| PeerError::ConnectionClosed)?;

            // we wait for the piece job from the manager using the reply_rx oneshot channel handle
            // If the manager sends us a piece job, we proceed to download it from the peer.
            // If the manager indicates that there are no more pieces to download (by sending None), we break out of the loop and end the connection.
            let job: Option<PieceJob> = reply_rx.await.map_err(|_| PeerError::ConnectionClosed)?;

            let job = match job {
                Some(j) => j,
                None => {
                    return Ok(());
                }
            };

            // downloading the piece from the peer using the download_piece method
            let piece_data = self.download_piece(&job).await?;

            //Creating oneshot channel handles for receiving the validation result from the manager after submitting the completed piece.
            let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();

            //sending piece data to the manager for validation
            manager_tx
                .send(PeerToManagerMsg::SubmitPiece {
                    piece_index: job.piece_index,
                    data: piece_data,
                    reply_channel: reply_tx,
                })
                .await
                .map_err(|_| PeerError::ConnectionClosed)?;

            // waiting for the validation result from the manager using the reply_rx oneshot channel handle
            let is_valid = reply_rx.await.map_err(|_| PeerError::ConnectionClosed)?;

            if !is_valid {
                debug!("Piece validation failed, requesting next piece from this peer");
                continue; // skip to next iteration, request another piece
            }
        }
    }

    async fn download_piece(&mut self, job: &PieceJob) -> Result<Vec<u8>, PeerError> {
        let mut piece_data = Vec::with_capacity(job.piece_length as usize);

        let mut offset = 0u32;

        // we download the piece in blocks until we have the entire piece
        while offset < job.piece_length {
            
          // reason for using std::cmp::min here is to ensure that we do not request a block that exceeds the remaining length of the piece.
          // Since the last block of a piece may be smaller than the standard BLOCK_SIZE, we need to calculate the actual size of the block to request based on how much of the piece is left to download.
          // By using std::cmp::min, we can ensure that we request a block size that is appropriate for the remaining data in the piece, preventing us from requesting more data than is actually needed and ensuring that we correctly handle pieces that are not an exact multiple of BLOCK_SIZE.
         let block_size = std::cmp::min(BLOCK_SIZE, job.piece_length - offset);

         let request = Request {
                index: job.piece_index,
                begin: offset,
                length: block_size,
            };

            self.send(PeerMessage::Request(request)).await?;

            let block_data = self.wait_for_block(job.piece_index, offset).await?;

            piece_data.extend_from_slice(&block_data);

            // we update the offset by the size of the block we just downloaded, and continue the loop until we have downloaded the entire piece.
            offset += block_size;
        }

        Ok(piece_data)
    }

    // wait_for_block is a helper method that waits for a specific block of data from the peer, identified by the piece index and block offset.
    async fn wait_for_block(
        &mut self,
        expected_index: u32,
        expected_offset: u32,
    ) -> Result<Vec<u8>, PeerError> {
        let timeout = tokio::time::Duration::from_secs(30);
        let wait_future = async {

            // we loop indefinitely until we receive the expected block from the peer, or encounter an error
            loop {
                match self.next().await {
                    Some(Ok(PeerMessage::Piece(piece))) => {
                        if piece.index == expected_index && piece.begin == expected_offset {
                            return Ok(piece.block);
                        }
                    }
                    Some(Ok(PeerMessage::Choke)) => {
                        self.state.peer_choking = true;
                        warn!("Peer choked us mid-download");
                        return Err(PeerError::PeerChoked);
                    }
                    Some(Ok(_)) => continue,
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
