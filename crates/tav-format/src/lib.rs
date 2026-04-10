pub mod enums;
pub mod footer;
pub mod header;
pub mod index;

pub use enums::*;
pub use footer::{TavFooter, FOOTER_SIZE};
pub use header::{TavHeader, HEADER_SIZE, MAGIC, VERSION};
pub use index::{FrameIndex, FrameIndexEntry, FRAME_INDEX_ENTRY_SIZE};

/// Compute the uncompressed frame size in bytes for the given dimensions and pixel format.
///
/// This rounds up width/height to the next block boundary.
pub fn compute_uncompressed_frame_size(width: u32, height: u32, format: PixelFormat) -> u64 {
    let (bw, bh) = format.block_dimensions();
    let blocks_x = (width + bw - 1) / bw;
    let blocks_y = (height + bh - 1) / bh;
    let total_blocks = blocks_x as u64 * blocks_y as u64;
    total_blocks * format.bytes_per_block() as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uncompressed_frame_size_exact() {
        // 16x16 with 4x4 blocks = 4*4 = 16 blocks * 16 bytes = 256
        assert_eq!(compute_uncompressed_frame_size(16, 16, PixelFormat::Astc4x4), 256);
    }

    #[test]
    fn uncompressed_frame_size_non_aligned() {
        // 17x17 with 4x4 blocks = ceil(17/4)*ceil(17/4) = 5*5 = 25 blocks * 16 = 400
        assert_eq!(compute_uncompressed_frame_size(17, 17, PixelFormat::Astc4x4), 400);
    }

    #[test]
    fn uncompressed_frame_size_1x1() {
        // 1x1 = 1 block * 16 = 16 bytes
        assert_eq!(compute_uncompressed_frame_size(1, 1, PixelFormat::Astc4x4), 16);
    }

    #[test]
    fn uncompressed_frame_size_astc8x8() {
        // 1920x1080 with 8x8: ceil(1920/8)*ceil(1080/8) = 240*135 = 32400 blocks * 16 = 518400
        assert_eq!(
            compute_uncompressed_frame_size(1920, 1080, PixelFormat::Astc8x8),
            518400
        );
    }
}
