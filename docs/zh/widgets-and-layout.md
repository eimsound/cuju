# 控件与布局

Cuju 让开发者在 `impl Ui` 方法里以声明式风格编写界面，底层自动维护保留树 Arena、`SlotTable` 状态表、无障碍树以及跨帧绘制缓存。

## 声明式编写与保留树模型

每一帧界面都在接收 `&mut Ui` 的 receiver lambda 中构建。容器方法负责打开布局作用域、执行子块并在返回时关闭作用域。

```clever
import cuju.core.*
import cuju.basic.*

impl Ui {
  fun toolbar(&mut this, title: String, onRefresh: () -> Unit) {
    row(Style(pad = 8.0f32, gap = 8.0f32, align = Align.Center)) {
      label("toolbar.title", title, bold = true)
      val _refresh = button("toolbar.refresh", "Refresh", primary = true) {
        onRefresh()
      }
    }
  }
}
```

在引擎步进入口处，`uiStepFast` 按渲染模式标志启用保留树 memo 复用与原地外观 patch；`uiStepNaive` 则每帧从头重建所有节点。一致性测试要求 `uiStepFast` 与 `uiStepNaive` 产生相同的绘制结果。

### 容器样式

布局容器与带背景容器接收 `Style(...)`（定义在 `src/core/ui/style.clvr`），所有字段均有默认值：

- **流式排版与尺寸约束。** `id`、`pad`、`gap`、`rowGap`（默认 `-1.0f32`，在 `wrap`、`grid` 与 `gridTracks` 中回退为 `gap`）、`align`（`Align?`）、`justify`（`Justify?`）、`width`、`height`、`minWidth`、`maxWidth`、`minHeight`、`maxHeight` 与 `aspectRatio`。
- **背景、边框与阴影。** `bg`、`border`、`borderWidth`、`radius`、`shadowSigma`、`shadowColor`、`shadowOffsetY` 与 `clip`（供 `box`、`namedBox`、`absolute`、`relativePanel`、`scrollView` 与 `popup` 使用）。

自适应表面容器（`surface`、`beginSurface`、`endSurface`）接收 `SurfaceStyle(...)`，额外提供 `horizontal`、`shadowBlur`、`clipChildren`、`testId`、`pushId`、`a11yRole`、`a11yLabel` 与 `appearanceKey`。

## 核心控件与无样式组件底座

Cuju 把控件分成两层：

1. **参考控件（`import cuju.basic.*`）。** 位于 `src/basic/`，按控件族分文件，自带默认主题样式。
2. **无样式交互与虚拟化集合（`import cuju.headless.*`，已包含在 `import cuju.*` 中）。** 位于 `src/headless/`，提供纯状态机、虚拟化集合与设计系统令牌挂钩。

### 参考控件（`cuju.basic`）

| 控件 | 源码文件 | 功能说明 |
| --- | --- | --- |
| `label`、`text` | `src/basic/label.clvr` | 测量并绘制静态文本，支持字号、RGBA8 颜色、`bold` 与 `muted` |
| `button` | `src/basic/button.clvr` | 可点击按钮，支持 `primary`、`enabled`、`width`、`height` 与尾随 `onClick` 回调，返回 `Bool` |
| `checkBox`、`checkBoxBool` | `src/basic/check_box.clvr` | 两态或三态（`CheckState`）复选框，支持标签文本与键盘激活 |
| `toggleSwitch` | `src/basic/toggle_switch.clvr` | 开关控件，支持标签与 `onToggle: once(Bool) -> Unit` 回调 |
| `slider` | `src/basic/slider.clvr` | 连续或步进滑块（`minValue`、`maxValue`、`step`），返回更新后的 `F32` |
| `progressBar` | `src/basic/progress_bar.clvr` | 确定进度或不确定循环进度条（`value`、`indeterminate`、`phase`） |
| `textField` | `src/basic/text_field.clvr` | 状态存于 `SlotTable` 的单行文本输入框，支持选区、剪贴板、IME 预编辑、占位符、密码与只读模式；PaintSink 模式下输出 `PlaceTextField` |
| `card`、`scrollablePanel` | `src/basic/panel.clvr` | 带默认主题配色的卡片 `box` 与滚动面板 `scrollView` |
| `flyout`、`menu`、`menuItem` | `src/basic/menu.clvr` | 锚定浮层与菜单，支持外部点击/Esc 轻关闭与键盘导航 |
| `image`、`svgView`、`icon` | `src/basic/image.clvr` | 位图图像（`ImageSource` 与 `ImageFit`）、内联 SVG 路径与内置 `BasicIcon` 图标 |
| `virtualList` | `src/basic/virtual_list.clvr` | 固定行高虚拟列表，返回可见区间 `VisibleRange` |

### 无样式原语与集合（`cuju.headless`）

