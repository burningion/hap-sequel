use thiserror::Error;

#[derive(Debug, Error)]
pub enum PlayerError {
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),

    #[error("tav-core error: {0}")]
    Tav(#[from] tav_core::error::TavError),

    #[error("Vulkan error: {0:?}")]
    Vulkan(ash::vk::Result),

    #[error("Vulkan loader: {0}")]
    VulkanLoading(#[from] ash::LoadingError),

    #[error("GPU allocator: {0}")]
    Allocator(#[from] gpu_allocator::AllocationError),

    #[error("winit OS error: {0}")]
    WinitOs(#[from] winit::error::OsError),

    #[error("winit event loop: {0}")]
    WinitEventLoop(#[from] winit::error::EventLoopError),

    #[error("window handle: {0}")]
    HandleError(#[from] raw_window_handle::HandleError),

    #[error("{0}")]
    Msg(String),
}

impl From<ash::vk::Result> for PlayerError {
    fn from(r: ash::vk::Result) -> Self {
        PlayerError::Vulkan(r)
    }
}

impl From<&str> for PlayerError {
    fn from(s: &str) -> Self {
        PlayerError::Msg(s.into())
    }
}

impl From<String> for PlayerError {
    fn from(s: String) -> Self {
        PlayerError::Msg(s)
    }
}

pub type PlayerResult<T> = Result<T, PlayerError>;
