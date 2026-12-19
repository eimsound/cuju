# Widgets and layout

Cuju lets you author UI trees declaratively inside `impl Ui` methods while maintaining a retained arena, slot table, accessibility tree, and frame-to-frame draw cache behind the scenes.

## Immediate-mode authoring over a retained tree

An application builds its UI each frame inside a receiver lambda taking `&mut Ui`. Containers open a layout scope, run their child block, and close the scope on return.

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

At the engine entry point, `uiStepFast` enables retained memoization and in-place appearance patching according to the render-mode flags, whereas `uiStepNaive` rebuilds every node from scratch. Parity tests assert that `uiStepFast` draws the same output as `uiStepNaive`.

### Container styles

Layout and painted containers accept `Style(...)` (`src/core/ui/style.clvr`), where every field has a default:

- **Flow and sizing.** `id`, `pad`, `gap`, `rowGap` (defaults to `-1.0f32`, which falls back to `gap` in `wrap`, `grid`, and `gridTracks`), `align` (`Align?`), `justify` (`Justify?`), `width`, `height`, `minWidth`, `maxWidth`, `minHeight`, `maxHeight`, and `aspectRatio`.
- **Background, border, and shadow.** `bg`, `border`, `borderWidth`, `radius`, `shadowSigma`, `shadowColor`, `shadowOffsetY`, and `clip` (used by `box`, `namedBox`, `absolute`, `relativePanel`, `scrollView`, and `popup`).

Adaptive surfaces (`surface`, `beginSurface`, `endSurface`) accept `SurfaceStyle(...)`, which adds `horizontal`, `shadowBlur`, `clipChildren`, `testId`, `pushId`, `a11yRole`, `a11yLabel`, and `appearanceKey`.

## Core widgets and headless building blocks

Cuju splits controls into two layers:

1. **Reference controls (`import cuju.basic.*`).** Ready-to-use themed widgets in `src/basic/`, one widget family per file.
2. **Headless interaction and collection modules (`import cuju.headless.*`, included in `import cuju.*`).** Unstyled state machines, virtualized collections, and design-system token hooks in `src/headless/`.

### Reference widgets (`cuju.basic`)

| Widget | Source file | What it does |
| --- | --- | --- |
| `label`, `text` | `src/basic/label.clvr` | Measures and paints static text with optional font size, RGBA8 color, `bold`, and `muted` options |
| `button` | `src/basic/button.clvr` | Clickable button with `primary`, `enabled`, `width`, `height`, and trailing `onClick` callback; returns `Bool` |
| `checkBox`, `checkBoxBool` | `src/basic/check_box.clvr` | Two-state or tri-state (`CheckState`) checkbox with label and keyboard activation |
| `toggleSwitch` | `src/basic/toggle_switch.clvr` | Boolean switch with label and trailing `onToggle: once(Bool) -> Unit` callback |
| `slider` | `src/basic/slider.clvr` | Continuous or stepped numeric slider (`minValue`, `maxValue`, `step`) returning the updated `F32` |
| `progressBar` | `src/basic/progress_bar.clvr` | Determinate or indeterminate progress bar (`value`, `indeterminate`, `phase`) |
| `textField` | `src/basic/text_field.clvr` | Single-line text editor stored in `SlotTable` with selection, clipboard, IME preedit, placeholder, password, and read-only modes; emits `PlaceTextField` in PaintSink mode |
| `card`, `scrollablePanel` | `src/basic/panel.clvr` | Themed card `box` and themed `scrollView` wrappers |
| `flyout`, `menu`, `menuItem` | `src/basic/menu.clvr` | Anchored flyouts and menus with light dismiss and keyboard navigation |
| `image`, `svgView`, `icon` | `src/basic/image.clvr` | Bitmap images (`ImageSource` and `ImageFit`), inline SVG path rendering, and built-in `BasicIcon` glyphs |
| `virtualList` | `src/basic/virtual_list.clvr` | Fixed-height virtualized list returning `VisibleRange` |

### Headless primitives and collections (`cuju.headless`)

