//! Android (`--target android`) Gradle / NDK / JNI project scaffold generator.
//!
//! Aligns JNI native method declarations with `native/cuju-android/src/platform.rs`
//! (`Java_org_cuju_CujuActivity_nativeOn*`), generates the `cuju_app_jni.c` bootstrap that
//! launches `clever_main` on a dedicated detached `pthread` with `ALooper_prepare` and
//! `CUJU_STORAGE_DIR`, and derives the `System.loadLibrary(...)` stem directly from
//! `cuju_host_abi::host_library_name_for_os("android")`.

use std::fs;
use std::path::{Path, PathBuf};

use crate::cli::{BuildArgs, BuildTarget, RUST_TARGET_ANDROID_ARM64, RUST_TARGET_ANDROID_X86_64};
use crate::codegen::ScannedAsset;
use crate::error::CliError;
use crate::manifest::{CleverManifest, CujuManifest};

use super::sanitize::{
    derive_android_version_code, escape_java_string, escape_kotlin_dsl_string,
    escape_shell_single_quoted, escape_xml, sanitize_android_package_name,
    sanitize_bundle_filename,
};
use super::{
    PackageHostLinkage, PlatformPackageSummary, ResolvedScriptRoots, android_jni_library_stem,
    bridge_library_name_for_target, host_library_name_for_target,
    render_posix_script_root_preamble, resolve_script_roots, write_executable_script,
    write_text_file,
};

pub(crate) const ANDROID_MIN_SDK: u32 = 26;
pub(crate) const ANDROID_TARGET_SDK: u32 = 35;

