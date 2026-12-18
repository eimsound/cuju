# Cuju 架构设计说明书（ARCHITECTURE）

本文档最初定义 Cuju 框架在 Phase 0 与 Phase 1 落地时的仓库布局、模块职责、CleverLang ↔ Rust 边界契约、Wayland/Vulkan 技术规格、Web 原生接缝设计与验证矩阵，此后随实现持续修订，保留作设计记录与依据。

> **阅读说明（2026-12-18）**：
> - 面向外部贡献者的当前概览是 [docs/architecture.md](../../docs/architecture.md)；两者冲突时以源码和该文为准。
> - §1 的目录结构与 §1.1 代码组织约定是现行约定。§2–§6 是 Phase 0–1 的设计规格，大部分仍然成立；已过时之处就地标注「历史」并给出现状。
> - 跨语言线格式、操作码与 GPU 图元布局的单一真源是 [`protocol/schema.toml`](../../protocol/schema.toml)，本文 §3 的表格只是说明，数值以 schema 和对应的一致性测试为准。
> - 文中的 Fuju 引用是设计参考来源，路径相对于 Fuju 仓库（`Fuju/Fuju` 或 `Tryanks.Fuju.NativeWeb`）根目录；CleverLang 编译器文件路径相对于 `cleverlang` 仓库根目录。

---

## 1. 仓库目录结构规划

遵循 **Clever `0.3.0+`（`clever-toolchain = 0.3.0`，含 `#32` 固有 `impl` 块与 `#33` Receiver Lambdas）标准目录模块布局与工具链约定**（根目录锁定 `clever-toolchain` 与 `clever.toml`，`std` 由工具链内置，**零硬编码 `../cleverlang/lib/std` 路径依赖**）：

```text
cuju/
├── .agents/
│   └── docs/                     # 历史规划、架构决策、Phase 0–1 拆解与进度台账
├── docs/                         # 面向贡献者与发布的文档（architecture.md、release-*.md 等）
├── clever-toolchain              # 锁定 Clever 工具链版本 ("0.3.0"，含 #32 固有 impl 与 #33 Receiver Lambdas)
├── clever.toml                   # 根包清单 ([package] name = "cuju"，无需声明内置 std 依赖)
├── protocol/
│   └── schema.toml               # 跨语言线格式、操作码、枚举与 GPU 图元布局的单一真源
├── src/                          # 纯 Clever 核心源码树 (package cuju，零 OS 依赖；子目录即模块)
│   ├── lib.clvr                  # 根门面：`public import self.{core,headless,app}.*`
│   ├── core/                     # `cuju.core`；core.clvr 为门面，只含 public import
│   │   ├── foundation/           # 标量/位转换、几何、Rect、颜色、缓动与弹簧、ID 哈希
│   │   ├── protocol/             # 跨界二进制协议：wire 读写、帧、输入、键码、scene、paint、platform、a11y
│   │   ├── layout/               # 约束、stack/flex、grid、absolute、relative、viewbox、image_fit
│   │   ├── render/               # scene/ damage/ path/ atlas/ paint_sink/ + text_run、target
│   │   ├── tree/                 # arena/（保留树、ID、slot table）memo/ a11y/
│   │   ├── text/                 # unicode/ edit/
│   │   ├── text_area/            # 多行文本区
│   │   ├── rich_text/            # 富文本
│   │   └── ui/                   # Ui 类型与 runtime、帧 begin/end、输入、绘制、memo；container/ scrollbar/ smoke/
│   ├── headless/                 # primitives/ collections/ design_system/
│   ├── app/                      # host、router、effect/ platform/ desktop/
│   └── basic/                    # 参考控件：一个控件一个文件（不在根门面内，`import cuju.basic.*`）
├── tests/                        # 独立入口 smoke；文件之间不能共享声明
├── cuju-i18n/                    # 国际化薄接入包 (package cuju.i18n，依赖同级 clever-i18n)
├── examples/
│   └── gallery/                  # 完整交互式 Gallery 应用与 ABI 导出入口
│       ├── clever.toml           # `[package] name = "cuju.gallery"`，`[deps] cuju = { path = "../.." }`（无硬编码 std）
│       ├── cuju.toml             # 应用元数据清单
│       └── src/
│           ├── gallery_smoke.clvr # `gallerySmoke` 自测入口；`main.clvr` 不引用它，避免自测代码进入应用产物
│           ├── main.clvr         # 默认二进制入口，导出 cuju_init / cuju_step / 热重载接口
│           ├── page_*.clvr       # 一页一文件
│           └── state_*.clvr      # 模型、线格式、持久化快照与热重载状态编解码
├── shaders/
│   └── wgsl/                     # 单一 WGSL 着色器源（设计参考 Fuju 仓库 shaders/wgsl/）
│       ├── cuju.wgsl             # Quad / Shadow / Underline / MonoSprite / PolySprite / Layer / Path
│       └── storage.wgsl          # Storage buffer 访问定义
├── native/                       # Rust 工作区（位于仓库根，不在 src/ 内；零 winit、零 wgpu、零 X11）
│   ├── Cargo.toml                # Workspace manifest（15 个成员；cuju-host-bridge 被 exclude）
│   ├── cuju-clever-build/        # 构建期编译各 crate 的 Clever 模块（仅 build-dependencies）
│   ├── cuju-platform/            # 100% OS 无关的宿主契约 Trait、线格式编解码与协议一致性测试
│   ├── cuju-abi/                 # Clever C11/Rust FFI 构建脚本、CleverApp 与 .so 热重载
│   ├── cuju-vulkan/              # 纯原生 Vulkan 渲染器 + 构建期 WGSL->SPIR-V + 离屏校验（Linux/Android）
│   ├── cuju-wayland/             # 纯原生 Wayland 客户端（无 winit，无 X11）
│   ├── cuju-services/            # Linux 文本 (HarfRust/Fontconfig)、解码 (resvg/image)、Portal、AT-SPI、Effect 执行
│   ├── cuju-windows/             # Win32 + D3D11 + DirectWrite/WIC + AccessKit UIA 平台壳
│   ├── cuju-macos/               # AppKit + Metal + Core Text/ImageIO + AccessKit 平台壳
│   ├── cuju-android/             # Activity/SurfaceView + Vulkan 平台壳
│   ├── cuju-ios/                 # UIKit/UIWindowScene + Metal 平台壳
│   ├── cuju-testing/             # HeadlessPlatform + CPU SoftwareRenderer + 像素测试、UI 测试 DSL、Inspector
│   ├── cuju-runner/              # 宿主循环 AppHost、CLI、热重载监听、PPM 导出与 E2E 测试
│   ├── cuju-host-abi/            # `#![no_std]` 共享宿主 C ABI 常量与符号名 (cuju_host_*)
│   ├── cuju-host-bridge/         # `#![no_std]` 静态桥接库 (`libcuju_host_bridge.a`，懒加载 `libcuju_host.so`；不在工作区内，自带 Cargo.lock；Linux 热重载与非 Linux 平台打包都用它)
│   ├── cuju-host/                # 纯 Clever 入口调用的宿主库（静态 `libcuju_host.a` + 动态 `libcuju_host.so`，cuju_host_* 导出）
│   └── cuju-cli/                 # 统一 `cuju` 命令行：codegen/ web_build/ manifest/ commands/
│                                 # （cuju-cli、cuju-platform、cuju-runner、cuju-services、cuju-testing、cuju-vulkan、cuju-wayland
│                                 #   这 7 个 crate 另有 `clever/src/`：用 Clever 写、构建期编入的纯逻辑）
└── web/                          # 零依赖 ESM Web 运行时：protocol/ dom_paint_sink/ web_platform/ wasm_host/ effects/
```

> 备注：上述包依赖严格单向（以各 `Cargo.toml` 为准）：
> - `cuju-platform` 不依赖任何 OS crate 或 `cuju-abi`；
> - `cuju-vulkan`、`cuju-wayland`、`cuju-services`、`cuju-windows`、`cuju-ios` 只依赖 `cuju-platform`（`cuju-macos` 另依赖 `cuju-services`，`cuju-android` 另依赖 `cuju-vulkan`）；`cuju-testing` 另依赖 `cuju-abi`；
> - `cuju-runner` 组装 `cuju-abi` + `cuju-platform` + `cuju-services` + `cuju-testing` + 按 `target_os` 选择的平台壳与渲染器；`cuju-host` 在其上导出 C ABI；`cuju-cli` 不链接平台壳；
> - `src/` 绝对不出现任何平台 `#ifdef`、原生句柄或 C 库符号假设；宿主能力只通过 `cap class`（如 `src/app/host.clvr` 的 `CujuHost`）进入，且须具备确定性 Clever `model`。（历史：Phase 0–1 曾设计同步文本塑形能力 `cap class TextShaper`，后被虚拟字形 Run 协议取代，见 §3.2 注。）`internal` 可见性与 `public import` 门面已在 Phase 5（`P5-7`）用于收口对外 API，内部目录重构只要保持公开路径不变即可维持下游 `clever.lock` 稳定。