- **Interaction state machines (`src/headless/primitives/`).** Pure, law-checked modules cover `clickableStep` and `resolveInteractionState`, `checkable`, `adjustable`, `selection`, `radio_group`, `repeat_button`, `overlay` and `overlay_placement`, `tooltip`, `context_trigger`, `split_panel`, `table`, `tree`, `type_ahead`, `text_history`, `text_validation`, and `a11y_action`.
- **Virtualized collections (`src/headless/collections/`).** `lazyList` handles anchor-stable variable-height lists, `gridView` handles virtualized multi-column grids, and `hierarchyList` handles expandable tree lists.
- **Design-system hooks (`src/headless/design_system/`).** `SystemEnv`, `env_scope`, `token_slots`, `foreground`, and `contrast` let external design systems such as `cuju.fluent` attach typed tokens without touching `core` internals.

## Layout engines and containers

All layout solvers live in `src/core/layout/` and are exposed through `impl Ui` container methods in `src/core/ui/container/`:

| Container | Method | Behavior |
| --- | --- | --- |
| Vertical stack / flex | `column(style) { ... }` | Stacks children vertically with `pad`, `gap`, `align`, and `justify` |
| Horizontal stack / flex | `row(style) { ... }` | Places children horizontally with automatic RTL mirroring |
| Overlapping stack | `stack(style) { ... }` | Layers children at the same container origin |
| Wrapping flow | `wrap(style) { ... }` | Flows children horizontally and wraps overflowing items onto new lines using `gap` and `rowGap` |
| Uniform and track grid | `grid(columns, style) { ... }`, `gridTracks(tracks, style) { ... }` | Solves fixed (`gridTrackFixed`), content-sized (`gridTrackAuto`), and weighted star (`gridTrackStar`) column tracks |
| Painted box and surface | `box(id, style) { ... }`, `namedBox(...)`, `surface(id, surfaceStyle) { ... }` | Paints background, border, corner radius, shadow, and optional clip around child layout; `namedBox` and `surface` attach an accessibility role and label |
| Absolute positioning | `absolute(style) { ... }` with `absoluteItem(id, placement) { ... }` | Positions items with flow-relative `AbsolutePlacement` (`start`, `top`, `end`, `bottom`, `zIndex`); pinning opposite edges stretches the item |
| Relative constraints | `relativePanel(style) { ... }` with `relativeItem(key, placement) { ... }` | Resolves sibling and panel edge constraints (`RelativePlacement`: `alignStartWithPanel`, `endOf`, `below`, `above`, `alignHorizontalCenterWith`, and others) via topological sort |
| Uniform scaling | `viewbox(id, width, height, stretch, direction, ...) { ... }` | Scales content uniformly (`StretchMode`, `StretchDirection`) and maps live pointer coordinates through the inverse transform |
| Scrolling | `scrollContainer(...) { ... }`, `scrollView(...) { ... }` | Clips a viewport and scrolls along `ScrollAxes.Vertical`, `ScrollAxes.Horizontal`, or `ScrollAxes.Both` with wheel, keyboard, focus reveal, and interactive scrollbars |
| Popups and overlays | `popup(id, open, anchor, ...) { ... }`, `beginOverlay()` / `endOverlay()` | Escapes ancestor clips, raises Z-order, and handles Escape and outside-press light dismiss for anchored popups |

Example using `gridTracks` and `relativePanel`:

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

## State, identity, and input routing

### Widget identity and `SlotTable`

Widget IDs are 64-bit hashes derived from the active `idStack` and each widget's string tag (`childId(tag)`). Use `withId("section") { ... }` to namespace reusable subtrees and `key(itemId) { ... }` inside loops so dynamic items keep stable identity across reorderings.

Per-widget state that persists across frames lives in the `Ui` `SlotTable` (`src/core/ui/remember.clvr`):

- `rememberI32` / `saveI32`, `rememberBool` / `saveBool`, `rememberF32` / `saveF32`, and `rememberBytes` / `saveBytes` (plus `*ById` variants taking a `U64` slot ID).
- Pure read helpers (`hasSlot`, `hasSlotOfKind`, `peekSlotBytes`, `withSlotBytes`) inspect slot data without mutating `SlotTable` or touching TTL.
- `withTemporarySlot` overrides a slot for the duration of a block and restores the prior snapshot afterward.