- **交互状态机（`src/headless/primitives/`）。** 含 `law` 校验的纯逻辑模块，涵盖 `clickableStep` 与 `resolveInteractionState`、`checkable`、`adjustable`、`selection`、`radio_group`、`repeat_button`、`overlay` 与 `overlay_placement`、`tooltip`、`context_trigger`、`split_panel`、`table`、`tree`、`type_ahead`、`text_history`、`text_validation` 以及 `a11y_action`。
- **虚拟化集合（`src/headless/collections/`）。** `lazyList` 处理锚点稳定的变高虚拟列表，`gridView` 处理多列虚拟网格，`hierarchyList` 处理可展开的树形列表。
- **设计系统底座（`src/headless/design_system/`）。** `SystemEnv`、`env_scope`、`token_slots`、`foreground` 与 `contrast` 让外部设计系统（如 `cuju.fluent`）在不触碰 `core` 内部状态的前提下挂载强类型令牌。

## 布局引擎与容器

布局求解器全部位于 `src/core/layout/`，并通过 `src/core/ui/container/` 中的 `impl Ui` 方法暴露：

| 布局类型 | 方法 | 行为说明 |
| --- | --- | --- |
| 纵向栈 / 弹性流 | `column(style) { ... }` | 按列排列子节点，支持 `pad`、`gap`、`align` 与 `justify` |
| 横向栈 / 弹性流 | `row(style) { ... }` | 按行排列子节点，在 RTL 环境下自动镜像 |
| 重叠栈 | `stack(style) { ... }` | 在同一容器原点叠放子节点 |
| 自动换行流 | `wrap(style) { ... }` | 水平流式排布，超出宽度后使用 `gap` 与 `rowGap` 自动换行 |
| 均分与轨道网格 | `grid(columns, style) { ... }`、`gridTracks(tracks, style) { ... }` | 支持固定（`gridTrackFixed`）、按内容（`gridTrackAuto`）与按权重（`gridTrackStar`）三类列轨道 |
| 绘制盒与表面 | `box(id, style) { ... }`、`namedBox(...)`、`surface(id, surfaceStyle) { ... }` | 绘制背景、边框、圆角、阴影并可选裁剪；`namedBox` 与 `surface` 支持绑定无障碍角色和标签 |
| 绝对定位 | `absolute(style) { ... }` 与 `absoluteItem(id, placement) { ... }` | 基于流方向相对偏移 `AbsolutePlacement`（`start`、`top`、`end`、`bottom`、`zIndex`）定位；同时固定对边时自动拉伸 |
| 相对约束面板 | `relativePanel(style) { ... }` 与 `relativeItem(key, placement) { ... }` | 通过拓扑排序求解兄弟与面板边约束（`RelativePlacement`：`alignStartWithPanel`、`endOf`、`below`、`above`、`alignHorizontalCenterWith` 等） |
| 等比缩放容器 | `viewbox(id, width, height, stretch, direction, ...) { ... }` | 按 `StretchMode` 与 `StretchDirection` 缩放内容，并将实时指针坐标经逆变换映射到子节点 |
| 滚动容器 | `scrollContainer(...) { ... }`、`scrollView(...) { ... }` | 裁剪视口并沿 `ScrollAxes.Vertical`、`Horizontal` 或 `Both` 滚动，内置滚轮、键盘、焦点自动滚动与可交互滚动条 |
| 浮层与弹出层 | `popup(id, open, anchor, ...) { ... }`、`beginOverlay()` / `endOverlay()` | 脱离祖先裁剪并提升 Z 序，`popup` 自动处理 Esc 与外部点击轻关闭 |

使用 `gridTracks` 与 `relativePanel` 的示例：

```clever
impl Ui {
  fun layoutDemo(&mut this) {
    var tracks = Buf<GridTrack>()
    tracks.push(gridTrackFixed(160.0f32))
    tracks.push(gridTrackStar(1.0f32, 0.0f32, f32PosInf()))
    gridTracks(tracks, Style(gap = 12.0f32)) {
      label("nav.heading", "Navigation", bold = true)
      label("main.heading", "Main content")
    }

    relativePanel(Style(id = "rel.demo", width = 360.0f32, height = 80.0f32)) {
      relativeItem("title", RelativePlacement(alignStartWithPanel = true, alignTopWithPanel = true)) {
        label("rel.title", "Pinned top-start")
      }
      relativeItem("badge", RelativePlacement(endOf = "title", alignTopWith = "title")) {
        label("rel.badge", "Next to title", muted = true)
      }
    }
  }
}
```

## 状态、节点身份与输入路由

### 节点身份与 `SlotTable`

控件 ID 是由当前 `idStack` 与控件字符串标签（`childId(tag)`）混合得到的 64 位哈希。复用子树时用 `withId("section") { ... }` 隔离命名空间；在循环中用 `key(itemId) { ... }` 为动态列表项提供稳定身份，避免重排时串号。

