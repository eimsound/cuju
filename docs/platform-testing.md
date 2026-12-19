# Platform Testing: Windows, macOS, Android, iOS

This is the written device smoke procedure that `.agents/docs/release-verification.md` **S3** requires for the four experimental platforms. It was written against `b3e3e2d`. It records **no results**: each run fills in the §7 template, kept with that release's record.

Windows, macOS, Android and iOS are **experimental** in the first preview. Under S3, a platform becomes "supported" only after two consecutive releases pass on real devices. Linux and Web are covered by `.agents/docs/release-verification.md` §5.1.

## 1. Evidence levels

Record the level next to every result. C1, C2, C3 and N only compile, check or package; E runs the app on an emulator or simulator. None of them is device proof.

| Level | What it is | Device proof? |
|---|---|---|
| **C1** Host unit tests | `cargo test -p cuju-windows -p cuju-macos -p cuju-android -p cuju-ios` on Linux. Only the OS-independent logic runs. | No |
| **C2** Cross-target check | `cargo ndk … check` for Android, or `cargo check --target aarch64-apple-ios` on a Mac. It compiles code and runs nothing. | No |
| **C3** Generated package | `cuju build --target <os>` on another host reports `staged`. `cuju doctor` reports `[ready]` / `[cross-check-only]` / `[missing]`, which describes the **toolchain** only. | No |
| **N** Native build | The package is built on its own OS and SDK (§3–§6), but the app is not run. | No |
| **E** Emulator / simulator | Android emulator (x86_64), iOS Simulator. Record separately. | No |
| **D** Real device | The §2 checklist run on physical hardware. | **Yes**. Only this level counts for S3. |

In §3–§6, `cuju doctor` should list the target as `[ready]` before you build. `[ready]` only means the Rust targets and the core compiler were found (MSVC, `xcrun`, or NDK + `cargo-ndk`). It does not check JDK, Gradle, CMake, the Android platform, XcodeGen, `mt.exe` or signing, so check each section's prerequisites yourself. A `[ready]` line can still carry a `hint:`, for example a missing `fxc`.

### Cross-checks from Linux (C1, C2)

Run from the repo root. This needs the P3 core-job prerequisites from `.agents/docs/release-verification.md` §5.1. The Android check also needs `cargo-ndk`, an NDK (`ANDROID_NDK_HOME`), and `rustup target add aarch64-linux-android x86_64-linux-android`.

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

`-P 26` matches the generated `minSdk` (`ANDROID_MIN_SDK`). `cargo check --target` for Windows, macOS and iOS fails on Linux because there is no MSVC or Apple SDK (§2 of release-verification, S8). Those platforms have no Linux C2 check. Record these runs in §7 like any other result.

## 2. Device checklist

### 2.1 Test apps

- **Starter app** (every platform). Create it with `cuju new` (§3–§6). Mobile packages compile the manifest entry directly (`clever c --caps=host`), so the app needs a `fun main`. The starter has one. The Gallery does not, so it cannot be packaged for Android or iOS.
- **Text field patch** (required for steps T1–T4, K2 and F1). The starter has no text input. Before you build, add these lines to `<project>/src/main.clvr` right after the line that starts with `label("app.counter"`, then run `clever check <project>/src/main.clvr`. Record the patch as a deviation.

  ```clever
        val _smokeText = textField(
          "app.smoke.input",
          placeholder = "Type ASCII / 中文 / Emoji",
          width = f32Min(420.0f32, contentW - 32.0f32),
          height = 34.0f32
        )
  ```

- **Gallery** (Windows and macOS only, optional extra). From the repo root, run `cargo run --release --locked --manifest-path native/Cargo.toml -p cuju-runner`. Its pages are `Overview`, `Controls`, `Text`, `Vector` and `List`. The `Text` page has an IME field and an RTL toggle.

### 2.2 Steps

Mark each step `PASS`, `FAIL` or `N/A` (with a reason). A crash, hang, black or garbled frame, or a step that cannot be completed is a `FAIL`.

