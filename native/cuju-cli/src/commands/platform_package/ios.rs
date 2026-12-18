//! iOS (`--target ios`) Xcode / UIKit / Metal project scaffold generator.
//!
//! Produces `Info.plist` (`UIApplicationSceneManifest`, `UILaunchScreen`, ProMotion 120Hz),
//! lightweight Objective-C `CujuAppDelegate` & `CujuSceneDelegate` that schedule `cuju_app_main`
//! once on the main run loop after UIKit connects the `UIWindowScene` (letting `native/cuju-ios`
//! own the `UIWindow`, `CujuMetalView`, `CADisplayLink`, safe area insets, and keyboard
//! notifications), XcodeGen `project.yml`, and `build_ios.sh`.

use std::fs;
use std::path::{Path, PathBuf};

use crate::cli::{BuildArgs, BuildTarget};
use crate::codegen::ScannedAsset;
use crate::error::CliError;
use crate::manifest::{CleverManifest, CujuManifest};

use super::sanitize::{
    escape_shell_single_quoted, escape_xml, escape_yaml_double_quoted,
    sanitize_apple_bundle_identifier, sanitize_bundle_filename,
};
use super::{
    PackageHostLinkage, PlatformPackageSummary, ResolvedScriptRoots,
    bridge_library_name_for_target, host_library_name_for_target,
    render_posix_script_root_preamble, resolve_script_roots, write_executable_script,
    write_text_file,
};

pub(crate) const IOS_MINIMUM_VERSION: &str = "15.0";

/// Generates an XcodeGen-compatible iOS/UIKit/Metal project scaffold under `output_directory`.
pub(crate) fn package_ios(
    project_directory: &Path,
    output_directory: &Path,
    manifest: &CujuManifest,
    clever_manifest: &CleverManifest,
    scanned_assets: &[ScannedAsset],
    arguments: &BuildArgs,
) -> Result<
    (
        PathBuf,
        PathBuf,
        PathBuf,
        Option<PathBuf>,
        PlatformPackageSummary,
    ),
    CliError,