/// Generates a complete Android Gradle/NDK/JNI project scaffold under `output_directory`.
pub(crate) fn package_android(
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
    let host_library_name = host_library_name_for_target(BuildTarget::Android)?;
    let bridge_library_name = bridge_library_name_for_target(BuildTarget::Android)?;
    let jni_library_stem = android_jni_library_stem(host_library_name)?;
    let script_roots = resolve_script_roots(project_directory, clever_manifest);

    let android_package = sanitize_android_package_name(&manifest.app.app_id, &manifest.app.name);
    let root_project_name = sanitize_bundle_filename(&manifest.app.name);
    let version_code = derive_android_version_code(&manifest.app.version);

    let app_directory = output_directory.join("app");
    let main_directory = app_directory.join("src").join("main");
    let cpp_directory = main_directory.join("cpp");
    let prebuilt_arm64 = cpp_directory.join("prebuilt").join("arm64-v8a");
    let prebuilt_x86_64 = cpp_directory.join("prebuilt").join("x86_64");
    let jni_libs_arm64 = main_directory.join("jniLibs").join("arm64-v8a");
    let jni_libs_x86_64 = main_directory.join("jniLibs").join("x86_64");
    let assets_directory = main_directory.join("assets");
    let cuju_java_directory = main_directory.join("java").join("org").join("cuju");

    for directory in [
        &cpp_directory,
        &prebuilt_arm64,
        &prebuilt_x86_64,
        &jni_libs_arm64,
        &jni_libs_x86_64,
        &assets_directory,
        &cuju_java_directory,
    ] {
        fs::create_dir_all(directory).map_err(|error| {
            CliError::io(format!("failed to create {}", directory.display()), error)
        })?;
    }

    // 1. Assets & manifest
    crate::commands::build::copy_assets(scanned_assets, &assets_directory)?;
    let (assets_manifest, assets_bundle) = crate::commands::build::write_assets_metadata(
        scanned_assets,
        &assets_directory,
        manifest.assets.embed,
    )?;

    // 2. Gradle root, properties (AndroidX + JVM heap), and app module scripts
    let gradle_properties_path = output_directory.join("gradle.properties");
    write_text_file(&gradle_properties_path, &render_gradle_properties())?;

    let settings_gradle_path = output_directory.join("settings.gradle.kts");
    write_text_file(
        &settings_gradle_path,
        &render_settings_gradle_kts(&root_project_name),
    )?;

    let root_build_gradle_path = output_directory.join("build.gradle.kts");
    write_text_file(&root_build_gradle_path, &render_root_build_gradle_kts())?;

    let app_build_gradle_path = app_directory.join("build.gradle.kts");
    write_text_file(
        &app_build_gradle_path,
        &render_app_build_gradle_kts(&android_package, version_code, &manifest.app.version),
    )?;

    // 3. AndroidManifest.xml
    let uses_custom_launcher_subclass = android_package != "org.cuju";
    let activity_class_name = if uses_custom_launcher_subclass {
        ".MainActivity"
    } else {
        "org.cuju.CujuActivity"
    };
    let android_manifest_path = main_directory.join("AndroidManifest.xml");
    write_text_file(
        &android_manifest_path,
        &render_android_manifest_xml(manifest, activity_class_name),
    )?;

    // 4. `org.cuju.CujuActivity` (declares exact `Java_org_cuju_CujuActivity_nativeOn*` JNI entrypoints)
    let cuju_activity_path = cuju_java_directory.join("CujuActivity.java");
    write_text_file(
        &cuju_activity_path,
        &render_cuju_activity_java(&jni_library_stem, &manifest.app.title),
    )?;

    // 4b. Native CMakeLists.txt, JNI launcher `cuju_app_jni.c`, & placeholder `cuju_app.c`
    // (overwritten by `build_android.sh`)
    let cmake_lists_path = cpp_directory.join("CMakeLists.txt");
    write_text_file(
        &cmake_lists_path,
        &render_android_cmake_lists(bridge_library_name),
    )?;
    let generated_app_c_path = cpp_directory.join("cuju_app.c");
    write_text_file(
        &generated_app_c_path,
        &render_android_generated_app_c_stub(),
    )?;
    let generated_app_jni_c_path = cpp_directory.join("cuju_app_jni.c");
    write_text_file(&generated_app_jni_c_path, &render_android_app_jni_c())?;

    let mut generated_files = vec![
        gradle_properties_path,
        settings_gradle_path,
        root_build_gradle_path,
        app_build_gradle_path,
        android_manifest_path,
        cuju_activity_path,
        cmake_lists_path,
        generated_app_c_path,
        generated_app_jni_c_path,
        assets_manifest.clone(),
    ];

    // 5. App-package `MainActivity.java` subclassing `org.cuju.CujuActivity` so the app keeps its
    // own reverse-DNS package namespace while JVM JNI lookup binds `Java_org_cuju_CujuActivity_*`.
    if uses_custom_launcher_subclass {
        let mut package_java_directory = main_directory.join("java");
        for segment in android_package.split('.') {
            package_java_directory = package_java_directory.join(segment);
        }
        fs::create_dir_all(&package_java_directory).map_err(|error| {
            CliError::io(
                format!("failed to create {}", package_java_directory.display()),
                error,
            )
        })?;
        let main_activity_path = package_java_directory.join("MainActivity.java");
        write_text_file(
            &main_activity_path,
            &render_app_main_activity_java(&android_package),
        )?;
        generated_files.push(main_activity_path);
    }

    // 6. jniLibs & prebuilt bridge placeholders so empty ABI directories survive VCS / archive extraction
    let arm64_placeholder = jni_libs_arm64.join(".gitkeep");
    let x86_64_placeholder = jni_libs_x86_64.join(".gitkeep");
    let placeholder_note = format!("# Populated with {host_library_name} by ./build_android.sh\n");
    write_text_file(&arm64_placeholder, &placeholder_note)?;
    write_text_file(&x86_64_placeholder, &placeholder_note)?;
    generated_files.push(arm64_placeholder);
    generated_files.push(x86_64_placeholder);

    let prebuilt_arm64_placeholder = prebuilt_arm64.join(".gitkeep");
    let prebuilt_x86_64_placeholder = prebuilt_x86_64.join(".gitkeep");
    let bridge_placeholder_note =
        format!("# Populated with {bridge_library_name} by ./build_android.sh\n");
    write_text_file(&prebuilt_arm64_placeholder, &bridge_placeholder_note)?;
    write_text_file(&prebuilt_x86_64_placeholder, &bridge_placeholder_note)?;
    generated_files.push(prebuilt_arm64_placeholder);
    generated_files.push(prebuilt_x86_64_placeholder);

    if let Some(bundle) = &assets_bundle {
        generated_files.push(bundle.clone());
    }

    // 7. Executable `build_android.sh`
    let helper_script_path = output_directory.join("build_android.sh");
    write_executable_script(
        &helper_script_path,
        &render_android_build_script(
            manifest,
            &script_roots,
            host_library_name,
            bridge_library_name,
            arguments.release,
        ),
    )?;
    generated_files.push(helper_script_path.clone());

    let package_summary = PlatformPackageSummary {
        target: BuildTarget::Android,
        target_triple: BuildTarget::Android.rust_target_triples().join(","),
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
        jni_libs_arm64.join(host_library_name),
        assets_manifest,
        assets_bundle,
        package_summary,
    ))
}

