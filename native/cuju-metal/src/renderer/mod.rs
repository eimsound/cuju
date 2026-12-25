//! Pure-Rust Apple Metal 2.3+ [`cuju_platform::Renderer`] shared by `cuju-macos` and `cuju-ios`.
//!
//! Architecture & safety guarantees:
//! - Uses build-time generated MSL ([`crate::shaders::GENERATED_MSL`] or precompiled
//!   [`crate::shaders::GENERATED_METALLIB`]) with zero `wgpu` and zero runtime `naga`.
//! - 3-frame `dispatch_semaphore_t` ring buffer guarded by RAII [`sync::SemaphorePermit`] + an
//!   Apple ABI `addCompletedHandler:` block so early error returns never leak permits and `Drop`
//!   drains all permits safely before `dispatch_release`.
//! - Every staged upload retains its own `staging: ObjectPtr`, so mid-frame staging buffer growth
//!   never invalidates earlier queued uploads, and `slot.last_command_buffer` is waited on before
//!   reusing slot memory.
//! - Defaults swapchain presentation to safe **full redraw** because `CAMetalLayer.nextDrawable`
//!   does not guarantee preserved pixel contents across frames. Preserved-drawable partial redraw
//!   is opt-in via [`MetalRenderer::set_preserved_drawable_redraw`] and keyed by `(MTLTexture*,
//!   IOSurfaceID, generation)` to prevent raw freed-pointer false hits.

mod blur;
mod draw;
mod paths;
mod pipelines;
mod quads;
mod sync;
mod textures;
mod uploads;

use core::ffi::c_void;

use cuju_platform::{PlatformError, Renderer, SceneData, SurfaceSize, TextureFormat, TextureId};

use crate::abi::{CGSize, Id, NSUInteger, mtl};
use crate::damage::{DamagePlan, DrawableDamageTracker, DrawableKey, PxRect};
use crate::objc::{
    AutoreleasePool, NIL, NO, ObjectPtr, YES, msg_bool, msg_id, msg_uint, msg_void, msg_void_1,
    sel,
};
use crate::renderer::draw::DrawContext;
use crate::renderer::paths::encode_path_coverage_passes;
use crate::renderer::pipelines::{
    PathPipelines, TargetPipelines, build_path_msaa_pipelines, build_target_pipelines,
    create_linear_sampler, create_shader_library,
};
use crate::renderer::sync::FrameSemaphore;
use crate::renderer::textures::{
    FrameSlot, MAX_TEXTURE_SIZE, PathTargetCache, PendingUpload, TargetPool, TextureEntry,
    create_2d_array_texture, create_2d_texture, create_shared_buffer, query_texture_backing_id,
    zero_init_dummy_2d, zero_init_dummy_2d_array,
};
use crate::renderer::uploads::{
    allocate_staging_region, commit_and_readback_pixels, flush_pending_uploads,
    upload_prepared_buffers,
};
use crate::shaders::{
    FRAMES_IN_FLIGHT, FrameBufferLayout, PreparedScene, align_up_256, premultiply_rgba8_into,
};

#[link(name = "Metal", kind = "framework")]
unsafe extern "C" {
    fn MTLCreateSystemDefaultDevice() -> Id;
}

/// Pure native Apple Metal renderer implementing [`cuju_platform::Renderer`].
pub struct MetalRenderer {
    device: ObjectPtr,
    queue: ObjectPtr,
    #[allow(dead_code)]
    library: ObjectPtr,
    linear_sampler: ObjectPtr,
    pipelines_bgra: TargetPipelines,
    pipelines_rgba: TargetPipelines,
    path_pipelines: PathPipelines,

    layer: Option<ObjectPtr>,
    surface_size: SurfaceSize,
    layer_pixel_format: NSUInteger,
    preserved_drawable_redraw: bool,

    frame_semaphore: FrameSemaphore,
    slots: [FrameSlot; FRAMES_IN_FLIGHT],
    slot_index: usize,
    frame_counter: u64,

