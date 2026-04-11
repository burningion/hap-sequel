//! Wall-clock frame pacing. Looped playback driven by header fps.

use std::time::{Duration, Instant};

pub struct Pacer {
    start: Instant,
    period: Duration,
    frame_count: u32,
    last_index: Option<u32>,
}

impl Pacer {
    pub fn new(fps_num: u32, fps_den: u32, frame_count: u32) -> Self {
        // period = fps_den / fps_num seconds
        let period_nanos =
            (1_000_000_000u128 * fps_den as u128) / fps_num.max(1) as u128;
        Self {
            start: Instant::now(),
            period: Duration::from_nanos(period_nanos as u64),
            frame_count: frame_count.max(1),
            last_index: None,
        }
    }

    /// Compute the current target frame index from wall clock.
    pub fn current_frame_index(&self) -> u32 {
        let elapsed = self.start.elapsed();
        let nanos = elapsed.as_nanos();
        let period_nanos = self.period.as_nanos().max(1);
        let raw = (nanos / period_nanos) as u64;
        (raw % self.frame_count as u64) as u32
    }

    /// Sleep (coarse) + spin (fine) until the next frame's wall-clock deadline.
    /// Returns the frame index to render.
    pub fn wait_for_next_frame(&mut self) -> u32 {
        let target = match self.last_index {
            None => 0,
            Some(last) => (last + 1) % self.frame_count,
        };
        // Deadline for `target` (absolute from start), without loop wrap —
        // we compute on a monotonically increasing counter so pacing doesn't
        // snap back on wrap.
        let abs_frame = match self.last_index {
            None => 0u64,
            Some(_) => {
                // elapsed / period + 1, but clamped so we catch up smoothly
                let elapsed = self.start.elapsed().as_nanos();
                let period = self.period.as_nanos().max(1);
                (elapsed / period + 1) as u64
            }
        };
        let deadline_nanos = abs_frame as u128 * self.period.as_nanos();
        let deadline = self.start + Duration::from_nanos(deadline_nanos as u64);

        let now = Instant::now();
        if deadline > now {
            let remaining = deadline - now;
            // Coarse sleep leaving ~300 µs for spin-wait.
            let margin = Duration::from_micros(300);
            if remaining > margin {
                std::thread::sleep(remaining - margin);
            }
            while Instant::now() < deadline {
                std::hint::spin_loop();
            }
        }

        self.last_index = Some(target);
        target
    }
}