fn render_gradle_properties() -> String {
    String::from(
        r#"# Auto-generated by cuju build (target android)
android.useAndroidX=true
org.gradle.jvmargs=-Xmx2048m
"#,
    )
}

fn render_settings_gradle_kts(root_project_name: &str) -> String {
    let escaped_name = escape_kotlin_dsl_string(root_project_name);
    format!(
        r#"// Auto-generated by cuju build (target android)
pluginManagement {{
    repositories {{
        google()
        mavenCentral()
        gradlePluginPortal()
    }}
}}

dependencyResolutionManagement {{
    repositoriesMode.set(RepositoriesMode.FAIL_ON_PROJECT_REPOS)
    repositories {{
        google()
        mavenCentral()
    }}
}}

rootProject.name = "{escaped_name}"
include(":app")
"#
    )
}

fn render_root_build_gradle_kts() -> String {
    String::from(
        r#"// Auto-generated by cuju build (target android)
plugins {
    id("com.android.application") version "8.7.2" apply false
}
"#,
    )
}

fn render_app_build_gradle_kts(
    android_package: &str,
    version_code: u32,
    version_name: &str,
) -> String {
    let escaped_package = escape_kotlin_dsl_string(android_package);
    let escaped_version = escape_kotlin_dsl_string(version_name);
    format!(
        r#"// Auto-generated by cuju build (target android)
plugins {{
    id("com.android.application")
}}

android {{
    namespace = "{escaped_package}"
    compileSdk = {ANDROID_TARGET_SDK}

    defaultConfig {{
        applicationId = "{escaped_package}"
        minSdk = {ANDROID_MIN_SDK}
        targetSdk = {ANDROID_TARGET_SDK}
        versionCode = {version_code}
        versionName = "{escaped_version}"

        ndk {{
            abiFilters += listOf("arm64-v8a", "x86_64")
        }}
    }}

    buildTypes {{
        release {{
            isMinifyEnabled = false
        }}
    }}

    compileOptions {{
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }}

    sourceSets {{
        getByName("main") {{
            jniLibs.srcDirs("src/main/jniLibs")
            assets.srcDirs("src/main/assets")
        }}
    }}

    externalNativeBuild {{
        cmake {{
            path = file("src/main/cpp/CMakeLists.txt")
        }}
    }}
}}

dependencies {{
    implementation("androidx.core:core:1.13.1")
}}
"#
    )
}

fn render_android_manifest_xml(manifest: &CujuManifest, activity_class_name: &str) -> String {
    let escaped_label = escape_xml(&manifest.app.title);
    let escaped_activity = escape_xml(activity_class_name);
    let network_permission = if manifest.permissions.network {
        "    <uses-permission android:name=\"android.permission.INTERNET\" />\n"
    } else {
        ""
    };

    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<!-- Auto-generated by cuju build (target android) -->
<manifest xmlns:android="http://schemas.android.com/apk/res/android">
{network_permission}    <uses-feature
        android:name="android.hardware.vulkan.version"
        android:version="0x401000"
        android:required="true" />
    <uses-feature
        android:name="android.hardware.vulkan.level"
        android:version="1"
        android:required="false" />

    <application
        android:allowBackup="true"
        android:enableOnBackInvokedCallback="true"
        android:hardwareAccelerated="true"
        android:label="{escaped_label}">
        <activity
            android:name="{escaped_activity}"
            android:configChanges="orientation|screenSize|screenLayout|smallestScreenSize|keyboardHidden|uiMode"
            android:exported="true"
            android:hardwareAccelerated="true"
            android:theme="@android:style/Theme.DeviceDefault.NoActionBar"
            android:windowSoftInputMode="adjustResize">
            <intent-filter>
                <action android:name="android.intent.action.MAIN" />
                <category android:name="android.intent.category.LAUNCHER" />
            </intent-filter>
        </activity>
    </application>
</manifest>
"#
    )
}

