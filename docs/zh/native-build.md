# Cuju 原生构建参考

本文记录 Cuju 的原生宿主架构、Linux 单二进制静态链接策略、应用明暗主题配置、常用构建与校验命令，以及 `native/Cargo.toml` 中 release 与 dev profile 的取舍和测量数据。安装与首次运行步骤见[快速上手](quickstart.md)。

下文各测量表均为维护者在单台机器上记录的历史数据，原样保留供参考，未在本次预览中重新测量。

## 架构概览

Cuju 以 CleverLang 编写声明式保留树 UI 核心，以薄原生 Rust 平台壳承担窗口与 GPU 渲染。Linux 上直接对接原生 Wayland 客户端与原生 Vulkan 渲染器，正常依赖图中不含 `winit`、`wgpu` 与 X11/XCB。

- **UI 核心（`src/`，包 `cuju` / 模块 `cuju.core`）。** 纯 CleverLang `0.3.0+` 标准目录模块实现（`clever-toolchain = 0.3.0`，内置 `std`、支持固有 `impl` 块与 receiver lambda，零 OS 依赖），涵盖协议编解码、布局、主题、文本编辑、Arena/Memo 保留树、`impl Ui` + `Style(...)` 声明式界面、GPU 场景编排与语义 PaintSink 流。
- **原生宿主层（`native/`）。** 15 个成员的 Rust 工作区，依赖严格单向；其中七个 crate 的纯逻辑同样用 CleverLang 编写，构建期编译后静态链接：
    - `cuju-clever-build`：在构建脚本里编译上述 CleverLang 模块（仅限 `build-dependencies`）。
    - `cuju-host-abi`：宿主 C ABI 符号、哨兵以及三种宿主产物文件名与覆盖环境变量的单一真源（`#![no_std]`）。
    - `cuju-platform`：OS 与 GPU 无关的宿主契约与共享 POD 类型（仅依赖 `bytemuck` 与 `bitflags`）。
    - `cuju-abi`：Clever C11/Rust FFI 构建管线（`clever c --trap=return`、`clever rust --trap=return` 与 `cc`）、安全包装与热重载加载。
    - `cuju-vulkan`：基于 `ash` 动态加载的原生 Vulkan 渲染器，构建期通过 `naga` 将 WGSL 编译为 SPIR-V（`naga` 仅限 `build-dependencies`）。
    - `cuju-wayland`：原生 Wayland 客户端（`wayland-scanner`、`libwayland-client` 与 `xkbcommon`）。
    - `cuju-services`：Linux 原生系统服务（`harfrust` / `skrifa` 文本、`resvg` / `tiny-skia` 与 PNG / JPEG / WebP / GIF 解码、运行时加载的 fontconfig、`zbus` D-Bus Portal 与 `accesskit_unix`）。
    - `cuju-testing`：无头测试平台、软件光栅器与一致性验证工具。
    - `cuju-runner`：宿主运行循环与 Gallery 组装二进制。
    - `cuju-host`：供纯 Clever 入口通过 `cap class CujuHost` 调用的宿主库，同时产出静态库 `libcuju_host.a`（默认单二进制）与动态库 `libcuju_host.so` / `.dylib` / `.dll`（热重载）。
    - `cuju-cli`：统一 `cuju` 命令行（`new`、`dev`、`test`、`build`、`doctor`）。
    - `cuju-windows`、`cuju-macos`、`cuju-ios`、`cuju-android`：实验性平台壳。
- **宿主加载桥（`native/cuju-host-bridge/`）。** 不在上述工作区内，自带 `[workspace]`、`Cargo.lock` 与 profile 的 `#![no_std]` 静态动态加载桥。Linux 上仅热重载使用；Windows、macOS、Android 与 iOS 的打包脚本也会构建它。

## 目录结构

