use std::io::{Seek, Write};

use tav_format::*;

use crate::astc::{AstcEncoder, AstcQuality};
use crate::color::premultiply_alpha;
use crate::compress::{create_compressor, FrameCompressor};
use crate::error::{TavError, TavResult};
use crate::io::TavWriter;
use crate::padding::pad_to_block_size;

/// Configuration for the TAV encoder.
#[derive(Debug, Clone)]
pub struct EncoderConfig {
    pub width: u32,
    pub height: u32,
    pub pixel_format: PixelFormat,
    pub compression: Compression,
    pub colorspace: Colorspace,
    pub alpha_mode: AlphaMode,
    pub quality: AstcQuality,
    pub fps_num: u32,
    pub fps_den: u32,
}

impl EncoderConfig {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            pixel_format: PixelFormat::Astc4x4,
            compression: Compression::Zstd,
            colorspace: Colorspace::Bt709,
            alpha_mode: AlphaMode::Premultiplied,
            quality: AstcQuality::Medium,
            fps_num: 30,
            fps_den: 1,
        }
    }
}

/// TAV encoder that orchestrates: color → premultiply → pad → ASTC encode → compress → write.
pub struct TavEncoder<W: Write + Seek> {
    writer: TavWriter<W>,
    astc_encoder: AstcEncoder,
    compressor: Box<dyn FrameCompressor>,
    config: EncoderConfig,
    padded_width: u32,
    padded_height: u32,
}

impl<W: Write + Seek> TavEncoder<W> {
    /// Create a new encoder writing to the given writer.
    pub fn new(writer: W, config: EncoderConfig) -> TavResult<Self> {
        if config.width == 0 || config.height == 0 {
            return Err(TavError::InvalidDimension(
                "width and height must be > 0".into(),
            ));
        }

        match config.pixel_format {
            PixelFormat::Bc7 => {
                return Err(TavError::UnsupportedPixelFormat(config.pixel_format));
            }
            _ => {}
        }

        let (bw, bh) = config.pixel_format.block_dimensions();
        let padded_width = crate::padding::next_multiple(config.width, bw);
        let padded_height = crate::padding::next_multiple(config.height, bh);

        let astc_encoder = AstcEncoder::new(bw, bh, config.quality)?;
        let compressor = create_compressor(config.compression)?;

        let header = TavHeader {
            version: VERSION,
            pixel_format: config.pixel_format,
            compression: config.compression,
            colorspace: config.colorspace,
            alpha_mode: config.alpha_mode,
            flags: Flags::HAS_INDEX,
            width: config.width,
            height: config.height,
            frame_count: 0,
            fps_num: config.fps_num,
            fps_den: config.fps_den,
            index_offset: 0,
        };

        let writer = TavWriter::new(writer, header)?;

        Ok(Self {
            writer,
            astc_encoder,
            compressor,
            config,
            padded_width,
            padded_height,
        })
    }

    /// Encode a single RGBA frame. Input must be width * height * 4 bytes.
    pub fn encode_frame(&mut self, rgba: &[u8]) -> TavResult<()> {
        let expected_size = (self.config.width * self.config.height * 4) as usize;
        if rgba.len() != expected_size {
            return Err(TavError::InvalidDimension(format!(
                "expected {} bytes, got {}",
                expected_size,
                rgba.len()
            )));
        }

        // Premultiply alpha if configured
        let mut rgba_buf;
        let rgba_data = if self.config.alpha_mode == AlphaMode::Premultiplied {
            rgba_buf = rgba.to_vec();
            premultiply_alpha(&mut rgba_buf);
            &rgba_buf
        } else {
            rgba
        };

        // Pad to block boundaries
        let (bw, bh) = self.config.pixel_format.block_dimensions();
        let (padded, pw, ph) =
            pad_to_block_size(rgba_data, self.config.width, self.config.height, bw, bh);

        debug_assert_eq!(pw, self.padded_width);
        debug_assert_eq!(ph, self.padded_height);

        // ASTC encode
        let astc_data = self.astc_encoder.encode(&padded, pw, ph)?;
        let uncompressed_size = astc_data.len() as u64;

        // Compress
        let compressed = self.compressor.compress(&astc_data)?;

        // Write
        self.writer.write_frame(&compressed, uncompressed_size)?;

        Ok(())
    }

    /// Finalize the file (write index + footer, patch header).
    pub fn finalize(self) -> TavResult<W> {
        Ok(self.writer.finalize()?)
    }
}
