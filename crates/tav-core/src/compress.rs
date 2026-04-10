use crate::error::{TavError, TavResult};
use tav_format::Compression;

/// Trait for frame-level compression/decompression.
pub trait FrameCompressor: Send {
    fn compress(&self, data: &[u8]) -> TavResult<Vec<u8>>;
    fn decompress(&self, data: &[u8], uncompressed_size: usize) -> TavResult<Vec<u8>>;
    fn compression_type(&self) -> Compression;
}

/// No compression — pass through data unchanged.
pub struct NoneCompressor;

impl FrameCompressor for NoneCompressor {
    fn compress(&self, data: &[u8]) -> TavResult<Vec<u8>> {
        Ok(data.to_vec())
    }

    fn decompress(&self, data: &[u8], _uncompressed_size: usize) -> TavResult<Vec<u8>> {
        Ok(data.to_vec())
    }

    fn compression_type(&self) -> Compression {
        Compression::None
    }
}

/// CPU-based ZSTD compression using the `zstd` crate.
#[cfg(feature = "cpu-zstd")]
pub struct CpuZstdCompressor {
    /// Compression level (1-22, default 3).
    pub level: i32,
}

#[cfg(feature = "cpu-zstd")]
impl CpuZstdCompressor {
    pub fn new(level: i32) -> Self {
        Self { level }
    }
}

#[cfg(feature = "cpu-zstd")]
impl Default for CpuZstdCompressor {
    fn default() -> Self {
        Self { level: 3 }
    }
}

#[cfg(feature = "cpu-zstd")]
impl FrameCompressor for CpuZstdCompressor {
    fn compress(&self, data: &[u8]) -> TavResult<Vec<u8>> {
        zstd::bulk::compress(data, self.level)
            .map_err(|e| TavError::Compression(format!("zstd compress: {}", e)))
    }

    fn decompress(&self, data: &[u8], uncompressed_size: usize) -> TavResult<Vec<u8>> {
        let mut buf = vec![0u8; uncompressed_size];
        let n = zstd::bulk::decompress_to_buffer(data, &mut buf)
            .map_err(|e| TavError::Decompression(format!("zstd decompress: {}", e)))?;
        if n != uncompressed_size {
            return Err(TavError::Decompression(format!(
                "zstd: expected {} bytes, got {}",
                uncompressed_size, n
            )));
        }
        Ok(buf)
    }

    fn compression_type(&self) -> Compression {
        Compression::Zstd
    }
}

/// Create a compressor for the given compression type.
pub fn create_compressor(compression: Compression) -> TavResult<Box<dyn FrameCompressor>> {
    match compression {
        Compression::None => Ok(Box::new(NoneCompressor)),
        #[cfg(feature = "cpu-zstd")]
        Compression::Zstd => Ok(Box::new(CpuZstdCompressor::default())),
        #[cfg(not(feature = "cpu-zstd"))]
        Compression::Zstd => Err(TavError::Compression(
            "zstd support not compiled in (enable cpu-zstd feature)".into(),
        )),
        Compression::GDeflate => Err(TavError::Compression(
            "GDeflate requires nvCOMP (enable nvcomp feature)".into(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn none_compressor_passthrough() {
        let c = NoneCompressor;
        let data = vec![1, 2, 3, 4, 5];
        let compressed = c.compress(&data).unwrap();
        assert_eq!(compressed, data);
        let decompressed = c.decompress(&compressed, data.len()).unwrap();
        assert_eq!(decompressed, data);
        assert_eq!(c.compression_type(), Compression::None);
    }

    #[cfg(feature = "cpu-zstd")]
    #[test]
    fn zstd_roundtrip() {
        let c = CpuZstdCompressor::default();
        // Use a larger buffer to ensure zstd works properly
        let data: Vec<u8> = (0..4096).map(|i| (i % 256) as u8).collect();
        let compressed = c.compress(&data).unwrap();
        let decompressed = c.decompress(&compressed, data.len()).unwrap();
        assert_eq!(decompressed, data);
        assert_eq!(c.compression_type(), Compression::Zstd);
    }

    #[cfg(feature = "cpu-zstd")]
    #[test]
    fn zstd_compresses_repetitive_data() {
        let c = CpuZstdCompressor::new(3);
        let data = vec![42u8; 65536];
        let compressed = c.compress(&data).unwrap();
        assert!(
            compressed.len() < data.len() / 10,
            "expected significant compression for repetitive data"
        );
    }

    #[test]
    fn create_compressor_none() {
        let c = create_compressor(Compression::None).unwrap();
        assert_eq!(c.compression_type(), Compression::None);
    }

    #[cfg(feature = "cpu-zstd")]
    #[test]
    fn create_compressor_zstd() {
        let c = create_compressor(Compression::Zstd).unwrap();
        assert_eq!(c.compression_type(), Compression::Zstd);
    }
}
