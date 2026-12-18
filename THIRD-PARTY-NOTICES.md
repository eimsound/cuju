# Third-Party Notices

Cuju's own code is licensed under the MIT License ([`LICENSE`](LICENSE)). This file lists the
material in, or built into, Cuju that is not Cuju's own, under the license that material
carries. Nothing here relicenses third-party material under the MIT License.

This file is an inventory for the source preview, kept by the maintainers. It is not legal
advice. Where provenance is not recorded, the entry says so instead of guessing.

There are two ways Cuju is distributed, and they carry different material:

- **Source** (this repository). Sections 1 and 2 apply.
- **Binaries** (a `libcuju_host` library, the `cuju` CLI, or an application built with
  Cuju). These contain code compiled from sources outside this repository as well. Section 3
  lists them and how to gather their notices.

## 1. Third-party material in this repository

### 1.1 Shaders derived from Fuju, and their translations (Apache License 2.0)

| Files | `shaders/wgsl/cuju.wgsl`, `shaders/wgsl/storage.wgsl` |
|---|---|
| Upstream | Fuju, <https://github.com/eimsound/Fuju>, `shaders/wgsl/Fuju.wgsl` and `shaders/wgsl/Fuju.storage.wgsl`; Fuju's NOTICE reads "Fuju / Copyright 2026 Tryanks". The Fuju revision they were taken from is not recorded. |
| License | Apache-2.0 ([`LICENSES/Apache-2.0.txt`](LICENSES/Apache-2.0.txt)); Fuju's NOTICE is reproduced in [`NOTICE`](NOTICE). Each file carries an `SPDX-License-Identifier: Apache-2.0` header with a source and modification notice. |
| Changes | Modified for Cuju by the Cuju contributors. Compared with Fuju at commit `98ecbcf`: `storage.wgsl` has rewritten comments and otherwise the same code apart from whitespace; `cuju.wgsl` has rewritten comments, adds the helper function `quad_split_boxes` and the `quad_frame_vertex`, `quad_interior_vertex` and `simple_quad_*` entry points, has no path paint/blur pass and no video conversion pass, and differs in other places. The header of each file lists these differences; they are observed against that one commit and are not a change history. |
| Built into | The shader code the build scripts generate from these files: SPIR-V embedded by `cuju-vulkan` (which `cuju-android` uses), HLSL source embedded by `cuju-windows` together with HLSL bytecode when `fxc.exe` is available at build time, and Metal source embedded by `cuju-macos` and `cuju-ios` together with a Metal library when the Metal toolchain is available at build time. The generated code does not keep the files' comments. |

Evidence: of the 520 distinct non-comment code lines in `cuju.wgsl` (whitespace normalized,
lines shorter than eight characters ignored), 429 also appear in `Fuju.wgsl` at `98ecbcf`, and
47 of its 52 functions have the name of a `Fuju.wgsl` function; `storage.wgsl`'s code matches
`Fuju.storage.wgsl` apart from whitespace; and, as observed against Cuju's pre-reset development
history before the clean initial public commit, the Fuju files were older in their repository's
history than the Cuju files were in Cuju's. Cuju therefore treats these two files, and the
shaders generated from them, as derived from Fuju and keeps them under Apache-2.0, not MIT.

#### Clever translations in the CPU reference renderer

`native/cuju-testing/src/software_renderer/` is a CPU renderer described as line-for-line
equivalent to `cuju.wgsl`; its per-pixel math is in the Clever files of
`native/cuju-testing/clever/src/software_renderer/`. Comparing their functions with those of
`cuju.wgsl` by name and body identified these translations (WGSL to Clever, adapted to a CPU
renderer by the Cuju contributors):

| File | Translated from `cuju.wgsl` |
|---|---|
| `sdf.clvr` | `rounded_rect_sdf`, `rounded_rect_sdf_impl`, `quarter_ellipse_sdf`, `pick_corner_radius`, `clip_coverage` |
| `quad.clvr` | `map_quad`, `shade_quad`, the per-pixel work of `quad_fragment` |
| `shadow.clvr` | `erf_approx`, `band_coverage`, `row_coverage`, `blurred_rounded_rect`, `map_shadow`, the per-pixel work of `shadow_fragment` |
| `underline.clvr` | `map_underline`, the per-pixel work of `underline_fragment` |
| `sprite.clvr` | `sample_mask`, the bounds and corner-radius scaling of `map_poly_sprite`, the per-pixel work of `mono_sprite_fragment` and `poly_sprite_fragment` |
| `composite.clvr` | the per-pixel work of `composite_fragment`, `blur_fragment`, `downsample_fragment` |
| `path.clvr` | the per-pixel work of `path_fragment` |
| `geometry.clvr` | `checked_clip`, `is_identity`, `keeps_texels`, `map_rect` |
| `color.clvr` | `premultiply` |

