# Cuju Phase 0–1 详细拆解与实施计划（PLAN-PHASE0-1）

> **历史计划（已执行完毕）。** 本文是 2026-12-06 Phase 0–1 开工前的拆解计划，保留作设计意图与参考来源的记录。它已按 [STATUS.md](STATUS.md) §1 执行完毕（Phase 0–1 收官提交 `e547cf1`），以下内容不再是待办事项：
>
> - 实际执行时 DAG 被细化为 **6-Wave / 12-Task**：`T04` 拆为 `T04a`（保留式渲染与语义引擎）与 `T04b`（UI DSL 与控件），`T09` 拆为 `T09a`（`cuju-runner`）与 `T09b`（Gallery 与 E2E）。
> - 文中的「独占修改路径」是 `T10`（`6bf0449`）迁移到 Clever `src/` 目录模块布局之前的旧路径；`core/clever.toml` 指向 `../../cleverlang/lib/std` 的做法已被根目录 `clever-toolchain` + `clever.toml`（工具链内置 `std`）取代；`tools/verify_all.sh` 已在 `122ff40` 删除。
> - 参考资料中的 `Fuju/...`、`Tryanks.Fuju.NativeWeb/...` 是 Fuju 相关仓库内的相对路径（设计参考来源），`cleverlang/...` 是 CleverLang 编译器仓库内的相对路径。
>
> 旧路径与当前位置对照：
>
> | 计划中的路径 | 当前位置 |
> |---|---|
> | `core/math.clvr` | `src/core/foundation/`（`math.clvr`、`geometry.clvr`、`rect.clvr`、`color.clvr`、`motion.clvr`） |
> | `core/layout.clvr` | `src/core/layout/` |
> | `core/theme.clvr` | `src/basic/theme.clvr`（参考主题）与 `src/headless/design_system/`（设计系统底座） |
> | `core/text_edit.clvr` | `src/core/text/edit/` |
> | `core/protocol.clvr` | `src/core/protocol/`（数值以 `protocol/schema.toml` 为准） |
> | `core/arena.clvr`、`core/memo.clvr`、`core/a11y.clvr` | `src/core/tree/{arena,memo,a11y}/`（帧内 memo 逻辑另见 `src/core/ui/memo*.clvr`） |
> | `core/scene.clvr`、`core/paint_sink.clvr` | `src/core/render/scene/`、`src/core/render/paint_sink/` |
> | `core/damage.clvr`、`core/path.clvr`、`core/atlas.clvr` | `src/core/render/{damage,path,atlas}/` |
> | `core/unicode.clvr` | `src/core/text/unicode/` |
> | `core/ui.clvr` | `src/core/ui/` |
> | `core/controls.clvr` | `src/basic/`（一个控件一个文件） |
> | `examples/gallery/main.clvr` | `examples/gallery/src/main.clvr`（自测入口 `src/gallery_smoke.clvr`） |
> | `tools/verify_all.sh` | 已删除（`122ff40`）；验证命令见 `.agents/docs/release-verification.md` |

本计划将 **Phase 0（地基与双呈现接缝）** 与 **Phase 1（Linux Wayland + 原生 Vulkan，零 `winit`/零 `wgpu`/零 X11）** 拆解为 **10 个高内聚、文件所有权严格隔离的任务包（`T00`–`T09`）**，以便按 Wave 并行开发并由独立审查验收。

---

## 1. 并行调度 DAG

```text
                       [Wave 0]
                     T00 工程骨架
             ┌───────────┼───────────┐
             ▼           ▼           ▼
         [Wave 1 并行]
      T01 Clever基础   T02 ABI/平台   T03 原生Vulkan
             └─────┬─────┴─────┬─────┘
                   ▼           ▼
               [Wave 2 并行]
         T04 Clever UI核心   T05 原生Wayland   T06 Linux原生服务
                   └─────┬─────┴─────┬─────────┘
                         ▼           ▼
                     [Wave 3 并行]
             T07 无头测试与软件光栅    T08 高级排版/矢量/脏区
                         └─────┬─────┘
                               ▼
                           [Wave 4]
                T09 Runner + 完整Gallery + E2E验收
```

**并行铁律**：
- 同一 Wave 内任意两个任务不允许修改同一个文件。
- 只有当前 Wave 全部任务经独立审查判定 `APPROVED` 且集成编译通过后，才可启动下一 Wave。

