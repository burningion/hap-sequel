//! BounceRenderer — two-video quad renderer with push constants and alpha
//! blending.
//!
//! Manages two independent ASTC textures with their own staging buffers and
//! descriptor sets.  Each frame, both textures are uploaded and drawn as
//! positioned quads using a push-constant NDC rect.

use std::io::Cursor;
use std::ptr::NonNull;

use ash::{util::read_spv, vk};
use gpu_allocator::vulkan::{Allocation, AllocationCreateDesc, AllocationScheme};
use gpu_allocator::MemoryLocation;
use tav_format::PixelFormat;

use crate::error::{PlayerError, PlayerResult};
use crate::vulkan::context::VkContext;
use crate::vulkan::swapchain::Swapchain;

const FRAMES_IN_FLIGHT: usize = 2;

static QUAD_VERT_SPV: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/quad.vert.spv"));
static FRAG_SPV: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/fullscreen.frag.spv"));

/// Per-video GPU resources.
pub struct VideoSlot {
    pub astc_image: vk::Image,
    pub astc_view: vk::ImageView,
    pub astc_format: vk::Format,
    pub astc_alloc: Option<Allocation>,
    pub image_extent: vk::Extent3D,
    pub first_upload: bool,

    pub staging_buffer: vk::Buffer,
    pub staging_alloc: Option<Allocation>,
    pub staging_ptr: NonNull<u8>,
    pub staging_size: usize,

    pub descriptor_set: vk::DescriptorSet,
}

pub struct FrameSync {
    pub command_pool: vk::CommandPool,
    pub command_buffer: vk::CommandBuffer,
    pub image_available: vk::Semaphore,
    pub render_finished: vk::Semaphore,
    pub in_flight: vk::Fence,
}

pub struct BounceRenderer {
    pub slots: [VideoSlot; 2],

    // Shared descriptor resources
    pub sampler: vk::Sampler,
    pub dsl: vk::DescriptorSetLayout,
    pub descriptor_pool: vk::DescriptorPool,

    // Pipeline
    pub pipeline_layout: vk::PipelineLayout,
    pub pipeline: vk::Pipeline,
    pub vert_module: vk::ShaderModule,
    pub frag_module: vk::ShaderModule,

    // Per-frame sync
    pub frames: [FrameSync; FRAMES_IN_FLIGHT],
    pub current_frame: usize,
}

/// Description of one video for slot creation.
pub struct VideoDesc {
    pub pixel_format: PixelFormat,
    pub width: u32,
    pub height: u32,
    pub staging_size: usize,
}