    textures: Vec<Option<TextureEntry>>,
    free_texture_ids: Vec<u32>,
    pending_uploads: Vec<PendingUpload>,

    dummy_2d_rgba: ObjectPtr,
    dummy_2d_array_r8: ObjectPtr,
    dummy_2d_array_rgba: ObjectPtr,

    target_pool: TargetPool,
    layer_targets: Vec<Option<usize>>,
    path_target_cache: PathTargetCache,

    offscreen_target: Option<(ObjectPtr, SurfaceSize)>,
    readback_buffer: Option<(ObjectPtr, usize)>,

    damage: DrawableDamageTracker,
    scratch_damage: Vec<PxRect>,
    prepared: PreparedScene,
}

impl MetalRenderer {
    /// Creates an offscreen Metal renderer for headless `render_to_pixels` rendering.
    pub fn new_offscreen() -> Result<Self, PlatformError> {
        Self::init(
            None,
            SurfaceSize {
                width: 0,
                height: 0,
            },
            None,
        )
    }

    /// Creates a Metal renderer bound to a native `CAMetalLayer*`, leaving its `opaque` property
    /// unchanged.
    ///
    /// # Safety
    /// `metal_layer` must be a valid, live `CAMetalLayer*` pointer.
    pub unsafe fn new_layer(
        metal_layer: *mut c_void,
        size: SurfaceSize,
    ) -> Result<Self, PlatformError> {
        if metal_layer.is_null() {
            return Err(PlatformError::InvalidArgument(String::from(
                "CAMetalLayer pointer is null",
            )));
        }
        let retained = unsafe { ObjectPtr::retain(metal_layer) }.ok_or_else(|| {
            PlatformError::InitializationFailed(String::from("failed to retain CAMetalLayer"))
        })?;
        Self::init(Some(retained), size, None)
    }

    /// Creates a Metal renderer bound to a native `CAMetalLayer*` and explicitly configures
    /// `-[CALayer setOpaque:]` according to `transparent`.
    ///
    /// # Safety
    /// `metal_layer` must be a valid, live `CAMetalLayer*` pointer.
    pub unsafe fn new_layer_with_transparency(
        metal_layer: *mut c_void,
        size: SurfaceSize,
        transparent: bool,
    ) -> Result<Self, PlatformError> {
        if metal_layer.is_null() {
            return Err(PlatformError::InitializationFailed(String::from(
                "CAMetalLayer pointer is null",
            )));
        }
        let retained = unsafe { ObjectPtr::retain(metal_layer) }.ok_or_else(|| {
            PlatformError::InitializationFailed(String::from("failed to retain CAMetalLayer"))
        })?;
        Self::init(Some(retained), size, Some(transparent))
    }

    /// Returns whether a `CAMetalLayer*` is currently configured as non-opaque (transparent).
    ///
    /// # Safety
    /// `metal_layer` must be null or a valid, live `CAMetalLayer*` pointer.
    pub unsafe fn layer_is_transparent(metal_layer: *mut c_void) -> bool {
        if metal_layer.is_null() {
            return false;
        }
        let is_opaque = unsafe { msg_bool(metal_layer, sel(c"isOpaque")) };
        !is_opaque
    }

    /// Returns whether opt-in preserved-drawable partial redraw is currently enabled.
    ///
    /// Defaults to `false` (safe full redraw) because `CAMetalLayer.nextDrawable` does not
    /// guarantee preserved pixel contents across frames.
    pub const fn preserved_drawable_redraw(&self) -> bool {
        self.preserved_drawable_redraw
    }

    /// Enables or disables opt-in preserved-drawable partial redraw on the swapchain layer.
    /// Always resets [`DrawableDamageTracker`] history on change so stale frames are never reused.
    pub fn set_preserved_drawable_redraw(&mut self, enabled: bool) {
        if self.preserved_drawable_redraw != enabled {
            self.preserved_drawable_redraw = enabled;
            self.damage.reset();
        }
    }

