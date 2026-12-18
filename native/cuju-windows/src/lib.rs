//! Pure-Rust native Windows platform shell, Direct3D 11 renderer, DirectWrite typography,
//! WIC raster + `resvg` SVG imaging, and AccessKit accessibility tree bridge for Cuju.
//!
//! Zero `winit`, zero `wgpu`, zero X11/XCB, zero `tokio`, and zero runtime `naga` (`naga` is
//! used exclusively in `[build-dependencies]` to lower `shaders/wgsl/cuju.wgsl` + `storage.wgsl`
//! to HLSL Shader Model 5.0 at build time).
//!
//! **Accessibility status**: `Win32AccessibilityBridge` maintains the full validated
//! `accesskit::TreeUpdate` model (`latest_tree_update()`) and translates incoming
//! `accesskit::ActionRequest`s back to `InputEvent::A11yAction`, while `UiaRootProvider` is
//! currently a minimal COM `IRawElementProviderSimple` root scaffold/placeholder (full live UIA
//! fragment-tree exposure / `accesskit_windows` wiring is pending Windows real-device integration).

pub mod abi;
pub mod damage;
pub mod hit_test;
pub mod input;
pub mod material;
pub mod shaders;

#[cfg(target_os = "windows")]
pub mod accessibility;
#[cfg(target_os = "windows")]
pub mod com;
#[cfg(target_os = "windows")]
pub mod d3d11;
#[cfg(target_os = "windows")]
pub mod imaging;
#[cfg(target_os = "windows")]
pub mod platform;
#[cfg(target_os = "windows")]
pub mod text;
#[cfg(target_os = "windows")]
pub mod window;

pub use abi::{
    ACCENT_POLICY, APPBARDATA, CANDIDATEFORM, COMPOSITIONFORM, D2D1_POINT_2F, D3D11_BLEND_DESC,
    D3D11_BUFFER_DESC, D3D11_DEPTH_STENCIL_VIEW_DESC, D3D11_TEXTURE2D_DESC, DWRITE_COLOR_F,
    DWRITE_COLOR_GLYPH_RUN1, DXGI_PRESENT_PARAMETERS, DXGI_SWAP_CHAIN_DESC1, GUID, MARGINS, MSG,
    POINT, RECT, SIZE, WNDCLASSEXW, Win32Variant, Win32VariantPayload,
};
pub use damage::{
    DeviceRecoveryState, DriverKind, FULL_FRAME_FALLBACK_RATIO, MAX_DIRTY_RECTS,
    OCCLUSION_POLL_INTERVAL_MS, PresentDamagePlan, RecoveryAction, SwapChainDamageTracker,
};
pub use hit_test::{
    AutoHideTaskbarEdge, FrameMetrics, HitTestFrame, compute_custom_nccalcsize,
    edge_flags_to_sc_size, frame_hit_to_ht, ht, ht_to_frame_hit, is_caption_button_ht, resize_edge,
};
pub use input::{
    DEFAULT_PIXELS_PER_NOTCH, DoubleClickMetrics, ImeCompositionState, MultiClickTracker,
    Utf16SurrogateDecoder, WHEEL_DELTA, Win32KeyLParam, Win32ModifierSnapshot, cuju_vk,
    cursor_shape_to_idc, idc, point_from_lparam, pointer_button_from_flags, pointer_id_from_wparam,
    translate_key_message, translate_win32_vk, utf16_offset_to_utf8_byte_index,
    wheel_delta_from_wparam, wheel_delta_to_scroll_px, win_vk,
};
pub use material::{
    BackdropMechanism, DwmBackdropPlan, PopupAcrylicParams, WIN11_21H2_BUILD, WIN11_22H2_BUILD,
    dwm_attr, dwm_backdrop, wca, win10_accent_policy,
};
pub use shaders::{
    BLUR_DEGENERACY_THRESHOLD, BlurUniforms, CompositeUniforms, DrawBatch, GENERATED_HLSL,
    LayerPlan, MAX_BLUR_TAPS, MAXIMUM_BLUR_RADIUS, MAXIMUM_LAYERS, MAXIMUM_PATH_LAYERS,
    MINIMUM_PATH_TEXTURE_WIDTH, PATH_FILL_RULE_EVEN_ODD, PATH_FILL_RULE_NONZERO,
    PATH_VERTEX_SEMANTIC, PathCoverageDraw, PreparedScene, PrimitiveKind, PxRect,
    SHADER_ENTRY_POINTS, ShaderEntryPoint, ShaderStage, SpecialConstants, TARGET_GRANULARITY,
    Uniforms, align_cbuffer_size, cbv_slot, gpu_struct_size, precompiled_dxbc, premultiply_rgba8,
    round_up_granularity, sampler_slot, srv_slot,
};

#[cfg(target_os = "windows")]
pub use accessibility::Win32AccessibilityBridge;
#[cfg(target_os = "windows")]
pub use d3d11::D3D11Renderer;
#[cfg(target_os = "windows")]
pub use imaging::WicImageDecoder;
#[cfg(target_os = "windows")]
pub use platform::{Win32Clipboard, WindowsPlatform, WindowsWaker};
#[cfg(target_os = "windows")]
pub use text::DirectWriteTextSystem;
#[cfg(target_os = "windows")]
pub use window::{Win32Popup, Win32Window};

/// Platform ABI version marker confirming `cuju-platform` linkage.
pub const WINDOWS_BACKEND_VERSION: u32 = cuju_platform::PLATFORM_ABI_VERSION;

#[cfg(test)]
mod tests {
    use core::mem::{align_of, offset_of, size_of};

    use cuju_platform::{
        ClipRect, CursorShape, DamageRect, FrameHit, GpuPathFill, KeyModifiers, LayerComposite,
        MaterialSupport, MonoSprite, PathFill, PathVertex, PointerButton, PolySprite, Quad,
        SceneData, Shadow, SurfaceSize, TitleBarStyle, Underline, WindowEvent, WindowMaterial,
    };

    use super::*;
    use crate::abi::{hresult, iid, vtable_slot, wm};

    // ---- 1. Build-time WGSL -> HLSL pipeline & 11 GPU struct layout verification ----

    #[test]
    fn generated_hlsl_contains_all_entry_points_and_clean_sm50_registers() {
        assert!(
            GENERATED_HLSL.len() > 20_000,
            "generated HLSL should contain full shader suite, got {} bytes",
            GENERATED_HLSL.len()
        );
        assert_eq!(SHADER_ENTRY_POINTS.len(), 26);

        for ep in SHADER_ENTRY_POINTS {
            let needle = format!("{}(", ep.name);
            assert!(
                GENERATED_HLSL.contains(&needle),
                "generated HLSL missing entry point `{}`",
                ep.name
            );
            assert_eq!(ep.profile, ep.stage.profile_sm50());
        }

        // Verify deterministic SM 5.0 register bindings match shaders.rs constants.
        let expected_bindings = [
            format!("cbuffer uniforms : register(b{})", cbv_slot::UNIFORMS),
            format!("cbuffer layer : register(b{})", cbv_slot::LAYER_COMPOSITE),
            format!("cbuffer blur : register(b{})", cbv_slot::BLUR),
            format!(
                "cbuffer __naga_special_constants : register(b{})",
                cbv_slot::SPECIAL_CONSTANTS
            ),
            format!("ByteAddressBuffer quads : register(t{})", srv_slot::QUADS),
            format!(
                "ByteAddressBuffer sprites : register(t{})",
                srv_slot::MONO_SPRITES
            ),
            format!("ByteAddressBuffer clips : register(t{})", srv_slot::CLIPS),
            format!(
                "ByteAddressBuffer shadows : register(t{})",
                srv_slot::SHADOWS
            ),
            format!(
                "ByteAddressBuffer underlines : register(t{})",
                srv_slot::UNDERLINES
            ),
            format!(
                "ByteAddressBuffer poly_sprites : register(t{})",
                srv_slot::POLY_SPRITES
            ),
            format!(
                "ByteAddressBuffer composites : register(t{})",
                srv_slot::COMPOSITES
            ),
            format!("ByteAddressBuffer paths : register(t{})", srv_slot::PATHS),
            format!(
                "Texture2D<float4> bound_texture : register(t{})",
                srv_slot::BOUND_TEXTURE
            ),
            format!(
                "Texture2DArray<float4> path_coverage : register(t{})",
                srv_slot::PATH_COVERAGE
            ),
            format!(
                "Texture2DArray<float4> path_pictures : register(t{})",
                srv_slot::PATH_PICTURES
            ),
            format!(
                "Texture2D<float4> backdrop : register(t{})",
                srv_slot::BACKDROP
            ),
            format!(
                "SamplerState linear_sampler : register(s{})",
                sampler_slot::LINEAR
            ),
        ];
        for binding in expected_bindings {
            assert!(
                GENERATED_HLSL.contains(&binding),
                "generated HLSL missing expected register binding `{binding}`"
            );
        }

        // Must be strictly SM 5.0 clean (zero D3D12 sampler heaps, SM 5.1 ConstantBuffer<>, or register spaces).
        assert!(!GENERATED_HLSL.contains("nagaSamplerHeap"));
        assert!(!GENERATED_HLSL.contains("nagaComparisonSamplerHeap"));
        assert!(!GENERATED_HLSL.contains("SamplerIndexArray"));
        assert!(!GENERATED_HLSL.contains("ConstantBuffer<"));
        assert!(!GENERATED_HLSL.contains(", space"));

        // Verify Naga injects `_NagaConstants.first_instance` offset for SV_InstanceID across all
        // 7 instanced vertex shader pipelines used by `D3D11Renderer` (quad, mono_sprite, shadow,
        // underline, poly_sprite, composite, path) plus the shared WGSL quad variant entry points.
        assert_eq!(cbv_slot::SPECIAL_CONSTANTS, 3);
        assert_eq!(size_of::<SpecialConstants>(), 16);
        let first_instance_uses = GENERATED_HLSL
            .matches("_NagaConstants.first_instance")
            .count();
        assert!(
            first_instance_uses >= 17,
            "expected >= 17 `_NagaConstants.first_instance` uses across instanced VS entry points (including the 7 D3D11Renderer pipelines), got {first_instance_uses}"
        );

        // Verify path_coverage_vertex uses LOC0 input semantic.
        assert!(GENERATED_HLSL.contains("path_coverage_vertex(float2 position : LOC0)"));
        assert_eq!(PATH_VERTEX_SEMANTIC, "LOC");
    }