### 1.1 代码组织约定

适用于 `cuju` 与 `cuju-fluent`。

- **按职责切，不按行数切**：一个组件或一个概念一个文件，看文件名就知道内容；不建 `utils`、`misc`、`extras` 这类杂项文件。
- **体量**：常见 150–500 行，软上限 800 行。超过 1000 行只接受单个不可分的大函数、数据表或生成物。不足约 60 行且与邻居同一职责的就合并。
- **函数长度**：平时写到 60 行以内，生产代码上限 100 行，测试和 smoke 上限 150 行。按步骤或区块拆成有名字的函数，不为凑行数打包无关参数。只有平铺的数据或字段初始化可以例外（如 fluent gallery 的 `galleryStateInit`）。
- **目录即子系统**：一个目录约 3–20 个文件，再多就分子目录；文件名不重复目录名（`text_area/widget.clvr`，不写 `text_area/text_area_widget.clvr`）。
- **大模块内部分层**：类型、编解码、纯算法、绘制、交互、smoke 各自成文件；`law` 跟着它描述的纯函数。
- **Clever 模块**：
  - 同目录文件共享命名空间；跨目录必须显式 `import self.core.ui.*`。
  - 含子模块的目录放同名门面（`core/core.clvr`），只写 `public import`。对外只承诺 `import cuju.*`、`cuju.core.*`、`cuju.headless.*`、`cuju.app.*`、`cuju.basic.*`。
  - 跨文件共享用 `internal`，不要为了拆文件升成 public。门面不会再导出 `internal`，包内使用者要直接导入定义它的子模块。
  - `impl Ui { … }` 可以分散在多个文件，新控件在自己的文件里写自己的 `impl Ui`。
- **Rust**：目录模块用 `foo/mod.rs`，`lib.rs` 只做声明与 `pub use`；大 `impl` 按职责分文件；单元测试放 `tests/{主题}.rs`，夹具放 `tests/support.rs`。
- **Web**：公开入口保持 `web/src/<name>.js`，实现放同名子目录。构建时 `native/cuju-cli/src/web_build/module_graph.rs` 从 `web/src/index.js` 沿静态 `import` 图自动收集模块（取代了早期手工维护的 `WEB_RUNTIME_MODULES` 白名单），所以新文件必须能从 `index.js` 经相对 `import` 到达，否则构建产物会缺文件。

