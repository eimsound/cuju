//! XDG portal appearance parsing and settings watcher shutdown.

use std::sync::Arc;

use cuju_platform::SystemAppearance;
use zbus::zvariant::Value;

use crate::{
    path_from_file_uri, portal, PortalAppearanceState, PortalSettings, APPEARANCE_NAMESPACE,
    GNOME_INTERFACE_NAMESPACE, KDE_GLOBALS_NAMESPACE,
};

#[test]
fn portal_appearance_parsing_and_uri_decoding() {
    let mut state = PortalAppearanceState::default();
    assert_eq!(state.to_appearance(), SystemAppearance::default());

    // Dark mode (color-scheme = 1)
    assert!(state.apply_value(APPEARANCE_NAMESPACE, "color-scheme", &Value::U32(1)));
    assert!(state.to_appearance().dark);

    // Double-wrapped variant (Portal Read v1 compatibility): color-scheme = 2 (light)
    let nested = Value::Value(Box::new(Value::U32(2)));
    assert!(state.apply_value(APPEARANCE_NAMESPACE, "color-scheme", &nested));
    assert!(!state.to_appearance().dark);

    // High contrast
    assert!(state.apply_value(APPEARANCE_NAMESPACE, "contrast", &Value::U32(1)));
    assert!(state.to_appearance().high_contrast);

    // Accent color (sRGB tuple -> 0xRRGGBBFF)
    let accent = portal::make_rgb_value(0.2, 0.4, 1.0);
    assert!(state.apply_value(APPEARANCE_NAMESPACE, "accent-color", &accent));
    assert_eq!(state.to_appearance().accent_rgba8, 0x3366_FFFF);

    // Out-of-range accent clears to 0
    let invalid_accent = portal::make_rgb_value(-0.5, 0.5, 0.5);
    assert!(state.apply_value(APPEARANCE_NAMESPACE, "accent-color", &invalid_accent));
    assert_eq!(state.to_appearance().accent_rgba8, 0);

    // Reduced motion via GNOME enable-animations=false
    assert!(state.apply_value(
        GNOME_INTERFACE_NAMESPACE,
        "enable-animations",
        &Value::Bool(false)
    ));
    assert!(state.to_appearance().reduced_motion);

    // Re-enable GNOME animations, disable KDE animations
    assert!(state.apply_value(
        GNOME_INTERFACE_NAMESPACE,
        "enable-animations",
        &Value::Bool(true)
    ));
    assert!(!state.to_appearance().reduced_motion);
    assert!(state.apply_value(
        KDE_GLOBALS_NAMESPACE,
        "AnimationDurationFactor",
        &Value::F64(0.0)
    ));
    assert!(state.to_appearance().reduced_motion);
    // KDE AnimationDurationFactor may also arrive as a string value.
    assert!(state.apply_value(
        KDE_GLOBALS_NAMESPACE,
        "AnimationDurationFactor",
        &Value::from(" 1.0 ")
    ));
    assert!(!state.to_appearance().reduced_motion);
    assert!(state.apply_value(
        KDE_GLOBALS_NAMESPACE,
        "AnimationDurationFactor",
        &Value::from("0")
    ));
    assert!(state.to_appearance().reduced_motion);

    // GNOME font descriptions
    assert!(state.apply_value(
        GNOME_INTERFACE_NAMESPACE,
        "font-name",
        &Value::from("Noto Sans,  10")
    ));
    let nested = Value::Value(Box::new(Value::from("JetBrains Mono Medium 11")));
    assert!(state.apply_value(GNOME_INTERFACE_NAMESPACE, "monospace-font-name", &nested));
    assert_eq!(state.fonts().ui.as_deref(), Some("Noto Sans"));
    assert_eq!(state.fonts().monospace.as_deref(), Some("JetBrains Mono"));

    // Local file:// URI decoding & safety checks
    assert_eq!(
        path_from_file_uri("file:///example/my%20file%20%E4%B8%AD%E6%96%87.png").as_deref(),
        Some("/example/my file 中文.png")
    );
    assert_eq!(
        path_from_file_uri("FILE:///tmp/case-insensitive.txt").as_deref(),
        Some("/tmp/case-insensitive.txt")
    );
    assert_eq!(
        path_from_file_uri("file://localhost/tmp/a.txt").as_deref(),
        Some("/tmp/a.txt")
    );
    assert_eq!(path_from_file_uri("https://example.com/a.txt"), None);
    assert_eq!(path_from_file_uri("file://remote-host/etc/passwd"), None);
    assert_eq!(path_from_file_uri("file:///tmp/bad%00name"), None);
    // Multi-byte UTF-8 inputs where byte index 7 is not a char boundary must never panic.
    assert_eq!(path_from_file_uri("你好世界"), None);
    assert_eq!(path_from_file_uri("file:你好"), None);
    assert_eq!(path_from_file_uri("🚀file:///tmp/a.txt"), None);
    assert_eq!(path_from_file_uri(""), None);

    // Live host probe & watcher lifecycle must never panic whether or not a portal daemon runs
    let mut watcher = PortalSettings::watch(|_| {}, None).expect("watch portal settings");
    let _current_appearance = watcher.current();
    watcher.stop();
}

#[test]
fn portal_settings_watcher_stop_and_drop_exit_promptly() {
    use std::time::{Duration, Instant};

    // Test explicit `stop()` joins background thread and releases callback promptly.
    let sentinel_stop = Arc::new(());
    let callback_stop = Arc::clone(&sentinel_stop);
    let mut watcher = PortalSettings::watch(
        move |_| {
            let _keep = &callback_stop;
        },
        None,
    )
    .expect("watch portal settings (stop)");
    // Give the watcher thread a brief moment to enter the D-Bus signal iterator if a session bus exists.
    std::thread::sleep(Duration::from_millis(25));
    let start = Instant::now();
    watcher.stop();
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "PortalSettingsWatcher::stop() hung instead of exiting promptly"
    );
    assert_eq!(
        Arc::strong_count(&sentinel_stop),
        1,
        "background watcher thread must exit and release on_change on stop()"
    );

    // Test `Drop` cleans up identically without calling `stop()` explicitly.
    let sentinel_drop = Arc::new(());
    let callback_drop = Arc::clone(&sentinel_drop);
    let watcher_drop = PortalSettings::watch(
        move |_| {
            let _keep = &callback_drop;
        },
        None,
    )
    .expect("watch portal settings (drop)");
    std::thread::sleep(Duration::from_millis(25));
    let start = Instant::now();
    drop(watcher_drop);
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "PortalSettingsWatcher::drop() hung instead of exiting promptly"
    );
    assert_eq!(
        Arc::strong_count(&sentinel_drop),
        1,
        "background watcher thread must exit and release on_change on drop()"
    );
}
