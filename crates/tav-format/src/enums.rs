use bitflags::bitflags;

/// GPU texture pixel format stored in TAV frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum PixelFormat {
    Astc4x4 = 0x01,
    Astc5x5 = 0x02,
    Astc6x6 = 0x03,
    Astc8x8 = 0x04,
    Bc7 = 0x10,
}

impl TryFrom<u8> for PixelFormat {
    type Error = u8;
    fn try_from(v: u8) -> Result<Self, u8> {
        match v {
            0x01 => Ok(Self::Astc4x4),
            0x02 => Ok(Self::Astc5x5),
            0x03 => Ok(Self::Astc6x6),
            0x04 => Ok(Self::Astc8x8),
            0x10 => Ok(Self::Bc7),
            _ => Err(v),
        }
    }
}

impl PixelFormat {
    /// Returns (block_width, block_height) for ASTC formats, or (4, 4) for BC7.
    pub fn block_dimensions(self) -> (u32, u32) {
        match self {
            Self::Astc4x4 => (4, 4),
            Self::Astc5x5 => (5, 5),
            Self::Astc6x6 => (6, 6),
            Self::Astc8x8 => (8, 8),
            Self::Bc7 => (4, 4),
        }
    }

    /// All ASTC and BC7 blocks are 16 bytes (128 bits).
    pub fn bytes_per_block(self) -> u32 {
        16
    }
}

/// Compression algorithm applied to encoded texture data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Compression {
    None = 0x00,
    Zstd = 0x01,
    GDeflate = 0x02,
}

impl TryFrom<u8> for Compression {
    type Error = u8;
    fn try_from(v: u8) -> Result<Self, u8> {
        match v {
            0x00 => Ok(Self::None),
            0x01 => Ok(Self::Zstd),
            0x02 => Ok(Self::GDeflate),
            _ => Err(v),
        }
    }
}

/// Color space of the source video data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Colorspace {
    Bt709 = 0x01,
    Bt2020Linear = 0x02,
    Bt2020Gamma = 0x03,
}

impl TryFrom<u8> for Colorspace {
    type Error = u8;
    fn try_from(v: u8) -> Result<Self, u8> {
        match v {
            0x01 => Ok(Self::Bt709),
            0x02 => Ok(Self::Bt2020Linear),
            0x03 => Ok(Self::Bt2020Gamma),
            _ => Err(v),
        }
    }
}

/// How alpha is stored in the texture data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum AlphaMode {
    Premultiplied = 0x01,
    Straight = 0x02,
}

impl TryFrom<u8> for AlphaMode {
    type Error = u8;
    fn try_from(v: u8) -> Result<Self, u8> {
        match v {
            0x01 => Ok(Self::Premultiplied),
            0x02 => Ok(Self::Straight),
            _ => Err(v),
        }
    }
}

bitflags! {
    /// Per-file flags stored in the header.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub struct Flags: u16 {
        /// Frame index is present (always set for valid files).
        const HAS_INDEX = 0x0001;
        /// File uses GPU-accelerated compression (nvCOMP).
        const GPU_COMPRESSED = 0x0002;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixel_format_roundtrip() {
        for fmt in [
            PixelFormat::Astc4x4,
            PixelFormat::Astc5x5,
            PixelFormat::Astc6x6,
            PixelFormat::Astc8x8,
            PixelFormat::Bc7,
        ] {
            let v = fmt as u8;
            assert_eq!(PixelFormat::try_from(v), Ok(fmt));
        }
        assert!(PixelFormat::try_from(0xFF).is_err());
    }

    #[test]
    fn compression_roundtrip() {
        for c in [Compression::None, Compression::Zstd, Compression::GDeflate] {
            let v = c as u8;
            assert_eq!(Compression::try_from(v), Ok(c));
        }
    }

    #[test]
    fn colorspace_roundtrip() {
        for cs in [
            Colorspace::Bt709,
            Colorspace::Bt2020Linear,
            Colorspace::Bt2020Gamma,
        ] {
            let v = cs as u8;
            assert_eq!(Colorspace::try_from(v), Ok(cs));
        }
    }

    #[test]
    fn alpha_mode_roundtrip() {
        for am in [AlphaMode::Premultiplied, AlphaMode::Straight] {
            let v = am as u8;
            assert_eq!(AlphaMode::try_from(v), Ok(am));
        }
    }

    #[test]
    fn block_dimensions() {
        assert_eq!(PixelFormat::Astc4x4.block_dimensions(), (4, 4));
        assert_eq!(PixelFormat::Astc6x6.block_dimensions(), (6, 6));
        assert_eq!(PixelFormat::Bc7.block_dimensions(), (4, 4));
    }

    #[test]
    fn flags_bitflags() {
        let f = Flags::HAS_INDEX | Flags::GPU_COMPRESSED;
        assert!(f.contains(Flags::HAS_INDEX));
        assert!(f.contains(Flags::GPU_COMPRESSED));
        assert_eq!(f.bits(), 0x0003);
    }
}
