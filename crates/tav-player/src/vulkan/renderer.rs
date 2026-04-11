//! Renderer — everything that isn't instance/device/swapchain setup.
//!
//! Owns:
//! - The ASTC texture (one, reused every frame) + image view + sampler
//! - The persistent mapped staging buffer (one, sized to max compressed frame)
//! - Descriptor set pointing at the ASTC texture
//! - Graphics pipeline (fullscreen triangle blit)
//! - Per-in-flight-frame sync (command buffer, semaphores, fence)
//! - The hot-path `render_frame` function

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

static VERT_SPV: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/fullscreen.vert.spv"));
static FRAG_SPV: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/fullscreen.frag.spv"));

pub struct Renderer {
    // ASTC texture
    pub astc_image: vk::Image,
    pub astc_view: vk::ImageView,
    pub astc_format: vk::Format,
    pub astc_alloc: Option<Allocation>,
    pub image_extent: vk::Extent3D,
    pub first_upload: bool,

    // Staging buffer
    pub staging_buffer: vk::Buffer,
    pub staging_alloc: Option<Allocation>,
    pub staging_ptr: NonNull<u8>,
    pub staging_size: usize,

    // Sampler + descriptor resources
    pub sampler: vk::Sampler,
    pub dsl: vk::DescriptorSetLayout,
    pub descriptor_pool: vk::DescriptorPool,
    pub descriptor_set: vk::DescriptorSet,

    // Pipeline
    pub pipeline_layout: vk::PipelineLayout,
    pub pipeline: vk::Pipeline,
    pub vert_module: vk::ShaderModule,
    pub frag_module: vk::ShaderModule,

    // Per-frame sync
    pub frames: [FrameSync; FRAMES_IN_FLIGHT],
    pub current_frame: usize,
}

pub struct FrameSync {
    pub command_pool: vk::CommandPool,
    pub command_buffer: vk::CommandBuffer,
    pub image_available: vk::Semaphore,
    pub render_finished: vk::Semaphore,
    pub in_flight: vk::Fence,
}

impl Renderer {
    pub fn new(
        ctx: &mut VkContext,
        swapchain: &Swapchain,
        pixel_format: PixelFormat,
        width: u32,
        height: u32,
        staging_size: usize,
    ) -> PlayerResult<Self> {
        let astc_format = pixel_format_to_vk(pixel_format)?;

        // --- Verify format support on this device ---
        let fmt_props = unsafe {
            ctx.instance
                .get_physical_device_format_properties(ctx.physical_device, astc_format)
        };
        let needed = vk::FormatFeatureFlags::SAMPLED_IMAGE | vk::FormatFeatureFlags::TRANSFER_DST;
        if !fmt_props.optimal_tiling_features.contains(needed) {
            return Err(PlayerError::Msg(format!(
                "device does not support required features for {:?} (have {:?}, need {:?})",
                astc_format, fmt_props.optimal_tiling_features, needed
            )));
        }

        // --- ASTC image ---
        let image_extent = vk::Extent3D {
            width,
            height,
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
                name: "tav_astc_image",
                requirements: img_reqs,
                location: MemoryLocation::GpuOnly,
                linear: false,
                allocation_scheme: AllocationScheme::GpuAllocatorManaged,
            })
            .map_err(|e| PlayerError::Msg(format!("alloc astc image: {:?}", e)))?;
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

        // --- Staging buffer (persistently mapped, HOST_VISIBLE | HOST_COHERENT) ---
        let buffer_info = vk::BufferCreateInfo::default()
            .size(staging_size as u64)
            .usage(vk::BufferUsageFlags::TRANSFER_SRC)
            .sharing_mode(vk::SharingMode::EXCLUSIVE);
        let staging_buffer = unsafe { ctx.device.create_buffer(&buffer_info, None)? };
        let buf_reqs = unsafe { ctx.device.get_buffer_memory_requirements(staging_buffer) };
        let staging_alloc = ctx
            .allocator
            .as_mut()
            .expect("allocator")
            .allocate(&AllocationCreateDesc {
                name: "tav_staging",
                requirements: buf_reqs,
                location: MemoryLocation::CpuToGpu,
                linear: true,
                allocation_scheme: AllocationScheme::GpuAllocatorManaged,
            })
            .map_err(|e| PlayerError::Msg(format!("alloc staging: {:?}", e)))?;
        unsafe {
            ctx.device.bind_buffer_memory(
                staging_buffer,
                staging_alloc.memory(),
                staging_alloc.offset(),
            )?;
        }
        let staging_ptr = staging_alloc
            .mapped_ptr()
            .ok_or_else(|| PlayerError::Msg("staging buffer not mapped".into()))?
            .cast::<u8>();

