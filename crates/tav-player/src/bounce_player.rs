//! BouncePlayer — two-video bounce test mode.
//!
//! Opens two `.tav` files and renders them as scaled, bouncing quads on a
//! shared window.  Each video independently tracks its own frame index via
//! wall-clock pacing; the render loop runs at display refresh rate.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use ash::vk;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Window, WindowId};

use crate::bounce::BouncingQuad;
use crate::error::PlayerResult;
use crate::pacing::Pacer;
use crate::source::MmapSource;
use crate::vulkan::bounce_renderer::{BounceRenderer, VideoDesc};
use crate::vulkan::{Swapchain, VkContext};

const DEFAULT_WINDOW_W: u32 = 1280;
const DEFAULT_WINDOW_H: u32 = 720;
const QUAD_SCALE: f32 = 0.4;

pub struct BouncePlayer {
    sources: [MmapSource; 2],
    validation: bool,
    scratches: [Vec<u8>; 2],
    pacers: [Pacer; 2],
    last_frame_indices: [Option<u32>; 2],
    quads: Option<[BouncingQuad; 2]>,
    last_tick: Instant,
    window: Option<Arc<Window>>,
    vk: Option<BounceVkState>,
}

struct BounceVkState {
    ctx: VkContext,
    swapchain: Swapchain,
    renderer: BounceRenderer,
}

impl BouncePlayer {
    pub fn new(path_a: PathBuf, path_b: PathBuf, validation: bool) -> PlayerResult<Self> {
        let src_a = MmapSource::open(&path_a)?;
        let src_b = MmapSource::open(&path_b)?;

        let ha = src_a.header().clone();
        let hb = src_b.header().clone();

        eprintln!(
            "tav-player bounce: A = {} — {}x{} {:?} {}/{} fps {} frames",
            path_a.display(),
            ha.width, ha.height, ha.pixel_format,
            ha.fps_num, ha.fps_den, ha.frame_count,
        );
        eprintln!(
            "tav-player bounce: B = {} — {}x{} {:?} {}/{} fps {} frames",
            path_b.display(),
            hb.width, hb.height, hb.pixel_format,
            hb.fps_num, hb.fps_den, hb.frame_count,
        );

        let pacer_a = Pacer::new(ha.fps_num, ha.fps_den, src_a.frame_count());
        let pacer_b = Pacer::new(hb.fps_num, hb.fps_den, src_b.frame_count());

        Ok(Self {
            sources: [src_a, src_b],
            validation,
            scratches: [Vec::new(), Vec::new()],
            pacers: [pacer_a, pacer_b],
            last_frame_indices: [None, None],
            quads: None, // initialized when window size is known
            last_tick: Instant::now(),
            window: None,
            vk: None,
        })
    }

    pub fn run(mut self) -> PlayerResult<()> {
        let event_loop = EventLoop::new()?;
        event_loop.set_control_flow(ControlFlow::Poll);
        event_loop.run_app(&mut self)?;
        Ok(())
    }