---

## 2. CleverLang UI 核心模型设计

### 2.1 为何采用「Arena 保留树 + `impl Ui` + Receiver Lambda 声明式 DSL」

CleverLang 拥有以下语言特性与限制（已对照 CleverLang 编译器源码核实，当前锁定 `0.3.0`）：
- **优势**：`&mut` 借用直接编译为 C11 `restrict` 指针零拷贝修改、固有 `impl Type { ... }` 块（`#32`）、纯前端编译期全单态化的 **Receiver Lambdas（`once (&mut Ui).() -> Unit` / `(&mut Ui).(U32) -> Unit`）与无限定 `this` 方法调用**（`#28`/`#33`，支持 `&` 与 `&mut` 捕获外部变量，零堆闭包分配，最内层单 `this` 防别名冲突，0 参数接收者 Lambda 保留外层 `it`）、值不可变 `data` + `.copy(...)` + 字段默认值、CoW `Buf<T>`/`String`/`Map`/`Set`、具名与默认参数、`@derive(Eq, Hash, Codec<Scale>)`、`clever prove`。
- **限制**：无类继承、无 `dyn Trait` 对象、禁止将 `&T`/`&mut T` 存入 `data`/`Buf` 或返回、无 `..` 区间语法（必须写 `lo until hi`）、无 `continue`、可存储闭包不可捕获堆值或 `&mut` 引用。

因此 Cuju 的 UI 写法结合 **Kotlin-style 声明式 `impl Ui` + Receiver Lambda DSL** 与 **三档降级保留式引擎**（详见 `ROADMAP.md` `ADR-008`）：
- 框架原语、用户页面组件与第三方设计系统（如同级独立仓库 `cuju-fluent`）统一组织在 **固有 `impl Ui { ... }` 块**内，组件内直接无限定调用容器与控件方法；
- 所有容器、作用域与循环原语采用 **Receiver Lambda**（`once (&mut Ui).() -> Unit`；`repeat`/`virtualList` 采用 `(&mut Ui).(U32) -> Unit`），配合 **带字段默认值的 `Style(...)` 记录**按需传入边距/间距/圆角/背景/对齐；
- 顶层入口提供 `buildUi(ui) { ... }`（且 `uiStepFast` / `uiStepNaive` 直接接受 `once (&mut Ui).() -> Unit`），入口函数一行即可进入声明式 DSL；
- 同步交互控件（如 `button`、`menuItem`）继续采用模板尾随回调 `onClick: once () -> Unit`（零堆分配 `&mut` 捕获外部状态），跨帧/异步事件走显式 Action/Effect 枚举；
- 组件私有状态提供基于 `Ui` Slot Table + `@derive(Codec<Scale>)` 的强类型 `remember*` 方法（热重载保活），循环动态项使用 `key(itemId) { ... }`。

```clever
enum Tab { Overview, Settings }
data AppModel(val tab: Tab, val count: I32, val items: Buf<String>)

impl Ui {
  fun navBar(&mut this, m: &mut AppModel) {
    row(Style(gap = 8.0f32, pad = 12.0f32, align = Align.Center)) {
      button("nav.overview", "Overview") { m = m.copy(tab = Tab.Overview) }
      button("nav.settings", "Settings") { m = m.copy(tab = Tab.Settings) }
      label("nav.count", "Count: ${m.count}")
    }
  }

  fun dashboard(&mut this, m: &mut AppModel) {
    column(Style(pad = 24.0f32, gap = 16.0f32)) {
      navBar(m)
      when (m.tab) {
        Tab.Overview -> card("overview.card") {
          label("overview.hdr", "Tasks (${m.items.len()})")
          repeat(m.items.len().truncU32()) {
            key(it.toU64()) {
              row(Style(gap = 8.0f32, align = Align.Center)) {
                text("#${it + 1u32}: ${m.items[it.toU64()]}", id = "item.txt")
                button("item.inc", "+1") { m = m.copy(count = m.count + 1i32) }
              }
            }
          }
        }
        Tab.Settings -> card("settings.card") {
          label("settings.hdr", "Settings")
          button("settings.reset", "Reset") { m = m.copy(count = 0i32) }
        }
      }
    }
  }
}

// 顶层入口直接进入声明式 DSL：
// buildUi(ui) { dashboard(model) }
// 或直接 uiStepFast(rt, input, ...) { dashboard(model) }
```

### 2.2 三档保留式更新、`useMemo`/`usePatch` 开关与双呈现分流

