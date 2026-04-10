/// BT.709 to BT.2020 color matrix (3x3, row-major).
///
/// Converts linear-light BT.709 RGB to linear-light BT.2020 RGB.
pub const BT709_TO_BT2020: [[f32; 3]; 3] = [
    [0.6274, 0.3293, 0.0433],
    [0.0691, 0.9195, 0.0114],
    [0.0164, 0.0880, 0.8956],
];

/// Apply the BT.709→BT.2020 matrix to a linear RGB triple.
pub fn bt709_to_bt2020(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let m = &BT709_TO_BT2020;
    (
        m[0][0] * r + m[0][1] * g + m[0][2] * b,
        m[1][0] * r + m[1][1] * g + m[1][2] * b,
        m[2][0] * r + m[2][1] * g + m[2][2] * b,
    )
}

/// sRGB Electro-Optical Transfer Function (EOTF): sRGB gamma → linear.
pub fn srgb_eotf(v: f32) -> f32 {
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

/// sRGB Opto-Electronic Transfer Function (OETF): linear → sRGB gamma.
pub fn srgb_oetf(v: f32) -> f32 {
    if v <= 0.0031308 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

/// Premultiply alpha: multiply RGB channels by alpha.
pub fn premultiply_alpha(rgba: &mut [u8]) {
    assert!(rgba.len() % 4 == 0);
    for pixel in rgba.chunks_exact_mut(4) {
        let a = pixel[3] as f32 / 255.0;
        pixel[0] = (pixel[0] as f32 * a).round().min(255.0) as u8;
        pixel[1] = (pixel[1] as f32 * a).round().min(255.0) as u8;
        pixel[2] = (pixel[2] as f32 * a).round().min(255.0) as u8;
    }
}

/// Unpremultiply alpha: divide RGB channels by alpha.
pub fn unpremultiply_alpha(rgba: &mut [u8]) {
    assert!(rgba.len() % 4 == 0);
    for pixel in rgba.chunks_exact_mut(4) {
        let a = pixel[3] as f32 / 255.0;
        if a > 0.0 {
            pixel[0] = (pixel[0] as f32 / a).round().min(255.0) as u8;
            pixel[1] = (pixel[1] as f32 / a).round().min(255.0) as u8;
            pixel[2] = (pixel[2] as f32 / a).round().min(255.0) as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn srgb_roundtrip() {
        for i in 0..=255 {
            let v = i as f32 / 255.0;
            let linear = srgb_eotf(v);
            let back = srgb_oetf(linear);
            assert!((v - back).abs() < 0.002, "roundtrip failed for {}", v);
        }
    }

    #[test]
    fn srgb_eotf_boundaries() {
        assert!((srgb_eotf(0.0) - 0.0).abs() < 1e-6);
        assert!((srgb_eotf(1.0) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn bt709_to_bt2020_identity_like() {
        // Pure white should map near white
        let (r, g, b) = bt709_to_bt2020(1.0, 1.0, 1.0);
        assert!((r - 1.0).abs() < 0.01);
        assert!((g - 1.0).abs() < 0.01);
        assert!((b - 1.0).abs() < 0.01);
    }

    #[test]
    fn premultiply_alpha_basic() {
        let mut pixels = vec![200u8, 100, 50, 128]; // ~50% alpha
        premultiply_alpha(&mut pixels);
        assert_eq!(pixels[0], 100); // 200 * 128/255 ≈ 100
        assert_eq!(pixels[3], 128); // alpha unchanged
    }

    #[test]
    fn premultiply_zero_alpha() {
        let mut pixels = vec![255, 255, 255, 0];
        premultiply_alpha(&mut pixels);
        assert_eq!(pixels[0], 0);
        assert_eq!(pixels[1], 0);
        assert_eq!(pixels[2], 0);
    }

    #[test]
    fn unpremultiply_roundtrip() {
        let original = vec![200u8, 100, 50, 200];
        let mut pixels = original.clone();
        premultiply_alpha(&mut pixels);
        unpremultiply_alpha(&mut pixels);
        // Allow ±1 rounding error
        for i in 0..3 {
            assert!(
                (pixels[i] as i16 - original[i] as i16).abs() <= 1,
                "channel {} mismatch: {} vs {}",
                i,
                pixels[i],
                original[i]
            );
        }
    }
}