| ID | Step | Pass when |
|---|---|---|
| L1 | Launch the packaged app. | The starter card shows the title, `Counter: 0` and the patched text field within a few seconds. At 400 logical px wide or more, nothing is clipped. Narrower: see §2.3. |
| R1 | Inspect rendering. On desktop, also inspect at a display scale other than 100%. | Text is sharp, the card shadow and rounded corners show, and nothing flickers or is left stale. |
| I1 | Press `+` 3 times, `-` once, then `Reset`, with a mouse or by touch. | The counter shows `2`, then `0`. `Total clicks` shows `4`, then `5`. |
| I2 | Press the theme button twice. | The label alternates `Theme: Dark` / `Theme: Light`, and the colours change at once. |
| K1 | Use a hardware keyboard (desktop, or a tablet with one): `Tab` through the controls, then press `Space`/`Enter` on `+`. | The focus ring moves between controls, and the focused button activates. `N/A` with no hardware keyboard. |
| K2 | Clipboard shortcuts, hardware keyboard only. In the text field, select text (`Shift`+arrows or Ctrl/Cmd+A), copy, then paste; also cut. Use Ctrl on Windows and Android, Cmd on macOS and iPad. | The selection copies, cuts and pastes once at the caret, and text copied here pastes into another app. `N/A` with no hardware keyboard. Touch selection handles and long-press menus are not required: if you try them, note the result under platform extras. |
| T1 | Focus the text field. Type ASCII, use Backspace, and move the caret (arrow keys, or click or tap in the text). On mobile, use the soft keyboard. | Each key edits the text once, and the caret moves where expected. On mobile, the soft keyboard opens and the field stays visible above it. |
| T2 | Compose with a CJK IME (Pinyin, Japanese or Korean), then commit. | The preedit shows inline at the caret. On Windows and macOS, the floating candidate window sits next to the caret. On mobile, candidates in the keyboard's docked suggestion strip are fine. The commit inserts the text exactly once. |
| T3 | Start a composition, then move focus away (click or tap a button, or switch app). | No stray preedit is left behind, and no text is committed twice. |
| T4 | Enter an emoji. | It renders as a single glyph and Backspace deletes it whole. |
| Z1 | Resize. Desktop: set the window to about 320 and 360 logical px wide (320 is the starter's `min_width`), then maximise and restore. Mobile: portrait (note its width in dp), then rotate to landscape. | The layout reflows on every frame, with no stretched or stale content. Clipping is judged by §2.3. |
| Z2 | Change the display scale while running: move the window to another monitor, or change the system scale. | The app redraws at the new scale and stays sharp. `N/A` on mobile. |
| F1 | Switch to another app and back (Alt+Tab / Cmd+Tab / app switcher / Home). | Input returns to the app, and the text field keeps its contents. |
| P1 | Lifecycle: minimise and restore (desktop); background, lock or unlock, then resume (mobile). | Rendering resumes with no black frame and no crash. |
| P2 | Toggle the system dark mode before pressing the theme button (or relaunch first). | The app follows the system theme. |
| Q1 | Quit: close the window or Cmd+Q (desktop); Back (Android); swipe away (mobile). | The process ends with no crash dialog or crash log. |
| A1 | Optional: Narrator, VoiceOver or TalkBack. | Buttons are announced with their labels. |

Platform extras are listed in each section below.

### 2.3 Starter layout baseline (`b3e3e2d`)

At `b3e3e2d` the starter's action row is fixed width. It does not wrap or shrink: `-` 56 + `+` 56 + `Reset` 80 + theme 120, plus three 8 px gaps, is 336 logical px. It starts inside 16 px of root padding and 16 px of card padding, so it needs about **400 logical px** of viewport to fit with even margins. From about 368 to 400 px it runs into the card's right padding. Below about 368 px the window edge clips the theme button. The other content sizes to the viewport: the card is the viewport width minus 32, and the patched text field is `min(420, card - 32)`.

This is a limit of the generated starter layout, not of a platform backend. Keep it separate from backend results:

- Test at 320, at 360, and wide (400 or more: the default 960 × 640, maximised, or landscape). Under *Starter layout* in §7, record which buttons are fully visible at each width.
- If the starter you built has a different action row (for example a later starter that wraps), say so under *Deviations*. The geometry above then does not apply.
- **Baseline, not a FAIL:** below 400 px, the action row overruns or clips exactly as described above, and the visible part of each button still works.
- **FAIL (backend):** anything clips at 400 px or wider; the title, counter, text field or summary clips at 320 or 360; the row clips at a wider width than described (for example from wrong DPI scaling); or content is stretched, stale or misplaced.
- Do not file a new or worse clip as baseline.

## 3. Windows (Win32 + D3D11)

**Devices:** x86_64 Windows 10 or 11 (from the generated manifest's `supportedOS`) with a D3D11 GPU. A second monitor with a different scale is needed for Z2. Optional: touch or pen (`WM_POINTER*`).

**Prerequisites:** Visual Studio Build Tools with *Desktop development with C++* and the Windows SDK, which supplies `cl` and `fxc.exe`. If `fxc.exe` cannot be started, the `cuju-windows` build script falls back to runtime shader compilation **without a warning**. A warning appears only when `fxc` runs and fails. Record whether `fxc.exe` was on `PATH`. You also need Rust (`x86_64-pc-windows-msvc`) and `clever 0.3.0` on `PATH`: the Rust build scripts run `clever` (`CUJU_CLEVER_BIN` overrides it). If `clever` is not available on Windows, record **BLOCKED**. Run everything in a Visual Studio x64 Native Tools PowerShell prompt (the prompt `build_windows.ps1` expects), from the cuju checkout root:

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

- `build` prints `cuju build ok (windows, debug, native): … target_triple=x86_64-pc-windows-msvc, host=cuju_host.dll (via cuju_host_bridge.lib), helper=…\build_windows.ps1 …`.
- On Windows, `cuju build` already writes `cuju_smoke.exe` and `cuju_host.dll`. The helper script rebuilds `cuju-host` and the bridge with `cargo build --target`, recompiles the app with `clever c --exe`, and overwrites both files. The app you test is the helper's output.
- The script ends with `Windows package ready in …`. `dist\windows\` then holds `cuju_smoke.exe` and `cuju_host.dll`. If the script warns `mt.exe not found`, the manifest (PerMonitorV2 DPI) was not embedded: record that.

**Extras:** Snap layouts. Microsoft Pinyin or Japanese IME (T2/T3). Ctrl+C / Ctrl+V (K2). Mouse wheel and touch on the Gallery `List` page. Change the dark mode in *Settings → Personalization → Colors* (P2).

## 4. macOS (AppKit + Metal)

**Devices:** a Mac on macOS 12 or later (the generated `LSMinimumSystemVersion`). Apple silicon is the default target. For an Intel Mac, set `MACOS_RUST_TARGET=x86_64-apple-darwin` and add that target. Use a Retina display and a non-Retina display for Z2 if you have both.

**Prerequisites:** Xcode or the Command Line Tools (`xcrun`, `install_name_tool`, `codesign`). The Metal shader library is precompiled when `xcrun metal` is available. You also need Rust with `aarch64-apple-darwin` and `clever 0.3.0` on `PATH`. From the checkout root:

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

- `build` prints `cuju build ok (macos, debug, native): … target_triple=aarch64-apple-darwin, host=libcuju_host.dylib (via libcuju_host_bridge.a) …`. On a host that is not a Mac it prints `staged` (C3) instead.
- On a Mac, `cuju build` already fills the bundle. The helper script rebuilds `cuju-host` and the bridge, recompiles the executable with `clever c --exe`, and overwrites the binary and dylib in the bundle. The app you test is the helper's output.
- The script ends with `macOS app bundle ready: …/cuju-smoke.app`. The bundle is ad-hoc signed (`codesign --sign -`).
- To capture stderr, start `…/cuju-smoke.app/Contents/MacOS/cuju_smoke` from Terminal.

**Extras:** full screen (green button). Pinyin or Japanese input source: the candidate window must sit next to the caret (T2). Trackpad scrolling on the Gallery `List` page. Cmd+C / Cmd+V (K2). *Appearance* changes in System Settings (P2). Cmd+Q (Q1).

## 5. Android (Vulkan)

**Devices:** a physical **arm64-v8a** phone or tablet on Android 8.0 or later (API 26, the generated `minSdk`; `targetSdk` is 35). It must support **Vulkan 1.1**: the generated manifest requires `android.hardware.vulkan.version` `0x401000`. An x86_64 emulator counts as level **E** only.

**Prerequisites:** a Linux or macOS build host (`build_android.sh` is bash). You need:

- The Android SDK with platform 35, CMake and an NDK. Release verification used NDK `27.2.12479018`. Set `ANDROID_HOME` and `ANDROID_NDK_HOME`.
- JDK 17.
- `gradle` on `PATH`, compatible with Android Gradle Plugin 8.7.2. No `gradlew` is generated. You can also open the project in Android Studio.
- `cargo install cargo-ndk` and `rustup target add aarch64-linux-android x86_64-linux-android`.
- `clever 0.3.0`, and `adb`.

Run the §1 `cargo ndk` checks first. Then, from the checkout root:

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

- `build` prints `cuju build ok (android, debug, staged): … target_triple=aarch64-linux-android,x86_64-linux-android, host=libcuju_host.so (via libcuju_host_bridge.a), helper=…/build_android.sh …`. Android is always `staged`: the APK comes only from the script.
- The script builds `libcuju_host.so` into `app/src/main/jniLibs/{arm64-v8a,x86_64}/`, stages `libcuju_host_bridge.a` into `app/src/main/cpp/prebuilt/<abi>/`, generates `cuju_app.c`, and runs `gradle assembleDebug`. The APK path above is the Android Gradle Plugin default.
- `cuju dev --target android` is rejected by design, with a hint to use `cuju build`.
- Record the device with `adb shell getprop ro.product.model`, `ro.build.version.release` and `ro.product.cpu.abi`.

**Extras:**

- Gboard Pinyin or Japanese (T2/T3). Candidates in Gboard's suggestion strip are expected.
- Portrait width in dp against §2.3. Many phones are 360–412 dp wide.
- A hardware keyboard, if available (K1/K2).
- The soft keyboard resizes the content (`adjustResize` and IME insets).
- Rotation and split-screen (Z1).
- Back gesture or button (Q1, `OnBackInvokedCallback`).
- Home, then return; screen off, then on (P1).
- Quick-settings dark theme (P2).
- Changing the system font size: record whether the app survives it. `fontScale` is not in the activity's `configChanges`, so the activity is recreated.

## 6. iOS (UIKit + Metal)

**Devices:** a physical iPhone or iPad on iOS 15.0 or later (the generated `MinimumOSVersion`). The Simulator counts as level **E** only, and needs an Apple-silicon Mac (`aarch64-apple-ios-sim`).

**Prerequisites:**

- A Mac with Xcode.
- [XcodeGen](https://github.com/yonaskolb/XcodeGen) on `PATH`.
- `rustup target add aarch64-apple-ios aarch64-apple-ios-sim`.
- `clever 0.3.0`.
- An Apple developer team for signing on a device.

Optional C2 check: `cargo check --locked --manifest-path native/Cargo.toml --target aarch64-apple-ios -p cuju-host`. Then, from the checkout root:

```bash
CUJU="$PWD"; SMOKE="$HOME/cuju-smoke"
cargo build --release --locked --manifest-path native/Cargo.toml -p cuju-cli
native/target/release/cuju new cuju-smoke --dir "$SMOKE" --cuju-path "$CUJU" --app-id org.example.cujusmoke
# apply the §2.1 text field patch, then:
clever check "$SMOKE/src/main.clvr"
native/target/release/cuju doctor "$SMOKE"
native/target/release/cuju build "$SMOKE" --target ios
"$SMOKE/dist/ios/build_ios.sh" device      # `simulator` for level E
open "$SMOKE/dist/ios/cuju-smoke.xcodeproj"
```

**Expected output:**

- `build` prints `cuju build ok (ios, debug, staged): … target_triple=aarch64-apple-ios,aarch64-apple-ios-sim, host=libcuju_host.dylib (via libcuju_host_bridge.a), helper=…/build_ios.sh …`.
- The script copies `libcuju_host.dylib` into `Frameworks/` and `libcuju_host_bridge.a` into `Libraries/`, generates `Generated/cuju_app.c`, runs `xcodegen generate`, then runs `xcodebuild … -sdk iphoneos CODE_SIGNING_ALLOWED=NO build`. That build is unsigned, so it is level **N** only.
- **Device run:** in Xcode, select target `cuju-smoke`, choose a team under *Signing & Capabilities*, select the device, and press Run. Changing the bundle ID for signing is a deviation: record it. The Xcode console is the log.

**Extras:**

- Japanese or Pinyin keyboard (T2/T3). Candidates in the keyboard's suggestion bar are expected.
- Portrait width in points against §2.3.
- The keyboard shows and hides, and the content stays inside the safe area.
- Rotation (Z1).
- Home, then return; lock, then unlock (P1).
- Control Center dark mode (P2).
- On iPad: a hardware keyboard (K1/K2) and Split View (Z1).

## 7. Result record

A platform **passes** a release only at level **D**, with every step `PASS` or a justified `N/A` on at least one listed device. A §2.3 baseline clip is not a failure. Anything else is `FAIL`. If a prerequisite cannot be met, the result is `BLOCKED`, which is not a pass.

Copy this block once per platform, device and level, and file it with that release's verification record. `.agents/docs/release-verification.md` is the assessment of `d45ac77`. Its §6 is the record for that first preview tag, so later releases start their own record. Attach the evidence. Do not edit past records.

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
