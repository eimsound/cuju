# Contributing to Cuju

Cuju is a **source preview**. APIs, file layout and the wire protocol can still change without notice. Linux (Wayland + Vulkan) is the main development path. The Web target is also exercised. Windows, macOS, Android and iOS are experimental.

For security problems, do not use a public issue, pull request, discussion or commit, not even to ask for a private channel. Follow [SECURITY.md](SECURITY.md).

## Setup

Follow [README.md](README.md) for toolchains, system packages and build commands. [docs/architecture.md](docs/architecture.md) maps the code. Two points matter for every change:

- Clever is pinned to **0.3.0** by `clever-toolchain`. Put that toolchain's `bin` directory on `PATH` and check `clever --version`. On Linux x86_64 or arm64, `bin_dir=$(scripts/install-clever.sh) && export PATH="$bin_dir:$PATH"` downloads the pinned release and checks its SHA-256. Do not rely on `clever +0.3.0 ...`: only the toolchain multiplexer understands `+VERSION`, and the release's `clever` binary rejects it. Do not bump the pin in an unrelated change.
- Run every command below from the repository root.

## Where things live

| Area | Path |
|---|---|
| UI core (Clever) | `src/core/` (foundation, protocol, layout, render, tree, text, rich_text, text_area, ui) |
| Headless primitives, collections, design system | `src/headless/` |
| App host, router, effects, platform glue | `src/app/` |
| Reference controls (one per file) | `src/basic/` |
| Standalone Clever smokes | `tests/*.clvr` |
| Example app and its self-test | `examples/gallery/src/main.clvr`, `examples/gallery/src/gallery_smoke.clvr` |
| Wire protocol definition | `protocol/schema.toml` |
| Shaders (WGSL, translated at build time) | `shaders/wgsl/` |
| Rust workspace (host, renderers, platforms, CLI) | `native/Cargo.toml`, `native/cuju-*/` |
| Host bridge for hot reload and non-Linux packaging (**not** in the workspace) | `native/cuju-host-bridge/` (own `Cargo.toml` and `Cargo.lock`) |
| Web runtime (zero-dependency ESM) | `web/src/`, tests in `web/tests/` |
| i18n bridge (optional) | `cuju-i18n/` |
| Verification and toolchain scripts | `scripts/verify.sh`, `scripts/smoke.sh`, `scripts/install-clever.sh` |

## Core checks

The core checks need no sibling repositories. `scripts/verify.sh` runs them in order and stops at the first failure: `prereqs fmt check smoke deps clippy bridge test web`. CI runs the same steps.

```sh
scripts/verify.sh --list          # core and opt-in steps
scripts/verify.sh                 # every core step
scripts/verify.sh fmt check smoke # only these steps
```

`ignored` (the slow full-Gallery hot-reload test) is opt-in. Each step has a timeout in seconds, overridable per step, for example `CUJU_TIMEOUT_TEST=5400`.