---

## 2. 任务包详细规格

### `T00`：工程骨架与工具链烟雾验证（Wave 0）
- **前置依赖**：无
- **独占修改路径**：
  - `README.md`
  - `.gitignore`
  - `core/clever.toml`
  - `native/Cargo.toml`
  - `native/cuju-platform/Cargo.toml` & `src/lib.rs`
  - `native/cuju-abi/Cargo.toml` & `build.rs` & `src/lib.rs`
  - `native/cuju-vulkan/Cargo.toml` & `build.rs` & `src/lib.rs`
  - `native/cuju-wayland/Cargo.toml` & `build.rs` & `src/lib.rs`
  - `native/cuju-services/Cargo.toml` & `src/lib.rs`
  - `native/cuju-testing/Cargo.toml` & `src/lib.rs`
  - `native/cuju-runner/Cargo.toml` & `src/main.rs`
  - `examples/gallery/clever.toml` & `main.clvr`（最小占位导出）
  - `shaders/wgsl/cuju.wgsl`（最小占位着色器）
- **参考资料**：
  - Clever 包清单格式：`cleverlang/Clever/Pkg/Manifest.lean`
- **具体交付要求**：
  1. 搭建完整 Cargo Workspace（6 个 crate）与 Clever 包清单（`core/clever.toml` 正确指向 `../../cleverlang/lib/std`）。
  2. 在 `cuju-abi/build.rs` 验证调用 `clever c --trap=return` 与 `clever rust --trap=return` 编出并链接最小 Clever 函数。
  3. 在 `cuju-vulkan/build.rs` 验证引入 `naga` 作为 `[build-dependencies]`，构建期将测试 WGSL 编译为 SPIR-V（确保 `naga` 不进入运行时 `[dependencies]`）。
  4. 在 `cuju-wayland/build.rs` 验证通过 `wayland-scanner` 生成至少 `xdg-shell` 协议 C/Rust 绑定代码，禁止引入 `winit`/`wgpu`/`x11` 相关任何 crate。
- **验收标准**：
  - `clever check examples/gallery/main.clvr` 退出 0
  - `cargo check --workspace` 退出 0
  - `cargo tree --workspace` 输出中严禁出现 `winit`、`wgpu`、`x11`、`xcb`

---

### `T01`：Clever 纯算法基座与形式化证明（Wave 1）
- **前置依赖**：`T00`
- **独占修改路径**：
  - `core/math.clvr`
  - `core/layout.clvr`
  - `core/theme.clvr`
  - `core/text_edit.clvr`
- **参考资料**：
  - Fuju 布局与像素对齐：`Fuju/src/Fuju/Layout/Constraints.cs`、`PixelGrid.cs`、`GridLayout.cs`、`WrapLayout.cs`
  - Fuju 缓动与色彩：`Fuju/src/Fuju/Animation/Easing.cs`、`Fuju/src/Fuju/Color.cs`
  - Fuju 主题令牌：`Fuju/src/Fuju.Fluent/`
- **具体交付要求**：
  1. `math.clvr`：定点数/位转换辅助（`f32ToBits`/`bitsToF32`/`i32ToBits`/`bitsToI32`）、`Rect`/`Size`/`Point`/`Edges`/`CornerRadii`、精确器件像素对齐（`roundToDevicePixel`、`snapRect`）、常用缓动函数（Linear/CubicBezier/Spring）。
  2. `layout.clvr`：`Constraints(minW, maxW, minH, maxH)`、安全裁剪 `clampI32`/`clampU32`、`hstack`/`vstack`/`inset`/`intersect`、对齐与弹性分配（Flex 比例、Wrap、Grid 轨道求解）、滑块归一化比例计算。
  3. `theme.clvr`：`Rgba8` 打包/解包与 premultiply 混色、`ThemePalette`（Light / Dark / HighContrast 三套完整控件令牌）。
  4. `text_edit.clvr`：UTF-8 多字节字符边界判定、按字形/码点前移/后移/退格/范围替换、`ByteSlice` 写入与无堆分配整数/字符串格式化辅助。
  5. 编写高价值 `law`（如 `clamp_bounds`、`packRgba_roundtrip`、`rectIntersect_comm`、`textBackspace_validUtf8`），全部通过 `clever prove` 验证。
