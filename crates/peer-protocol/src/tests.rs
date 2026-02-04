#[cfg(test)]
mod tests {
    use crate::{Handshake, PeerMessage, Piece, Request};

    #[test]
    fn test_handshake_creation() {
        let peer_id = [1u8; 20];
        let info_hash = [2u8; 20];

        let handshake = Handshake::new(&peer_id, &info_hash);

        assert_eq!(handshake.lenpstr, 19);
        assert_eq!(&handshake.pstr, b"BitTorrent protocol");
        assert_eq!(handshake.reserved, [0; 8]);
        assert_eq!(handshake.info_hash, info_hash);
        assert_eq!(handshake.peer_id, peer_id);
    }

    #[test]
    fn test_handshake_serialization() {
        let peer_id = [1u8; 20];
        let info_hash = [2u8; 20];

        let handshake = Handshake::new(&peer_id, &info_hash);
        let bytes = handshake.into_bytes();

        assert_eq!(bytes.len(), 68);
        assert_eq!(bytes[0], 19);
        assert_eq!(&bytes[1..20], b"BitTorrent protocol");
    }

    #[test]
    fn test_handshake_deserialization() {
        let peer_id = [1u8; 20];
        let info_hash = [2u8; 20];

        let handshake = Handshake::new(&peer_id, &info_hash);
        let bytes = handshake.into_bytes();

        let parsed = Handshake::from_bytes(&bytes).unwrap();

        assert_eq!(parsed, handshake);
    }

    #[test]
    fn test_handshake_invalid_length() {
        let short_bytes = vec![0u8; 50];

        let result = Handshake::from_bytes(&short_bytes);

        assert!(result.is_err());
        assert!(result.unwrap_err().contains("Invalid handshake length"));
    }

    #[test]
    fn test_handshake_invalid_pstrlen() {
        let mut bytes = vec![0u8; 68];
        bytes[0] = 20; // Invalid protocol string length

        let result = Handshake::from_bytes(&bytes);

        assert!(result.is_err());
        assert!(result
            .unwrap_err()
            .contains("Invalid protocol string length"));
    }

    #[test]
    fn test_request_creation() {
        let request = Request {
            index: 5,
            begin: 16384,
            length: 16384,
        };

        assert_eq!(request.index, 5);
        assert_eq!(request.begin, 16384);
        assert_eq!(request.length, 16384);
    }

    #[test]
    fn test_piece_creation() {
        let data = vec![1, 2, 3, 4];
        let piece = Piece {
            index: 0,
            begin: 0,
            block: data.clone(),
        };

        assert_eq!(piece.index, 0);
        assert_eq!(piece.begin, 0);
        assert_eq!(piece.block, data);
    }

    #[test]
    fn test_peer_message_variants() {
        // Test that message variants can be created
        let _keep_alive = PeerMessage::KeepAlive;
        let _choke = PeerMessage::Choke;
        let _unchoke = PeerMessage::Unchoke;
        let _interested = PeerMessage::Interested;
        let _not_interested = PeerMessage::NotInterested;
        let _have = PeerMessage::Have(42);
        let _bitfield = PeerMessage::Bitfield(vec![0xFF]);

        let request = Request {
            index: 0,
            begin: 0,
            length: 16384,
        };
        let _request_msg = PeerMessage::Request(request.clone());

        let piece = Piece {
            index: 0,
            begin: 0,
            block: vec![1, 2, 3],
        };
        let _piece_msg = PeerMessage::Piece(piece);

        let _cancel = PeerMessage::Cancel(request);
    }
}
