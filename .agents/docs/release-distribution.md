# Cuju Release & Distribution Assessment (First Public Source Preview)

> **Dated record (`d45ac77`, 2026-12-18). Superseded where §8 says so.** §1–§7 describe the repository at `d45ac77` and are kept unchanged as historical evidence. Their counts, line numbers and "none found" results apply to that commit only. For example, L1–L2 (no license), D6's `$HOME/dev/cl` fallback, O1–O4 and O8 no longer match the current tree. [§8](#8-changes-since-d45ac77) lists what has changed, and current release commands are in [`release-verification.md` §7](release-verification.md#7-current-release-checklist). Nothing here records a settled provenance question, a passing tag or a publication.

Maintainer assessment of `cuju` at `main` `d45ac77` (2026-12-18) for a first public **source** preview. It covers licensing evidence, provenance, dependency availability and first-use documentation, and ends with prioritized acceptance criteria. It records repository facts and open questions only. It is **not legal advice** and draws no legal conclusions; every licensing decision is the maintainer's. Platform scope beyond the Linux Wayland/Vulkan path is assessed separately.

Priority legend: **P0** = blocker for a public preview; **P1** = recommended for the preview; **P2** = later.

## 1. Distribution Unit: Core vs Optional

The preview is this source repository. There is no package registry: `cuju new` writes a `path` dependency on a Cuju checkout (D10).

| Part | Paths | Class | Needs anything outside this repo? |
|---|---|---|---|
| Clever UI core (`cuju`) | `clever.toml`, `src/`, `protocol/schema.toml`, `shaders/wgsl/` | **Core** | Clever `0.3.0` |
| Native workspace + `cuju` CLI | `native/Cargo.toml` (15 members; bin `cuju` in `native/cuju-cli`) | **Core** | Rust, Clever, Linux system libraries (D4/D5) |
| Host bridge | `native/cuju-host-bridge/`: a 16th crate, **excluded** from the workspace, with its own `[workspace]`, `Cargo.lock` and profiles | Optional on Linux (hot reload); **required** by the Windows/macOS/Android/iOS packaging paths, which build it from their generated scripts | — |
| Example app | `examples/gallery/` | **Core** (first-use reference) | — |
| Web runtime and Web target | `web/` (no npm dependencies), `native/cuju-cli/src/web_build/` | Optional target | A wasm32-capable `clang` and `wasm-ld` to compile; Node `>=20` for `node --test` |
| Hot reload (`cuju dev` default) | `native/cuju-cli/src/commands/hot_reload.rs` + host bridge | **Optional, but on by default** | `clever-hot-reload` binary (separate repo) |
| i18n bridge | `cuju-i18n/` | Optional | `clever-i18n` (`cuju-i18n/clever.toml` path dep `../../clever-i18n/runtime`) |
| Windows / macOS / iOS / Android crates | `native/cuju-{windows,macos,ios,android}/` | Optional (separate assessment) | `fxc.exe`, `xcrun`, platform SDKs |
| Web E2E suites | `web/tests/e2e_*.py` | Test-only | Python + Playwright (`web/tests/e2e_support.py:20`) |

## 2. Licensing Evidence

