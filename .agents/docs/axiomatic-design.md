# Cuju Axiomatic Design Baseline

This document records the L1–L2 MIT Axiomatic Design baseline for `cuju`: functional requirements (FRs), hard constraints (Cs), design parameters (DPs), lower-triangular dependency matrices, explicit layer boundaries, known P1 backlog items, and code review gate rules.

## 1. Hard Constraints (Cs)

| ID | Constraint | Verification / Enforcement |
|---|---|---|
| **C1** | **Deterministic, memory-safe, zero-UB CleverLang core**: All UI state transitions, layout, and codecs run in CleverLang with checked arithmetic, second-class borrows, zero ambient authority, and machine-checked `law`s where applicable. | `clever check`, `clever checks --input` (`0 sites`), `clever prove`, `clever gate` |
| **C2** | **Single Source of Truth (SSOT) wire protocol & cross-language tables**: All cross-package / cross-language wire opcodes, POD struct layouts & software-renderer `*_STRIDE` word counts, `RENDER_MODE_MASK`/`RENDER_FLAG_*`, `KEY_*`/`MOD_*` (plus host `VK_*`/`DOM_KEY_*`), `A11Y_ROLE_*`/`A11Y_FLAG_*`/`A11Y_ACTION_*` & `a11y_role_name`, `PathFillRule`, `LayerComposite` flags (including WGSL `LAYER_FLAG_*`), `OpenPopup` placement sides/bitfield layout/flags (`POPUP_PLACEMENT_*`), `ImageDecodeKind`, `TEXT_FIELD_FLAG_*`, `NativeTextEventKind` (`NATIVE_TEXT_EVENT_*`), `DrawGlyphSpan` `GLYPH_SPAN_FLAG_*`/`GLYPH_FONT_ID_*`, `CJNT` system notification wire constants & enums, `WindowActionKind`, `AssetKind`, `TASK_ID_*`, `VIRTUAL_FONT_TEX_*` sentinels, `PrimRank` draw-order ranks, font metrics, canonical RTL locale tables, and `cuju-wayland` / `cuju-testing` Clever wire constants (`csd.clvr`, `popup.clvr`, `headless/popup.clvr`, `headless/text_field.clvr`, `inspector/a11y.clvr`, `ui_dsl/query.clvr`) are governed by `protocol/schema.toml` and `cuju-platform` types and enforced across Clever, Rust, WGSL, and Web by `native/cuju-platform/tests/protocol_parity.rs`, per-platform crate schema parity tests (`cuju-wayland`, `cuju-windows`, `cuju-macos`, `cuju-ios`, `cuju-android`), `cuju-testing` parity tests, and `web/tests/protocol_parity.test.mjs` (with cross-OS host ABI contracts enforced by `cuju-host-abi`). | `cargo test -p cuju-platform --test protocol_parity`, `cargo test -p cuju-wayland`, `cargo test -p cuju-windows`, `cargo test -p cuju-macos`, `cargo test -p cuju-ios`, `cargo test -p cuju-android`, `cargo test -p cuju-testing --lib headless`, `cargo test -p cuju-host-abi`, `node --test web/tests/protocol_parity.test.mjs` |
| **C3** | **Dual presentation & Fast == Naive parity**: Every core widget and primitive must support both `GpuScene` (native GPU) and `PaintSink` (DOM/Web) backends, and retained `uiStepFast` must draw what `uiStepNaive` draws. Damage rectangles are presentation metadata, checked separately from drawing: a `uiStepNaive` frame is a full redraw (`FRAME_FLAG_FULL_REDRAW`) without damage rectangles; a retained frame with damage rectangles is a partial redraw whose rectangles, presented over the previous frame, give the pixels of a full redraw; a retained frame without them is a full redraw or draws exactly what the previous frame drew. | `tests/primitives_extra_smoke.clvr`; `tests/memo_deps_smoke.clvr`, `tests/drag_drop_memo_smoke.clvr`, `tests/text_parity_smoke.clvr` (drawing parity with `sceneStreamsDrawEqual`, which validates both stream lengths and ignores only the damage rectangles, plus the damage-metadata rules above); `cargo test -p cuju-testing --lib retained_damage_pixels` (scope in §5 item 4) |
| **C4** | **Zero-heap pure `core.foundation` leaf**: `src/core/foundation/` remains allocation-free pure scalar/geometry/hash math compatible with direct WASM compilation (`--wasm-route direct`). | `clever gate src/core/foundation/math.clvr --wasm-route direct`, `clever gate src/core/foundation/id.clvr --wasm-route direct` |
| **C5** | **Minimal native dependency footprint**: Native host crates never pull heavyweight GUI/runtime frameworks (`winit`, `wgpu`, `x11`, `xcb`, `tokio`, `zeno`; `naga` build-only in WGSL translation crates `cuju-vulkan`, `cuju-windows`, `cuju-macos`, `cuju-ios`). | `cargo tree -e normal` dependency guard across all 5 OS targets |
| **C6** | **Source-compatible public facade**: `cuju.*` (`src/lib.clvr`) and `cuju.core.*` (`src/core/core.clvr`) remain stable for downstream design systems (`cuju-fluent`) and applications (`fluent-combo`). `src/core/ui/ui.clvr` no longer exports `self.core.ui.smoke.*` (eliminating `core -> headless`); pre-existing standalone `*Smoke` functions in other `core` submodules are tracked under Known P1 Backlog. | Downstream `clever check` on `cuju-fluent` and `fluent-combo` |
| **C7** | **Single-binary-first native builds with a host-artifact SSOT**: On Linux, `cuju build` (`native` / `linux`, including the `build_linux.sh` staged from other hosts), `cuju dev --headless`, and `cuju dev --hot-reload=false` statically link `libcuju_host.a` into one executable (ordered `--link`: `libm.so.6` -> `libcuju_host.a` -> `libwayland-client.so.0` / `libwayland-cursor.so.0` / `libxkbcommon.so.0` -> `libm.so.6`; every `--link` is a real file because Clever hashes it with `IO.FS.readBinFile`) and never ship or load `libcuju_host.so` (`BuildSummary.host_library == None`, no `CUJU_HOST_LIB`). The only exception is interactive hot reload (`libcuju_host_bridge.a` + `libcuju_host.so` via `CUJU_HOST_LIB` for millisecond relinks). Every host artifact filename and override variable (`CUJU_HOST_STATIC_LIB`, `CUJU_HOST_LIB`, `CUJU_HOST_BRIDGE_LIB`) comes from `cuju-host-abi`; `cuju-cli` resolves all three through one parameterized `HostArtifact` lookup. | `cargo test -p cuju-host-abi`, `cargo test -p cuju-cli` (`native_e2e`: `host_library == None`, no `libcuju_host.so` in the output or in `ldd`, the executable alone in an empty directory runs headless) |
| **C8** | **Host libraries never compile an example app; measured build profiles**: `cuju-runner`'s `static-app` feature (on by default, forwarding to `cuju-abi/static-app` and `cuju-testing/static-app`) serves only its own binary and the Gallery tests. Every library consumer depends on `cuju-runner` with `default-features = false` (set once in `[workspace.dependencies]`), so `cargo build -p cuju-host` and every path dependency on `cuju-host` never run the Gallery through `clever c` / `cc`; without the feature, a run that needs the static app fails with `RunnerError::StaticAppNotLinked`. `cuju-clever-build` runs `clever c --cache` and `clever rust` concurrently and reports every failed invocation. The release profile is thin LTO, one codegen unit, `opt-level = 3`, `panic = "unwind"`, with `opt-level = "s"` only for a short, commented list of crates shown to be off every per-frame, per-input-event, text, image-decode and engine path (zbus and the AT-SPI bridge), so a crate left off the list costs bytes, never speed. | `cargo test -p cuju-host dependency_feature_guard` (`cargo tree -i cuju-abi -e features` has no `static-app`), `cargo test -p cuju-runner --no-default-features static_app_unavailable`, `cargo test -p cuju-clever-build` (byte-identical C with and without the cache; a second checkout of the same sources hits the source level; both failures reported) |

