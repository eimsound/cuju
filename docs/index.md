# Cuju

Cuju is a cross-platform UI framework. Its declarative, retained UI engine is written in [CleverLang](https://github.com/cleverlang/cleverlang), and its native platform shells and GPU renderers are written in Rust. On Linux, Cuju talks to Wayland and Vulkan directly without `winit`, `wgpu`, or X11. The same Clever application also compiles to WebAssembly and runs in a browser, where the zero-dependency Web runtime draws it with DOM elements.

> **Public source preview.** Cuju has no published release, no package on crates.io or npm, and no API stability guarantee. Interfaces and wire formats may change between commits. Build Cuju from this source tree and depend on it by path.

## Architecture summary

Cuju uses two frame protocols. In both paths, the Clever engine emits binary output streams, and native hosts or the browser runtime decode those streams and run side effects:

- **Exported step ABI (`cuju_step`, used by Gallery and pure-step hosts).** Each call takes previous state bytes, input and viewport event bytes, and a render-mode word. It writes new state bytes, a 64-byte `FrameHeader`, and four output streams: GPU scene records, semantic PaintSink operations, platform commands for window, IME, and cursor updates, and accessibility diffs.
- **Generated native applications (`cujuHostOpen` in `src/app/host.clvr`).** Clever retains the application model, `UiRuntime`, and `EffectSession` across frames instead of passing full state bytes back and forth on every frame. Each frame polls the host for input and effect events and presents a 64-byte `FrameHeader` with five output streams: GPU scene records, PaintSink operations, platform commands, accessibility diffs, and effect commands.

```mermaid
flowchart LR
  subgraph App["CleverLang application"]
    UI["Ui tree, layout, state, and widgets (src/)"]
    HOSTCAP["CujuHost capability or exported ABI"]
  end

  subgraph Protocol["Single-source wire protocol (protocol/schema.toml)"]
    SCENE["GPU scene stream"]
    PAINT["Semantic PaintSink stream"]
    CMD["Platform commands and A11y diff"]
  end

  subgraph Native["Native Rust shells (native/)"]
    RUNNER["cuju-runner and cuju-host"]
    GPU["Vulkan, D3D11, Metal, or SoftwareRenderer"]
    OS["Wayland, Win32, AppKit, Android, or UIKit"]
    SVC["Text shaping, image decode, portals, AccessKit"]
  end

  subgraph Web["Browser runtime (web/)"]
    WASM["Clever Wasm32 module"]
    DOM["DomPaintSink (DOM, CSS, SVG, native inputs, ARIA)"]
  end

  UI --> HOSTCAP
  HOSTCAP --> SCENE
  HOSTCAP --> PAINT
  HOSTCAP --> CMD
  SCENE --> RUNNER
  CMD --> RUNNER
  RUNNER --> GPU
  RUNNER --> OS
  RUNNER --> SVC
  UI --> WASM
  WASM --> PAINT
  WASM --> CMD
  PAINT --> DOM
  CMD --> DOM
```

- **Declarative authoring with retained reuse.** Application views are methods in `impl Ui` blocks that use receiver lambdas. Under the hood, Cuju keeps an arena tree, a `SlotTable` for widget state, and three update tiers: memo replay, in-place appearance patching with damage rectangles, and full rebuild.
- **Dual presentation paths.** Widgets draw through one `Ui` API. Native shells consume the GPU scene stream and translate shared WGSL shaders in `shaders/wgsl/` to SPIR-V, HLSL, or MSL at build time with `naga`. The Web runtime consumes the PaintSink stream and updates real DOM nodes, CSS, inline `<svg>`, and native `<input>` or `<textarea>` controls.
- **One-way dependencies.** Nothing in `src/` depends on an operating system, a GPU API, or the DOM. The dependency guard in `scripts/verify.sh deps` rejects `winit`, `wgpu`, `x11`, `xcb`, `naga` outside `[build-dependencies]`, `tokio`, and `zeno` from normal dependency graphs.

## Supported platforms and backends

| Platform | Shell and renderer | Maturity | Verification |
| --- | --- | --- | --- |
| Linux | `cuju-wayland`, `cuju-vulkan`, and `cuju-services` (Wayland and Vulkan) | Preview focus | Covered by Linux CI (`scripts/verify.sh`) and [Quickstart](quickstart.md) |
| Web | `web/` ES module runtime with DOM and Clever Wasm32 | Preview focus | Covered by `npm --prefix web test` and Playwright Chromium tests |
| Software testing | `cuju-testing` (`SoftwareRenderer` and headless runner) | Preview focus | Runs headless parity, damage-pixel, and `cuju test --parity` checks |
| Windows | `cuju-windows` (Win32, Direct3D 11, DirectWrite, WIC) | Experimental | OS-independent unit tests run on Linux; device steps in [Platform testing](platform-testing.md) |
| macOS | `cuju-macos` (AppKit, Metal, Core Text, ImageIO) | Experimental | OS-independent unit tests run on Linux; device steps in [Platform testing](platform-testing.md) |
| Android | `cuju-android` (SurfaceView, Vulkan) | Experimental | OS-independent unit tests and `cargo ndk` checks run on Linux; device steps in [Platform testing](platform-testing.md) |
| iOS | `cuju-ios` (UIKit, Metal, Core Text) | Experimental | OS-independent unit tests run on Linux; device steps in [Platform testing](platform-testing.md) |

## Capabilities, verification, and security model

- **Explicit host capabilities.** Pure Clever apps created by `cuju new` receive `io: Io` and `host: &mut CujuHost` in `fun main(io: Io, host: &mut CujuHost): U8`. Host calls go through `cap class CujuHost` in `src/app/host.clvr` and its modeled capability interface.
- **Trap-safe FFI boundary.** Exported Clever entries compile with `--trap=return`. No raw floats, enums, `Option`, `Result`, or function values cross the FFI boundary. When a call returns a non-zero trap code, the host calls `clv_reset()` and keeps running.
- **Single source of truth for wire formats.** Every opcode, enum value, header layout, and GPU record size is defined once in `protocol/schema.toml`. Parity tests in `native/cuju-platform/tests/protocol_parity.rs` and `web/tests/protocol_parity.test.mjs` verify Clever, Rust, JavaScript, and WGSL copies against that schema.
- **Layered verification.** Integer and structural invariants use `law`, `requires`, `ensures`, and `@noabort`, verified with `clever prove`. Float-heavy layout and retained updates use property tests, `uiStepFast` versus `uiStepNaive` parity checks, and `SoftwareRenderer` versus Vulkan pixel comparison.
- **Default-closed network permission.** `cuju.toml` sets `[permissions] network = false` by default. On Web, `allowNetwork = false` rejects every `HttpRequest` effect before checking the URL, including same-origin requests, and returns a `TaskError` with code `403` (`web/src/effects/network.js`). On Android, the same `[permissions] network` flag controls whether the generated manifest includes `android.permission.INTERNET` (`native/cuju-cli/src/commands/platform_package/android.rs`). Set `network = true` only when the app requires HTTP requests on Web or network access on Android.
- **Vulnerability reporting and licensing.** Report security issues privately by following [SECURITY.md](https://github.com/eimsound/cuju/blob/main/SECURITY.md). Cuju's own code uses the MIT License ([LICENSE](https://github.com/eimsound/cuju/blob/main/LICENSE)). Shaders and ported functions derived from Fuju remain under the Apache License 2.0, documented in [NOTICE](https://github.com/eimsound/cuju/blob/main/NOTICE) and [THIRD-PARTY-NOTICES.md](https://github.com/eimsound/cuju/blob/main/THIRD-PARTY-NOTICES.md).

## Documentation map

| Guide | What it covers |
| --- | --- |
| [Quickstart](quickstart.md) | Install system packages, Rust, and Clever 0.4.2, build `cuju-cli` and `cuju-host`, create an app with `cuju new`, run smokes, and target Web |
| [Widgets and layout](widgets-and-layout.md) | Author UIs with `impl Ui`, core `cuju.basic` widgets, headless collections, layout containers, `SlotTable` state, focus, accessibility, `cuju.i18n`, painting, and memoization |
| [Architecture](architecture.md) | Repository map, one-way dependency graph, Clever engine modules, frame protocol, dual renderers, and verification layers |
| [Native build](native-build.md) | Single-binary Linux linking, hot-reload bridge exception, app light and dark themes, common build commands, and release and dev profile measurements |
| [Platform testing](platform-testing.md) | Evidence levels, device checklist, starter layout baseline, and real-device test procedures for Windows, macOS, Android, and iOS |
| [Contributing](https://github.com/eimsound/cuju/blob/main/CONTRIBUTING.md) | Development slices, `scripts/verify.sh`, opt-in checks, design rules, and provenance policy |
| [Security policy](https://github.com/eimsound/cuju/blob/main/SECURITY.md) | Preview scope and private vulnerability reporting rules |
| [Changelog](https://github.com/eimsound/cuju/blob/main/CHANGELOG.md) | Unreleased preview scope, additions, changes, and migration notes |
