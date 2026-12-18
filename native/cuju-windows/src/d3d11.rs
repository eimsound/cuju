// SPDX-License-Identifier: MIT AND Apache-2.0
//
// SOURCE NOTICE: `encode_backdrop_blur` ports the backdrop blur downsample schedule,
// variance-adjusted sigma calculation, and pass setup from `D3D11Renderer.DrawBackdrop` /
// `DrawBlurredRegion`, and `acquire_pooled_target` / `release_all_pooled_targets` port the
// 64px-granularity pooled offscreen target allocation and reuse logic from
// `D3D11Renderer.AcquireTarget` / `ReleaseTargets` (without the 120-frame idle eviction policy),
// in `src/Fuju.Windows/Direct3D/D3D11Renderer.cs` of Fuju (https://github.com/eimsound/Fuju;
// Fuju's NOTICE reads "Fuju / Copyright 2026 Tryanks"), modified (translated from C# to Rust by
// the Cuju contributors) and remaining under the Apache License, Version 2.0
// (`LICENSES/Apache-2.0.txt`). Other code in this file is offered under the MIT License. See
// `NOTICE` and section 1.5 of `THIRD-PARTY-NOTICES.md`.

//! Native Direct3D 11 (`d3d11.dll` + `dxgi.dll` + `d3dcompiler_47.dll` + `dcomp.dll`) scene
//! renderer implementing [`cuju_platform::Renderer`].
//!
//! Features:
//! - `DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL` with `Present1` native dirty rects via
//!   [`SwapChainDamageTracker`], plus DirectComposition (`CreateSwapChainForComposition`) when
//!   `alpha_premultiplied` is requested for translucent / Acrylic / Mica surfaces.
//! - Hardware → WARP software fallback and `DXGI_ERROR_DEVICE_REMOVED` /
//!   `DXGI_ERROR_DEVICE_RESET` automatic recovery via [`DeviceRecoveryState`].
//! - Raw `ByteAddressBuffer` SRVs matching the `naga`-generated SM 5.0 HLSL in [`crate::shaders`],
//!   with VS `register(b3)` [`SpecialConstants`] supplying `first_instance` / `first_vertex`.
//! - Per-layer `(order, kind_rank)` batching via [`PreparedScene`], 64px-aligned pooled offscreen
//!   layer targets (`source = N..1`), hazard-free RTV/SRV transitions, and separable H+V Gaussian
//!   backdrop blur with automatic downsampling.
//! - Dedicated 4x MSAA stencil-then-cover vector path coverage pre-pass (`R8_UNORM` + `D24S8`
//!   resolved into `Texture2DArray` SRV `t9`) supporting both non-zero and even-odd fill rules.
//! - Offscreen staging texture readback for [`Renderer::render_to_pixels`].

#![cfg(target_os = "windows")]

use core::ffi::c_void;
use std::collections::HashMap;

use bytemuck::{Pod, bytes_of, cast_slice};
use cuju_platform::{
    LayerComposite, PlatformError, Renderer, SceneData, SurfaceSize, TextureFormat, TextureId,
};

use crate::abi::{
    BOOL, D3D11_BLEND_DESC, D3D11_BOX, D3D11_BUFFER_DESC, D3D11_DEPTH_STENCIL_DESC,
    D3D11_DEPTH_STENCIL_VIEW_DESC, D3D11_DEPTH_STENCILOP_DESC, D3D11_INPUT_ELEMENT_DESC,
    D3D11_MAPPED_SUBRESOURCE, D3D11_RASTERIZER_DESC, D3D11_RENDER_TARGET_BLEND_DESC,
    D3D11_RENDER_TARGET_VIEW_DESC, D3D11_SAMPLER_DESC, D3D11_SHADER_RESOURCE_VIEW_DESC,
    D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC, D3D11_VIEWPORT, DXGI_PRESENT_PARAMETERS,
    DXGI_SAMPLE_DESC, DXGI_SWAP_CHAIN_DESC1, GUID, HANDLE, HRESULT, HWND, RECT, d3d, iid,
    vtable_slot,
};
use crate::com::{ComPtr, DynamicLibrary, check_hr, vtable_entry};
use crate::damage::{DeviceRecoveryState, DriverKind, RecoveryAction, SwapChainDamageTracker};
use crate::shaders::{
    BlurUniforms, CompositeUniforms, GENERATED_HLSL, PreparedScene, PrimitiveKind, PxRect,
    SpecialConstants, TARGET_GRANULARITY, Uniforms, align_cbuffer_size, cbv_slot, precompiled_dxbc,
    premultiply_rgba8, round_up_granularity, sampler_slot, srv_slot,
};

const SWAP_CHAIN_BUFFERS: u32 = 2;

#[link(name = "d3d11")]
unsafe extern "system" {
    fn D3D11CreateDevice(
        p_adapter: *mut c_void,
        driver_type: u32,
        software: *mut c_void,
        flags: u32,
        p_feature_levels: *const u32,
        feature_levels: u32,
        sdk_version: u32,
        pp_device: *mut *mut c_void,
        p_feature_level: *mut u32,
        pp_immediate_context: *mut *mut c_void,
    ) -> HRESULT;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn WaitForSingleObject(h_handle: HANDLE, dw_milliseconds: u32) -> u32;
    fn CloseHandle(h_object: HANDLE) -> BOOL;
}

type D3DCompileFn = unsafe extern "system" fn(
    p_src_data: *const c_void,
    src_data_size: usize,
    p_source_name: *const i8,
    p_defines: *const c_void,
    p_include: *const c_void,
    p_entrypoint: *const i8,
    p_target: *const i8,
    flags1: u32,
    flags2: u32,
    pp_code: *mut *mut c_void,
    pp_error_msgs: *mut *mut c_void,
) -> HRESULT;

type DCompositionCreateDeviceFn = unsafe extern "system" fn(
    dxgi_device: *mut c_void,
    iid: *const GUID,
    dcomposition_device: *mut *mut c_void,
) -> HRESULT;

/// RAII guard ensuring a Win32 `HANDLE` is closed on every error path unless explicitly disarmed.
struct HandleGuard(HANDLE);

impl HandleGuard {
    fn disarm(mut self) -> HANDLE {
        let h = self.0;
        self.0 = core::ptr::null_mut();
        h
    }
}

impl Drop for HandleGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CloseHandle(self.0) };
            self.0 = core::ptr::null_mut();
        }
    }
}

struct ShaderPipelines {
    quad_vs: ComPtr,
    quad_ps: ComPtr,
    mono_vs: ComPtr,
    mono_ps: ComPtr,
    shadow_vs: ComPtr,
    shadow_ps: ComPtr,
    underline_vs: ComPtr,
    underline_ps: ComPtr,
    poly_vs: ComPtr,
    poly_ps: ComPtr,
    composite_vs: ComPtr,
    composite_ps: ComPtr,
    path_coverage_vs: ComPtr,
    path_stencil_ps: ComPtr,
    path_cover_vs: ComPtr,
    path_cover_ps: ComPtr,
    path_vs: ComPtr,
    path_ps: ComPtr,
    fullscreen_vs: ComPtr,
    blur_ps: ComPtr,
    fill_ps: ComPtr,
    downsample_ps: ComPtr,
    path_input_layout: ComPtr,
}

struct FixedStates {
    blend_premul: ComPtr,
    blend_none: ComPtr,
    blend_stencil_only: ComPtr,
    rasterizer_solid: ComPtr,
    rasterizer_scissor: ComPtr,
    rasterizer_msaa: ComPtr,
    ds_path_nonzero: ComPtr,
    ds_path_evenodd: ComPtr,
    ds_path_cover: ComPtr,
    linear_sampler: ComPtr,
}

#[derive(Default)]
struct DynamicRawBuffer {
    buffer: Option<ComPtr>,
    srv: Option<ComPtr>,
    byte_capacity: usize,
}

struct TextureEntry {
    size: SurfaceSize,
    format: TextureFormat,
    mipmapped: bool,
    texture: ComPtr,
    srv: ComPtr,
}

struct PooledTarget {
    _texture: ComPtr,
    rtv: ComPtr,
    srv: ComPtr,
    width: u32,
    height: u32,
    in_use: bool,
}

struct PathTargets {
    width: u32,
    height: u32,
    layers: u32,
    msaa_color_tex: ComPtr,
    msaa_color_rtv: ComPtr,
    _msaa_depth_tex: ComPtr,
    msaa_dsv: ComPtr,
    resolved_coverage_tex: ComPtr,
    resolved_coverage_srv: ComPtr,
}

/// DirectComposition visual tree binding a `CreateSwapChainForComposition` swap chain to an `HWND`.
/// Fields are ordered so child COM objects drop before the device and before `dcomp.dll` unloads.
struct DirectCompositionBinding {
    _visual: ComPtr,
    _target: ComPtr,
    _device: ComPtr,
    _lib: DynamicLibrary,
}

struct SwapChainResources {
    swap_chain: ComPtr,
    waitable_handle: HANDLE,
    back_buffer_rtv: ComPtr,
    back_buffer_srv: ComPtr,
    _dcomp: Option<DirectCompositionBinding>,
}

impl Drop for SwapChainResources {
    fn drop(&mut self) {
        if !self.waitable_handle.is_null() {
            unsafe { CloseHandle(self.waitable_handle) };
            self.waitable_handle = core::ptr::null_mut();
        }
    }
}

struct DeviceBundle {
    device: ComPtr,
    context: ComPtr,
    factory: ComPtr,
    pipelines: ShaderPipelines,
    states: FixedStates,
    cb_uniforms: ComPtr,
    cb_composite: ComPtr,
    cb_blur: ComPtr,
    cb_special_constants: ComPtr,
    buf_clips: DynamicRawBuffer,
    buf_quads: DynamicRawBuffer,
    buf_shadows: DynamicRawBuffer,
    buf_underlines: DynamicRawBuffer,
    buf_mono_sprites: DynamicRawBuffer,
    buf_poly_sprites: DynamicRawBuffer,
    buf_composites: DynamicRawBuffer,
    buf_paths: DynamicRawBuffer,
    buf_path_verts: Option<ComPtr>,
    buf_path_verts_cap: usize,
    _dummy_2d_tex: ComPtr,
    dummy_2d_srv: ComPtr,
    _dummy_r8_array_tex: ComPtr,
    dummy_r8_array_srv: ComPtr,
    _dummy_rgba_array_tex: ComPtr,
    dummy_rgba_array_srv: ComPtr,
    pool_targets: Vec<PooledTarget>,
    layer_target_indices: Vec<Option<usize>>,
    path_targets: Option<PathTargets>,
}

/// Direct3D 11 scene renderer implementing [`Renderer`].
pub struct D3D11Renderer {
    hwnd: Option<HWND>,
    alpha_premultiplied: bool,
    size: SurfaceSize,
    recovery: DeviceRecoveryState,
    damage: SwapChainDamageTracker,
    bundle: DeviceBundle,
    swap_chain: Option<SwapChainResources>,
    textures: HashMap<u32, TextureEntry>,
    next_texture_id: u32,
    prepared: PreparedScene,
}

impl D3D11Renderer {
    /// Creates a windowed Direct3D 11 renderer attached to a Win32 `HWND` with a Flip-Sequential
    /// swap chain (`Hardware` first, automatically falling back to `WARP`).
    ///
    /// # Safety
    /// `hwnd` must be a valid live Win32 window handle that outlives the returned `D3D11Renderer`.
    pub unsafe fn new_hwnd(hwnd: HWND, size: SurfaceSize) -> Result<Self, PlatformError> {
        unsafe { Self::new_hwnd_with_alpha(hwnd, size, false) }
    }

    /// Creates a windowed Direct3D 11 renderer, optionally using `DXGI_ALPHA_MODE_PREMULTIPLIED`
    /// via `CreateSwapChainForComposition` + DirectComposition for translucent / Acrylic / Mica
    /// windows and popups.
    ///
    /// # Safety
    /// `hwnd` must be a valid live Win32 window handle that outlives the returned `D3D11Renderer`.
    pub unsafe fn new_hwnd_with_alpha(
        hwnd: HWND,
        size: SurfaceSize,
        alpha_premultiplied: bool,
    ) -> Result<Self, PlatformError> {
        if hwnd.is_null() {
            return Err(PlatformError::InvalidArgument(String::from(
                "D3D11Renderer::new_hwnd requires a non-null HWND",
            )));
        }
        let clamped = SurfaceSize {
            width: size.width.max(1),
            height: size.height.max(1),
        };
        let mut recovery = DeviceRecoveryState::default();
        let bundle = create_device_bundle_with_fallback(&mut recovery)?;
        let sc = create_swap_chain_for_hwnd(
            &bundle.device,
            &bundle.factory,
            hwnd,
            clamped,
            alpha_premultiplied,
        )?;
        Ok(Self {
            hwnd: Some(hwnd),
            alpha_premultiplied,
            size: clamped,
            recovery,
            damage: SwapChainDamageTracker::new(clamped, SWAP_CHAIN_BUFFERS as usize),
            bundle,
            swap_chain: Some(sc),
            textures: HashMap::new(),
            next_texture_id: 1,
            prepared: PreparedScene::default(),
        })
    }

    /// Creates an offscreen-only Direct3D 11 renderer (suitable for `render_to_pixels` and tests).
    pub fn new_offscreen() -> Result<Self, PlatformError> {
        let mut recovery = DeviceRecoveryState::default();
        let bundle = create_device_bundle_with_fallback(&mut recovery)?;
        let default_size = SurfaceSize {
            width: 1,
            height: 1,
        };
        Ok(Self {
            hwnd: None,
            alpha_premultiplied: false,
            size: default_size,
            recovery,
            damage: SwapChainDamageTracker::new(default_size, SWAP_CHAIN_BUFFERS as usize),
            bundle,
            swap_chain: None,
            textures: HashMap::new(),
            next_texture_id: 1,
            prepared: PreparedScene::default(),
        })
    }

    /// Returns `true` when the last `Present1` reported `DXGI_STATUS_OCCLUDED`.
    pub fn is_occluded(&self) -> bool {
        self.damage.is_occluded()
    }

    /// Probes visibility without drawing (`Present(0, DXGI_PRESENT_TEST)`).
    pub fn test_occluded(&mut self) -> bool {
        let Some(ref sc) = self.swap_chain else {
            return false;
        };
        let hr = unsafe {
            let f: unsafe extern "system" fn(*mut c_void, u32, u32) -> HRESULT =
                core::mem::transmute(vtable_entry(
                    sc.swap_chain.as_ptr(),
                    vtable_slot::IDXGI_SWAP_CHAIN_PRESENT,
                ));
            f(sc.swap_chain.as_ptr(), 0, d3d::DXGI_PRESENT_TEST)
        };
        let _ = self.damage.record_occlusion_poll(hr);
        self.damage.is_occluded()
    }