## 2. L1 Architecture (Repository-Level FR–DP Mapping)

| FR | Functional Requirement | DP | Design Parameter (Owner Module / Path) |
|---|---|---|---|
| **FR1** | Define canonical cross-language wire protocol, POD layouts, and key/modifier constants | **DP1** | `protocol/schema.toml` & `src/core/protocol/` |
| **FR2** | Execute deterministic frame lifecycle, layout, dual-backend rendering, retained arena/memo/a11y, pure text algorithms, core `Ui` primitives, and core text widgets | **DP2** | `src/core/` (`cuju.core`) |
| **FR3** | Provide design-system-agnostic interaction state machines, versioned design-token & system-environment slots, and virtualized collection helpers | **DP3** | `src/headless/` (`cuju.headless`) |
| **FR4** | Supply optional baseline visual controls for quick apps and reference smokes | **DP4** | `src/basic/` (`cuju.basic`) |
| **FR5** | Host application main-loop bridge, async effect codecs, desktop drag-and-drop, and ABI entrypoints | **DP5** | `src/app/` (`cuju.app`) |
| **FR6** | Present frames and capture OS/browser input across native (Linux Wayland/Vulkan, Windows Win32/D3D11, macOS AppKit/Metal, Android JNI/Vulkan, iOS UIKit/Metal) and Web (WASM/WebGPU/WebGL2/Canvas2D/DOM) runtimes, plus cross-platform CLI packaging & diagnostics | **DP6** | `native/`, `shaders/`, `web/` |
| **FR7** | Bridge BCP-47 locale negotiation, BiDi isolates, and localized formatting onto Cuju `UiRuntime`/`Ui` without duplicating `clever-i18n` logic or leaking `SlotTable` internals | **DP7** | `cuju-i18n/` (`cuju.i18n`) |

