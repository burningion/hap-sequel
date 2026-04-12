use std::io::Cursor;

use tav_core::astc::{AstcEncoder, AstcQuality};
use tav_core::decoder::TavDecoder;
use tav_core::encoder::{EncoderConfig, TavEncoder};
use tav_core::test_patterns;
use tav_format::*;

/// Encode frames to memory and return the raw bytes.
fn encode_to_memory(config: EncoderConfig, frames: &[Vec<u8>]) -> Vec<u8> {
    let buf = Cursor::new(Vec::new());
    let mut encoder = TavEncoder::new(buf, config).unwrap();
    for frame in frames {
        encoder.encode_frame(frame).unwrap();
    }
    encoder.finalize().unwrap().into_inner()
}

#[test]
fn roundtrip_gradient_frames() {
    let width = 64;
    let height = 64;
    let config = EncoderConfig::new(width, height);
    let frames: Vec<Vec<u8>> = (0..5).map(|_| test_patterns::gradient(width, height)).collect();

    let data = encode_to_memory(config, &frames);
    let mut decoder = TavDecoder::open(Cursor::new(data)).unwrap();

    assert_eq!(decoder.frame_count(), 5);
    assert_eq!(decoder.header().width, width);
    assert_eq!(decoder.header().height, height);
    assert_eq!(decoder.header().pixel_format, PixelFormat::Astc4x4);
    assert_eq!(decoder.header().compression, Compression::Zstd);

    let expected_size = compute_uncompressed_frame_size(width, height, PixelFormat::Astc4x4);
    for i in 0..5 {
        let block_data = decoder.decode_frame(i).unwrap();
        assert_eq!(block_data.len() as u64, expected_size);
    }

    decoder.validate().unwrap();
}

#[test]
fn roundtrip_no_compression() {
    let width = 32;
    let height = 32;
    let mut config = EncoderConfig::new(width, height);
    config.compression = Compression::None;

    let frames = vec![test_patterns::solid(width, height, 128, 64, 32, 255)];
    let data = encode_to_memory(config, &frames);

    let mut decoder = TavDecoder::open(Cursor::new(data)).unwrap();
    assert_eq!(decoder.header().compression, Compression::None);
    assert_eq!(decoder.frame_count(), 1);
    decoder.validate().unwrap();
}

#[test]
fn roundtrip_single_frame() {
    let width = 16;
    let height = 16;
    let config = EncoderConfig::new(width, height);
    let frames = vec![test_patterns::noise(width, height, 42)];

    let data = encode_to_memory(config, &frames);
    let mut decoder = TavDecoder::open(Cursor::new(data)).unwrap();
    assert_eq!(decoder.frame_count(), 1);
    decoder.validate().unwrap();
}

#[test]
fn roundtrip_non_aligned_dimensions() {
    // 17x17 is not a multiple of any ASTC block size
    let width = 17;
    let height = 17;
    let config = EncoderConfig::new(width, height);
    let frames = vec![test_patterns::checkerboard(width, height, 4)];

    let data = encode_to_memory(config, &frames);
    let mut decoder = TavDecoder::open(Cursor::new(data)).unwrap();
    assert_eq!(decoder.header().width, 17);
    assert_eq!(decoder.header().height, 17);
    decoder.validate().unwrap();
}

#[test]
fn roundtrip_1x1() {
    let width = 1;
    let height = 1;
    let config = EncoderConfig::new(width, height);
    let frames = vec![vec![255, 0, 128, 200]]; // single pixel

    let data = encode_to_memory(config, &frames);
    let mut decoder = TavDecoder::open(Cursor::new(data)).unwrap();
    assert_eq!(decoder.header().width, 1);
    assert_eq!(decoder.header().height, 1);
    decoder.validate().unwrap();
}

#[test]
fn roundtrip_astc6x6() {
    let width = 64;
    let height = 64;
    let mut config = EncoderConfig::new(width, height);
    config.pixel_format = PixelFormat::Astc6x6;

    let frames = vec![test_patterns::gradient(width, height)];
    let data = encode_to_memory(config, &frames);

    let mut decoder = TavDecoder::open(Cursor::new(data)).unwrap();
    assert_eq!(decoder.header().pixel_format, PixelFormat::Astc6x6);
    decoder.validate().unwrap();
}