    fn recover_from_device_loss(&mut self, hr: HRESULT) -> Result<(), PlatformError> {
        let action = self.recovery.on_hresult(hr);
        match action {
            RecoveryAction::PropagateError => Err(crate::com::hresult_to_error("DXGI/D3D11", hr)),
            RecoveryAction::FatalExhausted => Err(PlatformError::SurfaceLost(format!(
                "D3D11 device recovery exhausted after HRESULT 0x{:08X}",
                hr as u32
            ))),
            RecoveryAction::RecreateDevice { driver, .. } => {
                // Release swap chain & DirectComposition binding, pooled targets, and textures
                // before flushing the old context so DXGI releases the HWND cleanly.
                self.swap_chain = None;
                self.bundle.pool_targets.clear();
                self.bundle.layer_target_indices.clear();
                self.bundle.path_targets = None;
                let texture_specs: Vec<(u32, SurfaceSize, TextureFormat, bool)> = self
                    .textures
                    .iter()
                    .map(|(&id, t)| (id, t.size, t.format, t.mipmapped))
                    .collect();
                self.textures.clear();
                ctx_clear_state_and_flush(&self.bundle.context);

                let new_bundle = match create_device_bundle(driver) {
                    Ok(b) => b,
                    Err(_) if driver == DriverKind::Hardware => {
                        match self.recovery.fallback_to_warp() {
                            RecoveryAction::RecreateDevice { driver: d, .. } => {
                                create_device_bundle(d)?
                            }
                            _ => {
                                return Err(PlatformError::SurfaceLost(String::from(
                                    "D3D11 WARP fallback failed",
                                )));
                            }
                        }
                    }
                    Err(e) => return Err(e),
                };

                let new_sc = if let Some(hwnd) = self.hwnd {
                    Some(create_swap_chain_for_hwnd(
                        &new_bundle.device,
                        &new_bundle.factory,
                        hwnd,
                        self.size,
                        self.alpha_premultiplied,
                    )?)
                } else {
                    None
                };

                self.bundle = new_bundle;
                self.swap_chain = new_sc;
                self.damage.reset_for_resize(self.size);

                // Recreate texture handles under the same TextureIds (core repopulates on reset).
                for (id, size, format, mipmapped) in texture_specs {
                    if let Ok(entry) =
                        create_texture_entry(&self.bundle.device, size, format, mipmapped)
                    {
                        self.textures.insert(id, entry);
                    }
                }
                Ok(())
            }
        }
    }

    fn upload_prepared_buffers(&mut self) -> Result<(), PlatformError> {
        let dev = &self.bundle.device;
        let ctx = &self.bundle.context;
        upload_raw_slice(dev, ctx, &mut self.bundle.buf_clips, &self.prepared.clips)?;
        upload_raw_slice(dev, ctx, &mut self.bundle.buf_quads, &self.prepared.quads)?;
        upload_raw_slice(
            dev,
            ctx,
            &mut self.bundle.buf_shadows,
            &self.prepared.shadows,
        )?;
        upload_raw_slice(
            dev,
            ctx,
            &mut self.bundle.buf_underlines,
            &self.prepared.underlines,
        )?;
        upload_raw_slice(
            dev,
            ctx,
            &mut self.bundle.buf_mono_sprites,
            &self.prepared.monochrome_sprites,
        )?;
        upload_raw_slice(
            dev,
            ctx,
            &mut self.bundle.buf_poly_sprites,
            &self.prepared.polychrome_sprites,
        )?;
        upload_raw_slice(
            dev,
            ctx,
            &mut self.bundle.buf_composites,
            &self.prepared.layers,
        )?;
        upload_raw_slice(
            dev,
            ctx,
            &mut self.bundle.buf_paths,
            &self.prepared.gpu_path_fills,
        )?;
        if !self.prepared.path_vertices_xy.is_empty() {
            upload_path_vertices(&mut self.bundle, &self.prepared.path_vertices_xy)?;
        }
        Ok(())
    }

    fn acquire_pooled_target(
        &mut self,
        minimum_width: u32,
        minimum_height: u32,
    ) -> Result<usize, PlatformError> {
        let max_dim = d3d::D3D11_REQ_TEXTURE2D_U_OR_V_DIMENSION;
        let req_w = round_up_granularity(minimum_width.max(1), TARGET_GRANULARITY).min(max_dim);
        let req_h = round_up_granularity(minimum_height.max(1), TARGET_GRANULARITY).min(max_dim);

        for (idx, target) in self.bundle.pool_targets.iter_mut().enumerate() {
            if !target.in_use && target.width == req_w && target.height == req_h {
                target.in_use = true;
                return Ok(idx);
            }
        }

        let desc = D3D11_TEXTURE2D_DESC {
            width: req_w,
            height: req_h,
            mip_levels: 1,
            array_size: 1,
            format: d3d::DXGI_FORMAT_R8G8B8A8_UNORM,
            sample_desc: DXGI_SAMPLE_DESC {
                count: 1,
                quality: 0,
            },
            usage: d3d::D3D11_USAGE_DEFAULT,
            bind_flags: d3d::D3D11_BIND_RENDER_TARGET | d3d::D3D11_BIND_SHADER_RESOURCE,
            cpu_access_flags: 0,
            misc_flags: 0,
        };
        let texture = create_texture2d(&self.bundle.device, &desc, None)?;
        let rtv = create_rtv(&self.bundle.device, &texture, None)?;
        let srv = create_srv(&self.bundle.device, &texture, None)?;

        let idx = self.bundle.pool_targets.len();
        self.bundle.pool_targets.push(PooledTarget {
            _texture: texture,
            rtv,
            srv,
            width: req_w,
            height: req_h,
            in_use: true,
        });
        Ok(idx)
    }

    fn release_all_pooled_targets(&mut self) {
        for target in &mut self.bundle.pool_targets {
            target.in_use = false;
        }
        self.bundle.layer_target_indices.clear();
    }

    fn ensure_path_targets(
        &mut self,
        width: u32,
        height: u32,
        layers: u32,
    ) -> Result<(), PlatformError> {
        let max_dim = d3d::D3D11_REQ_TEXTURE2D_U_OR_V_DIMENSION;
        let req_w = round_up_granularity(width.max(64), TARGET_GRANULARITY).min(max_dim);
        let req_h = round_up_granularity(height.max(64), TARGET_GRANULARITY).min(max_dim);
        let req_layers = layers.max(2);

        if let Some(ref path_targets) = self.bundle.path_targets
            && path_targets.width >= req_w
            && path_targets.height >= req_h
            && path_targets.layers >= req_layers
        {
            return Ok(());
        }

        self.bundle.path_targets = None;
        let dev = &self.bundle.device;

        // 4x MSAA R8_UNORM coverage color target.
        let msaa_color_desc = D3D11_TEXTURE2D_DESC {
            width: req_w,
            height: req_h,
            mip_levels: 1,
            array_size: 1,
            format: d3d::DXGI_FORMAT_R8_UNORM,
            sample_desc: DXGI_SAMPLE_DESC {
                count: 4,
                quality: d3d::D3D11_STANDARD_MULTISAMPLE_PATTERN,
            },
            usage: d3d::D3D11_USAGE_DEFAULT,
            bind_flags: d3d::D3D11_BIND_RENDER_TARGET,
            cpu_access_flags: 0,
            misc_flags: 0,
        };
        let msaa_color_tex = create_texture2d(dev, &msaa_color_desc, None)?;
        let msaa_rtv_desc = D3D11_RENDER_TARGET_VIEW_DESC {
            format: d3d::DXGI_FORMAT_R8_UNORM,
            view_dimension: d3d::D3D11_RTV_DIMENSION_TEXTURE2DMS,
            union0: 0,
            union1: 0,
            union2: 0,
        };
        let msaa_color_rtv = create_rtv(dev, &msaa_color_tex, Some(&msaa_rtv_desc))?;

        // 4x MSAA D24_UNORM_S8_UINT depth-stencil buffer.
        let msaa_depth_desc = D3D11_TEXTURE2D_DESC {
            width: req_w,
            height: req_h,
            mip_levels: 1,
            array_size: 1,
            format: d3d::DXGI_FORMAT_D24_UNORM_S8_UINT,
            sample_desc: DXGI_SAMPLE_DESC {
                count: 4,
                quality: d3d::D3D11_STANDARD_MULTISAMPLE_PATTERN,
            },
            usage: d3d::D3D11_USAGE_DEFAULT,
            bind_flags: d3d::D3D11_BIND_DEPTH_STENCIL,
            cpu_access_flags: 0,
            misc_flags: 0,
        };
        let msaa_depth_tex = create_texture2d(dev, &msaa_depth_desc, None)?;
        let msaa_dsv_desc = D3D11_DEPTH_STENCIL_VIEW_DESC {
            format: d3d::DXGI_FORMAT_D24_UNORM_S8_UINT,
            view_dimension: d3d::D3D11_DSV_DIMENSION_TEXTURE2DMS,
            flags: 0,
            union0: 0,
            union1: 0,
            union2: 0,
        };
        let msaa_dsv = create_dsv(dev, &msaa_depth_tex, Some(&msaa_dsv_desc))?;

        // Single-sampled resolved R8_UNORM Texture2DArray SRV (bound at t9).
        let resolved_desc = D3D11_TEXTURE2D_DESC {
            width: req_w,
            height: req_h,
            mip_levels: 1,
            array_size: req_layers,
            format: d3d::DXGI_FORMAT_R8_UNORM,
            sample_desc: DXGI_SAMPLE_DESC {
                count: 1,
                quality: 0,
            },
            usage: d3d::D3D11_USAGE_DEFAULT,
            bind_flags: d3d::D3D11_BIND_SHADER_RESOURCE,
            cpu_access_flags: 0,
            misc_flags: 0,
        };
        let resolved_coverage_tex = create_texture2d(dev, &resolved_desc, None)?;
        let resolved_srv_desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
            format: d3d::DXGI_FORMAT_R8_UNORM,
            view_dimension: d3d::D3D11_SRV_DIMENSION_TEXTURE2DARRAY,
            union0: 0,          // MostDetailedMip
            union1: 1,          // MipLevels
            union2: 0,          // FirstArraySlice
            union3: req_layers, // ArraySize
        };
        let resolved_coverage_srv =
            create_srv(dev, &resolved_coverage_tex, Some(&resolved_srv_desc))?;