```text
cuju/
├── clever-toolchain       # 锁定 Clever 工具链 (0.3.0)
├── clever.toml            # 根包清单 (package cuju)
├── src/                   # CleverLang 源码树；每个子目录是一个模块
│   ├── lib.clvr           # 根门面：import cuju.* = core + headless + app
│   ├── core/              # foundation / protocol / layout / render / tree / text / ui
│   ├── headless/          # 无样式交互原语、虚拟化集合、设计系统底座
│   ├── app/               # host / router / effect / platform / desktop
│   └── basic/             # 参考控件，一族控件一文件 (import cuju.basic.*)
├── tests/                 # 独立入口的 Clever smoke（按主题分文件）
├── cuju-i18n/             # 国际化桥接包 (package cuju.i18n)
├── examples/gallery/      # 示例应用与 ABI 导出入口 (src/main.clvr；自测入口 src/gallery_smoke.clvr)
├── protocol/              # 线格式 schema (schema.toml)
├── shaders/wgsl/          # 共享 WGSL 着色器源码
├── web/                   # 零依赖 ESM Web 运行时与测试
├── scripts/               # 工具链安装、smoke、Linux 核心校验与文档构建脚本
└── native/                # 15 成员 Rust 工作区 (edition = 2024) + 独立的 cuju-host-bridge
    ├── cuju-clever-build/ # 构建期编译各 crate 的 Clever 模块
    ├── cuju-host-abi/     # 宿主 C ABI 与产物文件名单一真源
    ├── cuju-platform/     # 宿主契约与线格式
    ├── cuju-abi/          # Clever FFI 构建与热重载
    ├── cuju-vulkan/       # Vulkan 渲染器
    ├── cuju-wayland/      # Wayland 客户端
    ├── cuju-services/     # 文本、图像、Portal、无障碍、Effect 执行
    ├── cuju-testing/      # 无头平台、软件光栅器、UI DSL、Inspector
    ├── cuju-runner/       # AppHost 与 Gallery 运行二进制
    ├── cuju-host/         # 供 Clever 入口调用的宿主库（静态 .a + 动态 .so）
    ├── cuju-cli/          # cuju new / dev / test / build / doctor
    ├── cuju-windows/      # Win32 + D3D11（实验性）
    ├── cuju-macos/        # AppKit + Metal（实验性）
    ├── cuju-ios/          # UIKit + Metal（实验性）
    ├── cuju-android/      # Android + Vulkan（实验性）
    └── cuju-host-bridge/  # no_std 动态加载桥（独立 crate，不在工作区内）
```

代码组织与依赖方向见[架构](architecture.md)。

## 原生构建策略：单二进制优先

`cuju build`（`--target native` 或 `--target linux`）在 Linux 上产出单个自包含可执行文件：

- `clever c --exe --split-units --caps=host` 按固定顺序链接：系统 `libm.so.6` 置于所有 Rust `staticlib` 之前（避免 `compiler_builtins` 弱符号遮蔽 `libm`），随后是静态宿主库 `libcuju_host.a`、`libwayland-client.so.0`、`libwayland-cursor.so.0`、`libxkbcommon.so.0`，以及再次传入 `libm.so.6`（GCC 默认启用 `--as-needed` 时，只有位于静态库之后的条目才能解析其中的 `libm` 引用）。GNU `ld` 只写入可移植的 `DT_NEEDED: <soname>`。
- Clever 会对每个 `--link` 参数调用 `IO.FS.readBinFile` 计算缓存哈希，因此每个 `--link` 都必须是真实存在的文件路径，不能传 `-lwayland-client` 之类的标志。系统库按以下顺序解析：显式覆盖变量（`CUJU_LIBM`、`CUJU_LIBWAYLAND_CLIENT`、`CUJU_LIBWAYLAND_CURSOR`、`CUJU_LIBXKBCOMMON`），再查 `pkg-config --variable=libdir`，再查标准多架构库目录，最后查 `ldconfig -p`。
- 输出目录中不含 `libcuju_host.so`，`BuildSummary.host_library` 为 `None`。把单个可执行文件拷贝到任意空目录即可运行（例如 `CUJU_HEADLESS=1 CUJU_FRAMES=2 ./app`），无需设置 `CUJU_HOST_LIB`。
- 在非 Linux 主机上执行 `cuju build --target linux` 时，生成的 `build_linux.sh` 与 `package_manifest.json` 同样走静态链接 `libcuju_host.a` 加系统共享库的单二进制路径。
- `cuju dev --headless` 与 `cuju dev --hot-reload=false` 在 Linux 上同样链接为单二进制，只解析 `libcuju_host.a`。

