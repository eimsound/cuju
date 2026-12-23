# Quickstart

This guide sets up Cuju on Debian or Ubuntu Linux from a clean checkout with no sibling repositories. It builds the `cuju` CLI and host library, creates a new CleverLang app, tests and runs it natively, and builds the optional Web target.

## Prerequisites

### 1. System packages

Install the build, runtime, and font dependencies:

```sh
sudo apt-get update
sudo apt-get install -y --no-install-recommends \
  build-essential pkg-config curl ca-certificates clang \
  libwayland-dev libwayland-bin wayland-protocols libxkbcommon-dev \
  libvulkan1 mesa-vulkan-drivers \
  libfontconfig1 fontconfig fonts-dejavu-core fonts-noto-cjk fonts-noto-color-emoji
```

- **Build dependencies.** A C compiler, `pkg-config`, Wayland client and protocol headers, `wayland-scanner` from `libwayland-bin`, and `xkbcommon` headers build the Rust crates. `curl` downloads Clever in step 3.
- **Clang on Linux.** `cuju test` and `cuju test --parity` compile generated C code with `clang` unless `CUJU_CC` selects another compiler. `cuju doctor` marks the `linux` target ready only when it finds `clang` or `CUJU_CC`.
- **Vulkan and Wayland runtime.** `libvulkan1` and `mesa-vulkan-drivers` provide the Vulkan loader, Mesa GPU drivers, and the lavapipe software driver. Other GPUs need their vendor driver. A window requires a Wayland session, while headless runs work without one.
- **System fonts.** Cuju discovers fonts through fontconfig. DejaVu covers Latin text, while Noto CJK and Noto Color Emoji provide CJK and emoji fallback. Rust font discovery and fallback tests expect all three font packages.
- **Optional D-Bus.** Desktop portals, notifications, and accessibility use the session D-Bus provided by a desktop session. Without a session bus, those features stay inactive and the rest of the app runs normally. The `dbus` package, which provides `dbus-daemon`, is needed only for the D-Bus restart tests in `scripts/verify.sh`.
- **Optional Web and verification tools.** Install `lld` to provide `wasm-ld` for `cuju build --target web`. Web unit tests and `scripts/verify.sh` also require Node.js 20 or newer and `npm`. Check `node --version` after installing from apt because older distributions may ship an older Node.js release.

### 2. Rust