Cuju 坚持「自顶向下 + `memo` 剪枝 + 局部原地 `Patch`」，**不做动态 `Snapshot`/`RecomposeScope`**。每次事件刷新帧时，`Ui` 执行如下流程：
1. **扁平 Arena (`Buf<UiNode>`)**：每个容器或控件在 `Ui` 内部生成一个连续存储的 `UiNode`（通过 `U32` 索引指向首子节点与下一个兄弟节点，彻底消除对象引用和双向指针）。
2. **稳定 `WidgetId` 栈与 Slot Table**：每个控件的 ID 由父级哈希与局部字符串标签/循环 `ui.key(itemId)` 混合（类似 `FoldHash`），跨帧持久化控件状态（`ScrollOffset`、文本 `Cursor`/`Selection`、`Hover`/`Pressed` 动画进度、排版缓存与 `ui.remember` 强类型槽位）存储在有序平铺表/Slot Table 中，并支持 `@derive(Codec<Scale>)` 随热重载完整保存与恢复。
3. **保留式更新三档降级**：
   - **第 1 档 — `useMemo` 子树剪枝**：输入与环境完全未变（`@derive(Eq)` 比较 `props == prevProps` 且主题/缩放版本号未变）时，直接跳过子树构建、布局与绘制录制：
     - **GPU Scene 模式**：从上帧 `Scene` 录制区间直接复用原语区间；
     - **PaintSink 模式**（Web DOM）：直接写出 `OP_RETAIN_NODE(nodeId, originX, originY)`，JS 侧只移动外层容器 `transform` 而不重建内部 DOM/SVG。
   - **第 2 档 — `usePatch` 局部原地 Patch**：仅外观属性变化（颜色、透明度、光标、滚动偏移等）、节点拓扑与几何尺寸未变时，原地更新上帧 `Scene` 图元对应字段并提交精确 `DamageRect` 局部重绘；
   - **第 3 档 — 全量重排重绘**：当节点结构增删或几何尺寸变化时，走常规 Measure → Arrange → Paint 全量路径。
4. **`stepCore` 双开关与 `stepFast` / `stepNaive` 差分等价机制**：
   - 核心步进入口显式暴露两个独立开关 `stepCore(..., useMemo: Bool, usePatch: Bool)`，并封装：
     - `stepFast`（`useMemo = true, usePatch = true`，线上默认）；
     - `stepNaive`（`useMemo = false, usePatch = false`，全量重建参考基准）。
   - **三大强制落地场景**：
     1. **差分等价验证**：在 `clever test` 与 `cuju-testing` 集成测试中向 `stepFast` 与 `stepNaive` 喂入同一事件序列，断言最终布局几何与输出图元/像素严格一致，捕获 Stale Cache / 漏失效 / 漏脏区问题；
     2. **边界帧安全兜底**：首帧、Resize、主题/缩放切换、`.so` 热重载恢复后、以及 `--trap=return` 触发 `clv_reset()` 后的首帧，强制退回全量重建路径；
     3. **运行期排障开关**：`cuju-runner` 支持环境变量与 CLI 开关（`CUJU_DISABLE_MEMO=1`、`CUJU_DISABLE_PATCH=1`），便于一键二分排查缓存优化 vs 布局/着色器问题。
5. **唯一布局求解 (`src/core/layout/`)**：所有容器（`Row`、`Column`、`Stack`、`Grid`、`Wrap`、`Scroll`、`Popup`）走统一的 **Measure(约束) → Arrange(矩形) → PixelGrid(像素对齐)** 两阶段传递，坐标在提交给 GPU Scene 前按缩放比对齐到设备像素网格，在 PaintSink 模式下保持逻辑像素坐标。

---

## 3. Clever ↔ Rust FFI 与二进制协议契约

### 3.1 编译器硬性约束清单（必须严格遵守）

根据对 CleverLang 源码（`Clever/Core/Elab.lean`、`Clever/Flow/Lower.lean`、`Clever/Cli/Interop.lean`）的直接验证：
1. **禁止裸 `F32` / `F64` 跨 `export` / `extern` 边界**：
   - C 后端为浮点生成的原型是 `uint32_t` / `uint64_t`，在 SysV x86-64/ARM64 ABI 下与标准 C `float`/`double` 走不同寄存器；
   - `clever header` 与 `clever rust` 尚不支持含浮点字段的结构体。
   - **对策**：跨 FFI 记录和函数签名中，所有浮点数值均用 `F32.toBits()` / `F32.fromBits(bits)` 转为 `U32` 传递。
2. **`Slice<Record>` 零填充约束（`plainWhy`）**：
   - `Slice<Rec>` 要求 `Rec` 是纯记录，字段类型**仅允许 `U8`、`U16`、`U32`、`U64`**（不允许 `U128`、`Bool`、`I32`、`F32`）及其数组/嵌套纯记录，且必须**从宽到窄排列**使总大小等于紧凑大小（无任何结构体填充字节）。
   - **对策**：所有跨界 `data` 统一使用定长 `U32`/`U64` 字段（有符号数用补码位转换 `i32ToBits`/`bitsToI32`，布尔用 `0u32`/`1u32` 位掩码）。
3. **禁止跨界的类型**：`RawPtr`、`enum`、`Option<T>`、`Result<T, E>`、存储函数、`Map`/`Set`（允许 `&Bytes` / `&mut Bytes` / `&mut Buf<U8>` / `&Slice<Rec>` / `&mut Slice<Rec>`）。
4. **导出 `data` 放置在入口 `.clvr` 文件**：避免跨包引用导致的导出名差异；通过 `clever rust --trap=return` 自动生成 `#[repr(C)]` 与 `const` 尺寸/偏移编译期断言。
5. **可恢复陷阱**：`cuju-abi` 始终以 `clever c --trap=return` 与 `clever rust --trap=return` 编译；每次跨 FFI 调用返回非零 trap 状态码时，宿主立刻调用 `clv_reset()` 清理运行状态并记录错误，绝不让核心异常直接导致进程 `abort`。在 Phase 4 Web 端同样由 Wasm shadow-stack guard 拦截深递归/栈溢出并返回 trap 状态码 `14`，宿主按统一 trap 恢复协议处理后重置实例状态。（规划时写的是 `clever wasm --trap=return`；实际 `cuju build --target web` 走 `clever wasm-c --caps=host --trap=return` + `clang --target=wasm32` + `wasm-ld`，见 `native/cuju-cli/src/web_build/`。）

### 3.2 核心跨界 ABI 接口（入口文件导出）