**热重载例外。** 交互式 `cuju dev` 的热重载模式由 `clever-hot-reload` 驱动，每次编辑只重链接很小的静态桥 `libcuju_host_bridge.a`，桥在运行时通过 `CUJU_HOST_LIB` 加载 `libcuju_host.so`，以保持毫秒级重链接；该模式不需要 `libcuju_host.a`。不传 `--hot-reload` 时，CLI 依次查找 `CUJU_HOT_RELOAD_BIN`、Cuju 仓库旁边的 `../clever-hot-reload/build/clever-hot-reload` 与 `PATH`；找到即启用热重载，找不到则给出提示并按上述单二进制方式直接运行。`--hot-reload=true` 要求必须找到该工具，`--hot-reload=false` 总是直接运行。Windows、macOS、Android 与 iOS 的平台包目前仍使用动态宿主库。

三种宿主产物的文件名与覆盖变量（`CUJU_HOST_STATIC_LIB`、`CUJU_HOST_LIB`、`CUJU_HOST_BRIDGE_LIB`）全部来自 `cuju-host-abi`（`host_static_library_name_for_os`、`host_library_name_for_os`、`host_bridge_library_name_for_os`），CLI 不手工镜像任何文件名；`cuju doctor` 会分别报告 `libcuju_host.a`、`cuju-host-bridge` 与动态宿主库的状态。

```sh
cargo build --release --manifest-path native/Cargo.toml -p cuju-host   # 同时产出 libcuju_host.a 与 libcuju_host.so
cuju build ./hello && ldd ./hello/dist/debug/hello                     # 不应出现 libcuju_host.so
```

## 应用的明暗主题

应用默认跟随系统（Web 端跟随浏览器）的明暗模式，系统切换时实时更新。需要固定某一种主题时：

| 目标模式 | `cuju.toml` `[app]` | 自带 `main` 的应用 |
| --- | --- | --- |
| 跟随系统（默认） | 不写 `dark_mode` | `cujuAppConfig(...)` |
| 始终亮色 | `dark_mode = false` | `cujuAppConfig(..., themeMode = CujuThemeMode.Light)` |
| 始终暗色 | `dark_mode = true` | `cujuAppConfig(..., themeMode = CujuThemeMode.Dark)` |

自带 `main` 的应用在原生端以 `themeMode` 为准，Web 端仍读 `cuju.toml`，两处应保持一致。无系统设置可跟随的无头运行按亮色处理。调试时可用环境变量 `CUJU_DARK_MODE=1`（暗）或 `0`（亮）覆盖原生端主题。

## 常用构建与校验命令

### CleverLang 检查与格式化

```sh
clever check src/lib.clvr
clever check src/core/ui/smoke/smoke.clvr            # 单个文件；lib.clvr 只检查门面可达的声明
clever check examples/gallery/src/main.clvr
clever check examples/gallery/src/gallery_smoke.clvr # 自测入口，应用入口不引用它
fdfind -e clvr . src tests examples -X clever fmt --check
fdfind -e clvr . src tests examples -j 4 -x clever check
```

### Rust 工作区检查、测试与运行

```sh
cargo check --manifest-path native/Cargo.toml --workspace --all-targets
cargo test --manifest-path native/Cargo.toml --workspace
cargo clippy --manifest-path native/Cargo.toml --workspace --all-targets -- -D warnings
cargo tree --manifest-path native/Cargo.toml --workspace -e normal
cargo run --manifest-path native/Cargo.toml -p cuju-runner
```

