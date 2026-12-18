# Cuju 原生构建参考（中文）

本文保留原 `README.md` 的中文参考内容：架构概览、目录结构、原生单二进制构建策略、明暗主题、常用命令，以及构建 profile 的取舍与测量表。安装与快速上手见 [README](../README.md#中文快速上手)。

与原 README 相比，只更正了已知过时的事实：Rust 工作区成员数（15 个成员，另有独立的 `cuju-host-bridge`）、`cuju-services` 的依赖（不依赖 `zeno`）、`cuju-host-bridge` 的用途、热重载默认值的表述，以及代码组织说明的链接（改指 [docs/architecture.md](architecture.md)）。各测量表是维护者在自己机器上记录的历史数据，原样保留，未重新测量。

## 架构概览

Cuju 是一个以 **CleverLang** 作为声明式/保留式 UI 核心、以**原生 Rust 平台壳**承担宿主与渲染的跨平台 UI 框架。Linux 上直接对接纯原生 Wayland 客户端与原生 Vulkan 渲染器，正常依赖图中严格保持**零 `winit`、零 `wgpu`、零 X11/XCB**。

- **UI 核心（`src/`，package `cuju` / 模块 `cuju.core`）**：纯 CleverLang `0.3.0+` 标准目录模块实现（`clever-toolchain = 0.3.0`，内置 `std`、支持 `#32` 固有 `impl` 块与 `#33` Receiver Lambdas，零 OS 依赖），涵盖协议定义、布局、主题、文本编辑、Arena/Memo 保留树、`impl Ui` + Receiver Lambda + `Style(...)` 声明式 DSL、GPU Scene 编排与 Semantic PaintSink 流。
- **原生宿主层（`native/`）**：15 个成员的 Rust 工作区，依赖严格单向；各 crate 的纯逻辑也用 CleverLang 编写，构建期编译后静态链接：
  - `cuju-clever-build`：在构建脚本里编译上述 CleverLang 模块（仅限 `build-dependencies`）。
  - `cuju-host-abi`：宿主 C ABI 符号、哨兵与三种宿主产物文件名/覆盖环境变量的单一真源（`#![no_std]`）。
  - `cuju-platform`：100% OS/GPU 无关的宿主契约与共享 POD 类型（仅依赖 `bytemuck`、`bitflags`）。
  - `cuju-abi`：Clever C11/Rust FFI 构建管线（`clever c --trap=return` / `clever rust --trap=return` + `cc`）、安全包装与热重载桥接。
  - `cuju-vulkan`：原生 Vulkan 渲染器（基于 `ash` 动态加载），构建期通过 `naga` 将 WGSL 编译为 SPIR-V（`naga` 仅限 `build-dependencies`）。
  - `cuju-wayland`：原生 Wayland 客户端（`wayland-scanner` + `libwayland-client` + `xkbcommon`）。
  - `cuju-services`：Linux 原生系统服务（`harfrust`/`skrifa` 文本、`resvg`/`tiny-skia` 与 PNG/JPEG/WebP/GIF 图像解码、运行时加载的 fontconfig、`zbus` D-Bus Portal、`accesskit_unix`）。
  - `cuju-testing`：无头测试平台、软件光栅器与一致性验证工具。
  - `cuju-runner`：宿主运行入口与端到端组装二进制。
  - `cuju-host`：供纯 Clever 入口通过 `cap class CujuHost` 调用的宿主库，同时产出静态库 `libcuju_host.a`（单二进制默认）与动态库 `libcuju_host.so` / `.dylib` / `.dll`（热重载）。
  - `cuju-cli`：统一 `cuju` 命令行（脚手架、开发、测试、构建、诊断）。
  - `cuju-windows` / `cuju-macos` / `cuju-ios` / `cuju-android`：其他平台壳（实验性）。
- **`cuju-host-bridge`（`native/cuju-host-bridge/`）**：不在上述工作区内，自带 `[workspace]`、`Cargo.lock` 与 profile 的 `#![no_std]` 动态加载桥。Linux 上只有热重载用到它；Windows / macOS / Android / iOS 的打包脚本也会构建它。

## 目录结构

```text
cuju/
├── clever-toolchain    # 锁定 Clever 工具链 (0.3.0)
├── clever.toml         # 根包清单 (package cuju，内置 std)
├── src/                # CleverLang 源码树；每个子目录是一个模块
│   ├── lib.clvr        # 根门面：import cuju.* = core + headless + app
│   ├── core/           # foundation / protocol / layout / render / tree / text / ui
│   ├── headless/       # 无样式交互原语、虚拟化集合、设计系统底座
│   ├── app/            # host / router / effect / platform / desktop
│   └── basic/          # 参考控件，一个控件一个文件 (import cuju.basic.*)
├── tests/              # 独立入口的 Clever smoke（按主题分文件，互相不可引用）
├── cuju-i18n/          # 国际化桥接包 (package cuju.i18n)
├── examples/gallery/   # 示例应用与 ABI 导出入口 (cuju.gallery, src/main.clvr；自测入口 src/gallery_smoke.clvr)
├── protocol/           # 线格式 schema
├── shaders/wgsl/       # 统一 WGSL 着色器源码
├── web/                # 零依赖 ESM Web 运行时（入口文件 + 同名子目录）
├── scripts/            # 安装 Clever、smoke 与 Linux 核心校验脚本
└── native/             # 15 成员 Rust 工作区 (edition = 2024) + 独立的 cuju-host-bridge
    ├── cuju-clever-build/ # 构建期编译各 crate 的 Clever 模块
    ├── cuju-host-abi/  # 宿主 C ABI 与产物文件名单一真源
    ├── cuju-platform/  # 宿主契约与线格式
    ├── cuju-abi/       # Clever FFI 构建与热重载
    ├── cuju-vulkan/    # Vulkan 渲染器
    ├── cuju-wayland/   # Wayland 客户端
    ├── cuju-services/  # 文本、图像、Portal、无障碍、Effect 执行
    ├── cuju-testing/   # 无头平台、软件光栅器、UI DSL、Inspector
    ├── cuju-runner/    # AppHost 与端到端二进制
    ├── cuju-host/      # 供 Clever 入口调用的宿主库（静态 .a + 动态 .so）
    ├── cuju-cli/       # cuju new / dev / test / build / doctor
    ├── cuju-windows/   # Win32 + D3D11（实验性）
    ├── cuju-macos/     # AppKit + Metal（实验性）
    ├── cuju-ios/       # UIKit + Metal（实验性）
    ├── cuju-android/   # Android + Vulkan（实验性）
    └── cuju-host-bridge/ # no_std 动态加载桥（独立 crate，不在工作区内）
```

代码组织与依赖方向见 [docs/architecture.md](architecture.md)。

## 原生构建策略：单二进制优先

`cuju build`（`--target native` / `linux`）在 Linux 上产出**单个自包含可执行文件**：

- `clever c --exe --split-units --caps=host` 按顺序链接：系统 `libm.so.6`（置于任何 Rust `staticlib` 之前，避免 `compiler_builtins` 弱符号遮蔽 `libm`）→ 静态宿主库 `libcuju_host.a` → `libwayland-client.so.0`、`libwayland-cursor.so.0`、`libxkbcommon.so.0`，以及再次的 `libm.so.6`（GCC 默认 `--as-needed` 时，只有静态库之后的条目能解析其中的 `libm` 引用）。GNU `ld` 只写入可移植的 `DT_NEEDED: <soname>`。
- Clever 会对每个 `--link` 参数调用 `IO.FS.readBinFile` 计算缓存哈希，因此**每个 `--link` 都必须是真实存在的文件路径**，绝不传 `-lwayland-client` 之类的标志。系统库按以下顺序解析：显式覆盖 `CUJU_LIBM` / `CUJU_LIBWAYLAND_CLIENT` / `CUJU_LIBWAYLAND_CURSOR` / `CUJU_LIBXKBCOMMON` → `pkg-config --variable=libdir` → 标准多架构库目录 → `ldconfig -p`。
- 输出目录中**不含** `libcuju_host.so`，`BuildSummary.host_library` 为 `None`；只拷贝可执行文件到任意空目录即可运行（如 `CUJU_HEADLESS=1 CUJU_FRAMES=2 ./app`），无需 `CUJU_HOST_LIB`。
- 在非 Linux 主机上执行 `cuju build --target linux` 时，生成的 `build_linux.sh` 与 `package_manifest.json` 同样走静态链接 `libcuju_host.a` + 系统共享库的单二进制路径。
- `cuju dev --headless` 与 `cuju dev --hot-reload=false` 在 Linux 上同样链接为单二进制，只解析 `libcuju_host.a`。

**热重载例外**：交互式 `cuju dev` 的热重载模式（由 `clever-hot-reload` 驱动）每次编辑只重链接很小的 `libcuju_host_bridge.a`，桥在运行时通过 `CUJU_HOST_LIB` 加载 `libcuju_host.so`，以保持毫秒级重链接；该模式不需要 `libcuju_host.a`。不传 `--hot-reload` 时，找到 `clever-hot-reload`（依次查找 `CUJU_HOT_RELOAD_BIN`、Cuju 仓库旁边的 `../clever-hot-reload/build/clever-hot-reload`、`PATH`）就用热重载，找不到则提示后按上面的单二进制方式直接运行；`--hot-reload=true` 必须有该工具，`--hot-reload=false` 总是直接运行。Windows / macOS / Android / iOS 的平台包目前仍使用动态宿主库。

三种宿主产物的文件名与覆盖变量（`CUJU_HOST_STATIC_LIB`、`CUJU_HOST_LIB`、`CUJU_HOST_BRIDGE_LIB`）全部来自 `cuju-host-abi`（`host_static_library_name_for_os` / `host_library_name_for_os` / `host_bridge_library_name_for_os`），CLI 不手工镜像任何文件名；`cuju doctor` 会分别报告 `libcuju_host.a`、`cuju-host-bridge` 与动态宿主库的状态。

```sh
cargo build --release --manifest-path native/Cargo.toml -p cuju-host   # 同时产出 libcuju_host.a 与 libcuju_host.so
cuju build path/to/app && ldd path/to/app/dist/debug/<app>             # 不应出现 libcuju_host.so
```

## 应用的明暗主题

应用默认跟随系统（Web 端跟随浏览器）的明暗模式，系统切换时随之切换。需要固定某一种时：

| 想要 | `cuju.toml` `[app]` | 自带 `main` 的应用 |
|---|---|---|
| 跟随系统（默认） | 不写 `dark_mode` | `cujuAppConfig(...)` |
| 始终亮色 | `dark_mode = false` | `cujuAppConfig(..., themeMode = CujuThemeMode.Light)` |
| 始终暗色 | `dark_mode = true` | `cujuAppConfig(..., themeMode = CujuThemeMode.Dark)` |

自带 `main` 的应用在原生端以 `themeMode` 为准，Web 端仍读 `cuju.toml`，两处应写成一致。无系统设置可跟随的无头运行按亮色处理。调试时可用环境变量 `CUJU_DARK_MODE=1`（暗）或 `0`（亮）覆盖原生端的设置。

## 常用构建与校验命令

### CleverLang 检查与格式化

```sh
clever check src/lib.clvr
clever check src/core/ui/smoke/smoke.clvr            # 单个文件；lib.clvr 只检查门面可达的声明
clever check examples/gallery/src/main.clvr
clever check examples/gallery/src/gallery_smoke.clvr   # 自测入口，应用入口不引用它
fdfind -e clvr . src tests examples -X clever fmt --check
fdfind -e clvr . src tests examples -j 4 -x clever check   # 全量
```

### Rust 工作区检查、测试与运行

```sh
cargo check --manifest-path native/Cargo.toml --workspace --all-targets
cargo test --manifest-path native/Cargo.toml --workspace
cargo clippy --manifest-path native/Cargo.toml --workspace --all-targets -- -D warnings
cargo tree --manifest-path native/Cargo.toml --workspace -e normal
cargo run --manifest-path native/Cargo.toml -p cuju-runner
```

### 构建 profile 与构建速度

**示例应用只在 `cuju-runner` 里编译**：`cuju-runner` 的 `static-app` feature（默认开启，转发给 `cuju-abi/static-app` 与 `cuju-testing/static-app`）让 `cuju-abi` 的构建脚本把 Gallery（或 `CUJU_APP_ENTRY`）编译成 C 并静态链接，供 `cargo run -p cuju-runner` 与 Gallery 测试使用，用法不变。工作区依赖表里 `cuju-runner` 写成 `default-features = false`，因此 `cuju-host`（以及以路径依赖引用它的外部工作区，如 fluent-combo）永远不编译示例应用；`cuju-host` 的单元测试 `dependency_feature_guard` 用 `cargo tree -i cuju-abi -e features` 守住这一点（只查询本机平台的依赖图，所以只需要普通 `cargo test` 已有的源码，离线也能运行；`cuju-host` 只经由与平台无关的依赖到达 `cuju-abi`，所以本机的结论对每个平台都成立）。

- 构建宿主库请用 `-p cuju-host`（`cuju` CLI 本来就这样做）。`cargo build --workspace` 会把各成员的 feature 合并，这时 `cuju-runner` 的默认 feature 会让同一次构建里的 `libcuju_host.a` 也带上 Gallery。
- 不带示例应用的 runner：`cargo run --manifest-path native/Cargo.toml -p cuju-runner --no-default-features -- --hot-reload`。不带 `--hot-reload` 运行会得到 `RunnerError::StaticAppNotLinked`，不会 panic。

**Clever 构建脚本**（`cuju-clever-build`）同时启动 `clever c --trap=return --cache` 与 `clever rust --trap=return`，两者都失败时错误信息会列出两条（含命令行与工作目录）。`--cache` 是编译器自带的内容寻址缓存，命中时写出逐字节相同的 C，位置为 `$CLEVER_CACHE/units`，未设置时为 `$XDG_CACHE_HOME/clever/units` 或 `~/.cache/clever/units`。它有两级：源码级的键为编译器二进制哈希 + 编译选项 + 命令行上的入口路径 + 合并后的完整源码，命中时连前端都跳过；程序级的键为检查后的程序，只跳过降级、优化与 C 生成。构建脚本在入口所在目录里以相对文件名（如 `lib.clvr`）调用 `clever`，所以清空的 `target/` 与另一个 worktree 都命中源码级：`cuju-testing` 的 `clever c` 未命中 6.9 s、源码级 0.08 s（绝对路径时只能命中程序级，0.42 s），`cuju-platform` / `cuju-runner` 为 0.37 / 0.78 s → 0.05 s。依赖其他 Clever 包的入口（Gallery）的合并源码里记录着各包文件的路径，换一个 checkout 只能命中程序级：20.5 s → 2.9 s（同一 checkout 内仍是源码级）。

**release profile**（`native/Cargo.toml`）：thin LTO、`codegen-units = 1`、`opt-level = 3`、`panic = "unwind"`（宿主 C ABI 用 `catch_unwind` 拦截 panic）；只有一份简短、带注释的**冷** crate 清单设为 `opt-level = "s"`：`zbus`、`zvariant`、`zbus_names`，以及无障碍桥的 AT-SPI 一侧 `accesskit_unix`、`accesskit_atspi_common`、`atspi`、`atspi-common`、`atspi-proxies`（门户、通知、外观设置，以及只在辅助技术连接时才运行的 AT-SPI；每帧应用 diff 的无障碍树镜像在 `cuju-services`，仍为 3）。列冷 crate 而不是热 crate：漏列一个只多几十 KB，不会变慢。试过但未采用的 `"s"` 默认 + 热点清单漏掉了 `cuju-platform`，每个 GPU 帧都要执行的 `decode_scene` 因而耗时为全部 `3` 时的 4.6 倍。新加入冷清单的 crate 必须证明不在任何逐帧、逐输入事件、文本、图像解码与引擎路径上，且能省下约 50 KB 以上：zbus 之下的异步运行时（`async-io`、`async-executor` 等）与 `accesskit_consumer` 共 16 个 crate 测过，合计只省 44 KB，未列入；JPEG / WebP / GIF 解码是应用可用的库功能，保持 3。thin LTO 的链接后优化与代码生成按产出产物的 crate（`cuju-host`，为 3）的 opt-level 进行，冷 crate 的 `"s"` 作为函数属性保留下来。Rust staticlib 只采用顶层工作区的 profile，所以把 `cuju-host` 链进自己 staticlib 的工作区需自带 profile，两者无法共用：fluent-combo 的在 `fluent-combo/native/fluent-combo-static/Cargo.toml`，那个应用速度优先，所有 crate 都按 3 编译。`cuju-host-bridge` 不在本工作区，保留自己的 `panic = "abort"` profile。

构建时间与体积：16 核机器上限定 8 个 CPU（`taskset -c 0-7`、`-j 8`），各 profile 交替测量两轮取最快；冷构建为独立 `target/` 与空 `CLEVER_CACHE`；“改 host / 改 runner”指在 `cuju-host` / `cuju-runner` 的 `lib.rs` 追加一个函数后的增量构建；应用可执行文件为 `cuju new` 生成的应用以 `cuju build --release` 链接该 `libcuju_host.a` 后再 `strip`。（`cargo build --release -p cuju-host` 不再编译 Gallery 之前，冷构建约 111 s。）

| `cargo build --release -p cuju-host` | 冷构建 | 改 host | 改 runner | `libcuju_host.so`（strip） | 应用可执行文件（strip） |
|---|---|---|---|---|---|
| 全部 `3` | 66.1 s | 2.7 s | 8.9 s | 11.63 MB | 21.53 MB |
| 全部 `"s"` | 52.9 s | 1.0 s | 3.5 s | 9.97 MB | 18.24 MB |
| 未采用：`"s"` + 热点清单（`cuju-host` 为 3） | 56.8 s | 2.9 s | 5.6 s | 10.53 MB | 19.24 MB |
| **采用**：`3` + 冷清单 | 62.1 s | 2.8 s | 9.2 s | 10.95 MB | 19.88 MB |

改 runner 比热点清单方案慢约 3.6 s，因为 `cuju-runner` 的逐帧宿主循环按 3 编译，而那份清单漏掉了它。

性能：相对全部 `3` 的耗时比，各 profile 交替运行五轮、钉在同一个 CPU 上取最快。软件光栅器为 Gallery 1280×800 重放；编解码路径用 Gallery 第一帧的真实数据流（场景 12.8 KB、PaintSink 112 条、无障碍树 33 条）：

| 路径 | 全部 `"s"` | `"s"` + 热点清单（未采用） | **采用** |
|---|---|---|---|
| 软件光栅器（亮 / 暗） | 1.00 / 1.00 | 1.00 / 1.00 | 1.00 / 1.00 |
| 文本整形 | 1.13 | 0.99 | 1.00 |
| 字形光栅化 | 2.68 | 1.00 | 1.00 |
| `decode_scene` | 4.44 | 4.57 | 1.00 |
| `encode_scene` | 1.54 | 1.44 | 0.99 |
| `decode_paint_ops` / `encode_paint_ops` | 1.67 / 1.27 | 1.66 / 1.26 | 0.98 / 0.99 |
| `decode_a11y_diff` / `encode_a11y_diff` | 2.04 / 1.11 | 2.01 / 1.09 | 1.03 / 1.00 |
| `decode_platform_cmds` | 1.29 | 1.24 | 1.00 |
| 输入事件编码 + 解码（64 个指针移动） | 1.23 | 1.17 | 1.00 |
| PNG 解码（2560×1440） | 1.96 | 0.99 | 0.99 |
| JPEG 解码 | 1.17 | 0.98 | 1.00 |
| WebP 无损 / 有损解码（1280×720） | 1.66 / 1.70 | 1.00 / 1.00 | 1.03 / 1.00 |
| SVG 光栅化（1280×800） | 5.61 | 0.99 | 1.00 |

**dev profile**：`debug = "line-tables-only"`（工作区与依赖都保留行号表，panic 与 backtrace 仍有 `file:line`）。需要调试器查看变量时用 `CARGO_PROFILE_DEV_DEBUG=true cargo build ...`。

| `cargo build -p cuju-host`（dev） | 冷构建 | `libcuju_host.a` | `cuju build` 重新链接 | `cuju build` 无改动 |
|---|---|---|---|---|
| 改动前（完整调试信息，编译 Gallery） | 142 s | 774 MB | – | – |
| 完整调试信息（不编译 Gallery） | 44.7 / 52.7 s | 685 MB | 6.34 s | 1.04 s |
| **采用**：`line-tables-only` | 40.6 / 52.2 s | 353 MB | 5.13 s | 0.59 s |
| `line-tables-only` + 依赖无调试信息（未采用） | – | 299 MB | 4.95 s | 0.51 s |

依赖完全去掉调试信息只再省约 0.2 s，却会让依赖里非泛型代码的 backtrace 失去 `file:line`，因此未采用。