### L1 Dependency Matrix (Lower-Triangular, Decoupled)

Row depends on Column (`X` = primary diagonal DP, `x` = allowed one-way downward dependency, `.` = no dependency):

| FR \ DP | DP1 (`protocol/schema`) | DP2 (`src/core`) | DP3 (`src/headless`) | DP4 (`src/basic`) | DP5 (`src/app`) | DP6 (`native`/`web`) | DP7 (`cuju-i18n`) |
|---|:---:|:---:|:---:|:---:|:---:|:---:|:---:|
| **FR1** Protocol & Keys | **X** | . | . | . | . | . | . |
| **FR2** Core UI Engine | x | **X** | . | . | . | . | . |
| **FR3** Headless & Design System | x | x | **X** | . | . | . | . |
| **FR4** Basic Controls | x | x | x | **X** | . | . | . |
| **FR5** App Shell & Effects | x | x | . | . | **X** | . | . |
| **FR6** Native & Web Hosts | x | . | . | . | x | **X** | . |
| **FR7** Internationalization Bridge | . | x | x | . | . | . | **X** |

Key L1 decoupling invariants:
- `src/core/` has **zero** imports of `self.headless.*`, `self.basic.*`, or `self.app.*`.
- `src/core/ui/ui.clvr` does **not** re-export `self.core.ui.smoke.*`, `self.core.ui.scrollbar.*`, or `self.core.ui.container.*`; integration smokes that combine `core` + `headless` live in `tests/` (e.g., `tests/primitives_extra_smoke.clvr`).
- `src/headless/` imports only `self.core.*` (and `self.headless.*` / `std.*`), with **zero** direct `self.core.ui.*` / `self.core.ui.container.*` `internal` helper imports.
- `src/app/` depends only on `self.core.*` (and `self.app.*`), never on `basic` or downstream design kits.
- `cuju-i18n/` depends strictly one-way on `cuju.core.*`, `cuju.headless.*`, and external `clever-i18n` (`i18n.*`); it writes runtime environment state exclusively through `uiRuntimeSystemEnv` / `uiRuntimeSetSystemEnv` (`SlotKind.DesignToken`) and exposes pure `&Ui` reads (`readLocaleTag`, `readI18nState`, `localeTag`, `i18nState`).

## 3. L2 Architecture (`src/core/` Internal FR–DP Mapping)