## 构建 profile 与构建速度

### 避免把示例应用编进 `cuju-host`

示例应用只在 `cuju-runner` 中编译：`cuju-runner` 的默认 `static-app` feature（转发给 `cuju-abi/static-app` 与 `cuju-testing/static-app`）让 `cuju-abi` 的构建脚本把 Gallery（或 `CUJU_APP_ENTRY`）编译为 C 并静态链接，供 `cargo run -p cuju-runner` 与 Gallery 测试使用。工作区依赖表里 `cuju-runner` 写成 `default-features = false`，因此 `cuju-host`（以及以路径依赖引用它的外部工作区）永远不编译示例应用；`cuju-host` 的单元测试 `dependency_feature_guard` 用 `cargo tree -i cuju-abi -e features` 守住这一约束。它只查询本机平台的依赖图，只需普通 `cargo test` 已有的源码即可离线运行；由于 `cuju-host` 只经由平台无关的依赖到达 `cuju-abi`，本机结论对所有目标平台同样成立。

- 构建宿主库请始终使用 `-p cuju-host`（与 `cuju` CLI 一致）。`cargo build --workspace` 会合并工作区成员的 feature，此时 `cuju-runner` 的默认 feature 会让同一次构建产出的 `libcuju_host.a` 也带上 Gallery。
- 运行不带示例应用的 runner：`cargo run --manifest-path native/Cargo.toml -p cuju-runner --no-default-features -- --hot-reload`。不带 `--hot-reload` 运行会返回 `RunnerError::StaticAppNotLinked`，不会 panic。

### Clever 构建脚本缓存

`cuju-clever-build` 并行启动 `clever c --trap=return --cache` 与 `clever rust --trap=return`，两者都失败时错误信息会列出两条失败记录（含命令行与工作目录）。`--cache` 是编译器自带的内容寻址缓存，命中时写出逐字节相同的 C，默认位于 `$CLEVER_CACHE/units`（未设时为 `$XDG_CACHE_HOME/clever/units` 或 `~/.cache/clever/units`），分为两级：

- **源码级缓存。** 键为编译器二进制哈希、编译选项、命令行入口路径与合并后的完整源码，命中时连前端都跳过。由于构建脚本在入口所在目录中以相对文件名（如 `lib.clvr`）调用 `clever`，清空 `target/` 或切换 worktree 都能命中源码级：`cuju-testing` 的 `clever c` 从未命中 6.9 s 降到源码级 0.08 s（传绝对路径时只能命中程序级，0.42 s），`cuju-platform` 与 `cuju-runner` 分别从 0.37 s / 0.78 s 降到 0.05 s。
- **程序级缓存。** 键为检查后的程序，命中时只跳过降级、优化与 C 代码生成。依赖其他 Clever 包的入口（如 Gallery）在合并源码里记录了各包路径，换一个 checkout 时命中程序级（20.5 s 降到 2.9 s），同一 checkout 内仍命中源码级。

### Release profile

`native/Cargo.toml` 的 `[profile.release]` 启用 thin LTO、`codegen-units = 1`、`opt-level = 3` 与 `panic = "unwind"`（宿主 C ABI 用 `catch_unwind` 拦截 panic）；仅将一份简短的冷 crate 清单设为 `opt-level = "s"`：`zbus`、`zvariant`、`zbus_names`、`accesskit_unix`、`accesskit_atspi_common`、`atspi`、`atspi-common` 与 `atspi-proxies`。它们对应 Portal、通知、外观设置与只在辅助技术连接时才运行的 AT-SPI 一侧；每帧应用增量更新的无障碍树镜像位于 `cuju-services`，保持 `3`。