- **验收标准**：
  - `clever check` 与 `clever fmt --check` 对 4 个文件全通过
  - `clever test` 各文件 `--n 500` 全通过
  - `clever prove` 全部关键定理均为 `proven`（无 `sorry`）
- **注意事项**：严格遵守 Clever 语法（`0u64 until n`，无 `continue`，`data` 更新用 `.copy(...)`，不写 `==` 浮点比较在 `bv` 定理里）。

---

### `T02`：跨界 ABI 协议、OS 无关平台契约与热重载层（Wave 1）
- **前置依赖**：`T00`
- **独占修改路径**：
  - `core/protocol.clvr`
  - `native/cuju-platform/**`
  - `native/cuju-abi/**`
- **参考资料**：
  - Fuju 平台与绘制接口：`Fuju/src/Fuju/Platform/IPlatform.cs`、`Popups.cs`、`Materials.cs`、`NativeTextFields.cs`、`Fuju/src/Fuju/Graphics/IPaintSink.cs`、`IRenderer.cs`、`Primitives.cs`
  - NativeWeb 帧协议：`Tryanks.Fuju.NativeWeb/src/Tryanks.Fuju.NativeWeb/Presentation/FrameOp.cs`
  - Clever Rust 互操作：`cleverlang/tests/interop/run.sh`
- **具体交付要求**：
  1. `core/protocol.clvr`：定义全部零填充跨界纯记录（`FrameHeader`、`ClipCmd`、`QuadCmd`、`ShadowCmd`、`UnderlineCmd`、`MonoSpriteCmd`、`PolySpriteCmd`、`LayerCmd`、`PathFillCmd`）与事件/命令字节读写编码器（小端序列化 InputEvent、PlatformCmd、PaintSink FrameOp 1..21、A11yDiff）。
  2. `cuju-platform`：定义纯 Rust Trait：`Platform`、`PlatformWindow`、`PlatformPopup`、`WindowEvents`、`Renderer`、`PaintSink`、`NativeTextField`、`TextSystem`、`ImageDecoder`、`Clipboard`、`AccessibilityBridge`，以及与 Clever 布局完全一致的强类型事件/图元/请求结构体。
  3. `cuju-abi`：
     - 封装 `CleverApp`：支持**静态链接后端**与**动态 `.so` 热重载后端**（`libloading`，带 `cuju_save_state` / `cuju_load_state` 生命周期）；
     - 内置可复用双缓冲（零稳态每帧分配）；
     - 强制在非零状态码后调 `clv_reset()` 并转为安全 Rust `Err(TrapError)`；
     - 在单元测试中用 `compile-time const` 断言验证每个 GPU 图元大小（`Quad=96B`, `MonoSprite=64B`, `ClipRect=48B`, `Shadow=112B`, `Underline=64B`, `PolySprite=96B`, `LayerComposite=80B`, `PathFill=64B`）。
- **验收标准**：
  - `clever check core/protocol.clvr` 与 `clever test core/protocol.clvr` 通过
  - `cargo test -p cuju-platform -p cuju-abi` 全通过（包含 Trap 恢复测试与协议编解码往返单测）
- **注意事项**：严禁跨 FFI 导出 `F32` 字段或 `Slice<Record>` 内的 `Bool`/`I32`/`F32`/`U128`。

---

### `T03`：原生 Vulkan 渲染器与 WGSL 着色器管线（Wave 1）
- **前置依赖**：`T00`
- **独占修改路径**：
  - `shaders/wgsl/**`
  - `native/cuju-vulkan/**`
- **参考资料**：
  - Fuju WGSL 着色器与移植物说明：`Fuju/shaders/wgsl/Fuju.wgsl`、`Fuju.storage.wgsl`、`README.md`、`Fuju/shaders/metal/PORTING.md`
  - Fuju 架构图形篇：`Fuju/docs/architecture/graphics.md`