| L2 FR | Functional Requirement | L2 DP | Module (`src/core/<mod>`) |
|---|---|---|---|
| **FR2.1** | Pure scalar math, geometry, rects, color conversions, motion curves, `NODE_NONE`, and 64-bit hash mixing | **DP2.1** | `foundation` |
| **FR2.2** | Wire TLV codecs, POD scene/input/paint/platform/a11y records, and canonical `KEY_*` / `MOD_*` constants | **DP2.2** | `protocol` |
| **FR2.3** | Pure box, flex, wrap, grid, scroll, and positioned layout solvers | **DP2.3** | `layout` |
| **FR2.4** | Dual-backend presentation (`GpuScene`, `PaintSink`, `PresentationTarget`), vector paths, damage rects, and text runs | **DP2.4** | `render` |
| **FR2.5** | Retained `UiArena`, `IdStack`, `SlotTable`, memo/patch tables, and `A11yTree` diff engine | **DP2.5** | `tree` |
| **FR2.6** | Pure Unicode (UTF-8, grapheme, BiDi, line-break, glyph advance) and pure text-editing data structures (`TextDocument`, `TextEditState`) | **DP2.6** | `text` (`unicode`, `edit`) |
| **FR2.7** | Stateful `Ui` / `UiRuntime` frame orchestration, containers, scrollbars, focus/input/IME/popup/slot APIs | **DP2.7** | `ui` (`container`, `scrollbar`) |
| **FR2.8** | Core `impl Ui` multi-line text-area and rich-text widgets built strictly on top of `core.ui` | **DP2.8** | `text_area`, `rich_text` |

### L2 `src/core/` Dependency Matrix (Strictly Lower-Triangular)

| L2 FR \ DP | foundation | protocol | layout | render | tree | text | ui | text_area / rich_text |
|---|:---:|:---:|:---:|:---:|:---:|:---:|:---:|:---:|
| **FR2.1** `foundation` | **X** | . | . | . | . | . | . | . |
| **FR2.2** `protocol` | x | **X** | . | . | . | . | . | . |
| **FR2.3** `layout` | x | . | **X** | . | . | . | . | . |
| **FR2.4** `render` | x | x | . | **X** | . | . | . | . |
| **FR2.5** `tree` | x | x | x | x | **X** | . | . | . |
| **FR2.6** `text` (`unicode`, `edit`) | x | x | . | . | . | **X** | . | . |
| **FR2.7** `ui` (`container`, `scrollbar`) | x | x | x | x | x | x | **X** | . |
| **FR2.8** `text_area`, `rich_text` | x | x | . | x | x | x | x | **X** |

Key L2 & L3 decoupling invariants:
- `core.render` has **zero** imports of `self.core.tree.*` (`NODE_NONE`, `FNV1A_*`, `FOLDHASH_*`, `foldHash64`, `widgetIdMixU64/Key/Index` live in `src/core/foundation/id.clvr` and are re-exported from `core.tree.arena` for backward compatibility).
- `core.text` (`unicode`, `edit`) has **zero** imports of `self.core.ui.*` or `self.core.tree.*`.
- Strict L3 `core.ui` acyclicity (`core.ui` -> `core.ui.scrollbar` -> `core.ui.container`):
  - `src/core/ui/` (base `core.ui`, including shared scroll-state & keyboard-scroll query primitives in `src/core/ui/scroll_state.clvr`) has **zero** imports of `self.core.ui.scrollbar.*`, `self.core.ui.container.*`, or `self.core.ui.smoke.*`.
  - `src/core/ui/scrollbar/` imports downward only (`self.core.ui.*` and lower layers), with **zero** imports of `self.core.ui.container.*`.
  - `src/core/ui/container/` imports downward only (`self.core.ui.*`, `self.core.ui.scrollbar.*`, and lower layers).
  - `src/core/core.clvr` re-exports `self.core.ui.*`, `self.core.ui.scrollbar.*`, and `self.core.ui.container.*` so `cuju.core.*` and `cuju.*` remain 100% source-compatible with zero module cycles across the entire `src/` tree.
- `core.text_area` and `core.rich_text` sit as siblings of `core.ui` (`src/core/text_area/`, `src/core/rich_text/`) and depend one-way on `self.core.ui.*` / `self.core.ui.scrollbar.*` / `self.core.ui.container.*`; `src/core/ui/ui.clvr` does **not** import them, while `src/core/core.clvr` re-exports them so `cuju.core.*` and `cuju.*` remain 100% source-compatible with zero `ui <-> text_area` / `ui <-> rich_text` cycle.
- `KEY_*` and `MOD_*` live in `src/core/protocol/keys.clvr` (CleverLang core SSOT, machine-checked against `protocol/schema.toml`) and are re-exported via `src/core/ui/input.clvr` for source compatibility.

## 4. Explicit Layer Boundaries & Contracts

