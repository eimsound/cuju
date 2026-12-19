# Changelog

Cuju has not been released: there are no tags, version numbers or packages. Everything below is unreleased and describes this source tree, not a published build.

## Unreleased: public source preview

### Scope

- Public source preview. You build Cuju from this source tree and apps depend on a checkout by path. Nothing is published to crates.io or npm, and APIs can change between commits.
- Preview focus: Linux (Wayland + Vulkan) and Web (DOM, Clever compiled to WebAssembly). Windows, macOS, Android and iOS are experimental: the code is in the tree but is not verified for this preview. See [docs/platform-testing.md](docs/platform-testing.md).
- Optional integrations that are separate projects and not part of this preview: `clever-hot-reload` (hot reload in `cuju dev`), `clever-i18n` (the `cuju-i18n/` package), and the `cuju.fluent` and `cuju.icons.fluent` packages (the `fluent` browser-test suite). The quickstart needs none of them.

### Added

- [README.md](README.md): project status, a platform table, an English and a Chinese Linux quickstart that needs no other repositories, and the optional components. The former Chinese README content moved to [docs/native-build.md](docs/native-build.md) ([中文](docs/zh/native-build.md)).
- `scripts/install-clever.sh` installs the Clever version pinned in `clever-toolchain` (Linux x86_64 and arm64) and checks its SHA-256 and size. `scripts/verify.sh` runs the Linux core checks (`scripts/verify.sh --list` names them), and `scripts/smoke.sh` runs the Clever smokes. A GitHub Actions workflow runs `scripts/verify.sh`. This changelog records no CI results.
- [CONTRIBUTING.md](CONTRIBUTING.md), [SECURITY.md](SECURITY.md), [docs/architecture.md](docs/architecture.md) and [docs/platform-testing.md](docs/platform-testing.md).

### Changed

- `cuju dev` without a hot-reload flag uses hot reload when it finds `clever-hot-reload` and otherwise prints a notice and runs the app directly. It looks in `CUJU_HOT_RELOAD_BIN`, then `../clever-hot-reload/build/clever-hot-reload` next to the Cuju checkout, then `PATH`.
- `cuju doctor` tags a missing optional component `[OPT]` instead of `[WARN]`, with the workflow that needs it.
- `.agents/docs/release-distribution.md` and `.agents/docs/release-verification.md` are marked as dated assessments; the latter ends with a current release checklist for maintainers.

### Fixed

- Android (experimental): text committed by an input method is no longer inserted twice or reordered. The generated `CujuActivity` no longer runs its input connection in fallback mode, which replayed committed text as synthetic key events.

### Licensing

- Cuju's own code is under the MIT License ([LICENSE](LICENSE)).
- Exceptions keep their own licenses: the WGSL shaders in `shaders/wgsl/` derived from Fuju, the shader code generated from them, their Clever translations in the CPU reference renderer, and the Rust and Clever functions ported from Fuju in the renderer/platform crates and core Clever modules (including `src/core/layout/relative.clvr` and `src/core/text/edit/{document_edit,line_bytes}.clvr`, which can compile into applications even without GPU shaders) stay under the Apache License 2.0 ([NOTICE](NOTICE)). [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md) lists these and the other third-party material (the Wayland protocol description, Unicode character data, WinUI 3 design values), and the third-party code compiled into binaries built with Cuju.

### Migration notes

- **Hot reload is now automatic.** `cuju dev` used to require `clever-hot-reload` for every interactive run. Now:
  - no flag: hot reload if the tool is found, otherwise a notice and a direct run;
  - `--hot-reload` or `--hot-reload=true`: requires the tool and fails with install guidance without it. Use it where a missing tool must be an error;
  - `--hot-reload=false` (and `--headless`): always a direct run, with no lookup.

  A `CUJU_HOT_RELOAD_BIN` that names a missing file is still an error. The fallback to a checkout under `$HOME/dev/cl` is gone: set `CUJU_HOT_RELOAD_BIN`, build the tool in a sibling `../clever-hot-reload` checkout, or put it on `PATH`.
- **`cuju doctor` output.** Scripts that read `[WARN]` lines for optional components should also read `[OPT]`.
- **Android input fix needs a regenerated package and a rebuilt native library.** An existing `dist/android` project keeps the old activity, and the new activity calls a JNI entry point that only the rebuilt host library provides. Rebuild the `cuju` CLI from this tree, run `cuju build <app> --target android` again to regenerate the package, then run `dist/android/build_android.sh` to rebuild `libcuju_host.so` and the APK ([docs/platform-testing.md](docs/platform-testing.md#5-android-vulkan)).
- **README content moved.** The single-binary link strategy and the build-profile measurements are now in [docs/native-build.md](docs/native-build.md) and [docs/zh/native-build.md](docs/zh/native-build.md).