    #[test]
    fn prepared_scene_sorts_batches_by_order_rank_and_plans_64px_offscreen_layers_and_paths() {
        let mut scene = SceneData::default();
        // Deliberately unsorted orders and mixed kinds on layer 0 + nested layer 1.
        scene.quads.push(Quad {
            order: 30,
            layer: 0,
            bounds: [0.0, 0.0, 50.0, 50.0],
            ..Quad::default()
        });
        scene.quads.push(Quad {
            order: 10,
            layer: 0,
            bounds: [10.0, 10.0, 40.0, 40.0],
            ..Quad::default()
        });
        scene.shadows.push(Shadow {
            order: 10, // same order as Quad(10): Shadow rank(0) must draw BEFORE Quad rank(1)
            layer: 0,
            bounds: [10.0, 10.0, 40.0, 40.0],
            ..Shadow::default()
        });
        scene.monochrome_sprites.push(MonoSprite {
            order: 15,
            layer: 0,
            texture_id: 2,
            bounds: [0.0, 0.0, 16.0, 16.0],
            ..MonoSprite::default()
        });
        scene.monochrome_sprites.push(MonoSprite {
            order: 16,
            layer: 0,
            texture_id: 2, // coalesces with order 15 (same texture_id)
            bounds: [16.0, 0.0, 16.0, 16.0],
            ..MonoSprite::default()
        });
        scene.monochrome_sprites.push(MonoSprite {
            order: 17,
            layer: 0,
            texture_id: 5, // different texture_id splits batch with non-zero first_instance = 2
            bounds: [32.0, 0.0, 16.0, 16.0],
            ..MonoSprite::default()
        });
        // Offscreen layer 1 primitive + composite on layer 0 with BACKDROP_FLAG and non-64px bounds (100x70).
        scene.quads.push(Quad {
            order: 1,
            layer: 1,
            bounds: [20.0, 30.0, 100.0, 70.0],
            ..Quad::default()
        });
        scene.layers.push(LayerComposite {
            order: 20,
            layer: 0,
            source: 1,
            bounds: [20.0, 30.0, 100.0, 70.0],
            content_bounds: [20.0, 30.0, 100.0, 70.0],
            opacity: 1.0,
            backdrop_sigma: 12.0,
            flags: LayerComposite::BACKDROP_FLAG,
            ..LayerComposite::default()
        });
        // Vector path fills: one visible even-odd wire PathFill (56B) -> GpuPathFill (64B).
        scene.path_vertices.extend_from_slice(&[
            PathVertex {
                x: 0.0,
                y: 0.0,
                u: 0.0,
                v: 0.0,
            },
            PathVertex {
                x: 40.0,
                y: 0.0,
                u: 0.0,
                v: 0.0,
            },
            PathVertex {
                x: 20.0,
                y: 40.0,
                u: 0.0,
                v: 0.0,
            },
        ]);
        scene.path_fills.push(PathFill {
            order: 25,
            clip: 0,
            vertex_count: 3,
            layer: 0,
            bounds: [10.0, 10.0, 40.0, 40.0],
            color: [1.0, 0.0, 0.0, 1.0],
            fill_rule: PATH_FILL_RULE_EVEN_ODD,
            vertex_start: 0,
        });

        let mut prepared = PreparedScene::default();
        prepared.prepare(
            &scene,
            SurfaceSize {
                width: 800,
                height: 600,
            },
            16384,
        );

        assert_eq!(prepared.layer_plans.len(), 2);
        assert!(prepared.layer_plans[0].has_backdrop_blur);

        // Offscreen layer 1 bounds (100x70) must round up to 64px granularity (128x128).
        let plan1 = prepared.layer_plans[1];
        assert_eq!(plan1.rect, PxRect::new(20, 30, 100, 70));
        assert_eq!(plan1.pooled_width, 128);
        assert_eq!(plan1.pooled_height, 128);
        assert_eq!(round_up_granularity(1, TARGET_GRANULARITY), 64);
        assert_eq!(round_up_granularity(64, TARGET_GRANULARITY), 64);
        assert_eq!(round_up_granularity(65, TARGET_GRANULARITY), 128);

        // Layer 0 batches must be strictly sorted by (order, kind.rank()).
        let plan0 = prepared.layer_plans[0];
        let b0 = &prepared.batches[plan0.batch_start..plan0.batch_start + plan0.batch_count];
        assert_eq!(
            b0,
            &[
                DrawBatch {
                    kind: PrimitiveKind::Shadow,
                    first_instance: 0,
                    count: 1,
                    texture_id: 0,
                },
                DrawBatch {
                    kind: PrimitiveKind::Quad,
                    first_instance: 0,
                    count: 1,
                    texture_id: 0,
                },
                DrawBatch {
                    kind: PrimitiveKind::MonoSprite,
                    first_instance: 0,
                    count: 2,
                    texture_id: 2,
                },
                DrawBatch {
                    kind: PrimitiveKind::MonoSprite,
                    first_instance: 2,
                    count: 1,
                    texture_id: 5,
                },
                DrawBatch {
                    kind: PrimitiveKind::Layer,
                    first_instance: 0,
                    count: 1,
                    texture_id: 0,
                },
                DrawBatch {
                    kind: PrimitiveKind::Path,
                    first_instance: 0,
                    count: 1,
                    texture_id: 0,
                },
                DrawBatch {
                    kind: PrimitiveKind::Quad,
                    first_instance: 1,
                    count: 1,
                    texture_id: 0,
                },
            ]
        );

        // Layer 1 has 1 Quad batch at index 2 (after the 2 layer-0 quads).
        let b1 = &prepared.batches[plan1.batch_start..plan1.batch_start + plan1.batch_count];
        assert_eq!(
            b1,
            &[DrawBatch {
                kind: PrimitiveKind::Quad,
                first_instance: 2,
                count: 1,
                texture_id: 0,
            }]
        );

        // Path coverage layout must convert 56B wire PathFill -> 64B GpuPathFill and pack
        // 1 even-odd draw plus transformed triangle vertices.
        assert_eq!(prepared.gpu_path_fills.len(), 1);
        assert_eq!(prepared.gpu_path_fills[0].order, 25);
        assert_eq!(prepared.gpu_path_fills[0].piece_count, 3);
        assert_eq!(prepared.gpu_path_fills[0].is_color, 0);
        assert_eq!(prepared.gpu_path_fills[0].coverage_layer, 0);
        assert_eq!(prepared.gpu_path_fills[0].coverage_offset, [-10.0, -10.0]);
        assert_eq!(prepared.path_draws.len(), 1);
        assert!(prepared.path_draws[0].even_odd);
        assert_eq!(prepared.path_draws[0].vertex_count, 3);
        assert_eq!(prepared.path_vertices_xy.len(), 3);
        assert!(prepared.path_texture_width >= 256);
        assert!(prepared.path_texture_height >= 40);
        assert_eq!(prepared.path_texture_layers, 1);
    }

    #[test]
    fn premultiply_rgba8_handles_transparent_opaque_and_rounded_partial_alpha() {
        let straight = [
            200, 100, 50, 0, // fully transparent -> RGB zeroed
            200, 100, 50, 255, // fully opaque -> RGB unchanged
            200, 100, 50, 128, // partial alpha -> ((c * 128 + 127) / 255)
            255, 127, 1,
            1, // rounding check: (255*1+127)/255=1, (127*1+127)/255=0, (1*1+127)/255=0
        ];
        let premul = premultiply_rgba8(&straight);
        assert_eq!(
            premul,
            vec![0, 0, 0, 0, 200, 100, 50, 255, 100, 50, 25, 128, 1, 0, 0, 1,]
        );
    }