        self.bundle.path_targets = Some(PathTargets {
            width: req_w,
            height: req_h,
            layers: req_layers,
            msaa_color_tex,
            msaa_color_rtv,
            _msaa_depth_tex: msaa_depth_tex,
            msaa_dsv,
            resolved_coverage_tex,
            resolved_coverage_srv,
        });
        Ok(())
    }

    fn update_special_constants(
        &self,
        first_vertex: i32,
        first_instance: u32,
    ) -> Result<(), PlatformError> {
        let sc = SpecialConstants {
            first_vertex,
            first_instance,
            other: 0,
            _pad: 0,
        };
        update_cbuffer(
            &self.bundle.context,
            &self.bundle.cb_special_constants,
            bytes_of(&sc),
        )
    }

    fn bind_common_scene_resources(&self) {
        let ctx = &self.bundle.context;
        let vs_cbs = [
            self.bundle.cb_uniforms.as_ptr(),
            self.bundle.cb_composite.as_ptr(),
            self.bundle.cb_blur.as_ptr(),
            self.bundle.cb_special_constants.as_ptr(),
        ];
        ctx_vs_set_cbuffers(ctx, cbv_slot::UNIFORMS, &vs_cbs);
        ctx_ps_set_cbuffers(ctx, cbv_slot::UNIFORMS, &vs_cbs[..3]);

        let srvs = [
            self.bundle
                .buf_quads
                .srv
                .as_ref()
                .map_or(core::ptr::null_mut(), ComPtr::as_ptr),
            self.bundle
                .buf_mono_sprites
                .srv
                .as_ref()
                .map_or(core::ptr::null_mut(), ComPtr::as_ptr),
            self.bundle
                .buf_clips
                .srv
                .as_ref()
                .map_or(core::ptr::null_mut(), ComPtr::as_ptr),
            self.bundle
                .buf_shadows
                .srv
                .as_ref()
                .map_or(core::ptr::null_mut(), ComPtr::as_ptr),
            self.bundle
                .buf_underlines
                .srv
                .as_ref()
                .map_or(core::ptr::null_mut(), ComPtr::as_ptr),
            self.bundle
                .buf_poly_sprites
                .srv
                .as_ref()
                .map_or(core::ptr::null_mut(), ComPtr::as_ptr),
            self.bundle
                .buf_composites
                .srv
                .as_ref()
                .map_or(core::ptr::null_mut(), ComPtr::as_ptr),
            self.bundle
                .buf_paths
                .srv
                .as_ref()
                .map_or(core::ptr::null_mut(), ComPtr::as_ptr),
        ];
        ctx_vs_set_srvs(ctx, srv_slot::QUADS, &srvs);
        ctx_ps_set_srvs(ctx, srv_slot::QUADS, &srvs);
        ctx_ps_set_sampler(
            ctx,
            sampler_slot::LINEAR,
            self.bundle.states.linear_sampler.as_ptr(),
        );
    }

    fn encode_paths(&mut self) -> Result<(), PlatformError> {
        if self.prepared.path_draws.is_empty() {
            return Ok(());
        }
        let Some(vb_ptr) = self.bundle.buf_path_verts.as_ref().map(ComPtr::as_ptr) else {
            return Ok(());
        };

        let required_width = self.prepared.path_texture_width;
        let required_height = self.prepared.path_texture_height;
        let required_layers = self.prepared.path_texture_layers;
        self.ensure_path_targets(required_width, required_height, required_layers)?;

        // Unbind t9/t10 SRVs before resolving into `resolved_coverage_tex`.
        let null_pair = [core::ptr::null_mut::<c_void>(); 2];
        ctx_ps_set_srvs(&self.bundle.context, srv_slot::PATH_COVERAGE, &null_pair);

        let (path_width, path_height, msaa_rtv, msaa_dsv, msaa_tex, resolved_tex) = {
            let path_targets = self.bundle.path_targets.as_ref().unwrap();
            (
                path_targets.width,
                path_targets.height,
                path_targets.msaa_color_rtv.as_ptr(),
                path_targets.msaa_dsv.as_ptr(),
                path_targets.msaa_color_tex.as_ptr(),
                path_targets.resolved_coverage_tex.as_ptr(),
            )
        };

        let uniforms = Uniforms {
            viewport: [path_width as f32, path_height as f32],
            clip_count: 0,
            reserved: 0,
            origin: [0.0, 0.0],
            reserved1: [0.0, 0.0],
        };
        update_cbuffer(
            &self.bundle.context,
            &self.bundle.cb_uniforms,
            bytes_of(&uniforms),
        )?;
        self.update_special_constants(0, 0)?;

        let ctx = &self.bundle.context;
        let viewport = D3D11_VIEWPORT {
            top_left_x: 0.0,
            top_left_y: 0.0,
            width: path_width as f32,
            height: path_height as f32,
            min_depth: 0.0,
            max_depth: 1.0,
        };
        let stride = core::mem::size_of::<[f32; 2]>() as u32;
        let draw_count = self.prepared.path_draws.len();

        let mut first = 0usize;
        while first < draw_count {
            let layer = self.prepared.path_draws[first].layer;
            let mut end = first + 1;
            while end < draw_count && self.prepared.path_draws[end].layer == layer {
                end += 1;
            }

            ctx_om_set_render_targets(ctx, msaa_rtv, msaa_dsv);
            ctx_clear_rtv(ctx, msaa_rtv, &[0.0, 0.0, 0.0, 0.0]);
            ctx_clear_dsv_stencil(ctx, msaa_dsv, 0);
            ctx_rs_set_viewports(ctx, &viewport);
            ctx_rs_set_state(ctx, self.bundle.states.rasterizer_msaa.as_ptr());

            for idx in first..end {
                let draw = self.prepared.path_draws[idx];
                let scissor = RECT {
                    left: draw.scissor.x.max(0),
                    top: draw.scissor.y.max(0),
                    right: (draw.scissor.x + draw.scissor.width).max(0),
                    bottom: (draw.scissor.y + draw.scissor.height).max(0),
                };
                ctx_rs_set_scissor(ctx, &scissor);

                // Step 1: Stencil winding pass (non-zero or even-odd) with color writes disabled.
                let ds_state = if draw.even_odd {
                    self.bundle.states.ds_path_evenodd.as_ptr()
                } else {
                    self.bundle.states.ds_path_nonzero.as_ptr()
                };
                ctx_ia_set_input_layout(ctx, self.bundle.pipelines.path_input_layout.as_ptr());
                ctx_ia_set_vertex_buffer(ctx, vb_ptr, stride, 0);
                ctx_ia_set_topology(ctx, d3d::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                ctx_om_set_blend_state(ctx, self.bundle.states.blend_stencil_only.as_ptr());
                ctx_om_set_depth_stencil_state(ctx, ds_state, 0);
                ctx_vs_set_shader(ctx, self.bundle.pipelines.path_coverage_vs.as_ptr());
                ctx_ps_set_shader(ctx, self.bundle.pipelines.path_stencil_ps.as_ptr());
                ctx_draw(ctx, draw.vertex_count, draw.vertex_start);

                // Step 2: Cover quad pass writing 1.0 where stencil != 0 and zeroing stencil.
                ctx_ia_set_input_layout(ctx, core::ptr::null_mut());
                ctx_ia_set_topology(ctx, d3d::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
                ctx_om_set_blend_state(ctx, self.bundle.states.blend_none.as_ptr());
                ctx_om_set_depth_stencil_state(ctx, self.bundle.states.ds_path_cover.as_ptr(), 0);
                ctx_vs_set_shader(ctx, self.bundle.pipelines.path_cover_vs.as_ptr());
                ctx_ps_set_shader(ctx, self.bundle.pipelines.path_cover_ps.as_ptr());
                ctx_draw(ctx, 4, 0);
            }

            // Unbind MSAA RTV/DSV & depth-stencil state before resolving into Texture2DArray slice.
            ctx_om_set_depth_stencil_state(ctx, core::ptr::null_mut(), 0);
            ctx_om_set_render_targets(ctx, core::ptr::null_mut(), core::ptr::null_mut());
            ctx_resolve_subresource(
                ctx,
                resolved_tex,
                layer, // D3D11CalcSubresource(mip=0, array_slice=layer, mip_levels=1) == layer
                msaa_tex,
                0,
                d3d::DXGI_FORMAT_R8_UNORM,
            );

            first = end;
        }
        Ok(())
    }

    fn encode_offscreen_layers(&mut self) -> Result<(), PlatformError> {
        let count = self.prepared.layer_plans.len();
        self.bundle.layer_target_indices.clear();
        self.bundle.layer_target_indices.resize(count, None);

        // Render nested layers bottom-up (highest source index down to 1).
        for layer_index in (1..count).rev() {
            let plan = self.prepared.layer_plans[layer_index];
            if plan.rect.is_empty() || plan.batch_count == 0 {
                continue;
            }
            let target_idx =
                self.acquire_pooled_target(plan.rect.width as u32, plan.rect.height as u32)?;
            self.bundle.layer_target_indices[layer_index] = Some(target_idx);

            let (rtv, srv, w, h) = {
                let target = &self.bundle.pool_targets[target_idx];
                (
                    target.rtv.clone(),
                    target.srv.clone(),
                    target.width,
                    target.height,
                )
            };

            let uniforms = Uniforms {
                viewport: [w as f32, h as f32],
                clip_count: self.prepared.clips.len() as u32,
                reserved: 0,
                origin: [plan.rect.x as f32, plan.rect.y as f32],
                reserved1: [0.0, 0.0],
            };
            update_cbuffer(
                &self.bundle.context,
                &self.bundle.cb_uniforms,
                bytes_of(&uniforms),
            )?;

            let viewport = D3D11_VIEWPORT {
                top_left_x: 0.0,
                top_left_y: 0.0,
                width: w as f32,
                height: h as f32,
                min_depth: 0.0,
                max_depth: 1.0,
            };
            let ctx = &self.bundle.context;
            ctx_om_set_render_targets(ctx, rtv.as_ptr(), core::ptr::null_mut());
            ctx_clear_rtv(ctx, rtv.as_ptr(), &[0.0, 0.0, 0.0, 0.0]);
            ctx_rs_set_viewports(ctx, &viewport);
            ctx_rs_set_state(ctx, self.bundle.states.rasterizer_solid.as_ptr());

            self.encode_batches(
                &rtv,
                Some(&srv),
                plan.rect,
                w,
                h,
                plan.batch_start,
                plan.batch_count,
                None,
            )?;

            // Unbind RTV immediately so parent layers can safely sample this pooled target as SRV.
            ctx_om_set_render_targets(
                &self.bundle.context,
                core::ptr::null_mut(),
                core::ptr::null_mut(),
            );
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn encode_batches(
        &mut self,
        target_rtv: &ComPtr,
        target_srv: Option<&ComPtr>,
        target_rect: PxRect,
        target_w: u32,
        target_h: u32,
        batch_start: usize,
        batch_count: usize,
        scissor_override: Option<RECT>,
    ) -> Result<(), PlatformError> {
        let mut active_kind: Option<PrimitiveKind> = None;

        for batch_index in batch_start..batch_start + batch_count {
            let batch = self.prepared.batches[batch_index];
            if batch.count == 0 {
                continue;
            }

            if batch.kind == PrimitiveKind::Layer {
                self.encode_layer_composite(
                    target_rtv,
                    target_srv,
                    target_rect,
                    target_w,
                    target_h,
                    batch.first_instance,
                    scissor_override,
                )?;
                active_kind = None;
                continue;
            }

            self.update_special_constants(0, batch.first_instance)?;
            let ctx = &self.bundle.context;

            if active_kind != Some(batch.kind) {
                ctx_om_set_blend_state(ctx, self.bundle.states.blend_premul.as_ptr());
                ctx_ia_set_input_layout(ctx, core::ptr::null_mut());
                ctx_ia_set_topology(ctx, d3d::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
                let (vs, ps) = match batch.kind {
                    PrimitiveKind::Quad => (
                        self.bundle.pipelines.quad_vs.as_ptr(),
                        self.bundle.pipelines.quad_ps.as_ptr(),
                    ),
                    PrimitiveKind::MonoSprite => (
                        self.bundle.pipelines.mono_vs.as_ptr(),
                        self.bundle.pipelines.mono_ps.as_ptr(),
                    ),
                    PrimitiveKind::Shadow => (
                        self.bundle.pipelines.shadow_vs.as_ptr(),
                        self.bundle.pipelines.shadow_ps.as_ptr(),
                    ),
                    PrimitiveKind::Underline => (
                        self.bundle.pipelines.underline_vs.as_ptr(),
                        self.bundle.pipelines.underline_ps.as_ptr(),
                    ),
                    PrimitiveKind::PolySprite => (
                        self.bundle.pipelines.poly_vs.as_ptr(),
                        self.bundle.pipelines.poly_ps.as_ptr(),
                    ),
                    PrimitiveKind::Path => (
                        self.bundle.pipelines.path_vs.as_ptr(),
                        self.bundle.pipelines.path_ps.as_ptr(),
                    ),
                    PrimitiveKind::Layer => unreachable!(),
                };
                ctx_vs_set_shader(ctx, vs);
                ctx_ps_set_shader(ctx, ps);
                active_kind = Some(batch.kind);
            }

            match batch.kind {
                PrimitiveKind::MonoSprite | PrimitiveKind::PolySprite => {
                    let srv_ptr = self
                        .textures
                        .get(&batch.texture_id)
                        .map_or(self.bundle.dummy_2d_srv.as_ptr(), |t| t.srv.as_ptr());
                    ctx_ps_set_srvs(ctx, srv_slot::BOUND_TEXTURE, &[srv_ptr]);
                }
                PrimitiveKind::Path => {
                    let cov_ptr = self
                        .bundle
                        .path_targets
                        .as_ref()
                        .map_or(self.bundle.dummy_r8_array_srv.as_ptr(), |path_targets| {
                            path_targets.resolved_coverage_srv.as_ptr()
                        });
                    let pic_ptr = self.bundle.dummy_rgba_array_srv.as_ptr();
                    ctx_ps_set_srvs(ctx, srv_slot::PATH_COVERAGE, &[cov_ptr, pic_ptr]);
                }
                _ => {}
            }

            ctx_draw_instanced(ctx, 4, batch.count, 0, batch.first_instance);
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn encode_layer_composite(
        &mut self,
        target_rtv: &ComPtr,
        target_srv: Option<&ComPtr>,
        target_rect: PxRect,
        target_w: u32,
        target_h: u32,
        composite_idx: u32,
        scissor_override: Option<RECT>,
    ) -> Result<(), PlatformError> {
        let comp = self.prepared.layers[composite_idx as usize];
        let src_layer = comp.source as usize;
        let layer_target = self
            .bundle
            .layer_target_indices
            .get(src_layer)
            .copied()
            .flatten();
        let content_rect = self
            .prepared
            .layer_plans
            .get(src_layer)
            .map_or(PxRect::default(), |p| p.rect);

        let mut comp_uni = CompositeUniforms {
            content_rect: if layer_target.is_some() {
                [
                    content_rect.x as f32,
                    content_rect.y as f32,
                    content_rect.width as f32,
                    content_rect.height as f32,
                ]
            } else {
                [0.0; 4]
            },
            backdrop_rect: [0.0, 0.0, 1.0, 0.0],
            backdrop_size: [1.0, 1.0],
            reserved: [0.0, 0.0],
        };

        let mut backdrop_target: Option<usize> = None;
        if (comp.flags & LayerComposite::BACKDROP_FLAG) != 0
            && let Some(src_srv) = target_srv
        {
            let clip_idx = if (comp.clip as usize) < self.prepared.clips.len() {
                comp.clip as usize
            } else {
                0
            };
            let clip_bounds = self.prepared.clips[clip_idx].bounds;

            // Unbind current RTV BEFORE binding its texture as an SRV (eliminates D3D11 RTV+SRV hazard).
            ctx_om_set_render_targets(
                &self.bundle.context,
                core::ptr::null_mut(),
                core::ptr::null_mut(),
            );

            backdrop_target = self.encode_backdrop_blur(
                src_srv,
                target_rect,
                target_w,
                target_h,
                &comp,
                clip_bounds,
                &mut comp_uni,
            )?;

            // Unbind blur SRVs before rebinding the main RTV without clearing.
            let nulls = [core::ptr::null_mut::<c_void>(); 4];
            ctx_ps_set_srvs(&self.bundle.context, srv_slot::BOUND_TEXTURE, &nulls);

            let ctx = &self.bundle.context;
            let viewport = D3D11_VIEWPORT {
                top_left_x: 0.0,
                top_left_y: 0.0,
                width: target_w as f32,
                height: target_h as f32,
                min_depth: 0.0,
                max_depth: 1.0,
            };
            ctx_om_set_render_targets(ctx, target_rtv.as_ptr(), core::ptr::null_mut());
            ctx_rs_set_viewports(ctx, &viewport);
            if let Some(sc) = scissor_override {
                ctx_rs_set_state(ctx, self.bundle.states.rasterizer_scissor.as_ptr());
                ctx_rs_set_scissor(ctx, &sc);
            } else {
                ctx_rs_set_state(ctx, self.bundle.states.rasterizer_solid.as_ptr());
            }
        }

        if layer_target.is_none() && backdrop_target.is_none() {
            return Ok(());
        }

        update_cbuffer(
            &self.bundle.context,
            &self.bundle.cb_composite,
            bytes_of(&comp_uni),
        )?;
        self.update_special_constants(0, composite_idx)?;

        let front_srv = layer_target.map_or(self.bundle.dummy_2d_srv.as_ptr(), |idx| {
            self.bundle.pool_targets[idx].srv.as_ptr()
        });
        let back_srv = backdrop_target.map_or(self.bundle.dummy_2d_srv.as_ptr(), |idx| {
            self.bundle.pool_targets[idx].srv.as_ptr()
        });

        let ctx = &self.bundle.context;
        ctx_om_set_blend_state(ctx, self.bundle.states.blend_premul.as_ptr());
        ctx_ia_set_input_layout(ctx, core::ptr::null_mut());
        ctx_ia_set_topology(ctx, d3d::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
        ctx_ps_set_srvs(ctx, srv_slot::BOUND_TEXTURE, &[front_srv]);
        ctx_ps_set_srvs(ctx, srv_slot::BACKDROP, &[back_srv]);
        ctx_vs_set_shader(ctx, self.bundle.pipelines.composite_vs.as_ptr());
        ctx_ps_set_shader(ctx, self.bundle.pipelines.composite_ps.as_ptr());
        ctx_draw_instanced(ctx, 4, 1, 0, composite_idx);

        // Unbind t8 and t11 after composite draw so pooled targets can be reused cleanly.
        ctx_ps_set_srvs(ctx, srv_slot::BOUND_TEXTURE, &[core::ptr::null_mut()]);
        ctx_ps_set_srvs(ctx, srv_slot::BACKDROP, &[core::ptr::null_mut()]);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn encode_backdrop_blur(
        &mut self,
        source_srv: &ComPtr,
        source_rect: PxRect,
        source_w: u32,
        source_h: u32,
        composite: &LayerComposite,
        clip_bounds: [f32; 4],
        out_comp: &mut CompositeUniforms,
    ) -> Result<Option<usize>, PlatformError> {
        let region = PxRect::cover(composite.bounds)
            .inflate(1)
            .intersect(source_rect)
            .intersect(PxRect::cover(clip_bounds));
        if region.is_empty() {
            return Ok(None);
        }

        let sigma = composite.backdrop_sigma.max(0.0);
        let factor: i32 = if sigma <= 8.0 {
            1
        } else if sigma <= 16.0 {
            2
        } else if sigma <= 32.0 {
            4
        } else {
            8
        };
        let reduced = if factor == 1 {
            sigma
        } else {
            (sigma * sigma - (factor * factor) as f32 * 0.25)
                .max(0.25)
                .sqrt()
                / factor as f32
        };
        let margin = (3.0 * sigma).ceil() as i32 + factor;
        let extent = region.inflate(margin);
        let width = ((extent.width + factor - 1) / factor).max(1) as u32;
        let height = ((extent.height + factor - 1) / factor).max(1) as u32;

        self.update_special_constants(0, 0)?;

        let mut input_srv = source_srv.clone();
        let mut offset_x = (extent.x - source_rect.x) as f32;
        let mut offset_y = (extent.y - source_rect.y) as f32;
        let mut inv_w = 1.0 / source_w.max(1) as f32;
        let mut inv_h = 1.0 / source_h.max(1) as f32;

        if factor > 1 {
            let down_idx = self.acquire_pooled_target(width, height)?;
            let downsample_uniforms = BlurUniforms {
                source_offset: [offset_x, offset_y],
                source_scale: [factor as f32, factor as f32],
                inverse_source_size: [inv_w, inv_h],
                direction: [0.0, 0.0],
                tap_count: (factor / 2) as u32,
                ..BlurUniforms::default()
            };
            let down_ps = self.bundle.pipelines.downsample_ps.as_ptr();
            self.encode_fullscreen_to_pooled(down_idx, down_ps, &downsample_uniforms, &input_srv)?;
            let downsample_target = &self.bundle.pool_targets[down_idx];
            input_srv = downsample_target.srv.clone();
            offset_x = 0.0;
            offset_y = 0.0;
            inv_w = 1.0 / downsample_target.width.max(1) as f32;
            inv_h = 1.0 / downsample_target.height.max(1) as f32;
        }

        // Horizontal separable Gaussian blur pass (into pooled ping target).
        let horiz_idx = self.acquire_pooled_target(width, height)?;
        let (tap_count, taps) = BlurUniforms::gaussian_taps(reduced);
        let mut pass_uniforms = BlurUniforms {
            source_offset: [offset_x, offset_y],
            source_scale: [1.0, 1.0],
            inverse_source_size: [inv_w, inv_h],
            direction: [1.0, 0.0],
            tap_count,
            reserved0: 0,
            reserved1: 0,
            reserved2: 0,
            taps,
        };
        let blur_ps = self.bundle.pipelines.blur_ps.as_ptr();
        self.encode_fullscreen_to_pooled(horiz_idx, blur_ps, &pass_uniforms, &input_srv)?;

        // Vertical separable Gaussian blur pass (into pooled pong target).
        let vert_idx = self.acquire_pooled_target(width, height)?;
        let (horiz_srv, horiz_w, horiz_h) = {
            let horizontal_target = &self.bundle.pool_targets[horiz_idx];
            (
                horizontal_target.srv.clone(),
                horizontal_target.width,
                horizontal_target.height,
            )
        };
        pass_uniforms.source_offset = [0.0, 0.0];
        pass_uniforms.inverse_source_size =
            [1.0 / horiz_w.max(1) as f32, 1.0 / horiz_h.max(1) as f32];
        pass_uniforms.direction = [0.0, 1.0];
        self.encode_fullscreen_to_pooled(vert_idx, blur_ps, &pass_uniforms, &horiz_srv)?;

        let vertical_target = &self.bundle.pool_targets[vert_idx];
        out_comp.backdrop_rect = [extent.x as f32, extent.y as f32, factor as f32, 0.0];
        out_comp.backdrop_size = [vertical_target.width as f32, vertical_target.height as f32];
        Ok(Some(vert_idx))
    }

    fn encode_fullscreen_to_pooled(
        &self,
        target_idx: usize,
        pixel_shader: *mut c_void,
        uniforms: &BlurUniforms,
        source_srv: &ComPtr,
    ) -> Result<(), PlatformError> {
        update_cbuffer(
            &self.bundle.context,
            &self.bundle.cb_blur,
            bytes_of(uniforms),
        )?;
        let target = &self.bundle.pool_targets[target_idx];
        let viewport = D3D11_VIEWPORT {
            top_left_x: 0.0,
            top_left_y: 0.0,
            width: target.width as f32,
            height: target.height as f32,
            min_depth: 0.0,
            max_depth: 1.0,
        };
        let ctx = &self.bundle.context;
        ctx_om_set_render_targets(ctx, target.rtv.as_ptr(), core::ptr::null_mut());
        ctx_rs_set_viewports(ctx, &viewport);
        ctx_rs_set_state(ctx, self.bundle.states.rasterizer_solid.as_ptr());
        ctx_om_set_blend_state(ctx, self.bundle.states.blend_none.as_ptr());
        ctx_ia_set_input_layout(ctx, core::ptr::null_mut());
        ctx_ia_set_topology(ctx, d3d::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
        ctx_ps_set_srvs(ctx, srv_slot::BOUND_TEXTURE, &[source_srv.as_ptr()]);
        ctx_vs_set_shader(ctx, self.bundle.pipelines.fullscreen_vs.as_ptr());
        ctx_ps_set_shader(ctx, pixel_shader);
        ctx_draw(ctx, 4, 0);

        // Immediately unbind SRV and RTV to avoid D3D11 RTV/SRV aliasing hazards.
        ctx_ps_set_srvs(ctx, srv_slot::BOUND_TEXTURE, &[core::ptr::null_mut()]);
        ctx_om_set_render_targets(ctx, core::ptr::null_mut(), core::ptr::null_mut());
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_scene_into_target(
        &mut self,
        rtv: &ComPtr,
        target_srv: Option<&ComPtr>,
        size: SurfaceSize,
        scene: &SceneData,
        clear_rgba: [f32; 4],
        scissor_rects: &[RECT],
        full_clear: bool,
    ) -> Result<(), PlatformError> {
        self.release_all_pooled_targets();
        self.prepared
            .prepare(scene, size, d3d::D3D11_REQ_TEXTURE2D_U_OR_V_DIMENSION);

        let result = (|| {
            self.upload_prepared_buffers()?;
            self.bind_common_scene_resources();

            // 1. Dedicated 4x MSAA vector path coverage pre-pass.
            self.encode_paths()?;

            // 2. Offscreen nested layer targets (source = N..1) into 64px-aligned pooled targets.
            self.encode_offscreen_layers()?;

            // 3. Root layer 0 pass into the main target.
            let uniforms = Uniforms {
                viewport: [size.width as f32, size.height as f32],
                clip_count: self.prepared.clips.len() as u32,
                reserved: 0,
                origin: [0.0, 0.0],
                reserved1: [0.0, 0.0],
            };
            update_cbuffer(
                &self.bundle.context,
                &self.bundle.cb_uniforms,
                bytes_of(&uniforms),
            )?;

            let premul_clear = [
                clear_rgba[0] * clear_rgba[3],
                clear_rgba[1] * clear_rgba[3],
                clear_rgba[2] * clear_rgba[3],
                clear_rgba[3],
            ];
            let viewport = D3D11_VIEWPORT {
                top_left_x: 0.0,
                top_left_y: 0.0,
                width: size.width as f32,
                height: size.height as f32,
                min_depth: 0.0,
                max_depth: 1.0,
            };

            let plan0 = self.prepared.layer_plans[0];
            let surface_rect = PxRect::from_surface(size);

            if full_clear || scissor_rects.is_empty() {
                let ctx = &self.bundle.context;
                ctx_om_set_render_targets(ctx, rtv.as_ptr(), core::ptr::null_mut());
                ctx_rs_set_viewports(ctx, &viewport);
                ctx_clear_rtv(ctx, rtv.as_ptr(), &premul_clear);
                ctx_rs_set_state(ctx, self.bundle.states.rasterizer_solid.as_ptr());

                self.encode_batches(
                    rtv,
                    target_srv,
                    surface_rect,
                    size.width,
                    size.height,
                    plan0.batch_start,
                    plan0.batch_count,
                    None,
                )?;
            } else {
                for &scissor in scissor_rects {
                    if scissor.is_empty() {
                        continue;
                    }
                    // Clear only the damaged scissor rectangle using `fill_fragment` with blending off.
                    let fill = BlurUniforms::solid_fill(premul_clear);
                    update_cbuffer(&self.bundle.context, &self.bundle.cb_blur, bytes_of(&fill))?;
                    self.update_special_constants(0, 0)?;

                    let ctx = &self.bundle.context;
                    ctx_om_set_render_targets(ctx, rtv.as_ptr(), core::ptr::null_mut());
                    ctx_rs_set_viewports(ctx, &viewport);
                    ctx_rs_set_state(ctx, self.bundle.states.rasterizer_scissor.as_ptr());
                    ctx_rs_set_scissor(ctx, &scissor);
                    ctx_om_set_blend_state(ctx, self.bundle.states.blend_none.as_ptr());
                    ctx_ia_set_input_layout(ctx, core::ptr::null_mut());
                    ctx_ia_set_topology(ctx, d3d::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
                    ctx_vs_set_shader(ctx, self.bundle.pipelines.fullscreen_vs.as_ptr());
                    ctx_ps_set_shader(ctx, self.bundle.pipelines.fill_ps.as_ptr());
                    ctx_draw(ctx, 4, 0);

                    self.encode_batches(
                        rtv,
                        target_srv,
                        surface_rect,
                        size.width,
                        size.height,
                        plan0.batch_start,
                        plan0.batch_count,
                        Some(scissor),
                    )?;
                }
            }

            // Unbind SRVs and RTV that might alias targets on subsequent passes.
            let nulls = [core::ptr::null_mut::<c_void>(); 4];
            ctx_ps_set_srvs(&self.bundle.context, srv_slot::BOUND_TEXTURE, &nulls);
            ctx_om_set_render_targets(
                &self.bundle.context,
                core::ptr::null_mut(),
                core::ptr::null_mut(),
            );
            Ok(())
        })();

        self.release_all_pooled_targets();
        result
    }
}

impl Renderer for D3D11Renderer {
    fn max_texture_size(&self) -> u32 {
        d3d::D3D11_REQ_TEXTURE2D_U_OR_V_DIMENSION
    }

    fn supports_mipmaps(&self) -> bool {
        true
    }

    fn resize(&mut self, size: SurfaceSize) -> Result<(), PlatformError> {
        let clamped = SurfaceSize {
            width: size.width.max(1),
            height: size.height.max(1),
        };
        if clamped == self.size && self.swap_chain.is_some() {
            return Ok(());
        }
        self.size = clamped;
        self.damage.reset_for_resize(clamped);

        let Some(mut old_sc) = self.swap_chain.take() else {
            return Ok(());
        };
        // Release back-buffer views before ResizeBuffers while keeping DirectComposition alive.
        ctx_om_set_render_targets(
            &self.bundle.context,
            core::ptr::null_mut(),
            core::ptr::null_mut(),
        );
        let swap_chain = old_sc.swap_chain.clone();
        let waitable_guard = HandleGuard(old_sc.waitable_handle);
        old_sc.waitable_handle = core::ptr::null_mut();
        let dcomp = old_sc._dcomp.take();
        drop(old_sc);

        let hr = unsafe {
            let f: unsafe extern "system" fn(*mut c_void, u32, u32, u32, u32, u32) -> HRESULT =
                core::mem::transmute(vtable_entry(
                    swap_chain.as_ptr(),
                    vtable_slot::IDXGI_SWAP_CHAIN_RESIZE_BUFFERS,
                ));
            f(
                swap_chain.as_ptr(),
                SWAP_CHAIN_BUFFERS,
                clamped.width,
                clamped.height,
                d3d::DXGI_FORMAT_B8G8R8A8_UNORM,
                d3d::DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT,
            )
        };
        if DeviceRecoveryState::is_device_lost_hr(hr) {
            drop(dcomp);
            drop(swap_chain);
            drop(waitable_guard);
            return self.recover_from_device_loss(hr);
        }
        check_hr("IDXGISwapChain::ResizeBuffers", hr)?;

        let (rtv, srv) = create_back_buffer_views(&self.bundle.device, &swap_chain)?;
        self.swap_chain = Some(SwapChainResources {
            swap_chain,
            waitable_handle: waitable_guard.disarm(),
            back_buffer_rtv: rtv,
            back_buffer_srv: srv,
            _dcomp: dcomp,
        });
        Ok(())
    }

    fn render(&mut self, scene: &SceneData, clear_rgba: [f32; 4]) -> Result<(), PlatformError> {
        let Some(ref sc) = self.swap_chain else {
            return Err(PlatformError::Unsupported(String::from(
                "cannot call render() on an offscreen D3D11Renderer",
            )));
        };

        if !sc.waitable_handle.is_null() {
            unsafe { WaitForSingleObject(sc.waitable_handle, 100) };
        }

        let max_blur_sigma = scene
            .layers
            .iter()
            .filter(|l| (l.flags & LayerComposite::BACKDROP_FLAG) != 0)
            .map(|l| l.backdrop_sigma)
            .fold(0.0f32, f32::max);

        let plan = self
            .damage
            .plan_frame(&scene.damage_rectangles, max_blur_sigma, false);

        let rtv = sc.back_buffer_rtv.clone();
        let srv = sc.back_buffer_srv.clone();
        let swap_chain = sc.swap_chain.clone();
        let size = self.size;

        self.draw_scene_into_target(
            &rtv,
            Some(&srv),
            size,
            scene,
            clear_rgba,
            &plan.render_rects,
            plan.full_frame,
        )?;

        let mut dirty_rects = plan.present_dirty_rects.clone();
        let params = if plan.full_frame || dirty_rects.is_empty() {
            DXGI_PRESENT_PARAMETERS {
                dirty_rects_count: 0,
                p_dirty_rects: core::ptr::null_mut(),
                p_scroll_rect: core::ptr::null_mut(),
                p_scroll_offset: core::ptr::null_mut(),
            }
        } else {
            DXGI_PRESENT_PARAMETERS {
                dirty_rects_count: dirty_rects.len() as u32,
                p_dirty_rects: dirty_rects.as_mut_ptr(),
                p_scroll_rect: core::ptr::null_mut(),
                p_scroll_offset: core::ptr::null_mut(),
            }
        };

        let hr = unsafe {
            let f: unsafe extern "system" fn(
                *mut c_void,
                u32,
                u32,
                *const DXGI_PRESENT_PARAMETERS,
            ) -> HRESULT = core::mem::transmute(vtable_entry(
                swap_chain.as_ptr(),
                vtable_slot::IDXGI_SWAP_CHAIN1_PRESENT1,
            ));
            f(swap_chain.as_ptr(), 1, 0, &params)
        };

        if DeviceRecoveryState::is_device_lost_hr(hr) {
            self.recover_from_device_loss(hr)?;
            return Err(PlatformError::SurfaceLost(format!(
                "D3D11 device recovered from HRESULT 0x{:08X}; redraw required",
                hr as u32
            )));
        }
        check_hr("IDXGISwapChain1::Present1", hr)?;
        self.damage.record_present_result(hr, &plan);
        self.recovery.record_healthy_present();
        Ok(())
    }

    fn render_to_pixels(
        &mut self,
        scene: &SceneData,
        size: SurfaceSize,
        clear_rgba: [f32; 4],
        output_rgba_premultiplied: &mut [u8],
    ) -> Result<(), PlatformError> {
        let width = size.width;
        let height = size.height;
        if width == 0 || height == 0 {
            return Err(PlatformError::InvalidArgument(String::from(
                "render_to_pixels requires non-zero dimensions",
            )));
        }
        let needed = (width as usize)
            .checked_mul(height as usize)
            .and_then(|count| count.checked_mul(4))
            .ok_or_else(|| PlatformError::InvalidArgument(String::from("pixel size overflow")))?;
        if output_rgba_premultiplied.len() < needed {
            return Err(PlatformError::InvalidArgument(format!(
                "output buffer too small: need {needed}, got {}",
                output_rgba_premultiplied.len()
            )));
        }

        let target_desc = D3D11_TEXTURE2D_DESC {
            width,
            height,
            mip_levels: 1,
            array_size: 1,
            format: d3d::DXGI_FORMAT_R8G8B8A8_UNORM,
            sample_desc: DXGI_SAMPLE_DESC {
                count: 1,
                quality: 0,
            },
            usage: d3d::D3D11_USAGE_DEFAULT,
            bind_flags: d3d::D3D11_BIND_RENDER_TARGET | d3d::D3D11_BIND_SHADER_RESOURCE,
            cpu_access_flags: 0,
            misc_flags: 0,
        };
        let target_tex = create_texture2d(&self.bundle.device, &target_desc, None)?;
        let target_rtv = create_rtv(&self.bundle.device, &target_tex, None)?;
        let target_srv = create_srv(&self.bundle.device, &target_tex, None)?;

        self.draw_scene_into_target(
            &target_rtv,
            Some(&target_srv),
            size,
            scene,
            clear_rgba,
            &[],
            true,
        )?;

        let staging_desc = D3D11_TEXTURE2D_DESC {
            usage: d3d::D3D11_USAGE_STAGING,
            bind_flags: 0,
            cpu_access_flags: d3d::D3D11_CPU_ACCESS_READ,
            ..target_desc
        };
        let staging_tex = create_texture2d(&self.bundle.device, &staging_desc, None)?;
        ctx_copy_resource(
            &self.bundle.context,
            staging_tex.as_ptr(),
            target_tex.as_ptr(),
        );

        let mut mapped = D3D11_MAPPED_SUBRESOURCE {
            p_data: core::ptr::null_mut(),
            row_pitch: 0,
            depth_pitch: 0,
        };
        let hr = unsafe {
            let f: unsafe extern "system" fn(
                *mut c_void,
                *mut c_void,
                u32,
                u32,
                u32,
                *mut D3D11_MAPPED_SUBRESOURCE,
            ) -> HRESULT = core::mem::transmute(vtable_entry(
                self.bundle.context.as_ptr(),
                vtable_slot::ID3D11_CTX_MAP,
            ));
            f(
                self.bundle.context.as_ptr(),
                staging_tex.as_ptr(),
                0,
                d3d::D3D11_MAP_READ,
                0,
                &mut mapped,
            )
        };
        check_hr("ID3D11DeviceContext::Map(staging readback)", hr)?;

        let row_bytes = (width as usize) * 4;
        for row in 0..(height as usize) {
            let source =
                unsafe { (mapped.p_data as *const u8).add(row * (mapped.row_pitch as usize)) };
            let destination =
                &mut output_rgba_premultiplied[row * row_bytes..(row + 1) * row_bytes];
            unsafe { core::ptr::copy_nonoverlapping(source, destination.as_mut_ptr(), row_bytes) };
        }
        unsafe {
            let f: unsafe extern "system" fn(*mut c_void, *mut c_void, u32) = core::mem::transmute(
                vtable_entry(self.bundle.context.as_ptr(), vtable_slot::ID3D11_CTX_UNMAP),
            );
            f(self.bundle.context.as_ptr(), staging_tex.as_ptr(), 0);
        }
        Ok(())
    }

    fn create_texture(
        &mut self,
        size: SurfaceSize,
        format: TextureFormat,
        mipmapped: bool,
    ) -> Result<TextureId, PlatformError> {
        if size.width == 0 || size.height == 0 {
            return Err(PlatformError::InvalidArgument(String::from(
                "create_texture requires non-zero dimensions",
            )));
        }
        let entry = create_texture_entry(&self.bundle.device, size, format, mipmapped)?;
        let id = self.next_texture_id;
        self.next_texture_id = self.next_texture_id.wrapping_add(1).max(1);
        self.textures.insert(id, entry);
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
        let entry = self.textures.get(&texture.0).ok_or_else(|| {
            PlatformError::InvalidArgument(format!("unknown texture id {}", texture.0))
        })?;
        if width == 0 || height == 0 {
            return Ok(());
        }
        let Some(right) = x.checked_add(width) else {
            return Err(PlatformError::InvalidArgument(String::from(
                "update_texture x + width overflow",
            )));
        };
        let Some(bottom) = y.checked_add(height) else {
            return Err(PlatformError::InvalidArgument(String::from(
                "update_texture y + height overflow",
            )));
        };
        if right > entry.size.width || bottom > entry.size.height {
            return Err(PlatformError::InvalidArgument(format!(
                "update_texture rect ({x},{y} {width}x{height}) exceeds texture bounds ({}x{})",
                entry.size.width, entry.size.height
            )));
        }
        let bpp: usize = match entry.format {
            TextureFormat::Alpha8 => 1,
            TextureFormat::Rgba8 | TextureFormat::Rgba8Premultiplied => 4,
        };
        let row_pitch = (width as usize)
            .checked_mul(bpp)
            .ok_or_else(|| PlatformError::InvalidArgument(String::from("row pitch overflow")))?;
        let required_bytes = row_pitch
            .checked_mul(height as usize)
            .ok_or_else(|| PlatformError::InvalidArgument(String::from("buffer size overflow")))?;
        if pixels.len() < required_bytes {
            return Err(PlatformError::InvalidArgument(String::from(
                "update_texture pixel buffer too small",
            )));
        }

        let premul_buf;
        let upload_slice: &[u8] = if entry.format == TextureFormat::Rgba8 {
            premul_buf = premultiply_rgba8(&pixels[..required_bytes]);
            &premul_buf
        } else {
            &pixels[..required_bytes]
        };

        let dst_box = D3D11_BOX {
            left: x,
            top: y,
            front: 0,
            right,
            bottom,
            back: 1,
        };
        unsafe {
            let f: unsafe extern "system" fn(
                *mut c_void,
                *mut c_void,
                u32,
                *const D3D11_BOX,
                *const c_void,
                u32,
                u32,
            ) = core::mem::transmute(vtable_entry(
                self.bundle.context.as_ptr(),
                vtable_slot::ID3D11_CTX_UPDATE_SUBRESOURCE,
            ));
            f(
                self.bundle.context.as_ptr(),
                entry.texture.as_ptr(),
                0,
                &dst_box,
                upload_slice.as_ptr() as *const c_void,
                row_pitch as u32,
                0,
            );
            if entry.mipmapped {
                let gm: unsafe extern "system" fn(*mut c_void, *mut c_void) =
                    core::mem::transmute(vtable_entry(
                        self.bundle.context.as_ptr(),
                        vtable_slot::ID3D11_CTX_GENERATE_MIPS,
                    ));
                gm(self.bundle.context.as_ptr(), entry.srv.as_ptr());
            }
        }
        Ok(())
    }

    fn destroy_texture(&mut self, texture: TextureId) -> Result<(), PlatformError> {
        self.textures.remove(&texture.0);
        Ok(())
    }
}

// ---- Device, swap chain, DirectComposition, shader, and state creation helpers ----

fn create_device_bundle_with_fallback(
    recovery: &mut DeviceRecoveryState,
) -> Result<DeviceBundle, PlatformError> {
    match create_device_bundle(recovery.driver()) {
        Ok(b) => Ok(b),
        Err(hw_err) if recovery.driver() == DriverKind::Hardware => {
            if let RecoveryAction::RecreateDevice { driver, .. } = recovery.fallback_to_warp() {
                create_device_bundle(driver)
            } else {
                Err(hw_err)
            }
        }
        Err(err) => Err(err),
    }
}

fn create_device_bundle(driver: DriverKind) -> Result<DeviceBundle, PlatformError> {
    let driver_type = match driver {
        DriverKind::Hardware => d3d::D3D_DRIVER_TYPE_HARDWARE,
        DriverKind::WarpSoftware => d3d::D3D_DRIVER_TYPE_WARP,
    };
    let levels = [d3d::D3D_FEATURE_LEVEL_11_1, d3d::D3D_FEATURE_LEVEL_11_0];
    let mut raw_dev: *mut c_void = core::ptr::null_mut();
    let mut raw_ctx: *mut c_void = core::ptr::null_mut();
    let mut out_level: u32 = 0;
    let hr = unsafe {
        D3D11CreateDevice(
            core::ptr::null_mut(),
            driver_type,
            core::ptr::null_mut(),
            d3d::D3D11_CREATE_DEVICE_SINGLETHREADED | d3d::D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            levels.as_ptr(),
            levels.len() as u32,
            d3d::D3D11_SDK_VERSION,
            &mut raw_dev,
            &mut out_level,
            &mut raw_ctx,
        )
    };
    check_hr("D3D11CreateDevice", hr)?;
    let device = unsafe { ComPtr::from_raw(raw_dev) }.ok_or_else(|| {
        PlatformError::InitializationFailed(String::from("D3D11CreateDevice returned null device"))
    })?;
    let context = unsafe { ComPtr::from_raw(raw_ctx) }.ok_or_else(|| {
        PlatformError::InitializationFailed(String::from("D3D11CreateDevice returned null context"))
    })?;

    let dxgi_dev: ComPtr = device.query_interface(&iid::IDXGIDEVICE)?;
    let mut raw_adapter: *mut c_void = core::ptr::null_mut();
    let hr = unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT =
            core::mem::transmute(vtable_entry(
                dxgi_dev.as_ptr(),
                vtable_slot::IDXGI_DEVICE_GET_ADAPTER,
            ));
        f(dxgi_dev.as_ptr(), &mut raw_adapter)
    };
    check_hr("IDXGIDevice::GetAdapter", hr)?;
    let adapter: ComPtr = unsafe { ComPtr::from_raw(raw_adapter) }.ok_or_else(|| {
        PlatformError::InitializationFailed(String::from("IDXGIAdapter was null"))
    })?;

    let mut raw_factory: *mut c_void = core::ptr::null_mut();
    let hr = unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT =
            core::mem::transmute(vtable_entry(
                adapter.as_ptr(),
                vtable_slot::IDXGI_OBJECT_GET_PARENT,
            ));
        f(adapter.as_ptr(), &iid::IDXGIFACTORY2, &mut raw_factory)
    };
    check_hr("IDXGIAdapter::GetParent(IDXGIFactory2)", hr)?;
    let factory = unsafe { ComPtr::from_raw(raw_factory) }.ok_or_else(|| {
        PlatformError::InitializationFailed(String::from("IDXGIFactory2 was null"))
    })?;

    let pipelines = compile_all_pipelines(&device)?;
    let states = create_fixed_states(&device)?;
    let cb_uniforms = create_cbuffer(
        &device,
        align_cbuffer_size(core::mem::size_of::<Uniforms>()),
    )?;
    let cb_composite = create_cbuffer(
        &device,
        align_cbuffer_size(core::mem::size_of::<CompositeUniforms>()),
    )?;
    let cb_blur = create_cbuffer(
        &device,
        align_cbuffer_size(core::mem::size_of::<BlurUniforms>()),
    )?;
    let cb_special_constants = create_cbuffer(
        &device,
        align_cbuffer_size(core::mem::size_of::<SpecialConstants>()),
    )?;

    let (dummy_2d_tex, dummy_2d_srv) = create_dummy_2d(&device)?;
    let (dummy_r8_array_tex, dummy_r8_array_srv) =
        create_dummy_2d_array(&device, d3d::DXGI_FORMAT_R8_UNORM, 1)?;
    let (dummy_rgba_array_tex, dummy_rgba_array_srv) =
        create_dummy_2d_array(&device, d3d::DXGI_FORMAT_R8G8B8A8_UNORM, 4)?;

    Ok(DeviceBundle {
        device,
        context,
        factory,
        pipelines,
        states,
        cb_uniforms,
        cb_composite,
        cb_blur,
        cb_special_constants,
        buf_clips: DynamicRawBuffer::default(),
        buf_quads: DynamicRawBuffer::default(),
        buf_shadows: DynamicRawBuffer::default(),
        buf_underlines: DynamicRawBuffer::default(),
        buf_mono_sprites: DynamicRawBuffer::default(),
        buf_poly_sprites: DynamicRawBuffer::default(),
        buf_composites: DynamicRawBuffer::default(),
        buf_paths: DynamicRawBuffer::default(),
        buf_path_verts: None,
        buf_path_verts_cap: 0,
        _dummy_2d_tex: dummy_2d_tex,
        dummy_2d_srv,
        _dummy_r8_array_tex: dummy_r8_array_tex,
        dummy_r8_array_srv,
        _dummy_rgba_array_tex: dummy_rgba_array_tex,
        dummy_rgba_array_srv,
        pool_targets: Vec::new(),
        layer_target_indices: Vec::new(),
        path_targets: None,
    })
}

fn create_dummy_2d(device: &ComPtr) -> Result<(ComPtr, ComPtr), PlatformError> {
    let zero_px = [0u8; 4];
    let init = D3D11_SUBRESOURCE_DATA {
        p_sys_mem: zero_px.as_ptr() as *const c_void,
        sys_mem_pitch: 4,
        sys_mem_slice_pitch: 0,
    };
    let desc = D3D11_TEXTURE2D_DESC {
        width: 1,
        height: 1,
        mip_levels: 1,
        array_size: 1,
        format: d3d::DXGI_FORMAT_R8G8B8A8_UNORM,
        sample_desc: DXGI_SAMPLE_DESC {
            count: 1,
            quality: 0,
        },
        usage: d3d::D3D11_USAGE_IMMUTABLE,
        bind_flags: d3d::D3D11_BIND_SHADER_RESOURCE,
        cpu_access_flags: 0,
        misc_flags: 0,
    };
    let tex = create_texture2d(device, &desc, Some(&init))?;
    let srv = create_srv(device, &tex, None)?;
    Ok((tex, srv))
}

fn create_dummy_2d_array(
    device: &ComPtr,
    format: u32,
    bpp: u32,
) -> Result<(ComPtr, ComPtr), PlatformError> {
    let zero_px = [0u8; 4];
    let init = [
        D3D11_SUBRESOURCE_DATA {
            p_sys_mem: zero_px.as_ptr() as *const c_void,
            sys_mem_pitch: bpp,
            sys_mem_slice_pitch: bpp,
        },
        D3D11_SUBRESOURCE_DATA {
            p_sys_mem: zero_px.as_ptr() as *const c_void,
            sys_mem_pitch: bpp,
            sys_mem_slice_pitch: bpp,
        },
    ];
    let desc = D3D11_TEXTURE2D_DESC {
        width: 1,
        height: 1,
        mip_levels: 1,
        array_size: 2,
        format,
        sample_desc: DXGI_SAMPLE_DESC {
            count: 1,
            quality: 0,
        },
        usage: d3d::D3D11_USAGE_IMMUTABLE,
        bind_flags: d3d::D3D11_BIND_SHADER_RESOURCE,
        cpu_access_flags: 0,
        misc_flags: 0,
    };
    let mut raw: *mut c_void = core::ptr::null_mut();
    let hr = unsafe {
        let f: unsafe extern "system" fn(
            *mut c_void,
            *const D3D11_TEXTURE2D_DESC,
            *const D3D11_SUBRESOURCE_DATA,
            *mut *mut c_void,
        ) -> HRESULT = core::mem::transmute(vtable_entry(
            device.as_ptr(),
            vtable_slot::ID3D11_DEVICE_CREATE_TEXTURE2D,
        ));
        f(device.as_ptr(), &desc, init.as_ptr(), &mut raw)
    };
    check_hr("CreateTexture2D(dummy 2D array)", hr)?;
    let tex = unsafe { ComPtr::from_raw(raw) }
        .ok_or_else(|| PlatformError::Backend(String::from("null dummy array texture")))?;
    let srv_desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
        format,
        view_dimension: d3d::D3D11_SRV_DIMENSION_TEXTURE2DARRAY,
        union0: 0,
        union1: 1,
        union2: 0,
        union3: 2,
    };
    let srv = create_srv(device, &tex, Some(&srv_desc))?;
    Ok((tex, srv))
}

fn bind_swap_chain_direct_composition(
    device: &ComPtr,
    hwnd: HWND,
    swap_chain: &ComPtr,
) -> Result<DirectCompositionBinding, PlatformError> {
    let lib = DynamicLibrary::load("dcomp.dll").ok_or_else(|| {
        PlatformError::Unsupported(String::from(
            "dcomp.dll unavailable for premultiplied DirectComposition swap chain",
        ))
    })?;
    let create_dev_sym = lib.get_symbol(c"DCompositionCreateDevice").ok_or_else(|| {
        PlatformError::Unsupported(String::from(
            "DCompositionCreateDevice symbol missing in dcomp.dll",
        ))
    })?;
    let create_dev: DCompositionCreateDeviceFn = unsafe { core::mem::transmute(create_dev_sym) };

    let dxgi_dev: ComPtr = device.query_interface(&iid::IDXGIDEVICE)?;
    let mut raw_dcomp_dev: *mut c_void = core::ptr::null_mut();
    let hr = unsafe {
        create_dev(
            dxgi_dev.as_ptr(),
            &iid::IDCOMPOSITIONDEVICE,
            &mut raw_dcomp_dev,
        )
    };
    check_hr("DCompositionCreateDevice", hr)?;
    let dcomp_dev = unsafe { ComPtr::from_raw(raw_dcomp_dev) }.ok_or_else(|| {
        PlatformError::InitializationFailed(String::from("IDCompositionDevice was null"))
    })?;

    let mut raw_target: *mut c_void = core::ptr::null_mut();
    let hr = unsafe {
        let f: unsafe extern "system" fn(*mut c_void, HWND, BOOL, *mut *mut c_void) -> HRESULT =
            core::mem::transmute(vtable_entry(
                dcomp_dev.as_ptr(),
                vtable_slot::IDCOMP_DEVICE_CREATE_TARGET_FOR_HWND,
            ));
        f(dcomp_dev.as_ptr(), hwnd, 1, &mut raw_target)
    };
    check_hr("IDCompositionDevice::CreateTargetForHwnd", hr)?;
    let target = unsafe { ComPtr::from_raw(raw_target) }.ok_or_else(|| {
        PlatformError::InitializationFailed(String::from("IDCompositionTarget was null"))
    })?;

    let mut raw_visual: *mut c_void = core::ptr::null_mut();
    let hr = unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT =
            core::mem::transmute(vtable_entry(
                dcomp_dev.as_ptr(),
                vtable_slot::IDCOMP_DEVICE_CREATE_VISUAL,
            ));
        f(dcomp_dev.as_ptr(), &mut raw_visual)
    };
    check_hr("IDCompositionDevice::CreateVisual", hr)?;
    let visual = unsafe { ComPtr::from_raw(raw_visual) }.ok_or_else(|| {
        PlatformError::InitializationFailed(String::from("IDCompositionVisual was null"))
    })?;

    let hr = unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT =
            core::mem::transmute(vtable_entry(
                visual.as_ptr(),
                vtable_slot::IDCOMP_VISUAL_SET_CONTENT,
            ));
        f(visual.as_ptr(), swap_chain.as_ptr())
    };
    check_hr("IDCompositionVisual::SetContent", hr)?;

    let hr = unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT =
            core::mem::transmute(vtable_entry(
                target.as_ptr(),
                vtable_slot::IDCOMP_TARGET_SET_ROOT,
            ));
        f(target.as_ptr(), visual.as_ptr())
    };
    check_hr("IDCompositionTarget::SetRoot", hr)?;

    let hr = unsafe {
        let f: unsafe extern "system" fn(*mut c_void) -> HRESULT = core::mem::transmute(
            vtable_entry(dcomp_dev.as_ptr(), vtable_slot::IDCOMP_DEVICE_COMMIT),
        );
        f(dcomp_dev.as_ptr())
    };
    check_hr("IDCompositionDevice::Commit", hr)?;

    Ok(DirectCompositionBinding {
        _visual: visual,
        _target: target,
        _device: dcomp_dev,
        _lib: lib,
    })
}

fn create_swap_chain_for_hwnd(
    device: &ComPtr,
    factory: &ComPtr,
    hwnd: HWND,
    size: SurfaceSize,
    alpha_premultiplied: bool,
) -> Result<SwapChainResources, PlatformError> {
    let (sc1, dcomp) = if alpha_premultiplied {
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            width: size.width.max(1),
            height: size.height.max(1),
            format: d3d::DXGI_FORMAT_B8G8R8A8_UNORM,
            stereo: 0,
            sample_desc: DXGI_SAMPLE_DESC {
                count: 1,
                quality: 0,
            },
            buffer_usage: d3d::DXGI_USAGE_RENDER_TARGET_OUTPUT | d3d::DXGI_USAGE_SHADER_INPUT,
            buffer_count: SWAP_CHAIN_BUFFERS,
            scaling: d3d::DXGI_SCALING_STRETCH,
            swap_effect: d3d::DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            alpha_mode: d3d::DXGI_ALPHA_MODE_PREMULTIPLIED,
            flags: d3d::DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT,
        };
        let mut raw_sc: *mut c_void = core::ptr::null_mut();
        let hr = unsafe {
            let f: unsafe extern "system" fn(
                *mut c_void,
                *mut c_void,
                *const DXGI_SWAP_CHAIN_DESC1,
                *mut c_void,
                *mut *mut c_void,
            ) -> HRESULT = core::mem::transmute(vtable_entry(
                factory.as_ptr(),
                vtable_slot::IDXGI_FACTORY2_CREATE_SWAP_CHAIN_FOR_COMPOSITION,
            ));
            f(
                factory.as_ptr(),
                device.as_ptr(),
                &desc,
                core::ptr::null_mut(),
                &mut raw_sc,
            )
        };
        check_hr("IDXGIFactory2::CreateSwapChainForComposition", hr)?;
        let sc1: ComPtr = unsafe { ComPtr::from_raw(raw_sc) }
            .ok_or_else(|| PlatformError::SurfaceLost(String::from("IDXGISwapChain1 was null")))?;
        let dcomp = bind_swap_chain_direct_composition(device, hwnd, &sc1)?;
        (sc1, Some(dcomp))
    } else {
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            width: size.width.max(1),
            height: size.height.max(1),
            format: d3d::DXGI_FORMAT_B8G8R8A8_UNORM,
            stereo: 0,
            sample_desc: DXGI_SAMPLE_DESC {
                count: 1,
                quality: 0,
            },
            buffer_usage: d3d::DXGI_USAGE_RENDER_TARGET_OUTPUT | d3d::DXGI_USAGE_SHADER_INPUT,
            buffer_count: SWAP_CHAIN_BUFFERS,
            scaling: d3d::DXGI_SCALING_NONE,
            swap_effect: d3d::DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            alpha_mode: d3d::DXGI_ALPHA_MODE_IGNORE,
            flags: d3d::DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT,
        };
        let mut raw_sc: *mut c_void = core::ptr::null_mut();
        let hr = unsafe {
            let f: unsafe extern "system" fn(
                *mut c_void,
                *mut c_void,
                HWND,
                *const DXGI_SWAP_CHAIN_DESC1,
                *const c_void,
                *mut c_void,
                *mut *mut c_void,
            ) -> HRESULT = core::mem::transmute(vtable_entry(
                factory.as_ptr(),
                vtable_slot::IDXGI_FACTORY2_CREATE_SWAP_CHAIN_FOR_HWND,
            ));
            f(
                factory.as_ptr(),
                device.as_ptr(),
                hwnd,
                &desc,
                core::ptr::null(),
                core::ptr::null_mut(),
                &mut raw_sc,
            )
        };
        check_hr("IDXGIFactory2::CreateSwapChainForHwnd", hr)?;
        let sc1: ComPtr = unsafe { ComPtr::from_raw(raw_sc) }
            .ok_or_else(|| PlatformError::SurfaceLost(String::from("IDXGISwapChain1 was null")))?;

        unsafe {
            let f: unsafe extern "system" fn(*mut c_void, HWND, u32) -> HRESULT =
                core::mem::transmute(vtable_entry(
                    factory.as_ptr(),
                    vtable_slot::IDXGI_FACTORY_MAKE_WINDOW_ASSOCIATION,
                ));
            let _ = f(
                factory.as_ptr(),
                hwnd,
                d3d::DXGI_MWA_NO_WINDOW_CHANGES | d3d::DXGI_MWA_NO_ALT_ENTER,
            );
        }
        (sc1, None)
    };

    let swap_chain = sc1.query_interface(&iid::IDXGISWAPCHAIN2)?;
    let waitable_guard = HandleGuard(unsafe {
        let set_lat: unsafe extern "system" fn(*mut c_void, u32) -> HRESULT =
            core::mem::transmute(vtable_entry(
                swap_chain.as_ptr(),
                vtable_slot::IDXGI_SWAP_CHAIN2_SET_MAXIMUM_FRAME_LATENCY,
            ));
        let _ = set_lat(swap_chain.as_ptr(), 1);
        let get_wait: unsafe extern "system" fn(*mut c_void) -> HANDLE =
            core::mem::transmute(vtable_entry(
                swap_chain.as_ptr(),
                vtable_slot::IDXGI_SWAP_CHAIN2_GET_FRAME_LATENCY_WAITABLE_OBJECT,
            ));
        get_wait(swap_chain.as_ptr())
    });
    let (back_buffer_rtv, back_buffer_srv) = create_back_buffer_views(device, &swap_chain)?;

    Ok(SwapChainResources {
        swap_chain,
        waitable_handle: waitable_guard.disarm(),
        back_buffer_rtv,
        back_buffer_srv,
        _dcomp: dcomp,
    })
}

fn create_back_buffer_views(
    device: &ComPtr,
    swap_chain: &ComPtr,
) -> Result<(ComPtr, ComPtr), PlatformError> {
    let mut raw_tex: *mut c_void = core::ptr::null_mut();
    let hr = unsafe {
        let f: unsafe extern "system" fn(
            *mut c_void,
            u32,
            *const GUID,
            *mut *mut c_void,
        ) -> HRESULT = core::mem::transmute(vtable_entry(
            swap_chain.as_ptr(),
            vtable_slot::IDXGI_SWAP_CHAIN_GET_BUFFER,
        ));
        f(swap_chain.as_ptr(), 0, &iid::ID3D11TEXTURE2D, &mut raw_tex)
    };
    check_hr("IDXGISwapChain::GetBuffer(0)", hr)?;
    let tex = unsafe { ComPtr::from_raw(raw_tex) }
        .ok_or_else(|| PlatformError::SurfaceLost(String::from("back buffer texture was null")))?;
    let rtv = create_rtv(device, &tex, None)?;
    let srv = create_srv(device, &tex, None)?;
    Ok((rtv, srv))
}

fn compile_hlsl_or_dxbc(
    compiler: Option<D3DCompileFn>,
    entry: &str,
    profile: &str,
) -> Result<Vec<u8>, PlatformError> {
    if let Some(dxbc) = precompiled_dxbc(entry) {
        return Ok(dxbc.to_vec());
    }
    let compile_fn = compiler.ok_or_else(|| {
        PlatformError::InitializationFailed(String::from(
            "neither precompiled DXBC nor d3dcompiler_47.dll is available",
        ))
    })?;
    let mut entry_c = entry.as_bytes().to_vec();
    entry_c.push(0);
    let mut profile_c = profile.as_bytes().to_vec();
    profile_c.push(0);

    let mut code_raw: *mut c_void = core::ptr::null_mut();
    let mut err_raw: *mut c_void = core::ptr::null_mut();
    let hr = unsafe {
        compile_fn(
            GENERATED_HLSL.as_ptr() as *const c_void,
            GENERATED_HLSL.len(),
            c"cuju.hlsl".as_ptr(),
            core::ptr::null(),
            core::ptr::null(),
            entry_c.as_ptr() as *const i8,
            profile_c.as_ptr() as *const i8,
            1 << 15, // D3DCOMPILE_OPTIMIZATION_LEVEL3
            0,
            &mut code_raw,
            &mut err_raw,
        )
    };
    let err_blob: Option<ComPtr> = unsafe { ComPtr::from_raw(err_raw) };
    if hr < 0 {
        let diag = err_blob
            .as_ref()
            .map(|b| String::from_utf8_lossy(blob_bytes(b)).into_owned())
            .unwrap_or_default();
        return Err(PlatformError::InitializationFailed(format!(
            "D3DCompile({entry}, {profile}) failed (0x{:08X}): {diag}",
            hr as u32
        )));
    }
    let code_blob: ComPtr = unsafe { ComPtr::from_raw(code_raw) }.ok_or_else(|| {
        PlatformError::InitializationFailed(format!("D3DCompile({entry}) returned null bytecode"))
    })?;
    Ok(blob_bytes(&code_blob).to_vec())
}

fn blob_bytes(blob: &ComPtr) -> &[u8] {
    unsafe {
        let ptr_fn: unsafe extern "system" fn(*mut c_void) -> *const u8 = core::mem::transmute(
            vtable_entry(blob.as_ptr(), vtable_slot::ID3D_BLOB_GET_BUFFER_POINTER),
        );
        let len_fn: unsafe extern "system" fn(*mut c_void) -> usize = core::mem::transmute(
            vtable_entry(blob.as_ptr(), vtable_slot::ID3D_BLOB_GET_BUFFER_SIZE),
        );
        let ptr = ptr_fn(blob.as_ptr());
        let len = len_fn(blob.as_ptr());
        if ptr.is_null() || len == 0 {
            &[]
        } else {
            core::slice::from_raw_parts(ptr, len)
        }
    }
}

fn create_vs(device: &ComPtr, bytecode: &[u8]) -> Result<ComPtr, PlatformError> {
    let mut raw: *mut c_void = core::ptr::null_mut();
    let hr = unsafe {
        let f: unsafe extern "system" fn(
            *mut c_void,
            *const c_void,
            usize,
            *mut c_void,
            *mut *mut c_void,
        ) -> HRESULT = core::mem::transmute(vtable_entry(
            device.as_ptr(),
            vtable_slot::ID3D11_DEVICE_CREATE_VERTEX_SHADER,
        ));
        f(
            device.as_ptr(),
            bytecode.as_ptr() as *const c_void,
            bytecode.len(),
            core::ptr::null_mut(),
            &mut raw,
        )
    };
    check_hr("ID3D11Device::CreateVertexShader", hr)?;
    unsafe { ComPtr::from_raw(raw) }
        .ok_or_else(|| PlatformError::Backend(String::from("CreateVertexShader returned null")))
}

fn create_ps(device: &ComPtr, bytecode: &[u8]) -> Result<ComPtr, PlatformError> {
    let mut raw: *mut c_void = core::ptr::null_mut();
    let hr = unsafe {
        let f: unsafe extern "system" fn(
            *mut c_void,
            *const c_void,
            usize,
            *mut c_void,
            *mut *mut c_void,
        ) -> HRESULT = core::mem::transmute(vtable_entry(
            device.as_ptr(),
            vtable_slot::ID3D11_DEVICE_CREATE_PIXEL_SHADER,
        ));
        f(
            device.as_ptr(),
            bytecode.as_ptr() as *const c_void,
            bytecode.len(),
            core::ptr::null_mut(),
            &mut raw,
        )
    };
    check_hr("ID3D11Device::CreatePixelShader", hr)?;
    unsafe { ComPtr::from_raw(raw) }
        .ok_or_else(|| PlatformError::Backend(String::from("CreatePixelShader returned null")))
}

fn compile_all_pipelines(device: &ComPtr) -> Result<ShaderPipelines, PlatformError> {
    let _compiler_dll = DynamicLibrary::load("d3dcompiler_47.dll");
    let compile_fn = _compiler_dll
        .as_ref()
        .and_then(|lib| lib.get_symbol(c"D3DCompile"))
        .map(|p| unsafe { core::mem::transmute::<*mut c_void, D3DCompileFn>(p) });

    let vs = |name| -> Result<(Vec<u8>, ComPtr), PlatformError> {
        let bytes = compile_hlsl_or_dxbc(compile_fn, name, "vs_5_0")?;
        let shader = create_vs(device, &bytes)?;
        Ok((bytes, shader))
    };
    let ps = |name| -> Result<ComPtr, PlatformError> {
        let bytes = compile_hlsl_or_dxbc(compile_fn, name, "ps_5_0")?;
        create_ps(device, &bytes)
    };

    let (path_cov_bytes, path_coverage_vs) = vs("path_coverage_vertex")?;
    let elem = D3D11_INPUT_ELEMENT_DESC {
        semantic_name: c"LOC".as_ptr(),
        semantic_index: 0,
        format: d3d::DXGI_FORMAT_R32G32_FLOAT,
        input_slot: 0,
        aligned_byte_offset: 0,
        input_slot_class: d3d::D3D11_INPUT_PER_VERTEX_DATA,
        instance_data_step_rate: 0,
    };
    let mut raw_layout: *mut c_void = core::ptr::null_mut();
    let hr = unsafe {
        let f: unsafe extern "system" fn(
            *mut c_void,
            *const D3D11_INPUT_ELEMENT_DESC,
            u32,
            *const c_void,
            usize,
            *mut *mut c_void,
        ) -> HRESULT = core::mem::transmute(vtable_entry(
            device.as_ptr(),
            vtable_slot::ID3D11_DEVICE_CREATE_INPUT_LAYOUT,
        ));
        f(
            device.as_ptr(),
            &elem,
            1,
            path_cov_bytes.as_ptr() as *const c_void,
            path_cov_bytes.len(),
            &mut raw_layout,
        )
    };
    check_hr("ID3D11Device::CreateInputLayout(LOC0)", hr)?;
    let path_input_layout = unsafe { ComPtr::from_raw(raw_layout) }
        .ok_or_else(|| PlatformError::Backend(String::from("CreateInputLayout returned null")))?;

    Ok(ShaderPipelines {
        quad_vs: vs("quad_vertex")?.1,
        quad_ps: ps("quad_fragment")?,
        mono_vs: vs("mono_sprite_vertex")?.1,
        mono_ps: ps("mono_sprite_fragment")?,
        shadow_vs: vs("shadow_vertex")?.1,
        shadow_ps: ps("shadow_fragment")?,
        underline_vs: vs("underline_vertex")?.1,
        underline_ps: ps("underline_fragment")?,
        poly_vs: vs("poly_sprite_vertex")?.1,
        poly_ps: ps("poly_sprite_fragment")?,
        composite_vs: vs("composite_vertex")?.1,
        composite_ps: ps("composite_fragment")?,
        path_coverage_vs,
        path_stencil_ps: ps("path_stencil_fragment")?,
        path_cover_vs: vs("path_cover_vertex")?.1,
        path_cover_ps: ps("path_cover_fragment")?,
        path_vs: vs("path_vertex")?.1,
        path_ps: ps("path_fragment")?,
        fullscreen_vs: vs("fullscreen_vertex")?.1,
        blur_ps: ps("blur_fragment")?,
        fill_ps: ps("fill_fragment")?,
        downsample_ps: ps("downsample_fragment")?,
        path_input_layout,
    })
}

fn create_fixed_states(device: &ComPtr) -> Result<FixedStates, PlatformError> {
    let mut premul_desc = D3D11_BLEND_DESC::default();
    premul_desc.render_target[0] = D3D11_RENDER_TARGET_BLEND_DESC {
        blend_enable: 1,
        src_blend: d3d::D3D11_BLEND_ONE,
        dest_blend: d3d::D3D11_BLEND_INV_SRC_ALPHA,
        blend_op: d3d::D3D11_BLEND_OP_ADD,
        src_blend_alpha: d3d::D3D11_BLEND_ONE,
        dest_blend_alpha: d3d::D3D11_BLEND_INV_SRC_ALPHA,
        blend_op_alpha: d3d::D3D11_BLEND_OP_ADD,
        render_target_write_mask: d3d::D3D11_COLOR_WRITE_ENABLE_ALL,
    };
    let mut none_desc = D3D11_BLEND_DESC::default();
    none_desc.render_target[0] = D3D11_RENDER_TARGET_BLEND_DESC {
        blend_enable: 0,
        render_target_write_mask: d3d::D3D11_COLOR_WRITE_ENABLE_ALL,
        ..D3D11_RENDER_TARGET_BLEND_DESC::default()
    };
    let stencil_only_desc = D3D11_BLEND_DESC::default();

    let rs_solid = D3D11_RASTERIZER_DESC {
        fill_mode: d3d::D3D11_FILL_SOLID,
        cull_mode: d3d::D3D11_CULL_NONE,
        depth_clip_enable: 1,
        ..D3D11_RASTERIZER_DESC::default()
    };
    let rs_scissor = D3D11_RASTERIZER_DESC {
        scissor_enable: 1,
        ..rs_solid
    };
    let rs_msaa = D3D11_RASTERIZER_DESC {
        scissor_enable: 1,
        multisample_enable: 1,
        ..rs_solid
    };

    let ds_nonzero = D3D11_DEPTH_STENCIL_DESC {
        depth_enable: 0,
        depth_write_mask: d3d::D3D11_DEPTH_WRITE_MASK_ZERO,
        depth_func: d3d::D3D11_COMPARISON_ALWAYS,
        stencil_enable: 1,
        stencil_read_mask: 0xFF,
        stencil_write_mask: 0xFF,
        front_face: D3D11_DEPTH_STENCILOP_DESC {
            stencil_fail_op: d3d::D3D11_STENCIL_OP_KEEP,
            stencil_depth_fail_op: d3d::D3D11_STENCIL_OP_KEEP,
            stencil_pass_op: d3d::D3D11_STENCIL_OP_INCR,
            stencil_func: d3d::D3D11_COMPARISON_ALWAYS,
        },
        back_face: D3D11_DEPTH_STENCILOP_DESC {
            stencil_fail_op: d3d::D3D11_STENCIL_OP_KEEP,
            stencil_depth_fail_op: d3d::D3D11_STENCIL_OP_KEEP,
            stencil_pass_op: d3d::D3D11_STENCIL_OP_DECR,
            stencil_func: d3d::D3D11_COMPARISON_ALWAYS,
        },
    };
    let ds_evenodd = D3D11_DEPTH_STENCIL_DESC {
        front_face: D3D11_DEPTH_STENCILOP_DESC {
            stencil_fail_op: d3d::D3D11_STENCIL_OP_KEEP,
            stencil_depth_fail_op: d3d::D3D11_STENCIL_OP_KEEP,
            stencil_pass_op: d3d::D3D11_STENCIL_OP_INVERT,
            stencil_func: d3d::D3D11_COMPARISON_ALWAYS,
        },
        back_face: D3D11_DEPTH_STENCILOP_DESC {
            stencil_fail_op: d3d::D3D11_STENCIL_OP_KEEP,
            stencil_depth_fail_op: d3d::D3D11_STENCIL_OP_KEEP,
            stencil_pass_op: d3d::D3D11_STENCIL_OP_INVERT,
            stencil_func: d3d::D3D11_COMPARISON_ALWAYS,
        },
        ..ds_nonzero
    };
    let ds_cover = D3D11_DEPTH_STENCIL_DESC {
        depth_enable: 0,
        depth_write_mask: d3d::D3D11_DEPTH_WRITE_MASK_ZERO,
        depth_func: d3d::D3D11_COMPARISON_ALWAYS,
        stencil_enable: 1,
        stencil_read_mask: 0xFF,
        stencil_write_mask: 0xFF,
        front_face: D3D11_DEPTH_STENCILOP_DESC {
            stencil_fail_op: d3d::D3D11_STENCIL_OP_KEEP,
            stencil_depth_fail_op: d3d::D3D11_STENCIL_OP_KEEP,
            stencil_pass_op: d3d::D3D11_STENCIL_OP_ZERO,
            stencil_func: d3d::D3D11_COMPARISON_NOT_EQUAL,
        },
        back_face: D3D11_DEPTH_STENCILOP_DESC {
            stencil_fail_op: d3d::D3D11_STENCIL_OP_KEEP,
            stencil_depth_fail_op: d3d::D3D11_STENCIL_OP_KEEP,
            stencil_pass_op: d3d::D3D11_STENCIL_OP_ZERO,
            stencil_func: d3d::D3D11_COMPARISON_NOT_EQUAL,
        },
    };

    let sampler_desc = D3D11_SAMPLER_DESC {
        filter: d3d::D3D11_FILTER_MIN_MAG_MIP_LINEAR,
        address_u: d3d::D3D11_TEXTURE_ADDRESS_CLAMP,
        address_v: d3d::D3D11_TEXTURE_ADDRESS_CLAMP,
        address_w: d3d::D3D11_TEXTURE_ADDRESS_CLAMP,
        mip_lod_bias: 0.0,
        max_anisotropy: 1,
        comparison_func: d3d::D3D11_COMPARISON_NEVER,
        border_color: [0.0; 4],
        min_lod: 0.0,
        max_lod: f32::MAX,
    };

    Ok(FixedStates {
        blend_premul: create_blend_state(device, &premul_desc)?,
        blend_none: create_blend_state(device, &none_desc)?,
        blend_stencil_only: create_blend_state(device, &stencil_only_desc)?,
        rasterizer_solid: create_rasterizer_state(device, &rs_solid)?,
        rasterizer_scissor: create_rasterizer_state(device, &rs_scissor)?,
        rasterizer_msaa: create_rasterizer_state(device, &rs_msaa)?,
        ds_path_nonzero: create_depth_stencil_state(device, &ds_nonzero)?,
        ds_path_evenodd: create_depth_stencil_state(device, &ds_evenodd)?,
        ds_path_cover: create_depth_stencil_state(device, &ds_cover)?,
        linear_sampler: create_sampler_state(device, &sampler_desc)?,
    })
}

fn create_blend_state(device: &ComPtr, desc: &D3D11_BLEND_DESC) -> Result<ComPtr, PlatformError> {
    let mut raw: *mut c_void = core::ptr::null_mut();
    let hr = unsafe {
        let f: unsafe extern "system" fn(
            *mut c_void,
            *const D3D11_BLEND_DESC,
            *mut *mut c_void,
        ) -> HRESULT = core::mem::transmute(vtable_entry(
            device.as_ptr(),
            vtable_slot::ID3D11_DEVICE_CREATE_BLEND_STATE,
        ));
        f(device.as_ptr(), desc, &mut raw)
    };
    check_hr("CreateBlendState", hr)?;
    unsafe { ComPtr::from_raw(raw) }
        .ok_or_else(|| PlatformError::Backend(String::from("null blend state")))
}

fn create_rasterizer_state(
    device: &ComPtr,
    desc: &D3D11_RASTERIZER_DESC,
) -> Result<ComPtr, PlatformError> {
    let mut raw: *mut c_void = core::ptr::null_mut();
    let hr = unsafe {
        let f: unsafe extern "system" fn(
            *mut c_void,
            *const D3D11_RASTERIZER_DESC,
            *mut *mut c_void,
        ) -> HRESULT = core::mem::transmute(vtable_entry(
            device.as_ptr(),
            vtable_slot::ID3D11_DEVICE_CREATE_RASTERIZER_STATE,
        ));
        f(device.as_ptr(), desc, &mut raw)
    };
    check_hr("CreateRasterizerState", hr)?;
    unsafe { ComPtr::from_raw(raw) }
        .ok_or_else(|| PlatformError::Backend(String::from("null rasterizer state")))
}

fn create_depth_stencil_state(
    device: &ComPtr,
    desc: &D3D11_DEPTH_STENCIL_DESC,
) -> Result<ComPtr, PlatformError> {
    let mut raw: *mut c_void = core::ptr::null_mut();
    let hr = unsafe {
        let f: unsafe extern "system" fn(
            *mut c_void,
            *const D3D11_DEPTH_STENCIL_DESC,
            *mut *mut c_void,
        ) -> HRESULT = core::mem::transmute(vtable_entry(
            device.as_ptr(),
            vtable_slot::ID3D11_DEVICE_CREATE_DEPTH_STENCIL_STATE,
        ));
        f(device.as_ptr(), desc, &mut raw)
    };
    check_hr("CreateDepthStencilState", hr)?;
    unsafe { ComPtr::from_raw(raw) }
        .ok_or_else(|| PlatformError::Backend(String::from("null depth stencil state")))
}

fn create_sampler_state(
    device: &ComPtr,
    desc: &D3D11_SAMPLER_DESC,
) -> Result<ComPtr, PlatformError> {
    let mut raw: *mut c_void = core::ptr::null_mut();
    let hr = unsafe {
        let f: unsafe extern "system" fn(
            *mut c_void,
            *const D3D11_SAMPLER_DESC,
            *mut *mut c_void,
        ) -> HRESULT = core::mem::transmute(vtable_entry(
            device.as_ptr(),
            vtable_slot::ID3D11_DEVICE_CREATE_SAMPLER_STATE,
        ));
        f(device.as_ptr(), desc, &mut raw)
    };
    check_hr("CreateSamplerState", hr)?;
    unsafe { ComPtr::from_raw(raw) }
        .ok_or_else(|| PlatformError::Backend(String::from("null sampler state")))
}

fn create_buffer(device: &ComPtr, desc: &D3D11_BUFFER_DESC) -> Result<ComPtr, PlatformError> {
    let mut raw: *mut c_void = core::ptr::null_mut();
    let hr = unsafe {
        let f: unsafe extern "system" fn(
            *mut c_void,
            *const D3D11_BUFFER_DESC,
            *const D3D11_SUBRESOURCE_DATA,
            *mut *mut c_void,
        ) -> HRESULT = core::mem::transmute(vtable_entry(
            device.as_ptr(),
            vtable_slot::ID3D11_DEVICE_CREATE_BUFFER,
        ));
        f(device.as_ptr(), desc, core::ptr::null(), &mut raw)
    };
    check_hr("CreateBuffer", hr)?;
    unsafe { ComPtr::from_raw(raw) }
        .ok_or_else(|| PlatformError::Backend(String::from("null buffer")))
}

fn create_cbuffer(device: &ComPtr, byte_width: usize) -> Result<ComPtr, PlatformError> {
    let desc = D3D11_BUFFER_DESC {
        byte_width: byte_width as u32,
        usage: d3d::D3D11_USAGE_DYNAMIC,
        bind_flags: d3d::D3D11_BIND_CONSTANT_BUFFER,
        cpu_access_flags: d3d::D3D11_CPU_ACCESS_WRITE,
        misc_flags: 0,
        structure_byte_stride: 0,
    };
    create_buffer(device, &desc)
}

fn create_texture2d(
    device: &ComPtr,
    desc: &D3D11_TEXTURE2D_DESC,
    init: Option<&D3D11_SUBRESOURCE_DATA>,
) -> Result<ComPtr, PlatformError> {
    let mut raw: *mut c_void = core::ptr::null_mut();
    let hr = unsafe {
        let f: unsafe extern "system" fn(
            *mut c_void,
            *const D3D11_TEXTURE2D_DESC,
            *const D3D11_SUBRESOURCE_DATA,
            *mut *mut c_void,
        ) -> HRESULT = core::mem::transmute(vtable_entry(
            device.as_ptr(),
            vtable_slot::ID3D11_DEVICE_CREATE_TEXTURE2D,
        ));
        f(
            device.as_ptr(),
            desc,
            init.map_or(core::ptr::null(), |d| d as *const _),
            &mut raw,
        )
    };
    check_hr("CreateTexture2D", hr)?;
    unsafe { ComPtr::from_raw(raw) }
        .ok_or_else(|| PlatformError::Backend(String::from("null texture2d")))
}

fn create_rtv(
    device: &ComPtr,
    resource: &ComPtr,
    desc: Option<&D3D11_RENDER_TARGET_VIEW_DESC>,
) -> Result<ComPtr, PlatformError> {
    let mut raw: *mut c_void = core::ptr::null_mut();
    let hr = unsafe {
        let f: unsafe extern "system" fn(
            *mut c_void,
            *mut c_void,
            *const D3D11_RENDER_TARGET_VIEW_DESC,
            *mut *mut c_void,
        ) -> HRESULT = core::mem::transmute(vtable_entry(
            device.as_ptr(),
            vtable_slot::ID3D11_DEVICE_CREATE_RENDER_TARGET_VIEW,
        ));
        f(
            device.as_ptr(),
            resource.as_ptr(),
            desc.map_or(core::ptr::null(), |d| d as *const _),
            &mut raw,
        )
    };
    check_hr("CreateRenderTargetView", hr)?;
    unsafe { ComPtr::from_raw(raw) }.ok_or_else(|| PlatformError::Backend(String::from("null RTV")))
}

fn create_dsv(
    device: &ComPtr,
    resource: &ComPtr,
    desc: Option<&D3D11_DEPTH_STENCIL_VIEW_DESC>,
) -> Result<ComPtr, PlatformError> {
    let mut raw: *mut c_void = core::ptr::null_mut();
    let hr = unsafe {
        let f: unsafe extern "system" fn(
            *mut c_void,
            *mut c_void,
            *const D3D11_DEPTH_STENCIL_VIEW_DESC,
            *mut *mut c_void,
        ) -> HRESULT = core::mem::transmute(vtable_entry(
            device.as_ptr(),
            vtable_slot::ID3D11_DEVICE_CREATE_DEPTH_STENCIL_VIEW,
        ));
        f(
            device.as_ptr(),
            resource.as_ptr(),
            desc.map_or(core::ptr::null(), |d| d as *const _),
            &mut raw,
        )
    };
    check_hr("CreateDepthStencilView", hr)?;
    unsafe { ComPtr::from_raw(raw) }.ok_or_else(|| PlatformError::Backend(String::from("null DSV")))
}

fn create_srv(
    device: &ComPtr,
    resource: &ComPtr,
    desc: Option<&D3D11_SHADER_RESOURCE_VIEW_DESC>,
) -> Result<ComPtr, PlatformError> {
    let mut raw: *mut c_void = core::ptr::null_mut();
    let hr = unsafe {
        let f: unsafe extern "system" fn(
            *mut c_void,
            *mut c_void,
            *const D3D11_SHADER_RESOURCE_VIEW_DESC,
            *mut *mut c_void,
        ) -> HRESULT = core::mem::transmute(vtable_entry(
            device.as_ptr(),
            vtable_slot::ID3D11_DEVICE_CREATE_SHADER_RESOURCE_VIEW,
        ));
        f(
            device.as_ptr(),
            resource.as_ptr(),
            desc.map_or(core::ptr::null(), |d| d as *const _),
            &mut raw,
        )
    };
    check_hr("CreateShaderResourceView", hr)?;
    unsafe { ComPtr::from_raw(raw) }.ok_or_else(|| PlatformError::Backend(String::from("null SRV")))
}

fn create_texture_entry(
    device: &ComPtr,
    size: SurfaceSize,
    format: TextureFormat,
    mipmapped: bool,
) -> Result<TextureEntry, PlatformError> {
    let dxgi_format = match format {
        TextureFormat::Alpha8 => d3d::DXGI_FORMAT_R8_UNORM,
        TextureFormat::Rgba8 | TextureFormat::Rgba8Premultiplied => d3d::DXGI_FORMAT_R8G8B8A8_UNORM,
    };
    let desc = D3D11_TEXTURE2D_DESC {
        width: size.width.max(1),
        height: size.height.max(1),
        mip_levels: if mipmapped { 0 } else { 1 },
        array_size: 1,
        format: dxgi_format,
        sample_desc: DXGI_SAMPLE_DESC {
            count: 1,
            quality: 0,
        },
        usage: d3d::D3D11_USAGE_DEFAULT,
        bind_flags: if mipmapped {
            d3d::D3D11_BIND_SHADER_RESOURCE | d3d::D3D11_BIND_RENDER_TARGET
        } else {
            d3d::D3D11_BIND_SHADER_RESOURCE
        },
        cpu_access_flags: 0,
        misc_flags: if mipmapped {
            d3d::D3D11_RESOURCE_MISC_GENERATE_MIPS
        } else {
            0
        },
    };
    let texture = create_texture2d(device, &desc, None)?;
    let srv = create_srv(device, &texture, None)?;
    Ok(TextureEntry {
        size,
        format,
        mipmapped,
        texture,
        srv,
    })
}

fn upload_raw_slice<T: Pod>(
    device: &ComPtr,
    context: &ComPtr,
    slot: &mut DynamicRawBuffer,
    items: &[T],
) -> Result<(), PlatformError> {
    let bytes = cast_slice::<T, u8>(items);
    let required = bytes.len().max(64).next_multiple_of(16);
    if slot.byte_capacity < required || slot.buffer.is_none() {
        let cap = required.next_power_of_two().max(256);
        let desc = D3D11_BUFFER_DESC {
            byte_width: cap as u32,
            usage: d3d::D3D11_USAGE_DYNAMIC,
            bind_flags: d3d::D3D11_BIND_SHADER_RESOURCE,
            cpu_access_flags: d3d::D3D11_CPU_ACCESS_WRITE,
            misc_flags: d3d::D3D11_RESOURCE_MISC_BUFFER_ALLOW_RAW_VIEWS,
            structure_byte_stride: 0,
        };
        let buf = create_buffer(device, &desc)?;
        let srv_desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
            format: d3d::DXGI_FORMAT_R32_TYPELESS,
            view_dimension: d3d::D3D11_SRV_DIMENSION_BUFFEREX,
            union0: 0,
            union1: (cap / 4) as u32,
            union2: d3d::D3D11_BUFFEREX_SRV_FLAG_RAW,
            union3: 0,
        };
        let srv = create_srv(device, &buf, Some(&srv_desc))?;
        slot.buffer = Some(buf);
        slot.srv = Some(srv);
        slot.byte_capacity = cap;
    }
    if !bytes.is_empty()
        && let Some(ref buf) = slot.buffer
    {
        update_cbuffer(context, buf, bytes)?;
    }
    Ok(())
}

fn upload_path_vertices(
    bundle: &mut DeviceBundle,
    verts: &[[f32; 2]],
) -> Result<(), PlatformError> {
    let bytes = cast_slice::<[f32; 2], u8>(verts);
    let required = bytes.len().max(64);
    if bundle.buf_path_verts_cap < required || bundle.buf_path_verts.is_none() {
        let cap = required.next_power_of_two().max(256);
        let desc = D3D11_BUFFER_DESC {
            byte_width: cap as u32,
            usage: d3d::D3D11_USAGE_DYNAMIC,
            bind_flags: d3d::D3D11_BIND_VERTEX_BUFFER,
            cpu_access_flags: d3d::D3D11_CPU_ACCESS_WRITE,
            misc_flags: 0,
            structure_byte_stride: 0,
        };
        bundle.buf_path_verts = Some(create_buffer(&bundle.device, &desc)?);
        bundle.buf_path_verts_cap = cap;
    }
    if let Some(ref buf) = bundle.buf_path_verts {
        update_cbuffer(&bundle.context, buf, bytes)?;
    }
    Ok(())
}

fn update_cbuffer(context: &ComPtr, buffer: &ComPtr, data: &[u8]) -> Result<(), PlatformError> {
    let mut mapped = D3D11_MAPPED_SUBRESOURCE {
        p_data: core::ptr::null_mut(),
        row_pitch: 0,
        depth_pitch: 0,
    };
    let hr = unsafe {
        let f: unsafe extern "system" fn(
            *mut c_void,
            *mut c_void,
            u32,
            u32,
            u32,
            *mut D3D11_MAPPED_SUBRESOURCE,
        ) -> HRESULT =
            core::mem::transmute(vtable_entry(context.as_ptr(), vtable_slot::ID3D11_CTX_MAP));
        f(
            context.as_ptr(),
            buffer.as_ptr(),
            0,
            d3d::D3D11_MAP_WRITE_DISCARD,
            0,
            &mut mapped,
        )
    };
    check_hr("ID3D11DeviceContext::Map(WRITE_DISCARD)", hr)?;
    unsafe {
        core::ptr::copy_nonoverlapping(data.as_ptr(), mapped.p_data as *mut u8, data.len());
        let unmap: unsafe extern "system" fn(*mut c_void, *mut c_void, u32) = core::mem::transmute(
            vtable_entry(context.as_ptr(), vtable_slot::ID3D11_CTX_UNMAP),
        );
        unmap(context.as_ptr(), buffer.as_ptr(), 0);
    }
    Ok(())
}

// ---- Thin ID3D11DeviceContext vtable wrappers ----

fn ctx_om_set_render_targets(ctx: &ComPtr, rtv: *mut c_void, dsv: *mut c_void) {
    let rtvs = [rtv];
    let count = u32::from(!rtv.is_null());
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, u32, *const *mut c_void, *mut c_void) =
            core::mem::transmute(vtable_entry(
                ctx.as_ptr(),
                vtable_slot::ID3D11_CTX_OM_SET_RENDER_TARGETS,
            ));
        f(ctx.as_ptr(), count, rtvs.as_ptr(), dsv);
    }
}

