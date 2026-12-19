# Cuju

Cuju 是一个跨平台 UI 框架。它的声明式保留树 UI 核心用 [CleverLang](https://github.com/cleverlang/cleverlang) 编写，原生平台壳与 GPU 渲染器用 Rust 编写。Linux 上直接对接 Wayland 与 Vulkan，不依赖 `winit`、`wgpu` 或 X11；同一个 Clever 应用也可以编译为 WebAssembly，在浏览器里通过零依赖 Web 运行时用真实 DOM 渲染。

> **公开源码预览。** Cuju 尚未发布正式版本，没有 crates.io 或 npm 包，也不提供 API 稳定性保证，接口与线格式在提交之间仍可能变化。请直接从本源码树构建，并以路径依赖引入应用。

## 架构概览

Cuju 使用两条帧协议路径。两条路径下，Clever 引擎都输出二进制数据流，原生宿主或浏览器运行时负责解码并执行副作用：

- **导出步进 ABI（`cuju_step`，供 Gallery 与纯步进宿主使用）。** 每次调用接收上一帧状态字节、输入与视口事件字节以及渲染模式字，写回新状态字节、64 字节的 `FrameHeader`，以及四条输出流：GPU 场景记录、语义 PaintSink 操作流、平台命令（含窗口、IME 与光标更新）和无障碍树增量。
- **生成的原生应用（`src/app/host.clvr` 中的 `cujuHostOpen`）。** 应用模型、`UiRuntime` 与 `EffectSession` 跨帧保留在 Clever 内部，不在每帧来回传递完整状态字节。每一帧向宿主轮询输入与副作用事件，并提交 64 字节 `FrameHeader` 及五条输出流：GPU 场景记录、PaintSink 操作流、平台命令、无障碍树增量与副作用命令。

```mermaid
flowchart LR
  subgraph App["CleverLang 应用"]
    UI["Ui 树、布局、状态与控件 (src/)"]
    HOSTCAP["CujuHost 能力接口或导出 ABI"]
  end

  subgraph Protocol["单一真源线协议 (protocol/schema.toml)"]
    SCENE["GPU 场景流"]
    PAINT["语义 PaintSink 流"]
    CMD["平台命令与无障碍增量"]
  end

  subgraph Native["原生 Rust 平台壳 (native/)"]
    RUNNER["cuju-runner 与 cuju-host"]
    GPU["Vulkan、D3D11、Metal 或 SoftwareRenderer"]
    OS["Wayland、Win32、AppKit、Android 或 UIKit"]
    SVC["文本整形、图像解码、Portal 与 AccessKit"]
  end

  subgraph Web["浏览器运行时 (web/)"]
    WASM["Clever Wasm32 模块"]
    DOM["DomPaintSink (DOM、CSS、SVG、原生输入框、ARIA)"]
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

- **声明式编写，保留式复用。** 应用界面写在 `impl Ui` 方法与 receiver lambda 里；底层维护节点 Arena、保存控件状态的 `SlotTable`，以及三级更新回退：memo 回放、原地外观 patch（附带精确脏区）与完整重建。
- **双路径呈现。** 控件统一调用同一套 `Ui` 绘制 API。原生壳消费 GPU 场景流，并在构建期通过 `naga` 将 `shaders/wgsl/` 中的共享 WGSL 着色器翻译为 SPIR-V、HLSL 或 MSL；Web 运行时消费 PaintSink 流，直接维护真实 DOM 节点、CSS、内联 `<svg>` 与原生 `<input>` / `<textarea>`。
- **单向依赖边界。** `src/` 中不依赖任何操作系统、GPU API 或 DOM。`scripts/verify.sh deps` 的依赖门禁会拦截正常依赖图里的 `winit`、`wgpu`、`x11`、`xcb`、非构建期 `naga`、`tokio` 与 `zeno`。

## 支持的平台与后端

| 平台 | 平台壳与渲染器 | 成熟度 | 验证方式 |
| --- | --- | --- | --- |
| Linux | `cuju-wayland`、`cuju-vulkan`、`cuju-services`（Wayland + Vulkan） | 预览重点 | Linux CI（`scripts/verify.sh`）与[快速上手](quickstart.md)覆盖 |
| Web | `web/` ESM 运行时（DOM + Clever Wasm32） | 预览重点 | `npm --prefix web test` 与 Playwright Chromium E2E 覆盖 |
| 软件测试后端 | `cuju-testing`（`SoftwareRenderer` 与无头测试运行器） | 预览重点 | 执行无头一致性、脏区像素与 `cuju test --parity` 校验 |
| Windows | `cuju-windows`（Win32、Direct3D 11、DirectWrite、WIC） | 实验性 | Linux CI 仅跑平台无关单测；真机步骤见[平台测试](platform-testing.md) |
| macOS | `cuju-macos`（AppKit、Metal、Core Text、ImageIO） | 实验性 | Linux CI 仅跑平台无关单测；真机步骤见[平台测试](platform-testing.md) |
| Android | `cuju-android`（SurfaceView、Vulkan） | 实验性 | Linux CI 跑平台无关单测与 `cargo ndk` 检查；真机步骤见[平台测试](platform-testing.md) |
| iOS | `cuju-ios`（UIKit、Metal、Core Text） | 实验性 | Linux CI 仅跑平台无关单测；真机步骤见[平台测试](platform-testing.md) |

## 能力边界、验证分层与安全模型

- **显式宿主能力。** `cuju new` 生成的纯 Clever 应用在 `fun main(io: Io, host: &mut CujuHost): U8` 中接收 `io` 与 `host`，所有宿主调用都通过 `src/app/host.clvr` 中的 `cap class CujuHost` 及其能力模型完成。
- **可恢复的 FFI 边界。** 所有导出入口均使用 `--trap=return` 编译。原始浮点数、枚举、`Option`、`Result` 与函数值均不跨过 FFI 边界；当调用返回非零 trap 码时，宿主执行 `clv_reset()` 并继续运行。
- **协议单一真源。** 所有操作码、枚举值、帧头布局与 GPU 记录大小都只在 `protocol/schema.toml` 中定义一次。`native/cuju-platform/tests/protocol_parity.rs` 与 `web/tests/protocol_parity.test.mjs` 会校验 Clever、Rust、JavaScript 与 WGSL 四端拷贝的一致性。
- **分层验证。** 整数与结构不变量使用 `law`、`requires`、`ensures` 与 `@noabort`，由 `clever prove` 证明；含大量浮点运算的布局与保留树采用性质测试、`uiStepFast` 对 `uiStepNaive` 的一致性检查，以及 `SoftwareRenderer` 对 Vulkan 的像素比对。
- **网络权限默认关闭。** `cuju.toml` 默认写入 `[permissions] network = false`。在 Web 端，`allowNetwork = false` 会在检查 URL 之前拒绝所有 `HttpRequest` 副作用（包括同源请求），并返回错误码为 `403` 的 `TaskError`（`web/src/effects/network.js`）。在 Android 端，同一项 `[permissions] network` 配置决定生成的清单是否包含 `android.permission.INTERNET` 权限（`native/cuju-cli/src/commands/platform_package/android.rs`）。只有在应用需要于 Web 发起 HTTP 请求或在 Android 访问网络时才开启 `network = true`。
- **漏洞披露与许可证。** 安全问题请按 [SECURITY.md](https://github.com/eimsound/cuju/blob/main/SECURITY.md) 私下报告。Cuju 自身代码采用 MIT 许可（[LICENSE](https://github.com/eimsound/cuju/blob/main/LICENSE)）；源自 Fuju 的着色器与移植函数继续保留 Apache License 2.0，详见 [NOTICE](https://github.com/eimsound/cuju/blob/main/NOTICE) 与 [THIRD-PARTY-NOTICES.md](https://github.com/eimsound/cuju/blob/main/THIRD-PARTY-NOTICES.md)。

## 文档导航

| 文档 | 内容范围 |
| --- | --- |
| [快速上手](quickstart.md) | 安装系统包、Rust 与 Clever 0.3.0，构建 `cuju-cli` 与 `cuju-host`，用 `cuju new` 创建应用、跑 smoke 并构建 Web 目标 |
| [控件与布局](widgets-and-layout.md) | 使用 `impl Ui` 编写界面、`cuju.basic` 核心控件、无样式集合、布局引擎、`SlotTable` 状态、焦点、无障碍、`cuju.i18n`、绘制与三级 memo 复用 |
| [架构](architecture.md) | 仓库目录地图、单向依赖图、Clever 引擎模块、帧协议、双路径渲染器与验证分层 |
| [原生构建](native-build.md) | Linux 单二进制静态链接策略、热重载桥接例外、明暗主题、常用构建校验命令，以及 release / dev profile 测量数据 |
| [平台测试](platform-testing.md) | 证据等级、设备检查清单、starter 布局基线，以及 Windows、macOS、Android 与 iOS 的真机验证步骤 |
| [贡献者指南](https://github.com/eimsound/cuju/blob/main/CONTRIBUTING.md) | 本地增量检查、`scripts/verify.sh`、可选集成测试、设计红线与代码来源规范 |
| [安全策略](https://github.com/eimsound/cuju/blob/main/SECURITY.md) | 源码预览支持范围与私下报告漏洞的流程 |
| [变更日志](https://github.com/eimsound/cuju/blob/main/CHANGELOG.md) | 未发布预览期的范围、新增功能、改动与迁移说明 |
