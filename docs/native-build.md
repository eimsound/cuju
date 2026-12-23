# Native build reference

This page documents Cuju's native host architecture, single-binary Linux linking strategy, light and dark theme settings, common build and check commands, and the release and dev Cargo profile measurements behind `native/Cargo.toml`. For installation and first-run setup, see [Quickstart](quickstart.md).

The build-time and binary-size tables below are historical measurements recorded on a single maintainer machine and kept verbatim for reference.

## Architecture overview

Cuju pairs a declarative, retained UI engine written in CleverLang with thin native Rust platform shells and renderers. On Linux, it talks directly to Wayland and Vulkan with zero `winit`, zero `wgpu`, and zero X11 or XCB in its normal dependency graph.

- **UI core (`src/`, package `cuju` / module `cuju.core`).** Pure CleverLang `0.4.2+` directory modules (`clever-toolchain = 0.4.2`, built-in `std`, inherent `impl` blocks, and receiver lambdas with zero OS dependencies). It covers binary protocol codecs, layout solvers, themes, text editing, arena and memo retained trees, `impl Ui` declarative widgets, GPU scene assembly, and the semantic PaintSink stream.
- **Native host layer (`native/`).** A 15-member Rust workspace with one-way dependencies. Pure logic inside seven crates is written in CleverLang, compiled at build time, and linked statically:
    - `cuju-clever-build` compiles crate-local CleverLang modules in build scripts (build-dependency only).
    - `cuju-host-abi` is the `#![no_std]` single source of truth for host C ABI symbol names, sentinels, host library filenames, and override environment variables.
    - `cuju-platform` defines the OS- and GPU-independent host contract and shared POD wire types (depends only on `bytemuck` and `bitflags`).
    - `cuju-abi` wraps the Clever C11 and Rust FFI build pipeline (`clever c --trap=return`, `clever rust --trap=return`, and `cc`), safe wrappers, and hot-reload loading.
    - `cuju-vulkan` implements the Vulkan renderer via `ash` dynamic loading and translates WGSL shaders to SPIR-V at build time with `naga` (build-dependency only).
    - `cuju-wayland` implements the Wayland client using `wayland-scanner`, `libwayland-client`, and `xkbcommon`.
    - `cuju-services` provides Linux text shaping (`harfrust` and `skrifa`), SVG and bitmap decoding (`resvg`, `tiny-skia`, PNG, JPEG, WebP, GIF), runtime-loaded fontconfig, `zbus` D-Bus portals, and `accesskit_unix`.
    - `cuju-testing` provides the headless test platform, CPU `SoftwareRenderer`, and parity testing tools.
    - `cuju-runner` runs the host event loop and the Gallery runner binary.
    - `cuju-host` exports the host library called by pure Clever entries via `cap class CujuHost`, producing both static `libcuju_host.a` (default single binary) and dynamic `libcuju_host.so`, `.dylib`, or `.dll` (hot reload).
    - `cuju-cli` implements `cuju new`, `dev`, `test`, `build`, and `doctor`.
    - `cuju-windows`, `cuju-macos`, `cuju-ios`, and `cuju-android` provide experimental platform shells.
- **Host bridge (`native/cuju-host-bridge/`).** Excluded from the workspace with its own `[workspace]`, `Cargo.lock`, and profile. This `#![no_std]` static library loads the dynamic host library at run time. Linux uses it only for hot reload, while Windows, macOS, Android, and iOS packaging scripts also build it.

## Directory layout

```text
cuju/
├── clever-toolchain       # Pinned Clever toolchain (0.4.2)
├── clever.toml            # Root package manifest (package cuju)
├── src/                   # CleverLang source tree; each subdirectory is a module
│   ├── lib.clvr           # Root facade: import cuju.* = core + headless + app
│   ├── core/              # foundation / protocol / layout / render / tree / text / ui
│   ├── headless/          # Unstyled interaction state machines, virtualized collections, design system
│   ├── app/               # host / router / effect / platform / desktop
│   └── basic/             # Reference controls, one file per widget family (import cuju.basic.*)
├── tests/                 # Standalone Clever smokes (one topic per file)
├── cuju-i18n/             # i18n bridge package (package cuju.i18n)
├── examples/gallery/      # Gallery app and ABI export entry (src/main.clvr; self-test src/gallery_smoke.clvr)
├── protocol/              # Wire-format schema (schema.toml)
├── shaders/wgsl/          # Shared WGSL shader sources
├── web/                   # Zero-dependency ESM Web runtime and tests
├── scripts/               # Toolchain installer, smoke runner, Linux verification, docs build
└── native/                # 15-member Rust workspace (edition 2024) + standalone cuju-host-bridge
    ├── cuju-clever-build/ # Build-time compiler for crate-local Clever modules
    ├── cuju-host-abi/     # Single source of truth for host C ABI and artifact filenames
    ├── cuju-platform/     # Host contract and wire codecs
    ├── cuju-abi/          # Clever FFI build pipeline and hot reload
    ├── cuju-vulkan/       # Vulkan renderer
    ├── cuju-wayland/      # Wayland client
    ├── cuju-services/     # Text, images, portals, accessibility, effect execution
    ├── cuju-testing/      # Headless platform, software rasterizer, UI DSL, inspector
    ├── cuju-runner/       # AppHost and Gallery runner binary
    ├── cuju-host/         # Host library for Clever entries (static .a + dynamic .so)
    ├── cuju-cli/          # cuju new / dev / test / build / doctor
    ├── cuju-windows/      # Win32 + D3D11 (experimental)
    ├── cuju-macos/        # AppKit + Metal (experimental)
    ├── cuju-ios/          # UIKit + Metal (experimental)
    ├── cuju-android/      # Android + Vulkan (experimental)
    └── cuju-host-bridge/  # no_std dynamic loader bridge (outside workspace)
```