fn ctx_clear_rtv(ctx: &ComPtr, rtv: *mut c_void, rgba: &[f32; 4]) {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *mut c_void, *const f32) =
            core::mem::transmute(vtable_entry(
                ctx.as_ptr(),
                vtable_slot::ID3D11_CTX_CLEAR_RENDER_TARGET_VIEW,
            ));
        f(ctx.as_ptr(), rtv, rgba.as_ptr());
    }
}

fn ctx_clear_dsv_stencil(ctx: &ComPtr, dsv: *mut c_void, stencil: u8) {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *mut c_void, u32, f32, u8) =
            core::mem::transmute(vtable_entry(
                ctx.as_ptr(),
                vtable_slot::ID3D11_CTX_CLEAR_DEPTH_STENCIL_VIEW,
            ));
        f(ctx.as_ptr(), dsv, d3d::D3D11_CLEAR_STENCIL, 0.0, stencil);
    }
}

fn ctx_resolve_subresource(
    ctx: &ComPtr,
    dst: *mut c_void,
    dst_subresource: u32,
    src: *mut c_void,
    src_subresource: u32,
    format: u32,
) {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *mut c_void, u32, *mut c_void, u32, u32) =
            core::mem::transmute(vtable_entry(
                ctx.as_ptr(),
                vtable_slot::ID3D11_CTX_RESOLVE_SUBRESOURCE,
            ));
        f(
            ctx.as_ptr(),
            dst,
            dst_subresource,
            src,
            src_subresource,
            format,
        );
    }
}

