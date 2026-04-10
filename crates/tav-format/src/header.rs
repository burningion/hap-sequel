use byteorder::{LittleEndian, ReadBytesExt, WriteBytesExt};
use std::io::{self, Read, Write};

use crate::enums::{AlphaMode, Colorspace, Compression, Flags, PixelFormat};

/// TAV file magic bytes: "TAV\x00"
pub const MAGIC: [u8; 4] = [b'T', b'A', b'V', 0x00];

/// Current format version.
pub const VERSION: u16 = 1;

/// Total header size in bytes.
pub const HEADER_SIZE: usize = 64;

/// 64-byte file header written at offset 0.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TavHeader {
    /// Format version (currently 1).
    pub version: u16,
    /// GPU texture format for all frames.
    pub pixel_format: PixelFormat,
    /// Compression applied to texture data.
    pub compression: Compression,
    /// Source color space.
    pub colorspace: Colorspace,
    /// Alpha representation.
    pub alpha_mode: AlphaMode,
    /// Per-file flags.
    pub flags: Flags,
    /// Image width in pixels.
    pub width: u32,
    /// Image height in pixels.
    pub height: u32,
    /// Total number of frames.
    pub frame_count: u32,
    /// Frames per second numerator.
    pub fps_num: u32,
    /// Frames per second denominator.
    pub fps_den: u32,
    /// Byte offset of the frame index from start of file.
    pub index_offset: u64,
}

impl TavHeader {
    /// Read a header from the given reader.
    pub fn read_from<R: Read>(r: &mut R) -> io::Result<Self> {
        let mut magic = [0u8; 4];
        r.read_exact(&mut magic)?;
        if magic != MAGIC {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("invalid TAV magic: {:?}", magic),
            ));
        }

        let version = r.read_u16::<LittleEndian>()?;
        if version != VERSION {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("unsupported TAV version: {}", version),
            ));
        }

        let pixel_format = PixelFormat::try_from(r.read_u8()?).map_err(|v| {
            io::Error::new(io::ErrorKind::InvalidData, format!("unknown pixel format: 0x{:02x}", v))
        })?;
        let compression = Compression::try_from(r.read_u8()?).map_err(|v| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("unknown compression: 0x{:02x}", v),
            )
        })?;
        let colorspace = Colorspace::try_from(r.read_u8()?).map_err(|v| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("unknown colorspace: 0x{:02x}", v),
            )
        })?;
        let alpha_mode = AlphaMode::try_from(r.read_u8()?).map_err(|v| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("unknown alpha mode: 0x{:02x}", v),
            )
        })?;
        let flags_bits = r.read_u16::<LittleEndian>()?;
        let flags = Flags::from_bits(flags_bits).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("unknown flags bits: 0x{:04x}", flags_bits),
            )
        })?;

        // 2 bytes reserved
        let mut reserved = [0u8; 2];
        r.read_exact(&mut reserved)?;

        let width = r.read_u32::<LittleEndian>()?;
        let height = r.read_u32::<LittleEndian>()?;
        let frame_count = r.read_u32::<LittleEndian>()?;
        let fps_num = r.read_u32::<LittleEndian>()?;
        let fps_den = r.read_u32::<LittleEndian>()?;
        let index_offset = r.read_u64::<LittleEndian>()?;

        // 22 bytes reserved
        let mut reserved2 = [0u8; 22];
        r.read_exact(&mut reserved2)?;

        Ok(TavHeader {
            version,
            pixel_format,
            compression,
            colorspace,
            alpha_mode,
            flags,
            width,
            height,
            frame_count,
            fps_num,
            fps_den,
            index_offset,
        })
    }

    /// Write the header to the given writer.
    pub fn write_to<W: Write>(&self, w: &mut W) -> io::Result<()> {
        w.write_all(&MAGIC)?;
        w.write_u16::<LittleEndian>(self.version)?;
        w.write_u8(self.pixel_format as u8)?;
        w.write_u8(self.compression as u8)?;
        w.write_u8(self.colorspace as u8)?;
        w.write_u8(self.alpha_mode as u8)?;
        w.write_u16::<LittleEndian>(self.flags.bits())?;

        // 2 bytes reserved
        w.write_all(&[0u8; 2])?;

        w.write_u32::<LittleEndian>(self.width)?;
        w.write_u32::<LittleEndian>(self.height)?;
        w.write_u32::<LittleEndian>(self.frame_count)?;
        w.write_u32::<LittleEndian>(self.fps_num)?;
        w.write_u32::<LittleEndian>(self.fps_den)?;
        w.write_u64::<LittleEndian>(self.index_offset)?;

        // 22 bytes reserved
        w.write_all(&[0u8; 22])?;

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn sample_header() -> TavHeader {
        TavHeader {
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
            index_offset: 64,
        }
    }

    #[test]
    fn header_roundtrip() {
        let header = sample_header();
        let mut buf = Vec::new();
        header.write_to(&mut buf).unwrap();
        assert_eq!(buf.len(), HEADER_SIZE);

        let mut cursor = Cursor::new(&buf);
        let decoded = TavHeader::read_from(&mut cursor).unwrap();
        assert_eq!(header, decoded);
    }

    #[test]
    fn header_bad_magic() {
        let mut buf = vec![0u8; HEADER_SIZE];
        buf[0..4].copy_from_slice(b"BAD\x00");
        let mut cursor = Cursor::new(&buf);
        assert!(TavHeader::read_from(&mut cursor).is_err());
    }

    #[test]
    fn header_size_is_64() {
        let header = sample_header();
        let mut buf = Vec::new();
        header.write_to(&mut buf).unwrap();
        assert_eq!(buf.len(), 64);
    }
}