> {
    let ios_triples = BuildTarget::Ios.rust_target_triples();
    let ios_device_target_triple = ios_triples[0];
    let ios_simulator_target_triple = ios_triples[1];

    let host_library_name = host_library_name_for_target(BuildTarget::Ios)?;
    let bridge_library_name = bridge_library_name_for_target(BuildTarget::Ios)?;
    let script_roots = resolve_script_roots(project_directory, clever_manifest);

    let target_name = sanitize_bundle_filename(&manifest.app.name);
    let bundle_identifier =
        sanitize_apple_bundle_identifier(&manifest.app.app_id, &manifest.app.name);

    let sources_directory = output_directory.join("Sources");
    let generated_directory = output_directory.join("Generated");
    let resources_directory = output_directory.join("Resources");
    let frameworks_directory = output_directory.join("Frameworks");
    let libraries_directory = output_directory.join("Libraries");
    for directory in [
        &sources_directory,
        &generated_directory,
        &resources_directory,
        &frameworks_directory,
        &libraries_directory,
    ] {
        fs::create_dir_all(directory).map_err(|error| {
            CliError::io(format!("failed to create {}", directory.display()), error)
        })?;
    }

    // 1. Copy assets & write assets metadata into `Resources/`
    crate::commands::build::copy_assets(scanned_assets, &resources_directory.join("assets"))?;
    let (assets_manifest, assets_bundle) = crate::commands::build::write_assets_metadata(
        scanned_assets,
        &resources_directory,
        manifest.assets.embed,
    )?;

    // 2. Write `Info.plist`
    let info_plist_path = output_directory.join("Info.plist");
    write_text_file(
        &info_plist_path,
        &render_ios_info_plist(manifest, &bundle_identifier, &target_name),
    )?;

    // 3. Write Objective-C `Sources/CujuAppDelegate.{h,m}`, `Sources/CujuSceneDelegate.{h,m}`,
    // and placeholder `Generated/cuju_app.c` (overwritten by `build_ios.sh` via `clever c --caps=host`)
    let app_delegate_header = sources_directory.join("CujuAppDelegate.h");
    let app_delegate_source = sources_directory.join("CujuAppDelegate.m");
    let scene_delegate_header = sources_directory.join("CujuSceneDelegate.h");
    let scene_delegate_source = sources_directory.join("CujuSceneDelegate.m");
    let generated_app_c_path = generated_directory.join("cuju_app.c");

    write_text_file(&app_delegate_header, &render_app_delegate_header())?;
    write_text_file(&app_delegate_source, &render_app_delegate_source())?;
    write_text_file(&scene_delegate_header, &render_scene_delegate_header())?;
    write_text_file(
        &scene_delegate_source,
        &render_scene_delegate_source(host_library_name),
    )?;
    write_text_file(&generated_app_c_path, &render_ios_generated_app_c_stub())?;

    // 4. Write XcodeGen `project.yml`
    let project_yaml_path = output_directory.join("project.yml");
    write_text_file(
        &project_yaml_path,
        &render_xcodegen_project_yaml(
            &target_name,
            &bundle_identifier,
            host_library_name,
            bridge_library_name,
        ),
    )?;

    // 5. Frameworks & Libraries placeholders
    let frameworks_placeholder = frameworks_directory.join(".gitkeep");
    write_text_file(
        &frameworks_placeholder,
        &format!("# Populated with {host_library_name} by ./build_ios.sh\n"),
    )?;
    let libraries_placeholder = libraries_directory.join(".gitkeep");
    write_text_file(
        &libraries_placeholder,
        &format!("# Populated with {bridge_library_name} by ./build_ios.sh\n"),
    )?;

    // 6. Executable `build_ios.sh`
    let helper_script_path = output_directory.join("build_ios.sh");
    write_executable_script(
        &helper_script_path,
        &render_ios_build_script(
            manifest,
            &script_roots,
            &target_name,
            host_library_name,
            bridge_library_name,
            ios_device_target_triple,
            ios_simulator_target_triple,
            arguments.release,
        ),
    )?;

    let mut generated_files = vec![
        info_plist_path,
        app_delegate_header,
        app_delegate_source,
        scene_delegate_header,
        scene_delegate_source,
        generated_app_c_path,
        project_yaml_path,
        frameworks_placeholder,
        libraries_placeholder,
        helper_script_path.clone(),
        assets_manifest.clone(),
    ];
    if let Some(bundle) = &assets_bundle {
        generated_files.push(bundle.clone());
    }

    let package_summary = PlatformPackageSummary {
        target: BuildTarget::Ios,
        target_triple: ios_triples.join(","),
        staged_only: true,
        host_linkage: PackageHostLinkage::DynamicHost {
            host_library_name: host_library_name.to_owned(),
            bridge_library_name: bridge_library_name.to_owned(),
        },
        helper_script: helper_script_path,
        generated_files,
    };

    Ok((
        PathBuf::new(),
        frameworks_directory.join(host_library_name),
        assets_manifest,
        assets_bundle,
        package_summary,
    ))
}

