# Cuju 跨平台原生 GUI 框架：路线图与架构决策（ROADMAP）

> **状态（2026-12-18）**：本路线图写于 2026-12-06，§3 中的 Phase 0–6 均已实施完成（执行记录见 [STATUS.md](STATUS.md)），因此 §3 是历史计划；§1–§2 的原则与 §4 的 ADR 仍是现行设计依据，被后续事实改变的地方已在原处标注。
>
> - Phase 2/3 的 macOS、Windows、Android、iOS 平台壳最初按 `ADR-010` 只提交在 `platform/*` 分支，2026-12-16 已移植合入 `main`（`36855fa`、`bf5e030`、`6508003`、`a3f30d6`），`ADR-010` 的分支隔离策略随之结束。这四个平台目前标为 Experimental，Linux 与 Web 标为 Supported，见 [docs/release-verification.md](../../docs/release-verification.md)。
> - 当前代码结构见 [docs/architecture.md](../../docs/architecture.md)。
> - Fuju 引用是设计参考来源（Apache-2.0，见 `docs/release-distribution.md` A6），路径相对于 Fuju 仓库根目录；`../cuju-fluent`、`../clever-i18n` 指与本仓库同级检出的独立仓库。

## 1. 项目定位与核心原则

**Cuju** 是一个以 **CleverLang (`.clvr`)** 作为唯一 UI 核心引擎、以 **零 `winit`、零 `wgpu` 的薄原生平台壳（Thin Native Shell）** 作为各端宿主层的跨平台 GUI 框架。

### 核心设计原则

1. **厚 Clever 核心 + 极薄原生壳**：
   - **Clever 核心（OS 无关、GPU API 无关、浏览器 DOM 无关）**：承担响应式/保留式 Arena 节点树、模板 DSL、布局引擎、主题令牌、动画插值、文本排版与编辑、矢量几何、脏矩形计算、GPU Scene 生成、语义 PaintSink 流生成、控件库、语义无障碍树与软件光栅测试。
   - **原生平台壳**：只保留 OS 窗口与事件循环、硬件图形呈现（桌面/移动）、字体塑形与栅格解码、平台原生文本框（Web）、剪贴板/IME/Portal/AccessKit 等纯宿主胶水。
2. **Linux 只做 Wayland，不做 X11；原生一步到位**：
   - 桌面/移动壳完全不使用 `winit` 与 `wgpu`（包括运行时不带 `naga`），直接绑定各平台原生窗口系统与图形 API。
   - Linux 端直连 `libwayland-client` + `wayland-protocols` + 原生 Vulkan（`libvulkan.so.1`），彻底舍弃 X11 路径与历史兼容包袱。
3. **Day-1 双呈现接缝（GPU Scene + Semantic PaintSink）**：
   - 借鉴 Fuju 最新 NativeWeb 方案（参考 `Tryanks.Fuju.NativeWeb` 仓库与 Fuju 仓库的 `src/Fuju/Graphics/IPaintSink.cs`、`NativeTextFields.cs`）以及 Rust `NSH` (Native Shell) 的双端共享思路，从第一天在 Clever 核心设计两套并行呈现输出通道：
     - **GPU Scene 通道**（Linux Wayland / macOS / Windows / Android / iOS）：输出 16 字节对齐的平坦图元数组、图集更新指令与脏矩形（Damage Rects）+ 局部原地 Patch。
     - **Semantic PaintSink 通道**（Web 原生 DOM 与调试检查器）：输出带稳定节点边界的保留式语义二进制流（`BeginNode`/`EndNode`/`RetainNode`/`DropNode` + 矢量/文本/原生输入框放置指令），Web 端通过 `clever wasm` 编译后直接驱动浏览器 DOM / CSS / inline `<svg>` / 原生 `<input>` 与 `<textarea>`，并在 Web 构建中裁剪掉 GPU 图集与三角化管线。
4. **单一布局与状态真相源**：
   - 无论是原生 Vulkan/Metal/D3D11 端，还是 Web 原生 DOM 端，所有节点布局计算、滚动偏移、焦点管理、指针与键盘路由、状态机均由 Clever 核心唯一裁决；Web 端不把布局权交给 CSS，也不做浏览器端段落测量（与 Fuju NativeWeb 方案一致）。
5. **可验证性与确定性测试**：
   - 核心几何、布局边界、UTF-8 光标与编辑、色彩打包、Arena 索引与切片不变量优先使用 Clever `law` / `requires` / `ensures` 配合 `clever prove`（`bv` / `simp` / `lean:`）进行机器证明。
   - 配合纯软件光栅器与离屏 Vulkan（支持 `llvmpipe`）像素比对（单通道容差 $\le 1$）确保跨端渲染一致性。
   - 导出边界编译使用 `--trap=return`，宿主在捕获异常返回码后调用 `clv_reset()` 恢复可控状态，避免单帧逻辑错误直接杀掉整进程。
6. **开发体验优先（纯 Clever 应用项目 + 统一 `cuju` CLI）**：
   - **纯 Clever 应用边界**：应用开发者只需维护纯 Clever 项目（`clever.toml` + `.clvr`），无需接触 `Cargo.toml`、`clever c`/`clever rust`/`clever wasm` 或任何平台原生壳编译链接细节；全部开发、测试与打包流程由 **Rust 实现的 `cuju` CLI**（基于 `native/` workspace 与 `cuju-runner` 演进复用）统一接管。
   - **开发期热重载 (`cuju dev`)**：原生壳预编译后基本不动，修改 Clever 代码仅重新编译轻量 C 共享库（`.so`/`.dylib`/`.dll`，亚秒级）或 Web Wasm，通过 `@derive(Codec<Scale>)` 导出/恢复应用状态实现保活热更新。
   - **一体化测试与发布 (`cuju test` / `cuju build`)**：一键串起 `clever check`/`test`/`prove`、`stepFast == stepNaive` 差分等价与无头像素回归，并按目标平台静态链接 LTO 单文件可执行文件、移动端安装包或 Web 原生 DOM 产物。

---

## 2. 明确的非目标（Non-Goals）

- **不使用 `winit`**：避免缺失 `xdg_popup`、自定义标题栏 `HitTestFrame`、系统材质同步、精细帧调度与 IME 细节。
- **不使用 `wgpu`**：避免多占一张全屏离屏纹理、无法直接脏矩形上屏（Swapchain 图像所有权不可观测）、`naga` 运行时体积与冷启动编译延迟。
- **不做 Linux X11**：不再编写 X11/XCB/XIM/EWMH 适配层。
- **不在 Clever 内模仿 C# OOP 继承或共享可变闭包树**：顺应 Clever 的第二类借用、值不可变 `data`、CoW 堆值与编译期单态化模板尾随 Lambda 范式。
- **Web 端不做全屏 `<canvas>` 自绘**：仅在位图/可更新像素缓冲区处使用局部 2D `<canvas>` 或 `<img>`，主页面必须是真实 DOM 文本 + `<svg>` + 原生输入控件；不做真正语义 `<button>` 替代自绘控件外观（保留设计系统一致性）。

---

## 3. 跨平台分期路线图

严格按以下顺序推进，前一阶段架构边界稳定并验证通过后再扩展下一平台：