fn ctx_rs_set_viewports(ctx: &ComPtr, vp: &D3D11_VIEWPORT) {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, u32, *const D3D11_VIEWPORT) =
            core::mem::transmute(vtable_entry(
                ctx.as_ptr(),
                vtable_slot::ID3D11_CTX_RS_SET_VIEWPORTS,
            ));
        f(ctx.as_ptr(), 1, vp);
    }
}

fn ctx_rs_set_state(ctx: &ComPtr, state: *mut c_void) {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *mut c_void) = core::mem::transmute(
            vtable_entry(ctx.as_ptr(), vtable_slot::ID3D11_CTX_RS_SET_STATE),
        );
        f(ctx.as_ptr(), state);
    }
}

fn ctx_rs_set_scissor(ctx: &ComPtr, rect: &RECT) {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, u32, *const RECT) = core::mem::transmute(
            vtable_entry(ctx.as_ptr(), vtable_slot::ID3D11_CTX_RS_SET_SCISSOR_RECTS),
        );
        f(ctx.as_ptr(), 1, rect);
    }
}

fn ctx_om_set_blend_state(ctx: &ComPtr, state: *mut c_void) {
    let factor = [0.0f32; 4];
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *mut c_void, *const f32, u32) =
            core::mem::transmute(vtable_entry(
                ctx.as_ptr(),
                vtable_slot::ID3D11_CTX_OM_SET_BLEND_STATE,
            ));
        f(ctx.as_ptr(), state, factor.as_ptr(), 0xFFFF_FFFF);
    }
}