```text
// 1. 生命周期与热重载（因 Clever 无顶层可变全局 var，应用状态以显式状态缓冲跨 FFI 传递）
export fun cuju_init(
    widthPx: U32,
    heightPx: U32,
    scaleBits: U32,
    darkMode: U32,
    stateOut: &mut Buf<U8>
): U32
export fun cuju_save_state(stateIn: &Slice<U8>, out: &mut Buf<U8>): U32
export fun cuju_load_state(data: &Slice<U8>, stateOut: &mut Buf<U8>): U32
export fun cuju_bytes_empty(): Bytes   // 确保编译器导出 clv_bytes_* / clv_drop 堆 ABI 符号

// 2. 事件输入与帧步进（单帧批量事件流，无每事件 FFI 往返）
// renderMode 位约定（向后兼容 0/1）：
//   bits 0..=1 : 呈现模式 (0 = GPU Scene, 1 = Semantic PaintSink)
//   bit  8     : 0x100 = DISABLE_MEMO       (对应 stepCore useMemo = false)
//   bit  9     : 0x200 = DISABLE_PATCH      (对应 stepCore usePatch = false)
//   bit  10    : 0x400 = FORCE_FULL_REBUILD (宿主边界帧兜底：热重载/clv_reset 后首帧强制全量重建)
export fun cuju_step(
    stateIn: &Slice<U8>,
    inputBytes: &Slice<U8>,
    renderMode: U32,
    outHeader: &mut FrameHeader,
    stateOut: &mut Buf<U8>,
    outSceneBytes: &mut Buf<U8>,
    outPaintSinkBytes: &mut Buf<U8>,
    outPlatformCmds: &mut Buf<U8>,
    outA11yBytes: &mut Buf<U8>
): U32
```

> 注（历史设计，未按此实现）：Phase 0–1 曾计划在某帧 Clever 侧需要同步请求文本塑形时（`cap class TextShaper`），通过 `--caps=host` 注入两个极简同步 C 回调符号（入参/出参均为整数与 `&Bytes` / `&mut Buf<U8>`，完全避开浮点与结构体）：
> - `cuju_host_shape_run(fontId: U32, sizeMilliPx: U32, utf8: &Bytes, outGlyphs: &mut Buf<U8>): U32`
> - `cuju_host_font_metrics(fontId: U32, sizeMilliPx: U32, outMetrics: &mut Slice<U32>): U32`（写入 ascent / descent / lineGap / xHeight 的 26.6 或千分像素整数）
> 而在无头测试模式（`clever run` / `--caps=model`）下，上述能力自动替换为确定性等宽测试模型。
>
> 现状：源码中没有上述符号。`FIX-TEXT`（见 `STATUS.md`）改为「虚拟字形 Run 协议」：Clever 侧用内置字体度量表（`protocol/schema.toml` 的 `[font_metrics]`）完成文本布局，并以虚拟字体纹理 ID（`[virtual_font_textures]`，见 `src/core/render/text_run.clvr`）发出字形 Run；宿主的 `cuju-platform::GlyphAtlas` 与平台文本系统负责真实塑形、光栅化与图集上传。Clever 不需要在帧中同步回调宿主。

### 3.3 GPU Scene 图元内存布局（16 字节对齐，参考 Fuju `graphics.md`）

为做到 GPU 零转换直接上传至 Vulkan SSBO，所有图元结构体严格采用 16 字节对齐、4-float 成员起始对齐于 16 字节边界（并经 `clever rust` 与 WGSL 布局单测双重断言）：

| 结构体 | 大小（字节） | 核心字段（均按 16B 对齐） |
|---|---:|---|
| `ClipRect` | 48 | `bounds (vec4<f32>)` + `corner_radii (vec4<f32>)` + `transform (scale, tx, ty, clip_flags)` |
| `Quad` | 96 | `order_clip_layer` + `bounds (vec4)` + `background (vec4)` + `border_color (vec4)` + `border_widths (vec4)` + `corner_radii (vec4)` |
| `Shadow` | 112 | `order_clip_layer` + `bounds (vec4)` + `color (vec4)` + `corner_radii (vec4)` + `offset_sigma_spread (vec4)` + `inset_flags (u32..)` |
| `Underline` | 64 | `order_clip_layer` + `bounds (vec4)` + `color (vec4)` + `thickness_amp_wl_wavy (vec4)` |
| `MonoSprite` | 64 | `order_clip_layer` + `bounds (vec4)` + `uv (vec4)` + `color (vec4)`（`texture_id`, `filtered` 等塞入头部字） |
| `PolySprite` | 96 | `order_clip_layer` + `bounds (vec4)` + `uv (vec4)` + `tint (vec4)` + `corner_radii (vec4)` + `texture_id_nearest` |
| `LayerComposite` | 80 | `order_clip_layer` + `bounds (vec4)` + `corner_radii (vec4)` + `src_uv_opacity (vec4)` + `layer_id` |
| `PathFill` | 64 | `order_clip_layer` + `bounds (vec4)` + `color (vec4)` + `coverage_info (vertex_start, count, layer, off)` |

> 现状：上表仍描述 GPU 侧布局，但 `PathFill` 已拆成两种记录——场景线格式 `scene_records.PathFill` 为 56 字节，上传 GPU 的 `gpu_primitives.GpuPathFill` 为 64 字节。所有尺寸与字段偏移以 `protocol/schema.toml` 为准，由 `native/cuju-platform/tests/protocol_parity.rs` 与 `web/tests/protocol_parity.test.mjs` 校验。

### 3.4 Semantic PaintSink 二进制流操作码（Day-1 对标 Fuju `FrameOp`）