These translated portions are modified Apache-2.0 material and stay under Apache-2.0. Each of
these files carries an `SPDX-License-Identifier: MIT AND Apache-2.0` header naming its Apache-2.0
portions; the remaining Cuju-written code in those files—outside the WGSL translations listed
above and the Fuju C# ports listed in section 1.5 for `composite.clvr` and `path.clvr`—is offered
under the MIT License. In addition to those two files, `scene.clvr` and the Rust orchestration
files `native/cuju-testing/src/software_renderer/{mod,frame,composite}.rs` contain ports of Fuju's
C# CPU renderer, target pool, frame/blur orchestration and path-packing code (section 1.5, without
WGSL translations). `mod.rs` carries its own notice and points to sections 1.1 and 1.5.
`math.clvr` and `damage.clvr` were audited against Fuju and contain neither translated `cuju.wgsl`
functions nor ported Fuju C# code (section 2).

#### Crate licenses

Cuju's own code is MIT, and the workspace's `license` is `"MIT"`. The crates that contain
Apache-2.0 material from section 1.1 or section 1.5 declare `license = "MIT AND Apache-2.0"`
instead, as a component-level exception: `cuju-vulkan`, `cuju-windows`, `cuju-macos` and
`cuju-ios` (which embed the generated shaders and port blur/path-packing code), `cuju-testing`
(which compiles in the Clever translations and CPU rasterizer/packing ports), `cuju-android`
(which ports Fuju's `fonts.xml` parser in section 1.5), and `cuju-wayland` (which ports Fuju's
Wayland clipboard offer-tracking state machine in section 1.5). The `AND` says that the crate
contains material under both licenses; it does not relicense Cuju's own code in those crates,
which stays MIT. Crates that only link these crates (for example `cuju-host`, `cuju-runner`,
`cuju-cli`) keep `"MIT"` for their own source; binaries built from them still contain the
material (section 3.5).

### 1.2 Wayland protocol description (MIT-style license)

| File | `native/cuju-wayland/protocols/ext-background-effect-v1.xml` |
|---|---|
| Upstream | wayland-protocols, <https://gitlab.freedesktop.org/wayland/wayland-protocols> (`ext-background-effect-v1`) |
| License | The permission notice in the file's `<copyright>` element (Copyright (C) 2015 Martin Gräßlin, (C) 2015 Marco Martin, (C) 2020 Vlad Zahorodnii, (C) 2024 Xaver Hugl). Keep that element intact in every copy. |
| Built into | `cuju-wayland`, through the C code `wayland-scanner` generates from it (section 3.3) |

Its text is identical to the copy Fuju vendors; the upstream it comes from is
wayland-protocols, not Fuju. Which wayland-protocols release it was taken from is not
recorded.

### 1.3 Unicode character property data (Unicode License v3)

| Files | `src/core/text/unicode/bidi_data.clvr`, `grapheme_data.clvr`, `line_break_data.clvr` (and the combining-mark / width codepoint ranges in `src/core/text/unicode/advance.clvr` and mirrored in `web/src/dom_paint_sink/glyph_metrics.js`) |
|---|---|
| Upstream | The Unicode Character Database, <https://www.unicode.org/ucd/> |
| License | Unicode-3.0 ([`LICENSES/Unicode-3.0.txt`](LICENSES/Unicode-3.0.txt)) |

These hand-maintained Clever tables encode Unicode character properties (`Bidi_Class`,
`Grapheme_Cluster_Break`, `Extended_Pictographic`, `Indic_Conjunct_Break`, `Line_Break`).
The Unicode version and the UCD files they follow are not recorded. The Unicode License v3
notice is included as a precaution, on the assumption that the property values come from
the UCD.

### 1.4 WinUI 3 design values (MIT License, Microsoft), included as a precaution

| Files | `src/core/ui/scrollbar/style.clvr`: the scrollbar metrics and timing (the `SCROLLBAR_*` constants other than `SCROLLBAR_PAGE_FRACTION`). `src/core/ui/scrollbar/paint.clvr`: the light and dark scrollbar colors (`sbDefaultThumbColor`, `sbDefaultThumbDisabledColor`, `sbDefaultTrackColor`, `sbDefaultArrowHoverColor`, `sbDefaultArrowPressedColor`). `native/cuju-windows/src/material.rs`: the popup Acrylic tint color, tint opacity and luminosity opacity (`PopupAcrylicParams::for_theme`). Precautionary design-constant matches: `src/headless/collections/grid_view.clvr` and `src/headless/collections/grid_view_tile.clvr` (8 default tile and selection-badge dimensions) and `src/headless/collections/chrome.clvr` (disabled and on-accent default colors). |
|---|---|
| Upstream | microsoft-ui-xaml (WinUI 3 theme resources), <https://github.com/microsoft/microsoft-ui-xaml>. Whether Cuju took these values from microsoft-ui-xaml, from Fuju or from elsewhere, and from which revision, is not recorded. |
| License | MIT, Copyright (c) Microsoft Corporation ([`LICENSES/microsoft-ui-xaml.MIT.txt`](LICENSES/microsoft-ui-xaml.MIT.txt)) |