```text
Phase 0 (架构地基与双接缝) [main] ✅ DONE
   └──> Phase 1 (Linux Wayland + 原生 Vulkan，不做 X11) [main] ✅ DONE (+ T10 Clever 0.2.0 目录布局 / T11 2026.12.7 DSL)
           └──> Phase 5 (无头交互原语、可插拔设计系统底座、应用平台层、`cuju` CLI、检查器与 gate 门禁) [main]
                   └──> Phase 6 (独立项目 ../cuju-fluent：Fluent Design 2 完整组件与样式库) [../cuju-fluent]
                           ├──> Phase 2 (macOS AppKit/Metal [branch: platform/macos] + Windows Win32/D3D11 [branch: platform/windows])  ✅ 2026-12-16 已合入 main
                           ├──> Phase 3 (Android SurfaceView/Vulkan [branch: platform/android] + iOS UIKit/Metal [branch: platform/ios])  ✅ 2026-12-16 已合入 main
                           └──> Phase 4 (最后实施：Web 原生 DOM/CSS/SVG + 原生 <input>，非 Canvas) [main]
                                   └──> Future (../cuju-md3 等第三方设计系统，零侵入复用 Phase 5 底座)
```

> **执行顺序与分支隔离策略**（历史：所述顺序已执行完毕，第 2 条的平台分支已于 2026-12-16 合入 `main`）：
> 1. 优先推进本机可 100% 实测闭环的 `main` 主线：**Phase 5（无头原语 + 应用开发者平台层 + `cuju` CLI + 检查器）→ Phase 6（`../cuju-fluent` Fluent 2 组件库）**，随后再切独立分支补齐缺乏本机实机 SDK 的 **Phase 2/3（macOS / Windows / Android / iOS）**，**Web 原生 DOM 平台（Phase 4）留到最后实施**（其依赖的 `PaintSink` 接缝已在 Phase 0 冻结，不影响前置阶段）；
> 2. 凡缺乏本机实机/原生 SDK 运行验证的平台壳（macOS / Windows / Android / iOS）一律在独立平台分支（`platform/macos`、`platform/windows`、`platform/android`、`platform/ios`）开发与审查，确保 `main` 分支始终保持 100% 本机可构建、可测试、可验收的全绿状态；待对应平台真机/CI 验证通过后再合入 `main`。

### Phase 0：架构地基、ABI 契约与双呈现接缝
- **目标**：建立零 OS 依赖的 Clever UI 核心骨架、FII/二进制帧协议、原生平台抽象 Trait 契约，以及无头软件光栅验证环。
- **核心产出**：
  - `clever-toolchain`（`0.3.0`，含 `#32` 固有 `impl Type` 块与 `#33` Receiver Lambdas）+ 根 `clever.toml`（`package cuju`，零硬编码 `../cleverlang/lib/std` 路径依赖，直接使用工具链内置 `std`）+ `src/lib.clvr`（`public import self.core.*`）+ `src/core/`（`cuju.core` 目录模块）：纯数学/布局/主题/UTF-8 文本编辑、`Ui` Arena 与 `impl Ui` + Receiver Lambda 声明式 DSL、`Style(...)` 默认值记录、`memo` 剪枝、GPU `Scene`（对齐 Fuju `Quad`/`Shadow`/`Underline`/`MonoSprite`/`PolySprite`/`LayerComposite`/`PathFill`）、`PaintSink` 保留式语义帧编码器、语义无障碍树。
  - `native/cuju-platform/`：100% OS 无关的宿主契约（`Platform`、`PlatformWindow`、`PlatformPopup`、`Renderer`、`PaintSink`、`NativeTextFields`、`TextSystem`、`ImageDecoder`、`Clipboard`、`AccessibilityAdapter`）。
  - `native/cuju-abi/`：构建期调用 `clever c --trap=return` 与 `clever rust --trap=return`，封装安全的 `CleverApp`、零堆分配复用缓冲与开发期 `.so` 热重载器。
  - `native/cuju-testing/`：无头 `HeadlessPlatform`、与着色器逐行等价的 CPU `SoftwareRenderer`、确定性测试字体与像素对比测试工具。

### Phase 1：Linux Wayland + 原生 Vulkan（首个完整原生参考平台，不做 X11）
- **目标**：在不使用 `winit` 与 `wgpu` 的前提下，在真实 Wayland 合成器与无头 `llvmpipe` Vulkan 环境下跑通 Fuju 级核心桌面能力与完整 Gallery 示例。
- **核心产出**：
  - **原生 Wayland 客户端 (`native/cuju-wayland/`)**：
    - 直调 `libwayland-client` 与 `wayland-scanner` 生成的协议绑定；
    - 必需全局对象：`wl_compositor` ($\ge 4$)、`wl_shm`、`xdg_wm_base`、`wl_seat`；
    - 完整桌面协议：`wp_viewporter` + `wp_fractional_scale_v1`（真分数缩放）、`zxdg_decoration_manager_v1` + 极简客户端边框（CSD）回退、`xdg_popup` + `xdg_positioner`（真弹出层与边缘翻转/滑动避让）、`wp_cursor_shape_manager_v1`（带 `libwayland-cursor` 回退）、`zwp_text_input_manager_v3`（Wayland 原生 IME）、`wl_data_device_manager`（剪贴板与拖放基础）、`xdg_activation_v1`、`ext_background_effect_v1`（支持时开启模糊背景）；
    - 多读者事件循环（`wl_display_prepare_read` + `poll` + 每窗 `timerfd` 实现 `RequestFrameAfter` 低功耗唤醒）+ `xkbcommon` 键盘映射与重复按键。
  - **原生 Vulkan 渲染器 (`native/cuju-vulkan/`)**：
    - 直调原生 Vulkan（`ash` 加载 `libvulkan.so.1`）；WGSL 单一着色器源码仅在**构建期**通过 `naga` 编译为 SPIR-V（`include_bytes!` 内嵌，运行时零 `naga` / 零 `wgpu`）；
    - 支持 `VK_KHR_wayland_surface` 窗口呈现与 `VK_EXT_headless_surface` / 离屏渲染回读（`RenderToPixels`）；
    - 实现 SDF 圆角矩形与四边独立边框、解析高斯阴影、直线/波浪下划线、R8 字形图集（含亚像素过滤）、RGBA8 预乘位图/彩色字形图集、离屏层与模糊、4x MSAA 模板矢量路径填充、以及多缓冲帧号追踪的脏矩形局部重绘。
  - **Linux 原生服务 (`native/cuju-services/`)**：
    - 文本系统：`fontconfig` + `harfrust` / `skrifa`（字体匹配、Run 塑形与字形轮廓提取）；
    - 图片与矢量：`resvg`（SVGZ/系统字体）与图片解码（PNG + `zune-jpeg` / `image-webp` / `gif`）；
    - 桌面集成与无障碍：D-Bus（`zbus`）XDG Desktop Portal（深浅色/高对比度/减弱动画监听、原生文件选择器）、AccessKit Unix（AT-SPI）。
  - **面向应用开发者的 `cuju` CLI 雏形（基于 `native/cuju-runner/` 演进，Rust 单文件分发）**：
    - 面向纯 Clever 应用项目（`clever.toml` + `.clvr`）屏蔽 `Cargo.toml`、`clever c`/`clever rust` 与原生壳链接细节；
    - 规划并按阶段完善四大核心命令面：项目脚手架与入口识别（`cuju new` / 自动解析 `clever.toml`）、`cuju dev`（原生/Web 保活热重载与 `CUJU_DISABLE_MEMO`/`CUJU_DISABLE_PATCH` 排障开关）、`cuju test`（`clever check`/`test`/`prove` + `stepFast == stepNaive` 差分 + 无头/离屏像素回归）、`cuju build`（按目标平台编译组装桌面/移动单文件或安装包及 Web 原生 DOM 产物）。
  - **完整验收**：`clever check`/`test`/`prove` 全绿；`SoftwareRenderer` 与 `cuju-vulkan` (`llvmpipe`) 逐像素校验通过；真实 Wayland 窗口展示完整 Gallery 并通过自动化烟雾测试。