| Opcode | 名称 | 载荷摘要 | 用途说明 |
|---:|---|---|---|
| `1` | `Reset` | 无 | 清空宿主 DOM/检查器保留骨架（整帧重建） |
| `2` | `FrameClear` | `color (u32 rgba8)` + `scaleBits (u32)` + `size (u32, u32)` | 设置窗口背景色与逻辑尺寸 |
| `3` | `BeginNode` | `nodeId (u64)` + `origin (f32bits x2)` + `size (f32bits x2)` + `testId (utf8)` | 新绘制或重建某节点（替换其先前内容） |
| `4` | `EndNode` | 无 | 结束当前节点绘制括号，清理未在本次出现过的旧子节点 |
| `5` | `RetainNode` | `nodeId (u64)` + `origin (f32bits x2)` | 节点未脏，保留其既有 DOM 子树并更新位置 |
| `6` | `DropNode` | `nodeId (u64)` | 显式销毁被卸载的节点 |
| `7` | `FillQuad` | `bounds` + `bg` + `borderColor` + `borderWidths` + `radii` | 绘制矩形/边框/圆角盒 |
| `8` | `DrawShadow` | `bounds` + `radii` + `offset` + `sigma` + `spread` + `color` + `inset` | 绘制盒阴影 |
| `9` | `DrawUnderline` | `bounds` + `color` + `wavy` | 直线或波浪线 |
| `10` | `PushClip` | `bounds` + `radii` | 压入圆角裁剪 |
| `11` | `PopClip` | 无 | 弹出裁剪 |
| `12` | `PushLayer` | `opacityBits` + `bounds` + `radii` + `blurSigmaBits` | 压入透明度/模糊隔离层 |
| `13` | `PopLayer` | 无 | 弹出层 |
| `14` | `PushTransform` | `scaleBits` + `txBits` + `tyBits` + `pivot (x, y)` | 压入动画缩放/平移 |
| `15` | `PopTransform` | 无 | 弹出变换 |
| `16` | `DrawGlyphSpan` | `origin` + `fontId` + `sizeBits` + `color` + `flags` + `utf8` + `advanceArray` | Web 原生 DOM `<span>` 文本片段 + 步进校正 |
| `17` | `DefinePath` | `pathId (u32)` + `fillRule` + `viewBox` + `svgPathDataUtf8` | 定义可复用矢量路径 |
| `18` | `DrawPath` | `pathId` + `bounds` + `fillOrStroke` + `strokeWidth` + `brush` | 实例化矢量路径/图标 |
| `19` | `DrawImage` | `bitmapId` + `srcRect` + `dstBounds` + `radii` + `tint` + `nearest` | 绘制位图区域 |
| `20` | `ReleaseBitmap` | `bitmapId` | 通知宿主释放不再使用的位图资源 |
| `21` | `PlaceTextField` | `fieldId (u64)` + `bounds` + `stateStruct` + `textPatch` | 通知 Web 原生文本框宿主定位与同步状态 |

---

## 4. Linux Wayland + 原生 Vulkan 细部规格（Phase 1）

### 4.1 原生 Wayland 客户端（零 `winit`、零 X11）

参考 Fuju 仓库 `src/Fuju.Linux/Wayland/` 设计：
- **底层绑定**：通过 `wayland-client` C 共享库（`libwayland-client.so.0`）配合构建期 `wayland-scanner` 生成接口表与协议封装（`wayland.xml` 与 `/usr/share/wayland-protocols/`）。
- **Globals 与版本上限**：
  - 必需：`wl_compositor` ($\ge 4$，上限 `6`)、`wl_shm` (`1`)、`xdg_wm_base` (上限 `6`)、`wl_seat` (上限 `9`)；
  - 可选增强：`wl_subcompositor` (`1`)、`zxdg_decoration_manager_v1` (`1`)、`wp_viewporter` (`1`)、`wp_fractional_scale_manager_v1` (`1`)、`wp_cursor_shape_manager_v1` (`1`)、`zwp_text_input_manager_v3` (`1`)、`wl_data_device_manager` (`3`)、`xdg_activation_v1` (`1`)、`ext_background_effect_v1`（可用时启用模糊背景）；
- **标准多读者事件循环**：
  - 严格执行 `while wl_display_prepare_read(dpy) != 0 { wl_display_dispatch_pending(dpy); }` → `wl_display_flush(dpy)` → `poll(wayland_fd, timer_fds..., wake_eventfd)` → 读/取消读与分发；
  - 与 Vulkan WSI 共享同一个 `wl_display` 时安全不死锁；
  - 每个窗口配备独立 `timerfd` 实现 `RequestFrameAfter(delay)`，静止窗口 CPU 占用为 0%。
- **缩放与几何**：
  - 优先 `wp_fractional_scale_v1`（`scale120 / 120.0`）+ `wp_viewporter`（buffer 尺寸 `round(logical * scale)`，surface buffer scale 保持 `1`）；无分数缩放时回退 `wl_surface.preferred_buffer_scale`。
- **帧同步**：
  - 首帧等待首个 `xdg_surface.configure` 后再创建/调整 Vulkan Swapchain；绘制时注册 `wl_surface.frame` 回调；若某帧无画面变化且需要释放帧节拍，执行空提交避免卡死。
- **装饰与弹出层**：
  - 支持 `zxdg_toplevel_decoration_v1` 服务端装饰；若合成器不支持或应用请求 `TitleBarStyle.Custom`，在客户端绘制最小边框/标题栏并通过 `xdg_toplevel.move`/`resize` 与 `HitTestFrame` 实现拖拽与拉伸；
  - 弹窗使用真实 `xdg_popup` + `xdg_positioner`（`anchor_rect`、翻转/滑动/缩放策略），并在弹窗显示时由父窗口代管键盘输入与 `zwp_text_input_v3` 坐标变换。