Evidence: these values are equal to values that Fuju, at commit `98ecbcf`, attributes to
WinUI's theme resources (`ScrollBar_themeresources.xaml`, `Common_themeresources_any.xaml`,
`AcrylicBrush_themeresources.xaml`): the scrollbar metrics, timing and colors in
`src/Fuju/Layout/ScrollBar.cs` (the arrow hover color through
`src/Fuju/Theming/ThemeTokens.cs`, the track radius in the scroll bar row of
`src/Fuju.Fluent/Theming/FluentTokens.md`), and the Acrylic tint values in that
`FluentTokens.md`. `style.clvr` labels its constants "Fuju / WinUI 3 Fluent".
`SCROLLBAR_PAGE_FRACTION` equals Fuju's `Scroller.PageFraction`, which Fuju does not attribute
to WinUI. As an additional precaution, `src/headless/collections/grid_view.clvr` and
`src/headless/collections/grid_view_tile.clvr` match 8 `GridViewStyles` dimensions in Fuju's
`src/Fuju/Controls/GridView.cs` (`DefaultItemWidth = 160`, `DefaultItemHeight = 120`,
`DefaultSpacing = 8`, `SelectionBorderThickness = 2`, `SelectionBadgeSize = 18`,
`SelectionBadgeCornerRadius = 2`, `SelectionBadgeMargin = 4`, `CheckmarkSize = 12`), and
`src/headless/collections/chrome.clvr` matches WinUI-attributed disabled and on-accent colors
in Fuju's `src/Fuju/Theming/ThemeTokens.cs` (`AccentDisabled`, `OnAccent`, `OnAccentDisabled`)
after ARGB-to-RGBA conversion; noting these matching numeric design constants is a precaution
and does not establish a code port. Fuju's `THIRD-PARTY-NOTICES` (line 5043 at that commit)
lists "WinUI 3 theme resources (microsoft-ui-xaml)" at microsoft-ui-xaml commit
`104537a2afa95b43b5b1346036dcfed392e3c8f4` under the MIT License; that is the commit Fuju
records, not one recorded for Cuju. The high-contrast colors in `paint.clvr` are not among the
values compared (Fuju uses system color roles there). Whether these values are material that
needs this notice is not established; the notice is included as a precaution, and the code
around the values stays under Cuju's MIT License. The license text in `LICENSES/` is Fuju's
copy, `tools/licenses/texts/microsoft-ui-xaml.LICENSE` at `98ecbcf`, without its four-space
indentation.

### 1.5 Other code ported from Fuju (Apache License 2.0)

