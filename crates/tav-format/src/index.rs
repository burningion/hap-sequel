use byteorder::{LittleEndian, ReadBytesExt, WriteBytesExt};
use crc32fast::Hasher;
use std::io::{self, Read, Write};

/// Size of a single frame index entry in bytes.
pub const FRAME_INDEX_ENTRY_SIZE: usize = 24;

/// A single entry in the frame index, describing one frame's location and size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameIndexEntry {
    /// Byte offset of the compressed frame data from start of file.
    pub offset: u64,
    /// Size of the compressed frame data in bytes.
    pub compressed_size: u64,
    /// Size of the uncompressed frame data in bytes.
    pub uncompressed_size: u64,
}

impl FrameIndexEntry {
    pub fn read_from<R: Read>(r: &mut R) -> io::Result<Self> {
        let offset = r.read_u64::<LittleEndian>()?;
        let compressed_size = r.read_u64::<LittleEndian>()?;
        let uncompressed_size = r.read_u64::<LittleEndian>()?;
        Ok(Self {
            offset,
            compressed_size,
            uncompressed_size,
        })
    }

    pub fn write_to<W: Write>(&self, w: &mut W) -> io::Result<()> {
        w.write_u64::<LittleEndian>(self.offset)?;
        w.write_u64::<LittleEndian>(self.compressed_size)?;
        w.write_u64::<LittleEndian>(self.uncompressed_size)?;
        Ok(())
    }
}

/// The complete frame index with CRC32 integrity check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameIndex {
    pub entries: Vec<FrameIndexEntry>,
}

impl FrameIndex {
    /// Read a frame index with `count` entries from the reader, then verify CRC32.
    pub fn read_from<R: Read>(r: &mut R, count: u32) -> io::Result<Self> {
        let data_size = count as usize * FRAME_INDEX_ENTRY_SIZE;
        let mut data = vec![0u8; data_size];
        r.read_exact(&mut data)?;

        let stored_crc = r.read_u32::<LittleEndian>()?;
        let computed_crc = {
            let mut h = Hasher::new();
            h.update(&data);
            h.finalize()
        };

        if stored_crc != computed_crc {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "frame index CRC32 mismatch: stored=0x{:08x} computed=0x{:08x}",
                    stored_crc, computed_crc
                ),
            ));
        }

        let mut entries = Vec::with_capacity(count as usize);
        let mut cursor = std::io::Cursor::new(&data);
        for _ in 0..count {
            entries.push(FrameIndexEntry::read_from(&mut cursor)?);
        }

        Ok(Self { entries })
    }

    /// Write all entries followed by a CRC32 of the entry data.
    pub fn write_to<W: Write>(&self, w: &mut W) -> io::Result<()> {
        let mut data = Vec::with_capacity(self.entries.len() * FRAME_INDEX_ENTRY_SIZE);
        for entry in &self.entries {
            entry.write_to(&mut data)?;
        }

        let crc = {
            let mut h = Hasher::new();
            h.update(&data);
            h.finalize()
        };

        w.write_all(&data)?;
        w.write_u32::<LittleEndian>(crc)?;
        Ok(())
    }

    /// Total serialized size including the trailing CRC32.
    pub fn serialized_size(&self) -> usize {
        self.entries.len() * FRAME_INDEX_ENTRY_SIZE + 4
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn entry_roundtrip() {
        let entry = FrameIndexEntry {
            offset: 64,
            compressed_size: 1024,
            uncompressed_size: 4096,
        };
        let mut buf = Vec::new();
        entry.write_to(&mut buf).unwrap();
        assert_eq!(buf.len(), FRAME_INDEX_ENTRY_SIZE);

        let mut cursor = Cursor::new(&buf);
        let decoded = FrameIndexEntry::read_from(&mut cursor).unwrap();
        assert_eq!(entry, decoded);
    }

    #[test]
    fn index_roundtrip() {
        let index = FrameIndex {
            entries: vec![
                FrameIndexEntry {
                    offset: 64,
                    compressed_size: 1000,
                    uncompressed_size: 4096,
                },
                FrameIndexEntry {
                    offset: 1064,
                    compressed_size: 900,
                    uncompressed_size: 4096,
                },
                FrameIndexEntry {
                    offset: 1964,
                    compressed_size: 1100,
                    uncompressed_size: 4096,
                },
            ],
        };
        let mut buf = Vec::new();
        index.write_to(&mut buf).unwrap();

        let expected_size = 3 * FRAME_INDEX_ENTRY_SIZE + 4;
        assert_eq!(buf.len(), expected_size);
        assert_eq!(index.serialized_size(), expected_size);

        let mut cursor = Cursor::new(&buf);
        let decoded = FrameIndex::read_from(&mut cursor, 3).unwrap();
        assert_eq!(index, decoded);
    }

    #[test]
    fn index_crc_corruption() {
        let index = FrameIndex {
            entries: vec![FrameIndexEntry {
                offset: 0,
                compressed_size: 100,
                uncompressed_size: 200,
            }],
        };
        let mut buf = Vec::new();
        index.write_to(&mut buf).unwrap();

        // Corrupt one byte of the CRC
        let last = buf.len() - 1;
        buf[last] ^= 0xFF;

        let mut cursor = Cursor::new(&buf);
        let result = FrameIndex::read_from(&mut cursor, 1);
        assert!(result.is_err());
    }
}