fn render_ios_info_plist(
    manifest: &CujuManifest,
    bundle_identifier: &str,
    executable_name: &str,
) -> String {
    let escaped_name = escape_xml(&manifest.app.name);
    let escaped_title = escape_xml(&manifest.app.title);
    let escaped_bundle_id = escape_xml(bundle_identifier);
    let numeric_bundle_version =
        crate::clever_ffi::normalize_apple_bundle_version(&manifest.app.version);
    let escaped_bundle_version = escape_xml(&numeric_bundle_version);
    let escaped_short_version = escape_xml(&manifest.app.version);
    let escaped_executable = escape_xml(executable_name);

    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key>
  <string>{escaped_name}</string>
  <key>CFBundleDisplayName</key>
  <string>{escaped_title}</string>
  <key>CFBundleIdentifier</key>
  <string>{escaped_bundle_id}</string>
  <key>CFBundleVersion</key>
  <string>{escaped_bundle_version}</string>
  <key>CFBundleShortVersionString</key>
  <string>{escaped_short_version}</string>
  <key>CFBundleExecutable</key>
  <string>{escaped_executable}</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>LSRequiresIPhoneOS</key>
  <true/>
  <key>MinimumOSVersion</key>
  <string>{IOS_MINIMUM_VERSION}</string>
  <key>UILaunchScreen</key>
  <dict/>
  <key>CADisableMinimumFrameDurationOnPhone</key>
  <true/>
  <key>UIApplicationSceneManifest</key>
  <dict>
    <key>UIApplicationSupportsMultipleScenes</key>
    <false/>
    <key>UISceneConfigurations</key>
    <dict>
      <key>UIWindowSceneSessionRoleApplication</key>
      <array>
        <dict>
          <key>UISceneConfigurationName</key>
          <string>Default Configuration</string>
          <key>UISceneDelegateClassName</key>
          <string>CujuSceneDelegate</string>
        </dict>
      </array>
    </dict>
  </dict>
  <key>UISupportedInterfaceOrientations</key>
  <array>
    <string>UIInterfaceOrientationPortrait</string>
    <string>UIInterfaceOrientationLandscapeLeft</string>
    <string>UIInterfaceOrientationLandscapeRight</string>
  </array>
</dict>
</plist>
"#
    )
}

fn render_app_delegate_header() -> String {
    String::from(
        r#"// Auto-generated by cuju build (target ios)
#import <UIKit/UIKit.h>

NS_ASSUME_NONNULL_BEGIN

@interface CujuAppDelegate : UIResponder <UIApplicationDelegate>
- (void)scheduleCleverApplicationLaunchIfNeeded;
@end

NS_ASSUME_NONNULL_END
"#,
    )
}

fn render_app_delegate_source() -> String {
    String::from(
        r#"// Auto-generated by cuju build (target ios)
// Schedules the Clever application entrypoint (`clever_main`) once on the main run loop
// after UIKit connects the primary `UIWindowScene`, without occupying the serial main GCD queue.
#import <dispatch/dispatch.h>
#import <stdint.h>

#import "CujuAppDelegate.h"
#import "CujuSceneDelegate.h"

// Clever application C entrypoint emitted by `clever c --caps=host` into `Generated/cuju_app.c`.
extern uint8_t clever_main(uint8_t *ioStorage);

@implementation CujuAppDelegate

- (void)runCleverApplicationEntrypoint {
    static _Alignas(16) uint8_t ioStorage[512] = {0};
    (void)clever_main(ioStorage);
}

- (void)scheduleCleverApplicationLaunchIfNeeded {
    static dispatch_once_t launchToken;
    dispatch_once(&launchToken, ^{
        // Schedule on the main NSRunLoop outside the serial main GCD queue so `IosPlatform::poll_once`
        // (`CFRunLoopRunInMode(kCFRunLoopDefaultMode, ...)`) re-entrantly services UIKit events,
        // `CADisplayLink`, `CFRunLoopTimer`, and `IosWaker`'s `dispatch_async_f(main_queue)` without
        // deadlocking the main queue.
        [self performSelector:@selector(runCleverApplicationEntrypoint)
                   withObject:nil
                   afterDelay:0.0];
    });
}

- (BOOL)application:(UIApplication *)application
    didFinishLaunchingWithOptions:(NSDictionary<UIApplicationLaunchOptionsKey, id> *)launchOptions {
    (void)application;
    (void)launchOptions;
    return YES;
}

- (UISceneConfiguration *)application:(UIApplication *)application
    configurationForConnectingSceneSession:(UISceneSession *)connectingSceneSession
                                   options:(UISceneConnectionOptions *)options {
    (void)application;
    (void)options;
    UISceneConfiguration *configuration =
        [[UISceneConfiguration alloc] initWithName:@"Default Configuration"
                                       sessionRole:connectingSceneSession.role];
    configuration.delegateClass = [CujuSceneDelegate class];
    return configuration;
}

@end

int main(int argumentCount, char * _Nullable argumentValues[_Nonnull]) {
    @autoreleasepool {
        return UIApplicationMain(
            argumentCount,
            argumentValues,
            nil,
            NSStringFromClass([CujuAppDelegate class])
        );
    }
}
"#,
    )
}