    fn init_vulkan(&mut self, event_loop: &ActiveEventLoop) -> PlayerResult<()> {
        let attrs = Window::default_attributes()
            .with_title("tav-player — bounce mode")
            .with_inner_size(LogicalSize::new(
                DEFAULT_WINDOW_W as f64,
                DEFAULT_WINDOW_H as f64,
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

        let descs = [
            VideoDesc {
                pixel_format: self.sources[0].header().pixel_format,
                width: self.sources[0].header().width,
                height: self.sources[0].header().height,
                staging_size: self.sources[0]
                    .max_compressed_size()
                    .max(self.sources[0].uncompressed_frame_size()),
            },
            VideoDesc {
                pixel_format: self.sources[1].header().pixel_format,
                width: self.sources[1].header().width,
                height: self.sources[1].header().height,
                staging_size: self.sources[1]
                    .max_compressed_size()
                    .max(self.sources[1].uncompressed_frame_size()),
            },
        ];

        let renderer = BounceRenderer::new(&mut ctx, &swapchain, descs)?;

        // Initialize bounce quads now that we know the window size.
        let win_w = extent.width;
        let win_h = extent.height;
        let ha = self.sources[0].header();
        let hb = self.sources[1].header();
        self.quads = Some([
            BouncingQuad::new(
                ha.width,
                ha.height,
                win_w,
                win_h,
                QUAD_SCALE,
                (50.0, 50.0),
                (220.0, 150.0),
            ),
            BouncingQuad::new(
                hb.width,
                hb.height,
                win_w,
                win_h,
                QUAD_SCALE,
                (
                    win_w as f32 - 50.0 - win_w as f32 * QUAD_SCALE,
                    win_h as f32 - 50.0 - win_h as f32 * QUAD_SCALE,
                ),
                (-180.0, -250.0),
            ),
        ]);
        self.last_tick = Instant::now();

        self.window = Some(window);
        self.vk = Some(BounceVkState {
            ctx,
            swapchain,
            renderer,
        });
        Ok(())
    }

    fn recreate_swapchain(&mut self) -> PlayerResult<()> {
        let Some(vk) = self.vk.as_mut() else {
            return Ok(());
        };
        let Some(window) = self.window.as_ref() else {
            return Ok(());
        };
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

        // Clamp quads to new window bounds.
        if let Some(quads) = self.quads.as_mut() {
            for q in quads.iter_mut() {
                q.update(0.0, size.width as f32, size.height as f32);
            }
        }
        Ok(())
    }

    fn draw(&mut self) -> PlayerResult<()> {
        let Some(vk) = self.vk.as_mut() else {
            return Ok(());
        };
        let Some(quads) = self.quads.as_mut() else {
            return Ok(());
        };

        // Advance bounce physics.
        let now = Instant::now();
        let dt = (now - self.last_tick).as_secs_f32();
        self.last_tick = now;
        let win_w = vk.swapchain.extent.width as f32;
        let win_h = vk.swapchain.extent.height as f32;
        quads[0].update(dt, win_w, win_h);
        quads[1].update(dt, win_w, win_h);

        // Determine frame indices and whether uploads are needed.
        let mut blocks_storage: [Vec<u8>; 2] = [Vec::new(), Vec::new()];
        let mut needs_upload = [false; 2];
        let mut frame_indices = [0u32; 2];

        for i in 0..2 {
            let idx = self.pacers[i].current_frame_index();
            frame_indices[i] = idx;
            needs_upload[i] = self.last_frame_indices[i] != Some(idx);
        }

        // Get block data for slots that need upload.
        // We need to handle the borrow carefully since frame_blocks borrows
        // both self.sources[i] and self.scratches[i].
        if needs_upload[0] {
            let data = self.sources[0].frame_blocks(frame_indices[0], &mut self.scratches[0])?;
            blocks_storage[0] = data.to_vec();
        }
        if needs_upload[1] {
            let data = self.sources[1].frame_blocks(frame_indices[1], &mut self.scratches[1])?;
            blocks_storage[1] = data.to_vec();
        }

        let rect0 = quads[0].to_ndc_rect(win_w, win_h);
        let rect1 = quads[1].to_ndc_rect(win_w, win_h);

        let draws = [
            (blocks_storage[0].as_slice(), rect0, needs_upload[0]),
            (blocks_storage[1].as_slice(), rect1, needs_upload[1]),
        ];

        let ok = vk.renderer.render_frame(&vk.ctx, &vk.swapchain, draws)?;
        if !ok {
            self.recreate_swapchain()?;
        }

        for i in 0..2 {
            self.last_frame_indices[i] = Some(frame_indices[i]);
        }
        Ok(())
    }
}

impl ApplicationHandler for BouncePlayer {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.vk.is_none() {
            if let Err(e) = self.init_vulkan(event_loop) {
                eprintln!("tav-player bounce: init failed: {}", e);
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
                    eprintln!("tav-player bounce: recreate swapchain: {}", e);
                    event_loop.exit();
                }
            }
            WindowEvent::RedrawRequested => {
                if let Err(e) = self.draw() {
                    eprintln!("tav-player bounce: draw: {}", e);
                    event_loop.exit();
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, _event_loop: &ActiveEventLoop) {
        if let Some(window) = self.window.as_ref() {
            window.request_redraw();
        }
    }
}

impl Drop for BouncePlayer {
    fn drop(&mut self) {
        if let Some(mut vk) = self.vk.take() {
            unsafe {
                let _ = vk.ctx.device.device_wait_idle();
            }
            vk.renderer.destroy(&mut vk.ctx);
            vk.swapchain.destroy(&vk.ctx);
        }
    }
}