| ID | Finding | Evidence |
|---|---|---|
| **L1** | No license, copying or notice file in the tree (937 tracked files). | `git ls-files \| rg -i 'licen\|copying\|notice'` → none |
| **L2** | No package declares a license: the 15 workspace members and the independent `native/cuju-host-bridge` manifest all have `license = None`; `web/package.json` has no `license` field (and `"private": true`). No SPDX headers. Because the bridge declares its own `[workspace]`, it cannot inherit `[workspace.package]` settings from `native/Cargo.toml` and needs its own fields. | `cargo metadata --offline --format-version 1 --manifest-path native/Cargo.toml`; same with `--manifest-path native/cuju-host-bridge/Cargo.toml`; `rg -n SPDX` → none |
| **L3** | Commit metadata shows a single author name (455 commits). Author metadata is not evidence of who holds the rights; that is for the maintainer to state. | `git log --format=%an \| sort \| uniq -c` |
| **L4** | One vendored third-party file carries its own copyright block (four holders) and an MIT-style permission notice asking that it be kept with copies; it is intact. | `native/cuju-wayland/protocols/ext-background-effect-v1.xml:3-26` |
| **L5** | `native/Cargo.lock` has 208 packages: 15 local workspace members + 193 crates.io packages, no `git` sources. Every registry package declares a license expression: 124 `MIT OR Apache-2.0` (any spelling), 14 three-way choices including MIT and Apache-2.0, 39 `MIT`, 4 `Unicode-3.0`, 1 `(MIT OR Apache-2.0) AND Unicode-3.0`, 3 `Zlib`, 2 `Apache-2.0`, 2 `BSD-3-Clause`, 2 `Unlicense OR MIT`, 1 `BSD-2-Clause`, 1 `ISC`. Counts cover every target in the lockfile. The bridge lockfile holds only `cuju-host-bridge` and `cuju-host-abi`. | `cargo metadata --offline` (per-package `source`, `license`); `rg -c 'source = "git' native/Cargo.lock` → 0 |
| **L6** | `cleverlang/NOTICE` states: the project is under Apache-2.0 WITH LLVM-exception; under the LLVM Exceptions, parts of the standard library or runtime that the compiler embeds in a compiled program may be redistributed in that program without carrying the license or notice; third-party material keeps its own license. It lists **simdutf** (MIT) tables used by the standard library's vector UTF-8 validator in `Clever/Prelude/text.clvr`, and says a program that compiles in that validator contains material under simdutf's MIT license. Whether Cuju's native or Wasm builds compile in that validator was not checked. | `cleverlang/NOTICE`, `cleverlang/LICENSE` |
| **L7** | Neither optional sibling repository (`clever-hot-reload` `a2f81bd`, `clever-i18n` `9899806`) has a root license file, and neither checkout has a git remote. `clever-i18n` tracks `fixtures/fluent-fixtures/LICENSE` and `NOTICE` (Apache-2.0, Mozilla Foundation) for a test fixture only. | `git -C <repo> ls-files \| rg -i 'licen\|notice'`; `git -C <repo> remote -v` → empty |

## 3. Asset & Code Provenance

| ID | Finding | Evidence |
|---|---|---|
| **A1** | No binary assets are tracked (fonts, images, icons, media). The only non-source data file is the protocol XML in L4. | `git ls-files \| rg -i '\.(ttf\|otf\|woff2?\|png\|jpe?g\|svg\|webp\|gif\|ico)$'` → none |
| **A2** | Fonts are resolved from the OS at runtime, never shipped: Linux `dlopen`s `libfontconfig.so.1`; Windows falls back to "Segoe UI" / "Arial"; Android parses the system catalogs `/system/etc/fonts.xml` and `font_fallback.xml` and loads files from the system font directories. | `native/cuju-services/src/fontconfig.rs:100`, `native/cuju-windows/src/text.rs:1103`, `native/cuju-android/src/fonts_xml.rs:1-20`, `native/cuju-android/src/text.rs:83` |
| **A3** | Shaders are authored once in `shaders/wgsl/` and translated at build time (`naga`, `fxc.exe`, `xcrun`); generated outputs are not tracked. | `native/cuju-{vulkan,windows,macos,ios}/build.rs` |
| **A4** | Unicode property tables are hand-maintained Clever source with no recorded Unicode version, UCD source files or generator. | `src/core/text/unicode/{bidi_data,grapheme_data,line_break_data}.clvr` |
| **A5** | Symbol/emoji advance data is measured "as fonts and their fallbacks draw them"; the measured fonts are not recorded. | `src/core/text/unicode/symbol_advance.clvr:3-4` |
| **A6** | **References** (verified): 29 lines in 19 tracked files outside `.agents/` name Fuju as a behavioral or parity reference (e.g. "matching `ClipRect` in `Fuju.wgsl`", "Fuju `GridView.OnKey` parity", "matching Fuju `WaylandClipboard`"), and `.agents/docs` cite local source paths in two Fuju repositories as reference material. Both repositories (`~/dev/Fuju/Fuju` `98ecbcf`, `~/dev/Fuju/Tryanks.Fuju.NativeWeb` `be51db8`) track a root `LICENSE` (Apache-2.0), `NOTICE` ("Copyright 2026 Tryanks") and `THIRD-PARTY-NOTICES`. `Fuju/Fuju` has a GitHub `origin` (public visibility not verified); NativeWeb has no remote. **Reuse** (not verified): whether any Cuju code, shader or data was translated or copied from either repository is not recorded anywhere. | `git grep -n -i fuju d45ac77 -- ':!.agents'`; e.g. `native/cuju-platform/src/scene/primitives.rs:31`, `src/headless/collections/grid_view_layout.clvr:146`, `native/cuju-wayland/src/clipboard.rs:17`; `.agents/docs/PLAN-PHASE0-1.md:76-78,101`, `.agents/docs/ROADMAP.md:16` |

