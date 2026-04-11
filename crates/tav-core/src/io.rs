use std::io::{Read, Seek, SeekFrom, Write};

use tav_format::*;

use crate::error::{TavError, TavResult};

/// Writes a TAV file incrementally (header → frames → index → footer).
///
/// Usage:
/// 1. Create with `TavWriter::new(writer, header)`
/// 2. Call `write_frame()` for each frame
/// 3. Call `finalize()` to write the index, footer, and patch the header
pub struct TavWriter<W: Write + Seek> {
    writer: W,
    header: TavHeader,
    entries: Vec<FrameIndexEntry>,
    current_offset: u64,
}

impl<W: Write + Seek> TavWriter<W> {
    /// Create a new writer, writing the header with placeholder values.
    pub fn new(mut writer: W, header: TavHeader) -> TavResult<Self> {
        header.write_to(&mut writer)?;
        let current_offset = HEADER_SIZE as u64;

        Ok(Self {
            writer,
            header,
            entries: Vec::new(),
            current_offset,
        })
    }

    /// Write a single compressed frame. `uncompressed_size` is the size before compression.
    pub fn write_frame(
        &mut self,
        compressed_data: &[u8],
        uncompressed_size: u64,
    ) -> TavResult<()> {
        let entry = FrameIndexEntry {
            offset: self.current_offset,
            compressed_size: compressed_data.len() as u64,
            uncompressed_size,
        };

        self.writer.write_all(compressed_data)?;
        self.current_offset += compressed_data.len() as u64;
        self.entries.push(entry);

        Ok(())
    }

    /// Finalize the file: write index + footer, patch header with frame_count and index_offset.
    pub fn finalize(mut self) -> TavResult<W> {
        let index_offset = self.current_offset;
        let frame_count = self.entries.len() as u32;

        // Write frame index
        let index = FrameIndex {
            entries: self.entries,
        };
        index.write_to(&mut self.writer)?;

        let after_index = index_offset + index.serialized_size() as u64;

        // Write footer
        let file_size = after_index + FOOTER_SIZE as u64;
        let footer = TavFooter {
            frame_count,
            index_offset,
            file_size,
            reserved: 0,
            magic: MAGIC,
        };
        footer.write_to(&mut self.writer)?;

        // Patch header: frame_count and index_offset
        self.header.frame_count = frame_count;
        self.header.index_offset = index_offset;
        self.writer.seek(SeekFrom::Start(0))?;
        self.header.write_to(&mut self.writer)?;

        // Seek to end
        self.writer.seek(SeekFrom::End(0))?;

        Ok(self.writer)
    }
}

/// Reads a TAV file with O(1) frame access via the index.
pub struct TavReader<R: Read + Seek> {
    reader: R,
    pub header: TavHeader,
    pub index: FrameIndex,
    pub footer: TavFooter,
}

impl<R: Read + Seek> TavReader<R> {
    /// Open and validate a TAV file, reading header, index, and footer.
    pub fn open(mut reader: R) -> TavResult<Self> {
        // Read header
        reader.seek(SeekFrom::Start(0))?;
        let header = TavHeader::read_from(&mut reader)?;

        // Read footer (last 32 bytes)
        reader.seek(SeekFrom::End(-(FOOTER_SIZE as i64)))?;
        let footer = TavFooter::read_from(&mut reader)?;

        // Validate footer against header
        footer.validate_against_header(&header)?;

        // Read index
        reader.seek(SeekFrom::Start(header.index_offset))?;
        let index = FrameIndex::read_from(&mut reader, header.frame_count)?;

        Ok(Self {
            reader,
            header,
            index,
            footer,
        })
    }

    /// Read the compressed data for a specific frame.
    pub fn read_frame(&mut self, frame_index: u32) -> TavResult<Vec<u8>> {
        if frame_index >= self.header.frame_count {
            return Err(TavError::FrameOutOfRange {
                index: frame_index,
                count: self.header.frame_count,
            });
        }

        let entry = &self.index.entries[frame_index as usize];
        self.reader.seek(SeekFrom::Start(entry.offset))?;

        let mut data = vec![0u8; entry.compressed_size as usize];
        self.reader.read_exact(&mut data)?;

        Ok(data)
    }

    /// Read the compressed data for a specific frame into a caller-provided
    /// buffer, reusing its allocation across calls. `buf` is resized to the
    /// frame's compressed size.
    pub fn read_frame_into(&mut self, frame_index: u32, buf: &mut Vec<u8>) -> TavResult<()> {
        if frame_index >= self.header.frame_count {
            return Err(TavError::FrameOutOfRange {
                index: frame_index,
                count: self.header.frame_count,
            });
        }

        let entry = &self.index.entries[frame_index as usize];
        self.reader.seek(SeekFrom::Start(entry.offset))?;

        buf.resize(entry.compressed_size as usize, 0);
        self.reader.read_exact(buf)?;

        Ok(())
    }

    /// Get the index entry for a frame.
    pub fn frame_entry(&self, frame_index: u32) -> TavResult<&FrameIndexEntry> {
        if frame_index >= self.header.frame_count {
            return Err(TavError::FrameOutOfRange {
                index: frame_index,
                count: self.header.frame_count,
            });
        }
        Ok(&self.index.entries[frame_index as usize])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn test_header() -> TavHeader {
        TavHeader {
            version: VERSION,
            pixel_format: PixelFormat::Astc4x4,
            compression: Compression::None,
            colorspace: Colorspace::Bt709,
            alpha_mode: AlphaMode::Premultiplied,
            flags: Flags::HAS_INDEX,
            width: 16,
            height: 16,
            frame_count: 0, // placeholder, finalized later
            fps_num: 30,
            fps_den: 1,
            index_offset: 0, // placeholder
        }
    }

    #[test]
    fn write_read_roundtrip() {
        let frame_data: Vec<Vec<u8>> = vec![vec![1u8; 256], vec![2u8; 256], vec![3u8; 256]];

        // Write
        let buf = Cursor::new(Vec::new());
        let mut writer = TavWriter::new(buf, test_header()).unwrap();
        for frame in &frame_data {
            writer.write_frame(frame, 256).unwrap();
        }
        let buf = writer.finalize().unwrap();

        // Read
        let mut reader = TavReader::open(Cursor::new(buf.into_inner())).unwrap();
        assert_eq!(reader.header.frame_count, 3);

        for (i, expected) in frame_data.iter().enumerate() {
            let data = reader.read_frame(i as u32).unwrap();
            assert_eq!(&data, expected);
        }
    }

    #[test]
    fn read_frame_out_of_range() {
        let buf = Cursor::new(Vec::new());
        let writer = TavWriter::new(buf, test_header()).unwrap();
        let buf = writer.finalize().unwrap();

        let mut reader = TavReader::open(Cursor::new(buf.into_inner())).unwrap();
        assert!(reader.read_frame(0).is_err());
    }

    #[test]
    fn single_frame() {
        let frame = vec![42u8; 128];
        let buf = Cursor::new(Vec::new());
        let mut writer = TavWriter::new(buf, test_header()).unwrap();
        writer.write_frame(&frame, 128).unwrap();
        let buf = writer.finalize().unwrap();

        let mut reader = TavReader::open(Cursor::new(buf.into_inner())).unwrap();
        assert_eq!(reader.header.frame_count, 1);
        assert_eq!(reader.read_frame(0).unwrap(), frame);
    }
}