fn render_cuju_activity_java(jni_library_stem: &str, app_title: &str) -> String {
    let escaped_library = escape_java_string(jni_library_stem);
    let escaped_title = escape_java_string(app_title);

    format!(
        r#"// Auto-generated by cuju build (target android)
// JNI native signatures match `native/cuju-android/src/platform.rs` (`Java_org_cuju_CujuActivity_*`).
package org.cuju;

import android.app.Activity;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Context;
import android.content.Intent;
import android.content.res.Configuration;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.text.Editable;
import android.text.InputType;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.Surface;
import android.view.SurfaceHolder;
import android.view.SurfaceView;
import android.view.View;
import android.view.inputmethod.BaseInputConnection;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputConnection;
import android.window.OnBackInvokedCallback;
import android.window.OnBackInvokedDispatcher;
import androidx.core.graphics.Insets;
import androidx.core.view.ViewCompat;
import androidx.core.view.WindowCompat;
import androidx.core.view.WindowInsetsCompat;

public class CujuActivity extends Activity implements SurfaceHolder.Callback {{
    private static final int LIFECYCLE_CREATED = 1;
    private static final int LIFECYCLE_STARTED = 2;
    private static final int LIFECYCLE_RESUMED = 3;
    private static final int LIFECYCLE_PAUSED = 4;
    private static final int LIFECYCLE_STOPPED = 5;
    private static final int LIFECYCLE_DESTROYED = 6;

    static {{
        System.loadLibrary("{escaped_library}");
        System.loadLibrary("cuju_app");
    }}

    private CujuSurfaceView surfaceView;
    private OnBackInvokedCallback backInvokedCallback;

    // Native JNI entrypoints implemented in `native/cuju-android/src/platform.rs`.
    private native void nativeOnLifecycle(int stateCode);
    private native void nativeOnSurfaceCreated(Surface surface);
    private native void nativeOnSurfaceChanged(int width, int height, float density);
    private native void nativeOnSurfaceDestroyed();
    private native void nativeOnConfigurationChanged(
        boolean darkMode,
        float fontScale,
        boolean multiWindow
    );
    private native void nativeOnInsetsChanged(
        int systemLeft,
        int systemTop,
        int systemRight,
        int systemBottom,
        int cutoutLeft,
        int cutoutTop,
        int cutoutRight,
        int cutoutBottom,
        int imeBottom,
        boolean imeVisible
    );
    private native void nativeOnTouchEvent(
        int rawAction,
        int pointerId,
        float xPixels,
        float yPixels,
        long eventTimeMilliseconds,
        int metaState
    );
    private native void nativeOnKeyEvent(
        int keycode,
        int metaState,
        boolean isDown,
        int repeatCount,
        int unicodeChar
    );
    private native void nativeOnImePreedit(String text, int newCursorPosition);
    private native void nativeOnImeCommit(String text);
    private native void nativeOnImeFinishComposing();
    private native void nativeOnBackInvoked();
    // Native JNI bootstrap entrypoint implemented in `app/src/main/cpp/cuju_app_jni.c`.
    private native void nativeStartCujuApp(String filesDirectory);

    @Override
    protected void onCreate(Bundle savedInstanceState) {{
        super.onCreate(savedInstanceState);
        setTitle("{escaped_title}");
        WindowCompat.setDecorFitsSystemWindows(getWindow(), false);

        surfaceView = new CujuSurfaceView(this);
        surfaceView.setFocusable(true);
        surfaceView.setFocusableInTouchMode(true);
        surfaceView.getHolder().addCallback(this);
        setContentView(surfaceView);

        ViewCompat.setOnApplyWindowInsetsListener(surfaceView, (View view, WindowInsetsCompat insets) -> {{
            Insets systemBars = insets.getInsets(WindowInsetsCompat.Type.systemBars());
            Insets displayCutout = insets.getInsets(WindowInsetsCompat.Type.displayCutout());
            Insets imeInsets = insets.getInsets(WindowInsetsCompat.Type.ime());
            boolean imeVisible = insets.isVisible(WindowInsetsCompat.Type.ime());
            nativeOnInsetsChanged(
                systemBars.left,
                systemBars.top,
                systemBars.right,
                systemBars.bottom,
                displayCutout.left,
                displayCutout.top,
                displayCutout.right,
                displayCutout.bottom,
                imeInsets.bottom,
                imeVisible
            );
            return insets;
        }});

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {{
            backInvokedCallback = this::nativeOnBackInvoked;
            getOnBackInvokedDispatcher().registerOnBackInvokedCallback(
                OnBackInvokedDispatcher.PRIORITY_DEFAULT,
                backInvokedCallback
            );
        }}

        dispatchCurrentConfiguration(getResources().getConfiguration());
        nativeOnLifecycle(LIFECYCLE_CREATED);
        java.io.File filesDirectory = getFilesDir();
        nativeStartCujuApp(filesDirectory != null ? filesDirectory.getAbsolutePath() : "");
    }}

    @Override
    protected void onStart() {{
        super.onStart();
        nativeOnLifecycle(LIFECYCLE_STARTED);
    }}

    @Override
    protected void onResume() {{
        super.onResume();
        nativeOnLifecycle(LIFECYCLE_RESUMED);
    }}

    @Override
    protected void onPause() {{
        nativeOnLifecycle(LIFECYCLE_PAUSED);
        super.onPause();
    }}

    @Override
    protected void onStop() {{
        nativeOnLifecycle(LIFECYCLE_STOPPED);
        super.onStop();
    }}

    @Override
    protected void onDestroy() {{
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU && backInvokedCallback != null) {{
            getOnBackInvokedDispatcher().unregisterOnBackInvokedCallback(backInvokedCallback);
            backInvokedCallback = null;
        }}
        nativeOnLifecycle(LIFECYCLE_DESTROYED);
        super.onDestroy();
    }}

    @Override
    public void onConfigurationChanged(Configuration nextConfiguration) {{
        super.onConfigurationChanged(nextConfiguration);
        dispatchCurrentConfiguration(nextConfiguration);
    }}

    private void dispatchCurrentConfiguration(Configuration configuration) {{
        int nightMask = configuration.uiMode & Configuration.UI_MODE_NIGHT_MASK;
        boolean darkMode = nightMask == Configuration.UI_MODE_NIGHT_YES;
        float fontScale = configuration.fontScale > 0.0f ? configuration.fontScale : 1.0f;
        boolean multiWindow = isInMultiWindowMode();
        nativeOnConfigurationChanged(darkMode, fontScale, multiWindow);
    }}

    @Override
    public void surfaceCreated(SurfaceHolder holder) {{
        nativeOnSurfaceCreated(holder.getSurface());
    }}

    @Override
    public void surfaceChanged(SurfaceHolder holder, int format, int width, int height) {{
        float density = getResources().getDisplayMetrics().density;
        nativeOnSurfaceChanged(width, height, density);
    }}

    @Override
    public void surfaceDestroyed(SurfaceHolder holder) {{
        nativeOnSurfaceDestroyed();
    }}

    @Override
    public boolean dispatchTouchEvent(MotionEvent motionEvent) {{
        int actionIndex = motionEvent.getActionIndex();
        int pointerId = motionEvent.getPointerId(actionIndex);
        nativeOnTouchEvent(
            motionEvent.getAction(),
            pointerId,
            motionEvent.getX(actionIndex),
            motionEvent.getY(actionIndex),
            motionEvent.getEventTime(),
            motionEvent.getMetaState()
        );
        return true;
    }}

    @Override
    public boolean dispatchKeyEvent(KeyEvent keyEvent) {{
        int action = keyEvent.getAction();
        if (action == KeyEvent.ACTION_DOWN || action == KeyEvent.ACTION_UP) {{
            nativeOnKeyEvent(
                keyEvent.getKeyCode(),
                keyEvent.getMetaState(),
                action == KeyEvent.ACTION_DOWN,
                keyEvent.getRepeatCount(),
                keyEvent.getUnicodeChar()
            );
            return true;
        }}
        return super.dispatchKeyEvent(keyEvent);
    }}

    // Helper methods called back from Rust `cuju-android` via JNI.
    public String cujuGetClipboardText() {{
        ClipboardManager clipboard = (ClipboardManager) getSystemService(Context.CLIPBOARD_SERVICE);
        if (clipboard == null || !clipboard.hasPrimaryClip()) {{
            return null;
        }}
        ClipData clipData = clipboard.getPrimaryClip();
        if (clipData == null || clipData.getItemCount() == 0) {{
            return null;
        }}
        CharSequence text = clipData.getItemAt(0).coerceToText(this);
        return text != null ? text.toString() : null;
    }}

    public void cujuSetClipboardText(String text) {{
        ClipboardManager clipboard = (ClipboardManager) getSystemService(Context.CLIPBOARD_SERVICE);
        if (clipboard != null && text != null) {{
            clipboard.setPrimaryClip(ClipData.newPlainText("cuju", text));
        }}
    }}

    public boolean cujuOpenUrl(String url) {{
        if (url == null || url.isEmpty()) {{
            return false;
        }}
        try {{
            Intent intent = new Intent(Intent.ACTION_VIEW, Uri.parse(url));
            startActivity(intent);
            return true;
        }} catch (RuntimeException exception) {{
            return false;
        }}
    }}

    private final class CujuSurfaceView extends SurfaceView {{
        CujuSurfaceView(Context context) {{
            super(context);
        }}

        @Override
        public boolean onCheckIsTextEditor() {{
            return true;
        }}

        @Override
        public InputConnection onCreateInputConnection(EditorInfo outAttributes) {{
            outAttributes.inputType = InputType.TYPE_CLASS_TEXT;
            outAttributes.imeOptions = EditorInfo.IME_FLAG_NO_EXTRACT_UI;
            // `fullEditor = true` keeps BaseInputConnection out of fallback mode: fallback
            // `sendCurrentText()` re-sends committed/finished text as synthetic KeyEvents that
            // reach `dispatchKeyEvent` -> `nativeOnKeyEvent` after the same text was already
            // forwarded below, duplicating and reordering typed characters. Cuju owns the text
            // model, so the Editable only mirrors the active composition and is emptied once
            // text is handed to native code; as before, IMEs see no committed text before the
            // caret and send KEYCODE_DEL key events for backspace.
            return new BaseInputConnection(this, true) {{
                @Override
                public boolean setComposingText(CharSequence text, int newCursorPosition) {{
                    nativeOnImePreedit(text != null ? text.toString() : "", newCursorPosition);
                    return super.setComposingText(text, newCursorPosition);
                }}

                @Override
                public boolean commitText(CharSequence text, int newCursorPosition) {{
                    nativeOnImeCommit(text != null ? text.toString() : "");
                    boolean handled = super.commitText(text, newCursorPosition);
                    clearForwardedEditable();
                    return handled;
                }}

                @Override
                public boolean finishComposingText() {{
                    // Native code owns the composition and commits its pending preedit once.
                    nativeOnImeFinishComposing();
                    boolean handled = super.finishComposingText();
                    clearForwardedEditable();
                    return handled;
                }}

                private void clearForwardedEditable() {{
                    Editable editable = getEditable();
                    if (editable != null) {{
                        editable.clear();
                    }}
                }}
            }};
        }}
    }}
}}
"#
    )
}