## 4. Dependency Availability

| ID | Dependency | Needed for | How Cuju finds it | Availability | Class |
|---|---|---|---|---|---|
| **D1** | Clever toolchain, exactly `0.3.0` | All Clever checks and native builds (build scripts run `clever c` / `clever rust`) | `clever` on `PATH` or `CUJU_CLEVER_BIN` (`native/cuju-clever-build/src/clever_cmd.rs:25`); pin in `clever-toolchain` | A public upstream release page exists: <https://github.com/cleverlang/cleverlang/releases/tag/v0.3.0>. A fresh install from it has **not** been tested, and this repo gives no install instructions. | **Core** |
| **D2** | Rust toolchain | Native workspace, CLI, bridge | — | `edition = "2024"` and `if let … &&` let chains (e.g. `native/cuju-cli/src/commands/hot_reload.rs:20`) need a recent stable compiler (let chains stabilized in 1.88). No `rust-version`, no `rust-toolchain` file. | **Core** |
| **D3** | crates.io packages | Native workspace | `native/Cargo.lock` (tracked) | 193 registry packages; the other 15 of 208 are local members (L5) | **Core** |
| **D4** | Linux build tools/libraries: `pkg-config`, `wayland-client`, `wayland-cursor`, `xkbcommon` dev files, `wayland-protocols`, `wayland-scanner`, a C compiler | `cuju-wayland` / `cuju-abi` build scripts | `pkg-config`, `Command::new("wayland-scanner")`, `cc` | System packages; **not listed in any doc** | **Core** |
| **D5** | Linux runtime libraries: Vulkan loader, `libfontconfig.so.1`, `libwayland-*`, `libxkbcommon`, `libm` | Running a built app | `ash` dynamic loader; `dlopen`; `DT_NEEDED` | System packages; only the link-time set is documented (README 原生构建策略) | **Core** |
| **D6** | `clever-hot-reload` | Interactive `cuju dev` (default on: `native/cuju-cli/src/cli.rs:170`) | `CUJU_HOT_RELOAD_BIN` → `../clever-hot-reload/build/` → `PATH` → `$HOME/dev/cl/clever-hot-reload/build/` (`native/cuju-cli/src/commands/hot_reload.rs:17-66`) | Separate repo; no remote, no license (L7). The last fallback reflects the maintainer's machine layout. | Optional, **default-on** |
| **D7** | `clever-i18n` | `cuju-i18n` and the i18n code-generation hook | path dep `../../clever-i18n/runtime`; `[i18n].generator` / `CUJU_I18N_BIN` → dependency source → `PATH` (`native/cuju-cli/src/i18n_tool.rs:78-157`) | Separate repo; no remote, no license (L7). New projects ship `[i18n] enabled = false` (`native/cuju-cli/clever/src/codegen_starter.clvr:90`). | Optional |
| **D8** | wasm32-capable `clang` and `wasm-ld` | Web target builds; `web/tests/wasm_integration.test.mjs` (calls `clever wasm-c`, `clang`, `wasm-ld`) | The CLI checks `CLEVER_CC` / `CLEVER_WASM_LD` first. It checks fixed LLVM paths before `PATH` for Clang and after `PATH` for the linker (`native/cuju-cli/src/web_build/toolchain.rs:11-57`). The Node test uses both names directly on `PATH`. | Public LLVM tools | Optional (Web) |
| **D9** | Node `>=20`; Python + Playwright + Chromium | Web unit tests; Web E2E | `web/package.json` `engines`; `web/tests/e2e_support.py:20` | Public tools | Test-only |
| **D10** | Cuju checkout location for new apps | `cuju new` | `--cuju-path`, else the clone the CLI was compiled from (`CARGO_MANIFEST_DIR`, `native/cuju-cli/src/codegen/project.rs:14`), else `../cuju` | Works when the CLI is built from a clone; a moved or deleted clone breaks it | **Core** |
| **D11** | Repository-relative inputs of native crates (`../../shaders/wgsl`, `../../clever-toolchain`, `../../examples/gallery`) | Build scripts | `CARGO_MANIFEST_DIR` joins | In-repo only; crates are not packageable on their own (no `publish = false` either) | Note |