impl BounceRenderer {
    pub fn new(
        ctx: &mut VkContext,
        swapchain: &Swapchain,
        descs: [VideoDesc; 2],
    ) -> PlayerResult<Self> {
        // --- Sampler (shared) ---
        let sampler_info = vk::SamplerCreateInfo::default()
            .mag_filter(vk::Filter::LINEAR)
            .min_filter(vk::Filter::LINEAR)
            .mipmap_mode(vk::SamplerMipmapMode::NEAREST)
            .address_mode_u(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .address_mode_v(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .address_mode_w(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .anisotropy_enable(false)
            .compare_enable(false)
            .unnormalized_coordinates(false);
        let sampler = unsafe { ctx.device.create_sampler(&sampler_info, None)? };

        // --- Descriptor set layout (1 combined image sampler, same for both slots) ---
        let dsl_bindings = [vk::DescriptorSetLayoutBinding::default()
            .binding(0)
            .descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER)
            .descriptor_count(1)
            .stage_flags(vk::ShaderStageFlags::FRAGMENT)];
        let dsl_info = vk::DescriptorSetLayoutCreateInfo::default().bindings(&dsl_bindings);
        let dsl = unsafe { ctx.device.create_descriptor_set_layout(&dsl_info, None)? };

        // --- Descriptor pool (2 sets) ---
        let pool_sizes = [vk::DescriptorPoolSize {
            ty: vk::DescriptorType::COMBINED_IMAGE_SAMPLER,
            descriptor_count: 2,
        }];
        let pool_info = vk::DescriptorPoolCreateInfo::default()
            .pool_sizes(&pool_sizes)
            .max_sets(2);
        let descriptor_pool = unsafe { ctx.device.create_descriptor_pool(&pool_info, None)? };

        // --- Create both video slots ---
        let slot_a = create_video_slot(ctx, &descs[0], sampler, dsl, descriptor_pool, 0)?;
        let slot_b = create_video_slot(ctx, &descs[1], sampler, dsl, descriptor_pool, 1)?;

        // --- Shader modules ---
        let vert_module = create_shader_module(&ctx.device, QUAD_VERT_SPV)?;
        let frag_module = create_shader_module(&ctx.device, FRAG_SPV)?;

        // --- Pipeline layout (with push constant for NDC rect) ---
        let push_range = vk::PushConstantRange {
            stage_flags: vk::ShaderStageFlags::VERTEX,
            offset: 0,
            size: 16, // vec4 = 4 * f32
        };
        let set_layouts = [dsl];
        let pipeline_layout_info = vk::PipelineLayoutCreateInfo::default()
            .set_layouts(&set_layouts)
            .push_constant_ranges(std::slice::from_ref(&push_range));
        let pipeline_layout =
            unsafe { ctx.device.create_pipeline_layout(&pipeline_layout_info, None)? };

        // --- Graphics pipeline (alpha blend, quad draw) ---
        let pipeline = create_bounce_pipeline(
            ctx,
            pipeline_layout,
            vert_module,
            frag_module,
            swapchain.format,
        )?;

        // --- Per-frame sync ---
        let mut frames_vec = Vec::with_capacity(FRAMES_IN_FLIGHT);
        for _ in 0..FRAMES_IN_FLIGHT {
            let cmd_pool_info = vk::CommandPoolCreateInfo::default()
                .queue_family_index(ctx.queue_family_index)
                .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER);
            let command_pool = unsafe { ctx.device.create_command_pool(&cmd_pool_info, None)? };

            let cmd_alloc = vk::CommandBufferAllocateInfo::default()
                .command_pool(command_pool)
                .level(vk::CommandBufferLevel::PRIMARY)
                .command_buffer_count(1);
            let command_buffer = unsafe { ctx.device.allocate_command_buffers(&cmd_alloc)? }[0];

            let sem_info = vk::SemaphoreCreateInfo::default();
            let image_available = unsafe { ctx.device.create_semaphore(&sem_info, None)? };
            let render_finished = unsafe { ctx.device.create_semaphore(&sem_info, None)? };

            let fence_info =
                vk::FenceCreateInfo::default().flags(vk::FenceCreateFlags::SIGNALED);
            let in_flight = unsafe { ctx.device.create_fence(&fence_info, None)? };

            frames_vec.push(FrameSync {
                command_pool,
                command_buffer,
                image_available,
                render_finished,
                in_flight,
            });
        }
        let frames: [FrameSync; FRAMES_IN_FLIGHT] =
            frames_vec.try_into().unwrap_or_else(|_| panic!("frame count mismatch"));

        Ok(Self {
            slots: [slot_a, slot_b],
            sampler,
            dsl,
            descriptor_pool,
            pipeline_layout,
            pipeline,
            vert_module,
            frag_module,
            frames,
            current_frame: 0,
        })
    }

    /// Render both video quads in a single command buffer.
    ///
    /// `draws` contains `(astc_blocks, ndc_rect, needs_upload)` per slot.
    /// If `needs_upload` is false, the texture from the previous frame is reused.
    ///
    /// Returns `true` on success, `false` if swapchain is out of date.
    pub fn render_frame(
        &mut self,
        ctx: &VkContext,
        swapchain: &Swapchain,
        draws: [(&[u8], [f32; 4], bool); 2],
    ) -> PlayerResult<bool> {
        let slot_idx = self.current_frame;
        let frame = &self.frames[slot_idx];

        // Wait for this frame slot.
        unsafe {
            ctx.device
                .wait_for_fences(&[frame.in_flight], true, u64::MAX)?;
        }

        // Acquire swapchain image.
        let acquire = unsafe {
            swapchain.loader.acquire_next_image(
                swapchain.handle,
                u64::MAX,
                frame.image_available,
                vk::Fence::null(),
            )
        };
        let (swap_idx, suboptimal) = match acquire {
            Ok((idx, sub)) => (idx, sub),
            Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => return Ok(false),
            Err(e) => return Err(e.into()),
        };
        if suboptimal {
            return Ok(false);
        }

        unsafe {
            ctx.device.reset_fences(&[frame.in_flight])?;
        }

        // Upload blocks into staging buffers for slots that need it.
        for (i, (blocks, _, needs)) in draws.iter().enumerate() {
            if !needs {
                continue;
            }
            let s = &self.slots[i];
            if blocks.len() > s.staging_size {
                return Err(PlayerError::Msg(format!(
                    "slot {} frame size {} exceeds staging buffer {}",
                    i,
                    blocks.len(),
                    s.staging_size,
                )));
            }
            unsafe {
                std::ptr::copy_nonoverlapping(blocks.as_ptr(), s.staging_ptr.as_ptr(), blocks.len());
            }
        }

        // Record command buffer.
        unsafe {
            ctx.device
                .reset_command_buffer(frame.command_buffer, vk::CommandBufferResetFlags::empty())?;
            let begin_info = vk::CommandBufferBeginInfo::default()
                .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
            ctx.device
                .begin_command_buffer(frame.command_buffer, &begin_info)?;

            let img_range = vk::ImageSubresourceRange {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                base_mip_level: 0,
                level_count: 1,
                base_array_layer: 0,
                layer_count: 1,
            };

            // --- Transition ASTC images to TRANSFER_DST (batched) ---
            let mut to_transfer_barriers = Vec::new();
            for (i, (_, _, needs)) in draws.iter().enumerate() {
                if !needs {
                    continue;
                }
                let s = &self.slots[i];
                let (old_layout, src_stage, src_access) = if s.first_upload {
                    (
                        vk::ImageLayout::UNDEFINED,
                        vk::PipelineStageFlags::TOP_OF_PIPE,
                        vk::AccessFlags::empty(),
                    )
                } else {
                    (
                        vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
                        vk::PipelineStageFlags::FRAGMENT_SHADER,
                        vk::AccessFlags::SHADER_READ,
                    )
                };
                to_transfer_barriers.push((
                    vk::ImageMemoryBarrier::default()
                        .old_layout(old_layout)
                        .new_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                        .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                        .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                        .image(s.astc_image)
                        .subresource_range(img_range)
                        .src_access_mask(src_access)
                        .dst_access_mask(vk::AccessFlags::TRANSFER_WRITE),
                    src_stage,
                ));
            }
            if !to_transfer_barriers.is_empty() {
                // Use the broadest src stage across all barriers.
                let combined_src = to_transfer_barriers
                    .iter()
                    .fold(vk::PipelineStageFlags::empty(), |a, (_, s)| a | *s);
                let barriers: Vec<_> = to_transfer_barriers.iter().map(|(b, _)| *b).collect();
                ctx.device.cmd_pipeline_barrier(
                    frame.command_buffer,
                    combined_src,
                    vk::PipelineStageFlags::TRANSFER,
                    vk::DependencyFlags::empty(),
                    &[],
                    &[],
                    &barriers,
                );
            }

            // --- Copy staging -> ASTC images ---
            for (i, (_, _, needs)) in draws.iter().enumerate() {
                if !needs {
                    continue;
                }
                let s = &self.slots[i];
                let region = vk::BufferImageCopy::default()
                    .buffer_offset(0)
                    .buffer_row_length(0)
                    .buffer_image_height(0)
                    .image_subresource(vk::ImageSubresourceLayers {
                        aspect_mask: vk::ImageAspectFlags::COLOR,
                        mip_level: 0,
                        base_array_layer: 0,
                        layer_count: 1,
                    })
                    .image_offset(vk::Offset3D { x: 0, y: 0, z: 0 })
                    .image_extent(s.image_extent);
                ctx.device.cmd_copy_buffer_to_image(
                    frame.command_buffer,
                    s.staging_buffer,
                    s.astc_image,
                    vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                    &[region],
                );
            }

            // --- Transition ASTC images to SHADER_READ_ONLY (batched) ---
            let mut to_sampled_barriers = Vec::new();
            for (i, (_, _, needs)) in draws.iter().enumerate() {
                if !needs {
                    continue;
                }
                to_sampled_barriers.push(
                    vk::ImageMemoryBarrier::default()
                        .old_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                        .new_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
                        .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                        .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                        .image(self.slots[i].astc_image)
                        .subresource_range(img_range)
                        .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                        .dst_access_mask(vk::AccessFlags::SHADER_READ),
                );
            }
            if !to_sampled_barriers.is_empty() {
                ctx.device.cmd_pipeline_barrier(
                    frame.command_buffer,
                    vk::PipelineStageFlags::TRANSFER,
                    vk::PipelineStageFlags::FRAGMENT_SHADER,
                    vk::DependencyFlags::empty(),
                    &[],
                    &[],
                    &to_sampled_barriers,
                );
            }

            // --- Transition swapchain image to COLOR_ATTACHMENT ---
            let swap_to_color = vk::ImageMemoryBarrier::default()
                .old_layout(vk::ImageLayout::UNDEFINED)
                .new_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(swapchain.images[swap_idx as usize])
                .subresource_range(img_range)
                .src_access_mask(vk::AccessFlags::empty())
                .dst_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE);
            ctx.device.cmd_pipeline_barrier(
                frame.command_buffer,
                vk::PipelineStageFlags::TOP_OF_PIPE,
                vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[swap_to_color],
            );

            // --- Begin dynamic rendering (black clear) ---
            let clear_value = vk::ClearValue {
                color: vk::ClearColorValue {
                    float32: [0.0, 0.0, 0.0, 1.0],
                },
            };
            let color_attachment = vk::RenderingAttachmentInfo::default()
                .image_view(swapchain.views[swap_idx as usize])
                .image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                .load_op(vk::AttachmentLoadOp::CLEAR)
                .clear_value(clear_value)
                .store_op(vk::AttachmentStoreOp::STORE);
            let color_attachments = [color_attachment];
            let rendering_info = vk::RenderingInfo::default()
                .render_area(vk::Rect2D {
                    offset: vk::Offset2D { x: 0, y: 0 },
                    extent: swapchain.extent,
                })
                .layer_count(1)
                .color_attachments(&color_attachments);
            ctx.device
                .cmd_begin_rendering(frame.command_buffer, &rendering_info);

            // Bind pipeline, viewport, scissor (once)
            ctx.device.cmd_bind_pipeline(
                frame.command_buffer,
                vk::PipelineBindPoint::GRAPHICS,
                self.pipeline,
            );
            let viewport = vk::Viewport {
                x: 0.0,
                y: 0.0,
                width: swapchain.extent.width as f32,
                height: swapchain.extent.height as f32,
                min_depth: 0.0,
                max_depth: 1.0,
            };
            ctx.device
                .cmd_set_viewport(frame.command_buffer, 0, &[viewport]);
            let scissor = vk::Rect2D {
                offset: vk::Offset2D { x: 0, y: 0 },
                extent: swapchain.extent,
            };
            ctx.device
                .cmd_set_scissor(frame.command_buffer, 0, &[scissor]);

            // --- Draw each quad ---
            for (i, (_, ndc_rect, _)) in draws.iter().enumerate() {
                let rect_bytes: &[u8] = bytemuck_cast(ndc_rect);
                ctx.device.cmd_push_constants(
                    frame.command_buffer,
                    self.pipeline_layout,
                    vk::ShaderStageFlags::VERTEX,
                    0,
                    rect_bytes,
                );
                ctx.device.cmd_bind_descriptor_sets(
                    frame.command_buffer,
                    vk::PipelineBindPoint::GRAPHICS,
                    self.pipeline_layout,
                    0,
                    &[self.slots[i].descriptor_set],
                    &[],
                );
                ctx.device.cmd_draw(frame.command_buffer, 6, 1, 0, 0);
            }

            ctx.device.cmd_end_rendering(frame.command_buffer);

            // --- Transition swapchain to PRESENT_SRC ---
            let swap_to_present = vk::ImageMemoryBarrier::default()
                .old_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                .new_layout(vk::ImageLayout::PRESENT_SRC_KHR)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(swapchain.images[swap_idx as usize])
                .subresource_range(img_range)
                .src_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE)
                .dst_access_mask(vk::AccessFlags::empty());
            ctx.device.cmd_pipeline_barrier(
                frame.command_buffer,
                vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
                vk::PipelineStageFlags::BOTTOM_OF_PIPE,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[swap_to_present],
            );

            ctx.device.end_command_buffer(frame.command_buffer)?;
        }