For module boundaries and dependency rules, see [Architecture](architecture.md).

## Native build strategy: single binary first

On Linux, `cuju build` (`--target native` or `--target linux`) produces a single self-contained executable:

- `clever c --exe --split-units --caps=host` links libraries in a fixed order: system `libm.so.6` first (placed ahead of any Rust `staticlib` so `compiler_builtins` weak symbols do not shadow `libm`), then static `libcuju_host.a`, then `libwayland-client.so.0`, `libwayland-cursor.so.0`, `libxkbcommon.so.0`, and `libm.so.6` a second time (with GCC's default `--as-needed`, only entries after the static library resolve its `libm` symbols). GNU `ld` records portable `DT_NEEDED: <soname>` entries.
- Clever calls `IO.FS.readBinFile` on every `--link` argument to compute its cache hash, so every `--link` argument must be an existing file path, never a flag like `-lwayland-client`. System libraries are resolved in this order: explicit overrides (`CUJU_LIBM`, `CUJU_LIBWAYLAND_CLIENT`, `CUJU_LIBWAYLAND_CURSOR`, `CUJU_LIBXKBCOMMON`), then `pkg-config --variable=libdir`, then standard multiarch library directories, then `ldconfig -p`.
- The output directory does not contain `libcuju_host.so`, and `BuildSummary.host_library` is `None`. Copying the single executable to an empty directory lets you run `CUJU_HEADLESS=1 CUJU_FRAMES=2 ./app` without `CUJU_HOST_LIB`.
- Running `cuju build --target linux` on a non-Linux host generates `build_linux.sh` and `package_manifest.json` using the same static `libcuju_host.a` plus system shared libraries path.
- `cuju dev --headless` and `cuju dev --hot-reload=false` on Linux also link a single binary against `libcuju_host.a`.

**Hot-reload exception.** Interactive `cuju dev` hot reload, driven by `clever-hot-reload`, relinks only the small static bridge `libcuju_host_bridge.a` on each edit and loads `libcuju_host.so` through `CUJU_HOST_LIB` at run time to keep relinks fast. That mode does not need `libcuju_host.a`. Without `--hot-reload`, the CLI checks `CUJU_HOT_RELOAD_BIN`, then `../clever-hot-reload/build/clever-hot-reload`, then `PATH`. When found, it enables hot reload; otherwise it prints a notice and falls back to a direct single-binary run. `--hot-reload=true` requires the tool, and `--hot-reload=false` always runs directly. Windows, macOS, Android, and iOS packages still use the dynamic host library.

All three host artifact names and override variables (`CUJU_HOST_STATIC_LIB`, `CUJU_HOST_LIB`, `CUJU_HOST_BRIDGE_LIB`) come from `cuju-host-abi` (`host_static_library_name_for_os`, `host_library_name_for_os`, `host_bridge_library_name_for_os`). The CLI never mirrors artifact filenames by hand, and `cuju doctor` reports `libcuju_host.a`, `cuju-host-bridge`, and the dynamic host library separately.

```sh
cargo build --release --manifest-path native/Cargo.toml -p cuju-host   # builds both libcuju_host.a and libcuju_host.so
cuju build ./hello && ldd ./hello/dist/debug/hello                     # libcuju_host.so must not appear
```

## Light and dark themes

Apps follow the system theme by default (the browser theme on Web) and switch live when the system setting changes. To lock a fixed theme:

| Desired mode | `cuju.toml` `[app]` | App with its own `main` |
| --- | --- | --- |
| Follow system (default) | Omit `dark_mode` | `cujuAppConfig(...)` |
| Always light | `dark_mode = false` | `cujuAppConfig(..., themeMode = CujuThemeMode.Light)` |
| Always dark | `dark_mode = true` | `cujuAppConfig(..., themeMode = CujuThemeMode.Dark)` |

Apps with their own `main` use `themeMode` on native targets, while Web builds still read `cuju.toml`, so keep both aligned. Headless runs with no system theme default to light mode. During debugging, set `CUJU_DARK_MODE=1` (dark) or `CUJU_DARK_MODE=0` (light) to override native theme selection.

## Common build and check commands

### CleverLang checks and formatting

```sh
clever check src/lib.clvr
clever check src/core/ui/smoke/smoke.clvr            # single file; lib.clvr checks only facade-reachable code
clever check examples/gallery/src/main.clvr
clever check examples/gallery/src/gallery_smoke.clvr # self-test entry not imported by main.clvr
fdfind -e clvr . src tests examples -X clever fmt --check
fdfind -e clvr . src tests examples -j 4 -x clever check
```

### Rust workspace checks, tests, and runner

```sh
cargo check --manifest-path native/Cargo.toml --workspace --all-targets
cargo test --manifest-path native/Cargo.toml --workspace
cargo clippy --manifest-path native/Cargo.toml --workspace --all-targets -- -D warnings
cargo tree --manifest-path native/Cargo.toml --workspace -e normal
cargo run --manifest-path native/Cargo.toml -p cuju-runner
```

## Build profiles and build speed

### Keeping the example app out of `cuju-host`

Only `cuju-runner` compiles the Gallery example app. Its default `static-app` feature (forwarded to `cuju-abi/static-app` and `cuju-testing/static-app`) instructs `cuju-abi`'s build script to compile Gallery (or `CUJU_APP_ENTRY`) to C and link it statically for `cargo run -p cuju-runner` and Gallery tests. In the workspace dependency table, `cuju-runner` is listed with `default-features = false`, so `cuju-host` and external workspaces depending on it by path never compile the example app. The unit test `dependency_feature_guard` in `cuju-host` enforces this with `cargo tree -i cuju-abi -e features`. Because it queries only the host platform's dependency graph, it uses the sources already present for `cargo test` and runs offline. Because `cuju-host` reaches `cuju-abi` only through platform-independent dependencies, the host-platform result holds for every target platform.

- Always build the host library with `-p cuju-host`, matching the `cuju` CLI. Running `cargo build --workspace` unifies features across workspace members, which enables `cuju-runner`'s default feature and pulls Gallery into `libcuju_host.a`.
- To run `cuju-runner` without an embedded example app, pass `--no-default-features -- --hot-reload`. Running without `--hot-reload` returns `RunnerError::StaticAppNotLinked` instead of panicking.

### Clever build script cache

`cuju-clever-build` invokes `clever c --trap=return --cache` and `clever rust --trap=return` in parallel and reports both failures, including their command lines and working directories, if both fail. The compiler's content-addressed `--cache` writes byte-identical C outputs under `$CLEVER_CACHE/units` (defaulting to `$XDG_CACHE_HOME/clever/units` or `~/.cache/clever/units`). It has two tiers:

- **Source-level cache.** Keyed by compiler binary hash, compiler options, entry path on the command line, and merged source text. A hit skips the frontend completely. Because the build script invokes `clever` with a relative filename such as `lib.clvr` from the entry's directory, clean `target/` rebuilds and separate worktrees hit the source-level cache: `cuju-testing` drops from 6.9 s cold to 0.08 s (compared with 0.42 s at the program level when given an absolute path), and `cuju-platform` and `cuju-runner` drop from 0.37 s and 0.78 s to 0.05 s.
- **Program-level cache.** Keyed by the checked program. A hit skips lowering, optimization, and C code generation. Entries importing external Clever packages (such as Gallery) embed package file paths in the merged source, so switching checkouts hits the program-level cache (20.5 s down to 2.9 s), while rebuilds in the same checkout stay at the source level.

### Release profile

`native/Cargo.toml` configures `[profile.release]` with thin LTO, `codegen-units = 1`, `opt-level = 3`, and `panic = "unwind"` (required because `cuju-host`'s C ABI catches panics with `catch_unwind`). A short, explicit list of cold crates is set to `opt-level = "s"`: `zbus`, `zvariant`, `zbus_names`, `accesskit_unix`, `accesskit_atspi_common`, `atspi`, `atspi-common`, and `atspi-proxies`. These cover D-Bus portals, notifications, appearance settings, and the AT-SPI side of accessibility, which runs only while assistive technology is connected. The per-frame accessibility tree mirror in `cuju-services` stays at level `3`.

Listing cold crates rather than hot crates on top of an `"s"` default prevents regressions if a crate is omitted. A rejected prototype using `"s"` by default plus a hot list missed `cuju-platform`, slowing `decode_scene` by 4.6x on every GPU frame. Adding a crate to the cold list requires showing that it is off every per-frame, per-input-event, text, image-decode, and engine path and saves roughly 50 KB or more. Sixteen crates under `zbus` (`async-io`, `async-executor`, and others) plus `accesskit_consumer` saved only 44 KB combined and stayed at `3`. Image decoders (JPEG, WebP, GIF) stay at `3`. Thin LTO optimizes modules at the producing crate's level (`cuju-host` at `3`), while cold crates keep `"s"` as a function attribute. Because only the top-level workspace's profile applies to a Rust `staticlib`, external workspaces linking `cuju-host` into their own `staticlib` cannot inherit Cuju's profile and must define their own (for example, speed-first downstream apps such as `fluent-combo` compile every crate at level `3`). `cuju-host-bridge` outside the workspace keeps its own `panic = "abort"` profile.

Build time and binary size measurements (16-core machine pinned to 8 CPUs with `taskset -c 0-7` and `-j 8`, alternating two rounds and taking the fastest; cold builds used an empty `target/` and empty `CLEVER_CACHE`; "edit host" and "edit runner" appended a function to `lib.rs`; app executable is a `cuju new` app built with `cuju build --release` and stripped; before removing Gallery from `cuju-host`, cold builds took about 111 s):

| `cargo build --release -p cuju-host` | Cold build | Edit host | Edit runner | `libcuju_host.so` (stripped) | App binary (stripped) |
| --- | --- | --- | --- | --- | --- |
| All `3` | 66.1 s | 2.7 s | 8.9 s | 11.63 MB | 21.53 MB |
| All `"s"` | 52.9 s | 1.0 s | 3.5 s | 9.97 MB | 18.24 MB |
| Rejected: `"s"` + hot list (`cuju-host` at `3`) | 56.8 s | 2.9 s | 5.6 s | 10.53 MB | 19.24 MB |
| **Adopted**: `3` + cold list | 62.1 s | 2.8 s | 9.2 s | 10.95 MB | 19.88 MB |

Editing `cuju-runner` takes about 3.6 s longer than the rejected hot-list configuration because the adopted profile compiles `cuju-runner`'s per-frame loop at level `3`, whereas the hot list omitted it.

Runtime performance ratios relative to all `3` (alternating five rounds pinned to one CPU, taking the fastest; software rasterizer replayed Gallery at 1280x800; codec paths used Gallery frame 1 streams: 12.8 KB scene, 112 PaintSink ops, 33 accessibility nodes):

| Path | All `"s"` | `"s"` + hot list (rejected) | **Adopted** |
| --- | --- | --- | --- |
| Software rasterizer (light / dark) | 1.00 / 1.00 | 1.00 / 1.00 | 1.00 / 1.00 |
| Text shaping | 1.13 | 0.99 | 1.00 |
| Glyph rasterization | 2.68 | 1.00 | 1.00 |
| `decode_scene` | 4.44 | 4.57 | 1.00 |
| `encode_scene` | 1.54 | 1.44 | 0.99 |
| `decode_paint_ops` / `encode_paint_ops` | 1.67 / 1.27 | 1.66 / 1.26 | 0.98 / 0.99 |
| `decode_a11y_diff` / `encode_a11y_diff` | 2.04 / 1.11 | 2.01 / 1.09 | 1.03 / 1.00 |
| `decode_platform_cmds` | 1.29 | 1.24 | 1.00 |
| Input event encode + decode (64 pointer moves) | 1.23 | 1.17 | 1.00 |
| PNG decode (2560x1440) | 1.96 | 0.99 | 0.99 |
| JPEG decode | 1.17 | 0.98 | 1.00 |
| WebP lossless / lossy decode (1280x720) | 1.66 / 1.70 | 1.00 / 1.00 | 1.03 / 1.00 |
| SVG rasterization (1280x800) | 5.61 | 0.99 | 1.00 |

### Dev profile

`[profile.dev]` sets `debug = "line-tables-only"`, keeping `file:line` in panics and backtraces across workspace crates and dependencies while halving the debug `libcuju_host.a` size. For a debugger session that needs local variable inspection, override it with `CARGO_PROFILE_DEV_DEBUG=true cargo build ...`.

| `cargo build -p cuju-host` (dev) | Cold build | `libcuju_host.a` | `cuju build` relink | `cuju build` unchanged |
| --- | --- | --- | --- | --- |
| Before changes (full debug info, with Gallery) | 142 s | 774 MB | - | - |
| Full debug info (without Gallery) | 44.7 / 52.7 s | 685 MB | 6.34 s | 1.04 s |
| **Adopted**: `line-tables-only` | 40.6 / 52.2 s | 353 MB | 5.13 s | 0.59 s |
| `line-tables-only` + no debug info in deps (rejected) | - | 299 MB | 4.95 s | 0.51 s |

Stripping debug info from dependencies saved only about 0.2 s on relink while removing `file:line` from backtraces in non-generic dependency code, so it was rejected.