## 5. First-Use Documentation & Onboarding

| ID | Finding | Evidence |
|---|---|---|
| **O1** | `README.md` (Chinese only) covers architecture, layout, the single-binary strategy, theming and build-profile measurements, but has **no prerequisites, install or quickstart section** (Clever `0.3.0`, Rust version, Linux packages, building the CLI, `cuju doctor` → `cuju new` → `cuju dev` / `cuju build`). | `README.md` headings |
| **O2** | The README's "10-crate" workspace count is stale (15 members plus the excluded bridge), and it describes `cuju-host-bridge` only as the hot-reload bridge although non-Linux packaging also builds it. | `README.md:8,39,50`; `native/Cargo.toml` |
| **O3** | No maturity statement or platform support matrix in the README. | `README.md` |
| **O4** | No `CONTRIBUTING`, `SECURITY`, `CODE_OF_CONDUCT`, `CHANGELOG`, issue templates or CI configuration are tracked. | `git ls-files` |
| **O5** | `.agents/docs/` (linked from the README as the code-organization reference, `README.md:54`) are internal planning ledgers containing machine-local absolute home-directory paths, internal agent-thread links and stale file references (e.g. `core/ui.clvr`); `STATUS.md` alone is 98 KB. | R8 command → hits only in `.agents/docs/{ARCHITECTURE,PLAN-PHASE0-1,ROADMAP,STATUS}.md` |
| **O6** | Default interactive `cuju dev` needs D6; without it the user gets "could not locate `clever-hot-reload` binary" unless told to pass `--hot-reload=false` or `--headless`. | `native/cuju-cli/src/commands/hot_reload.rs:64-66` |
| **O7** | `cuju doctor` covers Clever, `clever-hot-reload`, host libraries and bridge, `cc`, `wayland-scanner`, Vulkan, `WAYLAND_DISPLAY`, Web tools, other-platform SDKs, `cuju.toml` and `clever-i18n`. Every failed probe prints `[WARN]` and the command always exits 0, so a working Linux setup still shows warnings for optional items, and the exit code cannot gate a setup. | `native/cuju-cli/src/commands/doctor.rs:42-56`, `native/cuju-cli/src/lib.rs:169-172` |
| **O8** | `docs/axiomatic-design.md` is public-facing and states a known failing smoke (`tests/text_parity_smoke.clvr`, code `701`). | `docs/axiomatic-design.md` C3 |

## 6. Isolated First-Use Smoke

Reported by the coordinating review, not re-run for this document: from a `git archive` of the tree with a fresh `HOME` and preinstalled Clever `0.3.0`, Rust and Linux packages (no sibling repositories), `cuju test --parity`, `cuju dev --hot-reload=false`, `cuju dev --headless --frames 2`, `cuju build` and running the resulting standalone binary all succeeded; default interactive `cuju dev` failed without `clever-hot-reload` (O6). Installing Clever from the release page (D1) was not part of that run.

## 7. Prioritized Acceptance Criteria

### P0 — Blockers