fn render_ios_generated_app_c_stub() -> String {
    String::from(
        r#"/* Auto-generated placeholder by cuju build (target ios).
 * Overwritten by ./build_ios.sh via `clever c --caps=host` before `xcodegen generate`.
 * Exports `clever_main(uint8_t *io_storage)` matching the Clever C backend (`--caps=host`).
 */
#include <stdint.h>

uint8_t clever_main(uint8_t *io_storage) {
    (void)io_storage;
    return 0;
}
"#,
    )
}

fn render_scene_delegate_header() -> String {
    String::from(
        r#"// Auto-generated by cuju build (target ios)
#import <UIKit/UIKit.h>

NS_ASSUME_NONNULL_BEGIN

@interface CujuSceneDelegate : UIResponder <UIWindowSceneDelegate>
@end

NS_ASSUME_NONNULL_END
"#,
    )
}

fn render_scene_delegate_source(host_library_name: &str) -> String {
    format!(
        r#"// Auto-generated by cuju build (target ios)
// Lightweight UIWindowSceneDelegate for Cuju on iOS.
//
// Runtime integration notes:
// - `{host_library_name}` is embedded under `<App>.app/Frameworks/{host_library_name}` and resolved
//   by `cuju-host-bridge` via `<exe_dir>/Frameworks/{host_library_name}` for the `cuju_host_*` C ABI
//   defined in `native/cuju-host-abi/src/lib.rs`.
// - `native/cuju-ios` (`IosPlatform` / `IosWindow`) is the single owner of the native window,
//   `CujuMetalView` (`CAMetalLayer`), frame display link, safe area insets, and keyboard
//   notifications.
// - Once UIKit connects the `UIWindowScene`, this delegate triggers `CujuAppDelegate` to schedule
//   `cuju_app_main` on the next turn of the main run loop so `active_ui_window_scene()` finds the
//   connected scene.
#import "CujuAppDelegate.h"
#import "CujuSceneDelegate.h"

@implementation CujuSceneDelegate

- (void)scene:(UIScene *)scene
    willConnectToSession:(UISceneSession *)session
                 options:(UISceneConnectionOptions *)connectionOptions {{
    (void)session;
    (void)connectionOptions;
    if (![scene isKindOfClass:[UIWindowScene class]]) {{
        return;
    }}

    id<UIApplicationDelegate> applicationDelegate = UIApplication.sharedApplication.delegate;
    if ([applicationDelegate isKindOfClass:[CujuAppDelegate class]]) {{
        [(CujuAppDelegate *)applicationDelegate scheduleCleverApplicationLaunchIfNeeded];
    }}
}}

@end
"#
    )
}

