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
