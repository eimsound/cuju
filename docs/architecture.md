# Cuju Architecture

A short map of how Cuju is put together, for people who want to read or change the code. It describes the tree as it is now. The longer design record, with the reasons behind each decision, is in [`.agents/docs/`](../.agents/docs/) (see [Design history](#9-design-history)).

## 1. What Cuju is

Cuju is a cross-platform UI framework. The UI engine is written in CleverLang (`.clvr`), a verified systems language that compiles to C11 or Wasm. Thin native shells written in Rust own windows, input, GPU presentation, fonts, images and accessibility on each platform. Cuju uses neither `winit` nor `wgpu`, and on Linux it supports Wayland only (no X11).

The engine is a pure function of state and input. Each frame it takes the previous state and a batch of input events and returns the next state plus byte streams that describe what to draw, which platform commands to run and how the accessibility tree changed. Hosts only decode those streams and act on them.

## 2. Repository map

| Path | What lives there |
|---|---|
| `clever-toolchain`, `clever.toml` | Pinned Clever toolchain (`0.3.0`) and the root package `cuju` |
| `src/` | The Clever engine. Each directory is a module (see §4). |
| `tests/` | Standalone Clever smoke programs, one topic per file. Files cannot import each other. |
| `examples/gallery/` | Interactive Gallery app (`cuju.gallery`) that exercises most of the engine |
| `cuju-i18n/` | `cuju.i18n` bridge package. Depends on a sibling `clever-i18n` checkout. |
| `protocol/schema.toml` | Single source of truth for wire formats, opcodes, enums and GPU primitive layouts |
| `shaders/wgsl/` | The WGSL shader sources, `cuju.wgsl` and `storage.wgsl`. Other shading languages are generated from them at build time. They are derived from Fuju and stay under Apache-2.0 (see [`THIRD-PARTY-NOTICES.md`](../THIRD-PARTY-NOTICES.md)). |
| `native/` | Rust workspace: platform contract, renderers, platform shells, runner, host library, `cuju` CLI |
| `web/` | Zero-dependency ES module runtime that drives the browser DOM from the Wasm build |
| `docs/` | Contributor and release documents |

Seven native crates also have a `clever/src/` directory: `cuju-cli`, `cuju-platform`, `cuju-runner`, `cuju-services`, `cuju-testing`, `cuju-vulkan` and `cuju-wayland`. It holds pure logic written in Clever, which `cuju-clever-build` compiles to C at build time and links into the crate.

## 3. Dependency direction

Dependencies point one way. Nothing in `src/` knows about an operating system, a GPU API or the DOM.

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

- `core` imports nothing outside itself, and `headless` and `app` do not import each other. `basic` (reference controls) and external design systems such as `cuju-fluent` sit on top of the public API and never reach into private state.
- `cuju-platform` has no OS dependency. Each platform shell depends on it and implements its traits (`Platform`, `PlatformWindow`, `Renderer`, `TextSystem`, …; see `native/cuju-platform/src/traits.rs`).
- `cuju-runner` assembles the engine, services and the shell for the current `target_os`. `cuju-host` exports that as a C ABI (`cuju_host_*`, with names and file names defined once in `cuju-host-abi`). `cuju-host-bridge` is a small static library that loads the dynamic host library at run time. It is excluded from the workspace and has its own `Cargo.lock`. Linux uses it for hot reload, and the Windows, macOS, Android and iOS packaging scripts build it too.
- The exact edges are in each `Cargo.toml`. The dependency guard (`scripts/verify.sh deps`, run on both the workspace and the bridge manifest) rejects `winit`, `wgpu`, `x11`, `xcb`, `naga` (allowed only as a build dependency), `tokio` and `zeno` in the normal dependency tree.

## 4. The Clever engine (`src/`)

`src/lib.clvr` is the root facade: `import cuju.*` brings in `core`, `headless` and `app`. Each directory with submodules has a facade file of the same name that contains only `public import` lines. Anything shared between files but not meant for users is `internal`.

| Module | Contents |
|---|---|
| `core/foundation/` | Scalars and bit casts, geometry, `Rect`, colour, easing and springs, ID hashing |
| `core/protocol/` | Binary codecs for frame headers, input events, key codes, scene records, PaintSink ops, platform commands and accessibility diffs |
| `core/layout/` | Constraints, stack/flex, grid, absolute, relative, viewbox, image fit |
| `core/tree/` | Retained tree: `arena/` (flat node arena, IDs, slot table), `memo/`, `a11y/` |
| `core/render/` | `scene/` (GPU scene), `paint_sink/` (semantic stream), `damage/`, `path/`, `atlas/`, text runs |
| `core/text/`, `core/text_area/`, `core/rich_text/` | Unicode (grapheme, line break, bidi), editing, multi-line text, rich text |
| `core/ui/` | The `Ui` type and runtime: frame begin/end, input routing, focus, popups, scrolling, `remember` slots, memo replay, `uiStepFast` / `uiStepNaive` |
| `headless/` | Unstyled interaction primitives (`primitives/`), virtualised collections (`collections/`), design-system hooks (`design_system/`) |
| `app/` | App host glue (`host.clvr`), router, effects (`effect/`), platform services (`platform/`), desktop integration such as menus, tray, drag and drop and notifications (`desktop/`) |
| `basic/` | Reference controls, one per file. Imported separately with `import cuju.basic.*`. |

UI code is written as methods in `impl Ui { … }` blocks with receiver lambdas, so containers read declaratively:

```clever
impl Ui {
  fun counter(&mut this, count: &mut I32) {
    row(Style(gap = 8.0f32)) {
      label("count", "Count: $count")
      button("inc", "+1") { count = count + 1i32 }
    }
  }
}
```

Per-widget state that must survive across frames and hot reloads lives in the `Ui` slot table (`remember*`). Loops use `key(id) { … }` for stable identity.

## 5. Frame protocol

There are two ways to hand a Clever app to a host:

1. **Pure Clever app (what `cuju new` generates).** `fun main(io: Io, host: &mut CujuHost)` runs the loop itself and calls the host library through `cap class CujuHost` in `src/app/host.clvr` (`cujuHostRun`, `cujuHostNextFrame`, `cujuHostPresent`, …). The starter template is rendered by `native/cuju-cli/src/codegen/starter.rs`.
2. **Exported ABI (the Gallery).** The entry file exports `cuju_init`, `cuju_step`, `cuju_save_state` and `cuju_load_state` (see `examples/gallery/src/main.clvr`). `cuju-abi` compiles it with `clever c --trap=return` / `clever rust --trap=return`, and `cuju-runner` drives it.

Either way, one frame is one call. Its input is the previous state bytes, a batch of input events and a render-mode word. Its outputs are a 64-byte `FrameHeader`, the new state, and four byte streams: GPU scene, PaintSink, platform commands and accessibility diff.

- **Render mode.** Bits 0–1 pick the presentation (`0` GPU scene, `1` PaintSink). `0x100` disables memo, `0x200` disables patching, and `0x400` forces a full rebuild. Hosts set `0x400` on the first frame after a hot reload or a trap recovery. `CUJU_DISABLE_MEMO=1` / `CUJU_DISABLE_PATCH=1` set the first two from the environment.
- **FFI rules.** No raw floats cross the boundary (they travel as `U32` bit patterns). Records in `Slice<Rec>` use only unsigned integer fields without padding. No enums, `Option`, `Result` or function values cross either. All exports are built with `--trap=return`. When a call returns a non-zero trap code, the host calls `clv_reset()` and keeps running.
- **Single source of truth.** Every opcode, enum value, header layout and primitive size is defined once in `protocol/schema.toml`. `native/cuju-platform/tests/protocol_parity.rs` and `web/tests/protocol_parity.test.mjs` check the Clever, Rust, JavaScript and WGSL copies against it. Change the schema first, then make those tests pass.

## 6. Rendering

Widgets draw through one API. The render mode decides which of two output streams it writes:

- **GPU scene** (native platforms). Flat, 16-byte-aligned primitive arrays (`Quad`, `Shadow`, `Underline`, `MonoSprite`, `PolySprite`, `LayerComposite`, `PathFill`), clip rectangles, path vertices and damage rectangles. `cuju-platform` decodes them (`decode_scene`) and a `Renderer` draws them: Vulkan (`cuju-vulkan`, Linux and Android), Metal (`cuju-macos`, `cuju-ios`), Direct3D 11 (`cuju-windows`), or the CPU `SoftwareRenderer` in `cuju-testing`. Each backend's build script joins `shaders/wgsl/cuju.wgsl` and `storage.wgsl` and parses them with `naga`, which is only a build dependency. `naga` then emits SPIR-V for Vulkan, HLSL for Direct3D 11 and MSL for Metal. Renderers redraw only the damaged region when the swap chain allows it.
- **PaintSink** (Web and the inspector). A retained semantic stream: `BeginNode` / `EndNode` / `RetainNode` / `DropNode`, drawing ops, glyph spans, SVG paths, images and native text-field placement. `web/src/dom_paint_sink/` turns it into real DOM, CSS, inline `<svg>` and native `<input>` / `<textarea>`. It never paints the page into one full-screen `<canvas>`.

Retained updates fall back in three tiers. If a subtree's inputs are unchanged, memo replays its last output, as a reused scene range or a `RetainNode`. If only appearance changed, a patch updates the previous primitives in place and reports precise damage. Otherwise the frame does a full measure, arrange and paint. `uiStepFast` uses all three tiers and `uiStepNaive` always rebuilds. Tests compare the two.

**Text.** Clever lays text out with the font metrics in `protocol/schema.toml` and emits glyph runs against virtual font textures (`src/core/render/text_run.clvr`). The host's `GlyphAtlas` (`cuju-platform`) and platform text system shape, rasterise and upload the real glyphs. Clever never calls back into the host in the middle of a frame.

**Accessibility.** The engine keeps a semantic tree and emits diffs. Native shells map them to AccessKit (AT-SPI on Linux, UIA on Windows, the platform adapters on macOS, iOS and Android). The Web runtime maps them to ARIA.

## 7. Platforms

| Platform | Shell | Status |
|---|---|---|
| Linux | `cuju-wayland` + `cuju-vulkan` + `cuju-services` | Supported |
| Web | `web/` runtime, built with `cuju build --target web` | Supported |
| Windows | `cuju-windows` (Win32, D3D11, DirectWrite, WIC) | Experimental |
| macOS | `cuju-macos` (AppKit, Metal, Core Text, ImageIO) | Experimental |
| Android | `cuju-android` (SurfaceView, Vulkan) | Experimental |
| iOS | `cuju-ios` (UIKit, Metal, Core Text) | Experimental |

Status follows [`.agents/docs/release-verification.md`](../.agents/docs/release-verification.md), which lists the evidence for each label as of `d45ac77`. The four experimental shells were developed on separate branches and merged into `main` on 2026-12-16. On Linux, only their OS-independent unit tests run. The real-device procedure for them is in [`platform-testing.md`](platform-testing.md).

## 8. Building and testing

The `cuju` CLI (`native/cuju-cli`) wraps the toolchains: `cuju new`, `cuju dev` (hot reload when the external `clever-hot-reload` tool is installed, `--hot-reload=false`, `--headless`), `cuju test` (including `--parity`), `cuju build` (`--target web`, native targets) and `cuju doctor`. App metadata lives in `cuju.toml` next to `clever.toml`. Setup and the quickstart are in [`README.md`](../README.md). The native build strategy (single static binary on Linux, a dynamic host library for hot reload) and the build-profile measurements are in [`native-build.zh-CN.md`](native-build.zh-CN.md) (Chinese).

Verification is layered:

| Layer | How |
|---|---|
| Integer and structural invariants | `law`, `requires` / `ensures` and `@noabort`, checked with `clever prove` and `clever gate` |
| Float-heavy layout and retained tree | Property tests (`clever test`), `uiStepFast == uiStepNaive` parity, golden layouts, pixel comparison |
| Clever smokes | `tests/*.clvr` and the modules' `smoke.clvr` files define `…Smoke()` entries that return `1` on success. Run one with `clever run <file> <smokeFn>`. |
| Rust | `cargo test --manifest-path native/Cargo.toml --workspace`, `cargo clippy … -- -D warnings`. `SoftwareRenderer` and `llvmpipe` Vulkan output must agree within 1 per channel. |
| Web | `npm --prefix web test` (Node, needs `clang` for `wasm32` and `wasm-ld`), `uv run --with playwright python web/tests/e2e_chromium.py` |

Practical notes:

- Wayland and headless-surface tests print `SKIPPED` and pass when the environment is missing. In a direct `cargo test` run, set `CUJU_REQUIRE_WAYLAND=1 CUJU_REQUIRE_HEADLESS_SURFACE=1` to make them fail instead. With `CUJU_VERIFY_STRICT=1`, `scripts/verify.sh` exports both inside its `test` step, together with `CUJU_REQUIRE_HOT_RELOAD=1` for the CLI end-to-end hot-reload step, which needs the external `clever-hot-reload`. Its `prereqs` step requires `WAYLAND_DISPLAY` and `dbus-daemon`, and its `test` step fails on any skip notice, the D-Bus ones included. Nothing needs to be exported by hand for this.
- Files that import `cuju` pull in many transitive `law`s. Do not run a bare `clever test <file>` on them: by default each law runs 100 rounds in the interpreter, which can take hours. Use `--law "<name>"` or `--n 1`, and always add a `timeout`.
- `scripts/verify.sh` runs the Linux core checks (format, check, smokes, dependency guard, clippy, bridge tests, workspace tests, Web). It needs no sibling repository. `.github/workflows/ci.yml` runs the same steps. Opt-in checks are in [`CONTRIBUTING.md`](../CONTRIBUTING.md), and the release checklist is in [`release-verification.md`](../.agents/docs/release-verification.md#7-current-release-checklist) §7.

## 9. Design history

The `.agents/docs/` folder keeps the design record from the first implementation run. It is mostly in Chinese.

- [`ARCHITECTURE.md`](../.agents/docs/ARCHITECTURE.md) is the original design specification. Its §1.1 holds the code organisation rules (file size, one concept per file, facades, `internal`), which still apply.
- [`ROADMAP.md`](../.agents/docs/ROADMAP.md) holds the principles, non-goals, phase plan and ADR-001 to ADR-014 (why no `winit`/`wgpu`, the FFI rules, the dual presentation path, the retained-update tiers, the i18n split and others).
- [`PLAN-PHASE0-1.md`](../.agents/docs/PLAN-PHASE0-1.md) and [`STATUS.md`](../.agents/docs/STATUS.md) are the historical task plan and ledger, with review findings and commit hashes.

[`.agents/docs/axiomatic-design.md`](../.agents/docs/axiomatic-design.md) records the functional requirements, constraints and layer boundaries that code review checks against.
