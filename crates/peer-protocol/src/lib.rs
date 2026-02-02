use bytes::{Buf, BufMut, BytesMut};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_util::codec::{Decoder, Encoder, Framed};
use futures::{SinkExt, StreamExt};
use core::num;
use std::io::{self, ErrorKind};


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

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() != 68 {
            return Err("Invalid handshake length".into());
        }

        let pstrlen = bytes[0];
        if pstrlen != 19 {
            return Err("Invalid protocol string length".into());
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

pub async fn perform_handshake(
    peer_addr: &str,
    info_hash: &[u8; 20],
    peer_id: &[u8; 20],
) -> Result<(TcpStream, Handshake), String> {
    let mut stream = TcpStream::connect(peer_addr)
        .await
        .map_err(|e| e.to_string())?;

    let my_handshake = Handshake::new(peer_id, info_hash);

    let handshake_bytes = my_handshake.into_bytes();

    stream
        .write_all(&handshake_bytes)
        .await
        .map_err(|e| e.to_string())?;

    let mut response_bytes = [0u8; 68];

    stream
        .read_exact(&mut response_bytes)
        .await
        .map_err(|e| e.to_string())?;

    let peer_handshake = Handshake::from_bytes(&response_bytes)?;

    //validation of info_hash

    if info_hash != &peer_handshake.info_hash {
        return Err("Info hash mismatch in handshake response".into());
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

pub struct Bitfield(pub Vec<u8>);

impl Bitfield {
    /// Checks if the peer has the specified piece.
    pub fn has_piece(&self, index: usize) -> bool {
        let byte_index = index / 8;
        // The bitfield is read from high bit to low bit.
        // So bit 0 is the most significant bit of the first byte.
        let bit_index_in_byte = 7 - (index % 8);

        if byte_index < self.0.len() {
            // Check if the specific bit is set
            (self.0[byte_index] >> bit_index_in_byte) & 1 != 0
        } else {
            // If the index is out of bounds of the bitfield, they don't have it.
            false
        }
    }
}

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
        let bitfield_len = (num_pieces + 7) / 8;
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

pub struct PeerCodec;

impl Decoder for PeerCodec{
    type Item = PeerMessage;
    type Error = std::io::Error;

    fn decode(&mut self, src: &mut BytesMut) -> Result<Option<Self::Item>, Self::Error> {
        
        if src.len() < 4 {
            return Ok(None);
        } 

        let mut msg_len_bytes = &src[..4];
        let msg_len = msg_len_bytes.get_u32() as usize;

        if src.len() < 4 + msg_len{
            src.reserve(4 + msg_len - src.len());
            return Ok(None);
        }

        src.advance(4);

        if msg_len == 0 {
            return Ok(Some(PeerMessage::KeepAlive));
        }

        let msg_id = src.get_u8();



        let payload_len = msg_len -1;

        let msg = match msg_id {
            0 => PeerMessage::Choke,
            1 => PeerMessage::Unchoke,
            2 => PeerMessage::Interested,
            3 => PeerMessage::NotInterested,
            4 => {
                let piece_index = src.get_u32();
                PeerMessage::Have(piece_index)
            },
            5 => {
                let bitfield = src.split_to(payload_len).to_vec();
                PeerMessage::Bitfield(bitfield)
            },
            6 => {
                let index = src.get_u32();
                let begin = src.get_u32();
                let len = src.get_u32();
                PeerMessage::Request(Request { index, begin, length: len })
            },
            7 => {
                let index = src.get_u32();
                let begin = src.get_u32();
                // Block is whatever is left in the payload
                let block = src.split_to(payload_len - 8).to_vec();
                PeerMessage::Piece(Piece { index, begin, block })
            },
            8 => {
                let index = src.get_u32();
                let begin = src.get_u32();
                let len = src.get_u32();
                PeerMessage::Cancel(Request { index, begin, length: len })
            },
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
    pub state: PeerState
}

impl PeerConnection {
    pub fn new(stream: TcpStream, num_pieces: usize) -> Self {
        Self {
            socket: Framed::new(stream, PeerCodec),
            state: PeerState::new(num_pieces),
        }
    }

    pub async fn next(&mut self) -> Option<Result<PeerMessage, io::Error>> {
        self.socket.next().await
    }

    pub async fn send(&mut self, msg: PeerMessage) -> Result<(), io::Error> {
        self.socket.send(msg).await
    }
}