### Phase 2：macOS 与 Windows 原生平台（独立分支：`platform/macos`、`platform/windows`）
> （历史）当时的开发机缺少 macOS / Windows 原生 SDK 与实机运行验证环境，本阶段代码严格落在独立平台分支，按同样 Dev/Review 流程审查并做静态/交叉检查，不直接污染 `main`。
- **macOS (`native/cuju-macos/`，分支 `platform/macos`)**：
  - 窗口与系统集成：AppKit（`NSApplication`、`NSWindow`、`NSPanel` 弹出层、自定义标题栏下保留系统红绿灯并与 `SystemTitleBarControls` 矩形避让、`NSVisualEffectView` / `NSGlassEffectView`、原生菜单与状态栏图标、CoreFoundation `CFRunLoopTimer` + `CVDisplayLink` 帧调度）；
  - 渲染器：`shaders/metal/Fuju.metal` 风格着色器经 Xcode `metal`/`metallib` 构建期预编译，使用 `CAMetalLayer` 可复用 drawable 帧号追踪实现真正零拷贝脏矩形局部绘制；
  - 文本/图像/无障碍：Core Text + ImageIO + AccessKit macOS。
- **Windows (`native/cuju-windows/`，分支 `platform/windows`)**：
  - 窗口与系统集成：Win32 `HWND`、`WM_NCHITTEST` 与 `HitTestFrame`（完整保留 Win11 Snap Layouts、贴边动画与系统菜单）、DWM `DWMWA_SYSTEMBACKDROP_TYPE`（Mica/Mica Alt）+ DirectComposition Acrylic 弹窗模糊、IMM32 IME 组合、OLE 拖放、独立 `FramePacer` 线程 + `SetTimer`；
  - 渲染器：HLSL 经 `fxc`/FXC 预编译 DXBC，Direct3D 11 Flip-Sequential swap chain + `Present1` 原生脏矩形提交、设备丢失自动恢复与资源重建、WARP 软件回退；
  - 文本/图像/无障碍：DirectWrite + WIC + AccessKit UIA。

### Phase 3：Android 与 iOS 移动原生平台（独立分支：`platform/android`、`platform/ios`）
> 同 Phase 2，缺乏真机/原生 SDK 验证环境时严格落在独立平台分支。
- **Android (`native/cuju-android/`，分支 `platform/android`)**：
  - `Activity` / `SurfaceView` / `ANativeWindow` 生命周期、多窗口与安全区/软键盘 inset 适配、弹窗视图避让软键盘与返回手势；
  - 原生 Vulkan（`VK_KHR_android_surface`，参考 Fuju `fuju_vulkan.h` 的 `AHardwareBuffer` / `samplerYcbcrConversion` 视频硬件缓冲互操作）+ HarfRust + AccessKit Android。
- **iOS (`native/cuju-ios/`，分支 `platform/ios`)**：
  - `UIWindowScene` / `CAMetalLayer` + 弹窗层、软键盘与安全区避让、iPadOS 多 Scene 窗口、`UIVisualEffectView` / `UIGlassEffect`；
  - Metal + Core Text + ImageIO + AccessKit iOS。

### Phase 4：Web 原生 DOM 平台（非 Canvas 绘画，对标 `Tryanks.Fuju.NativeWeb` & `NSH`）
- **目标**：与 Phase 1–3 共享**完全同一份 Clever 核心代码与布局引擎**，在浏览器中实现真正的原生 Web 呈现与原生文本框体验。
- **技术路径**：
  - Clever 侧编译为 Wasm32（规划为 `clever wasm --caps=host --trap=return`；实际 `cuju build --target web` 走 `clever wasm-c --caps=host --trap=return` + `clang --target=wasm32` + `wasm-ld`。当时的 `src/core/scene.clvr` 现为 `src/core/render/scene/`，GPU 场景与图集模块在 Web target 下不接入），直接产出 `PaintSink` 保留式语义二进制帧（与 Fuju `FrameOp` 同源）；并直接依托 Clever 内置的 Wasm shadow-stack guard（深递归/栈溢出稳定触发可恢复 trap 状态码 `14`），在浏览器宿主侧统一拦截恢复并触发 `clv_reset()` + 边界全量重建，避免静默栈破坏或整页崩溃。
  - Web 宿主（规划为轻量 TypeScript；实际为零依赖 ESM JavaScript 运行时 `web/src/`，附 `web/types/` 类型声明）：
    - `DomPaintSink` 协调器：按 `NodeId` 维护真实 DOM 骨架与样式缓存，支持 `RetainNode`/`DropNode` 原地增删改，绝不在主页面铺设整屏 `<canvas>`；
    - 文本呈现：为已塑形字形 run 发射精确定位的 `<span>`（配合 `FontFace` 注册与基线度量缓存，字距漂移超阈值时自动切分 span）；
    - 矢量与图标：发射内联 `<svg>` + `<path>`/`<defs>` 渐变，同几何路径按 ID 复用定义；
    - 图片与动态像素：仅在位图节点使用局部 2D `<canvas>` 或 `<img>`；
    - **原生文本框宿主（对齐 `IPlatformNativeTextFields`）**：`TextField`/`PasswordBox`/`TextArea` 在 DOM 中托管真实 `<input>`/`<textarea>`，获得浏览器原生 IME、拼写检查、光标选区、剪切板、密码切换与原生无障碍；键盘事件先送达 Clever 核心（处理 `Enter`/`Tab`/`Escape` 与快捷键），未消费时放行浏览器默认编辑行为并通过增量替换回调双向同步到 Clever。
    - **Web 平台接缝**：接入浏览器 History/URL 同步（为 Phase 5 Router 提供 Deep Link 与前进/后退支持）、`cuju.toml` 驱动的 `index.html` 与带 hash 静态资源/字体打包、`localStorage`/`IndexedDB` 持久化适配，以及浏览器 `lang`/`dir="rtl"` 同步与 `Intl.*` 重型格式化委托。
  - 验证：使用无头 Chromium（`uv run --with playwright`）验证首帧零控制台错误、页面无主呈现 `<canvas>`、文本宽度核对及原生输入框双向编辑一致性。

