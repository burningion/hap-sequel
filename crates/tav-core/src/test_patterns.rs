/// Generate a horizontal gradient RGBA image.
/// Left edge = (0, 0, 0, 255), right edge = (255, 255, 255, 255).
pub fn gradient(width: u32, height: u32) -> Vec<u8> {
    let mut buf = vec![0u8; (width * height * 4) as usize];
    for y in 0..height {
        for x in 0..width {
            let t = if width > 1 {
                (x as f32) / (width as f32 - 1.0)
            } else {
                0.5
            };
            let v = (t * 255.0).round() as u8;
            let offset = ((y * width + x) * 4) as usize;
            buf[offset] = v;
            buf[offset + 1] = v;
            buf[offset + 2] = v;
            buf[offset + 3] = 255;
        }
    }
    buf
}

/// Generate a checkerboard pattern with `cell_size` pixel blocks.
pub fn checkerboard(width: u32, height: u32, cell_size: u32) -> Vec<u8> {
    let mut buf = vec![0u8; (width * height * 4) as usize];
    for y in 0..height {
        for x in 0..width {
            let is_white = ((x / cell_size) + (y / cell_size)) % 2 == 0;
            let v = if is_white { 255u8 } else { 0u8 };
            let offset = ((y * width + x) * 4) as usize;
            buf[offset] = v;
            buf[offset + 1] = v;
            buf[offset + 2] = v;
            buf[offset + 3] = 255;
        }
    }
    buf
}

/// Generate a solid color RGBA image.
pub fn solid(width: u32, height: u32, r: u8, g: u8, b: u8, a: u8) -> Vec<u8> {
    let mut buf = vec![0u8; (width * height * 4) as usize];
    for pixel in buf.chunks_exact_mut(4) {
        pixel[0] = r;
        pixel[1] = g;
        pixel[2] = b;
        pixel[3] = a;
    }
    buf
}

/// Generate a pseudo-random noise RGBA image using a simple LCG.
pub fn noise(width: u32, height: u32, seed: u32) -> Vec<u8> {
    let mut buf = vec![0u8; (width * height * 4) as usize];
    let mut state = seed.wrapping_add(1); // avoid 0 seed
    for pixel in buf.chunks_exact_mut(4) {
        // LCG: Numerical Recipes constants
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        let v = (state >> 16) as u8;
        pixel[0] = v;
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        pixel[1] = (state >> 16) as u8;
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        pixel[2] = (state >> 16) as u8;
        pixel[3] = 255;
    }
    buf
}

/// Generate gradient with variable alpha (for testing alpha handling).
pub fn gradient_alpha(width: u32, height: u32) -> Vec<u8> {
    let mut buf = vec![0u8; (width * height * 4) as usize];
    for y in 0..height {
        for x in 0..width {
            let tx = if width > 1 {
                (x as f32) / (width as f32 - 1.0)
            } else {
                0.5
            };
            let ty = if height > 1 {
                (y as f32) / (height as f32 - 1.0)
            } else {
                0.5
            };
            let offset = ((y * width + x) * 4) as usize;
            buf[offset] = (tx * 255.0).round() as u8;
            buf[offset + 1] = (ty * 255.0).round() as u8;
            buf[offset + 2] = ((1.0 - tx) * 255.0).round() as u8;
            buf[offset + 3] = (ty * 255.0).round() as u8;
        }
    }
    buf
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gradient_dimensions() {
        let img = gradient(100, 50);
        assert_eq!(img.len(), 100 * 50 * 4);
    }

    #[test]
    fn gradient_endpoints() {
        let img = gradient(256, 1);
        // First pixel should be black
        assert_eq!(img[0], 0);
        assert_eq!(img[3], 255);
        // Last pixel should be white
        let last = 255 * 4;
        assert_eq!(img[last], 255);
        assert_eq!(img[last + 3], 255);
    }

    #[test]
    fn checkerboard_pattern() {
        let img = checkerboard(8, 8, 4);
        // Top-left cell (white)
        assert_eq!(img[0], 255);
        // First pixel of second cell (4,0) = black
        assert_eq!(img[4 * 4], 0);
    }

    #[test]
    fn solid_color() {
        let img = solid(2, 2, 100, 150, 200, 250);
        for pixel in img.chunks_exact(4) {
            assert_eq!(pixel, &[100, 150, 200, 250]);
        }
    }

    #[test]
    fn noise_deterministic() {
        let a = noise(16, 16, 42);
        let b = noise(16, 16, 42);
        assert_eq!(a, b);

        let c = noise(16, 16, 99);
        assert_ne!(a, c);
    }
}
