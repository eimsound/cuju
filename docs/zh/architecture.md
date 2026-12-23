# Cuju 架构

本文面向需要阅读或修改代码的开发者，梳理当前源码树的组织方式。完整的设计决策记录保存在 [`.agents/docs/`](https://github.com/eimsound/cuju/tree/main/.agents/docs)（见[设计历史](#9-设计历史)）。

## 1. Cuju 是什么

Cuju 是一个跨平台 UI 框架。UI 引擎用 CleverLang（`.clvr`）编写，编译到 C11 或 Wasm；各平台的薄原生壳用 Rust 编写，负责窗口、输入、GPU 呈现、字体、图像解码与无障碍。Cuju 不使用 `winit` 或 `wgpu`，在 Linux 上只支持 Wayland（不支持 X11）。

核心引擎每帧基于保留状态与一批输入事件生成二进制输出流，描述要绘制的内容、要执行的平台命令以及无障碍树的变化；宿主只负责解码并执行副作用。导出步进 ABI 与生成的原生应用各自如何交换帧数据，见[帧协议](#5-帧协议)。

## 2. 仓库目录地图

| 路径 | 内容 |
| --- | --- |
| `clever-toolchain`、`clever.toml` | 锁定的 Clever 工具链（`0.4.2`）与根包 `cuju` |
| `src/` | Clever UI 引擎，每个目录对应一个模块（见第 4 节） |
| `tests/` | 独立入口的 Clever smoke 程序，一文件一主题，互相不可导入 |
| `examples/gallery/` | 交互式 Gallery 示例应用（`cuju.gallery`），覆盖引擎大部分能力 |
| `cuju-i18n/` | `cuju.i18n` 桥接包，依赖同级的 `clever-i18n` 仓库 |
| `protocol/schema.toml` | 线格式、操作码、枚举与 GPU 记录布局的单一真源 |
| `shaders/wgsl/` | 共享 WGSL 着色器源码（`cuju.wgsl` 与 `storage.wgsl`），构建期翻译到各平台着色语言；源自 Fuju 并保留 Apache-2.0（见 [`THIRD-PARTY-NOTICES.md`](https://github.com/eimsound/cuju/blob/main/THIRD-PARTY-NOTICES.md)） |
| `native/` | 15 成员 Rust 工作区（平台契约、渲染器、平台壳、runner、宿主库、`cuju` CLI）与独立的 `cuju-host-bridge` |
| `web/` | 零依赖 ESM 浏览器运行时，从 Wasm 构建驱动真实 DOM |
| `docs/` | Zensical 中英双语用户与贡献者文档 |

此外有七个原生 crate 自带 `clever/src/` 目录：`cuju-cli`、`cuju-platform`、`cuju-runner`、`cuju-services`、`cuju-testing`、`cuju-vulkan` 与 `cuju-wayland`。其中存放用 Clever 编写的纯逻辑，构建期由 `cuju-clever-build` 编译为 C 并静态链接进对应 crate。

## 3. 依赖方向

依赖严格单向。`src/` 下没有任何代码感知操作系统、GPU API 或 DOM。

```text
Clever 模块与包（箭头表示“依赖”）

  basic ──▶ headless ──▶ core
  app ─────────────────▶ core
  cuju-i18n ──▶ cuju, clever-i18n
  apps, design systems (cuju-fluent) ──▶ cuju

Rust 工作区 (native/)

  cuju-vulkan, cuju-wayland, cuju-services,
  cuju-windows, cuju-ios                    ──▶ cuju-platform
  cuju-macos                                ──▶ cuju-platform, cuju-services
  cuju-android                              ──▶ cuju-platform, cuju-vulkan
  cuju-abi                                  ──▶ cuju-platform
  cuju-testing                              ──▶ cuju-platform, cuju-abi
  cuju-runner ──▶ cuju-abi, cuju-platform, cuju-services, cuju-testing,
                  以及当前 target_os 对应的平台壳与渲染器
  cuju-host   ──▶ cuju-runner, cuju-host-abi（导出供 Clever 应用调用的 C ABI）
  cuju-cli    ──▶ cuju-abi, cuju-platform, cuju-testing, cuju-host-abi
```

- `core` 不导入自身之外的任何模块，`headless` 与 `app` 也不互相导入。`basic` 参考控件以及外部设计系统（如 `cuju-fluent`）均构建在公开 API 之上，不访问底层私有状态。
- `cuju-platform` 不含 OS 依赖，各平台壳依赖它并实现其 trait（`Platform`、`PlatformWindow`、`Renderer`、`TextSystem` 等，见 `native/cuju-platform/src/traits.rs`）。
- `cuju-runner` 按当前 `target_os` 组装引擎、服务与平台壳；`cuju-host` 将其导出为 C ABI（`cuju_host_*`，符号与产物名只在 `cuju-host-abi` 定义一次）。`cuju-host-bridge` 是工作区外独立的 `#![no_std]` 静态库（自带 `Cargo.lock`），在运行期加载动态宿主库；Linux 上用于热重载，Windows / macOS / Android / iOS 打包脚本也会构建它。
- 精确依赖边写在各 `Cargo.toml` 中。`scripts/verify.sh deps` 同时校验工作区与 `cuju-host-bridge` 的正常依赖树，拦截 `winit`、`wgpu`、`x11`、`xcb`、非构建期 `naga`、`tokio` 与 `zeno`。

## 4. Clever 引擎（`src/`）

`src/lib.clvr` 是根门面：`import cuju.*` 导出 `core`、`headless` 与 `app`。每个含子模块的目录都有同名门面文件，仅包含 `public import`；仅在层内文件间共享的声明标记为 `internal`。

| 模块 | 内容 |
| --- | --- |
| `core/foundation/` | 标量与位转换、几何、`Rect`、颜色、缓动与弹簧动画、ID 哈希 |
| `core/protocol/` | 帧头、输入事件、键码、场景记录、PaintSink 操作、平台命令与无障碍增量的二进制编解码 |
| `core/layout/` | 约束、栈与弹性布局、网格、绝对定位、相对约束面板、等比缩放 viewbox、图像适配 |
| `core/tree/` | 保留树：`arena/`（扁平节点 Arena、ID、槽位表）、`memo/`、`a11y/` |
| `core/render/` | `scene/`（GPU 场景）、`paint_sink/`（语义流）、`damage/`、`path/`、`atlas/`、文本行段 |
| `core/text/`、`core/text_area/`、`core/rich_text/` | Unicode（字素簇、换行、双向文本）、文本编辑、多行文本、富文本 |
| `core/ui/` | `Ui` 类型与运行时：帧起止、输入路由、焦点、浮层、滚动、`remember` 槽位、memo 回放、`uiStepFast` 与 `uiStepNaive` |
| `headless/` | 无样式交互状态机（`primitives/`）、虚拟化集合（`collections/`）、设计系统挂钩（`design_system/`） |
| `app/` | 应用宿主桥接（`host.clvr`）、路由、副作用队列（`effect/`）、平台服务（`platform/`）、桌面集成（菜单、托盘、拖放、通知，位于 `desktop/`） |
| `basic/` | 参考控件，一族控件一文件，需显式 `import cuju.basic.*` 导入 |

界面代码写在 `impl Ui { ... }` 块的方法里，借助 receiver lambda 表达层级结构：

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

需要跨帧保留的控件状态放在 `Ui` 的 `SlotTable` 中，通过 `remember*` 辅助函数读写；循环中的动态项用 `key(id) { ... }` 保持稳定身份。在生成的原生应用中，`cujuHostOpen` 在启动和热重载时都会初始化全新的 `UiRuntime`，热重载分支只通过 `onSave` 保存应用模型并包裹副作用会话数据（见 `src/app/host.clvr` 与 `src/app/effect/session.clvr`），因此 `SlotTable` 及其他运行时控件状态不会在热重载后自动保留，除非应用显式序列化。与之相对，Gallery 在 `examples/gallery/src/state_codec.clvr` 中显式序列化了包含控件运行时状态在内的 `UiRuntime`。

## 5. 帧协议

Clever 应用接入宿主有两条不同的帧协议路径：

1. **生成的原生应用（`src/app/host.clvr` 中的 `cujuHostOpen`，由 `cuju new` 生成）。** `fun main(io: Io, host: &mut CujuHost): U8` 通过 `cap class CujuHost` 驱动主循环（`cujuHostRun`、`cujuHostOpen`、`cujuHostNextFrame`、`cujuHostPresent` 等；模板由 `native/cuju-cli/src/codegen/starter.rs` 渲染）。应用模型、`UiRuntime` 与 `EffectSession` 跨帧保留在 Clever 内部，不在每帧来回传递完整状态字节。每次迭代向宿主轮询 `FrameHeader`、输入事件字节与副作用事件字节，再提交 64 字节 `FrameHeader` 及五条输出字节流：GPU 场景、PaintSink、平台命令（含窗口、IME、光标与剪贴板更新）、无障碍增量与副作用命令。
2. **导出步进 ABI（`cuju_step`，供 Gallery 与纯步进宿主使用）。** 入口文件导出 `cuju_init`、`cuju_step`、`cuju_save_state` 与 `cuju_load_state`（见 `examples/gallery/src/main.clvr`），由 `cuju-abi` 使用 `clever c --trap=return` 与 `clever rust --trap=return` 编译，并由 `cuju-runner` 驱动。每次 `cuju_step` 调用接收上一帧状态字节、输入与视口事件字节以及渲染模式字，写回新状态字节、64 字节 `FrameHeader` 以及四条输出字节流：GPU 场景、PaintSink、平台命令（含 IME 与光标命令）与无障碍增量。

- **渲染模式。** 第 0 到 1 位选择呈现路径（`0` 为 GPU 场景，`1` 为 PaintSink）；`0x100` 关闭 memo，`0x200` 关闭 patch，`0x400` 强制整帧重建。宿主在热重载或 trap 恢复后的第一帧自动置位 `0x400`；环境变量 `CUJU_DISABLE_MEMO=1` 与 `CUJU_DISABLE_PATCH=1` 可分别设置前两位。
- **FFI 约束。** 原始浮点数不跨过边界（以 `U32` 位模式传输）；`Slice<Rec>` 中的记录只使用无填充的无符号整数字段；枚举、`Option`、`Result` 与函数值也不跨边界。所有导出符号都带 `--trap=return` 编译，一旦返回非零 trap 码，宿主调用 `clv_reset()` 并继续运行。
- **单一真源。** 所有操作码、枚举值、帧头布局与图元大小只在 `protocol/schema.toml` 定义一次。`native/cuju-platform/tests/protocol_parity.rs` 与 `web/tests/protocol_parity.test.mjs` 会校验 Clever、Rust、JavaScript 与 WGSL 的一致性。改动协议时先改 schema，再让两套一致性测试通过。

## 6. 渲染

控件只调用同一套 `Ui` 绘制接口，渲染模式决定输出写入哪条流：

- **GPU 场景（原生平台）。** 扁平、16 字节对齐的图元数组（`Quad`、`Shadow`、`Underline`、`MonoSprite`、`PolySprite`、`LayerComposite`、`PathFill`）、裁剪矩形、路径顶点与脏区矩形。`cuju-platform` 负责解码（`decode_scene`），再由对应 `Renderer` 绘制：Vulkan（`cuju-vulkan`，Linux 与 Android）、Metal（`cuju-macos` 与 `cuju-ios`）、Direct3D 11（`cuju-windows`）或 `cuju-testing` 中的 CPU `SoftwareRenderer`。各后端构建脚本拼接 `shaders/wgsl/cuju.wgsl` 与 `storage.wgsl`，用构建期依赖 `naga` 生成 SPIR-V、HLSL 或 MSL。交换链支持局部呈现时，渲染器只重绘脏区。
- **PaintSink（Web 与检查器）。** 保留式语义流，包含 `BeginNode`、`EndNode`、`RetainNode`、`DropNode`、绘制操作、字形段、SVG 路径、图像与原生文本框定位。`web/src/dom_paint_sink/` 将其映射为真实 DOM、CSS、内联 `<svg>` 与原生 `<input>` / `<textarea>`，不会把页面画进全屏 `<canvas>`。

保留式更新按三级回退：子树输入未变时，memo 回放上一帧的图元区间或输出 `RetainNode`；只有外观变化时，patch 原地更新上一帧图元并上报精确脏区；其余情况执行完整测量、排列与绘制。`uiStepFast` 启用全部三级，而 `uiStepNaive` 始终完整重建，测试对比两者输出。

- **文本。** Clever 依据 `protocol/schema.toml` 中的字体度量排版，并针对虚拟字体纹理输出字形行段（`src/core/render/text_run.clvr`）。宿主的 `GlyphAtlas`（`cuju-platform`）与平台文本系统负责真实整形、光栅化与上传；Clever 不会在帧中回调宿主。
- **无障碍。** 引擎维护语义树并输出增量。在 Linux 上，`cuju-services` 将这些增量映射到基于 AT-SPI 的 AccessKit。实验性平台壳的适配器目前仍为部分实现：Windows 仅提供占位 UIA 根节点，尚未暴露实时 fragment 树（`native/cuju-windows/src/accessibility.rs`）；macOS 维护进程内 AccessKit 镜像，完整的原生 `NSAccessibility` 树接入仍在待办中（`native/cuju-macos/src/accessibility.rs`）；iOS 与 Android 提供实验性适配器。Web 运行时则映射到 ARIA 属性。

## 7. 平台支持现状

| 平台 | 平台壳 | 状态 |
| --- | --- | --- |
| Linux | `cuju-wayland`、`cuju-vulkan`、`cuju-services` | 已支持 |
| Web | `web/` 运行时（`cuju build --target web`） | 已支持 |
| Windows | `cuju-windows`（Win32、D3D11、DirectWrite、WIC） | 实验性 |
| macOS | `cuju-macos`（AppKit、Metal、Core Text、ImageIO） | 实验性 |
| Android | `cuju-android`（SurfaceView、Vulkan） | 实验性 |
| iOS | `cuju-ios`（UIKit、Metal、Core Text） | 实验性 |

状态标签以 [`.agents/docs/release-verification.md`](https://github.com/eimsound/cuju/blob/main/.agents/docs/release-verification.md)（截至提交 `d45ac77`）的证据为准。四个实验性平台壳于 2026-12-16 合并入 `main`，在 Linux 上仅运行其平台无关单测，真机验证流程见[平台测试](platform-testing.md)。

## 8. 构建与测试

`cuju` CLI（`native/cuju-cli`）封装了工具链：`cuju new`、`cuju dev`（安装外部 `clever-hot-reload` 时自动启用热重载，也支持 `--hot-reload=false` 与 `--headless`）、`cuju test`（`--parity`、`--prove`）、`cuju build`（`--target web` 及原生目标）与 `cuju doctor`。应用元数据位于与 `clever.toml` 同级的 `cuju.toml`。环境搭建见[快速上手](quickstart.md)，Linux 单二进制链接策略、热重载例外与构建 profile 测量数据见[原生构建](native-build.md)。

验证按层级拆分：

| 层级 | 验证方式 |
| --- | --- |
| 整数与结构不变量 | `law`、`requires`、`ensures` 与 `@noabort`，由 `clever prove` 与 `clever gate` 验证 |
| 浮点布局与保留树 | 性质测试（`clever test`）、`uiStepFast` 对 `uiStepNaive` 一致性、黄金布局与像素比对 |
| Clever smoke | `tests/*.clvr` 与模块 `smoke.clvr` 中的 `*Smoke()` 入口成功时必须返回 `1`，可用 `clever run <file> <smokeFn>` 单跑 |
| Rust | `cargo test --manifest-path native/Cargo.toml --workspace` 与 `cargo clippy ... -- -D warnings`；`SoftwareRenderer` 与 `llvmpipe` Vulkan 像素误差不超过每通道 1 |
| Web | `npm --prefix web test`（需要 Node.js 20+、`clang` 的 `wasm32` 目标与 `wasm-ld`）与 `uv run --with playwright python web/tests/e2e_chromium.py` |

实践注意事项：

- 缺少运行环境时，Wayland 与 headless-surface 测试会打印 `SKIPPED` 并通过。直接跑 `cargo test` 时可设置 `CUJU_REQUIRE_WAYLAND=1 CUJU_REQUIRE_HEADLESS_SURFACE=1` 将跳过视为失败。在 `CUJU_VERIFY_STRICT=1` 下，`scripts/verify.sh` 会在 `test` 步骤自动导出这两个变量及 `CUJU_REQUIRE_HOT_RELOAD=1`，要求 `prereqs` 检测到 `WAYLAND_DISPLAY` 与 `dbus-daemon`，并对任何跳过提示（含 D-Bus）直接判败。
- 导入 `cuju` 的文件会传递引入大量 `law`，不要直接运行不带过滤条件的 `clever test <file>`（每条默认在解释器跑 100 轮，可能耗时数小时）。请始终使用 `--law "<名称>"` 或 `--n 1` 并加上 `timeout`。
- `scripts/verify.sh` 依次运行 Linux 核心门禁（`prereqs`、`fmt`、`check`、`smoke`、`deps`、`clippy`、`bridge`、`test`、`web`），不需要兄弟仓库，与 `.github/workflows/ci.yml` 保持一致。可选集成检查见 [`CONTRIBUTING.md`](https://github.com/eimsound/cuju/blob/main/CONTRIBUTING.md)，发布清单见 [`release-verification.md`](https://github.com/eimsound/cuju/blob/main/.agents/docs/release-verification.md#7-current-release-checklist) 第 7 节。

## 9. 设计历史

[`.agents/docs/`](https://github.com/eimsound/cuju/tree/main/.agents/docs) 保留了首轮实现阶段的设计记录（以中文为主）：

- [`ARCHITECTURE.md`](https://github.com/eimsound/cuju/blob/main/.agents/docs/ARCHITECTURE.md)：原始设计规范，其中 §1.1 的代码组织规则（文件大小、一文件一概念、门面、`internal`）至今仍然有效。
- [`ROADMAP.md`](https://github.com/eimsound/cuju/blob/main/.agents/docs/ROADMAP.md)：设计原则、非目标、阶段规划以及 ADR-001 至 ADR-014（放弃 `winit`/`wgpu`、FFI 约束、双呈现路径、三级保留更新、i18n 拆包等）。
- [`PLAN-PHASE0-1.md`](https://github.com/eimsound/cuju/blob/main/.agents/docs/PLAN-PHASE0-1.md) 与 [`STATUS.md`](https://github.com/eimsound/cuju/blob/main/.agents/docs/STATUS.md)：历史任务计划与台账，包含评审发现与提交哈希。
- [`axiomatic-design.md`](https://github.com/eimsound/cuju/blob/main/.agents/docs/axiomatic-design.md)：代码评审执行的功能需求、约束与分层红线。