需要跨帧保留的控件私有状态存放在 `Ui` 的 `SlotTable`（`src/core/ui/remember.clvr`）：

- `rememberI32` / `saveI32`、`rememberBool` / `saveBool`、`rememberF32` / `saveF32` 与 `rememberBytes` / `saveBytes`（以及直接接收 `U64` 槽位 ID 的 `*ById` 变体）。
- 只读查询（`hasSlot`、`hasSlotOfKind`、`peekSlotBytes`、`withSlotBytes`）不修改 `SlotTable`，也不会刷新 TTL。
- `withTemporarySlot` 可在代码块期间临时覆写某个槽位，退出后自动恢复原快照。

热重载持久化在生成的原生应用与 Gallery 中行为不同。在生成的原生应用（`src/app/host.clvr` 中的 `cujuHostOpen` 与 `cujuHostRun`）里，启动与热重载都会初始化全新的 `UiRuntime`；热重载分支只通过 `onSave` 保存应用模型并包裹副作用会话数据（`src/app/effect/session.clvr`），因此 `SlotTable` 与其他运行时控件状态不会自动跨热重载保留，除非应用显式序列化。需要跨热重载保存的业务状态应放在应用模型（例如 `AppModel`）中，通过 `onSave` 与 `onRestore` 序列化。相比之下，Gallery 在 `examples/gallery/src/state_codec.clvr` 中显式序列化了包含控件运行时状态在内的 `UiRuntime`。

### 输入事件与消费标记

每帧开始时，`src/core/ui/frame_input.clvr` 将线协议事件归并为 `FrameInput`，并更新悬停、激活、焦点与指针坐标。控件通过 `src/core/ui/context.clvr` 中的 `Ui` 方法查询输入状态：

- **指针与悬停。** `pointerX()`、`pointerY()`、`pointerButtons()`、`isHovered(nodeId)`、`isPointerOver(nodeId, bounds)`、`isActive(nodeId)` 与 `isSubtreeUnderPointer(nodeId)`。
- **键盘与激活。** `activationKeyPressed()`、`lastInputWasKeyboard()`，以及键码与修饰键常量（`KEY_TAB`、`KEY_ENTER`、`KEY_SPACE`、`KEY_ESCAPE`、`MOD_CONTROL`、`MOD_SHIFT`、`MOD_ALT`、`MOD_META`）。
- **IME 组合输入。** `claimIme(rect)`、`isImeActive()`、`hasActiveImePreedit()`、`syncImePreedit(nodeId, active)` 与 `syncNativeTextComposing(nodeId, focused)`。
- **事件消费。** 控件处理完事件后调用 `markKeyConsumed()`、`markPointerConsumed()` 或 `markScrollConsumed()`，防止外层容器重复响应。

## 焦点与无障碍

- **焦点注册与导航。** 可聚焦控件在布局期间调用 `registerFocusable(nodeId, disabled)`，将可用节点的 ID 写入 `focusOrder`。用 `isFocused(nodeId)`、`isFocusVisible(nodeId)`、`isFocusWithin(nodeId)` 与 `isPrevFocusWithin(nodeId)` 查询焦点，用 `setFocus`、`requestFocus` 或 `requestFocusVisible` 主动转移焦点。
- **焦点作用域。** 在对话框、菜单或复合控件之前调用 `beginFocusScope()` 获取 `FocusScopeMark`。调用 `wrapFocusScopeTab(scope, reverse)` 可在作用域内循环 `Tab` / `Shift+Tab`，调用 `reorderFocusScope(scope, orderedIds)` 可自定义焦点遍历顺序。
- **无障碍树。** 控件通过 `pushA11yNode(nodeId, role, flags, bounds, label, value)` 提交语义节点，通过 `withA11yParent(nodeId) { ... }` 建立父子层级。辅助技术发来的动作在输入帧中送达，可用 `hasA11yAction(nodeId, action)`、`a11yStepDirection(nodeId)` 与 `a11yNumericValue(nodeId)` 读取。
- **平台适配。** 帧结束时引擎编码无障碍增量流。Linux 原生壳将其应用到基于 AT-SPI 的 AccessKit。实验性桌面平台适配器目前仍为部分实现：Windows 目前仅提供占位 UIA 根节点，尚未暴露实时 fragment 树（`native/cuju-windows/src/accessibility.rs`）；macOS 维护进程内 AccessKit 镜像并发出 VoiceOver 通知，完整的原生 `NSAccessibility` 树接入仍在待办中（`native/cuju-macos/src/accessibility.rs`）；iOS 与 Android 同样提供实验性平台适配器。Web 运行时则同步为对应 DOM 节点的 ARIA 属性。

## 国际化与主题

### 国际化（`cuju.i18n`）