### Phase 5：无头交互原语、应用开发者平台层与开发测试生态（`main`）
- **目标**：在 `cuju` 核心中完成「引擎/无头原语」与「外部设计系统」解耦，并补齐面向最终应用开发者的开箱即用平台层与工具链，使业务应用仅需维护纯 Clever 代码（`clever.toml` + `cuju.toml` + `.clvr`）即可构建、测试与发布真实跨平台软件。
- **核心产出**：
  1. **无头交互原语与可插拔设计系统底座**：
     - **无头行为原语（设计系统无关，核心状态机经 `clever prove` 证明）**：`Clickable`/`RepeatButton`、`Checkable`（2/3 态）、`Adjustable`（滑块/步进/键盘微调）、`Selectable`/`ItemSelection`（单选/多选/区间选/Roving Tabindex）、`RadioGroup`、`Overlay`/`Flyout`/`Menu`/`MenuBar`/`ToolTip`（定位/轻退/焦点回收）、`SplitPanel`、`VirtualList`/`TreeView`/`TableView`（虚拟化、列宽与排序逻辑）、`TextEditor`/`UndoHistory`/`TextValidation`（含原生文本框双向同步）。
     - **可插拔主题与样式扩展接缝**：系统环境信号（`ThemeMode` Light/Dark/HighContrast、`AccentColor`、`ReducedMotion`、`Locale`、DPI 缩放）、统一 `InteractionState` 与基于 `Ui` Slot Table 的强类型主题槽位，不硬编码 Fluent 或 MD3 专属视觉规范。
  2. **面向应用开发者的平台能力层（详见 `ADR-013`）**：
     - **高层 `App` 入口与自动 ABI 胶水**：应用侧仅编写 `init` / `update` / `view`（模型带 `@derive(Codec<Scale>)`），隐藏 `FrameHeader`、`cuju_init`/`cuju_step` 与字节流解包，由框架 + `cuju` CLI 自动生成导出胶水；
     - **统一应用元数据清单（`cuju.toml`）**：集中声明应用名、App ID、版本号、图标、窗口默认/最小尺寸、资源目录与权限，供 `cuju build` 自动生成 `.desktop` / `Info.plist` / Windows manifest / `index.html`；
     - **异步副作用通道（`Effect` / `Command`）**：为纯同步 `cuju_step` 提供统一的 `TaskId` 异步 I/O 桥接（定时器/防抖、后台计算、文件读写、HTTP/WebSocket/SSE），结果作为事件回灌下一帧，并在 `HeadlessPlatform` 提供确定性 Mock 执行器；
     - **资源与字体管线（`Assets & Fonts`）**：基于 `cuju.toml` 生成强类型 `AssetId`，开发期热读取、发布期桌面静态内嵌单文件 / Web 带 hash 静态打包，配异步解码与 LRU 缓存；
     - **路由与导航（`Router`）**：纯 Clever 路由栈与参数传递（热重载保活），衔接 Web History/Deep Link 与移动端系统返回手势；
     - **轻量本地持久化（`Storage / Preferences`）**：基于字节/`Codec<Scale>` 的轻量 KV 设置存取（桌面 XDG/AppData、Web `localStorage`/`IndexedDB`、无头内存实现）；
     - **桌面集成与多窗口**：多窗口/模态子窗口路由、统一快捷键抽象（自动区分 macOS `Cmd` 与 Linux/Win `Ctrl`）、`openUrl`、外部文件拖入与列表内拖拽；
     - **国际化与 RTL（`i18n`，三层解耦，详见 `ADR-014`）**：`cuju.core` 仅保留零外部依赖的最小 GUI 地基（BCP-47 `Locale` / `LayoutDirection` 信号、`localeVersion: U32` 联动 `useMemo` 失效、BCP-47 透传文本塑形与 Web `lang`/`dir`、逻辑 `start`/`end` RTL 自动镜像与 `forceLtr` 逃生口）；`.ftl` 解析、强类型代码生成与 CLDR 复数规则由独立生态库 `clever-i18n`（`../clever-i18n`，`clever.i18n`）负责；Cuju 侧仅通过薄接入包 `cuju-i18n`（`cuju.i18n`）桥接 `Ui`/`localeVersion` 并将各平台原生格式化能力适配为 `clever.i18n` 的 `trait L10nFormatter`；`cuju` CLI 按 `cuju.toml` 约定触发 `clever-i18n` 即可；
     - **受控自定义绘制与外部纹理槽位**：提供 `CustomCanvas`（2D 矢量/像素回调）与 `ExternalTexture`（视频帧/零拷贝纹理句柄）逃生舱，兼顾图表、白板与视频场景。
  3. **开发体验、声明式测试与质量门禁**：
     - **完整 `cuju` CLI**：落地 `cuju new` / `cuju dev` / `cuju test` / `cuju build` / `cuju doctor` 全量命令面；
     - **开发期 Error Overlay 与性能 HUD**：结合 `--trap=return` + `clv_reset()` 与热重载监听，在编译失败或单帧 Trap 时在窗口内展示可读错误浮层并在保存修复后自动恢复；提供快捷键可切换的性能 HUD（帧耗时、`useMemo` 剪枝率、`usePatch` 命中率、脏区面积比）；
     - **面向应用作者的声明式 UI 测试 DSL**：基于 `cuju-testing` 与 `testId`/语义树提供高层测试 API（`findByTestId`/`findByText`、点击/输入模拟、状态与截图快照断言，自动联动 `stepFast == stepNaive`），接入 `cuju test`；
     - **UI 检查器、API 封装与发布门禁**：基于 `PaintSink` 流实现无侵入式实时 UI 检查器（Node 树、约束盒、帧时间与脏区热力图）；对关键核心模块启用 Clever `@noabort` 与 `clever gate` 发布收据门禁；依托 `clever 0.2.0` 的 `internal` 可见性与 `public import` 门面收口 `cuju` 公共 API，并通过 `clever pkg` 与基于公开路径键值的 `clever.lock` 规范分发 `cuju`、`cuju-fluent`、`clever-i18n` 等生态包（内部目录重构只要保持 `public import` 公开路径不变，即可维持下游 `clever.lock` 稳定）。
  4. **明确延后为远期可选扩展（不塞入核心薄壳）**：系统 Keyring / 数据库驱动插件、原生全局菜单栏 / 系统托盘（Desktop Extras；OS 桌面通知已在 Linux 上实现）、以及嵌入任意原生 OS 子视图 / `<iframe>`（会破坏统一裁剪圆角、层透明与 Z 序，仅作为平台专用可选逃生舱）。（后续：系统菜单与托盘的 Clever 侧模型、编解码与服务注册已在 `src/app/desktop/`（`menu*.clvr`、`tray.clvr`、`services.clvr`）实现；Keyring、数据库与原生子视图仍未纳入。）