| ID | Acceptance criterion | Verification |
|---|---|---|
| **R1** | The maintainer has chosen a license. A root license file exists; `[workspace.package]` declares it and the 15 members inherit it; `native/cuju-host-bridge/Cargo.toml` declares it itself (L2); `web/package.json` declares it. | `git ls-files \| rg '^LICENSE'`; `cargo metadata --offline` shows non-null `license` for all 15 members, and separately for the bridge manifest; `node -p "require('./web/package.json').license"` |
| **R2** | A third-party notices file exists. It covers the vendored XML (L4), how Rust dependency licenses are reported for source and binaries, and the maintainer's position on the Clever runtime/`std` embedded in built programs in light of the `cleverlang/NOTICE` statements (L6), including simdutf if the validator is compiled in. | File present; every non-Cuju file in `git ls-files` is accounted for |
| **R3** | Fuju provenance is stated (A6): the maintainer records whether any Cuju source, shader or data was derived from `Fuju` or `Tryanks.Fuju.NativeWeb`, and the notices file reflects whatever that statement requires. | Written statement in the notices file or `docs/` |
| **R4** | The README links the exact install path for Clever `0.3.0`. | On a machine with no prior Clever install, following the README gives `clever --version` → `clever 0.3.0` (still untested, D1) |
| **R5** | The core first-use path is documented and works without any sibling repository: prerequisites (Rust, Clever `0.3.0`, D4/D5 packages), building the `cuju` CLI from the clone, `cuju doctor` (which warnings are expected), `cuju new`, then `cuju build` or `cuju dev --hot-reload=false` (`cuju dev --headless --frames 2` without a display). | The §6 run, repeated by following only the written docs |

### P1 — Recommended

| ID | Acceptance criterion | Verification |
|---|---|---|
| **R6** | The README marks hot reload, `cuju-i18n`, the Web target, the non-Linux crates and the Web E2E suites as optional, and for each says where to get its external dependency or that it is not yet public; it explains the O6 error. | README section |
| **R7** | The README gives the tested minimum Rust version. The workspace members inherit `rust-version` from `[workspace.package]` and the bridge sets it separately. | `cargo metadata` on both manifests shows `rust_version` |
| **R8** | Tracked Markdown has no machine-local home paths or internal thread links: `.agents/docs/` is sanitized, moved out, or replaced by a public architecture page. Test fixtures with sample paths in source files are out of scope. | `git grep -nE '/home/[u]ser/\|t3-thread[:]//' -- '*.md'` → no match (the bracketed pattern does not match this line) |
| **R9** | An English prerequisites + quickstart section exists, and the README crate count and bridge description are corrected (O2). | Section present |
| **R10** | The README states project status (source preview, unstable APIs, Linux Wayland/Vulkan as the primary path). | Section present |
| **R11** | Unicode and font-metric provenance is recorded: the Unicode version and UCD files behind A4, and the fonts measured for A5. | Header comments or a `docs/` note |
| **R12** | `SECURITY` (how to report a vulnerability) and a short `CONTRIBUTING` (build/test entry points) exist. | Files present |

### P2 — Later

| ID | Acceptance criterion | Verification |
|---|---|---|
| **R13** | Native crates are marked `publish = false` (the 15 members and the bridge manifest separately), since their build scripts read `../../` paths (D11); or the README says crates.io is a non-goal. | Check for `publish: []` in `cargo metadata` for all 16 crates or verify the README statement |

## 8. Changes since `d45ac77`

Repository changes made after this assessment, mapped to its IDs. Each one still has to be checked against the tagged tree. Unless the change itself settles an item, the item remains for the maintainer to settle.

