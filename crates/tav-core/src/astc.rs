use crate::error::{TavError, TavResult};
use astcenc_sys::*;
use std::ptr;

/// ASTC encoder quality presets.
#[derive(Debug, Clone, Copy)]
pub enum AstcQuality {
    Fastest,
    Fast,
    Medium,
    Thorough,
    Exhaustive,
}

impl AstcQuality {
    fn to_astcenc_quality(self) -> f32 {
        match self {
            Self::Fastest => ASTCENC_PRE_FASTEST,
            Self::Fast => ASTCENC_PRE_FAST,
            Self::Medium => ASTCENC_PRE_MEDIUM,
            Self::Thorough => ASTCENC_PRE_THOROUGH,
            Self::Exhaustive => ASTCENC_PRE_EXHAUSTIVE,
        }
    }
}

/// Safe wrapper around the astc-encoder library context.
pub struct AstcEncoder {
    context: *mut astcenc_context,
    #[allow(dead_code)]
    config: astcenc_config,
    pub block_width: u32,
    pub block_height: u32,
}

// SAFETY: The astcenc_context is used with single-threaded encoding (thread_count=1)
// and we ensure exclusive access through &mut self on encode/decode methods.
unsafe impl Send for AstcEncoder {}

impl AstcEncoder {
    /// Create a new ASTC encoder/decoder for the given block size.
    pub fn new(block_width: u32, block_height: u32, quality: AstcQuality) -> TavResult<Self> {
        let mut config = unsafe { std::mem::zeroed::<astcenc_config>() };

        let status = unsafe {
            astcenc_config_init(
                astcenc_profile_ASTCENC_PRF_LDR, // LDR profile (8-bit RGBA)
                block_width,
                block_height,
                1, // block_z = 1 for 2D
                quality.to_astcenc_quality(),
                0, // flags
                &mut config,
            )
        };

        if status != astcenc_error_ASTCENC_SUCCESS {
            return Err(TavError::AstcEncode(format!(
                "astcenc_config_init failed: {}",
                astcenc_status_string(status)
            )));
        }

        let thread_count = 1u32;
        let mut context: *mut astcenc_context = ptr::null_mut();

        let status =
            unsafe { astcenc_context_alloc(&config, thread_count, &mut context, ptr::null()) };

        if status != astcenc_error_ASTCENC_SUCCESS {
            return Err(TavError::AstcEncode(format!(
                "astcenc_context_alloc failed: {}",
                astcenc_status_string(status)
            )));
        }

        Ok(Self {
            context,
            config,
            block_width,
            block_height,
        })
    }

    /// Encode an RGBA image to ASTC block data.
    ///
    /// `rgba` must be padded_width * padded_height * 4 bytes.
    /// `padded_width` and `padded_height` must be multiples of block dimensions.
    pub fn encode(
        &mut self,
        rgba: &[u8],
        padded_width: u32,
        padded_height: u32,
    ) -> TavResult<Vec<u8>> {
        assert_eq!(
            rgba.len(),
            (padded_width * padded_height * 4) as usize,
            "RGBA buffer size mismatch"
        );
        assert_eq!(padded_width % self.block_width, 0);
        assert_eq!(padded_height % self.block_height, 0);

        // Reset context for a new image
        let status = unsafe { astcenc_compress_reset(self.context) };
        if status != astcenc_error_ASTCENC_SUCCESS {
            return Err(TavError::AstcEncode(format!(
                "astcenc_compress_reset failed: {}",
                astcenc_status_string(status)
            )));
        }

        let mut slice_ptr = rgba.as_ptr() as *mut u8 as *mut std::ffi::c_void;
        let mut image = astcenc_image {
            dim_x: padded_width,
            dim_y: padded_height,
            dim_z: 1,
            data_type: astcenc_type_ASTCENC_TYPE_U8,
            data: &mut slice_ptr as *mut *mut std::ffi::c_void,
        };

        let blocks_x = padded_width / self.block_width;
        let blocks_y = padded_height / self.block_height;
        let output_size = (blocks_x * blocks_y * 16) as usize;
        let mut output = vec![0u8; output_size];

        let swizzle = astcenc_swizzle {
            r: astcenc_swz_ASTCENC_SWZ_R,
            g: astcenc_swz_ASTCENC_SWZ_G,
            b: astcenc_swz_ASTCENC_SWZ_B,
            a: astcenc_swz_ASTCENC_SWZ_A,
        };

        let status = unsafe {
            astcenc_compress_image(
                self.context,
                &mut image,
                &swizzle,
                output.as_mut_ptr(),
                output_size,
                0, // thread_index
            )
        };

        if status != astcenc_error_ASTCENC_SUCCESS {
            return Err(TavError::AstcEncode(format!(
                "astcenc_compress_image failed: {}",
                astcenc_status_string(status)
            )));
        }

        Ok(output)
    }

    /// Decode ASTC block data back to RGBA.
    ///
    /// Returns a buffer of padded_width * padded_height * 4 bytes.
    pub fn decode(
        &mut self,
        astc_data: &[u8],
        padded_width: u32,
        padded_height: u32,
    ) -> TavResult<Vec<u8>> {
        let status = unsafe { astcenc_decompress_reset(self.context) };
        if status != astcenc_error_ASTCENC_SUCCESS {
            return Err(TavError::AstcDecode(format!(
                "astcenc_decompress_reset failed: {}",
                astcenc_status_string(status)
            )));
        }

        let output_size = (padded_width * padded_height * 4) as usize;
        let mut output = vec![0u8; output_size];

        let mut slice_ptr = output.as_mut_ptr() as *mut std::ffi::c_void;
        let mut image = astcenc_image {
            dim_x: padded_width,
            dim_y: padded_height,
            dim_z: 1,
            data_type: astcenc_type_ASTCENC_TYPE_U8,
            data: &mut slice_ptr as *mut *mut std::ffi::c_void,
        };

        let swizzle = astcenc_swizzle {
            r: astcenc_swz_ASTCENC_SWZ_R,
            g: astcenc_swz_ASTCENC_SWZ_G,
            b: astcenc_swz_ASTCENC_SWZ_B,
            a: astcenc_swz_ASTCENC_SWZ_A,
        };

        let status = unsafe {
            astcenc_decompress_image(
                self.context,
                astc_data.as_ptr(),
                astc_data.len(),
                &mut image,
                &swizzle,
                0,
            )
        };

        if status != astcenc_error_ASTCENC_SUCCESS {
            return Err(TavError::AstcDecode(format!(
                "astcenc_decompress_image failed: {}",
                astcenc_status_string(status)
            )));
        }

        Ok(output)
    }
}

impl Drop for AstcEncoder {
    fn drop(&mut self) {
        if !self.context.is_null() {
            unsafe { astcenc_context_free(self.context) };
        }
    }
}

/// Get a human-readable string for an astcenc error status.
fn astcenc_status_string(status: astcenc_error) -> String {
    let ptr = unsafe { astcenc_get_error_string(status) };
    if ptr.is_null() {
        format!("unknown error ({})", status)
    } else {
        unsafe { std::ffi::CStr::from_ptr(ptr) }
            .to_string_lossy()
            .into_owned()
    }
}