### Phase 6：Fluent Design 2 独立组件库项目（同级独立仓库 `cuju-fluent`）
- **目标**：在同级独立仓库/项目 `../cuju-fluent`（`package cuju.fluent`，采用 Clever `0.2.0` 标准 `src/` 目录模块布局，通过 `clever.toml` 依赖 `cuju = { path = "../cuju" }` 且零硬编码 `std` 路径，后续接入 `clever pkg` 与公开路径 `clever.lock` 分发）中，参考 Fuju 仓库 `src/Fuju.Fluent/` 与微软官方 Fluent Design 2 / WinUI 3 规范，实现生产级 Fluent Design 2 设计系统与组件库，并以此端到端检验 `cuju` 设计系统底座与 `internal`/`public import` API 边界的零侵入扩展能力。
- **核心产出**：
  - **Fluent Design 2 设计令牌体系（`Theming`）**：
    - 完整 Light / Dark / HighContrast 语义色阶（Fill：Control/Subtle/Accent/Card/Layer/Smoke/System；Stroke：Control/Card/Surface/Divider/Focus；Text：Primary/Secondary/Tertiary/Disabled/OnAccent；基于系统 Accent 动态派生多态色阶）；
    - Fluent 2 字体阶梯（`Caption` / `Body` / `BodyStrong` / `BodyLarge` / `Subtitle` / `Title` / `TitleLarge` / `Display`）、圆角体系（`ControlCornerRadius = 4`、`OverlayCornerRadius = 8`）、阴影/层级（Elevation）、动效曲线（`FastInvoke` / `StrongInvoke` / `ControlFastOutSlowIn`）与材质配方（Mica / Mica Alt / Acrylic / Smoke）。
  - **Fluent 2 样式化控件目录（固有 `impl Ui { ... }` 组件块 + Receiver Lambda `once (&mut Ui).() -> Unit` + `Style(...)` 默认值记录 + 模板尾随回调，零侵入复用 `cuju.core` 无头行为与双呈现管线）**：
    - 基础输入：`Button`（Standard / Accent / Subtle）、`ToggleButton`、`RepeatButton`、`HyperlinkButton`、`DropDownButton`、`SplitButton`、`CheckBox`（2/3 态）、`ToggleSwitch`、`RadioButton`、`Slider`；
    - 文本与表单：`TextBlock`（Type Ramp）、`TextBox`、`PasswordBox`、`NumberBox`、`AutoSuggestBox`、`ComboBox`；
    - 导航与容器：`NavigationView`（Left/Top/Compact）、`TabView`、`BreadcrumbBar`、`Expander`、`Segmented` / `SelectorBar`、`SettingsCard`、`SplitView`、`Separator`、`TitleBar`（自定义 Fluent 标题栏）；
    - 状态与反馈：`InfoBar`（Info/Success/Warning/Error）、`InfoBadge`、`Tag`、`ProgressBar`（确定/不确定）、`ProgressRing`、`Toast`、`ToolTip`；
    - 浮层与集合：`Flyout`、`MenuFlyout` / `ContextMenu`、`MenuBar`、`CommandBar` / `CommandBarFlyout`、`TeachingTip`、`ContentDialog`、`ListView` / `TreeView` / `TableView` Fluent 样式、`FluentIcon`（SVG Path 矢量图标）。
  - **独立 Fluent Gallery 与验收**：
    - 在 `../cuju-fluent` 内提供完整交互式 Fluent 2 Gallery，支持 Light/Dark/HighContrast 实时切换；
    - 复用 `cuju` 的 `clever prove`/`test`、`stepFast == stepNaive` 差分等价测试、`PaintSinkRecorder` 验证、`SoftwareRenderer` vs `cuju-vulkan` (`llvmpipe`) 像素比对与实机 Wayland 冒烟验证。

---

## 4. 关键架构决策记录（ADR）

### ADR-001：为何放弃 `winit` + `wgpu` 且 Linux 仅实现 Wayland
- **背景**：通用抽象库 `winit` 缺少系统级 `xdg_popup` 原语、自定义标题栏逐点命中测试、精细系统材质联动及完整 IME 组合串控制；`wgpu` 不暴露 swapchain 图像索引且视 surface texture 为未初始化，导致高分屏下无法直接做增量脏矩形重绘（必须多占全屏离屏纹理并整帧复制），同时附带 `naga` 运行时体积与首帧着色器转译延迟。X11 协议历史包袱沉重，现代 Linux 桌面已以 Wayland 为主。
- **决策**：零 `winit`、零 `wgpu`、零 X11。桌面/移动宿主层直接对接各系统原生窗口与图形 API。
- **代价**：各平台壳需要独立维护（参考 Fuju 成熟实现可大幅压缩试错成本）。

### ADR-002：为何选择 Rust 作为默认原生薄壳（配合构建期 `naga` 编译 WGSL→SPIR-V）
- **背景**：Clever 核心自身编为 C11 库（或 Wasm），不强绑定特定宿主语言。需要为 Wayland + 原生 Vulkan 选择稳健的原生壳实现。
- **决策**：采用 **Rust 原生薄壳**（直调 `libwayland-client` 与 `ash` Vulkan 绑定，**严格禁止依赖 `winit`、`wgpu` 或任何 X11 crate**），着色器以统一 WGSL 为源，在 `build.rs` 构建期用 `naga` 编译为 SPIR-V 字节码（零 apt 额外工具要求；若环境已安装 `glslang-tools`，亦可作为可选对比校验工具）。
- **收益**：`clever rust` 原生生成 `#[repr(C)]` 结构体与编译期 `const` 尺寸/偏移断言，彻底消除 FFI 结构体布局漂移；同时方便复用 Rust 生态里与 Fuju 同源的纯底层库（`harfrust`、`resvg`、`accesskit_unix`、`zune-jpeg` 等）。

### ADR-003：为何 UI 模型采用「Arena 保留树 + 尾随 Lambda 模板 DSL + `ui.memo` 剪枝」
- **背景**：Fuju 在 C# 中依赖 `Node` 类继承、父子双向指针、`Scope` 侵入式双向链表与可变闭包的细粒度 `[State]` 追踪。CleverLang 设计上禁止类继承、禁止 trait object、第二类借用 `&T`/`&mut T` 不能存储在数据结构中、可存储闭包当前仅支持按值拷贝且禁止捕获堆值。
- **决策**：Clever UI 核心采用 **扁平 `Buf<Node>` Arena（`NodeId` 索引）+ 模板尾随 Lambda DSL + `@derive(Eq)` 属性驱动的 `ui.memo` 子树剪枝 + `HashMap<U64, WidgetState>` 跨帧状态保持**。
- **收益**：完美贴合 Clever 的所有权、零 GC、编译期单态化与状态传递等价证明模型；无需与编译器借用规则对抗，同时保留跳过未变子树的保留式性能。

### ADR-004：为何在 Day-1 建立 `Scene` + `PaintSink` 双呈现接缝
- **背景**：若只输出扁平 GPU `Scene`（如 `Quad`/`MonoSprite`），到呈现层时节点树、文本语义、矢量原语与可编辑文本框边界已经全部消失，后期无法做出真正的 Web 原生 DOM 渲染（只能退化成 Canvas 绘制）。
- **决策**：UI 绘制阶段统一经由抽象的绘图上下文写入；编译期/构建配置可切换输出到 `Scene`（GPU 端）或 `PaintSink`（Web DOM 端与检查器），且 Web 构建不链接 GPU 场景排序/图集/三角化模块。