Hot-reload persistence differs between generated native apps and the Gallery. In generated native apps (`cujuHostOpen` and `cujuHostRun` in `src/app/host.clvr`), startup and reload always initialize a fresh `UiRuntime`. The reload branch saves only your application model via `onSave` wrapped with effect-session data (`src/app/effect/session.clvr`), so `SlotTable` and other runtime widget state do not persist across reloads automatically unless your app serializes them explicitly. Keep state that must survive hot reloads in your application model (such as `AppModel`) and serialize it through `onSave` and `onRestore`. By contrast, the Gallery explicitly serializes its `UiRuntime` and widget runtime state alongside its model in `examples/gallery/src/state_codec.clvr`.

### Input events and consumption

At the start of each frame, `src/core/ui/frame_input.clvr` folds incoming wire events into `FrameInput` and updates hover, active, focus, and pointer coordinates. Widgets query state through `Ui` methods in `src/core/ui/context.clvr`:

- **Pointer and hover.** `pointerX()`, `pointerY()`, `pointerButtons()`, `isHovered(nodeId)`, `isPointerOver(nodeId, bounds)`, `isActive(nodeId)`, and `isSubtreeUnderPointer(nodeId)`.
- **Keyboard and activation.** `activationKeyPressed()`, `lastInputWasKeyboard()`, and key or modifier constants (`KEY_TAB`, `KEY_ENTER`, `KEY_SPACE`, `KEY_ESCAPE`, `MOD_CONTROL`, `MOD_SHIFT`, `MOD_ALT`, `MOD_META`).
- **IME and text composition.** `claimIme(rect)`, `isImeActive()`, `hasActiveImePreedit()`, `syncImePreedit(nodeId, active)`, and `syncNativeTextComposing(nodeId, focused)`.
- **Consumption flags.** Call `markKeyConsumed()`, `markPointerConsumed()`, or `markScrollConsumed()` when a widget handles an event so outer containers do not act on it twice.

## Focus and accessibility

- **Focus registration and navigation.** Focusable widgets call `registerFocusable(nodeId, disabled)` during layout, which appends enabled IDs to `focusOrder`. Query focus with `isFocused(nodeId)`, `isFocusVisible(nodeId)`, `isFocusWithin(nodeId)`, and `isPrevFocusWithin(nodeId)`. Move focus programmatically with `setFocus`, `requestFocus`, or `requestFocusVisible`.
- **Focus scopes.** Call `beginFocusScope()` before a dialog, menu, or composite control to obtain a `FocusScopeMark`. Use `wrapFocusScopeTab(scope, reverse)` to trap `Tab` and `Shift+Tab` inside the scope, or `reorderFocusScope(scope, orderedIds)` to override traversal order.
- **Accessibility tree.** Widgets emit semantic nodes via `pushA11yNode(nodeId, role, flags, bounds, label, value)` and nest children with `withA11yParent(nodeId) { ... }`. Assistive technology actions arrive in input frames and are queried with `hasA11yAction(nodeId, action)`, `a11yStepDirection(nodeId)`, and `a11yNumericValue(nodeId)`.
- **Platform adapters.** At frame end, the engine encodes an accessibility diff stream. On Linux, native shells apply those diffs to AccessKit over AT-SPI. Experimental desktop adapters are partial: Windows currently provides a placeholder UIA root without live fragment-tree exposure yet (`native/cuju-windows/src/accessibility.rs`), and macOS maintains an in-process AccessKit mirror with VoiceOver notifications while full native `NSAccessibility` tree wiring is pending (`native/cuju-macos/src/accessibility.rs`). Experimental iOS and Android shells provide platform adapters as well. The Web runtime maps accessibility diffs to ARIA attributes on the corresponding DOM nodes.

## Internationalization and theming

### Internationalization (`cuju.i18n`)

`cuju-i18n/` provides package `cuju.i18n`, a thin bridge between `cuju` and the external `clever-i18n` package (`i18n`).

