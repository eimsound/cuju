# Platform testing: Windows, macOS, Android, and iOS

This page documents the device smoke procedure required by [`.agents/docs/release-verification.md`](https://github.com/eimsound/cuju/blob/main/.agents/docs/release-verification.md) **S3** for the four experimental platforms. It was written against commit `b3e3e2d` and records no test results. Each verification run fills in the §7 template and files it with that release's record.

Windows, macOS, Android, and iOS are **experimental** in the public source preview. Under S3, a platform becomes supported only after two consecutive releases pass on real devices. Linux and Web verification are covered in [`.agents/docs/release-verification.md`](https://github.com/eimsound/cuju/blob/main/.agents/docs/release-verification.md) §5.1.

## 1. Evidence levels

Record the evidence level next to every result. Levels C1, C2, C3, and N only compile, check, or package code. Level E runs the app on an emulator or simulator. None of those levels counts as device proof.

| Level | What it covers | Device proof? |
| --- | --- | --- |
| **C1** Host unit tests | `cargo test -p cuju-windows -p cuju-macos -p cuju-android -p cuju-ios` on Linux; runs only OS-independent logic | No |
| **C2** Cross-target check | `cargo ndk ... check` for Android, or `cargo check --target aarch64-apple-ios` on a Mac; compiles code without running it | No |
| **C3** Generated package | `cuju build --target <os>` on another host reports `staged`; `cuju doctor` reports `[ready]`, `[cross-check-only]`, or `[missing]` for the toolchain only | No |
| **N** Native build | Builds the package on its own OS and SDK (§3 to §6) without running the app | No |
| **E** Emulator / simulator | Android emulator (`x86_64`) or iOS Simulator, recorded separately | No |
| **D** Real device | Full §2 checklist run on physical hardware | **Yes** (only this level counts for S3) |

In §3 through §6, confirm `cuju doctor` lists the target as `[ready]` before building. `[ready]` checks only Rust targets and the core compiler (MSVC, `xcrun`, or NDK plus `cargo-ndk`). It does not check JDK, Gradle, CMake, Android SDK platforms, XcodeGen, `mt.exe`, or signing, so verify each section's prerequisites separately. A `[ready]` line may still carry a `hint:` such as a missing `fxc`.

### Cross-checks from Linux (C1, C2)

Run these commands from the repository root. You need the Linux core prerequisites from [Quickstart](quickstart.md). The Android check also requires `cargo-ndk`, an Android NDK (`ANDROID_NDK_HOME`), and `rustup target add aarch64-linux-android x86_64-linux-android`.

```bash
set -euo pipefail
M=native/Cargo.toml
timeout 3600 cargo test --locked --manifest-path "$M" -p cuju-windows -p cuju-macos -p cuju-android -p cuju-ios
timeout 1800 cargo test --locked --manifest-path "$M" -p cuju-cli --lib cross_platform
(cd native && for abi in arm64-v8a x86_64; do
  for crate in cuju-android cuju-host; do
    timeout 1800 cargo ndk -P 26 -t "$abi" check --locked -p "$crate"
  done
done)
```

`-P 26` matches the generated `minSdk` (`ANDROID_MIN_SDK`). `cargo check --target` for Windows, macOS, and iOS fails on Linux because neither MSVC nor Apple SDKs are present, so those three platforms have no Linux C2 check. Record every run in §7.

## 2. Device checklist

### 2.1 Test apps

- **Starter app (every platform).** Create it with `cuju new` (§3 to §6). Mobile packages compile the manifest entry directly (`clever c --caps=host`), which requires `fun main`. The starter defines `fun main`; the Gallery does not, so Gallery cannot be packaged for Android or iOS.
- **Text field patch (required for T1 to T4, K2, and F1).** The starter app has no text input. Before building, insert the lines below into `<project>/src/main.clvr` directly after the line starting with `label("app.counter"`, run `clever check <project>/src/main.clvr`, and record the patch under Deviations:

    ```clever
        val _smokeText = textField(
          "app.smoke.input",
          placeholder = "Type ASCII / 中文 / Emoji",
          width = f32Min(420.0f32, contentW - 32.0f32),
          height = 34.0f32
        )
    ```

- **Gallery (Windows and macOS optional extra).** From the repository root, run `cargo run --release --locked --manifest-path native/Cargo.toml -p cuju-runner`. Its pages are `Overview`, `Controls`, `Text`, `Vector`, and `List`. The `Text` page contains an IME text field and an RTL toggle.

### 2.2 Steps

Mark each step `PASS`, `FAIL`, or `N/A` (with a reason). Any crash, hang, black or garbled frame, or blocked step is a `FAIL`.

| ID | Step | Pass criteria |
| --- | --- | --- |
| L1 | Launch the packaged app. | Starter card shows the title, `Counter: 0`, and the patched text field within a few seconds. Nothing clips at 400 logical px wide or wider (see §2.3 for narrower viewports). |
| R1 | Inspect rendering, including a display scale other than 100% on desktop. | Text is sharp, card shadow and rounded corners render cleanly, and nothing flickers or stays stale. |
| I1 | Click or tap `+` 3 times, `-` once, then `Reset`. | Counter reads `2`, then `0`. `Total clicks` reads `4`, then `5`. |
| I2 | Click or tap the theme button twice. | Label toggles between `Theme: Dark` and `Theme: Light`, and colors update immediately. |
| K1 | With a hardware keyboard, press `Tab` across controls and activate `+` with `Space` or `Enter`. | Focus ring moves across controls and the focused button activates. Mark `N/A` without a hardware keyboard. |
| K2 | With a hardware keyboard in the text field, select (`Shift`+arrows or Ctrl/Cmd+A), copy, paste, and cut (Ctrl on Windows and Android, Cmd on macOS and iPad). | Selection copies, cuts, and pastes once at the caret, and copied text pastes into another app. Mark `N/A` without a hardware keyboard. Note optional touch selection tests under platform extras. |
| T1 | Focus the text field, type ASCII, use Backspace, and move the caret (arrow keys, click, or tap). Use the soft keyboard on mobile. | Every key edits text once and moves the caret accurately. On mobile, the soft keyboard opens and the field stays visible above it. |
| T2 | Compose with a CJK IME (Pinyin, Japanese, or Korean) and commit. | Preedit renders inline at the caret. On Windows and macOS, the floating candidate window sits next to the caret; on mobile, the keyboard's docked suggestion strip is expected. Committing inserts text once. |
| T3 | Start an IME composition, then move focus away by clicking, tapping a button, or switching apps. | No stray preedit remains and no text commits twice. |
| T4 | Enter an emoji and press Backspace. | The emoji renders as one glyph and Backspace deletes it as one unit. |
| Z1 | Resize: on desktop test about 320 and 360 logical px wide (320 is the starter `min_width`), then maximize and restore; on mobile test portrait (note width in dp) and rotate to landscape. | Layout reflows on every frame without stretched or stale output. Evaluate clipping against §2.3. |
| Z2 | Change display scale while running by moving to another monitor or changing system scaling. | App redraws crisply at the new scale. Mark `N/A` on mobile. |
| F1 | Switch to another app and return (Alt+Tab, Cmd+Tab, app switcher, or Home). | Input returns to the app and the text field keeps its contents. |
| P1 | Lifecycle: minimize and restore on desktop; background, lock or unlock, and resume on mobile. | Rendering resumes with no black frame and no crash. |
| P2 | Toggle system dark mode before pressing the theme button (or relaunch first). | App follows the system theme. |
| Q1 | Quit: close window or Cmd+Q on desktop; Back on Android; swipe away on mobile. | Process exits cleanly with no crash dialog or crash log. |
| A1 | Optional: test with Narrator, VoiceOver, or TalkBack. | Buttons announce their labels. |

Platform-specific extras appear in §3 through §6.

### 2.3 Starter layout baseline (`b3e3e2d`)

At commit `b3e3e2d`, the starter's action row had a fixed width that did not wrap: `-` (56 px), `+` (56 px), `Reset` (80 px), and theme (120 px) plus three 8 px gaps totaled 336 logical px. Inside 16 px root padding and 16 px card padding, it needed about **400 logical px** of viewport width for even margins. Between 368 and 400 px it entered the card's right padding, and below 368 px the window edge clipped the theme button. Other content sized to the viewport (card width = viewport minus 32, patched text field = `min(420, card - 32)`).

Keep starter layout limits separate from backend results:

- Test at 320 px, 360 px, and wide (400 px or wider, such as default 960x640, maximized, or landscape). Record which buttons remain fully visible at each width under *Starter layout* in §7.
- Newer starters (such as trees where `cuju new` uses `wrap` for the action row) wrap buttons onto a second line instead of clipping. Note that under *Deviations*, in which case the `b3e3e2d` clip baseline does not apply.
- **Baseline, not a FAIL:** on `b3e3e2d`, action-row clipping below 400 px matching the geometry above while visible button areas remain clickable.
- **FAIL (backend):** any clipping at 400 px or wider; clipping of the title, counter, text field, or summary at 320 or 360 px; action-row clipping wider than 400 px (for example due to incorrect DPI scaling); or stretched, stale, or misplaced content.

## 3. Windows (Win32 + D3D11)

**Devices.** An `x86_64` Windows 10 or 11 machine (`supportedOS` in the generated manifest) with a D3D11 GPU. A second monitor with a different scale factor is needed for Z2. Touch or pen input (`WM_POINTER*`) is optional.

**Prerequisites.** Visual Studio Build Tools with *Desktop development with C++* and the Windows SDK (`cl` and `fxc.exe`). If `fxc.exe` cannot start, `cuju-windows`'s build script falls back to runtime shader compilation without printing a warning (a warning prints only if `fxc` runs and fails), so record whether `fxc.exe` was on `PATH`. You also need Rust (`x86_64-pc-windows-msvc`) and `clever 0.3.0` on `PATH` (overridable with `CUJU_CLEVER_BIN`). If `clever` is unavailable on Windows, record **BLOCKED**. Run the commands below in a Visual Studio x64 Native Tools PowerShell prompt from the Cuju checkout root:

```powershell
$Cuju = (Get-Location).Path
$Smoke = Join-Path $HOME 'cuju-smoke'
cargo build --release --locked --manifest-path native/Cargo.toml -p cuju-cli
native\target\release\cuju.exe new cuju-smoke --dir $Smoke --cuju-path $Cuju --app-id org.example.cujusmoke
# apply the §2.1 text field patch, then:
clever check (Join-Path $Smoke 'src\main.clvr')
native\target\release\cuju.exe doctor $Smoke
native\target\release\cuju.exe build $Smoke --target windows
powershell -ExecutionPolicy Bypass -File (Join-Path $Smoke 'dist\windows\build_windows.ps1')
& (Join-Path $Smoke 'dist\windows\cuju_smoke.exe')
```

**Expected output:**

- `cuju build` prints `cuju build ok (windows, debug, native): ... target_triple=x86_64-pc-windows-msvc, host=cuju_host.dll (via cuju_host_bridge.lib), helper=...\build_windows.ps1 ...`.
- On Windows, `cuju build` writes `cuju_smoke.exe` and `cuju_host.dll`. `build_windows.ps1` rebuilds `cuju-host` and the bridge with `cargo build --target`, recompiles the app with `clever c --exe`, and overwrites both files. Test the helper script's output.
- The script finishes with `Windows package ready in ...` with `cuju_smoke.exe` and `cuju_host.dll` in `dist\windows\`. If it warns `mt.exe not found`, the PerMonitorV2 DPI manifest was not embedded; record that.

**Platform extras.** Snap layouts, Microsoft Pinyin or Japanese IME (T2 and T3), Ctrl+C and Ctrl+V (K2), mouse wheel and touch scrolling on Gallery's `List` page, and toggling dark mode under Settings, Personalization, Colors (P2).

## 4. macOS (AppKit + Metal)

**Devices.** A Mac running macOS 12 or later (`LSMinimumSystemVersion`). Apple silicon (`aarch64-apple-darwin`) is the default target. For an Intel Mac, set `MACOS_RUST_TARGET=x86_64-apple-darwin` and add that Rust target. Test both a Retina and a non-Retina display for Z2 if available.

**Prerequisites.** Xcode or Command Line Tools (`xcrun`, `install_name_tool`, `codesign`), Rust with `aarch64-apple-darwin`, and `clever 0.3.0` on `PATH`. Metal shaders precompile when `xcrun metal` is available. From the checkout root:

```bash
CUJU="$PWD"; SMOKE="$HOME/cuju-smoke"
cargo build --release --locked --manifest-path native/Cargo.toml -p cuju-cli
native/target/release/cuju new cuju-smoke --dir "$SMOKE" --cuju-path "$CUJU" --app-id org.example.cujusmoke
# apply the §2.1 text field patch, then:
clever check "$SMOKE/src/main.clvr"
native/target/release/cuju doctor "$SMOKE"
native/target/release/cuju build "$SMOKE" --target macos
"$SMOKE/dist/macos/build_macos.sh"
open "$SMOKE/dist/macos/cuju-smoke.app"
```

**Expected output:**

- `cuju build` prints `cuju build ok (macos, debug, native): ... target_triple=aarch64-apple-darwin, host=libcuju_host.dylib (via libcuju_host_bridge.a) ...`. On a non-macOS host it prints `staged` (C3) instead.
- On a Mac, `cuju build` populates the bundle, and `build_macos.sh` rebuilds `cuju-host` and the bridge, recompiles the executable with `clever c --exe`, and overwrites both files inside the bundle. Test the helper script's output.
- The script finishes with `macOS app bundle ready: .../cuju-smoke.app` and ad-hoc signs the bundle (`codesign --sign -`).
- To inspect `stderr`, launch `.../cuju-smoke.app/Contents/MacOS/cuju_smoke` directly from Terminal.

**Platform extras.** Full-screen green button, Pinyin or Japanese input source with candidate window next to the caret (T2), trackpad scrolling on Gallery's `List` page, Cmd+C and Cmd+V (K2), Appearance switching in System Settings (P2), and Cmd+Q (Q1).

## 5. Android (Vulkan)

**Devices.** A physical `arm64-v8a` phone or tablet running Android 8.0 or later (API 26 `minSdk`, API 35 `targetSdk`) with Vulkan 1.1 support (`android.hardware.vulkan.version` `0x401000`). An `x86_64` emulator counts as level **E** only.

**Prerequisites.** A Linux or macOS build host (`build_android.sh` is bash) with:

- Android SDK platform 35, CMake, and an NDK (release verification used NDK `27.2.12479018`), with `ANDROID_HOME` and `ANDROID_NDK_HOME` exported.
- JDK 17.
- `gradle` on `PATH` compatible with Android Gradle Plugin 8.7.2 (no `gradlew` is generated; opening the project in Android Studio also works).
- `cargo install cargo-ndk` and `rustup target add aarch64-linux-android x86_64-linux-android`.
- `clever 0.3.0` and `adb`.

Run the §1 `cargo ndk` checks first, then run from the checkout root:

```bash
CUJU="$PWD"; SMOKE="$HOME/cuju-smoke"
cargo build --release --locked --manifest-path native/Cargo.toml -p cuju-cli
native/target/release/cuju new cuju-smoke --dir "$SMOKE" --cuju-path "$CUJU" --app-id org.example.cujusmoke
# apply the §2.1 text field patch, then:
clever check "$SMOKE/src/main.clvr"
native/target/release/cuju doctor "$SMOKE"
native/target/release/cuju build "$SMOKE" --target android
"$SMOKE/dist/android/build_android.sh"
adb install -r "$SMOKE/dist/android/app/build/outputs/apk/debug/app-debug.apk"
adb shell am start -n org.example.cujusmoke/.MainActivity
adb logcat --pid="$(adb shell pidof -s org.example.cujusmoke)"
```

**Expected output:**

- `cuju build` prints `cuju build ok (android, debug, staged): ... target_triple=aarch64-linux-android,x86_64-linux-android, host=libcuju_host.so (via libcuju_host_bridge.a), helper=.../build_android.sh ...`. Android is always `staged`; only `build_android.sh` produces the APK.
- `build_android.sh` builds `libcuju_host.so` into `app/src/main/jniLibs/{arm64-v8a,x86_64}/`, stages `libcuju_host_bridge.a` into `app/src/main/cpp/prebuilt/<abi>/`, generates `cuju_app.c`, and runs `gradle assembleDebug`.
- `cuju dev --target android` is rejected by design and directs you to `cuju build`.
- Capture device info with `adb shell getprop ro.product.model`, `ro.build.version.release`, and `ro.product.cpu.abi`.

**Platform extras:**

- Gboard Pinyin or Japanese IME (T2 and T3), where candidates appear in Gboard's suggestion strip.
- Portrait width in dp checked against §2.3 (many phones are 360 to 412 dp wide).
- Hardware keyboard if available (K1 and K2).
- Soft keyboard content resizing (`adjustResize` and IME insets).
- Rotation and split-screen (Z1).
- Back gesture or button (Q1, `OnBackInvokedCallback`).
- Home and return, plus screen off and on (P1).
- Quick-settings dark theme (P2).
- System font-size change: record whether the app survives activity recreation (`fontScale` is not in the activity's `configChanges`).

## 6. iOS (UIKit + Metal)

**Devices.** A physical iPhone or iPad running iOS 15.0 or later (`MinimumOSVersion`). The iOS Simulator counts as level **E** only and requires an Apple-silicon Mac (`aarch64-apple-ios-sim`).

**Prerequisites:**

- A Mac with Xcode.
- [XcodeGen](https://github.com/yonaskolb/XcodeGen) on `PATH`.
- `rustup target add aarch64-apple-ios aarch64-apple-ios-sim`.
- `clever 0.3.0`.
- An Apple Developer team for on-device signing.

Optional C2 check: `cargo check --locked --manifest-path native/Cargo.toml --target aarch64-apple-ios -p cuju-host`. Then run from the checkout root:

```bash
CUJU="$PWD"; SMOKE="$HOME/cuju-smoke"
cargo build --release --locked --manifest-path native/Cargo.toml -p cuju-cli
native/target/release/cuju new cuju-smoke --dir "$SMOKE" --cuju-path "$CUJU" --app-id org.example.cujusmoke
# apply the §2.1 text field patch, then:
clever check "$SMOKE/src/main.clvr"
native/target/release/cuju doctor "$SMOKE"
native/target/release/cuju build "$SMOKE" --target ios
"$SMOKE/dist/ios/build_ios.sh" device      # pass `simulator` for level E
open "$SMOKE/dist/ios/cuju-smoke.xcodeproj"
```

**Expected output:**

- `cuju build` prints `cuju build ok (ios, debug, staged): ... target_triple=aarch64-apple-ios,aarch64-apple-ios-sim, host=libcuju_host.dylib (via libcuju_host_bridge.a), helper=.../build_ios.sh ...`.
- `build_ios.sh` copies `libcuju_host.dylib` into `Frameworks/` and `libcuju_host_bridge.a` into `Libraries/`, generates `Generated/cuju_app.c`, runs `xcodegen generate`, and builds unsigned with `xcodebuild ... -sdk iphoneos CODE_SIGNING_ALLOWED=NO build` (level **N** only).
- **Device run.** Open the project in Xcode, select target `cuju-smoke`, pick a team under Signing & Capabilities, select the device, and press Run. Record any bundle ID change for signing as a deviation. Collect logs from the Xcode console.

**Platform extras:**

- Japanese or Pinyin keyboard (T2 and T3), where candidates appear in the keyboard's suggestion bar.
- Portrait width in points checked against §2.3.
- Soft keyboard show and hide with content staying inside the safe area.
- Rotation (Z1).
- Home and return, plus lock and unlock (P1).
- Control Center dark mode (P2).
- On iPad: hardware keyboard (K1 and K2) and Split View (Z1).

## 7. Result record

A platform passes a release only at level **D**, with every step marked `PASS` or a justified `N/A` on at least one listed device. A §2.3 baseline clip is not a failure. Any other result is `FAIL`. An unmet prerequisite is `BLOCKED`, which does not pass.

Copy the template below once per platform, device, and level, and file it with that release's verification record. [`.agents/docs/release-verification.md`](https://github.com/eimsound/cuju/blob/main/.agents/docs/release-verification.md) records the `d45ac77` preview assessment in §6; later releases start their own records without editing past ones.

```text
Platform / level:   <windows|macos|android|ios> / <D|E|N|C1|C2|C3>
Commit / date:      <full SHA> / <YYYY-MM-DD>
Tester:             <handle>
Device:             <model>, <OS + build>, <arch/ABI>, <GPU>, <display scale(s)>
Toolchain:          clever --version; rustc -V; cargo ndk --version | xcodebuild -version | VS + SDK; NDK
Build commands:     <as run, incl. env overrides>
Build summary line: <the `cuju build ok (...)` line + helper script last line; fxc on PATH (Windows)>
Deviations:         <text field patch; starter changes; bundle ID / signing changes; anything else>
Input methods:      <keyboard layout, IME(s), hardware keyboard yes/no, touch/pen>
Starter layout:     <320 / 360 / wide: buttons fully visible; matches §2.3 baseline: yes/no>
Steps:              L1= R1= I1= I2= K1= K2= T1= T2= T3= T4= Z1= Z2= F1= P1= P2= Q1= A1=
Platform extras:    <each extra and its result>
Failures:           <step, what happened, log excerpt>
Evidence:           <screenshots/recording of L1, T2, Z1; full console or logcat log>
Result:             PASS | FAIL | BLOCKED
```