fn ctx_ia_set_topology(ctx: &ComPtr, topology: u32) {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, u32) = core::mem::transmute(vtable_entry(
            ctx.as_ptr(),
            vtable_slot::ID3D11_CTX_IA_SET_PRIMITIVE_TOPOLOGY,
        ));
        f(ctx.as_ptr(), topology);
    }
}

fn ctx_ia_set_input_layout(ctx: &ComPtr, layout: *mut c_void) {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *mut c_void) = core::mem::transmute(
            vtable_entry(ctx.as_ptr(), vtable_slot::ID3D11_CTX_IA_SET_INPUT_LAYOUT),
        );
        f(ctx.as_ptr(), layout);
    }
}

fn ctx_ia_set_vertex_buffer(ctx: &ComPtr, buffer: *mut c_void, stride: u32, offset: u32) {
    let buffers = [buffer];
    let strides = [stride];
    let offsets = [offset];
    unsafe {
        let f: unsafe extern "system" fn(
            *mut c_void,
            u32,
            u32,
            *const *mut c_void,
            *const u32,
            *const u32,
        ) = core::mem::transmute(vtable_entry(
            ctx.as_ptr(),
            vtable_slot::ID3D11_CTX_IA_SET_VERTEX_BUFFERS,
        ));
        f(
            ctx.as_ptr(),
            0,
            1,
            buffers.as_ptr(),
            strides.as_ptr(),
            offsets.as_ptr(),
        );
    }
}