By default the `test` step counts skip notices and prints them, but does not fail on them. Tests skip when there is no Wayland session, no Vulkan `VK_EXT_headless_surface` or no `dbus-daemon`. The CLI end-to-end test also skips its hot-reload step when `clever-hot-reload` is missing. `CUJU_VERIFY_REQUIRE_DBUS=1` makes the D-Bus tests mandatory. `CUJU_VERIFY_STRICT=1` is the live mode, and it needs no other variable. `prereqs` then requires `WAYLAND_DISPLAY` and `dbus-daemon`. The `test` step exports `CUJU_REQUIRE_WAYLAND=1`, `CUJU_REQUIRE_HEADLESS_SURFACE=1` and `CUJU_REQUIRE_HOT_RELOAD=1` for its run, so a missing Wayland session, headless surface or `clever-hot-reload` fails its test. The step also fails on any skip notice, the D-Bus ones included. Strict mode therefore needs `clever-hot-reload` (see the opt-in table below). The release checklist is in [.agents/docs/release-verification.md](.agents/docs/release-verification.md#7-current-release-checklist) §7.

During development, run the slice your change touches. Wrap Clever commands in `timeout`.

**Clever module** (`src/`, `tests/`, `examples/`):

```sh
F=src/basic/slider.clvr
clever fmt --check "$F"
timeout 300 clever check "$F"            # also src/lib.clvr if exports or signatures changed
timeout 300 clever checks "$F" --input   # expect "total: 0 sites"
```

- Smokes: `scripts/smoke.sh --list` shows every registered smoke (each `tests/*.clvr` file and the Gallery self-test). Pass entry names or file paths to run only those, for example `scripts/smoke.sh uiSmokePrimitivesExtra tests/text_area_smoke.clvr`, or all of them with no arguments. A smoke passes only if it exits `0` **and** prints exactly `1`. There are no exceptions. A module's own smoke outside that table has the same rule: `timeout 600 clever run src/core/ui/smoke/smoke.clvr uiSmoke`.
- In-source `test "..."` blocks and laws: always select them by name and bound them, for example `timeout 300 clever test src/app/host.clvr --law "HostPollFrame roundtrip and trailing-byte rejection" --n 1`.
- Proofs, for edited modules with laws or contracts. Reuse one cache:

  ```sh
  PROVE_CACHE="${CUJU_PROVE_CACHE:-${XDG_CACHE_HOME:-$HOME/.cache}/cuju/prove-cache}"; mkdir -p "$PROVE_CACHE"
  timeout 600 clever prove src/core/foundation/math.clvr --cache "$PROVE_CACHE" -o /tmp/cuju.proofs.json
  ```

**Rust crate** (`native/cuju-*/`), for example `cuju-platform`:

```sh
timeout 1800 cargo clippy --locked --manifest-path native/Cargo.toml -p cuju-platform --all-targets -- -D warnings
timeout 1800 cargo test --locked --manifest-path native/Cargo.toml -p cuju-platform
```

- Host bridge: `scripts/verify.sh bridge`. Workspace commands do not build it.
- Wire protocol (`protocol/schema.toml` or its encoders and decoders): `timeout 1800 cargo test --locked --manifest-path native/Cargo.toml -p cuju-platform --test protocol_parity` and `scripts/verify.sh web`.
- Dependencies (`Cargo.toml` or `Cargo.lock`): `scripts/verify.sh deps` checks the normal dependency tree of both `native/Cargo.toml` and `native/cuju-host-bridge/Cargo.toml`, for all targets. `winit`, `wgpu`, `x11`, `xcb`, `naga`, `tokio` and `zeno` are rejected. `naga` belongs in `[build-dependencies]` only.
- Non-Linux crates can only be logic-tested on Linux. Add `cargo check --target ...` when that target is installed.

**Web runtime** (`web/`): `scripts/verify.sh web`. It needs Node `>=20`, `clever`, a `clang` that can target `wasm32`, and `wasm-ld`, all on `PATH` under those exact names. The CLI's own Web build also honours `CLEVER_CC` and `CLEVER_WASM_LD`, but the Node tests do not.

**Do not run:**

- `clever test` on a file or directory without `--law`. Every law reachable from `cuju` then runs 100 times in the interpreter, which can take hours.
- `clever run ... --target c` on UI or Gallery files. It optimizes the whole program and then still interprets it, which is slower and can run out of memory. For heavy end-to-end runs use the native build (`cargo run --manifest-path native/Cargo.toml -p cuju-runner` or `cuju build`).
- Unbounded parallel `clever` processes. UI-sized checks can take 1–3 GB each. Size `CUJU_SMOKE_JOBS`, `CUJU_VERIFY_JOBS` or `xargs -P` to your free memory.

## Opt-in integration checks

Run these when your change touches the area. Each needs something outside this repository.

| Area | Requires | Check |
|---|---|---|
| Hot reload (`cuju dev`, and the hot-reload step of the CLI end-to-end test) | `clever-hot-reload`, found through `CUJU_HOT_RELOAD_BIN`, `../clever-hot-reload/build/clever-hot-reload` or `PATH`. The CLI also needs `libcuju_host.so` and `libcuju_host_bridge.a`. It builds them from this checkout when they are missing, or uses `CUJU_HOST_LIB` and `CUJU_HOST_BRIDGE_LIB` | `cuju dev --hot-reload=true` on a project. With no flag, `cuju dev` uses hot reload only when it finds the tool, and otherwise prints a notice and runs without it. `--hot-reload=false` and `--headless` never look for it. |
| Browser E2E (Wasm output, DOM paint sink, host bridge) | Playwright's Chromium via `uv`. The `fluent` suite also needs `../cuju-fluent` (or `CUJU_FLUENT_GALLERY_DIR`) and the `../cuju-icons-fluent` it depends on | `timeout 3600 uv run --with playwright python web/tests/e2e_chromium.py`. `--suite NAME` runs a subset and the summary then says PARTIAL. |
| `cuju-i18n/` | `../clever-i18n` | `timeout 900 clever check cuju-i18n/src/lib.clvr` |

## UX and testing expectations

- Behaviour changes need a test: a Rust `#[test]`, a smoke that prints `1`, or a named `test "..."` block. Fix bugs with a regression test.
- For visible UI changes, try them in the Gallery. Check both themes with `cargo run --manifest-path native/Cargo.toml -p cuju-runner -- --dark` and `-- --light`, or with the theme buttons on the Overview page. (`CUJU_DARK_MODE` is read by `cuju-host`, not by `cuju-runner`.) Also check keyboard use, focus and accessible names. The `tests/a11y_*_smoke.clvr` files cover accessibility actions, focus and names.
- Keep the fast (retained) and naive (full rebuild) paths equivalent. Compare what they draw and their damage metadata separately: a full rebuild clears the damage rectangles, while the fast path can report partial damage, so the raw scene bytes are not expected to match.
- Do not claim platform support you have not run. The real-device procedure for the experimental platforms is in [docs/platform-testing.md](docs/platform-testing.md).

## Design rules

- One source of truth for anything shared across packages or languages. Examples: `protocol/schema.toml` for the wire format, and `cuju-host-abi` for host symbols and artifact file names. Generate from the source or test parity against it. Do not copy values by hand.
- Do not read or write another layer's private state. Use its public API.
- Do not use magic sentinel values. Query functions must not change global state.

## Submitting a change

Keep changes small and focused. In the description, say:

- what changed and why;
- which commands you ran, with their results;
- which opt-in checks for the affected area you could not run, and what was missing (a sibling repository, platform or device).

## Licensing and provenance

- Cuju's own code is under the MIT license ([LICENSE](LICENSE)). Contribute only work you have the right to submit under those terms. The MIT license does not cover the material listed in [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md) and [NOTICE](NOTICE), which keeps its own license. For example, the Fuju-derived shaders in `shaders/wgsl/` and the code generated or translated from them are under Apache-2.0. Update those files when you add or change such material.
- Keep existing third-party copyright and license notices intact, for example `native/cuju-wayland/protocols/ext-background-effect-v1.xml`.
- Ports, translations and copied code or data from another project, including the projects named as behaviour references in comments, must be declared in the change description. Give the source project, version or commit, file paths and license, and keep any notices that license requires. Do not submit material whose license is unknown.
- Maintainers may ask for more provenance detail, or decline a change whose origin or license is unclear. Nothing here is legal advice.