- **具体交付要求**：
  1. 完成 `shaders/wgsl/cuju.wgsl` 与 `storage.wgsl`：覆盖 `Quad`（圆角/四边独立边框/抗锯齿）、`Shadow`（解析高斯）、`Underline`（直/波浪）、`MonoSprite`（R8 掩码与双线性亚像素采样）、`PolySprite`（预乘图元/圆角/最近邻模式）、`LayerComposite` + `blur_fragment` + `downsample_fragment`、4x MSAA 路径模板填充/覆盖着色器。
  2. `cuju-vulkan/build.rs`：构建期调用 `naga` 将 WGSL 编译为 SPIR-V 二进制（若未通过 WGSL 校验直接在构建期报错，并自动对关键 Uniform/Storage struct 偏移做编译期断言）。
  3. `cuju-vulkan` 运行时实现 `cuju_platform::Renderer` Trait：
     - 使用 `ash` 动态加载 `libvulkan.so.1`；
     - 支持 `VK_KHR_wayland_surface` 窗口呈现（`wl_display` + `wl_surface`）与 `VK_EXT_headless_surface`/离屏 `VkImage` 回读（`render_to_pixels`）；
     - 实现纹理创建/更新/销毁（`Alpha8` 与 `Rgba8Premultiplied`、Mipmap 降采样 Pass）及管线资源池化；
     - 实现**多缓冲帧号追踪的真·脏矩形局部重绘**：追踪每个 swapchain image index 最近呈现的帧号，设置 `vkCmdSetScissor` 只清除和重画本帧相对该图像的历史脏矩形并集（首帧/Resize/大面积变化回退全屏）；若支持 `VK_KHR_incremental_present` 则附带提交损坏区域；
     - 稳态渲染循环零每帧堆/显存重分配。
- **验收标准**：
  - `cargo test -p cuju-vulkan` 在本机 `llvmpipe` Vulkan 驱动下全数通过：
    - 离屏渲染 `Quad`、`Shadow`、`Underline`、`MonoSprite`、`PolySprite`、`PathFill` 与圆角 `ClipRect` 的回读像素校验；
    - 脏矩形局部重绘结果与全帧重绘像素逐字节完全一致的自动化断言测试；
  - `cargo tree -p cuju-vulkan` 不得包含 `wgpu`、`winit`、或运行时 `naga`。

---

### `T04`：Clever UI 核心引擎、保留式渲染编排与控件库（Wave 2）
- **前置依赖**：`T01`, `T02`
- **独占修改路径**：
  - `core/arena.clvr`
  - `core/memo.clvr`
  - `core/scene.clvr`
  - `core/paint_sink.clvr`
  - `core/ui.clvr`
  - `core/controls.clvr`
  - `core/a11y.clvr`
- **参考资料**：
  - Fuju UI 模型与场景：`Fuju/src/Fuju/Graphics/Scene.cs`、`BoundsTree.cs`、`PaintContext.cs`、`Fuju/src/Fuju/Nodes/Node.cs`、`Component.cs`、`Fuju/src/Fuju/Controls/`、`Fuju/src/Fuju/Accessibility/`
- **具体交付要求**：
  1. `arena.clvr` + `memo.clvr`：扁平节点 Arena、稳定 `WidgetId` 栈、跨帧控件状态表、`ui.memo` 跳过机制与节点保留记录（记录每个节点对应的输出范围）。
  2. `scene.clvr`：构建、R-Tree/BoundsTree 重叠判序（遵循 Shadow → Quad → Underline → MonoSprite → PolySprite → Layer → Path 秩规则）、裁剪剔除、稳定归并排序、合批输出至跨界缓冲区、基于范围的局部 Patch 尝试。
  3. `paint_sink.clvr`：按节点递归输出 `BeginNode`/`RetainNode`/`EndNode`/`DropNode` 及语义绘制/原生文本框放置指令（为 Phase 4 Web DOM 留出完整通路，也可直接在调试检查器中使用）。
  4. `ui.clvr`：提供 Kotlin 风格尾随 Lambda 模板 DSL（`column`/`row`/`stack`/`scrollView`/`popup`/`memo`/`withTheme`）、统一事件命中测试与指针捕获、焦点环与 Tab 导航、文本输入代理。
  5. `controls.clvr`：实现基础及高频组件——`Label`、`Button`、`ToggleSwitch`、`CheckBox`、`Slider`、`ProgressBar`、`TextField`（支持单行/多行/密码/选区/剪贴板/IME preedit）、`ScrollView`（带自动隐藏滚动条）、`VirtualList`、`Menu`/`Flyout`（通过 `Popup` 锚点定位请求）、`Image`/`SvgView`/`Icon`。
  6. `a11y.clvr`：同步构建语义节点树（Role、Label、Value、Flags、Bounds、Actions），增量输出 Diff 字节流并处理无障碍动作回传（点击/聚焦/设值）。
