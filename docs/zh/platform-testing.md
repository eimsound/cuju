# 平台测试：Windows、macOS、Android 与 iOS

本文是 [`.agents/docs/release-verification.md`](https://github.com/eimsound/cuju/blob/main/.agents/docs/release-verification.md) **S3** 要求为四个实验性平台准备的真机 smoke 流程，基于提交 `b3e3e2d` 编写。文档本身不记录测试结论，每次验证应填写第 7 节模板并随对应发布记录存档。

在公开源码预览期，Windows、macOS、Android 与 iOS 均为**实验性**支持。按 S3 规则，某个平台必须连续两个版本在真机上通过验证，才能升级为“已支持”。Linux 与 Web 的验证流程见 [`.agents/docs/release-verification.md`](https://github.com/eimsound/cuju/blob/main/.agents/docs/release-verification.md) §5.1。

## 1. 证据等级

每条结果旁都必须注明证据等级。C1、C2、C3 与 N 只涉及编译、检查或打包，E 运行在模拟器上，均不能算作真机证明。

| 等级 | 含义 | 是否为真机证明 |
| --- | --- | --- |
| **C1** 宿主单元测试 | 在 Linux 上运行 `cargo test -p cuju-windows -p cuju-macos -p cuju-android -p cuju-ios`，只执行平台无关逻辑 | 否 |
| **C2** 跨目标检查 | Android 执行 `cargo ndk ... check`，或在 Mac 上执行 `cargo check --target aarch64-apple-ios`，只编译不运行 | 否 |
| **C3** 生成平台包 | 在其他主机上执行 `cuju build --target <os>` 报告 `staged`；`cuju doctor` 的 `[ready]` / `[cross-check-only]` / `[missing]` 也只描述工具链状态 | 否 |
| **N** 原生构建 | 在目标操作系统与 SDK 上完成打包（第 3 至 6 节），但不运行应用 | 否 |
| **E** 模拟器 | Android 模拟器（`x86_64`）或 iOS Simulator，单独记录 | 否 |
| **D** 真机验证 | 在物理硬件上跑完第 2 节全部检查项 | **是**（仅此等级计入 S3） |

在第 3 至 6 节构建前，应确认 `cuju doctor` 将目标标为 `[ready]`。需要注意 `[ready]` 只检查 Rust 目标与核心编译器（MSVC、`xcrun` 或 NDK + `cargo-ndk`），不检查 JDK、Gradle、CMake、Android 平台包、XcodeGen、`mt.exe` 或签名配置，因此仍需按各节自行核对前置依赖。标为 `[ready]` 的行也可能附带 `hint:`（例如缺少 `fxc`）。

### Linux 侧交叉检查（C1、C2）

在仓库根目录执行，需先满足[快速上手](quickstart.md)中的 Linux 核心前置依赖；Android 检查还需安装 `cargo-ndk`、NDK（`ANDROID_NDK_HOME`）以及 `rustup target add aarch64-linux-android x86_64-linux-android`。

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

`-P 26` 与生成的 `minSdk`（`ANDROID_MIN_SDK`）一致。Windows、macOS 与 iOS 在 Linux 上缺少 MSVC 或 Apple SDK，因此没有 Linux 侧 C2 检查。所有运行结果都应按第 7 节记录。

## 2. 真机检查清单

### 2.1 测试应用

- **Starter 应用（全平台）。** 用 `cuju new` 创建（第 3 至 6 节）。移动端打包直接编译清单入口（`clever c --caps=host`），要求应用自带 `fun main`。Starter 具备 `fun main`，而 Gallery 没有，因此无法打包到 Android 或 iOS。
- **输入框补丁（T1 至 T4、K2 与 F1 必需）。** Starter 默认不含文本输入框。构建前，在 `<project>/src/main.clvr` 中紧接 `label("app.counter"` 所在行之后插入以下代码，再运行 `clever check <project>/src/main.clvr`，并将该补丁记入 Deviations：

    ```clever
        val _smokeText = textField(
          "app.smoke.input",
          placeholder = "Type ASCII / 中文 / Emoji",
          width = f32Min(420.0f32, contentW - 32.0f32),
          height = 34.0f32
        )
    ```

- **Gallery（仅 Windows 与 macOS 可选加测）。** 在仓库根目录运行 `cargo run --release --locked --manifest-path native/Cargo.toml -p cuju-runner`，包含 `Overview`、`Controls`、`Text`、`Vector` 与 `List` 五页，其中 `Text` 页内置 IME 输入框与 RTL 开关。

### 2.2 检查步骤

每一步标记为 `PASS`、`FAIL` 或 `N/A`（注明原因）。凡出现崩溃、卡死、黑屏/花屏或无法完成的步骤，均判定为 `FAIL`。

| 编号 | 步骤 | 通过标准 |
| --- | --- | --- |
| L1 | 启动打包后的应用。 | 数秒内显示标题、`Counter: 0` 与补丁输入框；视口宽度在 400 逻辑像素及以上时无裁切（更窄见 2.3 节）。 |
| R1 | 检查画面渲染；桌面端同时检查非 100% 显示缩放。 | 文字清晰，卡片阴影与圆角正常，无闪烁或残留帧。 |
| I1 | 用鼠标或触摸依次点击 `+` 3 次、`-` 1 次，再点击 `Reset`。 | 计数器依次变为 `2` 与 `0`，`Total clicks` 依次变为 `4` 与 `5`。 |
| I2 | 连续点击主题按钮两次。 | 标签在 `Theme: Dark` 与 `Theme: Light` 之间切换，配色即时更新。 |
| K1 | 使用实体键盘按 `Tab` 遍历控件，并在 `+` 上按 `Space` 或 `Enter`。 | 焦点框在控件间移动，聚焦按钮正常触发。无实体键盘记 `N/A`。 |
| K2 | 仅限实体键盘：在输入框选中文本（`Shift`+方向键或 Ctrl/Cmd+A），执行复制、粘贴与剪切（Windows/Android 用 Ctrl，macOS/iPad 用 Cmd）。 | 选区准确复制、剪切并单次粘贴到光标处，且能粘贴到其他应用。无实体键盘记 `N/A`；若另测触控选择，记入平台加测项。 |
| T1 | 聚焦输入框，输入 ASCII、按 Backspace 并移动光标（方向键、点击或轻触）；移动端使用软键盘。 | 每次按键只生效一次，光标位置准确；移动端软键盘弹出且输入框保持在键盘上方可见。 |
| T2 | 使用中日韩 IME（拼音、日文或韩文）组合输入并提交。 | 预编辑文本内联显示在光标处；Windows 与 macOS 的候选窗紧贴光标，移动端使用键盘候选栏即可；提交后文本只插入一次。 |
| T3 | 开始 IME 组合后转移焦点（点击/轻触按钮或切换应用）。 | 不残留预编辑文本，也不重复提交字符。 |
| T4 | 输入一个 emoji 并按 Backspace。 | 显示为单个字形，按一次 Backspace 完整删除。 |
| Z1 | 调整尺寸：桌面端缩放到约 320 与 360 逻辑像素宽（320 为 starter 的 `min_width`），再最大化与还原；移动端测试竖屏（记录 dp 宽度）并旋转到横屏。 | 每帧正确重排，无拉伸或残留；裁切按 2.3 节基线判定。 |
| Z2 | 运行中切换显示缩放（拖到不同缩放显示器或调整系统缩放）。 | 应用按新缩放清晰重绘。移动端记 `N/A`。 |
| F1 | 切换到其他应用再切回（Alt+Tab / Cmd+Tab / 任务切换 / Home）。 | 输入焦点正常恢复，输入框保留原有内容。 |
| P1 | 生命周期：桌面端最小化后恢复；移动端切后台、锁屏/解锁后再回到前台。 | 渲染正常恢复，无黑帧、无崩溃。 |
| P2 | 点击主题按钮前（或重启后）切换系统暗色模式。 | 应用跟随系统主题切换。 |
| Q1 | 退出：桌面端关窗或 Cmd+Q；Android 返回键；移动端上划关闭。 | 进程干净退出，无崩溃弹窗或崩溃日志。 |
| A1 | 可选：使用讲述人、VoiceOver 或 TalkBack 测试。 | 按钮能播报对应标签文本。 |

各平台专属加测项列于第 3 至 6 节。

### 2.3 Starter 布局基线（`b3e3e2d`）

在提交 `b3e3e2d` 上，starter 的操作按钮行采用固定宽度且不换行：`-`（56 px）、`+`（56 px）、`Reset`（80 px）与主题按钮（120 px）加上三处 8 px 间距，总宽 336 逻辑像素。叠加上下左右各 16 px 根内边距与 16 px 卡片内边距后，至少需要约 **400 逻辑像素** 的视口宽度才能留出对称边距；368 至 400 px 之间会侵入卡片右侧内边距，低于 368 px 时窗口右缘会裁切主题按钮。其余内容均自适应视口（卡片宽度 = 视口宽减 32，补丁输入框宽 = `min(420, card - 32)`）。

这是当时生成的 starter 布局限制，应与平台后端结果分开记录：

- 分别测试 320 px、360 px 与宽视口（400 px 及以上，如默认 960×640、最大化或横屏），在第 7 节 *Starter layout* 栏记录各宽度下完整可见的按钮。
- 若所用版本已改用 `wrap` 使操作行自动换行，请在 *Deviations* 栏注明，上述 `b3e3e2d` 裁切基线不再适用。
- **属于基线而非 FAIL：** 在 `b3e3e2d` 上，低于 400 px 时操作行按上述尺寸溢出或裁切，且按钮可见部分仍可正常点击。
- **判定为 FAIL（后端问题）：** 400 px 及以上出现任何裁切；320 或 360 px 下标题、计数器、输入框或摘要被裁切；操作行在超过 400 px 时就被裁切（例如 DPI 缩放错误）；或内容拉伸、残留、错位。

## 3. Windows（Win32 + D3D11）

**设备要求。** 支持 D3D11 GPU 的 `x86_64` Windows 10 或 11 机器（与生成清单的 `supportedOS` 一致）。测试 Z2 需连接另一台不同缩放比例的显示器；触控或手写笔（`WM_POINTER*`）为可选项。

**前置条件。** 安装带“使用 C++ 的桌面开发”工作负载的 Visual Studio Build Tools 与 Windows SDK（提供 `cl` 与 `fxc.exe`）。若 `fxc.exe` 无法启动，`cuju-windows` 构建脚本会静默回退到运行期着色器编译而不打印警告（只有 `fxc` 执行失败时才会警告），因此需记录 `PATH` 上是否存在 `fxc.exe`。同时需备好 Rust（`x86_64-pc-windows-msvc`）与 `clever 0.3.0`（可用 `CUJU_CLEVER_BIN` 覆盖）；若 Windows 上缺少 `clever`，结果记为 **BLOCKED**。在 Visual Studio x64 Native Tools PowerShell 中于仓库根目录执行：

```powershell
$Cuju = (Get-Location).Path
$Smoke = Join-Path $HOME 'cuju-smoke'
cargo build --release --locked --manifest-path native/Cargo.toml -p cuju-cli
native\target\release\cuju.exe new cuju-smoke --dir $Smoke --cuju-path $Cuju --app-id org.example.cujusmoke
# 应用 2.1 节输入框补丁后再继续：
clever check (Join-Path $Smoke 'src\main.clvr')
native\target\release\cuju.exe doctor $Smoke
native\target\release\cuju.exe build $Smoke --target windows
powershell -ExecutionPolicy Bypass -File (Join-Path $Smoke 'dist\windows\build_windows.ps1')
& (Join-Path $Smoke 'dist\windows\cuju_smoke.exe')
```

**预期输出：**

- `cuju build` 输出 `cuju build ok (windows, debug, native): ... target_triple=x86_64-pc-windows-msvc, host=cuju_host.dll (via cuju_host_bridge.lib), helper=...\build_windows.ps1 ...`。
- 在 Windows 上，`cuju build` 已写入 `cuju_smoke.exe` 与 `cuju_host.dll`；`build_windows.ps1` 会再调用 `cargo build --target` 重编 `cuju-host` 与桥、用 `clever c --exe` 重编应用并覆盖两者，测试时以辅助脚本产物为准。
- 脚本以 `Windows package ready in ...` 结束，`dist\windows\` 内包含 `cuju_smoke.exe` 与 `cuju_host.dll`。若提示 `mt.exe not found`，说明未嵌入 PerMonitorV2 DPI 清单，需记录。

**平台加测项。** 贴靠布局（Snap layouts）、微软拼音或日文 IME（T2/T3）、Ctrl+C / Ctrl+V（K2）、Gallery `List` 页滚轮与触控滚动，以及在“设置 → 个性化 → 颜色”切换暗色模式（P2）。

## 4. macOS（AppKit + Metal）

**设备要求。** 运行 macOS 12 及以上的 Mac（与生成的 `LSMinimumSystemVersion` 一致）。默认目标为 Apple Silicon（`aarch64-apple-darwin`）；Intel Mac 需设置 `MACOS_RUST_TARGET=x86_64-apple-darwin` 并安装对应 Rust 目标。测试 Z2 时尽量准备 Retina 与非 Retina 双屏。

**前置条件。** Xcode 或 Command Line Tools（`xcrun`、`install_name_tool`、`codesign`）、含 `aarch64-apple-darwin` 的 Rust，以及 `PATH` 上的 `clever 0.3.0`。检测到 `xcrun metal` 时会在构建期预编译 Metal 着色器库。在仓库根目录执行：

```bash
CUJU="$PWD"; SMOKE="$HOME/cuju-smoke"
cargo build --release --locked --manifest-path native/Cargo.toml -p cuju-cli
native/target/release/cuju new cuju-smoke --dir "$SMOKE" --cuju-path "$CUJU" --app-id org.example.cujusmoke
# 应用 2.1 节输入框补丁后再继续：
clever check "$SMOKE/src/main.clvr"
native/target/release/cuju doctor "$SMOKE"
native/target/release/cuju build "$SMOKE" --target macos
"$SMOKE/dist/macos/build_macos.sh"
open "$SMOKE/dist/macos/cuju-smoke.app"
```

**预期输出：**

- `cuju build` 输出 `cuju build ok (macos, debug, native): ... target_triple=aarch64-apple-darwin, host=libcuju_host.dylib (via libcuju_host_bridge.a) ...`；在非 macOS 主机上则输出 `staged`（C3）。
- 在 Mac 上，`cuju build` 已生成 bundle，`build_macos.sh` 会重建 `cuju-host` 与桥、用 `clever c --exe` 重编可执行文件并覆盖 bundle 内文件，测试以辅助脚本产物为准。
- 脚本以 `macOS app bundle ready: .../cuju-smoke.app` 结束，并对 bundle 执行 ad-hoc 签名（`codesign --sign -`）。
- 如需查看 `stderr`，可在终端直接运行 `.../cuju-smoke.app/Contents/MacOS/cuju_smoke`。

**平台加测项。** 绿色全屏按钮、拼音或日文输入法（候选窗紧贴光标，T2）、Gallery `List` 页触控板滚动、Cmd+C / Cmd+V（K2）、系统设置“外观”切换（P2）与 Cmd+Q（Q1）。

## 5. Android（Vulkan）

**设备要求。** 运行 Android 8.0 及以上（API 26 `minSdk`，API 35 `targetSdk`）且支持 **Vulkan 1.1**（`android.hardware.vulkan.version` `0x401000`）的物理 `arm64-v8a` 手机或平板。`x86_64` 模拟器只计为 **E** 级。

**前置条件。** Linux 或 macOS 构建主机（`build_android.sh` 为 bash 脚本），需准备：

- 含 platform 35、CMake 与 NDK（发布验证使用 `27.2.12479018`）的 Android SDK，并导出 `ANDROID_HOME` 与 `ANDROID_NDK_HOME`。
- JDK 17。
- 与 Android Gradle Plugin 8.7.2 兼容的 `gradle`（不生成 `gradlew`，也可用 Android Studio 打开）。
- `cargo install cargo-ndk` 与 `rustup target add aarch64-linux-android x86_64-linux-android`。
- `clever 0.3.0` 与 `adb`。

先运行第 1 节的 `cargo ndk` 检查，再在仓库根目录执行：

```bash
CUJU="$PWD"; SMOKE="$HOME/cuju-smoke"
cargo build --release --locked --manifest-path native/Cargo.toml -p cuju-cli
native/target/release/cuju new cuju-smoke --dir "$SMOKE" --cuju-path "$CUJU" --app-id org.example.cujusmoke
# 应用 2.1 节输入框补丁后再继续：
clever check "$SMOKE/src/main.clvr"
native/target/release/cuju doctor "$SMOKE"
native/target/release/cuju build "$SMOKE" --target android
"$SMOKE/dist/android/build_android.sh"
adb install -r "$SMOKE/dist/android/app/build/outputs/apk/debug/app-debug.apk"
adb shell am start -n org.example.cujusmoke/.MainActivity
adb logcat --pid="$(adb shell pidof -s org.example.cujusmoke)"
```

**预期输出：**

- `cuju build` 输出 `cuju build ok (android, debug, staged): ... target_triple=aarch64-linux-android,x86_64-linux-android, host=libcuju_host.so (via libcuju_host_bridge.a), helper=.../build_android.sh ...`。Android 始终为 `staged`，APK 仅由 `build_android.sh` 生成。
- `build_android.sh` 将 `libcuju_host.so` 编译进 `app/src/main/jniLibs/{arm64-v8a,x86_64}/`，将 `libcuju_host_bridge.a` 放入 `app/src/main/cpp/prebuilt/<abi>/`，生成 `cuju_app.c` 并执行 `gradle assembleDebug`。
- `cuju dev --target android` 按设计直接拒绝，提示改用 `cuju build`。
- 用 `adb shell getprop ro.product.model`、`ro.build.version.release` 与 `ro.product.cpu.abi` 记录设备信息。

**平台加测项：**

- Gboard 拼音或日文输入法（T2/T3），候选词显示在 Gboard 候选栏属正常行为。
- 对照 2.3 节记录竖屏宽度（dp），多数手机为 360 至 412 dp。
- 若有外接实体键盘，测试 K1/K2。
- 软键盘弹出时内容重排（`adjustResize` 与 IME insets）。
- 屏幕旋转与分屏（Z1）。
- 返回手势或返回键（Q1，`OnBackInvokedCallback`）。
- 回到主屏再切回，以及息屏亮屏（P1）。
- 下拉快捷设置切换暗色主题（P2）。
- 调整系统字体大小：记录应用是否能正常经历 Activity 重建（`fontScale` 不在 `configChanges` 列表中）。

## 6. iOS（UIKit + Metal）

**设备要求。** 运行 iOS 15.0 及以上的物理 iPhone 或 iPad（与生成的 `MinimumOSVersion` 一致）。iOS Simulator 只计为 **E** 级，且需要 Apple Silicon Mac（`aarch64-apple-ios-sim`）。

**前置条件：**

- 安装有 Xcode 的 Mac。
- `PATH` 上已安装 [XcodeGen](https://github.com/yonaskolb/XcodeGen)。
- `rustup target add aarch64-apple-ios aarch64-apple-ios-sim`。
- `clever 0.3.0`。
- 用于真机签名的 Apple Developer 团队账号。

可选 C2 检查：`cargo check --locked --manifest-path native/Cargo.toml --target aarch64-apple-ios -p cuju-host`。然后在仓库根目录执行：

```bash
CUJU="$PWD"; SMOKE="$HOME/cuju-smoke"
cargo build --release --locked --manifest-path native/Cargo.toml -p cuju-cli
native/target/release/cuju new cuju-smoke --dir "$SMOKE" --cuju-path "$CUJU" --app-id org.example.cujusmoke
# 应用 2.1 节输入框补丁后再继续：
clever check "$SMOKE/src/main.clvr"
native/target/release/cuju doctor "$SMOKE"
native/target/release/cuju build "$SMOKE" --target ios
"$SMOKE/dist/ios/build_ios.sh" device      # E 级测试传 `simulator`
open "$SMOKE/dist/ios/cuju-smoke.xcodeproj"
```

**预期输出：**

- `cuju build` 输出 `cuju build ok (ios, debug, staged): ... target_triple=aarch64-apple-ios,aarch64-apple-ios-sim, host=libcuju_host.dylib (via libcuju_host_bridge.a), helper=.../build_ios.sh ...`。
- `build_ios.sh` 将 `libcuju_host.dylib` 拷入 `Frameworks/`、`libcuju_host_bridge.a` 拷入 `Libraries/`，生成 `Generated/cuju_app.c`，运行 `xcodegen generate`，再执行 `xcodebuild ... -sdk iphoneos CODE_SIGNING_ALLOWED=NO build`（未签名，仅属 **N** 级）。
- **真机运行。** 在 Xcode 中选中 target `cuju-smoke`，于 Signing & Capabilities 选择签名团队与真机设备后点击 Run。若为签名修改了 Bundle ID，需记入 Deviations；日志从 Xcode 控制台收集。

**平台加测项：**

- 拼音或日文键盘（T2/T3），候选词显示在键盘候选栏属正常行为。
- 对照 2.3 节记录竖屏宽度（pt）。
- 软键盘弹出与收起，且内容保持在安全区域内。
- 旋转屏幕（Z1）。
- 回到主屏再切回，以及锁屏解锁（P1）。
- 控制中心切换暗色模式（P2）。
- iPad 上测试实体键盘（K1/K2）与分屏 Split View（Z1）。

## 7. 结果记录模板

某个平台只有在 **D** 级下、至少一台设备全部步骤为 `PASS` 或合理 `N/A` 时才算通过发布验证（2.3 节基线裁切不判败），其余情况判为 `FAIL`。缺少前置条件时记为 `BLOCKED`，不算通过。

每个平台、设备与等级各复制一份下方模板，随对应发布版本的验证记录一起归档。[`.agents/docs/release-verification.md`](https://github.com/eimsound/cuju/blob/main/.agents/docs/release-verification.md) §6 保留了 `d45ac77` 预览评估的记录，后续版本应另起新记录，不要修改历史记录。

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