fn render_app_main_activity_java(android_package: &str) -> String {
    format!(
        r#"// Auto-generated by cuju build (target android)
package {android_package};

import org.cuju.CujuActivity;

/**
 * Application launcher Activity preserving the app's reverse-DNS package namespace
 * while inheriting JNI native bindings declared on {{@link org.cuju.CujuActivity}}.
 */
public final class MainActivity extends CujuActivity {{}}
"#
    )
}

fn render_android_cmake_lists(bridge_library_name: &str) -> String {
    format!(
        r#"# Auto-generated by cuju build (target android)
cmake_minimum_required(VERSION 3.22.1)
project(cuju_app LANGUAGES C)

set(CUJU_BRIDGE_ARCHIVE "${{CMAKE_CURRENT_SOURCE_DIR}}/prebuilt/${{ANDROID_ABI}}/{bridge_library_name}")
if(NOT EXISTS "${{CUJU_BRIDGE_ARCHIVE}}")
    message(FATAL_ERROR "Missing prebuilt host bridge archive: ${{CUJU_BRIDGE_ARCHIVE}}. Run ./build_android.sh first.")
endif()

add_library(cuju_host_bridge STATIC IMPORTED)
set_target_properties(cuju_host_bridge PROPERTIES
    IMPORTED_LOCATION "${{CUJU_BRIDGE_ARCHIVE}}"
)

add_library(cuju_app SHARED
    cuju_app.c
    cuju_app_jni.c
)

find_library(ANDROID_LIB android)
find_library(ANDROID_LOG_LIB log)
target_link_libraries(cuju_app
    PRIVATE
        cuju_host_bridge
        ${{ANDROID_LIB}}
        ${{ANDROID_LOG_LIB}}
        dl
        m
)
"#
    )
}

