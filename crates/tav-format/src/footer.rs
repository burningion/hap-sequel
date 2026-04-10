use byteorder::{LittleEndian, ReadBytesExt, WriteBytesExt};
use std::io::{self, Read, Write};

use crate::header::{TavHeader, MAGIC};

/// Total footer size in bytes.
pub const FOOTER_SIZE: usize = 32;

/// 32-byte footer written at the end of the file for cross-validation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TavFooter {
    /// Must match the header's frame_count.
    pub frame_count: u32,
    /// Must match the header's index_offset.
    pub index_offset: u64,
    /// Total file size in bytes (including footer).
    pub file_size: u64,
    /// Reserved for future use.
    pub reserved: u64,
    /// Closing magic: "TAV\x00" (same as header).
    pub magic: [u8; 4],
}

impl TavFooter {
    /// Read a footer from the given reader.
    pub fn read_from<R: Read>(r: &mut R) -> io::Result<Self> {
        let frame_count = r.read_u32::<LittleEndian>()?;
        let index_offset = r.read_u64::<LittleEndian>()?;
        let file_size = r.read_u64::<LittleEndian>()?;
        let reserved = r.read_u64::<LittleEndian>()?;
        let mut magic = [0u8; 4];
        r.read_exact(&mut magic)?;

        if magic != MAGIC {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("invalid footer magic: {:?}", magic),
            ));
        }

        Ok(Self {
            frame_count,
            index_offset,
            file_size,
            reserved,
            magic,
        })
    }

    /// Write the footer to the given writer.
    pub fn write_to<W: Write>(&self, w: &mut W) -> io::Result<()> {
        w.write_u32::<LittleEndian>(self.frame_count)?;
        w.write_u64::<LittleEndian>(self.index_offset)?;
        w.write_u64::<LittleEndian>(self.file_size)?;
        w.write_u64::<LittleEndian>(self.reserved)?;
        w.write_all(&self.magic)?;
        Ok(())
    }

    /// Validate that the footer is consistent with the given header.
    pub fn validate_against_header(&self, header: &TavHeader) -> io::Result<()> {
        if self.frame_count != header.frame_count {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "footer frame_count ({}) != header frame_count ({})",
                    self.frame_count, header.frame_count
                ),
            ));
        }
        if self.index_offset != header.index_offset {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "footer index_offset ({}) != header index_offset ({})",
                    self.index_offset, header.index_offset
                ),
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::enums::*;
    use crate::header::VERSION;
    use std::io::Cursor;

    fn sample_footer() -> TavFooter {
        TavFooter {
            frame_count: 30,
            index_offset: 12345,
            file_size: 99999,
            reserved: 0,
            magic: MAGIC,
        }
    }

    #[test]
    fn footer_roundtrip() {
        let footer = sample_footer();
        let mut buf = Vec::new();
        footer.write_to(&mut buf).unwrap();
        assert_eq!(buf.len(), FOOTER_SIZE);

        let mut cursor = Cursor::new(&buf);
        let decoded = TavFooter::read_from(&mut cursor).unwrap();
        assert_eq!(footer, decoded);
    }

    #[test]
    fn footer_bad_magic() {
        let mut footer = sample_footer();
        footer.magic = [0, 0, 0, 0];
        let mut buf = Vec::new();
        footer.write_to(&mut buf).unwrap();

        let mut cursor = Cursor::new(&buf);
        assert!(TavFooter::read_from(&mut cursor).is_err());
    }

    #[test]
    fn footer_validates_against_header() {
        let header = TavHeader {
            version: VERSION,
            pixel_format: PixelFormat::Astc4x4,
            compression: Compression::Zstd,
            colorspace: Colorspace::Bt709,
            alpha_mode: AlphaMode::Premultiplied,
            flags: Flags::HAS_INDEX,
            width: 1920,
            height: 1080,
            frame_count: 30,
            fps_num: 30,
            fps_den: 1,
            index_offset: 12345,
        };

        let good_footer = sample_footer();
        assert!(good_footer.validate_against_header(&header).is_ok());

        let bad_footer = TavFooter {
            frame_count: 99,
            ..sample_footer()
        };
        assert!(bad_footer.validate_against_header(&header).is_err());
    }
}
