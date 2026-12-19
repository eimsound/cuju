# Cuju Release Verification (First Open-Source Preview)

> **Dated record (`d45ac77`, 2026-12-18). Superseded for commands.** §1–§6 are kept as historical evidence: their results, counts, line references and "Status at `d45ac77`" values were not re-run and do not describe later commits. Since then the tree gained `scripts/verify.sh`, `scripts/smoke.sh`, `scripts/install-clever.sh` and a CI workflow, a `cuju dev` that runs without `clever-hot-reload`, a README quickstart, license and notice files, `CONTRIBUTING.md`, `SECURITY.md` and [`platform-testing.md`](../../docs/platform-testing.md). The P1 work also landed in the tree. The three §3.3 smokes now compare drawing with `sceneStreamsDrawEqual` and check the damage metadata separately. `cuju-testing`'s `retained_damage_pixels` tests present the fast path's partial redraws and compare the pixels with a full redraw, and `.agents/docs/axiomatic-design.md` C3 and §5 item 4 were updated to match. §3.3 and the P1 status below still describe `d45ac77`. None of that is recorded here as a passing tag, a passing remote CI run or a publication. **For what to run now, use [§7 Current release checklist](#7-current-release-checklist).**

Maintainer assessment of `cuju` at **`d45ac77`** for a first open-source **preview**. It covers what each platform can honestly claim, what evidence exists, where docs disagree with source, and the gates still owed before a preview tag and a later **stable** release.

All results below are dated to `d45ac77` unless marked otherwise. **`dcaae4a`** (popup outside-press and RelativePanel fix) is a follow-up commit. The 19 integration smokes returned the same results there. The comparison experiment in §3.3 used that follow-up revision.

## 1. Baseline

| Item | Value |
|---|---|
| Commit | `d45ac77` (455 commits) |
| Toolchains | `clever 0.3.0` (cleverlang `4d595c5`, 2026-12-13); `rustc`/`cargo 1.99.1`; Node `v26.13.1`; Android NDK `27.2.12479018` |
| CI | **None.** No `.github/` or other pipeline config and no driver script. Every result here was a manual run. |
| Isolated run | `git archive d45ac77` into an empty directory, with a fresh `HOME`, preinstalled tools and a shared cargo cache. No sibling repos unless noted. |
| Local runs | Run in the maintainer's normal checkout with its sibling repos. Marked *local* below. |
| Logs | Log names below identify temporary local run records. Attach fresh logs to the release record in §6. |
| Not run | Fresh compiler/toolchain install; a strict (`CUJU_REQUIRE_*`) **full** workspace run; full `clever prove` sweep; Web E2E `fluent` suite; any Windows / macOS / Android / iOS device or emulator |

## 2. Platform Support

Test counts are `#[test]` attributes per crate, including cfg-gated tests.

| Platform | Code | Evidence found | Executed at `d45ac77` | Preview label |
|---|---|---|---|---|
| **Linux** (Wayland + Vulkan) | `cuju-wayland` (19), `cuju-vulkan` (52), `cuju-services` (71), runner, `cuju` CLI | §3.1: workspace tests, CLI workflow, live Gallery, strict Wayland/Vulkan crate reruns | Yes (§3.1) | **Supported** |
| **Web** (DOM) | `web/` ESM runtime, `cuju build --target web` | 11 Node test files; `web/tests/e2e_chromium.py` (suites `a11y`, `gallery`, `new`, `fluent`) | `npm` 102 pass; Chromium `a11y`/`gallery`/`new` pass with `--skip fluent` | **Supported** (`fluent` suite not run) |
| **Windows** (Win32 + D3D11) | `cuju-windows` (18 host tests) | Commit `c32b8a8` records a Gallery run on Windows 11 via D3D11. No written procedure found. | `cargo check --target x86_64-pc-windows-msvc` fails on Linux: the `cuju-platform` build script needs an MSVC-compatible C compiler | **Experimental** |
| **macOS** (AppKit + Metal) | `cuju-macos` (23) | Merged in `bf5e030`. No real-hardware result found in commit messages or docs after the merge. | `cargo check --target aarch64-apple-darwin` fails on Linux (needs the Apple SDK) | **Experimental** |
| **Android** (Vulkan) | `cuju-android` (13) | Device fixes in `ada7114`. No device list or procedure found. | `cargo ndk -P 26 -t arm64-v8a check -p cuju-android` and `-p cuju-host`: pass | **Experimental** |
| **iOS** (UIKit + Metal) | `cuju-ios` (16) | Device fixes in `ada7114`. No device list or procedure found. | `cargo check --target aarch64-apple-ios` fails on Linux (needs Xcode) | **Experimental** |

On Linux, the four non-Linux crates run only their OS-independent logic tests.

## 3. Evidence

### 3.1 Results at `d45ac77`

| Check | Where | Result |
|---|---|---|
| `cargo test --locked --manifest-path native/Cargo.toml --workspace --no-fail-fast` | isolated | **496 passed, 1 failed, 1 ignored.** The failure is the CLI E2E test (§3.2). |
| Same CLI E2E test, with `clever-hot-reload` and `cuju-host-bridge` supplied | isolated | pass |
| `cargo clippy --manifest-path native/Cargo.toml --workspace --all-targets -- -D warnings` | local | **fail**: `clippy::manual_div_ceil` at `native/cuju-platform/tests/protocol_parity.rs:2923` |
| `cargo test ... -p cuju-runner -- --ignored` (`gallery_hot_reload`) | local | pass |
| `cuju-wayland` and `cuju-vulkan` test binaries rerun directly with `CUJU_REQUIRE_WAYLAND=1 CUJU_REQUIRE_HEADLESS_SURFACE=1` in an active Wayland session | local | **19/19 and 52/52**, no skips. This was **not** a strict run of the full workspace. |
| `cuju-host-bridge` tests (crate is outside the workspace) | — | 7/7 pass |
| `cuju` CLI on Linux: `new` → `test --parity` → `dev --headless --frames 2` → `dev --hot-reload=false` (Wayland) → `build` → run the standalone binary | isolated | pass |
| `cuju dev` with default (interactive, hot-reload) settings | isolated | **fail** without `clever-hot-reload` |
| Live Gallery, `CUJU_AUTO_QUIT_MS=1000` on Wayland | isolated | pass |
| `npm --prefix web test` | isolated | 102 pass |
| `uv run --with playwright python web/tests/e2e_chromium.py --skip fluent` | isolated | `a11y`, `gallery`, `new` pass |
| `clever fmt --check` on all 406 `.clvr` files, including the standalone `web/tests/a11y_app.clvr` | — | pass |
| `clever check` on each of the 406 `.clvr` files | isolated / with sibling | **all 406 pass**: 327 in `src/`, `tests/`, `examples/` (`core-static.log`); 71 in `native/` (`embedded-checks.log`); the 7 `cuju-i18n/` files with sibling `clever-i18n` at `9899806`, and `web/tests/a11y_app.clvr` staged as `src/main.clvr` in a package (`optional-checks.log`) |
| `clever check` on `cuju-i18n` without the sibling | isolated | **fail** (`../../clever-i18n/runtime` is missing) |
| Clever smokes: 19 `tests/*.clvr` files and `gallerySmoke` | interpreter, plus native reruns of the three mismatches | **17 return `1`; 3 return other codes** (§3.3) |
| `clever gate src/core/foundation/{math,id}.clvr --wasm-route direct` | — | pass (0 `sorry`, 0 `axiom`) |
| Dependency guard: `cargo tree --locked --manifest-path native/Cargo.toml --workspace -e normal --target all`, plus `native/cuju-host-bridge/Cargo.toml` | — | zero matches for `winit\|wgpu\|x11\|xcb\|naga\|tokio\|zeno` |

`d45ac77` has 406 `.clvr` files: 296 in `src/`, 19 in `tests/`, 12 in `examples/`, 7 in `cuju-i18n/`, 71 in `native/`, and `web/tests/a11y_app.clvr`.

### 3.2 CLI E2E test needs external tools

`native/cuju-cli/src/tests/native_e2e.rs` skips step 4b (`clever-hot-reload --no-hot-reload`) without a message when the binary is not found. `assert_doctor_reports_project` (lines 635–653) still requires an **ok** doctor check for `clever-hot-reload`, `cuju-host-bridge`, `libcuju_host.so`, `libcuju_host.a`, `web-clang`, `wasm-ld` and `web-runtime`. A clean checkout therefore fails this test instead of skipping it. It passes once those tools are present. The tools are found as follows:

- `clever-hot-reload`: `CUJU_HOT_RELOAD_BIN`, then `../clever-hot-reload/build/clever-hot-reload`, then `PATH`, then `$HOME/dev/cl/clever-hot-reload/build/clever-hot-reload`.
- `cuju-host-bridge`: `CUJU_HOST_BRIDGE_LIB`, or a build of `native/cuju-host-bridge`.
- `libcuju_host.so` / `libcuju_host.a`: `CUJU_HOST_LIB` / `CUJU_HOST_STATIC_LIB`, or a `cuju-host` build under `native/target`.
- `wasm-ld`: `CLEVER_WASM_LD`, then `wasm-ld` (or `wasm-ld-18`/`-19`/`-20`) on `PATH` (Debian package `lld`).
- `web-clang`: a `clang` that can target `wasm32` (`CLEVER_CC` overrides it).

### 3.3 Smokes with codes other than `1`

The three smokes below return these codes both under `clever run` and as native binaries at `d45ac77`. Each process exits `0`, so a runner that checks only the exit status reports them as passing.

| Smoke | Code |
|---|---|
| `tests/memo_deps_smoke.clvr` `memoDepsSmoke` | `121` |
| `tests/drag_drop_memo_smoke.clvr` `dragDropMemoSmoke` | `435` |
| `tests/text_parity_smoke.clvr` `textParitySmoke` | `701` |

Each one compares the raw `GpuScene` bytes from `uiStepFast` and `uiStepNaive`. The two paths are expected to differ in their damage fields:

- `uiStepNaive` forces a full rebuild (`src/core/ui/step.clvr:62-83`).
- A full rebuild sets `isBoundary` (`src/core/ui/frame_begin.clvr:119`). `isBoundary` clears the damage rectangles (`src/core/render/target.clvr:1001`).
- The fast path can apply partial damage rectangles (`target.clvr:1050`).

**Diagnostic on `dcaae4a`** (same three codes there). Only the temporary test-scene comparison was changed: validate both lengths, ignore bytes 44..47 (the header's damage-rectangle count) and the trailing 16-byte damage rectangles. Framework code was left untouched. With that change, all three smokes return `1`.

So the recorded failures are differences in **raw bytes** (damage metadata). They are not evidence of a **drawing** difference, and they do not show rendering defects. What remains unproven is narrow: for **these three retained UI smoke scenarios**, nothing checks that presenting the fast path's partial damage gives the same pixels as a full redraw. Renderer-level partial-redraw parity is already covered with synthetic scenes, for example `native/cuju-vulkan/src/tests/damage.rs` (`damage_rect_partial_redraw_matches_full_redraw_byte_for_byte`) and `native/cuju-testing/src/tests/renderer_damage.rs` (`software_renderer_incremental_damage_redraw_matches_full_frame_zero_diff`).

`docs/axiomatic-design.md` C3 cites `memo_deps_smoke.clvr` as passing evidence, and its §5 item 4 describes `701` as a text parity discrepancy. Both need updating (P1).

### 3.4 What a green `cargo test --workspace` does not prove

- **Environment-dependent skips.**
  - The 5 live Wayland tests that call `has_wayland_session` (`native/cuju-wayland/src/tests/live.rs`) run whenever `WAYLAND_DISPLAY` is set. The 10 Vulkan tests behind `can_open_window` (`native/cuju-vulkan/src/tests/failure_*.rs`; two reach it through `check_resize_with_failed_wait`) run whenever the Vulkan loader offers `VK_EXT_headless_surface`. Both groups run regardless of any flag and skip only when that prerequisite is missing. `CUJU_REQUIRE_WAYLAND=1` and `CUJU_REQUIRE_HEADLESS_SURFACE=1` turn such a skip into a failure.
  - The 4 D-Bus restart tests behind `PrivateBus::start` (`native/cuju-services/src/effects/tests/notifications/restart.rs`) skip when `dbus-daemon` is not installed. No environment variable turns that skip into a failure.
  - The Wayland and Vulkan notices are `SKIPPED <test>: …`, written with `writeln!(io::stderr(), …)`. That bypasses libtest's output capture, so they always appear. The D-Bus notice is lowercase `skipped: dbus-daemon is not installed`, printed with `eprintln!`. libtest hides it for passing tests, so it appears only with `-- --nocapture`. Count both with a case-insensitive filter (originally an `awk` command in §5.1, now `count_skips` in `scripts/verify.sh`) that needs `skipped` followed by a space or `:` and not preceded by a letter, digit, `_` or `:`. That keeps out the test name `tests::paths::skipped_and_invalid_path_fills_…`.
- **Host prerequisites.** The non-windowed `cuju-vulkan` tests call `VulkanRenderer::new_headless().expect(…)`, so the run needs a Vulkan loader and driver. `npm --prefix web test` and the `cuju-cli` Web tests need `clang` with `wasm32` and `wasm-ld`.
- **External tools.** See §3.2.
- **Excluded crate.** `cuju-host-bridge` (7 tests) runs only with its own manifest.
- **Ignored test.** `cuju-runner` `gallery_hot_reload` runs only with `-- --ignored`.
- **Host-only coverage.** Only the OS-independent logic of the non-Linux crates runs (§2).
- **Out-of-tree inputs.** `cuju-i18n` needs a sibling `clever-i18n`. The Web E2E `fluent` suite needs a sibling `cuju-fluent`.

## 4. Documentation Drift

| Where | Claim | Source at `d45ac77` |
|---|---|---|
| `README.md` lines 8, 39 | "10-crate Rust 工作区" | 15 workspace members plus the excluded `cuju-host-bridge`. The tree omits `cuju-windows`, `cuju-macos`, `cuju-ios` and `cuju-android`. |
| `README.md` line 14 | `cuju-services` uses `zeno` | `zeno` is not in `Cargo.lock` or the normal dependency tree (§3.1) |
| `README.md` opening | Describes the "Linux 阶段" only | Five native targets and Web exist; there is no platform support statement |
| `.agents/docs/STATUS.md` §4–§5, §7 | Phase 2/3 shells live on `platform/*` branches pending device verification | Merged (`36855fa`, `bf5e030`, `6508003`, `a3f30d6`) |
| `docs/axiomatic-design.md` C3, §5 item 4 | `memo_deps_smoke.clvr` verifies Fast == Naive; `701` is a text parity failure | Raw-byte damage-metadata difference (§3.3) |

## 5. Acceptance Criteria

Status values are relative to the evidence in §3. Every gate must be re-run at the tag.

### 5.1 Preview (blocks the first public tag)

| ID | Criterion | Status at `d45ac77` |
|---|---|---|
| **P1** | Fast == Naive checks separate concerns. (a) Compare drawing primitives separately from damage metadata, keeping length validation. (b) For the three smokes in §3.3, add a check that the fast path's partial-damage redraw, applied to the previous frame, gives the same pixels as a full redraw. (c) Update C3 and §5 item 4 of `docs/axiomatic-design.md` to match. Until (a) lands, list the three codes as known and tracked. Do not describe them as rendering defects. | Open. Comparison-only diagnostic returns `1` on `dcaae4a`. |
| **P2** | One command runs every Clever smoke. It covers all 19 `tests/*.clvr` entries and `gallerySmoke`. This includes the non-exported `a11yActionsSmoke`, `a11yFocusSmoke` and `a11yNamesSmoke`, and `uiSmokePrimitivesExtra`, whose name does not follow `<file>Smoke`. A smoke passes only when it exits `0` **and** prints `1`. Run with bounded parallelism and a `timeout` per smoke. Allowlist the P1 codes explicitly until P1 lands. | Open (no runner) |
| **P3** | A Linux CI **core** job is green, from the repo root (commands in §7). | Open: no CI; clippy fails; the CLI E2E test needs external tools |
| **P4** | README carries a platform table matching §2. | Open |
| **P5** | The README and `STATUS.md` drift in §4 is fixed. | Open |
| **P6** | Chromium E2E passes at the tag: `--skip fluent`, or all suites if `cuju-fluent` ships with the preview. | Passed at `d45ac77` with `--skip fluent` |
| **P7** | A maintainer run in an active Wayland session with Vulkan passes at the tag. It runs the strict **full** workspace with zero skip notices, the ignored test and the live Gallery (commands in §7). | Partly done: strict crate reruns, the ignored test and the live Gallery passed; the strict full workspace was not run |

At `d45ac77` this section ended with three standalone shell scripts: the P3 core job, a P3 opt-in external job and the P7 run. They are superseded and not reproduced here. The P2 runner is now `scripts/smoke.sh`, the P3 core job and P7 are steps of `scripts/verify.sh`, and the remaining opt-in checks are listed in §7. The original scripts stay in git history (`git log -p -- docs/release-verification.md`).

**P3 core-job prerequisites** (still current; `scripts/verify.sh prereqs` checks them):

- Rust (`cargo`, `clippy`) and `clever 0.3.0` on `PATH`.
- Linux build packages: a C compiler, `pkg-config`, the `wayland-client`, `wayland-cursor` and `wayland-protocols` development files, and `wayland-scanner` (all used by `native/cuju-wayland/build.rs`). Install the `xkbcommon` development files, a Vulkan loader and a driver (§3.4), and `libfontconfig.so.1`. The scripts also use GNU `timeout`.
- Node `>=20` (`web/package.json`).
- `clang` that can target `wasm32`, and `wasm-ld`, both on `PATH`. `npm --prefix web test` (`web/tests/wasm_integration.test.mjs`) runs `clever`, `clang` and `wasm-ld` by exactly those names. The `cuju-cli` Web tests use the CLI's lookup, which also honours `CLEVER_CC` and `CLEVER_WASM_LD` and accepts `wasm-ld-18`/`-19`/`-20`. An override that satisfies the CLI therefore does not satisfy Node: put a `wasm-ld` on `PATH`.

### 5.2 Stable (later)

| ID | Criterion |
|---|---|
| **S1** | Native Windows and macOS CI runs the platform crate tests, `cuju build --target <os>`, and a headless or auto-quit launch of the starter app and Gallery. |
| **S2** | CI builds Android with `cargo ndk` (arm64-v8a and x86_64) and runs it on an emulator. CI builds iOS for the simulator and launches it. |
| **S3** | Each experimental platform has a written device smoke procedure (devices, OS versions, steps, pass criteria), with a result recorded every release. A platform becomes "supported" after two consecutive passing releases. |
| **S4** | A CI runner with Wayland and Vulkan (for example headless weston with llvmpipe) runs P7 in strict mode. `dbus-daemon` is installed. |
| **S5** | `-- --ignored` and the full Web E2E, including `fluent`, run at least nightly. |
| **S6** | A cached `clever prove` / `clever gate` sweep over `src/`, `cuju-i18n/` and `examples/` runs in CI with zero `sorry` / `axiom` and no relaxed checks. |
| **S7** | The P2 allowlist is empty, and the partial-redraw pixel check (P1b) covers the retained-update smokes. |
| **S8** | Cross-target `cargo check` is scripted for every target, including the C toolchain setup (NDK `CC`, an MSVC/`clang-cl` route, Apple SDK hosts). |

## 6. Verification Record

Before publishing, record for the tag: commit, date, toolchain versions, the CI run link (P3), and the P6 and P7 logs, each with pass/fail and skip-notice counts.

## 7. Current release checklist

This is the list to follow for a tag. It names the scripts that implement P2, P3 and P7 and records no results. Run everything from the repository root of a clean clone at the commit to be tagged, and file the outputs in the §6 record. Toolchain setup is in [`README.md`](../../README.md#quickstart). Day-to-day checks and the "do not run" rules are in [`CONTRIBUTING.md`](../../CONTRIBUTING.md).

1. **Core gate (P2, P3).** `scripts/verify.sh` runs the core steps `prereqs fmt check smoke deps clippy bridge test web` and stops at the first failure. `scripts/verify.sh --list` prints them. It needs no sibling repository, no display and no device.
   - `native/cuju-host-bridge` is outside the workspace: workspace commands never build or test it. The `bridge` step runs its tests, and `deps` checks its manifest as well as the workspace.
   - `scripts/smoke.sh` has no allowlist. The three §3.3 smokes (`memoDepsSmoke`, `dragDropMemoSmoke`, `textParitySmoke`) must print `1` like every other smoke. They now compare what the fast and naive paths draw with `sceneStreamsDrawEqual` (`src/core/protocol/scene_codec.clvr`). That check validates both stream lengths and ignores only the damage rectangles. The smokes check the damage metadata separately, by the rules in `.agents/docs/axiomatic-design.md` C3.
   - The `test` step also runs the pixel check for those three scenarios: `cargo test --locked --manifest-path native/Cargo.toml -p cuju-testing --lib retained_damage_pixels` runs it alone. It runs each smoke's scenarios through `clever run` in a temporary package and presents the fast frames in order with partial redraws on the CPU `SoftwareRenderer`. Each frame must give the pixels of a full redraw of the naive frame. Every changed pixel must lie inside the damage rectangles, and each scenario must include at least one partial redraw that changes pixels. A negative control with stale damage must give a mismatch. It does not cover the Vulkan, Direct3D 11, Metal or Web presenters. `.agents/docs/axiomatic-design.md` §5 item 4 lists the other limits.
   - In this core mode the `test` step counts skip notices and prints them, but does not fail on them. Tests skip when there is no `WAYLAND_DISPLAY` (live Wayland), no Vulkan `VK_EXT_headless_surface` (Vulkan window tests) or no `dbus-daemon` (D-Bus restart tests). Step 4b of the CLI end-to-end test also skips when `clever-hot-reload` is missing. `CUJU_VERIFY_REQUIRE_DBUS=1` turns the D-Bus skip into a failure.
   - `.github/workflows/ci.yml` runs the same steps on `ubuntu-24.04` with lavapipe and `dbus-daemon` installed. P3 needs the link to a green run of that workflow on the tagged commit. A local run does not replace it.
2. **Strict live run (P7).** This needs an active Wayland session, a Vulkan driver with `VK_EXT_headless_surface`, `dbus-daemon` and the external `clever-hot-reload` tool. The CLI finds it through `CUJU_HOT_RELOAD_BIN`, then `../clever-hot-reload/build/clever-hot-reload`, then `PATH`.

   ```sh
   CUJU_VERIFY_STRICT=1 scripts/verify.sh prereqs test ignored
   CUJU_AUTO_QUIT_MS=1000 timeout 300 cargo run --locked --manifest-path native/Cargo.toml -p cuju-runner
   ```

   `CUJU_VERIFY_STRICT=1` is the whole switch, so do not export any `CUJU_REQUIRE_*` variable by hand. With it, `prereqs` requires `WAYLAND_DISPLAY` and an installed `dbus-daemon`. The `test` step then exports `CUJU_REQUIRE_WAYLAND=1`, `CUJU_REQUIRE_HEADLESS_SURFACE=1` and `CUJU_REQUIRE_HOT_RELOAD=1` for its `cargo test` run. A missing Wayland session or headless surface fails its test. A missing `clever-hot-reload` fails the CLI end-to-end test with install guidance. The step also fails on any skip notice, which covers the D-Bus restart tests. The flags are exported inside the `test` step only, so a strict run must include `test`. `ignored` is opt-in and never part of the default run. It runs the slow full-Gallery hot-reload test `tests::gallery_hot_reload::full_gallery_hot_reload_e2e_preserves_state` in `cuju-runner`. The last command is the live Gallery.
3. **Opt-in external checks (P6 and the rest of P3).** Each needs a checkout or tool from outside this repository. [`CONTRIBUTING.md`](../../CONTRIBUTING.md#opt-in-integration-checks) lists what each one requires.
   - Chromium E2E (P6): build the debug CLI (`cargo build --locked --manifest-path native/Cargo.toml -p cuju-cli`). Then run `timeout 3600 uv run --with playwright python web/tests/e2e_chromium.py --skip fluent`. Drop `--skip fluent` when the sibling `cuju-fluent` and `cuju-icons-fluent` checkouts are present, or set `CUJU_FLUENT_GALLERY_DIR`. Record whether the summary says PASS or PARTIAL.
   - `cuju-i18n/`, with a sibling `../clever-i18n`: `git ls-files -z 'cuju-i18n/*.clvr' | xargs -0 -n 1 -P 2 timeout 900 clever check`.
   - `web/tests/a11y_app.clvr`, which `scripts/verify.sh check` leaves out because it is only valid as a package entry. Stage it as `src/main.clvr` of a package that depends on this checkout. Run the block below as it stands, from the repository root, in `bash` or `sh`. The subshell stops at the first failing command, a setup step included, and a `timeout` gives exit status `124`. The trap removes the staging directory and keeps the exit status. The subshell is the last command, so the block's exit status is the check's: only `0` is a pass. Do not attach `&&`, `||` or `if` to the subshell, and do not add a command after it, because the shell then ignores `set -e` inside it or reports the later command's status.

     ```sh
     (
       set -eu
       repo=$PWD
       stage=$(mktemp -d)
       trap 'status=$?; rm -rf -- "$stage"; exit "$status"' EXIT
       ln -s "$repo" "$stage/cuju"
       mkdir -p "$stage/a11y_app/src"
       cp "$repo/clever-toolchain" "$stage/a11y_app/"
       cp "$repo/web/tests/a11y_app.clvr" "$stage/a11y_app/src/main.clvr"
       printf '[package]\nname = "a11y_app"\n\n[deps]\ncuju = { path = "../cuju" }\n' >"$stage/a11y_app/clever.toml"
       timeout 900 clever check "$stage/a11y_app/src/main.clvr"
     )
     ```
4. **Experimental platforms.** These are outside the preview gate. Follow [`platform-testing.md`](../../docs/platform-testing.md) and record each run with its §7 template. They stay experimental until S3 is met.
5. **Licensing and notices.** Check that `LICENSE`, `NOTICE`, `LICENSES/` and [`THIRD-PARTY-NOTICES.md`](../../THIRD-PARTY-NOTICES.md) are current for the tagged tree (that file's §4 says how). The MIT license covers Cuju's own code only. Material listed in `THIRD-PARTY-NOTICES.md` keeps its own license, including the Fuju-derived WGSL shaders and generated/translated shader code (§1.1) and the Rust and Clever functions ported from Fuju (§1.5, all Apache-2.0), with `license = "MIT AND Apache-2.0"` on the seven affected crates (`cuju-vulkan`, `cuju-windows`, `cuju-macos`, `cuju-ios`, `cuju-testing`, `cuju-android`, `cuju-wayland`). Binaries also contain the material in its §3. The open provenance and licensing questions in [`release-distribution.md`](release-distribution.md) are the maintainer's to settle. This checklist does not settle them and is not legal advice.
6. **Record (§6).** Record the commit, the date, the `clever`, `rustc` and Node versions, and the CI run link. Add the logs of steps 2 and 3, each with pass/fail and the skip-notice count. For P1, record the results at the tag of the three §3.3 smokes in the `smoke` step and of the `retained_damage_pixels` tests in the `test` step. Do not copy them from another commit. Also record the state of the security reporting channel from step 7.
7. **Security reporting channel.** [`SECURITY.md`](../../SECURITY.md) names GitHub private vulnerability reporting on the official Cuju repository as the planned channel. The canonical repository URL is not decided yet, so nothing in this repository may say the channel is enabled before these checks are done. Once the public GitHub repository exists, a maintainer with admin rights does the following:
   - Enable private vulnerability reporting in the repository's settings, as described in [GitHub's guide to configuring private vulnerability reporting for a repository](https://docs.github.com/en/code-security/how-tos/report-and-fix-vulnerabilities/configure-vulnerability-reporting/configure-for-a-repository).
   - Open the repository's **Security** tab, choose **Advisories**, and check that **Report a vulnerability** appears and opens the private report form. Do not submit a report to test it.
   - Check the notification setup of each maintainer who handles reports. GitHub notifies only repository administrators and security managers about a new private report, and only those who have notifications enabled for the repository and watch it with **All Activity** or with **Custom** → **Security alerts**. For email, the **Watching** setting under **Subscriptions** in their account's notification settings must include **Email**. The same GitHub guide describes these settings.
   - Record the canonical repository URL in the §6 record. After that, update `SECURITY.md` in a separate change if it should link to the repository.

   Until all of this is done, record the channel as not available. `SECURITY.md` then forbids any public issue, pull request, discussion or commit, even to ask for a channel. It points reporters to an official private contact only if the maintainers have published one, with no details until a private channel is confirmed. Otherwise reporters hold the report until a channel is available. Do not add a contact to `SECURITY.md` that the maintainers have not published.
