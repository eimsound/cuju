# Cuju architecture

This page maps the Cuju repository for readers who want to inspect or modify the codebase. It describes the current source tree. The design history and ADRs live in [`.agents/docs/`](https://github.com/eimsound/cuju/tree/main/.agents/docs) (see [Design history](#9-design-history)).

## 1. What Cuju is

Cuju is a cross-platform UI framework. The UI engine is written in CleverLang (`.clvr`), a verified systems language that compiles to C11 or Wasm. Thin native shells written in Rust own windows, input, GPU presentation, fonts, images, and accessibility on each platform. Cuju uses neither `winit` nor `wgpu`, and on Linux it supports Wayland only without X11.

The core engine step transforms retained state and a batch of input events into binary output streams that describe what to draw, which platform commands to run, and how the accessibility tree changed. Hosts decode those streams and execute side effects. See [Frame protocol](#5-frame-protocol) for how the exported step ABI and generated native apps exchange frames.

## 2. Repository map

| Path | What lives there |
| --- | --- |
| `clever-toolchain`, `clever.toml` | Pinned Clever toolchain (`0.4.2`) and the root package `cuju` |
| `src/` | Clever UI engine where each directory is a module (see §4) |
| `tests/` | Standalone Clever smoke programs, one topic per file; files do not import each other |
| `examples/gallery/` | Interactive Gallery app (`cuju.gallery`) that exercises most of the engine |
| `cuju-i18n/` | `cuju.i18n` bridge package depending on a sibling `clever-i18n` checkout |
| `protocol/schema.toml` | Single source of truth for wire formats, opcodes, enums, and GPU record layouts |
| `shaders/wgsl/` | Shared WGSL shader sources (`cuju.wgsl` and `storage.wgsl`) translated at build time; derived from Fuju under Apache-2.0 (see [`THIRD-PARTY-NOTICES.md`](https://github.com/eimsound/cuju/blob/main/THIRD-PARTY-NOTICES.md)) |
| `native/` | Rust workspace with 15 crates (platform contract, renderers, platform shells, runner, host library, `cuju` CLI) plus standalone `cuju-host-bridge` |
| `web/` | Zero-dependency ES module runtime driving the browser DOM from the Wasm build |
| `docs/` | Bilingual Zensical user and contributor documentation |

Seven native crates also contain a `clever/src/` directory: `cuju-cli`, `cuju-platform`, `cuju-runner`, `cuju-services`, `cuju-testing`, `cuju-vulkan`, and `cuju-wayland`. Each directory holds pure logic written in Clever that `cuju-clever-build` compiles to C at build time and links into the crate.

## 3. Dependency direction

Dependencies point one way. Nothing in `src/` depends on an operating system, a GPU API, or the DOM.

```text
Clever modules and packages (an arrow means "depends on")

  basic ──▶ headless ──▶ core
  app ─────────────────▶ core
  cuju-i18n ──▶ cuju, clever-i18n
  apps, design systems (cuju-fluent) ──▶ cuju

Rust workspace (native/)

  cuju-vulkan, cuju-wayland, cuju-services,
  cuju-windows, cuju-ios                    ──▶ cuju-platform
  cuju-macos                                ──▶ cuju-platform, cuju-services
  cuju-android                              ──▶ cuju-platform, cuju-vulkan
  cuju-abi                                  ──▶ cuju-platform
  cuju-testing                              ──▶ cuju-platform, cuju-abi
  cuju-runner ──▶ cuju-abi, cuju-platform, cuju-services, cuju-testing,
                  plus the shell and renderer for the current target_os
  cuju-host   ──▶ cuju-runner, cuju-host-abi (exports the C ABI that Clever apps call)
  cuju-cli    ──▶ cuju-abi, cuju-platform, cuju-testing, cuju-host-abi
```

- `core` imports nothing outside itself, and `headless` and `app` do not import each other. `basic` reference controls and external design systems such as `cuju-fluent` build on the public API and never access private state.
- `cuju-platform` has no OS dependency. Each platform shell depends on it and implements its traits (`Platform`, `PlatformWindow`, `Renderer`, `TextSystem`, and related traits in `native/cuju-platform/src/traits.rs`).
- `cuju-runner` assembles the engine, services, and the shell for the current `target_os`. `cuju-host` exports that assembly as a C ABI (`cuju_host_*`, with symbol and artifact names defined once in `cuju-host-abi`). `cuju-host-bridge` is a small `#![no_std]` static library outside the workspace with its own `Cargo.lock` that loads the dynamic host library at run time. Linux uses it for hot reload, and the Windows, macOS, Android, and iOS packaging scripts also build it.
- Exact edges are declared in each `Cargo.toml`. The dependency guard (`scripts/verify.sh deps`, checked on both the workspace and `cuju-host-bridge`) rejects `winit`, `wgpu`, `x11`, `xcb`, `naga` outside build dependencies, `tokio`, and `zeno` in normal dependency trees.

## 4. The Clever engine (`src/`)

`src/lib.clvr` is the root facade: `import cuju.*` exports `core`, `headless`, and `app`. Every directory with submodules has a facade file of the same name containing only `public import` lines. Declarations shared between files inside a layer use `internal`.

| Module | Contents |
| --- | --- |
| `core/foundation/` | Scalars and bit casts, geometry, `Rect`, color, easing and springs, ID hashing |
| `core/protocol/` | Binary codecs for frame headers, input events, key codes, scene records, PaintSink operations, platform commands, and accessibility diffs |
| `core/layout/` | Constraints, stack and flex, grid, absolute, relative panel, viewbox, image fit |
| `core/tree/` | Retained tree: `arena/` (flat node arena, IDs, slot table), `memo/`, `a11y/` |
| `core/render/` | `scene/` (GPU scene), `paint_sink/` (semantic stream), `damage/`, `path/`, `atlas/`, text runs |
| `core/text/`, `core/text_area/`, `core/rich_text/` | Unicode (grapheme, line break, bidi), editing, multi-line text, rich text |
| `core/ui/` | The `Ui` type and runtime: frame begin and end, input routing, focus, popups, scrolling, `remember` slots, memo replay, `uiStepFast`, and `uiStepNaive` |
| `headless/` | Unstyled interaction state machines (`primitives/`), virtualized collections (`collections/`), design-system hooks (`design_system/`) |
| `app/` | App host glue (`host.clvr`), router, effects (`effect/`), platform services (`platform/`), desktop integration for menus, tray, drag and drop, and notifications (`desktop/`) |
| `basic/` | Reference controls, one widget family per file, imported separately with `import cuju.basic.*` |

UI views are methods in `impl Ui` blocks with receiver lambdas:

```clever
impl Ui {
  fun counter(&mut this, count: &mut I32) {
    row(Style(gap = 8.0f32)) {
      label("count", "Count: $count")
      val _ = button("inc", "+1") { count = count +% 1i32 }
    }
  }
}
```

Per-widget state that persists across frames lives in the `Ui` `SlotTable` via `remember*` helpers. Loops wrap dynamic items in `key(id) { ... }` for stable identity. In generated native apps, `cujuHostOpen` creates a fresh `UiRuntime` on startup and reload, and the reload branch saves only the application model via `onSave` wrapped with effect-session data (`src/app/host.clvr`, `src/app/effect/session.clvr`). As a result, `SlotTable` and other runtime widget state do not persist across hot reloads automatically unless the app serializes them explicitly. By contrast, Gallery explicitly serializes its `UiRuntime` and widget runtime state alongside the model in `examples/gallery/src/state_codec.clvr`.

## 5. Frame protocol

There are two frame protocols for connecting a Clever app to a host:

1. **Generated native application (`cujuHostOpen` in `src/app/host.clvr`, generated by `cuju new`).** `fun main(io: Io, host: &mut CujuHost): U8` drives the loop through `cap class CujuHost` (`cujuHostRun`, `cujuHostOpen`, `cujuHostNextFrame`, `cujuHostPresent`, and related helpers; `native/cuju-cli/src/codegen/starter.rs` renders the starter template). The application model, `UiRuntime`, and `EffectSession` stay inside Clever across frames instead of passing full state bytes back and forth on every frame. Each iteration polls the host for a `FrameHeader`, input event bytes, and effect event bytes, then presents a 64-byte `FrameHeader` and five output byte streams: GPU scene, PaintSink, platform commands (window, IME, cursor, and clipboard updates), accessibility diff, and effect commands.
2. **Exported step ABI (`cuju_step`, used by Gallery and pure-step hosts).** The entry file exports `cuju_init`, `cuju_step`, `cuju_save_state`, and `cuju_load_state` (see `examples/gallery/src/main.clvr`). `cuju-abi` compiles it with `clever c --trap=return` and `clever rust --trap=return`, and `cuju-runner` drives it. Each `cuju_step` call takes previous state bytes, input and viewport event bytes, and a render-mode word. It returns new state bytes, a 64-byte `FrameHeader`, and four output byte streams: GPU scene, PaintSink, platform commands (including IME and cursor commands), and accessibility diff.

- **Render mode.** Bits 0 to 1 pick the presentation backend (`0` for GPU scene, `1` for PaintSink). Bit `0x100` disables memoization, `0x200` disables patching, and `0x400` forces a full rebuild. Hosts set `0x400` on the first frame after hot reload or trap recovery. `CUJU_DISABLE_MEMO=1` and `CUJU_DISABLE_PATCH=1` set the first two bits from the environment.
- **FFI rules.** No raw floats cross the boundary; floats travel as `U32` bit patterns. Records in `Slice<Rec>` use only unsigned integer fields without padding. No enums, `Option`, `Result`, or function values cross either. All exports compile with `--trap=return`. When a call returns a non-zero trap code, the host calls `clv_reset()` and continues running.
- **Single source of truth.** Every opcode, enum value, header layout, and GPU record size is defined once in `protocol/schema.toml`. `native/cuju-platform/tests/protocol_parity.rs` and `web/tests/protocol_parity.test.mjs` verify Clever, Rust, JavaScript, and WGSL copies against it. Update `protocol/schema.toml` first, then make both parity tests pass.

## 6. Rendering

Widgets draw through one `Ui` API. The render mode chooses which output stream receives the draw calls:

- **GPU scene (native platforms).** Flat, 16-byte-aligned arrays (`Quad`, `Shadow`, `Underline`, `MonoSprite`, `PolySprite`, `LayerComposite`, `PathFill`), clip rectangles, path vertices, and damage rectangles. `cuju-platform` decodes them (`decode_scene`), and a `Renderer` draws them through Vulkan (`cuju-vulkan` on Linux and Android), Metal (`cuju-macos` and `cuju-ios`), Direct3D 11 (`cuju-windows`), or the CPU `SoftwareRenderer` in `cuju-testing`. Each backend's build script joins `shaders/wgsl/cuju.wgsl` and `storage.wgsl` and translates them with `naga` (a build dependency only) into SPIR-V, HLSL, or MSL. Renderers redraw only damaged regions when the swap chain allows partial presentation.
- **PaintSink (Web and inspector).** A retained semantic stream containing `BeginNode`, `EndNode`, `RetainNode`, `DropNode`, drawing operations, glyph spans, SVG paths, images, and native text-field placement. `web/src/dom_paint_sink/` turns that stream into real DOM nodes, CSS, inline `<svg>`, and native `<input>` or `<textarea>` controls rather than painting to one full-screen `<canvas>`.

Retained updates use three fallback tiers. When a subtree's inputs stay unchanged, memo replays its last output as a reused scene span or a `RetainNode`. When only appearance changes, patching updates the previous GPU records in place and reports exact damage rectangles. Otherwise the frame performs full measure, arrange, and paint. `uiStepFast` enables all three tiers, while `uiStepNaive` always rebuilds. Parity tests compare both paths.

- **Text.** Clever lays out text using the font metrics in `protocol/schema.toml` and emits glyph runs against virtual font textures (`src/core/render/text_run.clvr`). The host's `GlyphAtlas` (`cuju-platform`) and platform text system shape, rasterize, and upload real glyphs. Clever never calls back into the host mid-frame.
- **Accessibility.** The engine maintains a semantic tree and emits diffs. On Linux, `cuju-services` maps those diffs to AccessKit over AT-SPI. The experimental shells have partial adapters: Windows provides a placeholder UIA root without live fragment-tree exposure yet (`native/cuju-windows/src/accessibility.rs`), macOS maintains an in-process AccessKit mirror while full native `NSAccessibility` tree wiring is pending (`native/cuju-macos/src/accessibility.rs`), and iOS and Android provide experimental adapters. The Web runtime maps diffs to ARIA attributes.

## 7. Platforms

| Platform | Shell | Status |
| --- | --- | --- |
| Linux | `cuju-wayland`, `cuju-vulkan`, `cuju-services` | Supported |
| Web | `web/` runtime built with `cuju build --target web` | Supported |
| Windows | `cuju-windows` (Win32, D3D11, DirectWrite, WIC) | Experimental |
| macOS | `cuju-macos` (AppKit, Metal, Core Text, ImageIO) | Experimental |
| Android | `cuju-android` (SurfaceView, Vulkan) | Experimental |
| iOS | `cuju-ios` (UIKit, Metal, Core Text) | Experimental |

Platform status follows [`.agents/docs/release-verification.md`](https://github.com/eimsound/cuju/blob/main/.agents/docs/release-verification.md), which records the evidence for each label as of commit `d45ac77`. The four experimental shells were merged into `main` on 2026-12-16. On Linux, only their OS-independent unit tests run. Real-device test steps are documented in [Platform testing](platform-testing.md).

## 8. Building and testing

The `cuju` CLI (`native/cuju-cli`) wraps the build and test toolchains: `cuju new`, `cuju dev` (hot reload when the external `clever-hot-reload` tool is installed, `--hot-reload=false`, `--headless`), `cuju test` (`--parity`, `--prove`), `cuju build` (`--target web`, native targets), and `cuju doctor`. App metadata lives in `cuju.toml` next to `clever.toml`. Setup and quickstart steps are in [Quickstart](quickstart.md). Single-binary Linux linking, the hot-reload dynamic host library exception, and build-profile measurements are in [Native build](native-build.md).

Verification is layered:

| Layer | How |
| --- | --- |
| Integer and structural invariants | `law`, `requires`, `ensures`, and `@noabort`, verified with `clever prove` and `clever gate` |
| Float-heavy layout and retained tree | Property tests (`clever test`), `uiStepFast` versus `uiStepNaive` parity, golden layouts, and pixel comparison |
| Clever smokes | `tests/*.clvr` and module `smoke.clvr` files define `*Smoke()` entries returning `1` on success; run one with `clever run <file> <smokeFn>` |
| Rust | `cargo test --manifest-path native/Cargo.toml --workspace` and `cargo clippy ... -- -D warnings`; `SoftwareRenderer` and `llvmpipe` Vulkan output must agree within 1 per channel |
| Web | `npm --prefix web test` (Node.js 20+, `clang` for `wasm32`, `wasm-ld`) and `uv run --with playwright python web/tests/e2e_chromium.py` |

Practical testing notes:

- Wayland and headless-surface tests print `SKIPPED` and pass when their runtime environment is absent. In a direct `cargo test` run, set `CUJU_REQUIRE_WAYLAND=1 CUJU_REQUIRE_HEADLESS_SURFACE=1` to turn skips into failures. With `CUJU_VERIFY_STRICT=1`, `scripts/verify.sh` exports both variables inside its `test` step alongside `CUJU_REQUIRE_HOT_RELOAD=1`, requires `WAYLAND_DISPLAY` and `dbus-daemon` in `prereqs`, and fails on any skip notice including D-Bus skips.
- Files that import `cuju` pull in many transitive `law` definitions. Never run an unbounded `clever test <file>` on them because running 100 interpreter rounds per law can take hours. Pass `--law "<name>"` or `--n 1` and wrap the command in `timeout`.
- `scripts/verify.sh` runs the Linux core checks (`prereqs`, `fmt`, `check`, `smoke`, `deps`, `clippy`, `bridge`, `test`, `web`) with no sibling repositories. `.github/workflows/ci.yml` runs the same steps. Opt-in checks are documented in [`CONTRIBUTING.md`](https://github.com/eimsound/cuju/blob/main/CONTRIBUTING.md), and the release checklist is in [`release-verification.md`](https://github.com/eimsound/cuju/blob/main/.agents/docs/release-verification.md#7-current-release-checklist) §7.

## 9. Design history

The [`.agents/docs/`](https://github.com/eimsound/cuju/tree/main/.agents/docs) directory keeps the design records from the initial implementation, mostly written in Chinese:

- [`ARCHITECTURE.md`](https://github.com/eimsound/cuju/blob/main/.agents/docs/ARCHITECTURE.md) holds the original design specification, including code organization rules in §1.1 (file size, one concept per file, facades, `internal`) that still apply.
- [`ROADMAP.md`](https://github.com/eimsound/cuju/blob/main/.agents/docs/ROADMAP.md) documents project principles, non-goals, the phase plan, and ADR-001 through ADR-014 (omitting `winit` and `wgpu`, FFI constraints, dual presentation paths, retained update tiers, and the i18n package split).
- [`PLAN-PHASE0-1.md`](https://github.com/eimsound/cuju/blob/main/.agents/docs/PLAN-PHASE0-1.md) and [`STATUS.md`](https://github.com/eimsound/cuju/blob/main/.agents/docs/STATUS.md) record the historical task plan, review findings, and commit hashes.
- [`axiomatic-design.md`](https://github.com/eimsound/cuju/blob/main/.agents/docs/axiomatic-design.md) records the functional requirements, constraints, and layer boundaries enforced in code review.