1. **No cross-layer white-box state mutation (`uiPut`, `this.st`, `this.scene`, `this.slotTable`, `this.idStack`, `this.arena`, `this.containerStack`)**:
   - `uiPut` and `uiTake` are private to `src/core/ui/`. Higher layers (`headless`, `basic`, `app`, and downstream kits) **must not** call `uiPut`, mutate `UiState`/`UiArena`/`IdStack`/`containerStack` fields directly, or reach into `this.scene` / `this.slotTable`.
   - Use explicit `Ui` contract APIs instead:
     - Scene, clipping & layout queries: `beginSceneSpan`, `endSceneSpan`, `pushClip`, `popClip`, `snapRect`, `currentScale`, `viewportWidth`, `viewportHeight`, `arenaNodeCount`, `lastMeasuredChildSize`, `previousVisibleRect`
     - Slots & scopes: `hasSlot`, `hasSlotOfKind`, `slotLastSeenFrame`, `withSlotBytes`, `withSlotBytesOfKind`, `peekSlotBytes`, `peekSlotBytesOfKind`, `saveSlotSnapshot` (returns `SavedSlot(val previous: SlotSnapshot?)`), `restoreSlotSnapshot`, `withTemporarySlot`, `putSlot`, `putUntrackedSlotBytes`, `touchSlot`, `touchSlotIfPresent`, `touchUntrackedSlot`, `removeSlot`
     - Environment & lifecycle: `frameId`, `themeMode`, `accentRgba8`, `advanceEnvironmentEpoch`, `withScopedEnvironmentEpoch`, `applySystemEnvironment`, `withScopedSystemEnvironment`, `forceFullRebuildThisFrame`, `pushIdTag`, `popId`, `markCurrentContainerInteractive`, `hasA11yAction`, `consumeA11yAction`, `a11yStepDirection` (pure read returning `I32?`), `a11yNumericValue` (pure read returning `F32?`); on `UiRuntime`: `effectiveScale`, `hasSlotOfKind`, `withSlotBytesOfKind`, `putSlot`, `touchSlot`, `applySystemEnvironment`
     - Focus scopes: `beginFocusScope`, `wrapFocusScopeTab`, `reorderFocusScope` — `reorderFocusScope` is decoupled from memo focus replay (`UiMemoSnap` owns its captured `focusIds` at subtree end rather than indexing into `previousFocusOrder`, preserving `uiStepFast == uiStepNaive` for both outer and inner focus reorders).
     - Popup & overlay lifecycle: `openPopupId`, `prevOpenPopupId`, `clearOpenPopup`, `dismissPopupState`, `beginOverlay`, `endOverlay`, `beginOverlayContainer`, `endOverlayContainer`, `noteOpenPopup`, `enterPopupScope`, `leavePopupScope`, `takePopupHold`, `holdPopup`, `isPopupWithin`, `isPointerInPopup`, `isFocusInPopup`, `isBehindModal`, `hideDismissedPopup`
     - Native & GPU IME composition: `hasActiveImePreedit` (pure read), `isImeActive` (pure read), `isNativeTextComposing` (pure read), `syncNativeTextComposing` (explicit frame update), `imePreedit` (pure read), and `syncImePreedit` (explicit frame update) — never mirror internal slot salts or read `ui.st.*` across packages.
     - Collections & virtualized viewports (`cuju.headless`, `src/headless/collections/viewport.clvr`): `CollectionViewport`, `collectionViewport`, `collectionTakesWheel`, and `collectionWheelOffset` provide the public viewport geometry and wheel-scrolling contract for `basic` controls and downstream kits.

