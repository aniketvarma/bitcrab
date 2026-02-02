
use tokio::sync::{mpsc, oneshot};

pub const BLOCK_SIZE: u32 = 16*1024; // 16 KB


#[derive(Debug)]
pub enum PeerToManagerMsg {

RequestJob {

    reply_channel: oneshot::Sender<Option<u32>>
},

 SubmitPiece{
    piece_index: u32,
    data: Vec<u8>,
    reply_channel: oneshot::Sender<bool>,
 }


}