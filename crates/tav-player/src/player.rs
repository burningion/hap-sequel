//! Top-level player: wires the mmap source, Vulkan renderer, and wall-clock
//! pacer into a winit `ApplicationHandler`.

use std::path::PathBuf;
use std::sync::Arc;

use ash::vk;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Window, WindowId};

use crate::error::{PlayerError, PlayerResult};
use crate::pacing::Pacer;
use crate::source::MmapSource;
use crate::vulkan::{Renderer, Swapchain, VkContext};

pub struct Player {
    source: MmapSource,
    validation: bool,
    scratch: Vec<u8>,
    // Lazily initialized after winit creates the window.
    window: Option<Arc<Window>>,
    vk: Option<VkState>,
    pacer: Pacer,
    last_frame_index: Option<u32>,
}

struct VkState {
    ctx: VkContext,
    swapchain: Swapchain,
    renderer: Renderer,
}

impl Player {
    pub fn new(path: PathBuf, validation: bool) -> PlayerResult<Self> {
        let source = MmapSource::open(&path)?;
        let header = source.header().clone();
        let pacer = Pacer::new(header.fps_num, header.fps_den, source.frame_count());

        eprintln!(
            "tav-player: {} — {}x{} {:?} {:?} {}/{} fps {} frames",
            path.display(),
            header.width,
            header.height,
            header.pixel_format,
            header.compression,
            header.fps_num,
            header.fps_den,
            header.frame_count
        );

        Ok(Self {
            source,
            validation,
            scratch: Vec::new(),
            window: None,
            vk: None,
            pacer,
            last_frame_index: None,
        })
    }

    pub fn run(mut self) -> PlayerResult<()> {
        let event_loop = EventLoop::new()?;
        event_loop.set_control_flow(ControlFlow::Poll);
        event_loop.run_app(&mut self)?;
        Ok(())
    }

    fn init_vulkan(&mut self, event_loop: &ActiveEventLoop) -> PlayerResult<()> {
        let header = self.source.header().clone();
        let attrs = Window::default_attributes()
            .with_title(format!(
                "tav-player — {}x{}",
                header.width, header.height
            ))
            .with_inner_size(LogicalSize::new(
                header.width as f64,
                header.height as f64,
            ));
        let window = Arc::new(event_loop.create_window(attrs)?);

        let display_handle = window.display_handle()?.as_raw();
        let window_handle = window.window_handle()?.as_raw();

        let mut ctx = VkContext::new(display_handle, window_handle, self.validation)?;

        let window_size = window.inner_size();
        let extent = vk::Extent2D {
            width: window_size.width.max(1),
            height: window_size.height.max(1),
        };
        let swapchain = Swapchain::new(&ctx, extent)?;

        // Staging buffer needs to fit the largest compressed frame.
        // For Compression::None that equals the uncompressed frame size.
        let staging_size = self
            .source
            .max_compressed_size()
            .max(self.source.uncompressed_frame_size());

        let renderer = Renderer::new(
            &mut ctx,
            &swapchain,
            header.pixel_format,
            header.width,
            header.height,
            staging_size,
        )?;

        self.window = Some(window);
        self.vk = Some(VkState {
            ctx,
            swapchain,
            renderer,
        });
        Ok(())
    }

    fn recreate_swapchain(&mut self) -> PlayerResult<()> {
        let Some(vk) = self.vk.as_mut() else { return Ok(()); };
        let Some(window) = self.window.as_ref() else { return Ok(()); };
        let size = window.inner_size();
        if size.width == 0 || size.height == 0 {
            return Ok(());
        }
        unsafe {
            let _ = vk.ctx.device.device_wait_idle();
        }
        vk.swapchain.destroy(&vk.ctx);
        vk.swapchain = Swapchain::new(
            &vk.ctx,
            vk::Extent2D {
                width: size.width,
                height: size.height,
            },
        )?;
        Ok(())
    }

    fn draw(&mut self) -> PlayerResult<()> {
        let frame_index = self.pacer.wait_for_next_frame();
        // Skip if we'd render the same frame again back-to-back (vsync can cause this).
        if self.last_frame_index == Some(frame_index) {
            return Ok(());
        }
        let blocks = self.source.frame_blocks(frame_index, &mut self.scratch)?;

        let Some(vk) = self.vk.as_mut() else { return Ok(()); };
        let ok = vk.renderer.render_frame(&vk.ctx, &vk.swapchain, blocks)?;
        if !ok {
            self.recreate_swapchain()?;
        }
        self.last_frame_index = Some(frame_index);
        Ok(())
    }
}

impl ApplicationHandler for Player {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.vk.is_none() {
            if let Err(e) = self.init_vulkan(event_loop) {
                eprintln!("tav-player: init failed: {}", e);
                event_loop.exit();
            }
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::CloseRequested => {
                event_loop.exit();
            }
            WindowEvent::Resized(_) => {
                if let Err(e) = self.recreate_swapchain() {
                    eprintln!("tav-player: recreate swapchain: {}", e);
                    event_loop.exit();
                }
            }
            WindowEvent::RedrawRequested => {
                if let Err(e) = self.draw() {
                    eprintln!("tav-player: draw: {}", e);
                    event_loop.exit();
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, _event_loop: &ActiveEventLoop) {
        // Continuously request redraws — pacing is handled inside `draw`.
        if let Some(window) = self.window.as_ref() {
            window.request_redraw();
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        if let Some(mut vk) = self.vk.take() {
            unsafe {
                let _ = vk.ctx.device.device_wait_idle();
            }
            vk.renderer.destroy(&mut vk.ctx);
            vk.swapchain.destroy(&vk.ctx);
            // VkContext Drop impl handles instance/device/surface.
        }
    }
}

#[allow(dead_code)]
fn _unused(_: &PlayerError) {}