        // --- Sampler ---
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

        // --- Descriptor set layout, pool, set ---
        let dsl_bindings = [vk::DescriptorSetLayoutBinding::default()
            .binding(0)
            .descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER)
            .descriptor_count(1)
            .stage_flags(vk::ShaderStageFlags::FRAGMENT)];
        let dsl_info = vk::DescriptorSetLayoutCreateInfo::default().bindings(&dsl_bindings);
        let dsl = unsafe { ctx.device.create_descriptor_set_layout(&dsl_info, None)? };

        let pool_sizes = [vk::DescriptorPoolSize {
            ty: vk::DescriptorType::COMBINED_IMAGE_SAMPLER,
            descriptor_count: 1,
        }];
        let pool_info = vk::DescriptorPoolCreateInfo::default()
            .pool_sizes(&pool_sizes)
            .max_sets(1);
        let descriptor_pool = unsafe { ctx.device.create_descriptor_pool(&pool_info, None)? };

        let set_layouts = [dsl];
        let alloc_info = vk::DescriptorSetAllocateInfo::default()
            .descriptor_pool(descriptor_pool)
            .set_layouts(&set_layouts);
        let descriptor_set = unsafe { ctx.device.allocate_descriptor_sets(&alloc_info)? }[0];

        // Write the descriptor once — image view + sampler never change.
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

        // --- Shader modules ---
        let vert_module = create_shader_module(&ctx.device, VERT_SPV)?;
        let frag_module = create_shader_module(&ctx.device, FRAG_SPV)?;

        // --- Pipeline layout ---
        let set_layouts = [dsl];
        let pipeline_layout_info =
            vk::PipelineLayoutCreateInfo::default().set_layouts(&set_layouts);
        let pipeline_layout =
            unsafe { ctx.device.create_pipeline_layout(&pipeline_layout_info, None)? };

        // --- Graphics pipeline (dynamic rendering, no render pass) ---
        let pipeline =
            create_pipeline(ctx, pipeline_layout, vert_module, frag_module, swapchain.format)?;

        // --- Per-frame sync ---
        let mut frames = Vec::with_capacity(FRAMES_IN_FLIGHT);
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

            frames.push(FrameSync {
                command_pool,
                command_buffer,
                image_available,
                render_finished,
                in_flight,
            });
        }
        let frames: [FrameSync; FRAMES_IN_FLIGHT] = frames.try_into().unwrap_or_else(|_| {
            panic!("frame count mismatch");
        });

        Ok(Self {
            astc_image,
            astc_view,
            astc_format,
            astc_alloc: Some(astc_alloc),
            image_extent,
            first_upload: true,
            staging_buffer,
            staging_alloc: Some(staging_alloc),
            staging_ptr,
            staging_size,
            sampler,
            dsl,
            descriptor_pool,
            descriptor_set,
            pipeline_layout,
            pipeline,
            vert_module,
            frag_module,
            frames,
            current_frame: 0,
        })
    }

    /// Render one frame of ASTC block data to the swapchain.
    ///
    /// - `blocks` is the raw ASTC block bytes (already decompressed if needed).
    /// - Returns `true` on success, `false` if the swapchain is out of date
    ///   (caller should recreate it).
    pub fn render_frame(
        &mut self,
        ctx: &VkContext,
        swapchain: &Swapchain,
        blocks: &[u8],
    ) -> PlayerResult<bool> {
        let slot = self.current_frame;
        let frame = &self.frames[slot];

        // Wait for this slot to be ready.
        unsafe {
            ctx.device
                .wait_for_fences(&[frame.in_flight], true, u64::MAX)?;
        }

        // Acquire next swapchain image.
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

        // memcpy blocks into the staging buffer.
        if blocks.len() > self.staging_size {
            return Err(PlayerError::Msg(format!(
                "frame size {} exceeds staging buffer {}",
                blocks.len(),
                self.staging_size
            )));
        }
        unsafe {
            std::ptr::copy_nonoverlapping(
                blocks.as_ptr(),
                self.staging_ptr.as_ptr(),
                blocks.len(),
            );
        }

        // Record command buffer.
        unsafe {
            ctx.device
                .reset_command_buffer(frame.command_buffer, vk::CommandBufferResetFlags::empty())?;

            let begin_info = vk::CommandBufferBeginInfo::default()
                .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
            ctx.device
                .begin_command_buffer(frame.command_buffer, &begin_info)?;

            // Transition ASTC image: SHADER_READ_ONLY (or UNDEFINED first time) -> TRANSFER_DST
            let (old_layout, src_stage, src_access) = if self.first_upload {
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
            let img_range = vk::ImageSubresourceRange {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                base_mip_level: 0,
                level_count: 1,
                base_array_layer: 0,
                layer_count: 1,
            };
            let to_transfer = vk::ImageMemoryBarrier::default()
                .old_layout(old_layout)
                .new_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(self.astc_image)
                .subresource_range(img_range)
                .src_access_mask(src_access)
                .dst_access_mask(vk::AccessFlags::TRANSFER_WRITE);
            ctx.device.cmd_pipeline_barrier(
                frame.command_buffer,
                src_stage,
                vk::PipelineStageFlags::TRANSFER,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[to_transfer],
            );

            // Copy staging -> ASTC image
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
                .image_extent(self.image_extent);
            ctx.device.cmd_copy_buffer_to_image(
                frame.command_buffer,
                self.staging_buffer,
                self.astc_image,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &[region],
            );

            // Transition ASTC image: TRANSFER_DST -> SHADER_READ_ONLY
            let to_sampled = vk::ImageMemoryBarrier::default()
                .old_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                .new_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(self.astc_image)
                .subresource_range(img_range)
                .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                .dst_access_mask(vk::AccessFlags::SHADER_READ);
            ctx.device.cmd_pipeline_barrier(
                frame.command_buffer,
                vk::PipelineStageFlags::TRANSFER,
                vk::PipelineStageFlags::FRAGMENT_SHADER,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[to_sampled],
            );

            // Transition swapchain image: UNDEFINED -> COLOR_ATTACHMENT_OPTIMAL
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

            // Begin dynamic rendering
            let color_attachment = vk::RenderingAttachmentInfo::default()
                .image_view(swapchain.views[swap_idx as usize])
                .image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                .load_op(vk::AttachmentLoadOp::DONT_CARE)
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

            // Bind pipeline + descriptor + dynamic state
            ctx.device.cmd_bind_pipeline(
                frame.command_buffer,
                vk::PipelineBindPoint::GRAPHICS,
                self.pipeline,
            );
            ctx.device.cmd_bind_descriptor_sets(
                frame.command_buffer,
                vk::PipelineBindPoint::GRAPHICS,
                self.pipeline_layout,
                0,
                &[self.descriptor_set],
                &[],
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

            // Three-vertex triangle, no vertex buffer.
            ctx.device.cmd_draw(frame.command_buffer, 3, 1, 0, 0);

            ctx.device.cmd_end_rendering(frame.command_buffer);

            // Transition swapchain image: COLOR_ATTACHMENT -> PRESENT_SRC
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

        self.first_upload = false;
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
            ctx.device.destroy_pipeline_layout(self.pipeline_layout, None);
            ctx.device.destroy_shader_module(self.vert_module, None);
            ctx.device.destroy_shader_module(self.frag_module, None);
            ctx.device
                .destroy_descriptor_pool(self.descriptor_pool, None);
            ctx.device.destroy_descriptor_set_layout(self.dsl, None);
            ctx.device.destroy_sampler(self.sampler, None);
            ctx.device.destroy_image_view(self.astc_view, None);
            ctx.device.destroy_image(self.astc_image, None);
            ctx.device.destroy_buffer(self.staging_buffer, None);

            if let (Some(alloc), Some(allocator)) =
                (self.astc_alloc.take(), ctx.allocator.as_mut())
            {
                let _ = allocator.free(alloc);
            }
            if let (Some(alloc), Some(allocator)) =
                (self.staging_alloc.take(), ctx.allocator.as_mut())
            {
                let _ = allocator.free(alloc);
            }
        }
    }
}

fn create_shader_module(device: &ash::Device, spv: &[u8]) -> PlayerResult<vk::ShaderModule> {
    let mut cursor = Cursor::new(spv);
    let code = read_spv(&mut cursor).map_err(|e| PlayerError::Msg(format!("read_spv: {}", e)))?;
    let info = vk::ShaderModuleCreateInfo::default().code(&code);
    Ok(unsafe { device.create_shader_module(&info, None)? })
}

fn create_pipeline(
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

    let color_blend_attachment = [vk::PipelineColorBlendAttachmentState::default()
        .blend_enable(false)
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
                "pixel format {:?} not supported by tav-player",
                other
            )))
        }
    })
}

/// Tiny helper: keep a CString alive while its pointer is in use.
struct CStrWrap(std::ffi::CString);

impl CStrWrap {
    fn new(s: &str) -> Self {
        Self(std::ffi::CString::new(s).unwrap())
    }
    fn as_cstr(&self) -> &std::ffi::CStr {
        self.0.as_c_str()
    }
}