### 4.2 原生 Vulkan 渲染器（零 `wgpu`）

- **加载与编译策略**：
  - 使用 `ash` 动态加载 `libvulkan.so.1`（不强绑特定编译期 `.so` 符号版本）；
  - 着色器源码使用统一 WGSL（`shaders/wgsl/cuju.wgsl` 与 `storage.wgsl`，两者拼接后一起交给 `naga`），在 `native/cuju-vulkan/build.rs` 中用 `naga` 将 WGSL 静态编译为 SPIR-V 并打包进二进制（运行时不编译 `naga`、不携带文本解析器）；`cuju-windows`、`cuju-macos`、`cuju-ios` 的构建脚本同样拼接这两个文件，分别生成 HLSL 与 MSL。
- **设备与表面**：
  - 窗口模式启用 `VK_KHR_surface` + `VK_KHR_wayland_surface`；
  - 无头 CI/测试模式启用 `VK_EXT_headless_surface` 或纯离屏 `VkImage` 渲染回读（Phase 1 开发机上 `vulkaninfo` 确认 `llvmpipe` 软件驱动同时支持 `VK_KHR_wayland_surface` 与 `VK_EXT_headless_surface`）；
  - Swapchain 使用 `BGRA8_UNORM`（非 sRGB，与 Fuju 一致在 gamma 空间执行 `(One, OneMinusSrcAlpha)` 预乘混合）。
- **脏矩形策略（告别 `wgpu` 全屏重绘限制）**：
  - 原生 Vulkan 显式掌握每张 Swapchain 图像的索引 `imageIndex` 与其记录的上次帧号 `imageFrameId[i]`；
  - 若扩展支持且历史帧有效，仅对自 `imageFrameId[i]` 以来合并的脏矩形集设置 `vkCmdSetScissor` 进行区域清屏与批量渲染（当 `VK_KHR_incremental_present` 可用时提交 `VkPresentRegionKHR`）；首帧、Resize 或脏面积 $> 85\%$ 时全帧重绘。
- **矢量与离屏层**：
  - 4x MSAA 模板-覆盖两遍法（非零/奇偶规则）光栅化路径到覆盖率阵列纹理，再在主通道合成；
  - 离屏 `PushLayer` / 高斯模糊采用 64px 对齐的池化目标纹理（含降采样通道）。

---

## 5. `cuju` CLI、开发期热重载与发布流水线

为让应用开发者只需维护纯 Clever 项目（`clever.toml` + `.clvr`）而彻底屏蔽底层 `Cargo.toml`、`clever c`/`clever rust`/`clever wasm` 与各平台原生壳链接细节，Cuju 基于现有 Rust workspace（`native/cuju-runner`、`cuju-abi`、`cuju-testing`）演进统一的 **`cuju` CLI**（详见 `ADR-012`）：

- **项目脚手架、应用元数据与构建期代码生成（`cuju new` + `cuju.toml`）**：生成零 Rust 样板的纯 Clever 标准 `src/` 布局应用模板（`clever-toolchain` 锁定版本、`clever.toml` 管包依赖且直接使用工具链内置 `std`、`cuju.toml` 管应用名/App ID/图标/窗口默认尺寸/资源/多语言/权限）；应用侧只需实现高层 `App`（`init` / `update` / `view`），底层 `FrameHeader`、`cuju_init`/`cuju_step` 胶水与强类型 `AssetId` 由 `cuju` CLI 自动生成，多语言 `.ftl` 代码生成则在构建前按 `cuju.toml` 约定触发独立生态工具 `clever-i18n`（`cuju` 不自研 `.ftl` 编译器，详见 `ADR-013`、`ADR-014`）；核心与生态包（`cuju`、`cuju-fluent`、`clever-i18n`）面向 Phase 5–6 依托 Clever 的 `internal` + `public import` API 封装及 `clever pkg` / 基于公开路径键值的 `clever.lock` 分发。
- **开发期保活热重载、Error Overlay 与性能 HUD（`cuju dev`，秒级改 UI）**：
  - 直接复用 `cuju-runner --hot-reload` 的监听与重载引擎（监听项目 `.clvr`、`assets/` 与本地依赖包变化），支持原生桌面与 Web 开发模式及 `CUJU_DISABLE_MEMO`/`CUJU_DISABLE_PATCH` 排障开关；
  - 当 `.clvr` 修改时，后台仅执行 `clever c --caps=host --trap=return <entry.clvr>` + `clang -shared -O1` 生成临时 `libcuju_app_<gen>.so`；
  - 宿主安全调用旧库的 `cuju_save_state`，卸载/替换句柄加载新库，调用 `cuju_load_state` 后设置 `FORCE_FULL_REBUILD` 兜底标记并立即请求重绘一帧；编译失败或单帧触发 `--trap=return` 时直接渲染宿主侧 Error Overlay（保存修复后自动消失），并支持快捷键切换性能 HUD（帧耗时、`useMemo`/`usePatch` 命中率与脏区比例）。