fn render_xcodegen_project_yaml(
    target_name: &str,
    bundle_identifier: &str,
    host_library_name: &str,
    bridge_library_name: &str,
) -> String {
    let escaped_target = escape_yaml_double_quoted(target_name);
    let escaped_bundle_id = escape_yaml_double_quoted(bundle_identifier);
    let bundle_prefix = bundle_identifier
        .rsplit_once('.')
        .map_or("org.cuju", |(prefix, _)| prefix);
    let escaped_prefix = escape_yaml_double_quoted(bundle_prefix);
    let escaped_host_library = escape_yaml_double_quoted(host_library_name);
    let escaped_bridge_library = escape_yaml_double_quoted(bridge_library_name);

    format!(
        r#"# Auto-generated by cuju build (target ios) — XcodeGen specification
name: "{escaped_target}"
options:
  bundleIdPrefix: "{escaped_prefix}"
  deploymentTarget:
    iOS: "{IOS_MINIMUM_VERSION}"

targets:
  "{escaped_target}":
    type: application
    platform: iOS
    deploymentTarget: "{IOS_MINIMUM_VERSION}"
    sources:
      - path: Sources
      - path: Generated
      - path: Resources
        type: folder
    settings:
      base:
        INFOPLIST_FILE: Info.plist
        PRODUCT_BUNDLE_IDENTIFIER: "{escaped_bundle_id}"
        LD_RUNPATH_SEARCH_PATHS:
          - "$(inherited)"
          - "@executable_path/Frameworks"
        LIBRARY_SEARCH_PATHS:
          - "$(inherited)"
          - "$(PROJECT_DIR)/Libraries"
        OTHER_LDFLAGS:
          - "$(inherited)"
          - "-force_load"
          - "$(PROJECT_DIR)/Libraries/{escaped_bridge_library}"
    dependencies:
      - framework: "Frameworks/{escaped_host_library}"
        embed: true
        link: false
      - sdk: UIKit.framework
      - sdk: Metal.framework
      - sdk: QuartzCore.framework
      - sdk: CoreText.framework
      - sdk: CoreGraphics.framework
      - sdk: ImageIO.framework
      - sdk: Foundation.framework
"#
    )
}

#[allow(clippy::too_many_arguments)]
fn render_ios_build_script(
    manifest: &CujuManifest,
    script_roots: &ResolvedScriptRoots,
    target_name: &str,
    host_library_name: &str,
    bridge_library_name: &str,
    ios_device_target_triple: &str,
    ios_simulator_target_triple: &str,
    release: bool,
) -> String {
    let cargo_profile_flag = if release { "--release" } else { "" };
    let cargo_profile_folder = if release { "release" } else { "debug" };
    let clever_opt_flag = if release { "" } else { "--no-opt" };
    let xcode_configuration = if release { "Release" } else { "Debug" };

    let root_preamble = render_posix_script_root_preamble(script_roots);
    let entry_quoted = escape_shell_single_quoted(&manifest.app.entry);
    let target_quoted = escape_shell_single_quoted(target_name);
    let host_library_quoted = escape_shell_single_quoted(host_library_name);
    let bridge_library_quoted = escape_shell_single_quoted(bridge_library_name);
    let device_triple_quoted = escape_shell_single_quoted(ios_device_target_triple);
    let simulator_triple_quoted = escape_shell_single_quoted(ios_simulator_target_triple);

    format!(
        r#"#!/usr/bin/env bash
# Auto-generated by cuju build (target ios)
# Run on macOS with Xcode Command Line Tools and XcodeGen installed.
# Usage: ./build_ios.sh [simulator|device]
set -euo pipefail

SCRIPT_DIRECTORY="$(cd "$(dirname "$0")" && pwd)"
{root_preamble}

IOS_MODE="${{1:-${{IOS_MODE:-simulator}}}}"
TARGET_NAME={target_quoted}
HOST_LIBRARY_NAME={host_library_quoted}
BRIDGE_LIBRARY_NAME={bridge_library_quoted}
DEVICE_TRIPLE={device_triple_quoted}
SIMULATOR_TRIPLE={simulator_triple_quoted}
ENTRY_SOURCE="$CUJU_PROJECT_ROOT/"{entry_quoted}
GENERATED_APP_C="$SCRIPT_DIRECTORY/Generated/cuju_app.c"

case "$IOS_MODE" in
    device)
        RUST_TRIPLE="$DEVICE_TRIPLE"
        XCODE_SDK="iphoneos"
        ;;
    simulator)
        RUST_TRIPLE="$SIMULATOR_TRIPLE"
        XCODE_SDK="iphonesimulator"
        ;;
    *)
        echo "error: unsupported IOS_MODE '$IOS_MODE' (expected 'simulator' or 'device')" >&2
        exit 1
        ;;
