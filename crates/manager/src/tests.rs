#[cfg(test)]
mod tests {
    use crate::{Bitfield, PieceJob, DownloadManager};

    #[test]
    fn test_bitfield_has_piece() {
        // Bitfield: 10110000 (has pieces 0, 2, 3)
        let bitfield = Bitfield(vec![0b10110000]);

        assert!(bitfield.has_piece(0));
        assert!(!bitfield.has_piece(1));
        assert!(bitfield.has_piece(2));
        assert!(bitfield.has_piece(3));
        assert!(!bitfield.has_piece(4));
        assert!(!bitfield.has_piece(5));
        assert!(!bitfield.has_piece(6));
        assert!(!bitfield.has_piece(7));
    }

    #[test]
    fn test_bitfield_multiple_bytes() {
        // Bitfield: 11111111 00000001 (has pieces 0-7 and 15)
        let bitfield = Bitfield(vec![0b11111111, 0b00000001]);

        for i in 0..8 {
            assert!(bitfield.has_piece(i));
        }
        for i in 8..15 {
            assert!(!bitfield.has_piece(i));
        }
        assert!(bitfield.has_piece(15));
    }

    #[test]
    fn test_bitfield_out_of_bounds() {
        let bitfield = Bitfield(vec![0b10000000]);

        assert!(bitfield.has_piece(0));
        assert!(!bitfield.has_piece(100)); // Out of bounds
    }

    #[test]
    fn test_piece_job_creation() {
        let job = PieceJob {
            piece_index: 5,
            piece_length: 524288,
        };

        assert_eq!(job.piece_index, 5);
        assert_eq!(job.piece_length, 524288);
    }

    #[test]
    fn test_download_manager_creation() {
        let pieces: Vec<[u8; 20]> = vec![[0u8; 20], [1u8; 20], [2u8; 20]];
        let (manager, _tx) = DownloadManager::new(3, 16384, 49152, pieces);

        assert_eq!(manager.total_pieces, 3);
        assert_eq!(manager.completed, 0);
        assert!(manager.is_complete() == false);
    }

    #[test]
    fn test_download_manager_completion() {
        let pieces: Vec<[u8; 20]> = vec![[0u8; 20]];
        let (mut manager, _tx) = DownloadManager::new(1, 16384, 16384, pieces);

        assert!(!manager.is_complete());
        
        // Simulate completion
        manager.completed = 1;
        assert!(manager.is_complete());
    }

    #[test]
    fn test_write_to_file_empty() {
        let pieces: Vec<[u8; 20]> = vec![];
        let (manager, _tx) = DownloadManager::new(0, 16384, 0, pieces);

        let temp_path = std::path::Path::new("test_empty.tmp");
        let result = manager.write_to_file(temp_path);
        
        assert!(result.is_ok());
        
        // Cleanup
        let _ = std::fs::remove_file(temp_path);
    }
}