fn ctx_om_set_depth_stencil_state(ctx: &ComPtr, state: *mut c_void, stencil_ref: u32) {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *mut c_void, u32) =
            core::mem::transmute(vtable_entry(
                ctx.as_ptr(),
                vtable_slot::ID3D11_CTX_OM_SET_DEPTH_STENCIL_STATE,
            ));
        f(ctx.as_ptr(), state, stencil_ref);
    }
}

fn ctx_vs_set_shader(ctx: &ComPtr, shader: *mut c_void) {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *mut c_void, *const *mut c_void, u32) =
            core::mem::transmute(vtable_entry(
                ctx.as_ptr(),
                vtable_slot::ID3D11_CTX_VS_SET_SHADER,
            ));
        f(ctx.as_ptr(), shader, core::ptr::null(), 0);
    }
}

fn ctx_ps_set_shader(ctx: &ComPtr, shader: *mut c_void) {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *mut c_void, *const *mut c_void, u32) =
            core::mem::transmute(vtable_entry(
                ctx.as_ptr(),
                vtable_slot::ID3D11_CTX_PS_SET_SHADER,
            ));
        f(ctx.as_ptr(), shader, core::ptr::null(), 0);
    }
}

fn ctx_vs_set_cbuffers(ctx: &ComPtr, start_slot: u32, buffers: &[*mut c_void]) {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, u32, u32, *const *mut c_void) =
            core::mem::transmute(vtable_entry(
                ctx.as_ptr(),
                vtable_slot::ID3D11_CTX_VS_SET_CONSTANT_BUFFERS,
            ));
        f(
            ctx.as_ptr(),
            start_slot,
            buffers.len() as u32,
            buffers.as_ptr(),
        );
    }
}