    #[test]
    fn all_eleven_gpu_structs_match_exact_byte_sizes_and_cbuffer_alignment() {
        assert_eq!(size_of::<ClipRect>(), 48);
        assert_eq!(size_of::<ClipRect>(), gpu_struct_size::CLIP_RECT);
        assert_eq!(size_of::<Quad>(), 96);
        assert_eq!(size_of::<Quad>(), gpu_struct_size::QUAD);
        assert_eq!(size_of::<Shadow>(), 112);
        assert_eq!(size_of::<Shadow>(), gpu_struct_size::SHADOW);
        assert_eq!(size_of::<Underline>(), 64);
        assert_eq!(size_of::<Underline>(), gpu_struct_size::UNDERLINE);
        assert_eq!(size_of::<MonoSprite>(), 64);
        assert_eq!(size_of::<MonoSprite>(), gpu_struct_size::MONO_SPRITE);
        assert_eq!(size_of::<PolySprite>(), 96);
        assert_eq!(size_of::<PolySprite>(), gpu_struct_size::POLY_SPRITE);
        assert_eq!(size_of::<LayerComposite>(), 80);
        assert_eq!(
            size_of::<LayerComposite>(),
            gpu_struct_size::LAYER_COMPOSITE
        );
        assert_eq!(size_of::<PathFill>(), 56);
        assert_eq!(size_of::<PathFill>(), gpu_struct_size::WIRE_PATH_FILL);
        assert_eq!(size_of::<GpuPathFill>(), 64);
        assert_eq!(size_of::<GpuPathFill>(), gpu_struct_size::GPU_PATH_FILL);
        assert_eq!(size_of::<GpuPathFill>(), gpu_struct_size::PATH_FILL);
        assert_eq!(size_of::<Uniforms>(), 32);
        assert_eq!(size_of::<Uniforms>(), gpu_struct_size::UNIFORMS);
        assert_eq!(size_of::<CompositeUniforms>(), 48);
        assert_eq!(
            size_of::<CompositeUniforms>(),
            gpu_struct_size::COMPOSITE_UNIFORMS
        );
        assert_eq!(size_of::<BlurUniforms>(), 560);
        assert_eq!(size_of::<BlurUniforms>(), gpu_struct_size::BLUR_UNIFORMS);

        // Constant buffers must be exact multiples of 16 bytes for D3D11.
        assert_eq!(size_of::<Uniforms>() % 16, 0);
        assert_eq!(size_of::<CompositeUniforms>() % 16, 0);
        assert_eq!(size_of::<BlurUniforms>() % 16, 0);
        assert_eq!(align_cbuffer_size(0), 16);
        assert_eq!(align_cbuffer_size(1), 16);
        assert_eq!(align_cbuffer_size(16), 16);
        assert_eq!(align_cbuffer_size(17), 32);
        assert_eq!(align_cbuffer_size(48), 48);
        assert_eq!(align_cbuffer_size(560), 560);

        // Verify Gaussian blur tap weights normalize to 1.0 across various sigmas.
        for sigma in [0.0f32, 0.2, 1.0, 4.0, 12.0, 32.0] {
            let (count, taps) = BlurUniforms::gaussian_taps(sigma);
            assert!((1..=MAX_BLUR_TAPS as u32).contains(&count));
            let mut sum = taps[0][1];
            for tap in &taps[1..count as usize] {
                sum += 2.0 * tap[1];
                assert!(tap[0] > 0.0, "pair tap offset must be positive");
            }
            assert!(
                (sum - 1.0).abs() < 1e-4,
                "Gaussian tap weights for sigma={sigma} summed to {sum}, expected 1.0"
            );
        }

        let fill = BlurUniforms::solid_fill([0.2, 0.4, 0.6, 0.8]);
        assert_eq!(fill.tap_count, 1);
        assert_eq!(fill.taps[0], [0.2, 0.4, 0.6, 0.8]);
    }

    // ---- 2. WM_NCHITTEST & Snap Layouts & WM_NCCALCSIZE math ----

    #[test]
    fn frame_hit_and_ht_roundtrip_all_variants() {
        let pairs = [
            (FrameHit::Client, ht::HTCLIENT),
            (FrameHit::Caption, ht::HTCAPTION),
            (FrameHit::Close, ht::HTCLOSE),
            (FrameHit::Maximize, ht::HTMAXBUTTON),
            (FrameHit::Minimize, ht::HTMINBUTTON),
            (FrameHit::ResizeN, ht::HTTOP),
            (FrameHit::ResizeS, ht::HTBOTTOM),
            (FrameHit::ResizeE, ht::HTRIGHT),
            (FrameHit::ResizeW, ht::HTLEFT),
            (FrameHit::ResizeNe, ht::HTTOPRIGHT),
            (FrameHit::ResizeNw, ht::HTTOPLEFT),
            (FrameHit::ResizeSe, ht::HTBOTTOMRIGHT),
            (FrameHit::ResizeSw, ht::HTBOTTOMLEFT),
        ];
        for (fh, code) in pairs {
            assert_eq!(frame_hit_to_ht(fh), code);
            assert_eq!(ht_to_frame_hit(code), Some(fh));
        }
        assert!(is_caption_button_ht(ht::HTMINBUTTON));
        assert!(is_caption_button_ht(ht::HTMAXBUTTON));
        assert!(is_caption_button_ht(ht::HTCLOSE));
        assert!(!is_caption_button_ht(ht::HTCAPTION));
        assert!(!is_caption_button_ht(ht::HTCLIENT));
    }

    #[test]
    fn hit_test_frame_dpi_resize_borders_snap_layouts_and_client_controls() {
        // 150% DPI (144 DPI): border_x = 6 + 6 = 12 px, border_y = 6 + 6 = 12 px
        let metrics = FrameMetrics::for_dpi(144);
        assert_eq!(metrics.border_x(), 12);
        assert_eq!(metrics.border_y(), 12);
        assert!((metrics.scale() - 1.5).abs() < 1e-6);

        let frame = HitTestFrame {
            client_width_px: 1200,
            client_height_px: 900,
            metrics,
            resizable: true,
            maximized: false,
            fullscreen: false,
            custom_title_bar: true,
        };

        // Native DefWindowProc non-client border preserved untouched.
        assert_eq!(
            frame.resolve(ht::HTBOTTOMRIGHT, 1199, 899, |_, _| FrameHit::Client),
            ht::HTBOTTOMRIGHT
        );

        // Top resize border & top corners (y < 12 px).
        assert_eq!(
            frame.resolve(ht::HTCLIENT, 5, 4, |_, _| FrameHit::Caption),
            ht::HTTOPLEFT
        );
        assert_eq!(
            frame.resolve(ht::HTCLIENT, 600, 4, |_, _| FrameHit::Caption),
            ht::HTTOP
        );
        assert_eq!(
            frame.resolve(ht::HTCLIENT, 1195, 4, |_, _| FrameHit::Caption),
            ht::HTTOPRIGHT
        );

        // Windows 11 Snap Layouts: Maximize button returns HTMAXBUTTON cleanly.
        let mut seen_logical = (0.0f32, 0.0f32);
        let max_ht = frame.resolve(ht::HTCLIENT, 1110, 24, |lx, ly| {
            seen_logical = (lx, ly);
            FrameHit::Maximize
        });
        assert_eq!(max_ht, ht::HTMAXBUTTON);
        assert!((seen_logical.0 - 740.0).abs() < 1e-3);
        assert!((seen_logical.1 - 16.0).abs() < 1e-3);

        // Client control inside titlebar (e.g. search box) is NOT swallowed.
        assert_eq!(
            frame.resolve(ht::HTCLIENT, 300, 24, |_, _| FrameHit::Client),
            ht::HTCLIENT
        );

        // Maximized window disables top resize border so top pixel hits caption/buttons directly.
        let max_frame = HitTestFrame {
            maximized: true,
            ..frame
        };
        assert_eq!(
            max_frame.resolve(ht::HTCLIENT, 600, 2, |_, _| FrameHit::Caption),
            ht::HTCAPTION
        );
        assert_eq!(
            max_frame.resolve(ht::HTCLIENT, 600, 2, |_, _| FrameHit::ResizeN),
            ht::HTCLIENT
        );
    }

    #[test]
    fn custom_nccalcsize_restored_maximized_and_autohide_taskbar() {
        let metrics = FrameMetrics::for_dpi(96); // border_y = 8
        let orig = RECT {
            left: 100,
            top: 100,
            right: 900,
            bottom: 700,
        };
        let after_def = RECT {
            left: 108,
            top: 131,
            right: 892,
            bottom: 692,
        };

        // Restored: top edge extends to original_proposed.top (100), sides keep DWM shadow borders.
        let restored = compute_custom_nccalcsize(
            orig,
            after_def,
            metrics,
            false,
            false,
            AutoHideTaskbarEdge::None,
        );
        assert_eq!(
            restored,
            RECT {
                left: 108,
                top: 100,
                right: 892,
                bottom: 692
            }
        );

        // Maximized + auto-hide bottom taskbar: top inset by border_y (8), bottom inset by 1 px.
        let max_orig = RECT {
            left: -8,
            top: -8,
            right: 1928,
            bottom: 1088,
        };
        let max_def = RECT {
            left: 0,
            top: 23,
            right: 1920,
            bottom: 1080,
        };
        let maximized = compute_custom_nccalcsize(
            max_orig,
            max_def,
            metrics,
            true,
            false,
            AutoHideTaskbarEdge::Bottom,
        );
        assert_eq!(
            maximized,
            RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1079
            }
        );