2. **Pure reads vs. explicit mutation & strict `SlotKind.DesignToken` policy**:
   - Query/read functions take `&this` / `&Ui` and **must never** silently call `touchSlot`, `putSlot`, `touchSystemEnv`, or mutate `clearColor` / `environmentEpoch`.
   - All design-system slots (token payloads, namespace version counters, `DESIGN_ENV_SLOT_ID`, and foreground colors) are stored and read strictly under `SlotKind.DesignToken` (exempt from the 64-frame `SlotTable` TTL sweep); slots of other kinds at the same id are ignored rather than coerced.
   - Specifically in `src/headless/design_system/` and `cuju-i18n/`:
     - Pure reads (`&this` / `&Ui` / `&UiRuntime`): `designTokenVersion`, `hasDesignToken`, `withDesignTokenSlotBytes` (zero-copy, strict `SlotKind.DesignToken`), `peekDesignTokenBytes`, `getDesignTokenBytes`, `systemEnv`, `readSystemEnv`, `uiRuntimeSystemEnv`, `UiRuntime.systemEnv`, `foregroundColor`; in `cuju-i18n`: `localeTag`, `readLocaleTag`, `i18nState`, `readI18nState` (and free functions `uiLocaleTag`, `uiReadLocaleTag`, `uiI18nState`, `uiReadI18nState`).
     - Explicit mutators (`&mut this` / `&mut UiRuntime`): `putDesignTokenBytes`, `withDesignTokenBytes`, `withDesignSlotBytes`, `touchDesignToken`, `touchDesignTokenVersion`, `setSystemEnv`, `withSystemEnv`, `touchSystemEnv`, `uiRuntimeSetSystemEnv`, `UiRuntime.setSystemEnv`, `setForegroundColors`; in `cuju-i18n`: `applyI18nToRuntime` / `applyLocaleTagToRuntime` delegate to `uiRuntimeSystemEnv` / `uiRuntimeSetSystemEnv` (`SlotKind.DesignToken`).

3. **Explicit types over magic sentinels**:
   - Prefer `T?` (`Option<T>`) and `enum` ADTs over magic negative numbers or dummy placeholder kinds at API boundaries (e.g., `SavedSlot(val previous: SlotSnapshot?)`; `NODE_NONE` is restricted to low-level arena/scene indices).

4. **No internal symbol leakage across layers**:
   - Higher layers (`headless`, `basic`, `app`, downstream packages) must not import `internal` helpers from lower layers (such as `uiSnapRect`, `uiConsumeA11yAction`, `prevVisibleRect`, `hlHasA11yAction`, `imageLoadingPayload`, `imageRequestId`). Either expose a cohesive public `Ui` method or keep unit tests of internals inside the owning module.

## 5. Known P1 Backlog (Intentionally Out of P0 Scope)

The following pre-existing items remain tracked for follow-up waves and are explicitly documented so this baseline reflects the repository state 100% accurately:
1. ~~**Internal `core.ui` submodule cycle**~~ *(Resolved: `src/core/ui/ui.clvr` no longer re-exports `core.ui.container.*` / `core.ui.scrollbar.*` — both are re-exported from `src/core/core.clvr` — and shared scroll-state / keyboard-scroll query primitives live in `src/core/ui/scroll_state.clvr`, establishing a strict acyclic L3 hierarchy `core.ui -> core.ui.scrollbar -> core.ui.container` with zero module cycles across `src/`.)*
2. **Pre-existing standalone `*Smoke` exports in `src/core/`**: While `src/core/ui/ui.clvr` no longer exports `core.ui.smoke.*`, other `core` submodules still export standalone smoke entrypoints (`mathSmoke`, `colorSmoke`, `protocolSmoke`, `layoutSmoke`, `sceneSmoke`, `pathSmoke`, `damageSmoke`, `paintSinkSmoke`, `atlasSmoke`, `arenaSmoke`, `memoSmoke`, `a11ySmoke`, `unicodeSmoke`, `textEditSmoke`, `richTextSmoke`, `richTextBoldSmoke`).
3. **Native host dependency on `cuju-testing`**: `native/cuju-runner` and `native/cuju-host` currently depend on `cuju-testing` in `native/Cargo.toml`.
4. ~~**Pre-existing `tests/text_parity_smoke.clvr` (`701`) failure**~~ *(Resolved: `701`, together with `121` from `tests/memo_deps_smoke.clvr` and `435` from `tests/drag_drop_memo_smoke.clvr`, was a raw-byte difference in damage metadata, not a drawing or rendering defect. The smokes compared whole scene streams, and a retained frame's partial damage rectangles differ by design from a full rebuild's empty list. All three smokes return `1` now: they compare drawing with `sceneStreamsDrawEqual` (`src/core/protocol/scene_codec.clvr`) and check the C3 damage-metadata rules separately. `native/cuju-testing/src/tests/retained_damage_pixels.rs` stages each smoke file in a temporary package with an appended `main` that runs its `*Scenarios` function and writes the GpuScene stream of every traced fast and naive step (the smoke files themselves have no `main` or I/O, so `clever checks --input` stays at 0 sites). It presents the fast frames in order on one `SoftwareRenderer` surface with `render_incremental` (partial redraw of the merged damage rectangles) and requires zero pixel difference from a full redraw of the naive frame, every pixel changed since the previous frame to lie inside the raw damage rectangles, and per smoke at least one partial redraw that changes pixels; as a negative control, that frame presented again with its damage replaced by one unchanged pixel must differ from the full redraw. Scope and limits: only these three scenarios; GpuScene mode only (the PaintSink runs of `text_parity_smoke` keep their byte and paint-op checks); the CPU `SoftwareRenderer` only, not the Vulkan, D3D11, Metal or Web presenters; scale 1, a fixed test clear color, and `MonospaceTextSystem` glyphs; the RTL frames of `text_parity_smoke`, which step only the fast path after the first frame, are not traced.)*
5. **Read-only `ui.st.*` / `ui.previousArena` accesses in `src/headless/`**: All white-box mutations and `internal` `core.ui` helper imports in `src/headless/` have been eliminated; remaining read-only field accesses (e.g., `this.st.pointerX` / `ui.previousArena`) can be migrated incrementally to `Ui` query methods.