- **一体化验证与声明式 UI 测试（`cuju test`）**：统一调度 `clever check`/`fmt`/`test`/`prove`、基于 `testId`/语义树的声明式 UI 测试 DSL、`stepFast == stepNaive` 差分等价断言、`PaintSinkRecorder` 语义流检查及 `SoftwareRenderer` / `llvmpipe` Vulkan 无头像素回归。
- **跨端发布打包与资源管线（`cuju build`）**：
  - 按 `cuju.toml` 打包 `assets/` 与自定义字体，并自动生成 `.desktop` / `Info.plist` / Windows manifest / `index.html`；
  - 桌面端通过 `clever c` 输出标准 C11 编出 `libcuju_app.a`，与静态资源和对应平台 Rust 原生壳开启 Thin/Fat LTO 静态链接为单个无运行时依赖可执行文件；
  - 移动端组装对应平台工程/安装包；Web 端通过 Clever Wasm32 编译 + 零依赖 ESM JavaScript `DomPaintSink`（附 `web/types/` 类型声明）产出带 hash 静态资源的原生 DOM 部署包。

> 现状（与上文规划的差异）：
> - `cuju new` 生成的应用入口是 `fun main(io: Io, host: &mut CujuHost)` 加 `appInit` / `appView` / `appEncodeState` / `appDecodeState`（`native/cuju-cli/src/codegen/starter.rs`），通过 `src/app/host.clvr` 的 `cap class CujuHost` 调用宿主库 `cuju-host`；直接导出 `cuju_init` / `cuju_step` 的入口（如 Gallery）仍受支持，由 `cuju-runner` / `cuju-abi` 加载。
> - Linux 上 `cuju build` 与非热重载的 `cuju dev` 用 `clever c --exe --split-units --caps=host` 把应用与静态 `libcuju_host.a` 链成单个可执行文件；交互式 `cuju dev` 的热重载由外部工具 `clever-hot-reload` 驱动，每次编辑只重链接 `libcuju_host_bridge.a`，运行时加载 `libcuju_host.so`。Windows / macOS / Android / iOS 平台包仍使用动态宿主库。细节见 [docs/native-build.zh-CN.md](../../docs/native-build.zh-CN.md)「原生构建策略：单二进制优先」。

---

## 6. 验证与质量门禁矩阵（分层验证策略）

Cuju 对 GUI 层的形式化验证与测试采用明确分层策略：

> 现状：下表是 Phase 0–1 制定的门禁设计。证明表一列的模块名沿用当时的扁平文件名（如 `text_edit`、`controls`，现分别位于 `src/core/text/edit/` 与 `src/basic/`）。Phase 1 的 `tools/verify_all.sh` 已在 `122ff40` 删除；现行的 Linux 核心门禁是 `scripts/verify.sh`（CI 工作流 `.github/workflows/ci.yml` 运行同样的步骤），用法见 [CONTRIBUTING.md](../../CONTRIBUTING.md)，发布清单见 [docs/release-verification.md](../../docs/release-verification.md) §7；该文 §1–§6 是 `d45ac77` 的历史结论。对传递导入大量 `law` 的文件，不要直接运行不带范围的 `clever test <file>`，应使用 `--law "<test 名>"` 或 `--n 1` 并加超时。

- **整数与结构不变量 → `clever prove` + `requires`/`ensures` + `@noabort`**（替代底层防御性边界单测）：覆盖 Arena 索引安全与遍历终止、`PaintSink` 括号平衡（`BeginNode`/`EndNode`、`PushClip`/`PopClip` 等）、Shelf 图集分配不重叠且不越界、脏区合并覆盖全部变更矩形、UTF-8 光标单调性、控件交互状态机合法转移等；
- **含大量 `F32` 的布局与保留树 → 不硬写高成本浮点 Lean 证明**，改为「整数/定点核心不变量证明 + `clever test` 随机性质测试 + `stepNaive == stepFast` 差分等价测试 + 少量黄金布局样例 + `SoftwareRenderer` vs `cuju-vulkan` 像素比对」。

| 层级 | 验证工具 / 命令 | 门禁要求 |
|---|---|---|
| Clever 语法与类型 | `clever check <file>` & `clever fmt --check <file>` | 0 错误、0 警告、格式 100% 规范 |
| Clever 性质随机测试 | `clever test <file> --n 500` | 全部 `law` 零反例 |
| Clever 形式化证明 | 对 `src/core/**/*.clvr` 逐文件 `clever prove` | `math`/`layout`/`theme`/`text_edit`/`protocol`/`arena`/`paint_sink`/`controls`/`unicode`/`damage`/`atlas` 整数与结构不变量全 `proven` |
| 保留式差分等价 | `stepFast == stepNaive`（`clever run` / `cuju-testing`） | 相同事件序列下布局几何、Scene/PaintSink 与最终像素严格一致 |
| Rust 工作区编译 | `cargo clippy --workspace --all-targets -- -D warnings` | 严格零警告；检查依赖树严禁 `winit`/`wgpu`/`x11` |
| CPU 软件光栅一致性 | `cargo test -p cuju-testing` | 黄金参考场景与保留/Patch 帧对比 0 像素差异 |
| Vulkan 离屏一致性 | `cargo test -p cuju-vulkan`（跑在 `llvmpipe`） | `cuju-vulkan` `RenderToPixels` vs `SoftwareRenderer` 单通道误差 $\le 1$ |
| 不允许跳过的环境测试 | `CUJU_REQUIRE_WAYLAND=1 CUJU_REQUIRE_HEADLESS_SURFACE=1 cargo test --workspace` | 缺 Wayland 会话或 `VK_EXT_headless_surface` 时，相关测试默认打印 `SKIPPED` 并通过；设置后改为失败 |
| 真实 Wayland 冒烟 | `CUJU_AUTO_QUIT_MS=1000 cargo run -p cuju-runner` | 在 `WAYLAND_DISPLAY=wayland-0` 下完成首帧 Present 并以 exit 0 退出 |
