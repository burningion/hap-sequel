//! Vulkan backend for the player. Consolidated into a small set of modules
//! to keep boilerplate low:
//!
//! - `context`  — instance + physical/logical device + queue + gpu-allocator
//! - `swapchain` — surface + swapchain + image views
//! - `renderer` — pipeline + persistent staging buffer + ASTC image + per-frame
//!                sync + the hot-path `render_frame` function

pub mod bounce_renderer;
pub mod context;
pub mod renderer;
pub mod swapchain;

pub use bounce_renderer::BounceRenderer;
pub use context::VkContext;
pub use renderer::Renderer;
pub use swapchain::Swapchain;
