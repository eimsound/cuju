# Cuju

Cuju is a UI framework whose declarative, retained UI core is written in [CleverLang](https://github.com/cleverlang/cleverlang) and whose native platform shells and renderers are written in Rust. On Linux it talks to Wayland and Vulkan directly, without `winit`, `wgpu` or X11. The same Clever app can also run in a browser, where the Web runtime draws it with the DOM.

**Status: public source preview.** There is no release, no package on crates.io or npm, and no API stability: anything can change between commits. You build Cuju from this source tree and your apps depend on it by path.

[中文快速上手](#中文快速上手) · [Quickstart](#quickstart) · [Documentation](https://eimsound.github.io/cuju/) · [Architecture](docs/architecture.md) · [Platform testing](docs/platform-testing.md) · [Contributing](CONTRIBUTING.md)

## Platforms

| Platform | Backend | Maturity |
|---|---|---|
| Linux | Wayland + Vulkan | **Preview focus.** Covered by the Linux CI job and the quickstart below. |
| Web | DOM (Clever compiled to WebAssembly) | **Preview focus.** `cuju build --target web` and `cuju dev --target web`. |
| Windows | Win32 + Direct3D 11 | Experimental. Code is in the tree; not verified for this preview. |
| macOS | AppKit + Metal | Experimental. Code is in the tree; not verified for this preview. |
| Android | Vulkan | Experimental. Code is in the tree; not verified for this preview. |
| iOS | UIKit + Metal | Experimental. Code is in the tree; not verified for this preview. |

On Linux, CI runs only the OS-independent logic tests of the four experimental platform crates. How each platform is tested is described in [docs/platform-testing.md](docs/platform-testing.md).

## Quickstart

Linux only (Debian or Ubuntu). Everything below runs from the root of this checkout, or of an extracted source archive, and needs no other repositories.

### 1. System packages

```sh
sudo apt-get update
sudo apt-get install -y --no-install-recommends \
  build-essential pkg-config curl ca-certificates clang \
  libwayland-dev libwayland-bin wayland-protocols libxkbcommon-dev \
  libvulkan1 mesa-vulkan-drivers \
  libfontconfig1 fontconfig fonts-dejavu-core fonts-noto-cjk fonts-noto-color-emoji
```

- Build: a C compiler and `pkg-config`, the Wayland client, cursor and protocol development files, `wayland-scanner` (`libwayland-bin`) and the `xkbcommon` development files. `curl` downloads Clever in step 3.
- `clang`: needed on Linux too, not only for the Web target. `cuju test` (including `--parity`) compiles the app's generated C with `clang` (`CUJU_CC` names another compiler), and `cuju doctor` reports the Linux target as ready only when it finds `clang` or `CUJU_CC`.
- Run: the Vulkan loader (`libvulkan1`) and a Vulkan driver (`mesa-vulkan-drivers` covers Mesa GPUs and the lavapipe software driver; other GPUs need their vendor's driver), and the Wayland and xkbcommon runtime libraries that the development packages pull in. A window needs a Wayland session; headless runs do not.
- Fonts: text is drawn with system fonts found through fontconfig (`libfontconfig1`, `fontconfig`). DejaVu covers Latin text; Noto CJK and Noto Color Emoji cover CJK and emoji fallback. The Rust font discovery and fallback tests expect all three.
- D-Bus (optional): portal features, notifications and accessibility talk to the D-Bus session bus that a desktop session provides; without one, those features are unavailable and the rest of the app still runs. The `dbus` package (which provides `dbus-daemon`) is needed only for the D-Bus restart tests of `scripts/verify.sh`, which skip without it.
- Web target (optional): add `lld`, which provides `wasm-ld`; the `clang` above already compiles for wasm32. The Web unit tests and `scripts/verify.sh` also need Node.js 20 or newer and `npm` (`sudo apt-get install nodejs npm` where the distribution ships Node 20 or newer; check `node --version`, since some releases ship an older `nodejs`, and use another Node.js source there).

### 2. Rust

Rust **1.95.0 or newer** (CI uses 1.99.1). With [rustup](https://rustup.rs):

```sh
rustup toolchain install 1.99.1 --profile minimal --component clippy
export RUSTUP_TOOLCHAIN=1.99.1   # this shell only; your rustup default stays as it is
rustc --version                  # rustc 1.99.1 ...
```

`RUSTUP_TOOLCHAIN` selects the toolchain for the current shell only, so export it again in every new shell (see the end of step 4). If your default toolchain already reports 1.95.0 or newer, you can use it and leave `RUSTUP_TOOLCHAIN` unset. Run `rustup default 1.99.1` instead only if you want to change the toolchain for every shell. `clippy` is needed only for `scripts/verify.sh`; to add it to a toolchain that is already installed, run `rustup component add clippy --toolchain 1.99.1` (or `--toolchain` with the one you use).

### 3. Clever 0.4.2

The `clever-toolchain` file pins the exact Clever version. `scripts/install-clever.sh` downloads that release from GitHub, checks its SHA-256 and size, unpacks it under `~/.cache/cuju/clever` (or a directory you pass), and prints its `bin` directory. It does not touch your shell profile, so export `PATH` in every new shell (rerunning the script only rechecks the installed version). Linux x86_64 and arm64 only.

```sh
cd /path/to/cuju            # this checkout or archive root
CUJU_ROOT=$(pwd -P)
bin_dir=$(scripts/install-clever.sh)
export PATH="$bin_dir:$PATH"
clever --version            # clever 0.4.2 ...
```

### 4. Build the `cuju` CLI and the host library

```sh
cargo build --release --locked --manifest-path native/Cargo.toml -p cuju-cli
cargo build --release --locked --manifest-path native/Cargo.toml -p cuju-host
export PATH="$CUJU_ROOT/native/target/release:$PATH"
cuju --version
```

The first build takes a while. Keep the two commands separate: `-p cuju-host` alone keeps the example app out of the host library (explained in [Build profiles and build speed](docs/native-build.md#build-profiles-and-build-speed)). The second command produces both `libcuju_host.a` (linked into executables) and `libcuju_host.so` (used by hot reload) in `native/target/release`. The CLI finds them next to its own binary or under the checkout's `native/target`.

The `export` lines of steps 2 to 4 last only for the current shell. In a new shell, run them again from the checkout root:

```sh
export RUSTUP_TOOLCHAIN=1.99.1                       # if you used it in step 2
CUJU_ROOT=$(pwd -P)
bin_dir=$(scripts/install-clever.sh) && export PATH="$bin_dir:$PATH"   # only rechecks the installed Clever
export PATH="$CUJU_ROOT/native/target/release:$PATH"
```

### 5. Check the setup

```sh
cuju doctor
```

The command always exits 0, so read the report rather than the exit code. Each check line starts with a tag: `[OK]` when the check passed, `[WARN]` when something required is missing or an override variable (such as `CUJU_HOT_RELOAD_BIN` or `CUJU_HOST_LIB`) names a file that does not exist, and `[OPT]` when an optional component is missing; an `[OPT]` line says which workflow needs it. (A `cuju` built before the `[OPT]` tag existed shows those lines as `[WARN]`.) After steps 1 to 4:

- These must be `[OK]`: `clever`, `libcuju_host.a`, `libcuju_host.so`, `cc`, `wayland-scanner` and `libvulkan.so.1`.
- `WAYLAND_DISPLAY` is needed only to open a window; headless runs work without it.
- `clever-hot-reload` and `cuju-host-bridge` are needed only for hot reload, and `web-clang`, `wasm-ld` and `web-runtime` only for the Web target (step 9). Until you set them up they can be `[OPT]`.
- Some lines are informational and are `[OK]` whatever is installed: `rustup-targets`, `lld`, `wasm-opt`, `cargo-ndk`, `android-sdk`, `xcode` and `msvc` on a Linux machine, `clever-i18n` unless the app enables i18n, and `cuju.toml` outside an app (`not in a Cuju project`). Run `cuju doctor` again inside an app to check that app's `cuju.toml`.
- The report ends with a `Cross-platform targets:` section, one line per target tagged `[ready]`, `[cross-check-only]` or `[missing]`. For this quickstart the `linux` line should be `[ready]`, and the `web` line too once you set up step 9. The `windows`, `macos`, `android` and `ios` lines are informational, and `[missing]` is expected for them on Linux.

### 6. Create an app

Create the app outside the checkout:

```sh
cuju new hello --dir "$HOME/cuju-apps/hello" --cuju-path "$CUJU_ROOT"
cd "$HOME/cuju-apps/hello"
```

`--dir` is the app directory itself. The app's `clever.toml` records the checkout as an absolute path dependency (`[deps] cuju = { path = "..." }`), and the CLI looks for host libraries there. If you move or delete the checkout, update that path or the app stops building. Without `--cuju-path`, `cuju new` uses the checkout the CLI was built from.

### 7. Test and run

```sh
cuju test --parity                    # clever check + fmt --check, then a headless UI harness run
                                      # comparing incremental and full redraws
cuju dev --headless --frames 2        # compile and render 2 frames without a display
cuju dev --hot-reload=false           # open a window (Wayland session); close it to return
```

`cuju test` compiles the app with `clang` from step 1. `--hot-reload=false` builds once and always runs the app directly, so it needs no extra tools. Hot reload is optional; see [Optional components](#optional-components) for what `cuju dev` does without the flag.

### 8. Build a standalone executable

```sh
cuju build                            # dist/debug/hello  (--release: dist/release/hello)
CUJU_HEADLESS=1 CUJU_FRAMES=2 timeout 60 ./dist/debug/hello
CUJU_AUTO_QUIT_MS=2000 timeout 60 ./dist/debug/hello      # in a Wayland session
```

On Linux the host library is linked in statically, so the executable needs only the system runtime libraries from step 1. `CUJU_HEADLESS=1` renders with the software renderer and no window, `CUJU_FRAMES` sets how many frames a headless run renders, and `CUJU_AUTO_QUIT_MS` closes a windowed run after that many milliseconds.

### 9. Web target (optional)

```sh
cuju build --target web               # dist/web
cuju dev --target web                 # serves http://127.0.0.1:8080 (--port to change)
```

Needs the wasm32-capable `clang` from step 1 and `wasm-ld` from the optional `lld` package (`sudo apt-get install lld`). `CLEVER_CC` and `CLEVER_WASM_LD` override which ones the CLI uses.

### Tests in the checkout (optional)

From the checkout root:

```sh
npm --prefix web test                                                  # Web runtime unit tests (Node 20+)
cargo build --locked --manifest-path native/Cargo.toml -p cuju-cli     # debug CLI that the browser tests use
uv run --with playwright playwright install chromium
uv run --with playwright python web/tests/e2e_chromium.py --skip fluent
scripts/verify.sh --list                                               # the Linux core checks that CI runs
```

- The Web unit tests need Node.js 20 or newer (step 1).
- The browser tests need [uv](https://docs.astral.sh/uv/), which runs them with Playwright for Python, plus `clang` and `lld`, since they build apps with `cuju build --target web`. They use the debug CLI at `native/target/debug/cuju`, which the `cargo build` line above produces. `playwright install chromium` downloads Chromium into `~/.cache/ms-playwright`; if Chromium then fails to start because system libraries are missing, `uv run --with playwright playwright install-deps chromium` installs them with apt (it asks for `sudo`).
- `scripts/verify.sh` runs the same steps as CI (format, check, smokes, dependency guard, clippy, tests, Web) and needs no other repositories. Beyond steps 1 to 3 it needs `clippy` (step 2), `lld`, Node.js 20 or newer and `npm`; its `prereqs` step checks them. With `dbus-daemon` installed (the `dbus` package) it also runs the D-Bus restart tests, which otherwise skip with a notice; `CUJU_VERIFY_REQUIRE_DBUS=1` turns that skip into a failure.

See [CONTRIBUTING.md](CONTRIBUTING.md) and [docs/platform-testing.md](docs/platform-testing.md).

## Optional components

None of these is needed for the quickstart.

- **Hot reload.** Interactive `cuju dev` can run the app under `clever-hot-reload`, a separate tool that is not part of this repository. The CLI looks for it in this order: the file named by `CUJU_HOT_RELOAD_BIN` (a value that names no file is an error, not skipped), the build of a sibling checkout next to the Cuju checkout (`../clever-hot-reload/build/clever-hot-reload`), then `PATH`. `cuju doctor` shows whether it was found. Without a flag, `cuju dev` uses hot reload when it finds the tool, and otherwise prints a notice saying how to enable it and runs the app directly. `--hot-reload=true` requires the tool and fails with install guidance without it; `--hot-reload=false` and `--headless` always run directly and never look for it. In hot reload mode each edit relinks only the small static bridge `libcuju_host_bridge.a`, built from `native/cuju-host-bridge`, and the bridge loads the dynamic host library `libcuju_host.so` at run time (`CUJU_HOST_LIB` and `CUJU_HOST_BRIDGE_LIB` override where they come from); the CLI builds a missing bridge from the Cuju checkout.
- **Internationalization.** New apps have `[i18n] enabled = false` in `cuju.toml`. Enabling it runs the `clever-i18n` generator on every `cuju build`, `dev` and `test`. The CLI looks for it in this order: `[i18n].generator` or `CUJU_I18N_BIN`; then the app's `clever.toml` path dependencies, followed recursively, where a `cuju.i18n` dependency leads to a `clever-i18n` checkout and its prebuilt binary is used or it is built from source into `~/.cache/cuju/tools`; then `PATH`. The `cuju-i18n/` package depends on a `clever-i18n` checkout placed next to the Cuju checkout (`../clever-i18n`). `clever-i18n` is a separate project and is not part of this preview.
- **Fluent design system and icons.** `cuju.fluent` (Fluent Design components) and `cuju.icons.fluent` (Fluent UI System Icons) are separate Clever packages, not part of this repository or preview. The `fluent` suite of the browser tests needs them: it builds `examples/fluent_gallery` of a `cuju-fluent` checkout next to the Cuju checkout (`../cuju-fluent`), or the directory named by `CUJU_FLUENT_GALLERY_DIR`. That is why the command above skips it.

## Repository layout

| Path | Contents |
|---|---|
| `clever.toml`, `src/` | Clever package `cuju`: the UI core (`core`), unstyled interaction primitives (`headless`), app services (`app`) and reference widgets (`basic`) |
| `tests/` | Clever smoke programs, one entry point per file |
| `examples/gallery/` | Clever package `cuju.gallery`, the example app |
| `cuju-i18n/` | Clever package `cuju.i18n` (optional, see above) |
| `protocol/`, `shaders/wgsl/` | Wire-format schema; WGSL shader sources that the native renderers translate at build time |
| `web/` | Web runtime: ES modules with no npm dependencies, and its tests |
| `native/` | Rust workspace with 15 members, plus the standalone `native/cuju-host-bridge` |
| `scripts/` | `install-clever.sh`, `smoke.sh`, `verify.sh` |
| `clever-toolchain` | The pinned Clever version |

### Rust crates

Workspace members (`native/Cargo.toml`):

| Crate | Role | Notable dependencies |
|---|---|---|
| `cuju-clever-build` | Compiles each crate's Clever modules in build scripts (build-dependency only) | `cc` |
| `cuju-host-abi` | Host C ABI symbols and host artifact names, `#![no_std]` | none |
| `cuju-platform` | OS- and GPU-independent host contract and wire types | `bytemuck`, `bitflags` |
| `cuju-abi` | Clever FFI build pipeline and safe wrappers | `libloading` |
| `cuju-vulkan` | Vulkan renderer | `ash`; `naga` as a build-dependency only |
| `cuju-wayland` | Wayland client | `xkbcommon`; generated protocol code via `wayland-scanner` |
| `cuju-services` | Linux services: text, images, D-Bus portals, accessibility | `harfrust`, `skrifa`, `resvg`, `tiny-skia`, `png`, `zune-jpeg`, `image-webp`, `gif`, `zbus`, `accesskit_unix` |
| `cuju-testing` | Headless platform, software rasterizer, UI test harness | `png` |
| `cuju-runner` | App host loop and the Gallery runner binary | workspace crates |
| `cuju-host` | Host library for Clever apps: `libcuju_host.a` and `libcuju_host.so` | workspace crates |
| `cuju-cli` | The `cuju` command: `new`, `dev`, `test`, `build`, `doctor` | workspace crates |
| `cuju-windows`, `cuju-macos`, `cuju-ios`, `cuju-android` | Experimental platform shells | platform-specific |

Outside the workspace: `native/cuju-host-bridge`, a `#![no_std]` static library with its own `Cargo.lock` that depends only on `cuju-host-abi`. On Linux only hot reload uses it; the Windows, macOS, Android and iOS packaging scripts also build it.

### Constraints

- The normal (non-build) dependency graphs of the workspace and of the bridge contain no `winit`, `wgpu`, X11/XCB, `naga`, `tokio` or `zeno`. `scripts/verify.sh deps` enforces this.
- Clever is pinned to exactly the version in `clever-toolchain`.
- The crates are not published. Their build scripts read files elsewhere in the checkout (shaders, `clever-toolchain`, the example app), so they build only inside a full source tree.
- Apps depend on a checkout by path; there is no package registry.

## Documentation

The bilingual user documentation site is published at <https://eimsound.github.io/cuju/> (English source in [docs/index.md](docs/index.md), Simplified Chinese source in [docs/zh/index.md](docs/zh/index.md)).

To build the static site locally into `site/` (requires [uv](https://docs.astral.sh/uv/)):

```sh
bash scripts/build-docs.sh
```

See [scripts/build-docs.sh](./scripts/build-docs.sh) for the Zensical build invocations.

Key pages and repository documents:

- [docs/quickstart.md](docs/quickstart.md) ([中文](docs/zh/quickstart.md)): toolchain setup, `cuju new`, running examples and smokes, and the Web target.
- [docs/widgets-and-layout.md](docs/widgets-and-layout.md) ([中文](docs/zh/widgets-and-layout.md)): `impl Ui`, core `cuju.basic` widgets, layout containers, `SlotTable` state, focus, accessibility, `cuju.i18n`, and memoization.
- [docs/architecture.md](docs/architecture.md) ([中文](docs/zh/architecture.md)): how the engine, protocol, renderers, and platforms fit together.
- [docs/native-build.md](docs/native-build.md) ([中文](docs/zh/native-build.md)): native host architecture, single-binary Linux linking ([Native build strategy: single binary first](docs/native-build.md#native-build-strategy-single-binary-first)), light and dark themes, common commands, and the historical release/dev profile measurements ([Build profiles and build speed](docs/native-build.md#build-profiles-and-build-speed)).
- [docs/platform-testing.md](docs/platform-testing.md) ([中文](docs/zh/platform-testing.md)): real-device test procedure for Windows, macOS, Android, and iOS.
- [CONTRIBUTING.md](CONTRIBUTING.md), [SECURITY.md](SECURITY.md), [CHANGELOG.md](CHANGELOG.md).
- [.agents/docs/release-distribution.md](.agents/docs/release-distribution.md) and [.agents/docs/release-verification.md](.agents/docs/release-verification.md) are dated maintainer assessments (the latter ends with the maintainers' current release checklist), and [.agents/docs/axiomatic-design.md](.agents/docs/axiomatic-design.md) holds the design rules that code review applies. None of them is setup instructions.

## License

Cuju's own code is licensed under the MIT License ([LICENSE](LICENSE)). Third-party material keeps its own license. The WGSL shaders in `shaders/wgsl/` derived from Fuju, the shader code generated from them, the Clever translations of their functions in the CPU reference renderer, and the Rust and Clever functions ported from Fuju in the renderer/platform crates and core Clever modules (including `src/core/layout/relative.clvr` and `src/core/text/edit/{document_edit,line_bytes}.clvr`, which can compile into applications even without GPU shaders) remain under the Apache License 2.0 ([NOTICE](NOTICE)). [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md) lists that and the other third-party material in this repository, such as a Wayland protocol description, Unicode character data and WinUI design values, with their licenses, and the third-party code that is compiled into binaries built with Cuju, such as Rust crates, the Rust standard library, generated Wayland protocol code, and the Clever standard library and runtime.

---

## 中文快速上手

Cuju 是一个 UI 框架：声明式、保留式的 UI 核心用 [CleverLang](https://github.com/cleverlang/cleverlang) 编写，原生平台壳与渲染器用 Rust 编写。Linux 上直接对接 Wayland 与 Vulkan，不用 `winit`、`wgpu` 或 X11；同一个 Clever 应用也能在浏览器里通过 DOM 运行。

**状态：公开源码预览。** 没有发布版本，没有 crates.io 或 npm 包，API 不稳定，任何提交都可能改动。需要从本源码树构建，应用以路径依赖引用它。平台情况见上方 [Platforms](#platforms) 表：Linux（Wayland + Vulkan）与 Web（DOM）是本次预览的重点，Windows、macOS、Android、iOS 为实验性。

以下步骤只适用于 Debian / Ubuntu，均在本仓库（或解压后的源码包）根目录执行，不需要其他仓库。

```sh
# 1. 系统包：构建所需（C 编译器、clang、pkg-config、Wayland/xkbcommon 开发文件、wayland-scanner）
#    与运行所需（Vulkan 加载器与驱动、fontconfig 与字体）
sudo apt-get update
sudo apt-get install -y --no-install-recommends \
  build-essential pkg-config curl ca-certificates clang \
  libwayland-dev libwayland-bin wayland-protocols libxkbcommon-dev \
  libvulkan1 mesa-vulkan-drivers \
  libfontconfig1 fontconfig fonts-dejavu-core fonts-noto-cjk fonts-noto-color-emoji
# Web 目标（可选）：另装 lld（提供 wasm-ld）；Web 单元测试与 scripts/verify.sh 另需 Node.js 20+ 与 npm

# 2. Rust：1.95.0 或更新（CI 使用 1.99.1）；clippy 只有 scripts/verify.sh 需要
rustup toolchain install 1.99.1 --profile minimal --component clippy
export RUSTUP_TOOLCHAIN=1.99.1      # 只作用于当前 shell，不改 rustup 的全局默认
rustc --version

# 3. Clever 0.4.2：版本由 clever-toolchain 锁定；脚本校验 SHA-256 后解压到 ~/.cache/cuju/clever，
#    只打印 bin 目录，不改 shell 配置，每个新 shell 都要重新 export PATH
cd /path/to/cuju
CUJU_ROOT=$(pwd -P)
bin_dir=$(scripts/install-clever.sh)
export PATH="$bin_dir:$PATH"
clever --version

# 4. 构建 cuju CLI 与宿主库（分两条命令，-p cuju-host 单独构建才不会把示例应用带进宿主库；
#    第二条命令在 native/target/release 下同时产出 libcuju_host.a 与 libcuju_host.so）
cargo build --release --locked --manifest-path native/Cargo.toml -p cuju-cli
cargo build --release --locked --manifest-path native/Cargo.toml -p cuju-host
export PATH="$CUJU_ROOT/native/target/release:$PATH"

# 5. 检查环境
cuju doctor

# 6. 在仓库之外创建应用（--dir 就是应用目录本身）
cuju new hello --dir "$HOME/cuju-apps/hello" --cuju-path "$CUJU_ROOT"
cd "$HOME/cuju-apps/hello"

# 7. 测试与运行
cuju test --parity                   # clever check + fmt --check，再无头比较增量重绘与完整重绘（用 clang 编译）
cuju dev --headless --frames 2       # 无显示器编译并渲染 2 帧
cuju dev --hot-reload=false          # 在 Wayland 会话里打开窗口，关闭窗口即返回

# 8. 构建独立可执行文件并有界运行
cuju build                           # dist/debug/hello（--release 则为 dist/release/hello）
CUJU_HEADLESS=1 CUJU_FRAMES=2 timeout 60 ./dist/debug/hello
CUJU_AUTO_QUIT_MS=2000 timeout 60 ./dist/debug/hello      # 需要 Wayland 会话

# 9. Web 目标（可选，需要第 1 步的 clang 与可选的 lld 提供的 wasm-ld）
cuju build --target web              # dist/web
cuju dev --target web                # http://127.0.0.1:8080（--port 可改）
```

新开 shell 时，在仓库根目录重新执行第 2~4 步的 `export`：

```sh
export RUSTUP_TOOLCHAIN=1.99.1                       # 第 2 步用了它时
CUJU_ROOT=$(pwd -P)
bin_dir=$(scripts/install-clever.sh) && export PATH="$bin_dir:$PATH"   # 只复查已安装的 Clever
export PATH="$CUJU_ROOT/native/target/release:$PATH"
```

要点：

- **clang**：Linux 上也必须安装，不只是 Web 目标需要。`cuju test`（包括 `--parity`）用 `clang` 编译应用生成的 C（`CUJU_CC` 可指定其他编译器），`cuju doctor` 也只有找到 `clang` 或 `CUJU_CC` 才把 Linux 目标报告为就绪。
- **字体**：文本使用通过 fontconfig 找到的系统字体（`libfontconfig1`、`fontconfig`）。DejaVu 覆盖拉丁文字，Noto CJK 与 Noto Color Emoji 负责中日韩文字与 emoji 回退；Rust 的字体发现与回退测试要求这三者都在。
- **Rust 工具链**：`RUSTUP_TOOLCHAIN` 只作用于当前 shell；默认工具链已是 1.95.0 或更新时可以不设。只有想让所有 shell 都换工具链时才用 `rustup default 1.99.1`。已安装的工具链缺 clippy 时运行 `rustup component add clippy --toolchain 1.99.1`。
- **Node.js**：发行版自带的 `nodejs` 为 20 或更新时用 `sudo apt-get install nodejs npm`，先用 `node --version` 确认；有的发行版版本较旧，需要改用其他 Node.js 来源。
- **D-Bus（可选）**：Portal 功能、通知与无障碍走桌面会话提供的 D-Bus 会话总线；没有会话总线时这些功能不可用，应用其余部分照常运行。`dbus` 包（提供 `dbus-daemon`）只有 `scripts/verify.sh` 的 D-Bus 重启测试需要，未安装时这些测试会跳过。
- **`cuju doctor`**：命令总是以 0 退出，要看具体行。每个检查行以标签开头：`[OK]` 表示通过；`[WARN]` 表示缺少必需项，或覆盖变量（如 `CUJU_HOT_RELOAD_BIN`、`CUJU_HOST_LIB`）指向不存在的文件；`[OPT]` 表示缺少可选组件，该行会写明哪个流程需要它（`[OPT]` 标签出现之前构建的 `cuju` 会把这些行显示为 `[WARN]`）。完成第 1~4 步后：
  - `clever`、`libcuju_host.a`、`libcuju_host.so`、`cc`、`wayland-scanner`、`libvulkan.so.1` 必须为 `[OK]`。
  - `WAYLAND_DISPLAY` 只有开窗口时需要，无头运行不需要。
  - `clever-hot-reload`、`cuju-host-bridge` 只有热重载需要，`web-clang`、`wasm-ld`、`web-runtime` 只有 Web 目标（第 9 步）需要；配置之前可以是 `[OPT]`。
  - 有些行只是信息，无论装了什么都显示 `[OK]`：`rustup-targets`、`lld`、`wasm-opt`、`cargo-ndk`、`android-sdk`，Linux 机器上的 `xcode` 与 `msvc`，应用未启用 i18n 时的 `clever-i18n`，以及在应用目录之外运行时的 `cuju.toml`（`not in a Cuju project`）。要检查某个应用的 `cuju.toml`，在应用目录里再运行一次。
  - 报告最后是 `Cross-platform targets:` 一节，每个目标一行，标签为 `[ready]`、`[cross-check-only]` 或 `[missing]`。本快速上手要求 `linux` 为 `[ready]`，完成第 9 步后 `web` 也应为 `[ready]`；`windows`、`macos`、`android`、`ios` 只是信息，在 Linux 上显示 `[missing]` 属正常。
- 应用的 `clever.toml` 以**绝对路径**依赖本仓库（`[deps] cuju = { path = "..." }`），CLI 也从那里找宿主库。移动或删除仓库后要改这个路径，否则应用无法构建。
- Linux 上宿主库静态链接进可执行文件，运行时只需要第 1 步里的系统库。`CUJU_HEADLESS=1` 用软件渲染器、不开窗口，`CUJU_FRAMES` 设无头运行的帧数，`CUJU_AUTO_QUIT_MS` 让窗口在指定毫秒后关闭。
- 仓库内的测试（可选）：
  - `npm --prefix web test`：Web 运行时单元测试，需要 Node.js 20 或更新。
  - 浏览器 E2E：需要 [uv](https://docs.astral.sh/uv/)（用 Python 版 Playwright 运行），以及 `clang` 与 `lld`（测试会执行 `cuju build --target web`）。先用 `cargo build --locked --manifest-path native/Cargo.toml -p cuju-cli` 构建测试使用的 debug 版 CLI（`native/target/debug/cuju`），再运行 `uv run --with playwright playwright install chromium`（把 Chromium 下载到 `~/.cache/ms-playwright`）与 `uv run --with playwright python web/tests/e2e_chromium.py --skip fluent`。若 Chromium 因缺少系统库无法启动，`uv run --with playwright playwright install-deps chromium` 会通过 apt 安装它们（需要 `sudo`）。
  - `scripts/verify.sh`：运行与 CI 相同的 Linux 核心检查，不需要其他仓库。除第 1~3 步外还需要 `clippy`（第 2 步）、`lld`、Node.js 20+ 与 `npm`，由它的 `prereqs` 步骤检查。装有 `dbus-daemon`（`dbus` 包）时还会运行 D-Bus 重启测试，否则跳过并给出提示；`CUJU_VERIFY_REQUIRE_DBUS=1` 会把跳过变成失败。

可选组件（快速上手都不需要）：

- **热重载**：交互式 `cuju dev` 可以在 `clever-hot-reload`（独立工具，不在本仓库）下运行应用。CLI 依次查找：`CUJU_HOT_RELOAD_BIN` 指定的文件（指向不存在的文件时报错，不会跳过）、Cuju 仓库旁边兄弟仓库的构建产物 `../clever-hot-reload/build/clever-hot-reload`、`PATH`。`cuju doctor` 会显示是否找到。不传参数时，找到该工具就用热重载，找不到则打印提示（说明如何启用）后直接运行；`--hot-reload=true` 必须有该工具，没有时报错并给出安装指引；`--hot-reload=false` 与 `--headless` 总是直接运行，从不查找它。热重载模式下每次编辑只重链接很小的静态桥 `libcuju_host_bridge.a`（由 `native/cuju-host-bridge` 构建，缺失时 CLI 会从 Cuju 仓库构建），桥在运行时加载动态宿主库 `libcuju_host.so`（`CUJU_HOST_LIB` 与 `CUJU_HOST_BRIDGE_LIB` 可覆盖其来源）。
- **国际化**：新应用的 `cuju.toml` 默认 `[i18n] enabled = false`。启用后每次 `cuju build` / `dev` / `test` 都会运行 `clever-i18n` 生成器。CLI 依次查找：`[i18n].generator` 或 `CUJU_I18N_BIN`；然后递归遍历应用 `clever.toml` 的路径依赖，经由 `cuju.i18n` 依赖找到 `clever-i18n` 仓库，使用其中预构建的二进制，或从源码构建到 `~/.cache/cuju/tools`；最后是 `PATH`。`cuju-i18n/` 包依赖放在 Cuju 仓库旁边的 `clever-i18n` 仓库（`../clever-i18n`）。`clever-i18n` 是独立项目，不属于本次预览。
- **Fluent 设计系统与图标**：`cuju.fluent` 与 `cuju.icons.fluent` 是独立的 Clever 包，不在本仓库，也不属于本次预览。浏览器 E2E 的 `fluent` 套件需要它们：它构建 Cuju 仓库旁边 `cuju-fluent` 仓库（`../cuju-fluent`）中的 `examples/fluent_gallery`，或 `CUJU_FLUENT_GALLERY_DIR` 指定的目录，所以上面的命令跳过了它。

中英双语文档站发布在 <https://eimsound.github.io/cuju/zh/>（英文源见 [docs/index.md](docs/index.md)，简体中文源见 [docs/zh/index.md](docs/zh/index.md)）；本地可通过 [scripts/build-docs.sh](./scripts/build-docs.sh) 构建静态站点（需要安装 [uv](https://docs.astral.sh/uv/)）。原生构建参考已整理为双语页面 [docs/zh/native-build.md](docs/zh/native-build.md)（英文见 [docs/native-build.md](docs/native-build.md)），快速上手不需要其中任何内容。其中两节构建说明：

- [原生构建策略：单二进制优先](docs/zh/native-build.md#原生构建策略单二进制优先)：Linux 上 `cuju build` 如何链接成单个自包含可执行文件，以及热重载例外；其他平台的包仍使用动态宿主库，且为实验性。
- [构建 profile 与构建速度](docs/zh/native-build.md#构建-profile-与构建速度)：release profile 的取舍及其构建时间与体积测量；这些是维护者在一台机器上记录的历史数据，本次预览未重新测量。

该文档还包括架构概览、目录结构、明暗主题与常用命令。架构见 [docs/zh/architecture.md](docs/zh/architecture.md)。

许可：Cuju 自身代码采用 MIT 许可（[LICENSE](LICENSE)），第三方材料保留各自的许可。`shaders/wgsl/` 中源自 Fuju 的 WGSL 着色器、由其生成的着色器代码、CPU 参考渲染器中对其函数的 Clever 翻译，以及渲染器/平台 crate 和核心 Clever 模块中自 Fuju 移植的 Rust 与 Clever 函数（包括即使不包含 GPU 着色器也可能编译进应用的 `src/core/layout/relative.clvr` 与 `src/core/text/edit/{document_edit,line_bytes}.clvr`）仍采用 Apache License 2.0（见 [NOTICE](NOTICE)）。[THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md) 列出了这些以及本仓库中的其他第三方材料（如 Wayland 协议描述、Unicode 字符数据、WinUI 设计值）及其许可，还有编译进用 Cuju 构建的二进制的第三方代码（如 Rust crate、Rust 标准库、生成的 Wayland 协议代码、Clever 标准库与运行时）。
