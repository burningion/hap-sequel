use thiserror::Error;

#[derive(Debug, Error)]
pub enum TavError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("ASTC encoder error: {0}")]
    AstcEncode(String),

    #[error("ASTC decoder error: {0}")]
    AstcDecode(String),

    #[error("compression error: {0}")]
    Compression(String),

    #[error("decompression error: {0}")]
    Decompression(String),

    #[error("invalid TAV file: {0}")]
    InvalidFile(String),

    #[error("unsupported pixel format: {0:?}")]
    UnsupportedPixelFormat(tav_format::PixelFormat),

    #[error("frame index out of range: {index} >= {count}")]
    FrameOutOfRange { index: u32, count: u32 },

    #[error("dimension error: {0}")]
    InvalidDimension(String),
}

pub type TavResult<T> = Result<T, TavError>;