fn render_android_generated_app_c_stub() -> String {
    String::from(
        r#"/* Auto-generated placeholder by cuju build (target android).
 * Overwritten by ./build_android.sh via `clever c --caps=host` before Gradle runs CMake.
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

fn render_android_app_jni_c() -> String {
    String::from(
        r#"/* Auto-generated by cuju build (target android).
 * Launches the Clever application entrypoint (`clever_main`) on a dedicated detached pthread
 * with its own ALooper so Android's Java UI thread stays responsive while `AndroidPlatform`
 * runs `ALooper_pollOnce`.
 */
#include <android/log.h>
#include <android/looper.h>
#include <jni.h>
#include <pthread.h>
#include <stdint.h>
#include <stdlib.h>

extern uint8_t clever_main(uint8_t *io_storage);

static pthread_mutex_t launch_mutex = PTHREAD_MUTEX_INITIALIZER;
static int launch_started = 0;

static void *cuju_app_thread_entry(void *unused_argument) {
    (void)unused_argument;
    ALooper_prepare(ALOOPER_PREPARE_ALLOW_NON_CALLBACKS);
    static _Alignas(16) uint8_t io_storage[512] = {0};
    (void)clever_main(io_storage);
    return NULL;
}

JNIEXPORT void JNICALL Java_org_cuju_CujuActivity_nativeStartCujuApp(
    JNIEnv *jni_environment,
    jobject activity_instance,
    jstring files_directory
) {
    (void)activity_instance;
    pthread_mutex_lock(&launch_mutex);
    if (launch_started == 0) {
        if (files_directory != NULL) {
            const char *storage_path =
                (*jni_environment)->GetStringUTFChars(jni_environment, files_directory, NULL);
            if (storage_path != NULL) {
                if (storage_path[0] != '\0') {
                    if (setenv("CUJU_STORAGE_DIR", storage_path, 1) != 0) {
                        __android_log_print(
                            ANDROID_LOG_WARN,
                            "cuju_app",
                            "failed to set CUJU_STORAGE_DIR"
                        );
                    }
                }
                (*jni_environment)->ReleaseStringUTFChars(
                    jni_environment,
                    files_directory,
                    storage_path
                );
            }
        }

        pthread_attr_t thread_attributes;
        int attribute_result = pthread_attr_init(&thread_attributes);
        if (attribute_result != 0) {
            __android_log_print(
                ANDROID_LOG_ERROR,
                "cuju_app",
                "pthread_attr_init failed with error %d",
                attribute_result
            );
        } else {
            (void)pthread_attr_setdetachstate(&thread_attributes, PTHREAD_CREATE_DETACHED);
            pthread_t application_thread;
            int create_result = pthread_create(
                &application_thread,
                &thread_attributes,
                cuju_app_thread_entry,
                NULL
            );
            (void)pthread_attr_destroy(&thread_attributes);
            if (create_result == 0) {
                launch_started = 1;
            } else {
                __android_log_print(
                    ANDROID_LOG_ERROR,
                    "cuju_app",
                    "pthread_create failed with error %d",
                    create_result
                );
            }
        }
    }
    pthread_mutex_unlock(&launch_mutex);
}
"#,
    )
}

fn render_android_build_script(
    manifest: &CujuManifest,
    script_roots: &ResolvedScriptRoots,
    host_library_name: &str,
    bridge_library_name: &str,
    release: bool,
) -> String {
    let cargo_profile_flag = if release { "--release" } else { "" };
    let cargo_profile_folder = if release { "release" } else { "debug" };
    let clever_opt_flag = if release { "" } else { "--no-opt" };
    let gradle_task = if release {
        "assembleRelease"
    } else {
        "assembleDebug"
    };
    let root_preamble = render_posix_script_root_preamble(script_roots);
    let entry_quoted = escape_shell_single_quoted(&manifest.app.entry);
    let host_library_quoted = escape_shell_single_quoted(host_library_name);
    let bridge_library_quoted = escape_shell_single_quoted(bridge_library_name);
    let arm64_triple_quoted = escape_shell_single_quoted(RUST_TARGET_ANDROID_ARM64);
    let x86_64_triple_quoted = escape_shell_single_quoted(RUST_TARGET_ANDROID_X86_64);

    format!(
        r#"#!/usr/bin/env bash
# Auto-generated by cuju build (target android)
#
# Builds:
# 1. Android JNI host library ({host_library_name}) via cargo-ndk for arm64-v8a and x86_64.
#    On target_os = "android", cuju-host links cuju-android and exports
#    Java_org_cuju_CujuActivity_nativeOn* JNI entrypoints alongside the cuju_host_* C ABI.
# 2. Android host bridge archive ({bridge_library_name}) via cargo-ndk for arm64-v8a and x86_64,
#    staged into app/src/main/cpp/prebuilt/<abi>/{bridge_library_name} for CMake.
# 3. Clever application C source (app/src/main/cpp/cuju_app.c) + JNI launcher (cuju_app_jni.c)
#    compiled by CMake into libcuju_app.so.
# 4. Android APK via Gradle ({gradle_task}).
set -euo pipefail

SCRIPT_DIRECTORY="$(cd "$(dirname "$0")" && pwd)"
{root_preamble}

HOST_LIBRARY_NAME={host_library_quoted}
BRIDGE_LIBRARY_NAME={bridge_library_quoted}
ANDROID_ARM64_TRIPLE={arm64_triple_quoted}
ANDROID_X86_64_TRIPLE={x86_64_triple_quoted}
ENTRY_SOURCE="$CUJU_PROJECT_ROOT/"{entry_quoted}
GENERATED_APP_C="$SCRIPT_DIRECTORY/app/src/main/cpp/cuju_app.c"

if ! command -v cargo-ndk >/dev/null 2>&1; then
    echo "error: cargo-ndk not found on PATH; install with 'cargo install cargo-ndk'" >&2
    exit 1
fi
if ! command -v clever >/dev/null 2>&1; then
    echo "error: clever compiler not found on PATH" >&2
    exit 1
fi
if [ ! -f "$ENTRY_SOURCE" ]; then
    echo "error: Clever entrypoint not found: $ENTRY_SOURCE" >&2
    exit 1
fi

echo "Building Android JNI host libraries ($HOST_LIBRARY_NAME) for arm64-v8a and x86_64..."
(cd "$CUJU_NATIVE_ROOT" && cargo ndk --manifest-path "$CUJU_NATIVE_ROOT/Cargo.toml" -P {ANDROID_MIN_SDK} -t arm64-v8a -t x86_64 \
    -o "$SCRIPT_DIRECTORY/app/src/main/jniLibs" \
    build {cargo_profile_flag} -p cuju-host)

for ABI in arm64-v8a x86_64; do
    BUILT_HOST_LIBRARY="$SCRIPT_DIRECTORY/app/src/main/jniLibs/$ABI/$HOST_LIBRARY_NAME"
    if [ ! -f "$BUILT_HOST_LIBRARY" ]; then
        echo "error: expected Android JNI library was not produced: $BUILT_HOST_LIBRARY" >&2
        exit 1
    fi
done

echo "Building Android host bridge archives ($BRIDGE_LIBRARY_NAME) for arm64-v8a and x86_64..."
(cd "$CUJU_NATIVE_ROOT/cuju-host-bridge" && cargo ndk --manifest-path "$CUJU_NATIVE_ROOT/cuju-host-bridge/Cargo.toml" -P {ANDROID_MIN_SDK} -t arm64-v8a -t x86_64 \
    build {cargo_profile_flag})

BRIDGE_CARGO_TARGET_DIRECTORY="${{CARGO_TARGET_DIR:-$CUJU_NATIVE_ROOT/cuju-host-bridge/target}}"

stage_android_bridge_archive() {{
    local android_abi="$1"
    local rust_target_triple="$2"
    local source_archive="$BRIDGE_CARGO_TARGET_DIRECTORY/$rust_target_triple/{cargo_profile_folder}/$BRIDGE_LIBRARY_NAME"
    local destination_directory="$SCRIPT_DIRECTORY/app/src/main/cpp/prebuilt/$android_abi"
    if [ ! -f "$source_archive" ]; then
        echo "error: expected Android host bridge archive was not produced: $source_archive" >&2
        exit 1
    fi
    mkdir -p "$destination_directory"
    cp -f "$source_archive" "$destination_directory/$BRIDGE_LIBRARY_NAME"
    if [ ! -f "$destination_directory/$BRIDGE_LIBRARY_NAME" ]; then
        echo "error: failed to stage Android host bridge archive: $destination_directory/$BRIDGE_LIBRARY_NAME" >&2
        exit 1
    fi
}}

stage_android_bridge_archive "arm64-v8a" "$ANDROID_ARM64_TRIPLE"
stage_android_bridge_archive "x86_64" "$ANDROID_X86_64_TRIPLE"

echo "Compiling Clever entrypoint $ENTRY_SOURCE -> $GENERATED_APP_C..."
mkdir -p "$(dirname "$GENERATED_APP_C")"
clever c {clever_opt_flag} --caps=host "$ENTRY_SOURCE" -o "$GENERATED_APP_C"
if [ ! -f "$GENERATED_APP_C" ]; then
    echo "error: expected Clever C output was not produced: $GENERATED_APP_C" >&2
    exit 1
fi

echo "Building Android APK with Gradle ({gradle_task})..."
if [ -x "$SCRIPT_DIRECTORY/gradlew" ]; then
    (cd "$SCRIPT_DIRECTORY" && ./gradlew {gradle_task})
elif command -v gradle >/dev/null 2>&1; then
    (cd "$SCRIPT_DIRECTORY" && gradle {gradle_task})
else
    echo "error: neither ./gradlew nor gradle was found on PATH; install Gradle or open $SCRIPT_DIRECTORY in Android Studio to assemble the APK." >&2
    exit 1
fi
"#
    )
}
