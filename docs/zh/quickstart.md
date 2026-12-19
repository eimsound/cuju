# 快速上手

本文指导在 Debian 或 Ubuntu Linux 上从干净的源码仓库开始搭建 Cuju，不需要其他兄弟仓库。完成以下步骤后，你可以构建 `cuju` CLI 与宿主库、创建并运行原生 CleverLang 应用，以及构建可选的 Web 目标。

## 环境准备

### 1. 安装系统依赖

```sh
sudo apt-get update
sudo apt-get install -y --no-install-recommends \
  build-essential pkg-config curl ca-certificates clang \
  libwayland-dev libwayland-bin wayland-protocols libxkbcommon-dev \
  libvulkan1 mesa-vulkan-drivers \
  libfontconfig1 fontconfig fonts-dejavu-core fonts-noto-cjk fonts-noto-color-emoji
```

- **构建依赖。** C 编译器、`pkg-config`、Wayland 客户端与协议开发头文件、`wayland-scanner`（`libwayland-bin`）和 `xkbcommon` 头文件用于编译 Rust crate；`curl` 在第 3 步下载 Clever。
- **Linux 上也必须安装 `clang`。** `cuju test` 与 `cuju test --parity` 会调用 `clang` 编译应用生成的 C 代码（可通过 `CUJU_CC` 指定其他编译器），`cuju doctor` 也只在检测到 `clang` 或 `CUJU_CC` 时才把 `linux` 目标标为就绪。
- **Vulkan 与 Wayland 运行时。** `libvulkan1` 与 `mesa-vulkan-drivers` 提供 Vulkan 加载器、Mesa GPU 驱动与 lavapipe 软件驱动；其他显卡需要对应厂商驱动。打开窗口需要 Wayland 会话，无头运行不需要。
- **系统字体。** 文本通过 fontconfig 发现系统字体。DejaVu 覆盖拉丁字符，Noto CJK 与 Noto Color Emoji 负责中日韩与 emoji 回退；Rust 字体发现与回退测试要求三者都已安装。
- **可选 D-Bus。** 桌面 Portal、通知与无障碍依赖桌面会话提供的 D-Bus 会话总线；没有会话总线时这些功能不可用，应用其余部分照常运行。`dbus` 包（提供 `dbus-daemon`）只用于 `scripts/verify.sh` 中的 D-Bus 重启测试。
- **可选 Web 与校验工具。** 构建 `cuju build --target web` 需要额外安装 `lld`（提供 `wasm-ld`）。Web 单元测试与 `scripts/verify.sh` 还需要 Node.js 20 或更新版本及 `npm`。从 apt 安装后请用 `node --version` 核对版本，部分发行版默认仓库里的 `nodejs` 版本较旧。

### 2. 安装 Rust