列冷清单而不是在 `"s"` 默认值上列热点清单，可以保证漏列一个 crate 只多几十 KB，而不会引入性能回退。之前试过但未采用的 `"s"` 默认加热点清单方案漏掉了 `cuju-platform`，导致每帧执行的 `decode_scene` 耗时升至全部 `3` 时的 4.6 倍。新加入冷清单的 crate 必须证明不在逐帧、逐输入事件、文本、图像解码与引擎路径上，且至少省下约 50 KB：`zbus` 之下的异步运行时（`async-io`、`async-executor` 等）与 `accesskit_consumer` 共 16 个 crate 实测合计仅省 44 KB，未列入；JPEG / WebP / GIF 解码器保持 `3`。thin LTO 的链接后优化按产出 crate（`cuju-host`，级别 `3`）执行，冷 crate 的 `"s"` 作为函数属性保留。由于 Rust `staticlib` 只采用顶层工作区的 profile，将 `cuju-host` 链入自身 `staticlib` 的外部工作区无法共用这里的 profile，必须自行定义（例如以速度优先的下游应用 `fluent-combo` 会将所有 crate 按 `3` 编译）；工作区外的 `cuju-host-bridge` 保留自己的 `panic = "abort"` profile。

构建时间与体积（16 核机器限定 8 CPU：`taskset -c 0-7`、`-j 8`，各 profile 交替测量两轮取最快；冷构建使用独立 `target/` 与空 `CLEVER_CACHE`；“改 host / 改 runner”为在对应 `lib.rs` 追加一个函数后的增量构建；应用可执行文件为 `cuju new` 生成的应用以 `cuju build --release` 链接该 `libcuju_host.a` 后 `strip`；不再编译 Gallery 前，冷构建约 111 s）：

| `cargo build --release -p cuju-host` | 冷构建 | 改 host | 改 runner | `libcuju_host.so`（strip） | 应用可执行文件（strip） |
| --- | --- | --- | --- | --- | --- |
| 全部 `3` | 66.1 s | 2.7 s | 8.9 s | 11.63 MB | 21.53 MB |
| 全部 `"s"` | 52.9 s | 1.0 s | 3.5 s | 9.97 MB | 18.24 MB |
| 未采用：`"s"` + 热点清单（`cuju-host` 为 `3`） | 56.8 s | 2.9 s | 5.6 s | 10.53 MB | 19.24 MB |
| **采用**：`3` + 冷清单 | 62.1 s | 2.8 s | 9.2 s | 10.95 MB | 19.88 MB |

改 runner 比热点清单方案慢约 3.6 s，因为 `cuju-runner` 的逐帧宿主循环按 `3` 编译，而那份热点清单漏掉了它。

性能比值（相对全部 `3` 的耗时比，各 profile 交替运行五轮并钉在同一 CPU 上取最快；软件光栅器重放 Gallery 1280×800；编解码路径使用 Gallery 第一帧真实数据流：场景 12.8 KB、PaintSink 112 条、无障碍树 33 条）：

| 路径 | 全部 `"s"` | `"s"` + 热点清单（未采用） | **采用** |
| --- | --- | --- | --- |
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

### Dev profile

`[profile.dev]` 设置 `debug = "line-tables-only"`，在工作区与依赖中均保留行号表（panic 与 backtrace 仍有 `file:line`），同时将调试版 `libcuju_host.a` 体积减半。需要调试器查看局部变量时，可使用 `CARGO_PROFILE_DEV_DEBUG=true cargo build ...`。

| `cargo build -p cuju-host`（dev） | 冷构建 | `libcuju_host.a` | `cuju build` 重新链接 | `cuju build` 无改动 |
| --- | --- | --- | --- | --- |
| 改动前（完整调试信息，含 Gallery） | 142 s | 774 MB | - | - |
| 完整调试信息（不含 Gallery） | 44.7 / 52.7 s | 685 MB | 6.34 s | 1.04 s |
| **采用**：`line-tables-only` | 40.6 / 52.2 s | 353 MB | 5.13 s | 0.59 s |
| `line-tables-only` + 依赖无调试信息（未采用） | - | 299 MB | 4.95 s | 0.51 s |

完全去掉依赖调试信息只再省约 0.2 s，却会让依赖中非泛型代码的 backtrace 丢失 `file:line`，因此未采用。
