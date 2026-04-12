//! Low-latency Vulkan player for TAV video files.
//!
//! The player mmaps the `.tav` file, uploads each frame's raw ASTC blocks directly
//! into a `VK_FORMAT_ASTC_*_UNORM_BLOCK` texture (no CPU ASTC decode), and
//! presents via a fullscreen triangle. Targets Vulkan 1.3 on Jetson AGX Thor.

pub mod bounce;
pub mod bounce_player;
pub mod error;
pub mod pacing;
pub mod player;
pub mod source;
pub mod vulkan;

pub use bounce_player::BouncePlayer;
pub use error::{PlayerError, PlayerResult};
pub use player::Player;
pub use source::MmapSource;
