//! mmap-backed frame source. For `Compression::None`, returns slices directly
//! into the mapped file (zero copy). For `Compression::Zstd`, decompresses into
//! a caller-provided scratch buffer via the zero-alloc `decompress_into` API.

use std::fs::File;
use std::io::Cursor;
use std::path::Path;

use memmap2::{Advice, Mmap};
use tav_core::compress::{create_compressor, FrameCompressor};
use tav_core::io::TavReader;
use tav_format::{Compression, FrameIndex, TavHeader};

use crate::error::{PlayerError, PlayerResult};

pub struct MmapSource {
    _file: File,
    mmap: Mmap,
    header: TavHeader,
    index: FrameIndex,
    decompressor: Box<dyn FrameCompressor>,
}

impl MmapSource {
    pub fn open(path: &Path) -> PlayerResult<Self> {
        let file = File::open(path)?;
        let mmap = unsafe { Mmap::map(&file)? };

        // Hint sequential access — the OS will prefetch aggressively.
        let _ = mmap.advise(Advice::Sequential);

        // Parse header/index via TavReader over a cursor into the mapped bytes.
        // The TavReader is dropped after extraction; we keep clones of header + index.
        let (header, index) = {
            let reader = TavReader::open(Cursor::new(&mmap[..]))?;
            (reader.header.clone(), reader.index.clone())
        };

        let decompressor = create_compressor(header.compression)?;

        Ok(Self {
            _file: file,
            mmap,
            header,
            index,
            decompressor,
        })
    }

    pub fn header(&self) -> &TavHeader {
        &self.header
    }

    pub fn frame_count(&self) -> u32 {
        self.header.frame_count
    }

    /// Size in bytes of one uncompressed ASTC frame (width × height × block size).
    pub fn uncompressed_frame_size(&self) -> usize {
        tav_format::compute_uncompressed_frame_size(
            self.header.width,
            self.header.height,
            self.header.pixel_format,
        ) as usize
    }

    /// Largest compressed frame in the file — used to size the staging buffer.
    pub fn max_compressed_size(&self) -> usize {
        self.index
            .entries
            .iter()
            .map(|e| e.compressed_size as usize)
            .max()
            .unwrap_or(0)
    }

    /// Return a slice of raw ASTC blocks for `frame_index`.
    ///
    /// - With `Compression::None`, returns a slice directly into the mmap —
    ///   no allocation, no copy, no syscalls in steady state.
    /// - With `Compression::Zstd`, `scratch` is resized to the uncompressed
    ///   size and filled via `decompress_into`.
    pub fn frame_blocks<'a>(
        &'a self,
        frame_index: u32,
        scratch: &'a mut Vec<u8>,
    ) -> PlayerResult<&'a [u8]> {
        if frame_index >= self.header.frame_count {
            return Err(PlayerError::Msg(format!(
                "frame {} out of range (count {})",
                frame_index, self.header.frame_count
            )));
        }
        let entry = &self.index.entries[frame_index as usize];
        let start = entry.offset as usize;
        let comp_end = start + entry.compressed_size as usize;
        let compressed = &self.mmap[start..comp_end];

        if self.header.compression == Compression::None {
            Ok(compressed)
        } else {
            scratch.resize(entry.uncompressed_size as usize, 0);
            self.decompressor.decompress_into(compressed, scratch)?;
            Ok(&scratch[..])
        }
    }
}