        // Submit
        let wait_semaphores = [frame.image_available];
        let wait_stages = [vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT];
        let signal_semaphores = [frame.render_finished];
        let command_buffers = [frame.command_buffer];
        let submit_info = vk::SubmitInfo::default()
            .wait_semaphores(&wait_semaphores)
            .wait_dst_stage_mask(&wait_stages)
            .command_buffers(&command_buffers)
            .signal_semaphores(&signal_semaphores);

        unsafe {
            ctx.device
                .queue_submit(ctx.queue, &[submit_info], frame.in_flight)?;
        }

        // Present
        let swapchains = [swapchain.handle];
        let image_indices = [swap_idx];
        let present_info = vk::PresentInfoKHR::default()
            .wait_semaphores(&signal_semaphores)
            .swapchains(&swapchains)
            .image_indices(&image_indices);

        let present_result = unsafe { swapchain.loader.queue_present(ctx.queue, &present_info) };
        match present_result {
            Ok(suboptimal) => {
                if suboptimal {
                    return Ok(false);
                }
            }
            Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => return Ok(false),
            Err(e) => return Err(e.into()),
        }

        // Mark first_upload done for slots that were uploaded.
        for (i, (_, _, needs)) in draws.iter().enumerate() {
            if *needs {
                self.slots[i].first_upload = false;
            }
        }
        self.current_frame = (self.current_frame + 1) % FRAMES_IN_FLIGHT;
        Ok(true)
    }

    pub fn destroy(&mut self, ctx: &mut VkContext) {
        unsafe {
            let _ = ctx.device.device_wait_idle();

            for f in &self.frames {
                ctx.device.destroy_fence(f.in_flight, None);
                ctx.device.destroy_semaphore(f.render_finished, None);
                ctx.device.destroy_semaphore(f.image_available, None);
                ctx.device.destroy_command_pool(f.command_pool, None);
            }

            ctx.device.destroy_pipeline(self.pipeline, None);
            ctx.device
                .destroy_pipeline_layout(self.pipeline_layout, None);
            ctx.device.destroy_shader_module(self.vert_module, None);
            ctx.device.destroy_shader_module(self.frag_module, None);
            ctx.device
                .destroy_descriptor_pool(self.descriptor_pool, None);
            ctx.device.destroy_descriptor_set_layout(self.dsl, None);
            ctx.device.destroy_sampler(self.sampler, None);

            for s in &mut self.slots {
                ctx.device.destroy_image_view(s.astc_view, None);
                ctx.device.destroy_image(s.astc_image, None);
                ctx.device.destroy_buffer(s.staging_buffer, None);
                if let (Some(alloc), Some(allocator)) =
                    (s.astc_alloc.take(), ctx.allocator.as_mut())
                {
                    let _ = allocator.free(alloc);
                }
                if let (Some(alloc), Some(allocator)) =
                    (s.staging_alloc.take(), ctx.allocator.as_mut())
                {
                    let _ = allocator.free(alloc);
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn create_video_slot(
    ctx: &mut VkContext,
    desc: &VideoDesc,
    sampler: vk::Sampler,
    dsl: vk::DescriptorSetLayout,
    pool: vk::DescriptorPool,
    index: usize,
) -> PlayerResult<VideoSlot> {
    let astc_format = pixel_format_to_vk(desc.pixel_format)?;

    // Verify format support.
    let fmt_props = unsafe {
        ctx.instance
            .get_physical_device_format_properties(ctx.physical_device, astc_format)
    };
    let needed = vk::FormatFeatureFlags::SAMPLED_IMAGE | vk::FormatFeatureFlags::TRANSFER_DST;
    if !fmt_props.optimal_tiling_features.contains(needed) {
        return Err(PlayerError::Msg(format!(
            "slot {}: device does not support required features for {:?}",
            index, astc_format,
        )));
    }

    // ASTC image.
    let image_extent = vk::Extent3D {
        width: desc.width,
        height: desc.height,
        depth: 1,
    };
    let image_info = vk::ImageCreateInfo::default()
        .image_type(vk::ImageType::TYPE_2D)
        .format(astc_format)
        .extent(image_extent)
        .mip_levels(1)
        .array_layers(1)
        .samples(vk::SampleCountFlags::TYPE_1)
        .tiling(vk::ImageTiling::OPTIMAL)
        .usage(vk::ImageUsageFlags::TRANSFER_DST | vk::ImageUsageFlags::SAMPLED)
        .sharing_mode(vk::SharingMode::EXCLUSIVE)
        .initial_layout(vk::ImageLayout::UNDEFINED);
    let astc_image = unsafe { ctx.device.create_image(&image_info, None)? };
    let img_reqs = unsafe { ctx.device.get_image_memory_requirements(astc_image) };
    let astc_alloc = ctx
        .allocator
        .as_mut()
        .expect("allocator")
        .allocate(&AllocationCreateDesc {
            name: if index == 0 {
                "bounce_astc_0"
            } else {
                "bounce_astc_1"
            },
            requirements: img_reqs,
            location: MemoryLocation::GpuOnly,
            linear: false,
            allocation_scheme: AllocationScheme::GpuAllocatorManaged,
        })
        .map_err(|e| PlayerError::Msg(format!("alloc astc image {}: {:?}", index, e)))?;
    unsafe {
        ctx.device
            .bind_image_memory(astc_image, astc_alloc.memory(), astc_alloc.offset())?;
    }

    let view_info = vk::ImageViewCreateInfo::default()
        .image(astc_image)
        .view_type(vk::ImageViewType::TYPE_2D)
        .format(astc_format)
        .subresource_range(vk::ImageSubresourceRange {
            aspect_mask: vk::ImageAspectFlags::COLOR,
            base_mip_level: 0,
            level_count: 1,
            base_array_layer: 0,
            layer_count: 1,
        });
    let astc_view = unsafe { ctx.device.create_image_view(&view_info, None)? };

    // Staging buffer.
    let buffer_info = vk::BufferCreateInfo::default()
        .size(desc.staging_size as u64)
        .usage(vk::BufferUsageFlags::TRANSFER_SRC)
        .sharing_mode(vk::SharingMode::EXCLUSIVE);
    let staging_buffer = unsafe { ctx.device.create_buffer(&buffer_info, None)? };
    let buf_reqs = unsafe { ctx.device.get_buffer_memory_requirements(staging_buffer) };
    let staging_alloc = ctx
        .allocator
        .as_mut()
        .expect("allocator")
        .allocate(&AllocationCreateDesc {
            name: if index == 0 {
                "bounce_staging_0"
            } else {
                "bounce_staging_1"
            },
            requirements: buf_reqs,
            location: MemoryLocation::CpuToGpu,
            linear: true,
            allocation_scheme: AllocationScheme::GpuAllocatorManaged,
        })
        .map_err(|e| PlayerError::Msg(format!("alloc staging {}: {:?}", index, e)))?;
    unsafe {
        ctx.device.bind_buffer_memory(
            staging_buffer,
            staging_alloc.memory(),
            staging_alloc.offset(),
        )?;
    }
    let staging_ptr = staging_alloc
        .mapped_ptr()
        .ok_or_else(|| PlayerError::Msg(format!("staging {} not mapped", index)))?
        .cast::<u8>();

    // Descriptor set.
    let set_layouts = [dsl];
    let alloc_info = vk::DescriptorSetAllocateInfo::default()
        .descriptor_pool(pool)
        .set_layouts(&set_layouts);
    let descriptor_set = unsafe { ctx.device.allocate_descriptor_sets(&alloc_info)? }[0];

    let image_descriptor = [vk::DescriptorImageInfo::default()
        .sampler(sampler)
        .image_view(astc_view)
        .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)];
    let writes = [vk::WriteDescriptorSet::default()
        .dst_set(descriptor_set)
        .dst_binding(0)
        .descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER)
        .image_info(&image_descriptor)];
    unsafe { ctx.device.update_descriptor_sets(&writes, &[]) };

    Ok(VideoSlot {
        astc_image,
        astc_view,
        astc_format,
        astc_alloc: Some(astc_alloc),
        image_extent,
        first_upload: true,
        staging_buffer,
        staging_alloc: Some(staging_alloc),
        staging_ptr,
        staging_size: desc.staging_size,
        descriptor_set,
    })
}

fn create_shader_module(device: &ash::Device, spv: &[u8]) -> PlayerResult<vk::ShaderModule> {
    let mut cursor = Cursor::new(spv);
    let code = read_spv(&mut cursor).map_err(|e| PlayerError::Msg(format!("read_spv: {}", e)))?;
    let info = vk::ShaderModuleCreateInfo::default().code(&code);
    Ok(unsafe { device.create_shader_module(&info, None)? })
}

fn create_bounce_pipeline(
    ctx: &VkContext,
    layout: vk::PipelineLayout,
    vert: vk::ShaderModule,
    frag: vk::ShaderModule,
    color_format: vk::Format,
) -> PlayerResult<vk::Pipeline> {
    let entry_name = CStrWrap::new("main");
    let stages = [
        vk::PipelineShaderStageCreateInfo::default()
            .stage(vk::ShaderStageFlags::VERTEX)
            .module(vert)
            .name(entry_name.as_cstr()),
        vk::PipelineShaderStageCreateInfo::default()
            .stage(vk::ShaderStageFlags::FRAGMENT)
            .module(frag)
            .name(entry_name.as_cstr()),
    ];

    let vertex_input = vk::PipelineVertexInputStateCreateInfo::default();
    let input_assembly = vk::PipelineInputAssemblyStateCreateInfo::default()
        .topology(vk::PrimitiveTopology::TRIANGLE_LIST)
        .primitive_restart_enable(false);

    let viewport_state = vk::PipelineViewportStateCreateInfo::default()
        .viewport_count(1)
        .scissor_count(1);

    let rasterizer = vk::PipelineRasterizationStateCreateInfo::default()
        .depth_clamp_enable(false)
        .rasterizer_discard_enable(false)
        .polygon_mode(vk::PolygonMode::FILL)
        .cull_mode(vk::CullModeFlags::NONE)
        .front_face(vk::FrontFace::COUNTER_CLOCKWISE)
        .line_width(1.0);

    let multisampling = vk::PipelineMultisampleStateCreateInfo::default()
        .rasterization_samples(vk::SampleCountFlags::TYPE_1)
        .sample_shading_enable(false);

    // Alpha blending: src_alpha / one_minus_src_alpha.
    let color_blend_attachment = [vk::PipelineColorBlendAttachmentState::default()
        .blend_enable(true)
        .src_color_blend_factor(vk::BlendFactor::SRC_ALPHA)
        .dst_color_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
        .color_blend_op(vk::BlendOp::ADD)
        .src_alpha_blend_factor(vk::BlendFactor::ONE)
        .dst_alpha_blend_factor(vk::BlendFactor::ZERO)
        .alpha_blend_op(vk::BlendOp::ADD)
        .color_write_mask(vk::ColorComponentFlags::RGBA)];
    let color_blending = vk::PipelineColorBlendStateCreateInfo::default()
        .logic_op_enable(false)
        .attachments(&color_blend_attachment);

    let dynamic_states = [vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR];
    let dynamic_state =
        vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dynamic_states);

    let color_formats = [color_format];
    let mut rendering_info =
        vk::PipelineRenderingCreateInfo::default().color_attachment_formats(&color_formats);

    let pipeline_info = vk::GraphicsPipelineCreateInfo::default()
        .stages(&stages)
        .vertex_input_state(&vertex_input)
        .input_assembly_state(&input_assembly)
        .viewport_state(&viewport_state)
        .rasterization_state(&rasterizer)
        .multisample_state(&multisampling)
        .color_blend_state(&color_blending)
        .dynamic_state(&dynamic_state)
        .layout(layout)
        .render_pass(vk::RenderPass::null())
        .subpass(0)
        .push_next(&mut rendering_info);

    let pipelines = unsafe {
        ctx.device.create_graphics_pipelines(
            vk::PipelineCache::null(),
            &[pipeline_info],
            None,
        )
    }
    .map_err(|(_, e)| PlayerError::Vulkan(e))?;

    Ok(pipelines[0])
}

fn pixel_format_to_vk(pf: PixelFormat) -> PlayerResult<vk::Format> {
    Ok(match pf {
        PixelFormat::Astc4x4 => vk::Format::ASTC_4X4_UNORM_BLOCK,
        PixelFormat::Astc5x5 => vk::Format::ASTC_5X5_UNORM_BLOCK,
        PixelFormat::Astc6x6 => vk::Format::ASTC_6X6_UNORM_BLOCK,
        PixelFormat::Astc8x8 => vk::Format::ASTC_8X8_UNORM_BLOCK,
        other => {
            return Err(PlayerError::Msg(format!(
                "pixel format {:?} not supported",
                other
            )))
        }
    })
}

/// Reinterpret `&[f32; 4]` as `&[u8]` for `cmd_push_constants`.
fn bytemuck_cast(v: &[f32; 4]) -> &[u8] {
    unsafe { std::slice::from_raw_parts(v.as_ptr() as *const u8, 16) }
}

struct CStrWrap(std::ffi::CString);

impl CStrWrap {
    fn new(s: &str) -> Self {
        Self(std::ffi::CString::new(s).unwrap())
    }
    fn as_cstr(&self) -> &std::ffi::CStr {
        self.0.as_c_str()
    }
}
