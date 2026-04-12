//! Bounce physics for the two-video test mode.
//!
//! Each `BouncingQuad` holds a pixel-space position, velocity, and display size.
//! Call `update` every frame with the elapsed `dt` and window dimensions to
//! advance the position and reflect off edges.

pub struct BouncingQuad {
    pub x: f32,
    pub y: f32,
    pub vx: f32,
    pub vy: f32,
    pub width: f32,
    pub height: f32,
}

impl BouncingQuad {
    /// Create a quad scaled to `scale` fraction of the window (aspect-preserved).
    pub fn new(
        video_w: u32,
        video_h: u32,
        window_w: u32,
        window_h: u32,
        scale: f32,
        initial_pos: (f32, f32),
        initial_vel: (f32, f32),
    ) -> Self {
        let max_w = window_w as f32 * scale;
        let max_h = window_h as f32 * scale;
        let aspect = video_w as f32 / video_h.max(1) as f32;

        let (w, h) = if max_w / aspect <= max_h {
            (max_w, max_w / aspect)
        } else {
            (max_h * aspect, max_h)
        };

        Self {
            x: initial_pos.0,
            y: initial_pos.1,
            vx: initial_vel.0,
            vy: initial_vel.1,
            width: w,
            height: h,
        }
    }

    /// Advance position and reflect off window edges.
    pub fn update(&mut self, dt: f32, window_w: f32, window_h: f32) {
        self.x += self.vx * dt;
        self.y += self.vy * dt;

        // Reflect horizontally
        if self.x < 0.0 {
            self.x = -self.x;
            self.vx = self.vx.abs();
        }
        let max_x = (window_w - self.width).max(0.0);
        if self.x > max_x {
            self.x = 2.0 * max_x - self.x;
            self.vx = -self.vx.abs();
        }

        // Reflect vertically
        if self.y < 0.0 {
            self.y = -self.y;
            self.vy = self.vy.abs();
        }
        let max_y = (window_h - self.height).max(0.0);
        if self.y > max_y {
            self.y = 2.0 * max_y - self.y;
            self.vy = -self.vy.abs();
        }

        // Clamp in case of extreme dt
        self.x = self.x.clamp(0.0, max_x);
        self.y = self.y.clamp(0.0, max_y);
    }

    /// Convert pixel-space rect to NDC for the push constant.
    /// NDC X: -1 (left) to +1 (right), Y: -1 (top) to +1 (bottom).
    pub fn to_ndc_rect(&self, window_w: f32, window_h: f32) -> [f32; 4] {
        [
            2.0 * self.x / window_w - 1.0,
            2.0 * self.y / window_h - 1.0,
            2.0 * self.width / window_w,
            2.0 * self.height / window_h,
        ]
    }
}