`cuju-i18n/` 提供 `cuju.i18n` 包，作为 `cuju` 与外部 `clever-i18n`（`i18n`）包之间的薄桥接层：

- **语言环境状态与协商。** `i18nStateFromTag("ar-EG")` 解析 BCP-47 标签并生成 `I18nState`（包含规范标签、`TextDirection`、`forceLtr` 与 `localeVersion`）。`I18nContext` 与 `negotiateLocaleTag` 从应用支持的语言列表中选出最佳匹配。
- **绑定到 `Ui` 与 `UiRuntime`。** 调用 `applyI18nToRuntime`、`applyLocaleTagToRuntime`、`ui.setLocale(tag)` 或 `ui.withLocale(tag) { ... }` 即可更新 `SystemEnv`（`localeTag`、`localeVersion`、`isRtl`）。需要局部覆写书写方向时可使用 `ui.withDirection(rtl) { ... }` 或 `ui.withForceLtr { ... }`。
- **双向文本隔离与格式化。** `bidiIsolateText`、`bidiIsolateLtr`、`bidiIsolateRtl` 与 `bidiIsolateIfRtl` 为嵌入文本加上 UAX #9 隔离标记；`cuju.i18n` 同时重导出 `BasicFormatter` 与 `L10nFormatter` 用于数字与日期格式化。
- **构建期词条生成。** 在 `cuju.toml` 中将 `[i18n] enabled = true` 打开后，`cuju build`、`cuju dev` 与 `cuju test` 会自动对 `locales/` 目录运行 `clever-i18n` 生成器。

### 明暗与高对比度主题

应用默认使用 `CujuThemeMode.System`，随系统或浏览器设置实时切换。在视图内可以用 `themeMode()` 读取当前模式、用 `setThemeMode(mode)` 修改当帧主题，或用 `withTheme(ThemeMode.Dark) { ... }` 限定子树主题。`ThemeMode` 支持 `ThemeMode.Light`、`ThemeMode.Dark` 与 `ThemeMode.HighContrast`。`cuju.toml` 与 `CUJU_DARK_MODE` 的覆盖规则见[原生构建](native-build.md#应用的明暗主题)。

## 绘制与三级 memo 复用

### 绘制 API

自定义控件调用 `src/core/ui/paint.clvr` 与 `src/core/ui/text.clvr` 中的 `Ui` 方法，同一套调用同时驱动 GPU 场景流与 PaintSink 流：

- **图形与边框。** `paintQuad`、`paintQuadEdges`、`paintShadow`、`paintUnderline` 与 `paintFocusRing`。
- **文本。** `measureText`、`paintText`、`truncateText` 与 `paintTextClipped`。
- **图像与矢量路径。** `paintImage` 与 `paintVectorPath`（同时接收 SVG 路径数据与三角化后的 `PathVertexCmd` 顶点）。
- **裁剪与原生文本输入。** `pushClip(bounds, radius)` 与 `popClip(guard)` 成对使用；调用 `placeNativeTextField(...)` 可在 PaintSink 模式下让 Web 的 `DomPaintSink` 放置真实 `<input>` 或 `<textarea>`。

### 三级保留树复用

Cuju 用三级回退机制减少每帧工作量：

1. **一级：memo 回放。** 用 `memo(id, propertiesEqual, propertiesHash) { ... }`（`src/core/ui/memo.clvr`）包裹稳定子树。只要 `propertiesEqual` 为 `true`，且缓存快照与当前帧的 `environmentEpoch`、`themeMode`、`isRtl`、`localeVersion`、`scrollBarMode`、尺寸与原点、裁剪状态、活跃交互状态以及触碰过的 `SlotTable` 摘要全部一致，引擎就跳过子树代码，直接回放上一帧的 GPU 图元区间或输出 PaintSink `RetainNode`。叶子控件可通过 `paintLeaf` 与 `tryReuseLeaf`（`src/core/ui/memo_leaf.clvr`）复用同一路径。
2. **二级：原地外观 patch。** 当叶子控件的几何边界和内容未变，但外观哈希变化（例如按钮悬停或获得焦点时配色改变），`decideLeafUpdate` 会选择 patch 路径，`patchLeafQuadAndTextGpu` 原地改写上一帧图元的颜色与边框并上报精确脏区矩形。
3. **三级：完整重建。** 当节点拓扑、布局约束、环境 epoch 或槽位数据发生变化时，子树执行完整的测量、排列与绘制，并写入新的 `MemoEntry` 或 `UiMemoSnap` 供下一帧使用。

调试时可以用 `cuju dev --disable-memo`（对应 `CUJU_DISABLE_MEMO=1`、渲染模式位 `0x100`）或 `cuju dev --disable-patch`（对应 `CUJU_DISABLE_PATCH=1`、渲染模式位 `0x200`）单独关闭前两级优化。