#[test]
fn bc7_unsupported() {
    let mut config = EncoderConfig::new(64, 64);
    config.pixel_format = PixelFormat::Bc7;
    let buf = Cursor::new(Vec::new());
    assert!(TavEncoder::new(buf, config).is_err());
}

#[test]
fn decode_frame_out_of_range() {
    let config = EncoderConfig::new(16, 16);
    let frames = vec![test_patterns::solid(16, 16, 0, 0, 0, 255)];
    let data = encode_to_memory(config, &frames);

    let mut decoder = TavDecoder::open(Cursor::new(data)).unwrap();
    assert!(decoder.decode_frame(1).is_err());
    assert!(decoder.decode_frame(999).is_err());
}

#[test]
fn file_corruption_detected() {
    let config = EncoderConfig::new(32, 32);
    let frames = vec![test_patterns::noise(32, 32, 0)];
    let mut data = encode_to_memory(config, &frames);

    // Corrupt the magic bytes
    data[0] = b'X';

    assert!(TavDecoder::open(Cursor::new(data)).is_err());
}

#[test]
fn astc_encode_decode_preserves_size() {
    let mut encoder = AstcEncoder::new(4, 4, AstcQuality::Fastest).unwrap();
    let width = 16u32;
    let height = 16u32;
    let rgba = vec![128u8; (width * height * 4) as usize];

    let encoded = encoder.encode(&rgba, width, height).unwrap();
    let expected_blocks = (width / 4) * (height / 4);
    assert_eq!(encoded.len(), (expected_blocks * 16) as usize);

    let decoded = encoder.decode(&encoded, width, height).unwrap();
    assert_eq!(decoded.len(), (width * height * 4) as usize);
}

#[test]
fn decode_frame_into_matches_decode_frame() {
    // Zstd path
    let width = 64;
    let height = 64;
    let config = EncoderConfig::new(width, height);
    let frames: Vec<Vec<u8>> = (0..5).map(|i| test_patterns::noise(width, height, i)).collect();
    let data = encode_to_memory(config, &frames);

    let mut decoder_a = TavDecoder::open(Cursor::new(data.clone())).unwrap();
    let mut decoder_b = TavDecoder::open(Cursor::new(data)).unwrap();

    let mut scratch = Vec::new();
    let mut out = Vec::new();
    for i in 0..5 {
        let expected = decoder_a.decode_frame(i).unwrap();
        decoder_b.decode_frame_into(i, &mut scratch, &mut out).unwrap();
        assert_eq!(out, expected, "frame {} mismatch under Compression::Zstd", i);
    }

    // None path
    let mut config = EncoderConfig::new(width, height);
    config.compression = Compression::None;
    let data = encode_to_memory(config, &frames);

    let mut decoder_a = TavDecoder::open(Cursor::new(data.clone())).unwrap();
    let mut decoder_b = TavDecoder::open(Cursor::new(data)).unwrap();

    for i in 0..5 {
        let expected = decoder_a.decode_frame(i).unwrap();
        decoder_b.decode_frame_into(i, &mut scratch, &mut out).unwrap();
        assert_eq!(out, expected, "frame {} mismatch under Compression::None", i);
    }
}

#[test]
fn footer_header_consistency() {
    let config = EncoderConfig::new(64, 64);
    let frames: Vec<Vec<u8>> = (0..3).map(|i| test_patterns::noise(64, 64, i)).collect();
    let data = encode_to_memory(config, &frames);

    let decoder = TavDecoder::open(Cursor::new(data)).unwrap();
    let header = decoder.header();
    let footer = decoder.footer();

    assert_eq!(header.frame_count, footer.frame_count);
    assert_eq!(header.index_offset, footer.index_offset);
    assert_eq!(footer.magic, MAGIC);
}