Cuju requires Rust 1.95.0 or newer, and CI uses 1.99.1. Install it with [rustup](https://rustup.rs):

```sh
rustup toolchain install 1.99.1 --profile minimal --component clippy
export RUSTUP_TOOLCHAIN=1.99.1
rustc --version
```

`RUSTUP_TOOLCHAIN` applies only to the current shell and leaves your default toolchain unchanged. If your default toolchain already reports 1.95.0 or newer, you may leave `RUSTUP_TOOLCHAIN` unset. Run `rustup default 1.99.1` only if you want to switch every shell. `clippy` is required only for `scripts/verify.sh`.

### 3. Clever 0.4.2

The root `clever-toolchain` file pins the exact Clever compiler version. On Linux x86_64 and arm64, `scripts/install-clever.sh` downloads that release from GitHub, verifies its SHA-256 digest and byte size, extracts it under `~/.cache/cuju/clever` (or a directory passed as an argument), and prints its `bin` directory on stdout. It does not edit your shell profile.

Run these commands from the root of your Cuju checkout:

```sh
cd /path/to/cuju
CUJU_ROOT=$(pwd -P)
bin_dir=$(scripts/install-clever.sh)
export PATH="$bin_dir:$PATH"
clever --version
```

## Build the CLI and host library

Build `cuju-cli` and `cuju-host` as two separate commands:

```sh
cargo build --release --locked --manifest-path native/Cargo.toml -p cuju-cli
cargo build --release --locked --manifest-path native/Cargo.toml -p cuju-host
export PATH="$CUJU_ROOT/native/target/release:$PATH"
cuju --version
```

Build `-p cuju-cli` and `-p cuju-host` explicitly instead of running `cargo build --workspace`. Workspace-wide (`--workspace`) feature unification activates `cuju-runner`'s default `static-app` feature (`cuju-abi/static-app`), which would compile the Gallery example into `libcuju_host.a` and `libcuju_host.so`. Keeping the two commands separate matches what `cuju build` runs; see [Native build](native-build.md#build-profiles-and-build-speed) for details.

In a new shell, re-run the environment exports from the Cuju checkout root:

```sh
export RUSTUP_TOOLCHAIN=1.99.1
CUJU_ROOT=$(pwd -P)
bin_dir=$(scripts/install-clever.sh) && export PATH="$bin_dir:$PATH"
export PATH="$CUJU_ROOT/native/target/release:$PATH"
```

## Check the setup with `cuju doctor`

```sh
cuju doctor
```

`cuju doctor` always exits with code `0`, so inspect each status line:

- `[OK]` marks a passing check. After the steps above, `clever`, `libcuju_host.a`, `libcuju_host.so`, `cc`, `wayland-scanner`, and `libvulkan.so.1` must report `[OK]`.
- `[WARN]` marks a missing required tool or an override variable such as `CUJU_HOT_RELOAD_BIN` or `CUJU_HOST_LIB` that points to a missing file.
- `[OPT]` marks a missing optional component and names the workflow that uses it. `clever-hot-reload` and `cuju-host-bridge` belong to hot reload, while `web-clang`, `wasm-ld`, and `web-runtime` belong to the Web target.
- `WAYLAND_DISPLAY` is needed only when opening a window. Headless runs succeed without it.
- The `Cross-platform targets:` section at the end tags each target `[ready]`, `[cross-check-only]`, or `[missing]`. Expect `linux` to report `[ready]`, and `web` to report `[ready]` once `lld` is installed. On Linux, `[missing]` is expected for `windows`, `macos`, `android`, and `ios`.

Run `cuju doctor` again inside an app directory to validate that app's `cuju.toml`.

## Create a Cuju app

Create a new project outside the Cuju checkout:

```sh
cuju new hello --dir "$HOME/cuju-apps/hello" --cuju-path "$CUJU_ROOT"
cd "$HOME/cuju-apps/hello"
```

`--dir` is the target directory for the app, and `--app-id` sets a custom reverse-DNS application ID. If you omit `--cuju-path`, `cuju new` points the app at the checkout that built the CLI.

`cuju new` generates three files:

1. `clever.toml`, which declares the package name and an absolute path dependency on `cuju`:

    ```toml
    [package]
    name = "hello"

    [deps]
    cuju = { path = "/path/to/cuju" }
    ```

    If you move or delete the Cuju checkout, update this path.

2. `cuju.toml`, which holds window dimensions, asset embedding, i18n configuration, and Web network permissions:

    ```toml
    [app]
    name = "hello"
    app_id = "org.cuju.hello"
    version = "0.1.0"
    title = "hello"
    entry = "src/main.clvr"
    width = 960
    height = 640
    min_width = 320
    min_height = 240
    # dark_mode = true     # always dark (false: always light); omit to follow OS theme

    [assets]
    dir = "assets"
    embed = true

    [i18n]
    enabled = false
    locales_dir = "locales"
    out_dir = "src/i18n"
    default_locale = "en"

    [permissions]
    network = false     # true: the web app may fetch from other sites
    ```

3. `src/main.clvr`, a Clever 0.4.2 app with state serialization, an `impl Ui` view, and a `main` entry point:

    ```clever
    package hello

    import cuju.core.*
    import cuju.basic.*
    import cuju.app.*

    data AppModel(val counter: I32)

    fun appInit(): AppModel = AppModel(counter = 0i32)

    fun appEncodeState(model: &AppModel, output: &mut Buf<U8>) {
      output.clear()
      writeI32Le(output, model.counter)
    }

    fun appDecodeState(bytes: &Slice<U8>): AppModel? {
      if (bytes.len != 4u64) { return null }
      Some(AppModel(counter = bitsToI32(bytes.loadLe32(0u64))))
    }

    impl Ui {
      fun appView(&mut this, model: &mut AppModel) {
        val count = model.counter
        column(Style(pad = 16.0f32, gap = 12.0f32)) {
          label("app.counter", "Counter: $count", bold = true)
          row(Style(gap = 8.0f32)) {
            val _dec = button("app.dec", "-") {
              model = model.copy(counter = model.counter -% 1i32)
            }
            val _inc = button("app.inc", "+", primary = true) {
              model = model.copy(counter = model.counter +% 1i32)
            }
          }
        }
      }
    }

    fun main(io: Io, host: &mut CujuHost): U8 {
      val (_, _, _, _, _, _, _, _) = io
      val config = cujuAppConfig(
        title = "hello",
        appId = "org.cuju.hello",
        width = 960u32,
        height = 640u32,
        minWidth = 320u32,
        minHeight = 240u32,
        themeMode = CujuThemeMode.System
      )
      cujuHostRun(
        host,
        config,
        appInit(),
        onRestore = { raw -> appDecodeState(raw) },
        onSave = { model, output -> appEncodeState(model, output) },
        view = { model -> appView(model) }
      )
    }
    ```

    The actual starter generated by `cuju new` adds click counting, a light/dark theme toggle button, a `scrollView` root, a `wrap` action row, and a `memo` summary box.

## Test, run, and build

From the app directory:

```sh
cuju test --parity
cuju dev --headless --frames 2
cuju dev --hot-reload=false
```

- `cuju test` checks formatting and types, then runs the app headlessly. `--parity` compares incremental retained redraws against full rebuilds, and `--prove` also runs `clever prove` on laws in the app.
- `cuju dev --headless --frames 2` compiles the app and renders two frames without opening a window. Additional flags include `--width`, `--height`, `--perf-hud`, `--disable-memo`, and `--disable-patch`.
- `cuju dev --hot-reload=false` compiles once and opens a Wayland window directly without searching for `clever-hot-reload`.

Build a standalone Linux executable:

```sh
cuju build
CUJU_HEADLESS=1 CUJU_FRAMES=2 timeout 60 ./dist/debug/hello
CUJU_AUTO_QUIT_MS=2000 timeout 60 ./dist/debug/hello
```

Pass `--release` to write an optimized binary to `dist/release/hello`, or `--out-dir <DIR>` to pick another output folder. On Linux, `libcuju_host.a` links statically into the binary, so the executable needs only the system runtime libraries installed earlier.

Runtime environment variables supported by the native host:

- `CUJU_HEADLESS=1` renders through the software renderer without opening a window.
- `CUJU_FRAMES=<N>` sets how many frames a headless run renders before exiting.
- `CUJU_AUTO_QUIT_MS=<MS>` closes a windowed run after the given number of milliseconds.
- `CUJU_DARK_MODE=1` forces dark mode and `CUJU_DARK_MODE=0` forces light mode on native hosts.

## Web target

Install `lld` so `wasm-ld` is on `PATH`, then build or serve the app in a browser:

```sh
cuju build --target web
cuju dev --target web --port 8080
```

`cuju build --target web` writes a static bundle to `dist/web`. `cuju dev --target web` serves the bundle on `http://127.0.0.1:8080` by default. Set `CLEVER_CC` and `CLEVER_WASM_LD` if you want the CLI to use specific `clang` or `wasm-ld` binaries.

## Run repository examples and smokes

From the Cuju checkout root, you can run the built-in Gallery app, Clever smoke programs, Web tests, and the full Linux verification script:

```sh
# Run the interactive Gallery example
cargo run --manifest-path native/Cargo.toml -p cuju-runner

# List and run Clever smoke programs (each must exit 0 and print 1)
scripts/smoke.sh --list
scripts/smoke.sh uiSmokePrimitivesExtra

# Run Web runtime unit tests (requires Node.js 20+, clever, clang, wasm-ld)
npm --prefix web test

# Run browser E2E tests via uv and Playwright (skipping the external fluent suite)
cargo build --locked --manifest-path native/Cargo.toml -p cuju-cli
uv run --with playwright playwright install chromium
uv run --with playwright python web/tests/e2e_chromium.py --skip fluent

# List and run the Linux core CI steps
scripts/verify.sh --list
scripts/verify.sh
```

If Chromium fails to start because system libraries are missing, run `uv run --with playwright playwright install-deps chromium`.

Never run `clever run ... --target c` on UI or Gallery files, and never run an unbounded `clever test <file>` on files that import `cuju`. Always bound Clever test runs with `--law "<test name>"` or `--n 1` and wrap them in `timeout`.

## Optional external components

None of the following repositories are needed for the quickstart:

- **Hot reload (`clever-hot-reload`).** Without `--hot-reload`, `cuju dev` looks for `clever-hot-reload` in `CUJU_HOT_RELOAD_BIN`, then `../clever-hot-reload/build/clever-hot-reload`, then `PATH`. When found, it relinks only `libcuju_host_bridge.a` on each edit and loads `libcuju_host.so` at run time. Pass `--hot-reload=true` to require the tool or `--hot-reload=false` to skip lookup.
- **Internationalization (`clever-i18n`).** Setting `[i18n] enabled = true` in `cuju.toml` invokes the `clever-i18n` code generator during `cuju build`, `cuju dev`, and `cuju test`. The CLI looks in `[i18n].generator`, `CUJU_I18N_BIN`, path dependencies reachable via `cuju.i18n`, and `PATH`.
- **Fluent design system (`cuju-fluent` and `cuju-icons-fluent`).** These separate packages supply Fluent components and icons and are used only by the `fluent` browser E2E suite (`../cuju-fluent` or `CUJU_FLUENT_GALLERY_DIR`).