        // Edge flags -> SC_SIZE + WMSZ_* mapping
        assert_eq!(
            edge_flags_to_sc_size(resize_edge::NORTH | resize_edge::WEST),
            Some(wm::SC_SIZE + 4)
        ); // NW -> WMSZ_TOPLEFT
        assert_eq!(
            edge_flags_to_sc_size(resize_edge::SOUTH | resize_edge::EAST),
            Some(wm::SC_SIZE + 8)
        ); // SE -> WMSZ_BOTTOMRIGHT
        assert_eq!(edge_flags_to_sc_size(resize_edge::NONE), None);
        assert_eq!(
            edge_flags_to_sc_size(resize_edge::NORTH | resize_edge::SOUTH),
            None
        );
        assert_eq!(
            edge_flags_to_sc_size(resize_edge::WEST | resize_edge::EAST),
            None
        );
        assert_eq!(edge_flags_to_sc_size(0x10), None);
        assert_eq!(edge_flags_to_sc_size(resize_edge::NORTH | 0x80), None);
    }

    // ---- 3. Windows 10/11 DwmBackdropPlan ----

    #[test]
    fn dwm_backdrop_plan_covers_win11_22h2_21h2_win10_and_popups() {
        // Win11 22H2 (22621): documented DWMWA_SYSTEMBACKDROP_TYPE
        let mica = DwmBackdropPlan::plan_window(
            WindowMaterial::Mica,
            WIN11_22H2_BUILD,
            true,
            TitleBarStyle::Custom,
            true,
        );
        assert_eq!(
            mica.mechanism,
            BackdropMechanism::DwmSystemBackdrop {
                backdrop_type: dwm_backdrop::DWMSBT_MAINWINDOW
            }
        );
        assert_eq!(mica.dark_mode_attr, dwm_attr::DWMWA_USE_IMMERSIVE_DARK_MODE);
        assert_eq!(mica.dark_mode_value, 1);
        assert!(mica.requires_direct_composition_alpha);
        assert_eq!(mica.support, MaterialSupport::Full);
        assert_eq!(
            mica.extend_frame_margins,
            Some(MARGINS {
                cx_left_width: 0,
                cx_right_width: 0,
                cy_top_height: 0,
                cy_bottom_height: i32::from(i16::MAX),
            })
        );

        let mica_alt = DwmBackdropPlan::plan_window(
            WindowMaterial::MicaAlt,
            26100,
            false,
            TitleBarStyle::System,
            true,
        );
        assert_eq!(
            mica_alt.mechanism,
            BackdropMechanism::DwmSystemBackdrop {
                backdrop_type: dwm_backdrop::DWMSBT_TABBEDWINDOW
            }
        );
        assert_eq!(mica_alt.dark_mode_value, 0);
        assert_eq!(
            mica_alt.extend_frame_margins,
            Some(MARGINS {
                cx_left_width: -1,
                cx_right_width: -1,
                cy_top_height: -1,
                cy_bottom_height: -1,
            })
        );

        let acrylic_22h2 = DwmBackdropPlan::plan_window(
            WindowMaterial::Acrylic,
            22621,
            true,
            TitleBarStyle::System,
            true,
        );
        assert_eq!(
            acrylic_22h2.mechanism,
            BackdropMechanism::DwmSystemBackdrop {
                backdrop_type: dwm_backdrop::DWMSBT_TRANSIENTWINDOW
            }
        );

        // Win11 21H2 (22000): DWMWA_MICA_EFFECT for Mica, Win10 accent fallback for Acrylic
        let mica_21h2 = DwmBackdropPlan::plan_window(
            WindowMaterial::Mica,
            WIN11_21H2_BUILD,
            true,
            TitleBarStyle::System,
            true,
        );
        assert_eq!(
            mica_21h2.mechanism,
            BackdropMechanism::DwmMicaEffect { enabled: true }
        );
        assert_eq!(mica_21h2.support, MaterialSupport::Full);

        // Win10 (19045): SetWindowCompositionAttribute Acrylic/Blur
        let win10 = DwmBackdropPlan::plan_window(
            WindowMaterial::Blur,
            19045,
            true,
            TitleBarStyle::System,
            true,
        );
        assert_eq!(
            win10.mechanism,
            BackdropMechanism::Win10CompositionAccent {
                policy: win10_accent_policy(WindowMaterial::Blur, true)
            }
        );
        assert_eq!(win10.support, MaterialSupport::Blur);

        // Transparency disabled -> None
        let disabled = DwmBackdropPlan::plan_window(
            WindowMaterial::Mica,
            22621,
            true,
            TitleBarStyle::System,
            false,
        );
        assert_eq!(disabled.support, MaterialSupport::None);
        assert!(!disabled.requires_direct_composition_alpha);

        // Popup Acrylic -> DirectComposition host backdrop visual; Popup Mica -> None
        let popup_acrylic =
            DwmBackdropPlan::plan_popup(WindowMaterial::Acrylic, 22621, true, 28.0, false, true);
        assert!(matches!(
            popup_acrylic.mechanism,
            BackdropMechanism::PopupDirectCompositionAcrylic(p)
                if p.use_host_backdrop_brush && (p.blur_radius - 28.0).abs() < 1e-4
        ));
        assert_eq!(popup_acrylic.support, MaterialSupport::Full);

        let popup_mica =
            DwmBackdropPlan::plan_popup(WindowMaterial::Mica, 22621, true, 16.0, false, true);
        assert_eq!(popup_mica.mechanism, BackdropMechanism::None);
        assert_eq!(popup_mica.support, MaterialSupport::None);
    }

    // ---- 4. Flip-Sequential SwapChainDamageTracker & DeviceRecoveryState ----

    #[test]
    fn swap_chain_damage_first_present_dirty_rects_blur_expansion_and_fallback() {
        let size = SurfaceSize {
            width: 1000,
            height: 1000,
        };
        let mut tracker = SwapChainDamageTracker::new(size, 2);
        assert!(tracker.is_first_present());

        // Frame 1 (first present): MUST be full frame with empty Present1 dirty rects!
        let small_dmg = [DamageRect {
            x: 10,
            y: 20,
            width: 100,
            height: 50,
        }];
        let p1 = tracker.plan_frame(&small_dmg, 0.0, false);
        assert!(p1.full_frame, "first present must always be full-frame");
        assert!(
            p1.present_dirty_rects.is_empty(),
            "DXGI forbids pDirtyRects on first Present1"
        );
        tracker.record_present_result(hresult::S_OK, &p1);
        assert!(!tracker.is_first_present());

        // Frame 2 (second buffer still uninitialized): full render_rects, valid Present1 dirty_rects
        let dmg2 = [DamageRect {
            x: 50,
            y: 60,
            width: 80,
            height: 40,
        }];
        let p2 = tracker.plan_frame(&dmg2, 0.0, false);
        assert!(!p2.full_frame);
        assert_eq!(
            p2.present_dirty_rects,
            vec![RECT {
                left: 50,
                top: 60,
                right: 130,
                bottom: 100
            }]
        );
        tracker.record_present_result(hresult::S_OK, &p2);

        // Frame 3 (buffer #0 now has Frame 1): render_rects must union Frame 2 + Frame 3 damage,
        // while present_dirty_rects has ONLY Frame 3 damage! Also test overlapping rects + blur margin.
        let dmg3 = [
            DamageRect {
                x: 400,
                y: 400,
                width: 50,
                height: 50,
            },
            DamageRect {
                x: 430,
                y: 420,
                width: 50,
                height: 50,
            },
        ];
        let p3 = tracker.plan_frame(&dmg3, 4.0, false); // margin = ceil(3*4) = 12 px
        assert!(!p3.full_frame);
        // Overlapping dmg3 rects merged + inflated by 12 px -> [388, 388, 492, 482]
        assert_eq!(
            p3.present_dirty_rects,
            vec![RECT {
                left: 388,
                top: 388,
                right: 492,
                bottom: 482
            }]
        );
        // render_rects contains BOTH Frame 2's rect AND Frame 3's merged rect (strictly non-overlapping)
        assert_eq!(p3.render_rects.len(), 2);
        for i in 0..p3.render_rects.len() {
            for j in (i + 1)..p3.render_rects.len() {
                let a = p3.render_rects[i];
                let b = p3.render_rects[j];
                let overlaps =
                    a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom;
                assert!(!overlaps, "dirty rects must be non-overlapping");
            }
        }
        tracker.record_present_result(hresult::S_OK, &p3);

        // >85% area triggers full-frame fallback.
        let huge = [DamageRect {
            x: 0,
            y: 0,
            width: 950,
            height: 950,
        }];
        let p4 = tracker.plan_frame(&huge, 0.0, false);
        assert!(p4.full_frame, ">85% area must fall back to full-frame");
        assert!(p4.present_dirty_rects.is_empty());

        // Occlusion state transition & test-present wake.
        tracker.record_present_result(hresult::DXGI_STATUS_OCCLUDED, &p4);
        assert!(tracker.is_occluded());
        assert!(!tracker.record_occlusion_poll(hresult::DXGI_STATUS_OCCLUDED));
        assert!(tracker.is_occluded());
        assert!(tracker.record_occlusion_poll(hresult::S_OK));
        assert!(!tracker.is_occluded());

        // Resize resets first-present guard!
        tracker.reset_for_resize(SurfaceSize {
            width: 1280,
            height: 720,
        });
        assert!(tracker.is_first_present());
        let p_after_resize = tracker.plan_frame(&small_dmg, 0.0, false);
        assert!(p_after_resize.full_frame);
        assert!(p_after_resize.present_dirty_rects.is_empty());
    }

    #[test]
    fn device_recovery_transitions_hardware_to_warp_and_fatal() {
        let mut rec = DeviceRecoveryState::new(DriverKind::Hardware, 2);
        assert_eq!(rec.driver(), DriverKind::Hardware);
        assert_eq!(rec.generation(), 0);

        // Non-device-loss HRESULT propagates cleanly.
        assert_eq!(
            rec.on_hresult(hresult::E_INVALIDARG),
            RecoveryAction::PropagateError
        );

        // 1st hardware loss -> hardware retry gen 1
        assert_eq!(
            rec.on_hresult(hresult::DXGI_ERROR_DEVICE_REMOVED),
            RecoveryAction::RecreateDevice {
                driver: DriverKind::Hardware,
                generation: 1
            }
        );
        // 2nd hardware loss -> hardware retry gen 2
        assert_eq!(
            rec.on_hresult(hresult::DXGI_ERROR_DEVICE_RESET),
            RecoveryAction::RecreateDevice {
                driver: DriverKind::Hardware,
                generation: 2
            }
        );
        // 3rd consecutive hardware loss -> automatic WARP fallback gen 3
        assert_eq!(
            rec.on_hresult(hresult::DXGI_ERROR_DEVICE_REMOVED),
            RecoveryAction::RecreateDevice {
                driver: DriverKind::WarpSoftware,
                generation: 3
            }
        );
        assert_eq!(rec.driver(), DriverKind::WarpSoftware);

        // One WARP recovery attempt, then FatalExhausted.
        assert_eq!(
            rec.on_hresult(hresult::DXGI_ERROR_DEVICE_RESET),
            RecoveryAction::RecreateDevice {
                driver: DriverKind::WarpSoftware,
                generation: 4
            }
        );
        assert_eq!(
            rec.on_hresult(hresult::DXGI_ERROR_DEVICE_REMOVED),
            RecoveryAction::FatalExhausted
        );
    }

    // ---- 5. Win32 VK, UTF-16 surrogate pairs, IMM32, multi-click, cursor & wheel ----

    #[test]
    fn win32_vk_and_modifiers_and_utf16_surrogate_decoder() {
        let mods = Win32ModifierSnapshot {
            shift_down: true,
            control_down: true,
            alt_down: false,
            left_win_down: false,
            right_win_down: true,
            caps_lock_toggled: true,
            num_lock_toggled: false,
        }
        .to_key_modifiers();
        assert_eq!(
            mods,
            KeyModifiers::SHIFT
                | KeyModifiers::CONTROL
                | KeyModifiers::META
                | KeyModifiers::CAPS_LOCK
        );

        assert_eq!(
            translate_win32_vk(win_vk::VK_RETURN, 0x1C, true),
            Some(cuju_vk::ENTER)
        );
        assert_eq!(
            translate_win32_vk(win_vk::VK_LSHIFT, 0x2A, false),
            Some(cuju_vk::SHIFT)
        );
        assert_eq!(
            translate_win32_vk(win_vk::VK_RCONTROL, 0x1D, true),
            Some(cuju_vk::CONTROL)
        );
        assert_eq!(
            translate_win32_vk(win_vk::VK_LWIN, 0x5B, true),
            Some(cuju_vk::META)
        );
        assert_eq!(
            translate_win32_vk(win_vk::VK_F12, 0x58, false),
            Some(cuju_vk::F1 + 11)
        );
        assert_eq!(
            translate_win32_vk(win_vk::VK_NUMPAD7, 0x47, false),
            Some(u32::from(b'7'))
        );
        assert_eq!(translate_win32_vk(win_vk::VK_PROCESSKEY, 0, false), None);
        assert_eq!(translate_win32_vk(win_vk::VK_PACKET, 0, false), None);

        // Repeat flag from bit 30 of lParam
        let l_repeat = (0x1Eisize << 16) | (1isize << 30);
        assert_eq!(
            translate_key_message(true, u32::from(b'A'), l_repeat, KeyModifiers::SHIFT),
            Some(WindowEvent::KeyDown {
                key_code: u32::from(b'A'),
                modifiers: KeyModifiers::SHIFT,
                repeat: true
            })
        );

        // UTF-16 surrogate pair: 🦀 (U+1F980) = 0xD83E, 0xDD80
        let mut dec = Utf16SurrogateDecoder::new();
        assert_eq!(dec.push_code_unit(0xD83E), None);
        assert_eq!(dec.pending_high(), Some(0xD83E));
        assert_eq!(dec.push_code_unit(0xDD80), Some(String::from("🦀")));
        assert_eq!(dec.pending_high(), None);

        // Unpaired low surrogate is discarded safely
        assert_eq!(dec.push_code_unit(0xDC00), None);
        // Unpaired high surrogate followed by BMP char discards stale high and emits BMP char
        assert_eq!(dec.push_code_unit(0xD83D), None);
        assert_eq!(dec.push_code_unit(u16::from(b'Z')), Some(String::from("Z")));
        // Control characters ignored
        assert_eq!(dec.push_code_unit(0x0008), None);
        assert_eq!(dec.push_code_unit(0x000D), None);
        assert_eq!(dec.push_code_unit(0x007F), None);
    }

    #[test]
    fn imm32_composition_multiclick_cursor_and_wheel_helpers() {
        let mut ime = ImeCompositionState::new();
        ime.on_start_composition();
        assert!(ime.is_composing());

        // "你🦀" -> '你' is 1 UTF-16 unit (3 UTF-8 bytes), '🦀' is 2 UTF-16 units (4 UTF-8 bytes)
        let ev1 = ime.on_composition_update(None, Some("你🦀"), Some(1));
        assert_eq!(
            ev1,
            vec![WindowEvent::ImePreedit {
                cursor_start: 3,
                cursor_end: 3,
                text: String::from("你🦀"),
            }]
        );
        assert_eq!(utf16_offset_to_utf8_byte_index("你🦀", 3), 7);

        let ev2 = ime.on_composition_update(Some("你好"), None, None);
        assert_eq!(
            ev2,
            vec![
                WindowEvent::ImePreedit {
                    cursor_start: 0,
                    cursor_end: 0,
                    text: String::new(),
                },
                WindowEvent::TextInput {
                    text: String::from("你好"),
                },
            ]
        );
        assert_eq!(ime.on_end_composition(), None);
        assert!(!ime.is_composing());

        // Multi-click tracker within 500ms and 6x6 DPI-scaled double-click rect
        let dc = DoubleClickMetrics {
            time_ms: 500,
            cx_px: 6,
            cy_px: 6,
        };
        let mut clicks = MultiClickTracker::new();
        assert_eq!(
            clicks.register_press(PointerButton::Primary, 100, 100, 1000, dc),
            1
        );
        assert_eq!(
            clicks.register_press(PointerButton::Primary, 102, 101, 1250, dc),
            2
        );
        assert_eq!(
            clicks.register_press(PointerButton::Primary, 101, 100, 1450, dc),
            3
        );
        // Too far away resets to 1
        assert_eq!(
            clicks.register_press(PointerButton::Primary, 150, 100, 1550, dc),
            1
        );

        // Cursor shape mapping covers all 23 variants
        assert_eq!(
            cursor_shape_to_idc(CursorShape::Default),
            Some(idc::IDC_ARROW)
        );
        assert_eq!(
            cursor_shape_to_idc(CursorShape::Pointer),
            Some(idc::IDC_HAND)
        );
        assert_eq!(cursor_shape_to_idc(CursorShape::Text), Some(idc::IDC_IBEAM));
        assert_eq!(cursor_shape_to_idc(CursorShape::Hidden), None);

        // Wheel delta conversion & lParam unpacking
        let wp_up = ((WHEEL_DELTA as u16) as usize) << 16;
        assert_eq!(wheel_delta_from_wparam(wp_up), WHEEL_DELTA);
        assert_eq!(
            wheel_delta_to_scroll_px(WHEEL_DELTA, false, DEFAULT_PIXELS_PER_NOTCH),
            (0.0, -DEFAULT_PIXELS_PER_NOTCH)
        );
        assert_eq!(
            wheel_delta_to_scroll_px(WHEEL_DELTA / 2, true, DEFAULT_PIXELS_PER_NOTCH),
            (DEFAULT_PIXELS_PER_NOTCH * 0.5, 0.0)
        );
        let neg_pt = ((-10i16 as u16) as isize) | (((-25i16 as u16) as isize) << 16);
        assert_eq!(point_from_lparam(neg_pt), (-10, -25));
        assert_eq!(pointer_id_from_wparam(0x0001_002A), 42);
        assert_eq!(pointer_button_from_flags(0x10), PointerButton::Primary);
        assert_eq!(pointer_button_from_flags(0x20), PointerButton::Secondary);
    }

    // ---- 6. Win32 / COM / DXGI / D3D11 / DirectWrite / WIC / IMM32 ABI verification ----

    #[test]
    fn win32_and_com_abi_struct_layouts_and_iids_match_windows_sdk() {
        assert_eq!(size_of::<GUID>(), 16);
        assert_eq!(align_of::<GUID>(), 4);
        assert_eq!(size_of::<POINT>(), 8);
        assert_eq!(size_of::<SIZE>(), 8);
        assert_eq!(size_of::<RECT>(), 16);
        assert_eq!(size_of::<MARGINS>(), 16);
        assert_eq!(size_of::<COMPOSITIONFORM>(), 28);
        assert_eq!(size_of::<CANDIDATEFORM>(), 32);
        assert_eq!(size_of::<DXGI_SWAP_CHAIN_DESC1>(), 48);
        assert_eq!(size_of::<D3D11_BUFFER_DESC>(), 24);
        assert_eq!(size_of::<D3D11_TEXTURE2D_DESC>(), 44);
        assert_eq!(size_of::<D3D11_DEPTH_STENCIL_VIEW_DESC>(), 24);
        assert_eq!(size_of::<D3D11_BLEND_DESC>(), 264);
        assert_eq!(size_of::<ACCENT_POLICY>(), 16);
        assert_eq!(size_of::<crate::abi::DWRITE_FONT_METRICS>(), 20);
        assert_eq!(size_of::<crate::abi::DWRITE_GLYPH_METRICS>(), 28);
        assert_eq!(size_of::<D2D1_POINT_2F>(), 8);
        assert_eq!(size_of::<DWRITE_COLOR_F>(), 16);
        assert_eq!(size_of::<crate::abi::WICRect>(), 16);

        #[cfg(target_pointer_width = "64")]
        {
            assert_eq!(size_of::<WNDCLASSEXW>(), 80);
            assert_eq!(size_of::<MSG>(), 48);
            assert_eq!(size_of::<APPBARDATA>(), 48);
            assert_eq!(size_of::<DXGI_PRESENT_PARAMETERS>(), 32);
            assert_eq!(offset_of!(DXGI_PRESENT_PARAMETERS, p_dirty_rects), 8);
            assert_eq!(size_of::<crate::abi::DWRITE_GLYPH_RUN>(), 48);
            assert_eq!(size_of::<DWRITE_COLOR_GLYPH_RUN1>(), 96);
            assert_eq!(offset_of!(DWRITE_COLOR_GLYPH_RUN1, palette_index), 80);
            assert_eq!(offset_of!(DWRITE_COLOR_GLYPH_RUN1, glyph_image_format), 88);
            assert_eq!(offset_of!(DWRITE_COLOR_GLYPH_RUN1, measuring_mode), 92);
            assert_eq!(size_of::<crate::abi::FORMATETC>(), 32);
            assert_eq!(size_of::<crate::abi::STGMEDIUM>(), 24);
            assert_eq!(size_of::<Win32Variant>(), 24);
            assert_eq!(align_of::<Win32Variant>(), 8);
        }

        // Verify canonical COM IIDs are distinct and exact.
        assert_eq!(iid::IDXGIFACTORY2.data1, 0x50C8_3A1C);
        assert_eq!(iid::ID3D11DEVICE.data1, 0xDB6F_6DDB);
        assert_eq!(iid::IDWRITEFACTORY.data1, 0xB859_EE5A);
        assert_eq!(iid::IWICIMAGINGFACTORY.data1, 0xEC5E_C8A9);
        assert_eq!(iid::IDROPTARGET.data1, 0x0000_0122);
        assert_ne!(iid::IDXGIFACTORY2, iid::ID3D11DEVICE);
        assert_ne!(iid::IDWRITEFACTORY, iid::IWICIMAGINGFACTORY);

        // Spot-check critical COM vtable slot invariants.
        assert_eq!(vtable_slot::IUNKNOWN_RELEASE, 2);
        assert_eq!(vtable_slot::IDXGI_FACTORY2_CREATE_SWAP_CHAIN_FOR_HWND, 15);
        assert_eq!(vtable_slot::IDXGI_SWAP_CHAIN1_PRESENT1, 22);
        assert_eq!(vtable_slot::ID3D11_DEVICE_CREATE_BUFFER, 3);
        assert_eq!(vtable_slot::ID3D11_CTX_DRAW_INSTANCED, 21);
        assert_eq!(vtable_slot::IDWRITE_FACTORY_GET_SYSTEM_FONT_COLLECTION, 3);
        assert_eq!(vtable_slot::IWIC_FACTORY_CREATE_DECODER_FROM_STREAM, 4);
    }

    // ---- 7. protocol/schema.toml SSOT parity guard for cuju_vk & PrimitiveKind ----

    #[test]
    fn cuju_vk_and_primitive_ranks_match_protocol_schema_ssot() {
        let schema_source = include_str!("../../../protocol/schema.toml");

        let parse_section = |header: &str| -> std::collections::BTreeMap<String, u32> {
            let mut entries = std::collections::BTreeMap::new();
            let mut active = false;
            for raw_line in schema_source.lines() {
                let line = raw_line.split('#').next().unwrap_or("").trim();
                if line.is_empty() {
                    continue;
                }
                if line.starts_with('[') && line.ends_with(']') {
                    active = line == header;
                    continue;
                }
                if active && let Some((key, value)) = line.split_once('=') {
                    let parsed: u32 = value
                        .trim()
                        .parse()
                        .unwrap_or_else(|_| panic!("invalid integer in {header}: {line}"));
                    entries.insert(key.trim().to_owned(), parsed);
                }
            }
            assert!(
                !entries.is_empty(),
                "protocol/schema.toml section {header} missing or empty"
            );
            entries
        };

        let virtual_codes = parse_section("[keys.virtual_codes]");
        let host_virtual_codes = parse_section("[keys.host_virtual_codes]");
        let expected_vk: &[(&str, u32, bool)] = &[
            ("Backspace", cuju_vk::BACKSPACE, true),
            ("Tab", cuju_vk::TAB, true),
            ("Enter", cuju_vk::ENTER, true),
            ("Escape", cuju_vk::ESCAPE, true),
            ("Space", cuju_vk::SPACE, true),
            ("PageUp", cuju_vk::PAGE_UP, true),
            ("PageDown", cuju_vk::PAGE_DOWN, true),
            ("End", cuju_vk::END, true),
            ("Home", cuju_vk::HOME, true),
            ("ArrowLeft", cuju_vk::ARROW_LEFT, true),
            ("ArrowUp", cuju_vk::ARROW_UP, true),
            ("ArrowRight", cuju_vk::ARROW_RIGHT, true),
            ("ArrowDown", cuju_vk::ARROW_DOWN, true),
            ("Delete", cuju_vk::DELETE, true),
            ("ContextMenu", cuju_vk::CONTEXT_MENU, true),
            ("Shift", cuju_vk::SHIFT, false),
            ("Control", cuju_vk::CONTROL, false),
            ("Alt", cuju_vk::ALT, false),
            ("Pause", cuju_vk::PAUSE, false),
            ("CapsLock", cuju_vk::CAPS_LOCK, false),
            ("PrintScreen", cuju_vk::PRINT_SCREEN, false),
            ("Insert", cuju_vk::INSERT, false),
            ("Meta", cuju_vk::META, false),
            ("F1", cuju_vk::F1, false),
            ("NumLock", cuju_vk::NUM_LOCK, false),
            ("ScrollLock", cuju_vk::SCROLL_LOCK, false),
        ];
        for &(name, actual, is_core_key) in expected_vk {
            let table = if is_core_key {
                &virtual_codes
            } else {
                &host_virtual_codes
            };
            assert_eq!(
                table.get(name).copied(),
                Some(actual),
                "cuju_vk constant for {name} drifted from protocol/schema.toml"
            );
        }
        assert_eq!(cuju_vk::F1 + 3, virtual_codes["F4"]);
        assert_eq!(cuju_vk::F1 + 9, virtual_codes["F10"]);

        let primitive_ranks = parse_section("[enums.prim_rank]");
        assert_eq!(
            u32::from(PrimitiveKind::Shadow.rank()),
            primitive_ranks["Shadow"]
        );
        assert_eq!(
            u32::from(PrimitiveKind::Quad.rank()),
            primitive_ranks["Quad"]
        );
        assert_eq!(
            u32::from(PrimitiveKind::Underline.rank()),
            primitive_ranks["Underline"]
        );
        assert_eq!(
            u32::from(PrimitiveKind::MonoSprite.rank()),
            primitive_ranks["MonoSprite"]
        );
        assert_eq!(
            u32::from(PrimitiveKind::PolySprite.rank()),
            primitive_ranks["PolySprite"]
        );
        assert_eq!(
            u32::from(PrimitiveKind::Layer.rank()),
            primitive_ranks["Layer"]
        );
        assert_eq!(
            u32::from(PrimitiveKind::Path.rank()),
            primitive_ranks["PathFill"]
        );

        let fill_rules = parse_section("[enums.path_fill_rule]");
        assert_eq!(PATH_FILL_RULE_NONZERO, fill_rules["NonZero"]);
        assert_eq!(PATH_FILL_RULE_EVEN_ODD, fill_rules["EvenOdd"]);

        let layer_flags = parse_section("[enums.layer_flag]");
        assert_eq!(LayerComposite::SHAPE_FLAG, layer_flags["Shape"]);
        assert_eq!(LayerComposite::BACKDROP_FLAG, layer_flags["Backdrop"]);
    }

    #[test]
    fn prepared_scene_splits_wire_path_fill_to_gpu_path_fill_including_nonzero_and_culled() {
        let mut scene = SceneData::default();
        scene.path_vertices.extend_from_slice(&[
            PathVertex {
                x: 0.0,
                y: 0.0,
                u: 0.0,
                v: 0.0,
            },
            PathVertex {
                x: 20.0,
                y: 0.0,
                u: 0.0,
                v: 0.0,
            },
            PathVertex {
                x: 10.0,
                y: 20.0,
                u: 0.0,
                v: 0.0,
            },
        ]);
        // Non-zero visible path
        scene.path_fills.push(PathFill {
            order: 1,
            clip: 0,
            vertex_count: 3,
            layer: 0,
            bounds: [5.0, 5.0, 20.0, 20.0],
            color: [0.2, 0.4, 0.8, 0.9],
            fill_rule: PATH_FILL_RULE_NONZERO,
            vertex_start: 0,
        });
        // Culled path (offscreen bounds outside 100x100 surface)
        scene.path_fills.push(PathFill {
            order: 2,
            clip: 0,
            vertex_count: 3,
            layer: 0,
            bounds: [500.0, 500.0, 20.0, 20.0],
            color: [1.0, 1.0, 1.0, 1.0],
            fill_rule: PATH_FILL_RULE_EVEN_ODD,
            vertex_start: 0,
        });
        // Degenerate path (< 3 vertices)
        scene.path_fills.push(PathFill {
            order: 3,
            clip: 0,
            vertex_count: 2,
            layer: 0,
            bounds: [0.0, 0.0, 20.0, 20.0],
            color: [0.0, 1.0, 0.0, 1.0],
            fill_rule: PATH_FILL_RULE_NONZERO,
            vertex_start: 0,
        });

        let mut prepared = PreparedScene::default();
        prepared.prepare(
            &scene,
            SurfaceSize {
                width: 100,
                height: 100,
            },
            16384,
        );

        assert_eq!(prepared.gpu_path_fills.len(), 3);
        assert_eq!(prepared.path_draws.len(), 1);
        assert!(!prepared.path_draws[0].even_odd);
        assert_eq!(prepared.gpu_path_fills[0].piece_count, 3);
        assert_eq!(prepared.gpu_path_fills[0].color[3], 0.9);
        assert_eq!(prepared.gpu_path_fills[1].piece_count, 0);
        assert_eq!(prepared.gpu_path_fills[1].color[3], 0.0);
        assert_eq!(prepared.gpu_path_fills[2].piece_count, 0);
        assert_eq!(prepared.gpu_path_fills[2].color[3], 0.0);

        // Verify canonical SurfaceHandle::Win32 field names from cuju-platform.
        let handle = cuju_platform::SurfaceHandle::Win32 {
            window_handle: core::ptr::null_mut(),
            instance_handle: core::ptr::null_mut(),
        };
        assert!(matches!(
            handle,
            cuju_platform::SurfaceHandle::Win32 {
                window_handle,
                instance_handle,
            } if window_handle.is_null() && instance_handle.is_null()
        ));
    }

    // ---- 8. Parity guards against cuju-vulkan (blur.clvr, batch.clvr) & cuju-wayland (csd.clvr) ----

    fn parse_clvr_u64_const(source: &str, name: &str) -> u64 {
        let prefix = format!("const {name}:");
        for raw_line in source.lines() {
            let line = raw_line.trim();
            if let Some(rest) = line.strip_prefix(&prefix)
                && let Some((_, rhs)) = rest.split_once('=')
            {
                let token = rhs
                    .split("//")
                    .next()
                    .unwrap_or("")
                    .trim()
                    .trim_end_matches("u64")
                    .trim_end_matches("u32");
                return token
                    .parse::<u64>()
                    .unwrap_or_else(|_| panic!("failed to parse Clever const `{name}`: {line}"));
            }
        }
        panic!("Clever const `{name}` not found");
    }

    fn parse_rust_u32_const(source: &str, name: &str) -> u32 {
        let prefix = format!("pub const {name}: u32 =");
        for raw_line in source.lines() {
            let line = raw_line.trim();
            if let Some(rest) = line.strip_prefix(&prefix) {
                let token = rest
                    .split("//")
                    .next()
                    .unwrap_or("")
                    .trim()
                    .trim_end_matches(';');
                return token
                    .parse::<u32>()
                    .unwrap_or_else(|_| panic!("failed to parse Rust const `{name}`: {line}"));
            }
        }
        panic!("Rust const `{name}` not found");
    }

    #[test]
    fn gaussian_taps_match_cuju_vulkan_blur_clvr_across_sigmas() {
        let blur_clvr = include_str!("../../cuju-vulkan/clever/src/blur.clvr");

        assert_eq!(
            MAX_BLUR_TAPS as u64,
            parse_clvr_u64_const(blur_clvr, "MAX_BLUR_TAPS")
        );
        assert_eq!(
            MAXIMUM_BLUR_RADIUS as u64,
            parse_clvr_u64_const(blur_clvr, "MAX_BLUR_RADIUS")
        );
        assert!(
            blur_clvr.contains("if (!(sigma > 1.0e-4f32))"),
            "blur.clvr degeneracy threshold changed; update BLUR_DEGENERACY_THRESHOLD"
        );
        assert_eq!(BLUR_DEGENERACY_THRESHOLD, 1.0e-4f32);

        // Reference implementation mirroring `blur.clvr::computeBlurTaps` verbatim.
        let reference_blur_clvr = |sigma: f32| -> (u32, [[f32; 4]; MAX_BLUR_TAPS]) {
            let mut taps = [[0.0f32; 4]; MAX_BLUR_TAPS];
            if sigma.partial_cmp(&1.0e-4f32) != Some(core::cmp::Ordering::Greater) {
                taps[0] = [0.0, 1.0, 0.0, 0.0];
                return (1, taps);
            }
            let radius = ((3.0f32 * sigma).ceil() as i32).clamp(0, 62) as usize;
            let two_sigma_squared = 2.0f32 * sigma * sigma;
            let mut total = 1.0f32;
            for index in 1..=radius {
                let float_index = index as f32;
                total += 2.0f32 * (-(float_index * float_index) / two_sigma_squared).exp();
            }
            taps[0] = [0.0, 1.0f32 / total, 0.0, 0.0];
            let mut count = 1usize;
            for pair in 0..(MAX_BLUR_TAPS - 1) {
                let index = pair * 2 + 1;
                if index <= radius && count < MAX_BLUR_TAPS {
                    let first_offset = index as f32;
                    let first_weight =
                        (-(first_offset * first_offset) / two_sigma_squared).exp() / total;
                    let second_offset = (index + 1) as f32;
                    let second_weight = if index < radius {
                        (-(second_offset * second_offset) / two_sigma_squared).exp() / total
                    } else {
                        0.0f32
                    };
                    let combined_weight = first_weight + second_weight;
                    let offset = if combined_weight > 0.0f32 {
                        (first_offset * first_weight + second_offset * second_weight)
                            / combined_weight
                    } else {
                        first_offset
                    };
                    taps[count] = [offset, combined_weight, 0.0, 0.0];
                    count += 1;
                }
            }
            (count as u32, taps)
        };

        let test_sigmas = [
            -2.0f32,
            0.0,
            1.0e-5,
            1.0e-4,
            0.05,
            0.2,
            0.25,
            0.5,
            1.0,
            4.0,
            16.0,
            100.0,
            f32::NAN,
        ];
        for sigma in test_sigmas {
            let (actual_count, actual_taps) = BlurUniforms::gaussian_taps(sigma);
            let (expected_count, expected_taps) = reference_blur_clvr(sigma);
            assert_eq!(
                actual_count, expected_count,
                "tap_count mismatch vs blur.clvr for sigma={sigma}"
            );
            for index in 0..actual_count as usize {
                let actual_offset = actual_taps[index][0];
                let expected_offset = expected_taps[index][0];
                let actual_weight = actual_taps[index][1];
                let expected_weight = expected_taps[index][1];
                assert!(
                    (actual_offset - expected_offset).abs() < 1e-6,
                    "offset mismatch at tap {index} for sigma={sigma}: got {actual_offset}, expected {expected_offset}"
                );
                assert!(
                    (actual_weight - expected_weight).abs() < 1e-6,
                    "weight mismatch at tap {index} for sigma={sigma}: got {actual_weight}, expected {expected_weight}"
                );
            }
        }

        // Explicitly confirm the (1e-4, 0.25] band does NOT collapse to 1 tap.
        for small_sigma in [0.05f32, 0.2, 0.25] {
            let (count, taps) = BlurUniforms::gaussian_taps(small_sigma);
            assert_eq!(
                count, 2,
                "sigma={small_sigma} in (1e-4, 0.25] must emit 2 taps matching blur.clvr"
            );
            assert_eq!(taps[1][0], 1.0);
        }
        assert!(BlurUniforms::gaussian_taps(0.25).1[1][1] > 3.0e-4);
        assert_eq!(BlurUniforms::gaussian_taps(1.0e-5).0, 1);
        assert_eq!(BlurUniforms::gaussian_taps(4.0).0, 7);
        assert_eq!(BlurUniforms::gaussian_taps(16.0).0, 25);
        assert_eq!(BlurUniforms::gaussian_taps(100.0).0, MAX_BLUR_TAPS as u32);
    }

    #[test]
    fn prepared_scene_constants_and_planning_match_cuju_vulkan_batch_clvr() {
        let batch_clvr = include_str!("../../cuju-vulkan/clever/src/batch.clvr");

        assert_eq!(
            u64::from(MINIMUM_PATH_TEXTURE_WIDTH),
            parse_clvr_u64_const(batch_clvr, "MIN_PATH_TEX_WIDTH")
        );
        assert_eq!(
            u64::from(MAXIMUM_PATH_LAYERS),
            parse_clvr_u64_const(batch_clvr, "MAX_PATH_LAYERS")
        );
        assert_eq!(
            MAXIMUM_LAYERS as u64,
            parse_clvr_u64_const(batch_clvr, "MAX_LAYERS")
        );
        assert_eq!(
            u64::from(PATH_FILL_RULE_EVEN_ODD),
            parse_clvr_u64_const(batch_clvr, "PATH_FILL_RULE_EVEN_ODD")
        );
        assert_eq!(
            u64::from(LayerComposite::BACKDROP_FLAG),
            parse_clvr_u64_const(batch_clvr, "LAYER_BACKDROP_FLAG")
        );
        assert_eq!(
            PrimitiveKind::Quad as u64,
            parse_clvr_u64_const(batch_clvr, "PRIM_KIND_QUAD")
        );
        assert_eq!(
            PrimitiveKind::MonoSprite as u64,
            parse_clvr_u64_const(batch_clvr, "PRIM_KIND_MONO_SPRITE")
        );
        assert_eq!(
            PrimitiveKind::Shadow as u64,
            parse_clvr_u64_const(batch_clvr, "PRIM_KIND_SHADOW")
        );
        assert_eq!(
            PrimitiveKind::Underline as u64,
            parse_clvr_u64_const(batch_clvr, "PRIM_KIND_UNDERLINE")
        );
        assert_eq!(
            PrimitiveKind::PolySprite as u64,
            parse_clvr_u64_const(batch_clvr, "PRIM_KIND_POLY_SPRITE")
        );
        assert_eq!(
            PrimitiveKind::Layer as u64,
            parse_clvr_u64_const(batch_clvr, "PRIM_KIND_LAYER")
        );
        assert_eq!(
            PrimitiveKind::Path as u64,
            parse_clvr_u64_const(batch_clvr, "PRIM_KIND_PATH")
        );
        assert_eq!(
            PrimitiveKind::COUNT as u64,
            parse_clvr_u64_const(batch_clvr, "PRIM_KIND_COUNT")
        );

        // Mirror `batch.clvr` test: draw batching respects (order, kind_rank), texture splits,
        // and single-instance layers, plus transformed path coverage shelf packing.
        let mut scene = SceneData::default();
        scene.clips.push(ClipRect {
            bounds: [0.0, 0.0, 200.0, 120.0],
            corner_radii: [0.0; 4],
            transform: [2.0, 10.0, 20.0],
            clip_flags: 0,
        });
        scene.quads.extend_from_slice(&[
            Quad {
                order: 3,
                layer: 0,
                bounds: [0.0, 0.0, 10.0, 10.0],
                ..Quad::default()
            },
            Quad {
                order: 1,
                layer: 0,
                bounds: [1.0, 0.0, 10.0, 10.0],
                ..Quad::default()
            },
            Quad {
                order: 1,
                layer: 0,
                bounds: [2.0, 0.0, 10.0, 10.0],
                ..Quad::default()
            },
        ]);
        scene.monochrome_sprites.extend_from_slice(&[
            MonoSprite {
                order: 2,
                layer: 0,
                texture_id: 10,
                ..MonoSprite::default()
            },
            MonoSprite {
                order: 2,
                layer: 0,
                texture_id: 10,
                ..MonoSprite::default()
            },
            MonoSprite {
                order: 2,
                layer: 0,
                texture_id: 20,
                ..MonoSprite::default()
            },
        ]);
        scene.shadows.push(Shadow {
            order: 1,
            layer: 0,
            ..Shadow::default()
        });
        scene.layers.extend_from_slice(&[
            LayerComposite {
                order: 4,
                layer: 0,
                source: 1,
                clip: 0,
                bounds: [10.0, 10.0, 80.0, 80.0],
                content_bounds: [20.0, 20.0, 50.0, 50.0],
                flags: LayerComposite::BACKDROP_FLAG,
                ..LayerComposite::default()
            },
            LayerComposite {
                order: 4,
                layer: 0,
                source: 2,
                clip: 0,
                bounds: [0.0, 0.0, 40.0, 40.0],
                ..LayerComposite::default()
            },
        ]);
        scene.path_vertices.extend_from_slice(&[
            PathVertex {
                x: 0.0,
                y: 0.0,
                u: 0.0,
                v: 0.0,
            },
            PathVertex {
                x: 10.0,
                y: 0.0,
                u: 0.0,
                v: 0.0,
            },
            PathVertex {
                x: 5.0,
                y: 10.0,
                u: 0.0,
                v: 0.0,
            },
            // Extra vertex verifying truncation down to multiple of 3 (4 -> 3).
            PathVertex {
                x: 99.0,
                y: 99.0,
                u: 0.0,
                v: 0.0,
            },
        ]);
        scene.path_fills.push(PathFill {
            order: 5,
            clip: 0,
            vertex_count: 4,
            layer: 0,
            bounds: [5.0, 6.0, 10.0, 10.0],
            color: [0.25, 0.5, 0.75, 1.0],
            fill_rule: PATH_FILL_RULE_EVEN_ODD,
            vertex_start: 0,
        });

        let mut prepared = PreparedScene::default();
        prepared.prepare(
            &scene,
            SurfaceSize {
                width: 256,
                height: 256,
            },
            1024,
        );

        // Stable sort preserves relative order of order=1 quads (bounds[0] == 1.0 before 2.0).
        assert_eq!(prepared.quads[0].bounds[0], 1.0);
        assert_eq!(prepared.quads[1].bounds[0], 2.0);
        assert_eq!(prepared.quads[2].order, 3);

        // Layer plans match `batch.clvr::planLayerRects`.
        assert_eq!(prepared.layer_plans.len(), 3);
        assert!(prepared.layer_plans[0].has_backdrop_blur);
        assert_eq!(prepared.layer_plans[1].rect, PxRect::new(20, 20, 50, 50));
        assert_eq!(prepared.layer_plans[2].rect, PxRect::new(0, 0, 40, 40));

        // Layer 0 batches match `batch.clvr::buildDrawBatches` exactly.
        let plan0 = prepared.layer_plans[0];
        let layer0_batches =
            &prepared.batches[plan0.batch_start..plan0.batch_start + plan0.batch_count];
        assert_eq!(
            layer0_batches,
            &[
                DrawBatch {
                    kind: PrimitiveKind::Shadow,
                    first_instance: 0,
                    count: 1,
                    texture_id: 0,
                },
                DrawBatch {
                    kind: PrimitiveKind::Quad,
                    first_instance: 0,
                    count: 2,
                    texture_id: 0,
                },
                DrawBatch {
                    kind: PrimitiveKind::MonoSprite,
                    first_instance: 0,
                    count: 2,
                    texture_id: 10,
                },
                DrawBatch {
                    kind: PrimitiveKind::MonoSprite,
                    first_instance: 2,
                    count: 1,
                    texture_id: 20,
                },
                DrawBatch {
                    kind: PrimitiveKind::Quad,
                    first_instance: 2,
                    count: 1,
                    texture_id: 0,
                },
                DrawBatch {
                    kind: PrimitiveKind::Layer,
                    first_instance: 0,
                    count: 1,
                    texture_id: 0,
                },
                DrawBatch {
                    kind: PrimitiveKind::Layer,
                    first_instance: 1,
                    count: 1,
                    texture_id: 0,
                },
                DrawBatch {
                    kind: PrimitiveKind::Path,
                    first_instance: 0,
                    count: 1,
                    texture_id: 0,
                },
            ]
        );

        // Path packing & vertex transform match `batch.clvr::packPathCoverage` + `transformPathVertices`:
        // mapped_bounds = [5*2+10=20, 6*2+20=32, 10*2=20, 10*2=20], placed at (0,0) -> offset=(-20,-32).
        assert_eq!(prepared.gpu_path_fills.len(), 1);
        assert_eq!(prepared.gpu_path_fills[0].piece_count, 3);
        assert_eq!(prepared.gpu_path_fills[0].coverage_layer, 0);
        assert_eq!(prepared.gpu_path_fills[0].coverage_offset, [-20.0, -32.0]);
        assert_eq!(prepared.path_draws.len(), 1);
        assert_eq!(prepared.path_draws[0].scissor, PxRect::new(0, 0, 20, 20));
        assert!(prepared.path_draws[0].even_odd);
        assert_eq!(prepared.path_draws[0].vertex_count, 3);
        assert_eq!(
            prepared.path_vertices_xy,
            vec![[0.0, 0.0], [20.0, 0.0], [10.0, 20.0]]
        );
        assert_eq!(prepared.path_texture_width, MINIMUM_PATH_TEXTURE_WIDTH);
        assert_eq!(prepared.path_texture_height, 20);
        assert_eq!(prepared.path_texture_layers, 1);
    }

    #[test]
    fn resize_edge_flags_match_wayland_and_reject_invalid_combinations() {
        let csd_clvr = include_str!("../../cuju-wayland/clever/src/csd.clvr");
        let wayland_sys = include_str!("../../cuju-wayland/src/sys.rs");

        // Parity with Wayland `csd.clvr` and `sys.rs` `xdg_toplevel::resize_edge` constants.
        assert_eq!(
            u64::from(resize_edge::NONE),
            parse_clvr_u64_const(csd_clvr, "XDG_RESIZE_EDGE_NONE")
        );
        assert_eq!(
            u64::from(resize_edge::NORTH),
            parse_clvr_u64_const(csd_clvr, "XDG_RESIZE_EDGE_TOP")
        );
        assert_eq!(
            u64::from(resize_edge::SOUTH),
            parse_clvr_u64_const(csd_clvr, "XDG_RESIZE_EDGE_BOTTOM")
        );
        assert_eq!(
            u64::from(resize_edge::WEST),
            parse_clvr_u64_const(csd_clvr, "XDG_RESIZE_EDGE_LEFT")
        );
        assert_eq!(
            u64::from(resize_edge::EAST),
            parse_clvr_u64_const(csd_clvr, "XDG_RESIZE_EDGE_RIGHT")
        );
        assert_eq!(
            u64::from(resize_edge::NORTH | resize_edge::WEST),
            parse_clvr_u64_const(csd_clvr, "XDG_RESIZE_EDGE_TOP_LEFT")
        );
        assert_eq!(
            u64::from(resize_edge::SOUTH | resize_edge::WEST),
            parse_clvr_u64_const(csd_clvr, "XDG_RESIZE_EDGE_BOTTOM_LEFT")
        );
        assert_eq!(
            u64::from(resize_edge::NORTH | resize_edge::EAST),
            parse_clvr_u64_const(csd_clvr, "XDG_RESIZE_EDGE_TOP_RIGHT")
        );
        assert_eq!(
            u64::from(resize_edge::SOUTH | resize_edge::EAST),
            parse_clvr_u64_const(csd_clvr, "XDG_RESIZE_EDGE_BOTTOM_RIGHT")
        );

        assert_eq!(
            u32::from(resize_edge::NONE),
            parse_rust_u32_const(wayland_sys, "XDG_TOPLEVEL_RESIZE_EDGE_NONE")
        );
        assert_eq!(
            u32::from(resize_edge::NORTH),
            parse_rust_u32_const(wayland_sys, "XDG_TOPLEVEL_RESIZE_EDGE_TOP")
        );
        assert_eq!(
            u32::from(resize_edge::SOUTH),
            parse_rust_u32_const(wayland_sys, "XDG_TOPLEVEL_RESIZE_EDGE_BOTTOM")
        );
        assert_eq!(
            u32::from(resize_edge::WEST),
            parse_rust_u32_const(wayland_sys, "XDG_TOPLEVEL_RESIZE_EDGE_LEFT")
        );
        assert_eq!(
            u32::from(resize_edge::EAST),
            parse_rust_u32_const(wayland_sys, "XDG_TOPLEVEL_RESIZE_EDGE_RIGHT")
        );

        // Exhaustively verify all 256 possible u8 values: only the 8 valid directions return Some.
        let valid_cases = [
            (resize_edge::WEST, wm::SC_SIZE + 1),  // WMSZ_LEFT
            (resize_edge::EAST, wm::SC_SIZE + 2),  // WMSZ_RIGHT
            (resize_edge::NORTH, wm::SC_SIZE + 3), // WMSZ_TOP
            (resize_edge::NORTH | resize_edge::WEST, wm::SC_SIZE + 4), // WMSZ_TOPLEFT
            (resize_edge::NORTH | resize_edge::EAST, wm::SC_SIZE + 5), // WMSZ_TOPRIGHT
            (resize_edge::SOUTH, wm::SC_SIZE + 6), // WMSZ_BOTTOM
            (resize_edge::SOUTH | resize_edge::WEST, wm::SC_SIZE + 7), // WMSZ_BOTTOMLEFT
            (resize_edge::SOUTH | resize_edge::EAST, wm::SC_SIZE + 8), // WMSZ_BOTTOMRIGHT
        ];
        for raw_flags in 0u8..=u8::MAX {
            let expected = valid_cases
                .iter()
                .find_map(|&(flags, sc)| (flags == raw_flags).then_some(sc));
            assert_eq!(
                edge_flags_to_sc_size(raw_flags),
                expected,
                "unexpected SC_SIZE mapping for edge_flags=0x{raw_flags:02X}"
            );
        }
    }
}