#[test]
fn roundtrip_gradient_alpha_premultiplied() {
    let width = 64;
    let height = 64;
    let config = EncoderConfig::new(width, height);
    // Default config uses AlphaMode::Premultiplied
    let frames: Vec<Vec<u8>> = (0..3)
        .map(|_| test_patterns::gradient_alpha(width, height))
        .collect();

    let data = encode_to_memory(config, &frames);
    let mut decoder = TavDecoder::open(Cursor::new(data)).unwrap();

    assert_eq!(decoder.header().alpha_mode, AlphaMode::Premultiplied);
    assert_eq!(decoder.frame_count(), 3);
    assert_eq!(decoder.header().width, width);
    assert_eq!(decoder.header().height, height);

    let expected_size = compute_uncompressed_frame_size(width, height, PixelFormat::Astc4x4);
    for i in 0..3 {
        let block_data = decoder.decode_frame(i).unwrap();
        assert_eq!(block_data.len() as u64, expected_size);
    }

    decoder.validate().unwrap();
}

#[test]
fn roundtrip_gradient_alpha_straight() {
    let width = 32;
    let height = 32;
    let mut config = EncoderConfig::new(width, height);
    config.alpha_mode = AlphaMode::Straight;

    let frames = vec![test_patterns::gradient_alpha(width, height)];
    let data = encode_to_memory(config, &frames);

    let mut decoder = TavDecoder::open(Cursor::new(data)).unwrap();

    assert_eq!(decoder.header().alpha_mode, AlphaMode::Straight);
    assert_eq!(decoder.frame_count(), 1);

    decoder.validate().unwrap();
}

#[test]
fn alpha_mode_survives_header_roundtrip() {
    for mode in [AlphaMode::Premultiplied, AlphaMode::Straight] {
        let mut config = EncoderConfig::new(16, 16);
        config.alpha_mode = mode;

        let frames = vec![test_patterns::gradient_alpha(16, 16)];
        let data = encode_to_memory(config, &frames);

        let decoder = TavDecoder::open(Cursor::new(data)).unwrap();
        assert_eq!(
            decoder.header().alpha_mode, mode,
            "alpha_mode {:?} not preserved through encode/decode",
            mode
        );
    }
}

#[test]
fn roundtrip_alpha_data_preserved() {
    use tav_core::padding::next_multiple;

    let width = 64u32;
    let height = 64u32;
    let num_frames = 5u32;

    let config = EncoderConfig::new(width, height);
    let frames: Vec<Vec<u8>> = (0..num_frames)
        .map(|i| test_patterns::moving_alpha(width, height, i, num_frames))
        .collect();

    let data = encode_to_memory(config, &frames);
    let mut decoder = TavDecoder::open(Cursor::new(data)).unwrap();

    assert_eq!(decoder.header().alpha_mode, AlphaMode::Premultiplied);

    // Decode ASTC blocks back to RGBA and verify alpha has variation
    let (bw, bh) = decoder.header().pixel_format.block_dimensions();
    let padded_w = next_multiple(width, bw);
    let padded_h = next_multiple(height, bh);
    let mut astc_codec = AstcEncoder::new(bw, bh, AstcQuality::Fastest).unwrap();

    for i in 0..num_frames {
        let astc_data = decoder.decode_frame(i).unwrap();
        let rgba = astc_codec.decode(&astc_data, padded_w, padded_h).unwrap();

        // Collect alpha values from the original (non-padded) region
        let mut min_alpha = 255u8;
        let mut max_alpha = 0u8;
        for y in 0..height {
            for x in 0..width {
                let offset = ((y * padded_w + x) * 4 + 3) as usize;
                let a = rgba[offset];
                min_alpha = min_alpha.min(a);
                max_alpha = max_alpha.max(a);
            }
        }

        // The moving disc pattern has fully-transparent background (alpha ~0)
        // and a semi-transparent disc (alpha up to ~180).
        // ASTC is lossy, so allow tolerance, but the range must be meaningful.
        assert!(
            min_alpha < 30,
            "frame {}: min alpha {} should be near 0 (transparent background)",
            i, min_alpha
        );
        assert!(
            max_alpha > 100,
            "frame {}: max alpha {} should be well above 0 (disc region)",
            i, max_alpha
        );
    }
}
