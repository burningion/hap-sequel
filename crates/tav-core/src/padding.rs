/// Pad an RGBA image to the next block-size multiple using edge-clamp (replicate edge pixels).
///
/// Returns a new buffer with dimensions padded to multiples of (block_w, block_h).
/// The original image data occupies the top-left corner; right and bottom edges
/// are filled by clamping to the nearest source pixel.
pub fn pad_to_block_size(
    rgba: &[u8],
    width: u32,
    height: u32,
    block_w: u32,
    block_h: u32,
) -> (Vec<u8>, u32, u32) {
    let padded_w = next_multiple(width, block_w);
    let padded_h = next_multiple(height, block_h);

    if padded_w == width && padded_h == height {
        return (rgba.to_vec(), width, height);
    }

    let src_stride = width as usize * 4;
    let dst_stride = padded_w as usize * 4;
    let mut out = vec![0u8; padded_h as usize * dst_stride];

    for y in 0..padded_h as usize {
        let src_y = y.min(height as usize - 1);
        let src_row = &rgba[src_y * src_stride..src_y * src_stride + src_stride];
        let dst_row = &mut out[y * dst_stride..y * dst_stride + dst_stride];

        // Copy original row
        dst_row[..src_stride].copy_from_slice(src_row);

        // Edge-clamp the rightmost pixel
        if padded_w > width {
            let last_pixel = &rgba[src_y * src_stride + (width as usize - 1) * 4
                ..src_y * src_stride + width as usize * 4];
            for x in width as usize..padded_w as usize {
                dst_row[x * 4..x * 4 + 4].copy_from_slice(last_pixel);
            }
        }
    }

    (out, padded_w, padded_h)
}

/// Round up to the next multiple of `align`. Returns `value` if already aligned.
pub fn next_multiple(value: u32, align: u32) -> u32 {
    (value + align - 1) / align * align
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn already_aligned() {
        let rgba = vec![0u8; 8 * 8 * 4];
        let (out, pw, ph) = pad_to_block_size(&rgba, 8, 8, 4, 4);
        assert_eq!(pw, 8);
        assert_eq!(ph, 8);
        assert_eq!(out.len(), rgba.len());
    }

    #[test]
    fn pads_width() {
        // 5x4 with block 4x4 => 8x4
        let width = 5u32;
        let height = 4u32;
        let rgba = vec![128u8; width as usize * height as usize * 4];
        let (out, pw, ph) = pad_to_block_size(&rgba, width, height, 4, 4);
        assert_eq!(pw, 8);
        assert_eq!(ph, 4);
        assert_eq!(out.len(), 8 * 4 * 4);
    }

    #[test]
    fn pads_height() {
        // 4x5 with block 4x4 => 4x8
        let width = 4u32;
        let height = 5u32;
        let rgba = vec![128u8; width as usize * height as usize * 4];
        let (out, pw, ph) = pad_to_block_size(&rgba, width, height, 4, 4);
        assert_eq!(pw, 4);
        assert_eq!(ph, 8);
        assert_eq!(out.len(), 4 * 8 * 4);
    }

    #[test]
    fn edge_clamp_replicates_pixels() {
        // 3x1 image with distinct pixels, block 4x4 => 4x4
        let rgba = vec![
            10, 20, 30, 255, // pixel (0,0)
            40, 50, 60, 255, // pixel (1,0)
            70, 80, 90, 255, // pixel (2,0)
        ];
        let (out, pw, ph) = pad_to_block_size(&rgba, 3, 1, 4, 4);
        assert_eq!(pw, 4);
        assert_eq!(ph, 4);

        // Pixel (3,0) should be clamped from pixel (2,0)
        assert_eq!(&out[3 * 4..4 * 4], &[70, 80, 90, 255]);

        // Row 1 should be clamped from row 0
        let row1_start = pw as usize * 4;
        assert_eq!(&out[row1_start..row1_start + 4], &[10, 20, 30, 255]);
    }

    #[test]
    fn next_multiple_values() {
        assert_eq!(next_multiple(1, 4), 4);
        assert_eq!(next_multiple(4, 4), 4);
        assert_eq!(next_multiple(5, 4), 8);
        assert_eq!(next_multiple(17, 8), 24);
    }

    #[test]
    fn pad_1x1() {
        let rgba = vec![255, 0, 128, 200];
        let (out, pw, ph) = pad_to_block_size(&rgba, 1, 1, 4, 4);
        assert_eq!(pw, 4);
        assert_eq!(ph, 4);
        // All 16 pixels should be the same
        for i in 0..16 {
            assert_eq!(&out[i * 4..i * 4 + 4], &[255, 0, 128, 200]);
        }
    }
}