esac

if ! command -v clever >/dev/null 2>&1; then
    echo "error: clever compiler not found on PATH" >&2
    exit 1
fi
if [ ! -f "$ENTRY_SOURCE" ]; then
    echo "error: Clever entrypoint not found: $ENTRY_SOURCE" >&2
    exit 1
fi

echo "Building Cuju iOS host ($HOST_LIBRARY_NAME) and bridge ($BRIDGE_LIBRARY_NAME) for $RUST_TRIPLE ({cargo_profile_folder})..."
cargo build {cargo_profile_flag} --target "$RUST_TRIPLE" --manifest-path "$CUJU_NATIVE_ROOT/Cargo.toml" -p cuju-host
cargo build {cargo_profile_flag} --target "$RUST_TRIPLE" --manifest-path "$CUJU_NATIVE_ROOT/cuju-host-bridge/Cargo.toml"

HOST_CARGO_TARGET_DIRECTORY="${{CARGO_TARGET_DIR:-$CUJU_NATIVE_ROOT/target}}"
BRIDGE_CARGO_TARGET_DIRECTORY="${{CARGO_TARGET_DIR:-$CUJU_NATIVE_ROOT/cuju-host-bridge/target}}"
HOST_LIBRARY_SOURCE="$HOST_CARGO_TARGET_DIRECTORY/$RUST_TRIPLE/{cargo_profile_folder}/$HOST_LIBRARY_NAME"
BRIDGE_LIBRARY_SOURCE="$BRIDGE_CARGO_TARGET_DIRECTORY/$RUST_TRIPLE/{cargo_profile_folder}/$BRIDGE_LIBRARY_NAME"

if [ ! -f "$HOST_LIBRARY_SOURCE" ]; then
    echo "error: expected iOS host library was not produced: $HOST_LIBRARY_SOURCE" >&2
    exit 1
fi
if [ ! -f "$BRIDGE_LIBRARY_SOURCE" ]; then
    echo "error: expected iOS host bridge archive was not produced: $BRIDGE_LIBRARY_SOURCE" >&2
    exit 1
fi

mkdir -p "$SCRIPT_DIRECTORY/Frameworks" "$SCRIPT_DIRECTORY/Libraries" "$SCRIPT_DIRECTORY/Generated"
cp -f "$HOST_LIBRARY_SOURCE" "$SCRIPT_DIRECTORY/Frameworks/$HOST_LIBRARY_NAME"
cp -f "$BRIDGE_LIBRARY_SOURCE" "$SCRIPT_DIRECTORY/Libraries/$BRIDGE_LIBRARY_NAME"

echo "Compiling Clever entrypoint $ENTRY_SOURCE -> $GENERATED_APP_C..."
clever c {clever_opt_flag} --caps=host "$ENTRY_SOURCE" -o "$GENERATED_APP_C"
if [ ! -f "$GENERATED_APP_C" ]; then
    echo "error: expected Clever C output was not produced: $GENERATED_APP_C" >&2
    exit 1
fi

if ! command -v xcodegen >/dev/null 2>&1; then
    echo "error: XcodeGen not found on PATH; install with 'brew install xcodegen' and re-run ./build_ios.sh." >&2
    exit 1
fi

(cd "$SCRIPT_DIRECTORY" && xcodegen generate)
xcodebuild -project "$SCRIPT_DIRECTORY/$TARGET_NAME.xcodeproj" \
    -scheme "$TARGET_NAME" \
    -configuration "{xcode_configuration}" \
    -sdk "$XCODE_SDK" \
    CODE_SIGNING_ALLOWED=NO \
    build
"#
    )
}