- **Locale state and negotiation.** `i18nStateFromTag("ar-EG")` parses BCP-47 tags into an `I18nState` holding the canonical tag, `TextDirection`, `forceLtr`, and `localeVersion`. `I18nContext` and `negotiateLocaleTag` pick the best matching locale from an app's supported list.
- **Applying locales to `Ui` and `UiRuntime`.** Call `applyI18nToRuntime`, `applyLocaleTagToRuntime`, `ui.setLocale(tag)`, or `ui.withLocale(tag) { ... }` to update `SystemEnv` (`localeTag`, `localeVersion`, and `isRtl`). Use `ui.withDirection(rtl) { ... }` or `ui.withForceLtr { ... }` to override text and layout direction for a subtree.
- **Bidi isolation and formatting.** `bidiIsolateText`, `bidiIsolateLtr`, `bidiIsolateRtl`, and `bidiIsolateIfRtl` wrap embedded text in UAX #9 isolates. `cuju.i18n` also re-exports `BasicFormatter` and `L10nFormatter` for locale-aware numbers and dates.
- **Build-time catalog generation.** Enable `[i18n] enabled = true` in `cuju.toml` to run the `clever-i18n` generator on `locales/` during `cuju build`, `cuju dev`, and `cuju test`.

### Light, dark, and high-contrast themes

Apps default to `CujuThemeMode.System`, which follows the operating system or browser theme dynamically. Inside a view, read the current mode with `themeMode()`, switch it for the frame with `setThemeMode(mode)`, or scope a subtree with `withTheme(ThemeMode.Dark) { ... }`. `ThemeMode` supports `ThemeMode.Light`, `ThemeMode.Dark`, and `ThemeMode.HighContrast`. See [Native build](native-build.md#light-and-dark-themes) for `cuju.toml` and `CUJU_DARK_MODE` overrides.

## Painting and three-tier memoization

### Drawing API

Custom controls paint through `Ui` methods in `src/core/ui/paint.clvr` and `src/core/ui/text.clvr`. Both the GPU scene and PaintSink backends consume the same calls:

- **Shapes and borders.** `paintQuad`, `paintQuadEdges`, `paintShadow`, `paintUnderline`, and `paintFocusRing`.
- **Text.** `measureText`, `paintText`, `truncateText`, and `paintTextClipped`.
- **Images and vector paths.** `paintImage` and `paintVectorPath` (takes an SVG path payload and tessellated `PathVertexCmd` vertices).
- **Clipping and native text inputs.** Pair `pushClip(bounds, radius)` with `popClip(guard)`. Call `placeNativeTextField(...)` so the Web `DomPaintSink` positions a real `<input>` or `<textarea>` in PaintSink mode.

### Three-tier retained reuse

Cuju reduces per-frame work with three fallback tiers:

1. **Tier 1, memo replay.** Wrap stable subtrees in `memo(id, propertiesEqual, propertiesHash) { ... }` (`src/core/ui/memo.clvr`). When `propertiesEqual` is `true` and the memo snapshot matches the current `environmentEpoch`, `themeMode`, `isRtl`, `localeVersion`, `scrollBarMode`, bounds, clip state, active interaction state, and touched `SlotTable` digest, Cuju skips the body and replays the previous GPU primitive span or emits a PaintSink `RetainNode`. Leaf controls use `paintLeaf` and `tryReuseLeaf` (`src/core/ui/memo_leaf.clvr`) for the same replay path.
2. **Tier 2, in-place appearance patch.** When a leaf widget's geometry and content stay unchanged but its appearance hash changes (for example hover or focus colors on a `button`), `decideLeafUpdate` selects patching. `patchLeafQuadAndTextGpu` updates the colors and border attributes of the previous primitives in place and records exact damage rectangles.
3. **Tier 3, full rebuild.** When topology, layout constraints, environment epoch, or slot inputs change, the subtree runs full measure, arrange, and paint, then stores a fresh `MemoEntry` or `UiMemoSnap` for the next frame.

You can disable individual tiers during debugging with `cuju dev --disable-memo` (`CUJU_DISABLE_MEMO=1`, render-mode bit `0x100`) or `cuju dev --disable-patch` (`CUJU_DISABLE_PATCH=1`, render-mode bit `0x200`).