### ADR-005：Clever ↔ Host FFI 边界铁律
经过对 CleverLang 编译器（`Clever/Core/Elab.lean`、`Clever/Flow/Lower.lean`、`Clever/Backend/C.lean`、`Clever/Cli/Interop.lean`）源码级核验，确定以下不可违反的边界规范：
1. **禁止裸 `F32`/`F64` 跨 `extern`/`export` 边界**：Flow IR 将浮点按 `bv 32`/`bv 64` 处理，C 后端生成 `uint32_t`/`uint64_t` 原型，且 `clever header`/`clever rust` 尚不支持含浮点字段的结构体。所有跨界坐标/浮点值一律通过 `F32.toBits()` / `F32.fromBits(u)` 以 `U32` 传递。
2. **`Slice<Record>` 元素必须零填充且仅含定长无符号整数**：`Elab.lean` 的 `plainWhy` 要求记录切片元素仅包含 `U8`..`U64`（不含 `U128` 与 `Bool`）或嵌套纯记录，且从宽到窄排列保证零填充字节；有符号值以补码位模式打包为 `U32`/`U64`。
3. **禁止 `RawPtr`、`enum`/`Option`/`Result`、存储函数类型跨 `extern`/`export` 边界**。
4. **导出记录统一收口在入口模块**：避免跨包类型名在生成头中出现前缀不一致。
5. **所有稳态帧缓冲区由宿主预分配并作为 `&mut Slice<T>` / `&mut Buf<U8>` 传入**，避免每帧跨边界堆分配。
6. **所有导出构建强制带 `--trap=return`**，宿主在非 `0` 状态后必须调用 `clv_reset()`。

### ADR-006：开发期热重载机制
- **决策**：发布期静态链接；开发期通过环境变量开关将 Clever 引擎编为独立的 `libcuju_app.so` 动态库，宿主在热重载前调用 `cuju_save_state(&stateIn, &mut outBuf)`（底层调用 Clever `@derive(Codec<Scale>)` 编码），重新 `dlopen` 新版动态库后调用 `cuju_load_state(&bytes, &mut stateOut)` 恢复应用状态与界面滚动/文本状态，并向恢复后的首帧设置 `FORCE_FULL_REBUILD` 兜底标记。

### ADR-007：保留式更新三档降级、`useMemo`/`usePatch` 独立开关与 `stepNaive`/`stepFast` 差分等价
- **背景**：细粒度响应式图（`Snapshot`/`RecomposeScope`）强依赖动态追踪图与可变闭包，不契合 Clever 所有权模型；而缓存剪枝（Memo）与原地属性更新（Patch）一旦失效逻辑遗漏极易造成 Stale Cache 或漏脏区。
- **决策**：
  1. 坚持三档降级：`useMemo` 子树剪枝（`@derive(Eq)` 比较 `props == prevProps`，GPU 复用图元区间，PaintSink 发射 `RetainNode`）→ `usePatch` 局部原地 Patch（仅外观属性变化且拓扑/尺寸未变时原地改上帧 Scene 字段并提交 `DamageRect`）→ 全量重排重绘；
  2. 核心步进入口提供 `stepCore(..., useMemo: Bool, usePatch: Bool)`，封装线上默认 `stepFast(true, true)` 与参考基准 `stepNaive(false, false)`；
  3. 强制落地三大场景：（a）`stepFast == stepNaive` 差分等价测试；（b）首帧、Resize、主题/缩放切换、`.so` 热重载恢复及 `clv_reset()` 后首帧强制走全量重建兜底；（c）`cuju-runner` 提供 `CUJU_DISABLE_MEMO=1` / `CUJU_DISABLE_PATCH=1` 运行期排障开关（通过 `renderMode` 高位标志透传）。

### ADR-008：声明式 UI DSL —— 采用固有 `impl Ui` 块 + Receiver Lambdas（`(&mut Ui).() -> Unit`）+ 无限定 `this` 调用 + `Style(...)` 默认值记录
- **背景与上游演进**：
  - 早期曾因担心 Receiver Lambda 维护私有分叉与 `Resolve`/`Elab` 分层冲突而暂用显式 `ui.` 风格；
  - 随着 CleverLang 上游在 **#32** 正式合入固有 `impl Type { ... }` 块，并在 **#28 / #33**（`https://github.com/cleverlang/cleverlang/issues/28#issuecomment-7455667264`）落地纯前端 **Receiver Lambdas（`(&mut T).(..) -> R`）与无限定 `this` 方法调用**（零 Core/Flow/后端改动、仅绑定最内层 `this` 避免 `@DslMarker` 与 `&mut` 别名冲突、0 参数接收者 Lambda 自动保留外层 `it`、查找优先级「局部 → 模板参数 → 内建 → 顶层 → `this.m(...)`」100% 向后兼容、`(&mut T).(A) -> R` 与 `(&mut T, A) -> R` 转发兼容），原阻塞顾虑已全部消除。
- **正式目标使用方式（锁定 `clever-toolchain = 0.3.0`）**：
  1. **固有 `impl Ui { ... }` 组织框架原语与用户组件**：核心原语（当时的 `src/core/ui.clvr`、`src/core/controls.clvr`，现为 `src/core/ui/` 与 `src/basic/`）、业务页面组件以及外部设计系统（如 Phase 6 `../cuju-fluent`）均以 `impl Ui { fun navBar(&mut this, ...) { ... } }` 组织，彻底消除重复 `fun Ui.` 前缀与冗余 `ui.` 调用噪音（注：`impl` 内方法不加 `private` 修饰符）；
  2. **Receiver Lambda 容器与循环原语**：
     - 所有容器、作用域与步进入口（`column`/`row`/`stack`/`box`/`card`/`scrollView`/`popup`/`memo`/`key`/`withId`/`withTheme`/`withDirection`/`menu`/`flyout`/`uiStepCore`/`uiStepFast`/`uiStepNaive`）统一接受 `once (&mut Ui).() -> Unit`；
     - 提供 `repeat(&mut this, n: U32, body: (&mut Ui).(U32) -> Unit)` 与 `virtualList(..., itemBuilder: (&mut Ui).(U32) -> Unit)`：同时绑定最内层 `this: &mut Ui` 与 `it: U32`，且内部嵌套 0 参数接收者 Lambda（如 `row(...) { ... }` / `key(...) { ... }`）自动捕获外层 `it`；
     - 同步交互控件（如 `button`、`menuItem`）继续使用模板尾随回调 `onClick: once () -> Unit`（零堆分配 `&mut` 捕获外部状态），跨帧/异步事件走显式 Action/Effect 枚举；
  3. **`Style(...)` / Props 带默认值 `data` 记录**：
     - 所有带尾随 Lambda 的容器构建器统一接收带字段默认值的 `Style(...)` 记录（如 `column(Style(pad = 24.0f32, gap = 16.0f32)) { ... }`、`row(Style(gap = 8.0f32, align = Align.Center)) { ... }`、`box("id", Style(bg = ..., radius = 12.0f32)) { ... }`），立即获得高人体工程学的按需样式配置且无需编写多套重载；控件方法直接使用默认参数与具名参数，带尾随 Lambda 的也一样（如 `button("save", "Save", primary = true) { ... }`）；
  4. **顶层 DSL 入口辅助函数 `buildUi`**：提供 `fun buildUi(ui: &mut Ui, body: once (&mut Ui).() -> Unit) { body(ui) }`（同时 `uiStepFast`/`uiStepNaive` 直接接受 `once (&mut Ui).() -> Unit`），让顶层入口一行即可进入声明式 DSL（`buildUi(ui) { dashboard(state) }`）；
  5. **状态与标识约定**：组件私有状态继续通过 Slot Table（`remember*` / `@derive(Codec<Scale>)`）在热重载下保活，循环动态项使用 `key(itemId) { ... }`；**继续明确否决** `context(...)` 隐式类型搜索，严格遵守 Clever 无隐式搜索与最内层单 `this` 借用安全原则。