*(Resolved: Wave 3 W3-B cross-language SSOT unification for `KEY_*`/`MOD_*`, `VIRTUAL_FONT_TEX_*`, `PrimRank`, and RTL tables is now governed by `protocol/schema.toml` and enforced by both `native/cuju-platform/tests/protocol_parity.rs` and `web/tests/protocol_parity.test.mjs` under C2. Also resolved: `cuju-i18n` `SlotTable` white-box contract drift and hidden read-path mutation are eliminated via `uiRuntimeSetSystemEnv` (`SlotKind.DesignToken`) and pure `&Ui` `readLocaleTag` / `readI18nState`.)*

## 6. Code Review Gate Rules

Flag a change as **blocking** if it introduces any of the following:
1. **Upper-triangular dependency**: Any import that violates the L1/L2 lower-triangular matrices or the L3 acyclic invariant (`core.ui -> core.ui.scrollbar -> core.ui.container`) above (e.g., `src/core/` importing `self.headless.*`, `src/core/render/` importing `self.core.tree.*`, `src/core/text/` importing `self.core.ui.*`, `src/core/ui/` importing `self.core.ui.scrollbar.*` / `self.core.ui.container.*` / `self.core.text_area.*` / `self.core.rich_text.*`, or `src/core/ui/scrollbar/` importing `self.core.ui.container.*`).
2. **White-box penetration**: Any new `uiPut`, direct mutation of `this.st` / `this.scene` / `this.slotTable` / `this.idStack` / `this.arena` / `this.containerStack`, or cross-layer `internal` import outside `src/core/ui/`.
3. **Hidden mutation in a read path**: Any `&this` / `get*` / `read*` / `peek*` / `*Version` query that writes or touches `SlotTable` or mutates `UiState`.
4. **Hand-mirrored protocol or key constants**: Any duplicated wire opcode, POD layout, slot salt, or `KEY_*`/`MOD_*` constant outside its canonical SSOT owner.
5. **Hand-mirrored host artifact names or a regressed single binary**: Any production-code `libcuju_host*` filename or `CUJU_HOST_*_LIB` variable spelled outside `cuju-host-abi`, a `-l<name>` (non-file) `--link` argument, a Linux standalone build that ships or loads `libcuju_host.so`, or a magic empty `PathBuf` / `String` standing in for "no host library" instead of `Option` / an enum (`NativeHostLinkage`, `PackageHostLinkage`).
6. **Unnecessary abstraction (Information Axiom violation)**: Introducing event buses, trait indirection, or redundant wrapper layers solely to chase a strict diagonal matrix when a simple one-way lower-triangular dependency suffices.
7. **An example app back in a host library, or an unmeasured profile change**: A library dependency on `cuju-runner` (or a feature that forwards `static-app`) that makes `cuju-host`'s graph enable `cuju-abi/static-app`, or a change to `native/Cargo.toml`'s release profile that lowers the default `opt-level = 3`, puts a crate at `"s"` without showing that it is off every hot path and saves a worthwhile amount, or switches `panic` away from `unwind`, without re-running the CPU benchmark and size measurements recorded in [`native-build.md`](../../docs/native-build.md) ([`zh/native-build.md`](../../docs/zh/native-build.md)).