A cross-language provenance audit against Fuju (<https://github.com/eimsound/Fuju>, checked at
commit `98ecbcf`; Fuju's NOTICE reads "Fuju / Copyright 2026 Tryanks") identified the following
Rust and Clever functions ported from Fuju's C# sources. These ported portions are modified
Apache-2.0 material (`LICENSES/Apache-2.0.txt`, Fuju's NOTICE reproduced in [`NOTICE`](NOTICE))
and stay under Apache-2.0. Each file carries an `SPDX-License-Identifier: MIT AND Apache-2.0`
header with a source and modification notice naming its Apache-2.0 functions; the remaining
Cuju-written code in each file (outside the ported functions listed below and the WGSL
translations of section 1.1 in `composite.clvr` and `path.clvr`) is offered under Cuju's MIT
License.

| File | Ported portions | Upstream in Fuju (observed at `98ecbcf`) |
|---|---|---|
| `native/cuju-vulkan/clever/src/blur.clvr` | `computeBlurTaps` (`MAX_BLUR_TAPS = 32`, `MAX_BLUR_RADIUS = 62`, 3σ paired linear-sampling Gaussian kernel) | `BlurTaps` in `src/Fuju.Apple/Metal/MetalRenderer.cs` and `src/Shared/Wgpu/WgpuRenderer.cs` |
| `native/cuju-vulkan/clever/src/batch.clvr` | Path coverage shelf packer & vertex transform (`MIN_PATH_TEX_WIDTH = 256`, `MAX_PATH_LAYERS = 64`, `coveragePackerNew`, `coveragePackerPlace`, `packPathCoverage`, `transformPathVertices`); draw-order rank & multi-kind batch merge (`primKindRank`, `buildDrawBatches`) | `PathCoverageLayout` (`Build`, `TryPlace`, `Map`) in `src/Fuju/Graphics/PathCoverageLayout.cs`; `BatchAllKinds` in `src/Fuju/Graphics/Scene.cs` |
| `native/cuju-vulkan/src/renderer/composite_pass.rs` | Backdrop blur downsample schedule (`factor` 1/2/4/8), variance-adjusted sigma, and pass setup (`BlurPlan::new`, `encode_backdrop_blur`, `encode_blur_downsample`) | `EncodeBackdrop` / `EncodeBlurredRegion` in `src/Shared/Wgpu/WgpuRenderer.cs` |
| `native/cuju-vulkan/src/renderer/targets.rs` | Pooled offscreen target allocation, exact-size reuse, and idle eviction (`TARGET_GRANULARITY = 64`, `TARGET_IDLE_FRAMES = 120`, `acquire_pooled_target`, `release_frame_pooled_targets`, `round_up_granularity`) | `AcquireTarget` / `ReleaseTargets` in `src/Shared/Wgpu/WgpuRenderer.cs` |
| `native/cuju-testing/clever/src/software_renderer/composite.clvr` | Backdrop blur planning & Gaussian tap generator (`backdropDownsampleFactor`, `backdropReducedSigma`, `planBackdropBlurImpl`, `computeBlurTapsImpl`), in addition to the WGSL translations of 1.1 | `BlurRegion` and `BlurTaps` in `src/Fuju.Testing/Rendering/SoftwareRenderer.cs` (and `WgpuRenderer.cs`) |
| `native/cuju-testing/clever/src/software_renderer/path.clvr` | 4× MSAA CPU triangle rasterizer (`sampleOffsetX`, `sampleOffsetY`, `snapFixed256X`, `edgeInside`, `addTriangleWinding`, `rasterizePathDrawImpl`), in addition to the WGSL translation of 1.1 | `s_sampleX`, `s_sampleY`, `Snap`, `Inside`, `AddTriangle` and `RasterizePaths` in `src/Fuju.Testing/Rendering/SoftwareRenderer.cs` |
| `native/cuju-testing/clever/src/software_renderer/scene.clvr` | Path coverage shelf packer & vertex transform (`MIN_PATH_TEX_WIDTH = 256`, `MAX_PATH_LAYERS = 64`, `layoutPathsImpl`); draw-order rank & batch merge (`kindRank`, `buildBatchesImpl`) | `PathCoverageLayout` in `src/Fuju/Graphics/PathCoverageLayout.cs`; `BatchAllKinds` in `src/Fuju/Graphics/Scene.cs` |
| `native/cuju-testing/src/software_renderer/mod.rs` | CPU target pool (`TARGET_GRANULARITY = 64`, `acquire_pooled_target` rounding/clamping/first-unused exact-size match, `release_pooled_targets`) | `AcquireTarget` / `ReleaseTargets` in `src/Fuju.Testing/Rendering/SoftwareRenderer.cs` |
| `native/cuju-testing/src/software_renderer/frame.rs` | Frame execution orchestration in `draw_prepared` (path rasterization, bottom-up offscreen layer loop `(1..layer_count).rev()`, layer-0 full or per-damage-rect clip/clear/scissor dispatch, target release) | `DrawScene` / `DrawLayerZero` in `src/Fuju.Testing/Rendering/SoftwareRenderer.cs` |
| `native/cuju-testing/src/software_renderer/composite.rs` | Backdrop blur pass orchestration (`draw_layer_composite` backdrop dispatch, `execute_backdrop_blur` optional `factor > 1` downsample + H/V pooled blur passes) | `BlurBackdrop` / `BlurRegion` in `src/Fuju.Testing/Rendering/SoftwareRenderer.cs` |
| `native/cuju-windows/src/shaders.rs` | `BlurUniforms::gaussian_taps`, `TARGET_GRANULARITY = 64`, `round_up_granularity`, `PreparedScene::layout_paths` (`MINIMUM_PATH_TEXTURE_WIDTH = 256`, `MAXIMUM_PATH_LAYERS = 64`), `PrimitiveKind::rank` and batching | `D3D11Renderer.BlurTaps` / `AcquireTarget` (`src/Fuju.Windows/Direct3D/D3D11Renderer.cs`), `PathCoverageLayout.cs`, `Scene.cs` |
| `native/cuju-windows/src/d3d11.rs` | Backdrop blur downsample schedule & reduced-sigma pass setup in `encode_backdrop_blur`; 64px-granularity pooled target allocation and reuse in `acquire_pooled_target` / `release_all_pooled_targets` (without 120-frame eviction) | `D3D11Renderer.DrawBackdrop` / `DrawBlurredRegion` and `AcquireTarget` / `ReleaseTargets` (`src/Fuju.Windows/Direct3D/D3D11Renderer.cs`) |
| `native/cuju-macos/src/shaders.rs` | `compute_blur_taps`, `PreparedScene::pack_paths` (`MINIMUM_PATH_TEXTURE_WIDTH = 256`, `MAXIMUM_PATH_LAYERS = 64`), `PrimitiveKind::rank` and batching | `MetalRenderer.BlurTaps` (`src/Fuju.Apple/Metal/MetalRenderer.cs`), `PathCoverageLayout.cs`, `Scene.cs` |
| `native/cuju-macos/src/metal.rs` | Backdrop blur downsample schedule & reduced-sigma pass setup in `encode_backdrop_blur`; 64px-granularity target pool with 120-frame idle eviction (`TARGET_GRANULARITY`, `TARGET_IDLE_FRAMES`, `acquire_pooled_target`, `release_pooled_targets`) | `MetalRenderer.EncodeBackdrop` / `EncodeBlurredRegion` and `AcquireTarget` / `ReleaseTargets` (`src/Fuju.Apple/Metal/MetalRenderer.cs`) |
| `native/cuju-ios/src/shaders.rs` | `compute_blur_taps`, `TARGET_GRANULARITY = 64`, `TARGET_IDLE_FRAMES = 120`, `align_target_dim`, `PreparedScene::layout_paths` (`MIN_PATH_TEXTURE_WIDTH = 256`, `MAX_PATH_LAYERS = 64`), `PrimitiveKind::rank` and batching | `MetalRenderer.BlurTaps` / `AcquireTarget` (`src/Fuju.Apple/Metal/MetalRenderer.cs`), `PathCoverageLayout.cs`, `Scene.cs` |
| `native/cuju-ios/src/metal.rs` | Backdrop blur downsample schedule & reduced-sigma pass setup in `encode_backdrop_blur_passes`; 64px-granularity target pool with 120-frame idle eviction (`acquire_pooled_target`, `release_all_pooled_targets`) | `MetalRenderer.EncodeBackdrop` / `EncodeBlurredRegion` and `AcquireTarget` / `ReleaseTargets` (`src/Fuju.Apple/Metal/MetalRenderer.cs`) |
| `native/cuju-android/src/fonts_xml.rs` | Zero-dependency Android `fonts.xml` / `font_fallback.xml` / `fonts_customization.xml` parser (`DEFAULT_ANDROID_FONT_DIRS`, `DEFAULT_ANDROID_FONT_XML_FILES`, `AndroidFontsCatalog::parse_xml_with_exists`, `resolve_font_path`, `find_tag_end`, `read_tag_name`, `get_attribute` and `<family>`/`<font>`/`<alias>` data structures) | `AndroidFontsXml` in `src/Fuju.Android/Typography/AndroidFontsXml.cs` |
| `native/cuju-wayland/src/clipboard.rs` | `TEXT_MIME_TYPES` preference array and `WaylandClipboard` offer-bitmask state machine (`offers`, `selection_types`, `on_data_offer`, `on_offer_mime`, `on_selection`, `on_dnd_enter`, `trailing_zeros()` MIME selection in `get_text`, `destroy_offer`, `destroy_source`, version-checked `destroy`) | `WaylandClipboard` in `src/Fuju.Linux/Wayland/WaylandClipboard.cs` |
| `src/core/layout/relative.clvr` | Linear edge expressions (`RelativeEdgeExpr`, `relEdgeShift`, `relEdgeMidpoint`, `relEdgeEval`), adjacency-list Kahn topological sort (`RelGraph`, `relAddUniqueDep`, `relCollectDeps`, `relBuildGraph`, `relReleaseDependents`, `relSolveOrder`), anchor precedence (`relPlaceOnAxis`), and axis constraint solver (`relResolveAxis`) | `RelativePanelLayout` in `src/Fuju/Layout/RelativePanelLayout.cs` |
| `src/core/text/edit/document_edit.clvr` | `textDocRecordUndo` (3-way edit coalescing for `Typing`, `DeleteBackward` and `DeleteForward` with 500-entry limit) | `UndoHistory.Record` in `src/Fuju/Controls/UndoHistory.cs` |
| `src/core/text/edit/line_bytes.clvr` | `taBytesStartsWord` word-boundary coalescing predicate | `UndoHistory.StartsWord` in `src/Fuju/Controls/UndoHistory.cs` |

The crates containing these files declare `license = "MIT AND Apache-2.0"` (`cuju-vulkan`,
`cuju-windows`, `cuju-macos`, `cuju-ios`, `cuju-testing`, `cuju-android`, `cuju-wayland`; see
"Crate licenses" in 1.1).

## 2. Audited independent implementations and other references

This section records the cross-language provenance audit results for modules that name another
project as a behavioral, layout or architectural reference, and were found to be independent
implementations (not copied, translated or ported). Anything later found to be copied, translated
or ported moves to section 1 with its upstream's notice.

- **Fuju (commit `98ecbcf`) and Tryanks.Fuju.NativeWeb (commit `be51db8`)** (both Apache-2.0).
  All confirmed direct, translated or ported code from Fuju is listed in sections 1.1 and 1.5.
  The following areas were compared cross-language (Clever, Rust and JavaScript against Fuju's C#
  and JavaScript sources) and verified as independent or behavioral-parity-only implementations:
  - **`native/cuju-platform`** (`src/scene/`, `clever/src/atlas.clvr`, `src/glyph_atlas/`,
    `src/protocol/`, `src/effect/`): audited against `Fuju/src/Fuju/Graphics/` and
    `Fuju/src/Shared/`. `src/scene/primitives.rs` and `src/scene/layout.rs` declare the C-layout
    POD structs matching the GPU wire/SSBO contract of the shaders in 1.1 with no ported
    executable code; glyph atlas packing, protocols and effect codecs are independent Rust/Clever.
  - **`native/cuju-vulkan` (files outside 1.5), `native/cuju-testing/clever/src/software_renderer/{math,damage}.clvr`, and `native/cuju-{windows,macos,ios}/src/damage.rs`**:
    audited against `Fuju/src/Shared/Wgpu/`, `Fuju/src/Fuju/Graphics/DamageTracker.cs`,
    `Fuju/src/Fuju.Windows/Direct3D/`, `Fuju/src/Fuju.Apple/Metal/`, and
    `Fuju/src/Fuju.Testing/Rendering/SoftwareRenderer.cs`. Remaining Vulkan/D3D11/Metal device,
    swapchain, pipeline, descriptor, command-buffer, texture, mipmap and readback code is
    independent Rust. `software_renderer/math.clvr` is an original `@noabort` IEEE-754 and Taylor
    polynomial math module. The damage planners use independent rectangle-list architectures (not
    Fuju's 64×64 tile-hash grid in `DamageTracker.cs`): the ring-buffer GPU planners
    (`cuju-vulkan/clever/src/damage.clvr`, `cuju-macos/src/damage.rs`, `cuju-ios/src/damage.rs`)
    track per-frame damage history across swapchain/drawable ages and share only the 16-rectangle
    cap, 85% full-redraw fallback threshold, greedy minimum-overhead pair-merge heuristic, and the
    backdrop-blur reach margin matching section 1.5's downsample schedule; the CPU planner
    (`cuju-testing/clever/src/software_renderer/damage.clvr`) operates directly in-place on the
    supplied frame's damage rectangles without a history ring; and the Windows planner
    (`cuju-windows/src/damage.rs`) tracks flip-sequential back-buffer ages for `Present1` dirty
    rects, inflates backdrop-blur regions by `ceil(3 * sigma)` rather than the downsample-schedule
    margin, and falls back directly to a full-frame redraw when non-overlapping rectangles exceed
    16 rather than greedy pair-merging.
  - **`native/cuju-wayland` (outside `clipboard.rs` in 1.5 and `ext-background-effect-v1.xml` in 1.2), `native/cuju-services`, `native/cuju-windows` (outside 1.4/1.5), `native/cuju-macos` & `native/cuju-ios` (outside 1.5), and `native/cuju-android` (outside `fonts_xml.rs` in 1.5)**:
    audited against `Fuju/src/Fuju.{Linux,Windows,Apple,iOS,Android}` and `Fuju/src/Shared/`.
    Independent Rust/Clever platform shells, CSD/popup logic, `skrifa`/`harfrust`/`tiny-skia`
    typography and COLR rasterization, D-Bus portals, `accesskit` bridges, Win32/DWM/COM,
    AppKit/UIKit/Objective-C and Android NDK/JNI glue. `cuju-wayland/src/display/pointer.rs`
    uses GTK/Fuju's default pointer thresholds (`48.0` px/notch, `400` ms double-click, `5.0` px
    distance) for behavioral parity only.
  - **`src/` Clever UI core (outside 1.3, 1.4 and 1.5)**: audited `src/core/ui/scrollbar/`,
    `src/headless/collections/grid_view*.clvr`, `src/core/rich_text/`,
    `src/core/text/edit/{document,document_query,field,line_layout}.clvr`,
    `src/core/text/unicode/{bidi,grapheme,line_break}.clvr`, and `src/app/desktop/tray.clvr`
    against `Fuju/src/Fuju/`. Independent Clever implementations (immediate-mode retained
    slot-table state, UTF-8 byte-indexed copy-on-edit line storage with lazy prefix starts rather
    than Fuju's UTF-16 Fenwick-tree `ParagraphBuffer`, `@noabort` navigation/layout kernels with
    machine-checked `law` proofs, and independent UAX #9/#14/#29 engines) targeting behavioral
    parity only.
  - **`web/` JavaScript DOM runtime**: audited against `Tryanks.Fuju.NativeWeb` (commit
    `be51db8`: `fuju_nativeweb.lib.js`, `host/fuju.js`, `Presentation/*.cs`) and
    `Fuju/src/Fuju.Web` (`fuju_web.lib.js`, `host/fuju.js`). Independent zero-dependency ES
    module runtime built for CleverLang's raw Wasm ABI and Cuju's TLV `protocol/schema.toml`
    wire format; shares the high-level DOM-host architecture and conceptual `PaintOp` operation
    taxonomy with `Tryanks.Fuju.NativeWeb`, with no copied or translated JS/C# code.
- **WinUI 3 / Fluent design values.** Scrollbar geometry and timing, scrollbar colors,
  Acrylic tint defaults and hyperlink behavior are described as following WinUI 3. The
  scrollbar and Acrylic values found to equal WinUI values recorded by Fuju—along with
  precautionary matches for `GridView` tile/badge dimensions and collection chrome disabled /
  on-accent colors—are listed in 1.4. Hyperlink underline-on-hover behavior in
  `src/core/rich_text/paint.clvr` is behavioral parity only.
- **Unicode Standard Annexes** (UAX #9, #14, #29). The algorithms in
  `src/core/text/unicode/` implement these specifications independently in Clever.
- **Fonts.** None are shipped. Fonts are found on the user's system at run time (for example
  through fontconfig on Linux, the system font catalogs on Android, system fonts on Windows),
  and the font measurements behind `src/core/text/unicode/symbol_advance.clvr` do not record
  which fonts were measured.

## 3. Material compiled into binaries

A binary built from Cuju contains, besides Cuju's own code and section 1's material, the
components below. Each keeps its own license. A binary distribution needs the notices of the
components that are actually in that binary, which depend on the target platform and on
build options, so this file does not reproduce them all; it says where they come from.

### 3.1 Rust crates

`native/Cargo.lock` (the 15-crate workspace) pins every crates.io dependency; all come from
crates.io and none from git. The lockfile spans every target platform, so a given binary
contains a subset. `native/cuju-host-bridge/Cargo.lock` holds only Cuju's own crates.

To list the crates and licenses of one target:

```sh
cargo metadata --locked --format-version 1 \
  --manifest-path native/Cargo.toml \
  --filter-platform x86_64-unknown-linux-gnu
```

Each package's `license` (an SPDX expression) and `license_file` fields say what applies;
the license texts and copyright lines are in each crate's source package. Crates used only by
build scripts (for example `naga`, `cc`, `pkg-config`) or only by tests run on the build
machine and are not linked into the binary. A tool such as `cargo about` or `cargo deny` can
collect or check these from the lockfile.

### 3.2 Rust standard library

`core`, `alloc` and `std` are linked into every Rust library and executable: MIT OR Apache-2.0,
with parts under their own licenses (Unicode-3.0 among them). The complete notices are in
`share/doc/rust/COPYRIGHT-library.html` of the Rust toolchain used for the build.

### 3.3 Wayland protocol glue (Linux)

`cuju-wayland`'s build script runs `wayland-scanner` on these protocol descriptions and
compiles the generated C into the library: `xdg-shell`, `viewporter`, `fractional-scale-v1`,
`tablet-v2` (or `tablet-unstable-v2`), `cursor-shape-v1`, `xdg-decoration-unstable-v1`,
`text-input-unstable-v3` and `xdg-activation-v1` from the build machine's wayland-protocols
installation, and `ext-background-effect-v1` from this repository (1.2). Each description
carries its own MIT-style permission notice in its `<copyright>` element, and
`wayland-scanner` copies it into the generated code. A binary distribution should reproduce
those `<copyright>` blocks, taken from the wayland-protocols version used for the build.

### 3.4 Clever standard library and runtime

Native and WebAssembly builds compile Clever's standard library and runtime into the
program. CleverLang is licensed under Apache-2.0 WITH LLVM-exception. Its NOTICE states that,
under the LLVM Exceptions, the parts of the standard library or runtime that the compiler
embeds in a compiled program may be redistributed in that program without carrying its
license or notice, and that third-party material keeps its own license. It lists one such
item that a compiled program can contain:

> simdutf (MIT License, Copyright 2021 The simdutf authors): the UTF-8 classification tables
> of the Keiser-Lemire lookup algorithm, used in the standard library's vector UTF-8
> validator. A program that compiles in this validator contains material under simdutf's MIT
> license.

Two builds have been searched for the exact bytes of the three 16-entry lookup tables
`previousHigh`, `previousLow` and `currentHigh` of that validator (CleverLang 0.3.0,
`Clever/Prelude/text.clvr`, lines 298-301). A debug build of the Gallery's native static
library (`libcuju_app.a`, from a pre-reset preview build of Cuju compiled with the public
Clever 0.3.0 release) contains all three, so that build contains simdutf material. A raw byte
search of a Gallery WebAssembly module (`gallery.wasm`) found none of them verbatim; that does
not show that the material is absent, because a compiler may encode the tables differently. No
other build, target, build profile or application has been checked.
A binary distribution of Cuju or of an application built with it should therefore include
simdutf's notice, which is in CleverLang's `bench/utf8/NOTICE` and reads:

```text
Copyright 2021 The simdutf authors

Permission is hereby granted, free of charge, to any person obtaining a copy of
this software and associated documentation files (the "Software"), to deal in
the Software without restriction, including without limitation the rights to
use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of
the Software, and to permit persons to whom the Software is furnished to do so,
subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

Check the CleverLang release you build with for its current NOTICE.

### 3.5 Section 1 material

- **Fuju-derived shaders and ported code (1.1, 1.5).** The shader code generated from the WGSL
  shaders is embedded in every native library and application that renders on the GPU: SPIR-V
  through `cuju-vulkan` (on Linux and Android, where `cuju-android` uses `cuju-vulkan`), HLSL
  source and, when built with `fxc.exe`, HLSL bytecode through `cuju-windows`, and Metal source
  and, when built with the Metal toolchain, Metal libraries through `cuju-macos` and `cuju-ios`.
  Those renderer crates, `cuju-testing`, `cuju-android`, `cuju-wayland`, and Clever applications
  compiling `src/core/layout/relative.clvr` or `src/core/text/edit/{document_edit,line_bytes}.clvr`
  also compile in the Fuju-ported Rust and Clever functions of 1.5. `cuju-host` (and so
  `libcuju_host` on every platform), `cuju-runner` and `cuju-cli` depend on `cuju-testing`, so
  binaries built from them also compile in the Clever translations of 1.1 and ports of 1.5,
  unless a linker drops them as unused (which has not been checked). Any binary distribution
  that contains this material carries [`NOTICE`](NOTICE) and
  [`LICENSES/Apache-2.0.txt`](LICENSES/Apache-2.0.txt). The generated shaders and compiled
  objects do not keep the source files' header comments, so `NOTICE` is what carries their
  attribution.
- **Wayland protocol description (1.2).** `cuju-wayland` compiles the code `wayland-scanner`
  generates from it, together with the other protocol glue of 3.3, so a Linux binary carries
  the `<copyright>` blocks described in 1.2 and 3.3.
- **Unicode property tables (1.3).** They are part of Cuju's text engine and compiled into
  applications that use it, so a binary distribution also carries
  [`LICENSES/Unicode-3.0.txt`](LICENSES/Unicode-3.0.txt).
- **WinUI 3 design values (1.4).** The scrollbar values are compiled into applications that
  use Cuju's scrollbars, and the Acrylic values into `cuju-windows`, so, as a precaution, a
  binary distribution also carries
  [`LICENSES/microsoft-ui-xaml.MIT.txt`](LICENSES/microsoft-ui-xaml.MIT.txt).

### 3.6 Not included

- **System libraries** are linked dynamically or loaded at run time and are not shipped by a
  Cuju build: on Linux the Vulkan loader, `libwayland-client`, `libwayland-cursor`,
  `libxkbcommon`, `libfontconfig` and the C library; on other platforms their system
  frameworks. A distribution that bundles any of them takes on that library's license.
- **Build tools** (`clang`, `wasm-ld`, `wayland-scanner`, `pkg-config`, `fxc`, `xcrun`, the
  platform SDKs) run on the build machine; only their output is in the binary, and 3.3 covers
  the output with third-party content.
- **Optional companion tools** (`clever-hot-reload`, `clever-i18n`) are separate projects,
  not part of this repository, and are not covered by its `LICENSE`.

## 4. Keeping this file current

- When adding a file that was not written for Cuju (a protocol description, data table,
  shader, font, image or code from another project), add it to section 1 with its upstream,
  version or commit, license and notice, and add the license text under `LICENSES/` if it is
  not already there.
- When code is ported from another project, even into another language, record it in section
  1, not section 2.
- When section 1 material is translated or ported into another Cuju file (for example a
  `cuju.wgsl` function into Clever or Rust), give that file a source notice and an
  `SPDX-License-Identifier` header, list it in section 1 and `NOTICE`, and set its crate's
  `license` to `"MIT AND Apache-2.0"` (or the matching expression).
- Keep `rust-version` the same in `[workspace.package]` of `native/Cargo.toml`,
  `native/cuju-host-abi/Cargo.toml` and `native/cuju-host-bridge/Cargo.toml`, and raise it when
  the code starts to need a newer toolchain than the one verified there.
- After changing dependencies, regenerate the crate list of section 3.1 for each platform
  you distribute binaries for.