### ADR-009：GUI 层形式化证明与测试分层策略
- **背景**：对包含大量 `F32` 坐标与插值的布局和保留树编写全量浮点 Lean 证明投入产出比低，而底层索引越界、括号配对失衡、图集重叠与状态机非法跳转却是最致命的结构性缺陷。
- **决策**：
  - 整数与结构不变量（Arena 索引安全与遍历终止、`PaintSink` 括号平衡、Shelf 图集不重叠/不越界、脏区合并覆盖全部变更矩形、UTF-8 光标单调性、控件交互状态机合法转移）统一使用 `clever prove` + `requires`/`ensures` + `@noabort` 机器证明，替代脆弱的底层防御性边界单测；
  - 浮点密集的布局与保留树采用「整数/定点核心不变量证明 + `clever test` 随机性质测试 + `stepNaive == stepFast` 差分等价测试 + 黄金布局样例 + `SoftwareRenderer` vs `cuju-vulkan` 像素比对」组合门禁。

### ADR-010：缺乏本机运行验证环境的原生平台采用独立分支隔离（已结束）
- **状态**：已被后续事实取代。四个平台壳于 2026-12-16 移植并现代化到 `main`（Windows `e87d13d` / 合并 `36855fa`，macOS `4ef6fcc` / 合并 `bf5e030`，Android `5389a1d` / 合并 `6508003`，iOS `a3f30d6`），之后在 `main` 上继续修复（如真机问题 `ada7114`、Windows `c32b8a8`）。`main` 上不再要求「只合入本机可实测的模块」；替代做法是按平台标注成熟度（Supported / Experimental）并写明证据，见 [docs/release-verification.md](../../docs/release-verification.md)。以下为当时的决策原文。
- **背景**：当时的开发宿主机为 Linux x64（具备真实 Wayland 合成器、`llvmpipe` Vulkan、无头 Chromium 与完整 Clever/Rust 工具链），可直接对 Linux 原生壳、Web 原生 DOM、核心引擎与设计系统库执行真实运行验收；而 macOS / Windows / Android / iOS 原生壳在 Linux 上缺乏目标系统 SDK 与真机运行环境。
- **决策**：
  - 凡缺乏本机实机验证手段的平台原生壳一律在独立分支开发与独立审查：`platform/macos`、`platform/windows`、`platform/android`、`platform/ios`；
  - `main` 分支始终只合入在本机完成完整构建与实测验收的模块（Phase 0–1 Linux、Phase 4 Web、Phase 5 核心无头原语与底座、以及独立仓库 `../cuju-fluent`），保证 `main` 随时可全绿构建与运行。

### ADR-011：`cuju` 与外部设计系统库（`../cuju-fluent`、未来 `../cuju-md3` 等）的职责边界
- **背景**：若把 Fluent Design 2 的色板、圆角、阴影、材质与控件外观耦合进 `cuju.core`，不仅会使核心膨胀，还会阻碍未来接入 Material Design 3（`../cuju-md3`）、Cupertino 或自研企业设计系统。
- **严格边界划分**：
  - **`cuju`（本仓库，引擎 + 无头原语 + 通用底座）拥有**：
    1. OS/GPU/DOM 无关的内核：数学/布局/Unicode/文本编辑/Arena/Memo/Patch/Scene/Damage/Path/Atlas/PaintSink/A11y/Protocol/Ui DSL（`ui.remember`、`ui.key`、`stepFast`/`stepNaive`）；
    2. **无头交互行为原语**（纯状态机、指针/键盘/IME 路由、焦点管理、虚拟化滚动、选区/浮层定位、无障碍语义槽位），以及极简内置基础控件（仅用于核心自测与零依赖最小示例）；
    3. **设计系统无关的环境信号与主题扩展接缝**：系统明暗/高对比度/减弱动画/AccentColor、`InteractionState` 枚举、强类型主题槽位（基于 `Ui` Slot Table / 显式主题配置传递），绝不出现 Fluent 或 MD3 专有枚举/配色/控件样式；
    4. 原生平台薄壳与测试验证基础设施（`cuju-platform`/`cuju-abi`/`cuju-vulkan`/`cuju-wayland`/`cuju-services`/`cuju-testing`/`cuju-runner`）。
  - **独立设计系统库（`../cuju-fluent`、`../cuju-md3` 等）拥有**：
    1. 独立包与目录（`clever.toml` 仅单向依赖 `cuju = { path = "../cuju" }`，或发布后通过 `clever pkg` 与基于公开路径的 `clever.lock` 引入，零反向依赖，添加新设计系统无需修改 `cuju` 任何一行代码；对外通过 `internal` + `public import` 收口稳定 API）；
    2. 该设计系统专属的令牌体系（如 Fluent 2 的 Fill/Stroke/Elevation/Mica/Acrylic 阶梯，或未来 MD3 的 HCT Tonal ColorScheme / State Layer 透明度叠加 / Elevation Tonal Tint / Pill 形状 / Ripple 动效）；
    3. 视觉样式、图标集与全套风格化控件（统一采用固有 `impl Ui { ... }` 块 + Receiver Lambda `once (&mut Ui).() -> Unit` + `Style(...)`/Props 默认值记录 + 模板尾随回调，内部组合 `cuju.core` 无头行为原语 + 双呈现绘制 API + A11y 语义输出）；
    4. 该设计系统自己的 Gallery、主题/像素黄金回归测试与 `stepFast == stepNaive` 差分等价测试。

### ADR-012：面向应用开发者的 `cuju` CLI 定位、边界与 Rust 技术选型
- **背景**：Cuju 的原生壳基于 Rust workspace，并涉及 `clever c`/`clever rust`/`clever wasm` 编译、C/LTO 静态链接与热重载 `.so` 生成。若要求应用开发者直接维护 `Cargo.toml` 或手工拼装工具链命令，会严重破坏纯 Clever 开发体验。
- **定位与边界**：
  - 最终应用开发者**只需维护纯 Clever 项目**（`clever.toml` + `.clvr` 资源），完全屏蔽底层 `Cargo.toml`、`clever c`/`clever rust` 与各平台原生壳编译链接细节；
  - `cuju` CLI 统一覆盖四大能力：
    1. **脚手架与入口识别**（`cuju new` + 自动识别 `clever.toml` 中的应用入口与依赖包）；
    2. **`cuju dev`**：本地原生窗口 / Web 开发服务器启动、`.clvr` 变更监听与保活热重载（含 `CUJU_DISABLE_MEMO`/`CUJU_DISABLE_PATCH` 排障透传）；
    3. **`cuju test`**：统一驱动 `clever check`/`fmt`/`test`/`prove`、`stepFast == stepNaive` 差分等价测试、`PaintSinkRecorder` 检查以及 `SoftwareRenderer`/`llvmpipe` Vulkan 无头像素回归；
    4. **`cuju build`**：按目标平台编译组装桌面单文件可执行程序（Linux/macOS/Windows）、移动端安装包（Android/iOS）与 Web 原生 DOM 产物。