fn ctx_ps_set_cbuffers(ctx: &ComPtr, start_slot: u32, buffers: &[*mut c_void]) {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, u32, u32, *const *mut c_void) =
            core::mem::transmute(vtable_entry(
                ctx.as_ptr(),
                vtable_slot::ID3D11_CTX_PS_SET_CONSTANT_BUFFERS,
            ));
        f(
            ctx.as_ptr(),
            start_slot,
            buffers.len() as u32,
            buffers.as_ptr(),
        );
    }
}

fn ctx_vs_set_srvs(ctx: &ComPtr, start_slot: u32, srvs: &[*mut c_void]) {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, u32, u32, *const *mut c_void) =
            core::mem::transmute(vtable_entry(
                ctx.as_ptr(),
                vtable_slot::ID3D11_CTX_VS_SET_SHADER_RESOURCES,
            ));
        f(ctx.as_ptr(), start_slot, srvs.len() as u32, srvs.as_ptr());
    }
}

fn ctx_ps_set_srvs(ctx: &ComPtr, start_slot: u32, srvs: &[*mut c_void]) {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, u32, u32, *const *mut c_void) =
            core::mem::transmute(vtable_entry(
                ctx.as_ptr(),
                vtable_slot::ID3D11_CTX_PS_SET_SHADER_RESOURCES,
            ));
        f(ctx.as_ptr(), start_slot, srvs.len() as u32, srvs.as_ptr());
    }
}

fn ctx_ps_set_sampler(ctx: &ComPtr, slot: u32, sampler: *mut c_void) {
    let samplers = [sampler];
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, u32, u32, *const *mut c_void) =
            core::mem::transmute(vtable_entry(
                ctx.as_ptr(),
                vtable_slot::ID3D11_CTX_PS_SET_SAMPLERS,
            ));
        f(ctx.as_ptr(), slot, 1, samplers.as_ptr());
    }
}

fn ctx_draw(ctx: &ComPtr, vertex_count: u32, start_vertex: u32) {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, u32, u32) =
            core::mem::transmute(vtable_entry(ctx.as_ptr(), vtable_slot::ID3D11_CTX_DRAW));
        f(ctx.as_ptr(), vertex_count, start_vertex);
    }
}

fn ctx_draw_instanced(
    ctx: &ComPtr,
    vertex_count: u32,
    instance_count: u32,
    start_vertex: u32,
    start_instance: u32,
) {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, u32, u32, u32, u32) = core::mem::transmute(
            vtable_entry(ctx.as_ptr(), vtable_slot::ID3D11_CTX_DRAW_INSTANCED),
        );
        f(
            ctx.as_ptr(),
            vertex_count,
            instance_count,
            start_vertex,
            start_instance,
        );
    }
}

fn ctx_copy_resource(ctx: &ComPtr, dst: *mut c_void, src: *mut c_void) {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void) =
            core::mem::transmute(vtable_entry(
                ctx.as_ptr(),
                vtable_slot::ID3D11_CTX_COPY_RESOURCE,
            ));
        f(ctx.as_ptr(), dst, src);
    }
}

fn ctx_clear_state_and_flush(ctx: &ComPtr) {
    unsafe {
        let cs: unsafe extern "system" fn(*mut c_void) = core::mem::transmute(vtable_entry(
            ctx.as_ptr(),
            vtable_slot::ID3D11_CTX_CLEAR_STATE,
        ));
        let fl: unsafe extern "system" fn(*mut c_void) =
            core::mem::transmute(vtable_entry(ctx.as_ptr(), vtable_slot::ID3D11_CTX_FLUSH));
        cs(ctx.as_ptr());
        fl(ctx.as_ptr());
    }
}