| IDs | Current tree |
|---|---|
| L1, L2, R1, R7, R13 | [`LICENSE`](../../LICENSE) puts Cuju's own code under the MIT License. `[workspace.package]` in `native/Cargo.toml` declares `license = "MIT"`, `rust-version = "1.95.0"` and `publish = false`. The seven crates that embed or translate Fuju-derived shaders or port Fuju code (`cuju-vulkan`, `cuju-windows`, `cuju-macos`, `cuju-ios`, `cuju-testing`, `cuju-android`, `cuju-wayland`) override the license with `MIT AND Apache-2.0`. `native/cuju-host-bridge/Cargo.toml` and `native/cuju-host-abi/Cargo.toml` declare `license = "MIT"`, `rust-version = "1.95.0"` and `publish = false` directly instead of inheriting them. The bridge has its own `[workspace]`, and `cuju-host-abi` is also built from it. `web/package.json` declares `MIT`. |
| L4, L6, A4–A6, R2, R3, R11 | [`NOTICE`](../../NOTICE), [`LICENSES/`](../../LICENSES/) and [`THIRD-PARTY-NOTICES.md`](../../THIRD-PARTY-NOTICES.md) list the material that keeps its own license, and what binaries contain beyond this repository. A cross-language provenance audit against Fuju (`98ecbcf`) and Tryanks.Fuju.NativeWeb (`be51db8`) moved all confirmed Rust and Clever ports from Fuju (blur/target-pool/frame-orchestration/path-packing/batching/CPU MSAA rasterization in the renderer crates and `cuju-testing`, `native/cuju-android/src/fonts_xml.rs`, `native/cuju-wayland/src/clipboard.rs`, `src/core/layout/relative.clvr`, and `src/core/text/edit/{document_edit,line_bytes}.clvr`) into `THIRD-PARTY-NOTICES.md` §1.5 with `SPDX-License-Identifier: MIT AND Apache-2.0` headers and `NOTICE` entries, alongside §1.1 (Fuju-derived WGSL shaders and translations), §1.2 (Wayland protocol XML), §1.3 (Unicode data) and §1.4 (WinUI 3 design values). Its §2 records the remaining audited modules (`cuju-platform`, remaining renderer/platform/core modules, and `web/`) as independent or behavioral-parity-only implementations. The MIT license does not cover any of the third-party material in §1. |
| D1, R4 | `scripts/install-clever.sh` installs the Clever release pinned in `clever-toolchain` (Linux x86_64 and arm64) and checks its SHA-256 and size. The README quickstart uses it. |
| D6, O6, O7 | `cuju dev` with no hot-reload flag uses hot reload when it finds `clever-hot-reload`. Otherwise it prints a notice and runs without hot reload. `--hot-reload=true` requires the tool. The lookup is `CUJU_HOT_RELOAD_BIN`, then a sibling `../clever-hot-reload/build/`, then `PATH`, and the `$HOME/dev/cl` fallback is gone. `cuju doctor` reports missing optional components as `[OPT]` rather than `[WARN]`. |
| O1–O3, R5, R6, R9, R10 | [`README.md`](../../README.md) has the status, a platform table, an English and a Chinese quickstart with no sibling repositories, and the optional components. The former Chinese README content, including the build-profile measurements, is in [`native-build.md`](../../docs/native-build.md) and [`zh/native-build.md`](../../docs/zh/native-build.md). |
| O4, O5, R8, R12 | [`CONTRIBUTING.md`](../../CONTRIBUTING.md), [`SECURITY.md`](../../SECURITY.md), the public [`architecture.md`](../../docs/architecture.md) and [`platform-testing.md`](../../docs/platform-testing.md) exist. `.agents/docs/` carries a dated reading note. The CI workflow `.github/workflows/ci.yml` runs `scripts/verify.sh`. No passing remote run is recorded here. `SECURITY.md` names GitHub private vulnerability reporting on the official repository as the planned channel. The canonical repository URL is not decided yet, and the channel is not recorded as enabled. [`release-verification.md` §7](release-verification.md#7-current-release-checklist) step 7 lists the maintainer checks that come first. |
| O8 | `.agents/docs/axiomatic-design.md` (moved from `docs/`) no longer states a known failing smoke. C3 now requires `uiStepFast` to draw what `uiStepNaive` draws and checks the damage metadata separately. §5 item 4 records `701`, together with `121` and `435`, as a raw-byte difference in damage metadata, not a rendering defect. The three smokes compare drawing with `sceneStreamsDrawEqual`, and `cuju-testing`'s `retained_damage_pixels` tests compare the pixels of partial redraws with a full redraw on the CPU `SoftwareRenderer`. §5 item 4 also gives the limits of that check. No result at a tag is recorded here. |