- **技术选型（Rust）**：
  - 明确使用 **Rust** 实现（基于现有 `native/` Cargo workspace 与 `cuju-runner` 演进复用，而非用 Clever 编写）；
  - 原因：（1）Clever 的受限 `Io` 能力模型不包含任意子进程执行与自由文件系统监听，不适合作为构建编排器；（2）Rust 可零重复直接复用 `cuju-runner` / `cuju-abi` / `cuju-testing` 与各平台原生壳代码，并编译为单个零外部运行时依赖的 `cuju` 可执行文件分发。

### ADR-013：面向应用开发者的平台能力分级决策与内核精简边界
- **背景**：在底层引擎、原生壳与 `cuju` CLI 就绪后，应用开发者仍需要高层应用入口、异步副作用、资源、路由、持久化、国际化、错误体验与 UI 测试能力；但若无节制向核心薄壳堆叠重型 OS 特性，会违背「极薄原生壳」原则。
- **分级决策**：
  - **全部纳入 Phase 5 核心平台层（含 Phase 4 Web 接缝）**：
    1. 高层 `App`（`init`/`update`/`view`）与 CLI 自动 ABI 胶水（消除手写 `FrameHeader`/`cuju_step`）；
    2. `cuju.toml` 应用元数据清单（与语言包清单 `clever.toml` 解耦，驱动 `.desktop`/`Info.plist`/Windows manifest/`index.html` 生成）；
    3. 开发期可视化 Error Overlay（复用 `--trap=return` + `clv_reset()` + 热重载）与性能 HUD（展示帧耗时、`useMemo`/`usePatch` 命中率、脏区比）；
    4. 统一 `Effect`/`Command` 异步通道（保持 `cuju_step` 纯同步确定性，无头模式支持确定性 Mock）；
    5. `assets/` 与自定义字体管线（开发热读、桌面单文件静态内嵌、Web 带 hash 打包 + 异步 LRU 缓存）；
    6. 轻量纯 Clever `Router` + Web History / 移动端返回手势桥接；
    7. 轻量 KV `Storage / Preferences`（XDG/AppData、`localStorage`/`IndexedDB`）；
    8. 多窗口/模态子窗、跨平台快捷键（`Primary` 自动映射 `Cmd`/`Ctrl`）、`openUrl`、拖放；
    9. `Locale` 信号 + 轻量翻译表 + 基于 `unicode.clvr` 的 `start`/`end` 逻辑 RTL 镜像；
    10. 面向应用作者的声明式 UI 测试 DSL（基于 `testId`/语义树与 `cuju-testing`，接入 `cuju test`）；
    11. 受控 `CustomCanvas` 与 `ExternalTexture` 渲染逃生舱（图表/白板/视频）。
  - **延后为远期可选扩展（不内置进核心薄壳）**：
    - 系统 Keyring 与关系型数据库驱动（独立生态包）；
    - 原生全局菜单栏、系统托盘（可选 Desktop Extras；OS 桌面通知已在 Linux 上实现；后续菜单与托盘的 Clever 侧模型已加入 `src/app/desktop/`）；
    - 嵌入任意原生 OS 子视图 / `<iframe>`（破坏统一裁剪/圆角/层合成，仅按需作为平台专用扩展）。

### ADR-014：国际化（i18n）与 RTL 三层解耦架构（`clever-i18n` / `cuju.core` / `cuju-i18n`）
- **背景**：`.ftl`（Mozilla Fluent）解析、强类型代码生成、BCP-47 Fallback 链与 CLDR 复数规则属于与 GUI 无关的通用 CleverLang 生态能力；而 CleverLang 强调静态强类型、零反射与极小产物（含 Wasm），不应在运行时解析模板或把全量 CLDR 数据库编入 `cuju.core`。
- **决策（严格三层解耦）**：
  1. **`clever-i18n`（独立生态库，同级仓库 `clever-i18n`，Clever 包名 `clever.i18n`）**：与 Cuju 零关系，承担全部通用 i18n 能力——`.ftl` 解析与强类型零反射 Clever 代码生成（独立 CLI `clever-i18n`，分阶段覆盖 L1 核心子集 → L2 语法全集 + `fluent-fixtures` 回归）、BCP-47 `Locale` 与 Fallback 链（如 `zh-HK -> zh-TW -> zh-CN -> en-US`）、CLDR 复数规则，以及轻重分离的 `trait L10nFormatter` 格式化接缝。**`cuju.core` 与 `cuju` CLI 不重复实现 `.ftl` 解析、代码生成或 CLDR 复数规则**（`cuju` CLI 仅按 `cuju.toml` 在构建前触发 `clever-i18n`）。
  2. **`cuju.core`（最小 GUI i18n / RTL 地基，零依赖 `clever-i18n`）**：
     - 环境信号与失效联动：薄壳注入系统 BCP-47 `Locale` 字符串与 `LayoutDirection`（`Ltr`/`Rtl`）并支持应用内覆盖，`Ui` 维护 `localeVersion: U32`（与 `themeVersion`/`scaleVersion` 同构）驱动 `useMemo` 精准失效与重排；
     - 布局与呈现：布局层提供逻辑边距/对齐（`start`/`end`），在 `Rtl` 下自动镜像 `Row`/`Wrap`/`Grid`/滑块等控件并提供局部 `forceLtr` 逃生口，联动 `unicode.clvr`（UAX #9 Bidi）；将 BCP-47 `Locale` 透传至文本塑形层（保障 `zh-CN`/`zh-TW`/`ja` 等 CJK 统一汉字变体选字）与 Web DOM `lang`/`dir` 属性。
  3. **`cuju-i18n`（薄接入包，Clever 包名 `cuju.i18n`，单向依赖 `cuju.core` + `clever.i18n`）**：
     - 仅在推进至 i18n 阶段时落地，保持 `cuju.core` 零反向依赖；
     - 职责严格限定为两项：（a）将 `clever.i18n` 的 `Locale` / 生成消息束接入 `Ui`（联动 `localeVersion` 失效与便捷读取/切换 API）；（b）将 Cuju 薄原生壳提供的日期/时间/数字/货币格式化能力（Web `Intl.*`、macOS/Windows/移动系统原生 API、Linux 裁剪 `icu4x`）适配为 `clever.i18n` 的 `trait L10nFormatter` 实现，控制单文件与 Wasm 体积。
     - **免全局安装的依赖自动发现（`cuju` CLI 外部子进程调用，保持两仓解耦）**：当项目 `cuju.toml` 启用 `[i18n]` 时，`cuju dev/test/build` 不要求用户全局安装 `clever-i18n`，而是按优先级自动解析生成器：（1）`cuju.toml` `[i18n].generator` 或 `CUJU_I18N_BIN`；（2）沿项目 `clever.toml` / `clever.lock` 依赖链定位 `cuju.i18n` → `clever.i18n` 包目录，直接取其随包二进制（`bin/clever-i18n` 或 `target/{release,debug}/clever-i18n`），若为源码依赖则自动按需构建并缓存至 `${XDG_CACHE_HOME:-$HOME/.cache}/cuju/tools/` 复用；（3）最后才回退系统 `PATH` 中的 `clever-i18n`。