    fn init(
        layer: Option<ObjectPtr>,
        size: SurfaceSize,
        transparent_override: Option<bool>,
    ) -> Result<Self, PlatformError> {
        let _pool = AutoreleasePool::new();
        let device =
            unsafe { ObjectPtr::from_owned(MTLCreateSystemDefaultDevice()) }.ok_or_else(|| {
                PlatformError::InitializationFailed(String::from(
                    "MTLCreateSystemDefaultDevice returned nil",
                ))
            })?;

        let queue =
            unsafe { ObjectPtr::from_owned(msg_id(device.as_ptr(), sel(c"newCommandQueue"))) }
                .ok_or_else(|| {
                    PlatformError::InitializationFailed(String::from(
                        "MTLDevice.newCommandQueue failed",
                    ))
                })?;

        let library = create_shader_library(device.as_ptr())?;
        let linear_sampler = create_linear_sampler(device.as_ptr())?;
        let pipelines_bgra = build_target_pipelines(
            device.as_ptr(),
            library.as_ptr(),
            mtl::PIXEL_FORMAT_BGRA8_UNORM,
        )?;
        let pipelines_rgba = build_target_pipelines(
            device.as_ptr(),
            library.as_ptr(),
            mtl::PIXEL_FORMAT_RGBA8_UNORM,
        )?;
        let path_pipelines = build_path_msaa_pipelines(device.as_ptr(), library.as_ptr())?;

        let layer_pixel_format = mtl::PIXEL_FORMAT_BGRA8_UNORM;
        let mut damage = DrawableDamageTracker::new();
        if let Some(ref metal_layer) = layer {
            damage.set_layer_identity(metal_layer.as_ptr() as usize);
            unsafe {
                msg_void_1(metal_layer.as_ptr(), sel(c"setDevice:"), device.as_ptr());
                msg_void_1(
                    metal_layer.as_ptr(),
                    sel(c"setPixelFormat:"),
                    layer_pixel_format,
                );
                msg_void_1(metal_layer.as_ptr(), sel(c"setFramebufferOnly:"), NO);
                if let Some(transparent) = transparent_override {
                    msg_void_1(
                        metal_layer.as_ptr(),
                        sel(c"setOpaque:"),
                        if transparent { NO } else { YES },
                    );
                }
                if size.width > 0 && size.height > 0 {
                    msg_void_1(
                        metal_layer.as_ptr(),
                        sel(c"setDrawableSize:"),
                        CGSize::new(f64::from(size.width), f64::from(size.height)),
                    );
                }
            }
        }

        let dummy_2d_rgba = create_2d_texture(
            device.as_ptr(),
            1,
            1,
            mtl::PIXEL_FORMAT_RGBA8_UNORM,
            false,
            mtl::TEXTURE_USAGE_SHADER_READ,
            mtl::STORAGE_MODE_SHARED,
        )?;
        let dummy_2d_array_r8 = create_2d_array_texture(
            device.as_ptr(),
            1,
            1,
            1,
            mtl::PIXEL_FORMAT_R8_UNORM,
            mtl::TEXTURE_USAGE_SHADER_READ,
            mtl::STORAGE_MODE_SHARED,
        )?;
        let dummy_2d_array_rgba = create_2d_array_texture(
            device.as_ptr(),
            1,
            1,
            1,
            mtl::PIXEL_FORMAT_RGBA8_UNORM,
            mtl::TEXTURE_USAGE_SHADER_READ,
            mtl::STORAGE_MODE_SHARED,
        )?;
        zero_init_dummy_2d(dummy_2d_rgba.as_ptr(), 4);
        zero_init_dummy_2d_array(dummy_2d_array_r8.as_ptr(), 1);
        zero_init_dummy_2d_array(dummy_2d_array_rgba.as_ptr(), 4);

        let frame_semaphore = FrameSemaphore::new()?;

        Ok(Self {
            device,
            queue,
            library,
            linear_sampler,
            pipelines_bgra,
            pipelines_rgba,
            path_pipelines,
            layer,
            surface_size: size,
            layer_pixel_format,
            preserved_drawable_redraw: false,
            frame_semaphore,
            slots: std::array::from_fn(|_| FrameSlot::default()),
            slot_index: 0,
            frame_counter: 0,
            textures: vec![None],
            free_texture_ids: Vec::new(),
            pending_uploads: Vec::new(),
            dummy_2d_rgba,
            dummy_2d_array_r8,
            dummy_2d_array_rgba,
            target_pool: TargetPool::default(),
            layer_targets: Vec::new(),
            path_target_cache: PathTargetCache::default(),
            offscreen_target: None,
            readback_buffer: None,
            damage,
            scratch_damage: Vec::new(),
            prepared: PreparedScene::default(),
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn encode_frame(
        &mut self,
        command_buffer: Id,
        target_texture: Id,
        target_size: SurfaceSize,
        target_format: NSUInteger,
        clear_rgba: [f32; 4],
        damage_plan: DamagePlan,
        damage_rectangles: &[PxRect],
        instance_buffer: Id,
        path_vertex_buffer: Option<Id>,
        layout: &FrameBufferLayout,
    ) -> Result<(), PlatformError> {
        flush_pending_uploads(
            command_buffer,
            &mut self.pending_uploads,
            &mut self.slots[self.slot_index],
        );

        if let Some(vertex_buffer) = path_vertex_buffer {
            encode_path_coverage_passes(
                self.device.as_ptr(),
                command_buffer,
                vertex_buffer,
                &self.path_pipelines,
                &self.prepared,
                &mut self.path_target_cache,
            )?;
        }

        let context = DrawContext {
            device: self.device.as_ptr(),
            linear_sampler: self.linear_sampler.as_ptr(),
            pipelines_bgra: &self.pipelines_bgra,
            pipelines_rgba: &self.pipelines_rgba,
            dummy_2d_rgba: self.dummy_2d_rgba.as_ptr(),
            dummy_2d_array_r8: self.dummy_2d_array_r8.as_ptr(),
            dummy_2d_array_rgba: self.dummy_2d_array_rgba.as_ptr(),
            textures: &self.textures,
            prepared: &self.prepared,
            frame_counter: self.frame_counter,
        };

        context.encode_scene_into_target(
            command_buffer,
            target_texture,
            target_size,
            target_format,
            clear_rgba,
            damage_plan,
            damage_rectangles,
            instance_buffer,
            layout,
            &mut self.target_pool,
            &mut self.layer_targets,
            &self.path_target_cache,
        )
    }
}

impl Drop for MetalRenderer {
    fn drop(&mut self) {
        for slot in &mut self.slots {
            slot.wait_last_command_buffer();
        }
        self.frame_semaphore.drain_and_release();
    }
}

impl Renderer for MetalRenderer {
    fn max_texture_size(&self) -> u32 {
        MAX_TEXTURE_SIZE
    }

    fn supports_mipmaps(&self) -> bool {
        true
    }

    fn resize(&mut self, size: SurfaceSize) -> Result<(), PlatformError> {
        self.surface_size = size;
        self.damage.reset();
        if let Some(ref metal_layer) = self.layer
            && size.width > 0
            && size.height > 0
        {
            unsafe {
                msg_void_1(
                    metal_layer.as_ptr(),
                    sel(c"setDrawableSize:"),
                    CGSize::new(f64::from(size.width), f64::from(size.height)),
                );
            }
        }
        Ok(())
    }

    fn render(&mut self, scene: &SceneData, clear_rgba: [f32; 4]) -> Result<(), PlatformError> {
        let _pool = AutoreleasePool::new();
        let layer_pointer = self.layer.as_ref().map_or(NIL, ObjectPtr::as_ptr);
        if layer_pointer.is_null() {
            return Err(PlatformError::SurfaceLost(String::from(
                "MetalRenderer has no attached CAMetalLayer",
            )));
        }
        if self.surface_size.width == 0 || self.surface_size.height == 0 {
            return Ok(());
        }

        // Acquire RAII semaphore permit FIRST; any early return automatically signals it.
        let permit = self.frame_semaphore.acquire();

        let drawable = unsafe { msg_id(layer_pointer, sel(c"nextDrawable")) };
        if drawable.is_null() {
            return Err(PlatformError::SurfaceLost(String::from(
                "CAMetalLayer.nextDrawable returned nil",
            )));
        }
        let drawable_texture = unsafe { msg_id(drawable, sel(c"texture")) };
        if drawable_texture.is_null() {
            return Err(PlatformError::SurfaceLost(String::from(
                "CAMetalDrawable.texture returned nil",
            )));
        }

        let drawable_width = (unsafe { msg_uint(drawable_texture, sel(c"width")) }) as u32;
        let drawable_height = (unsafe { msg_uint(drawable_texture, sel(c"height")) }) as u32;
        let actual_size = SurfaceSize {
            width: drawable_width.max(1),
            height: drawable_height.max(1),
        };

        self.frame_counter = self.frame_counter.saturating_add(1);
        let layout = self.prepared.prepare(scene, actual_size, MAX_TEXTURE_SIZE);

        self.damage.set_layer_identity(layer_pointer as usize);
        let mut scratch_damage = core::mem::take(&mut self.scratch_damage);
        scratch_damage.clear();

        let (drawable_key, frame_id, damage_plan) = if self.preserved_drawable_redraw {
            let backing_id = unsafe { query_texture_backing_id(drawable_texture) };
            let key = DrawableKey::new(drawable_texture as usize, backing_id);
            let frame_id =
                self.damage
                    .begin_frame(actual_size, clear_rgba, &scene.damage_rectangles);
            let plan = self.damage.plan_for_drawable(
                key,
                actual_size,
                &self.prepared.layers,
                &mut scratch_damage,
            );
            (Some(key), frame_id, plan)
        } else {
            (None, 0, DamagePlan::Full)
        };

        if damage_plan == DamagePlan::Partial && scratch_damage.is_empty() {
            self.scratch_damage = scratch_damage;
            if let Some(key) = drawable_key {
                self.damage.mark_drawable_rendered(key, frame_id);
            }
            return Ok(());
        }

        let encode_result = (|| -> Result<ObjectPtr, PlatformError> {
            let (instance_buffer, path_vertex_buffer) = upload_prepared_buffers(
                self.device.as_ptr(),
                &mut self.slots[self.slot_index],
                &self.prepared,
                &layout,
            )?;
            let command_buffer_raw = unsafe { msg_id(self.queue.as_ptr(), sel(c"commandBuffer")) };
            let command_buffer =
                unsafe { ObjectPtr::retain(command_buffer_raw) }.ok_or_else(|| {
                    PlatformError::Backend(String::from(
                        "MTLCommandQueue.commandBuffer returned nil",
                    ))
                })?;

            self.encode_frame(
                command_buffer.as_ptr(),
                drawable_texture,
                actual_size,
                self.layer_pixel_format,
                clear_rgba,
                damage_plan,
                &scratch_damage,
                instance_buffer,
                path_vertex_buffer,
                &layout,
            )?;

            self.frame_semaphore
                .attach_completion_handler(command_buffer.as_ptr());
            unsafe {
                msg_void_1(
                    command_buffer.as_ptr(),
                    sel(c"presentDrawable:"),
                    drawable,
                );
                msg_void(command_buffer.as_ptr(), sel(c"commit"));
            }
            Ok(command_buffer)
        })();

        self.scratch_damage = scratch_damage;
        let command_buffer = encode_result?;

        permit.disarm();
        if let Some(key) = drawable_key {
            self.damage.mark_drawable_rendered(key, frame_id);
        }
        self.slots[self.slot_index].last_command_buffer = Some(command_buffer);
        self.slot_index = (self.slot_index + 1) % FRAMES_IN_FLIGHT;
        Ok(())
    }

    fn render_to_pixels(
        &mut self,
        scene: &SceneData,
        size: SurfaceSize,
        clear_rgba: [f32; 4],
        output_rgba_premultiplied: &mut [u8],
    ) -> Result<(), PlatformError> {
        let _pool = AutoreleasePool::new();
        if size.width == 0 || size.height == 0 {
            return Err(PlatformError::InvalidArgument(String::from(
                "offscreen render size must be non-zero",
            )));
        }
        let needed = (size.width as usize)
            .checked_mul(size.height as usize)
            .and_then(|pixel_count| pixel_count.checked_mul(4))
            .ok_or_else(|| {
                PlatformError::InvalidArgument(String::from("offscreen pixel buffer overflow"))
            })?;
        if output_rgba_premultiplied.len() < needed {
            return Err(PlatformError::InvalidArgument(format!(
                "output pixel buffer too small: got {}, need {needed}",
                output_rgba_premultiplied.len()
            )));
        }

        let _permit = self.frame_semaphore.acquire();

        let need_target = match self.offscreen_target {
            Some((_, existing_size)) => existing_size != size,
            None => true,
        };
        if need_target {
            let texture = create_2d_texture(
                self.device.as_ptr(),
                size.width,
                size.height,
                mtl::PIXEL_FORMAT_RGBA8_UNORM,
                false,
                mtl::TEXTURE_USAGE_SHADER_READ | mtl::TEXTURE_USAGE_RENDER_TARGET,
                mtl::STORAGE_MODE_PRIVATE,
            )?;
            self.offscreen_target = Some((texture, size));
        }
        let target_texture = self
            .offscreen_target
            .as_ref()
            .expect("offscreen target allocated")
            .0
            .as_ptr();

        let bytes_per_row = align_up_256((size.width as usize) * 4);
        let readback_byte_length = bytes_per_row * (size.height as usize);
        let need_readback = match self.readback_buffer {
            Some((_, capacity)) => capacity < readback_byte_length,
            None => true,
        };
        if need_readback {
            let buffer = create_shared_buffer(self.device.as_ptr(), readback_byte_length, false)?;
            self.readback_buffer = Some((buffer, readback_byte_length));
        }
        let readback_buffer = self
            .readback_buffer
            .as_ref()
            .expect("readback buffer allocated")
            .0
            .as_ptr();

        self.frame_counter = self.frame_counter.saturating_add(1);
        let layout = self.prepared.prepare(scene, size, MAX_TEXTURE_SIZE);
        let (instance_buffer, path_vertex_buffer) = upload_prepared_buffers(
            self.device.as_ptr(),
            &mut self.slots[self.slot_index],
            &self.prepared,
            &layout,
        )?;

        let command_buffer_raw = unsafe { msg_id(self.queue.as_ptr(), sel(c"commandBuffer")) };
        let command_buffer =
            unsafe { ObjectPtr::retain(command_buffer_raw) }.ok_or_else(|| {
                PlatformError::Backend(String::from("MTLCommandQueue.commandBuffer returned nil"))
            })?;

        self.encode_frame(
            command_buffer.as_ptr(),
            target_texture,
            size,
            mtl::PIXEL_FORMAT_RGBA8_UNORM,
            clear_rgba,
            DamagePlan::Full,
            &[],
            instance_buffer,
            path_vertex_buffer,
            &layout,
        )?;

        commit_and_readback_pixels(
            command_buffer.as_ptr(),
            target_texture,
            readback_buffer,
            size,
            bytes_per_row,
            readback_byte_length,
            output_rgba_premultiplied,
        )?;

        self.slots[self.slot_index].last_command_buffer = Some(command_buffer);
        self.slot_index = (self.slot_index + 1) % FRAMES_IN_FLIGHT;
        Ok(())
    }

    fn create_texture(
        &mut self,
        size: SurfaceSize,
        format: TextureFormat,
        mipmapped: bool,
    ) -> Result<TextureId, PlatformError> {
        let _pool = AutoreleasePool::new();
        if size.width == 0
            || size.height == 0
            || size.width > MAX_TEXTURE_SIZE
            || size.height > MAX_TEXTURE_SIZE
        {
            return Err(PlatformError::InvalidArgument(format!(
                "invalid Metal texture dimensions {}x{}",
                size.width, size.height
            )));
        }
        let metal_pixel_format = match format {
            TextureFormat::Alpha8 => mtl::PIXEL_FORMAT_R8_UNORM,
            TextureFormat::Rgba8 | TextureFormat::Rgba8Premultiplied => {
                mtl::PIXEL_FORMAT_RGBA8_UNORM
            }
        };
        let effective_mipmapped = mipmapped && (size.width > 1 || size.height > 1);
        let handle = create_2d_texture(
            self.device.as_ptr(),
            size.width,
            size.height,
            metal_pixel_format,
            effective_mipmapped,
            mtl::TEXTURE_USAGE_SHADER_READ,
            mtl::STORAGE_MODE_PRIVATE,
        )?;
        let entry = TextureEntry {
            handle,
            width: size.width,
            height: size.height,
            format,
            mipmapped: effective_mipmapped,
        };
        let id = if let Some(reused) = self.free_texture_ids.pop() {
            self.textures[reused as usize] = Some(entry);
            reused
        } else {
            let next = u32::try_from(self.textures.len()).map_err(|_| {
                PlatformError::Backend(String::from("texture ID table overflow"))
            })?;
            self.textures.push(Some(entry));
            next
        };
        Ok(TextureId(id))
    }

    fn update_texture(
        &mut self,
        texture: TextureId,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
        pixels: &[u8],
    ) -> Result<(), PlatformError> {
        let _pool = AutoreleasePool::new();
        if width == 0 || height == 0 {
            return Ok(());
        }
        let (texture_handle, format, mipmapped, texture_width, texture_height) = {
            let entry = self
                .textures
                .get(texture.0 as usize)
                .and_then(|option| option.as_ref())
                .ok_or_else(|| {
                    PlatformError::InvalidArgument(format!("unknown TextureId({})", texture.0))
                })?;
            (
                entry.handle.clone(),
                entry.format,
                entry.mipmapped,
                entry.width,
                entry.height,
            )
        };
        if x.saturating_add(width) > texture_width || y.saturating_add(height) > texture_height {
            return Err(PlatformError::InvalidArgument(String::from(
                "texture update rect out of bounds",
            )));
        }
        let bytes_per_pixel = match format {
            TextureFormat::Alpha8 => 1usize,
            TextureFormat::Rgba8 | TextureFormat::Rgba8Premultiplied => 4usize,
        };
        let bytes_per_row = (width as usize) * bytes_per_pixel;
        let total_bytes = bytes_per_row * (height as usize);
        if pixels.len() < total_bytes {
            return Err(PlatformError::InvalidArgument(format!(
                "texture update slice too short: got {}, need {total_bytes}",
                pixels.len()
            )));
        }

        let (staging, staging_offset, destination_pointer) = allocate_staging_region(
            self.device.as_ptr(),
            &mut self.slots[self.slot_index],
            total_bytes,
        )?;
        let destination_slice =
            unsafe { core::slice::from_raw_parts_mut(destination_pointer, total_bytes) };
        if format == TextureFormat::Rgba8 {
            premultiply_rgba8_into(&pixels[..total_bytes], destination_slice);
        } else {
            destination_slice.copy_from_slice(&pixels[..total_bytes]);
        }

        self.pending_uploads.push(PendingUpload {
            staging,
            texture: texture_handle,
            mipmapped,
            staging_offset,
            bytes_per_row,
            x,
            y,
            width,
            height,
        });
        Ok(())
    }

    fn destroy_texture(&mut self, texture: TextureId) -> Result<(), PlatformError> {
        if !texture.is_valid() {
            return Ok(());
        }
        let index = texture.0 as usize;
        if index >= self.textures.len() {
            return Err(PlatformError::InvalidArgument(format!(
                "unknown TextureId({})",
                texture.0
            )));
        }
        if self.textures[index].take().is_some() {
            self.free_texture_ids.push(texture.0);
        }
        Ok(())
    }
}