- **验收标准**：
  - 所有 `.clvr` 文件通过 `clever check` 与 `clever fmt --check`；
  - 编写完整 Clever 单元测试并通过 `clever run`：验证 Memo 命中跳过、Scene 排序一致性、事件点击与键盘 Tab 焦点切换、PaintSink 保留流与 GPU Scene 双模式输出正确性。

---

### `T05`：纯原生 Wayland 客户端（Wave 2，零 `winit`、零 X11）
- **前置依赖**：`T02`
- **独占修改路径**：
  - `native/cuju-wayland/**`
- **参考资料**：
  - Fuju Wayland 完整实现：`Fuju/src/Fuju.Linux/Wayland/`（特别是 `WaylandDisplay.cs`、`WaylandWindow.cs`、`WaylandWindow.Popup.cs`、`WaylandWindow.Features.cs`、`WaylandWindow.Material.cs`、`WaylandSeat.cs`、`WaylandSeat.Keyboard.cs`、`WaylandTextInput.cs`、`WaylandClipboard.cs`、`WaylandCursor.cs`、`ClientDecorations.cs`）、`Fuju/src/Fuju.Linux/Xkb/`
- **具体交付要求**：
  1. 直调 `libwayland-client` + `wayland-scanner` 生成的协议绑定，实现 `WaylandDisplay`（注册表绑定、多读者 `wl_display_prepare_read` + `poll` 事件循环、`eventfd` 跨线程 `Platform::post` 唤醒）。
  2. 实现 `WaylandWindow` (`xdg_toplevel`)：
     - 首帧 configure 握手、尺寸与最小/最大限制、最大化/全屏/标题/AppId；
     - `wp_fractional_scale_v1` + `wp_viewporter` 真分数缩放与 `preferred_buffer_scale` 回退；
     - `wl_surface.frame` 节拍回调 + `timerfd` 实现 `request_frame_after(delay)`（空闲窗口零 CPU 唤醒）；
     - `zxdg_decoration_manager_v1` 服务端装饰协商 + CSD 回退 + `HitTestFrame` 自定义标题栏拖拽/拉伸。
  3. 实现 `WaylandPopup` (`xdg_popup` + `xdg_positioner`)：锚点矩形、翻转/滑动/缩放避让、不抢主窗口键盘焦点、外部点击轻退与关联销毁。
  4. 实现 `WaylandSeat` + `xkbcommon`：鼠标/触摸/滚轮/点击计数、键盘按键重复与修饰键、UTF-8 文本映射、`wp_cursor_shape_manager_v1` 光标切换（带主题回退）。
  5. 实现 `zwp_text_input_manager_v3`（IME 开关、预编辑串、光标准确区域、弹窗坐标转换至父表面）+ `wl_data_device_manager`（文本复制粘贴与拖拽基础）。
  6. 若合成器支持 `ext_background_effect_v1`，支持窗口/弹窗背景模糊区域提交。
- **验收标准**：
  - `cargo clippy -p cuju-wayland -- -D warnings` 零警告；
  - `cargo tree -p cuju-wayland` 绝对无 `winit`、`wgpu`、`x11`、`xcb`；
  - 集成/单元测试覆盖：`wl_display` 连接与全局对象检查（在 `WAYLAND_DISPLAY=wayland-0` 可运行环境下）、`xdg_positioner` 映射逻辑、`xkbcommon` 键值转换、`poll`+`timerfd` 低功耗延迟精度测试。

---

### `T06`：Linux 原生系统服务层（Wave 2）
- **前置依赖**：`T02`
- **独占修改路径**：
  - `native/cuju-services/**`
- **参考资料**：
  - Fuju Linux 排版、解码、Portal 与 AccessKit：`Fuju/src/Shared/Typography/`、`Fuju/src/Fuju.Linux/Portal/`、`Fuju/src/Fuju.Linux/DBus/`、`Fuju/src/Fuju/Accessibility/AccessKit/`、`Fuju/native/fuju-native/src/image.rs`
