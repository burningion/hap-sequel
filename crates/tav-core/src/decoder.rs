use std::io::{Read, Seek};

use tav_format::*;

use crate::compress::{create_compressor, FrameCompressor};
use crate::error::{TavError, TavResult};
use crate::io::TavReader;

/// TAV decoder with O(1) frame access.
pub struct TavDecoder<R: Read + Seek> {
    reader: TavReader<R>,
    decompressor: Box<dyn FrameCompressor>,
}

impl<R: Read + Seek> TavDecoder<R> {
    /// Open a TAV file for decoding.
    pub fn open(reader: R) -> TavResult<Self> {
        let tav_reader = TavReader::open(reader)?;
        let decompressor = create_compressor(tav_reader.header.compression)?;

        Ok(Self {
            reader: tav_reader,
            decompressor,
        })
    }

    /// Get the file header.
    pub fn header(&self) -> &TavHeader {
        &self.reader.header
    }

    /// Get the total number of frames.
    pub fn frame_count(&self) -> u32 {
        self.reader.header.frame_count
    }

    /// Decode a single frame, returning the raw ASTC block data (uncompressed).
    pub fn decode_frame(&mut self, frame_index: u32) -> TavResult<Vec<u8>> {
        let entry = *self.reader.frame_entry(frame_index)?;
        let compressed = self.reader.read_frame(frame_index)?;

        if self.reader.header.compression == Compression::None {
            return Ok(compressed);
        }

        let decompressed = self
            .decompressor
            .decompress(&compressed, entry.uncompressed_size as usize)?;

        Ok(decompressed)
    }

    /// Validate the integrity of the file: check all frame sizes match expectations.
    pub fn validate(&mut self) -> TavResult<()> {
        let expected_uncompressed =
            compute_uncompressed_frame_size(
                self.reader.header.width,
                self.reader.header.height,
                self.reader.header.pixel_format,
            );

        for i in 0..self.reader.header.frame_count {
            let entry = *self.reader.frame_entry(i)?;

            if entry.uncompressed_size != expected_uncompressed {
                return Err(TavError::InvalidFile(format!(
                    "frame {} uncompressed_size {} != expected {}",
                    i, entry.uncompressed_size, expected_uncompressed
                )));
            }

            // Verify we can actually read the frame data
            let compressed = self.reader.read_frame(i)?;
            if compressed.len() as u64 != entry.compressed_size {
                return Err(TavError::InvalidFile(format!(
                    "frame {} read {} bytes but index says {}",
                    i,
                    compressed.len(),
                    entry.compressed_size
                )));
            }

            // If compressed, verify decompression produces expected size
            if self.reader.header.compression != Compression::None {
                let decompressed = self
                    .decompressor
                    .decompress(&compressed, entry.uncompressed_size as usize)?;
                if decompressed.len() as u64 != expected_uncompressed {
                    return Err(TavError::InvalidFile(format!(
                        "frame {} decompressed to {} bytes, expected {}",
                        i,
                        decompressed.len(),
                        expected_uncompressed
                    )));
                }
            }
        }

        Ok(())
    }

    /// Get the footer for inspection.
    pub fn footer(&self) -> &TavFooter {
        &self.reader.footer
    }

    /// Get the frame index for inspection.
    pub fn index(&self) -> &FrameIndex {
        &self.reader.index
    }
}