Cuju 需要 Rust **1.95.0 或更新版本**（CI 使用 1.99.1），可通过 [rustup](https://rustup.rs) 安装：

```sh
rustup toolchain install 1.99.1 --profile minimal --component clippy
export RUSTUP_TOOLCHAIN=1.99.1
rustc --version
```

`RUSTUP_TOOLCHAIN` 只影响当前 shell，不会修改 rustup 的全局默认工具链。如果你的默认工具链已达到 1.95.0 或更新，可以不设该变量。只有在需要切换全部 shell 的工具链时才执行 `rustup default 1.99.1`。`clippy` 仅在运行 `scripts/verify.sh` 时需要。

### 3. 安装 Clever 0.3.0

仓库根目录的 `clever-toolchain` 锁定了精确的 Clever 版本。在 Linux x86_64 与 arm64 上，`scripts/install-clever.sh` 会从 GitHub 下载对应版本，校验 SHA-256 与文件大小，解压到 `~/.cache/cuju/clever`（或传入的目标目录），并在标准输出打印其 `bin` 目录。脚本不会修改你的 shell 配置文件。

在 Cuju 仓库根目录执行：

```sh
cd /path/to/cuju
CUJU_ROOT=$(pwd -P)
bin_dir=$(scripts/install-clever.sh)
export PATH="$bin_dir:$PATH"
clever --version
```

## 构建 CLI 与宿主库

分两条命令分别构建 `cuju-cli` 与 `cuju-host`：

```sh
cargo build --release --locked --manifest-path native/Cargo.toml -p cuju-cli
cargo build --release --locked --manifest-path native/Cargo.toml -p cuju-host
export PATH="$CUJU_ROOT/native/target/release:$PATH"
cuju --version
```

请显式构建 `-p cuju-cli` 与 `-p cuju-host`，不要用 `cargo build --workspace` 代替。全工作区（`--workspace`）构建会合并各成员的 feature，激活 `cuju-runner` 的默认 `static-app` feature（即 `cuju-abi/static-app`），从而把 Gallery 示例应用编译进 `libcuju_host.a` 与 `libcuju_host.so`。两条命令分开执行也与 `cuju build` 的构建方式一致，详见[原生构建](native-build.md#构建-profile-与构建速度)。

新开 shell 时，在 Cuju 仓库根目录重新执行环境变量导出：

```sh
export RUSTUP_TOOLCHAIN=1.99.1
CUJU_ROOT=$(pwd -P)
bin_dir=$(scripts/install-clever.sh) && export PATH="$bin_dir:$PATH"
export PATH="$CUJU_ROOT/native/target/release:$PATH"
```

## 用 `cuju doctor` 检查环境

```sh
cuju doctor
```

`cuju doctor` 始终返回退出码 `0`，需要逐行查看状态标签：

- `[OK]` 表示检查通过。完成上述步骤后，`clever`、`libcuju_host.a`、`libcuju_host.so`、`cc`、`wayland-scanner` 与 `libvulkan.so.1` 必须全部为 `[OK]`。
- `[WARN]` 表示缺少必需工具，或覆盖变量（例如 `CUJU_HOT_RELOAD_BIN`、`CUJU_HOST_LIB`）指向了不存在的文件。
- `[OPT]` 表示缺少可选组件，并会说明对应的工作流。`clever-hot-reload` 与 `cuju-host-bridge` 属于热重载，`web-clang`、`wasm-ld` 与 `web-runtime` 属于 Web 目标。
- `WAYLAND_DISPLAY` 只有打开桌面窗口时需要，无头运行不需要。
- 报告末尾的 `Cross-platform targets:` 会给每个目标标出 `[ready]`、`[cross-check-only]` 或 `[missing]`。此时 `linux` 应为 `[ready]`；安装 `lld` 后 `web` 也会变为 `[ready]`。在 Linux 主机上，`windows`、`macos`、`android` 与 `ios` 显示 `[missing]` 属于正常现象。

进入具体应用目录后再次运行 `cuju doctor`，可以顺带校验该应用的 `cuju.toml`。

## 创建 Cuju 应用

在 Cuju 仓库外部创建新项目：

```sh
cuju new hello --dir "$HOME/cuju-apps/hello" --cuju-path "$CUJU_ROOT"
cd "$HOME/cuju-apps/hello"
```

`--dir` 指定应用目录本身，`--app-id` 可自定义反向域名格式的应用 ID。省略 `--cuju-path` 时，`cuju new` 默认指向构建该 CLI 的 Cuju 仓库路径。

`cuju new` 会生成三个文件：

1. `clever.toml`，声明包名并以绝对路径依赖 `cuju`：

    ```toml
    [package]
    name = "hello"

    [deps]
    cuju = { path = "/path/to/cuju" }
    ```

    移动或删除 Cuju 仓库后需要同步修改这里的路径。

2. `cuju.toml`，保存窗口尺寸、资源嵌入、国际化配置与 Web 网络权限：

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

3. `src/main.clvr`，包含状态编解码、`impl Ui` 视图与 `main` 入口的 Clever 0.3.0 应用：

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

    `cuju new` 实际生成的模板在此基础上还带有点击次数统计、明暗主题切换按钮、`scrollView` 根容器、`wrap` 操作栏与 `memo` 摘要卡片。

## 测试、运行与构建

在应用目录下执行：

```sh
cuju test --parity
cuju dev --headless --frames 2
cuju dev --hot-reload=false
```

- `cuju test` 检查代码格式与类型，再以无头模式运行应用。`--parity` 会比对增量重绘与完整重建的结果，`--prove` 还会调用 `clever prove` 证明源码中的 `law`。
- `cuju dev --headless --frames 2` 编译应用并在不开窗的情况下渲染两帧；还支持 `--width`、`--height`、`--perf-hud`、`--disable-memo` 与 `--disable-patch`。
- `cuju dev --hot-reload=false` 直接编译一次并打开 Wayland 窗口，不查找 `clever-hot-reload`。

构建独立的 Linux 可执行文件：

```sh
cuju build
CUJU_HEADLESS=1 CUJU_FRAMES=2 timeout 60 ./dist/debug/hello
CUJU_AUTO_QUIT_MS=2000 timeout 60 ./dist/debug/hello
```

传入 `--release` 会把优化后的二进制输出到 `dist/release/hello`，传入 `--out-dir <DIR>` 可指定输出目录。Linux 上 `libcuju_host.a` 已静态链接进二进制，运行时只需要前面安装的系统共享库。

原生宿主支持的常用运行期环境变量：

- `CUJU_HEADLESS=1`：通过软件渲染器无头运行，不打开窗口。
- `CUJU_FRAMES=<N>`：设置无头运行渲染的总帧数。
- `CUJU_AUTO_QUIT_MS=<MS>`：窗口运行在指定毫秒数后自动退出。
- `CUJU_DARK_MODE=1` / `0`：在原生宿主上强制切换暗色或亮色主题。

## Web 目标

安装 `lld` 确保 `wasm-ld` 在 `PATH` 中，然后构建或本地预览 Web 应用：

```sh
cuju build --target web
cuju dev --target web --port 8080
```

`cuju build --target web` 会在 `dist/web` 生成静态部署包；`cuju dev --target web` 默认在 `http://127.0.0.1:8080` 提供本地服务。如需指定特定的 `clang` 或 `wasm-ld`，可设置 `CLEVER_CC` 与 `CLEVER_WASM_LD`。

## 运行仓库示例与 smoke 测试

在 Cuju 仓库根目录可以运行内置 Gallery 示例、Clever smoke 程序、Web 测试与完整的 Linux 核心校验脚本：

```sh
# 运行交互式 Gallery 示例
cargo run --manifest-path native/Cargo.toml -p cuju-runner

# 列出并运行 Clever smoke（每条都必须退出码为 0 且输出 1）
scripts/smoke.sh --list
scripts/smoke.sh uiSmokePrimitivesExtra

# 运行 Web 运行时单元测试（需要 Node.js 20+、clever、clang、wasm-ld）
npm --prefix web test

# 通过 uv 与 Playwright 运行浏览器 E2E（跳过外部 fluent 套件）
cargo build --locked --manifest-path native/Cargo.toml -p cuju-cli
uv run --with playwright playwright install chromium
uv run --with playwright python web/tests/e2e_chromium.py --skip fluent

# 查看并执行 Linux 核心 CI 校验步骤
scripts/verify.sh --list
scripts/verify.sh
```

如果 Chromium 因缺少系统库而无法启动，可执行 `uv run --with playwright playwright install-deps chromium` 安装依赖。

不要对 UI 或 Gallery 文件运行 `clever run ... --target c`，也不要对导入 `cuju` 的文件直接运行不限范围的 `clever test <file>`。测试单条 `law` 时请使用 `--law "<test 名称>"` 或 `--n 1` 并加上 `timeout`。

## 可选外部组件

以下独立仓库均不是快速上手的必需项：

- **热重载（`clever-hot-reload`）。** 未传 `--hot-reload` 时，`cuju dev` 按顺序查找 `CUJU_HOT_RELOAD_BIN`、`../clever-hot-reload/build/clever-hot-reload` 与 `PATH`。找到后启用热重载（每次编辑只重链接 `libcuju_host_bridge.a` 并动态加载 `libcuju_host.so`）；找不到则打印提示后直接运行。传入 `--hot-reload=true` 会强制要求该工具，传入 `--hot-reload=false` 则跳过查找。
- **国际化（`clever-i18n`）。** 在 `cuju.toml` 中开启 `[i18n] enabled = true` 后，`cuju build`、`cuju dev` 与 `cuju test` 会调用 `clever-i18n` 代码生成器。CLI 依次查找 `[i18n].generator`、`CUJU_I18N_BIN`、经 `cuju.i18n` 路径依赖找到的仓库与 `PATH`。
- **Fluent 设计系统（`cuju-fluent` 与 `cuju-icons-fluent`）。** 它们是独立的 Clever 包，只在运行浏览器 E2E 的 `fluent` 套件时需要（查找 `../cuju-fluent` 或 `CUJU_FLUENT_GALLERY_DIR`）。