- **具体交付要求**：
  1. **字体与排版服务**：使用 `fontconfig` 解析系统字体族回退链，使用 `harfrust` 完成 UTF-8 塑形，使用 `skrifa` 光栅化单色（R8）字形与彩色字形（COLR/CBDT/sbix），并内置 LRU/货架缓存对齐（支持返回字形位图与度量包给 Clever/Vulkan）。
  2. **SVG 与图片解码**：集成 `resvg`（SVG/SVGZ 任意尺寸栅格化）+ `png`/`zune-jpeg`/`image-webp`/`gif` 统一输出预乘 RGBA8。
  3. **桌面集成（D-Bus）**：使用 `zbus`（或纯 D-Bus 线协议）接入 `org.freedesktop.portal.Settings`（实时监听深浅色、强调色、高对比度、减弱动画）与 `FileChooser` 异步文件对话框（经 `Platform::post` 回调主线程）。
  4. **无障碍（AT-SPI）**：接入 `accesskit_unix`，把 Clever 输出的 `A11yDiff` 转换为 AccessKit `TreeUpdate` 并转发屏幕阅读器语义动作回输入通道。
- **验收标准**：
  - `cargo test -p cuju-services` 全通过：覆盖中文/英文/Emoji 塑形与光栅非空校验、SVG 渲染像素校验、JPEG/WebP/PNG/GIF 正常与畸形输入保护校验、AccessKit 节点树构建校验。

---

### `T07`：无头测试平台、CPU 软件光栅器与一致性验证套件（Wave 3）
- **前置依赖**：`T02`, `T03`, `T04`
- **独占修改路径**：
  - `native/cuju-testing/**`
- **参考资料**：
  - Fuju 测试架构：`Fuju/src/Fuju.Testing/Rendering/SoftwareRenderer.cs`、`Shading.cs`、`TestPlatform.cs`、`TestWindow.cs`、`UITest.cs`、`Imaging/ImageComparison.cs`
- **具体交付要求**：
  1. `HeadlessPlatform`：确定性手动时钟（`ManualClock`）、内存剪贴板、模拟输入注入（点击、拖拽、键盘、IME Preedit、Resize、外观变更）、确定性等宽测试字体系统与 `TestNativeTextField`。
  2. `SoftwareRenderer`：按 `shaders/wgsl/cuju.wgsl` 逐行实现等价的 CPU 浮点光栅化器（覆盖 `Quad`、`Shadow`、`Underline`、`MonoSprite`、`PolySprite`、圆角 `ClipRect`、4x 采样 `PathFill`、`LayerComposite` 模糊），与 GPU 一致执行 gamma 空间预乘混合并导出 PNG/PPM。
  3. `PaintSinkRecorder`：同步实现一个录制型 `PaintSink` 断言器，验证同一套 Clever UI 在 `PaintSink` 模式下产生的节点边界、保留指令、RetainNode 复用次数及原生文本框状态同步正确。
  4. **跨后端一致性测试**：构建包含全部图元、嵌套圆角裁切、阴影、图标、文字的基准 Scene，同时送入 `SoftwareRenderer` 与 `cuju-vulkan`（`llvmpipe`），逐像素断言最大单通道误差 $\le 1$；同时验证 `ui.memo` 保留帧输出与强制全帧重绘逐像素等价。
- **验收标准**：
  - `cargo test -p cuju-testing` 全通过；
  - 含基准场景的软件光栅 vs Vulkan `llvmpipe` 像素对比测试稳定通过且可生成差异图诊断报告。

---

### `T08`：Clever 高级排版算法、矢量三角化与图集/脏区纯逻辑迁移（Wave 3）
- **前置依赖**：`T01`, `T04`
- **独占修改路径**：
  - `core/unicode.clvr`
  - `core/damage.clvr`
  - `core/path.clvr`
  - `core/atlas.clvr`
- **参考资料**：
  - Fuju Unicode 算法：`Fuju/src/Fuju/Typography/Unicode/`（`BidiResolver.cs`、`LineBreaker.cs`、`GraphemeClusters.cs`、`ScriptItemizer.cs`、`PackedData.cs`）
  - Fuju 矢量与脏区：`Fuju/src/Fuju/Graphics/PathData.cs`、`PathTriangulator.cs`、`PathStroker.cs`、`DamageTracker.cs`、`AtlasAllocator.cs`
- **具体交付要求**：
  1. `unicode.clvr`：Grapheme Cluster 边界划分（文本编辑光标不分裂组合字符/Emoji）、UAX #14 软换行断点查找、基础 UAX #9 Bidi 方向解析、RTL 镜像布局计算。
  2. `path.clvr`：SVG Path `d="..."` 字符串手写解析器（支持 M/L/Q/C/A/Z 相对与绝对命令）、二次/三次贝塞尔 1/16 像素自适应展平、轮廓三角扇生成及描边扩边多边形化。
  3. `damage.clvr`：64×64 设备像素分块哈希、连续 8 帧损坏历史窗口、模糊扩散半径膨胀、合并成不超过 16 个互不相交矩形的合并器。
  4. `atlas.clvr`：1024×1024 货架分配器（1px 间距）、120 帧未引用安全淘汰策略（受当前帧与前一帧保留范围保护，防纹理踩踏）。
  5. 为 `atlas.clvr` 不越界/不重叠分配、`damage.clvr` 合并包围盒包含原块、`unicode.clvr` 光标单调性编写 `law` 并跑通 `clever test` 与 `clever prove`。
- **验收标准**：
  - 4 个文件全部通过 `clever check`、`clever fmt --check`、`clever test --n 500` 及核心 `clever prove`；
  - 将 `path.clvr` 解析三角化与 `damage.clvr` 接入 `core/scene.clvr`（通过暴露纯接口被 `T09` 联调）。

---

### `T09`：AppHost、完整交互式 Gallery、热重载与端到端验收（Wave 4）
- **前置依赖**：`T03`, `T04`, `T05`, `T06`, `T07`, `T08`
- **独占修改路径**：
  - `native/cuju-runner/**`
  - `examples/gallery/**`
  - `tools/**`（构建与一键验收脚本）
- **参考资料**：
  - Fuju Gallery：`Fuju/samples/Gallery/`
- **具体交付要求**：
  1. `cuju-runner` (`AppHost`)：打通 `Platform` + `Window` + `Popup` + `VulkanRenderer` + `Services` + `CleverApp` 完整帧管线：
     - `RequestFrame` 与 `RequestFrameAfter(delay)` 协同节拍；
     - 同步处理 `TextShaper` 缓存缺失回源；
     - 异步执行图片/SVG 解码与文件选择器，完成后通过 `Platform::post` 回到主循环；
     - 支持 `--headless --dump-ppm <path>`、`--hot-reload`（监听 `.clvr` 变化实时编译 `.so` 并保留状态切换）、`CUJU_AUTO_QUIT_MS` 烟雾参数、以及 `--test-paint-sink` 验证双重输出流一致性。
  2. `examples/gallery/main.clvr`：实现展示完整框架能力的 Gallery 页面：
     - 计数器与 `ui.memo` 局部刷新计数器指示；
     - 主题切换（浅色/深色/高对比度，且支持响应系统 XDG Portal 变更）；
     - 控件面板：Button、ToggleSwitch、CheckBox、Slider、ProgressBar；
     - 文本编辑页：中文/英文/Emoji 输入、IME Preedit 下划线展示、选区与 Wayland 剪贴板复制粘贴；
     - 弹窗与自定义标题栏页：触发真实 `xdg_popup` 菜单/Tooltip、自定义标题栏拖拽与最大/最小/关闭按钮；
     - 矢量图形与图片页：SVG Path 矢量图标、圆角阴影卡片、解码图片/SVG 渲染；
     - 虚拟滚动长列表页 + 完整 AccessKit 无障碍树暴露。
  3. 编写全套 E2E 自动化集成测试与一键校验脚本 `tools/verify_all.sh`。
- **验收标准**：
  - 全工作区 `cargo test --workspace` 100% 通过（0 fail，0 跳过核心测试）；
  - `tools/verify_all.sh` 一键跑通所有 Clever `check`/`fmt`/`test`/`prove`、Rust `clippy`、软件光栅与 Vulkan `llvmpipe` 像素校验、无头 PPM 导出；
  - 真实 Wayland 窗口测试 `CUJU_AUTO_QUIT_MS=1000 cargo run -p cuju-runner` 退出码 `0`（成功建立 `wl_surface`/`xdg_toplevel` 并完成首帧 Vulkan Swapchain 呈现）；
  - 热重载烟雾测试证明修改 Gallery 代码重编 `.so` 后应用状态保留不丢失。
