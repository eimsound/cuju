//! Pure native Android platform shell (`cuju-android`) for Cuju CleverLang UI apps.
//!
//! Zero `winit`, zero `wgpu`, zero X11/XCB, zero `tokio`, zero runtime `naga`, and zero external
//! NDK/JNI/XML crates: all Android NDK, JNI, `ALooper`, `AChoreographer`, `ANativeWindow`,
//! `AHardwareBuffer`, `VK_KHR_android_surface`, and `VkSamplerYcbcrConversion` bindings are
//! implemented directly in Rust over the workspace's existing dependencies.

pub mod abi;
pub mod accessibility;
pub mod fonts_xml;
pub mod imaging;
pub mod input;
pub mod insets;
pub mod text;
pub mod video;

#[cfg(target_os = "android")]
pub mod looper;
#[cfg(target_os = "android")]
pub mod platform;
#[cfg(target_os = "android")]
pub mod window;

pub use accessibility::{AndroidAccessibilityBridge, AndroidVirtualNode, PendingAndroidA11yEvent};
pub use fonts_xml::{
    AndroidFontAlias, AndroidFontEntry, AndroidFontFamily, AndroidFontsCatalog,
    DEFAULT_ANDROID_FONT_DIRS, DEFAULT_ANDROID_FONT_XML_FILES, select_best_entry,
};
pub use imaging::{AndroidImageDecoder, MAX_IMAGE_DIMENSION, MAX_IMAGE_PIXELS};
pub use input::{
    AndroidImeState, AndroidMotionInput, BackGestureAction, BackGestureEdge, BackGestureState,
    TouchPointerSample, TouchPointerTracker, android_keycode_to_vk, android_meta_to_modifiers,
    translate_android_key_event, utf8_byte_to_utf16_offset, utf16_offset_to_utf8_byte,
    utf16_range_to_utf8, vk,
};
pub use insets::{
    ANDROID_POPUP_SCREEN_EDGE_GAP, AndroidPopupGeometry, DisplayInsets, FoldPosture,
    MultiWindowMode, UsableViewport, WindowInsetsState, compute_android_popup_placement,
    compute_usable_viewport, popup_takes_touch,
};
pub use text::AndroidTextSystem;
pub use video::{
    AhbFormatPlan, AndroidVideoInterop, DEFAULT_YCBCR_CACHE_CAPACITY, FormatResolution,
    VideoColorimetry, VideoCropRect, YcbcrConversionCache, YcbcrConversionKey,
};

#[cfg(target_os = "android")]
pub use looper::{
    AndroidWaker, FrameTarget, FrameTargetRegistry, WAKER_LOOPER_IDENT, monotonic_ms,
};
#[cfg(target_os = "android")]
pub use platform::{ActivityLifecycleState, AndroidClipboard, AndroidPlatform};
#[cfg(target_os = "android")]
pub use window::{AndroidPopup, AndroidWindow};

/// Platform ABI contract version marker confirming `cuju-platform` linkage.
pub const ANDROID_BACKEND_VERSION: u32 = cuju_platform::PLATFORM_ABI_VERSION;

#[cfg(test)]
mod tests {
    use core::mem::{align_of, size_of};
    use std::path::Path;

    use ash::vk as ash_vk;
    use cuju_platform::{
        KeyModifiers, PointerButton, PopupAdjustments, PopupAlignment, PopupRequest, PopupSide,
        WindowEvent,
    };
    use cuju_vulkan::{ChromaLocation, YcbcrColorModel, YcbcrRange};

    use super::*;

    // ---- 1. ABI layout & Vulkan helper tests ----

    #[test]
    fn abi_struct_layouts_and_vulkan_helpers_match_ndk_spec() {
        assert_eq!(ANDROID_BACKEND_VERSION, cuju_platform::PLATFORM_ABI_VERSION);
        assert_eq!(size_of::<abi::ARect>(), 16);
        assert_eq!(align_of::<abi::ARect>(), 4);
        assert_eq!(size_of::<abi::AHardwareBuffer_Desc>(), 40);
        assert_eq!(align_of::<abi::AHardwareBuffer_Desc>(), 8);
        assert_eq!(size_of::<abi::jvalue>(), 8);
        assert_eq!(align_of::<abi::jvalue>(), 8);

        let rectangle = abi::ARect {
            left: 10,
            top: 20,
            right: 110,
            bottom: 220,
        };
        assert_eq!(rectangle.width(), 100);
        assert_eq!(rectangle.height(), 200);

        let surface_create_info = abi::vk_android_surface_create_info(core::ptr::null_mut());
        assert_eq!(
            surface_create_info.s_type.as_raw(),
            ash_vk::StructureType::ANDROID_SURFACE_CREATE_INFO_KHR.as_raw()
        );
        assert!(surface_create_info.window.is_null());

        let external_format = abi::vk_external_format_android(0xABCD_1234);
        assert_eq!(
            external_format.s_type.as_raw(),
            ash_vk::StructureType::EXTERNAL_FORMAT_ANDROID.as_raw()
        );
        assert_eq!(external_format.external_format, 0xABCD_1234);

        let ycbcr_create_info = abi::vk_sampler_ycbcr_conversion_create_info(
            ash_vk::Format::G8_B8R8_2PLANE_420_UNORM,
            ash_vk::SamplerYcbcrModelConversion::YCBCR_709,
            ash_vk::SamplerYcbcrRange::ITU_NARROW,
            ash_vk::ChromaLocation::MIDPOINT,
            ash_vk::ChromaLocation::MIDPOINT,
            ash_vk::Filter::LINEAR,
        );
        assert_eq!(
            ycbcr_create_info.s_type.as_raw(),
            ash_vk::StructureType::SAMPLER_YCBCR_CONVERSION_CREATE_INFO.as_raw()
        );
        assert_eq!(
            ycbcr_create_info.format.as_raw(),
            ash_vk::Format::G8_B8R8_2PLANE_420_UNORM.as_raw()
        );
        assert_eq!(
            ycbcr_create_info.ycbcr_model.as_raw(),
            ash_vk::SamplerYcbcrModelConversion::YCBCR_709.as_raw()
        );
    }

    // ---- 2. Insets, Fold/Multi-Window, and IME Popup Avoidance tests ----

    #[test]
    fn insets_usable_viewport_handles_cutout_ime_and_fold_postures() {
        let state = WindowInsetsState {
            system_bars: DisplayInsets::new(0.0, 24.0, 0.0, 48.0),
            display_cutout: DisplayInsets::new(0.0, 36.0, 0.0, 0.0),
            ime: DisplayInsets::new(0.0, 0.0, 0.0, 300.0),
            system_gestures: DisplayInsets::new(20.0, 0.0, 20.0, 24.0),
            ime_visible: true,
            window_mode: MultiWindowMode::Fullscreen,
            fold_posture: FoldPosture::Flat,
        };

        assert_eq!(state.safe_area(), DisplayInsets::new(0.0, 36.0, 0.0, 48.0));
        assert_eq!(
            state.usable_insets(),
            DisplayInsets::new(0.0, 36.0, 0.0, 300.0)
        );

        let viewport = compute_usable_viewport(400.0, 800.0, &state);
        assert_eq!(viewport.bounds, [0.0, 36.0, 400.0, 464.0]);
        assert_eq!(viewport.primary_fold_pane, None);
        assert_eq!(viewport.secondary_fold_pane, None);

        // Tabletop fold splits vertically around horizontal hinge at y=380..412
        let tabletop = WindowInsetsState {
            ime_visible: false,
            fold_posture: FoldPosture::Tabletop {
                hinge_bounds: [0.0, 380.0, 400.0, 32.0],
            },
            ..state
        };
        let tabletop_viewport = compute_usable_viewport(400.0, 800.0, &tabletop);
        assert_eq!(tabletop_viewport.bounds, [0.0, 36.0, 400.0, 716.0]);
        assert_eq!(
            tabletop_viewport.primary_fold_pane,
            Some([0.0, 36.0, 400.0, 344.0])
        );
        assert_eq!(
            tabletop_viewport.secondary_fold_pane,
            Some([0.0, 412.0, 400.0, 340.0])
        );

        // Book fold splits horizontally around vertical hinge at x=390..410 on an 800x600 tablet
        let book = WindowInsetsState {
            system_bars: DisplayInsets::new(0.0, 24.0, 0.0, 24.0),
            display_cutout: DisplayInsets::ZERO,
            ime: DisplayInsets::ZERO,
            ime_visible: false,
            window_mode: MultiWindowMode::SplitScreen,
            fold_posture: FoldPosture::Book {
                hinge_bounds: [390.0, 0.0, 20.0, 600.0],
            },
            ..WindowInsetsState::default()
        };
        let book_viewport = compute_usable_viewport(800.0, 600.0, &book);
        assert_eq!(
            book_viewport.primary_fold_pane,
            Some([0.0, 24.0, 390.0, 552.0])
        );
        assert_eq!(
            book_viewport.secondary_fold_pane,
            Some([410.0, 24.0, 390.0, 552.0])
        );
    }

    #[test]
    fn popup_placement_flips_slides_and_shrinks_above_ime_and_inside_safe_area() {
        // 400x800 phone at 3x density, status bar + cutout top=40dp, active IME bottom=320dp
        // -> usable vertical work area is y in [40, 480] (height 440dp).
        let insets = WindowInsetsState {
            system_bars: DisplayInsets::new(0.0, 28.0, 0.0, 48.0),
            display_cutout: DisplayInsets::new(0.0, 40.0, 0.0, 0.0),
            ime: DisplayInsets::new(0.0, 0.0, 0.0, 320.0),
            ime_visible: true,
            ..WindowInsetsState::default()
        };

        // 1. Anchor near top of IME (y=410..446): Below would go under IME (450..610),
        //    so FLIP must move it ABOVE the anchor (y=246..406)!
        let flip_request = PopupRequest {
            anchor: [24.0, 410.0, 120.0, 36.0],
            size: [180.0, 160.0],
            side: PopupSide::Below,
            alignment: PopupAlignment::Leading,
            gap: 4.0,
            offset: [0.0, 0.0],
            margin: 8.0,
            adjustments: PopupAdjustments::ALL,
            opaque: false,
            light_dismiss: true,
        };
        let flipped_geometry = compute_android_popup_placement(
            &flip_request,
            [0.0, 0.0],
            [400.0, 800.0],
            3.0,
            &insets,
        );
        assert_eq!(flipped_geometry.placement.side, PopupSide::Above);
        assert!(
            flipped_geometry.placement.bounds[1] >= 40.0,
            "must stay below top cutout"
        );
        assert!(
            flipped_geometry.placement.bounds[1] + flipped_geometry.placement.bounds[3]
                <= 480.0 + 0.5,
            "must stay strictly above active IME: {:?}",
            flipped_geometry.placement
        );

        // 2. Tall popup (height 600dp > 440dp work height) anchored near right edge ->
        //    SLIDE keeps X inside [8, 392] and SHRINK clamps height <= 440dp!
        let shrink_request = PopupRequest {
            anchor: [320.0, 200.0, 60.0, 30.0],
            size: [220.0, 600.0],
            side: PopupSide::Below,
            alignment: PopupAlignment::Leading,
            gap: 4.0,
            offset: [0.0, 0.0],
            margin: 6.0,
            adjustments: PopupAdjustments::ALL,
            opaque: false,
            light_dismiss: true,
        };
        let shrunk_geometry = compute_android_popup_placement(
            &shrink_request,
            [0.0, 0.0],
            [400.0, 800.0],
            2.0,
            &insets,
        );
        assert!(shrunk_geometry.placement.bounds[0] >= 8.0 - 0.5);
        assert!(
            shrunk_geometry.placement.bounds[0] + shrunk_geometry.placement.bounds[2]
                <= 392.0 + 0.5
        );
        assert!(shrunk_geometry.placement.bounds[1] >= 40.0 - 0.5);
        assert!(shrunk_geometry.placement.bounds[3] <= 440.0 + 0.5);

        // 3. Touch inside shadow margin passes through (`popup_takes_touch == false`),
        //    touch inside content hits the popup (`true`).
        assert!(!popup_takes_touch(4.0, 20.0, 200, 120, 8.0, 2.0)); // margin = 16px
        assert!(popup_takes_touch(20.0, 20.0, 200, 120, 8.0, 2.0));
        assert!(!popup_takes_touch(190.0, 20.0, 200, 120, 8.0, 2.0));
    }

    // ---- 3. Input, Multi-Touch, UTF-16 <-> UTF-8 IME, and Back Gesture tests ----

    fn parse_schema_u32_table(
        schema_text: &str,
        target_section: &str,
    ) -> std::collections::BTreeMap<String, u32> {
        let mut entries = std::collections::BTreeMap::new();
        let mut active_section = String::new();
        for raw_line in schema_text.lines() {
            let line = raw_line.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            if let Some(section) = line
                .strip_prefix('[')
                .and_then(|rest| rest.strip_suffix(']'))
            {
                active_section = section.trim().to_owned();
                continue;
            }
            if active_section != target_section {
                continue;
            }
            let Some((raw_key, raw_value)) = line.split_once('=') else {
                continue;
            };
            let key = raw_key.trim().to_owned();
            let value_text = raw_value.trim().replace('_', "");
            let parsed_value = if let Some(hex) = value_text.strip_prefix("0x") {
                u32::from_str_radix(hex, 16).expect("parse hex u32 in protocol/schema.toml")
            } else {
                value_text
                    .parse::<u32>()
                    .expect("parse decimal u32 in protocol/schema.toml")
            };
            assert!(
                entries.insert(key.clone(), parsed_value).is_none(),
                "duplicate key `{key}` in [{target_section}]"
            );
        }
        assert!(
            !entries.is_empty(),
            "section [{target_section}] missing or empty in protocol/schema.toml"
        );
        entries
    }

    #[test]
    fn virtual_key_codes_match_protocol_schema_ssot() {
        use std::collections::BTreeMap;

        let schema_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../protocol/schema.toml");
        let schema_text = std::fs::read_to_string(&schema_path).unwrap_or_else(|error| {
            panic!(
                "failed to read protocol schema {}: {error}",
                schema_path.display()
            )
        });

        let virtual_codes = parse_schema_u32_table(&schema_text, "keys.virtual_codes");
        let host_virtual_codes = parse_schema_u32_table(&schema_text, "keys.host_virtual_codes");

        let mut expected_named_constants: BTreeMap<String, u32> = BTreeMap::new();
        for (name, &code) in &host_virtual_codes {
            assert!(
                expected_named_constants
                    .insert(name.clone(), code)
                    .is_none(),
                "overlapping key `{name}` in protocol/schema.toml"
            );
        }
        for (name, &code) in &virtual_codes {
            let is_ascii_letter =
                name.len() == 1 && name.bytes().all(|byte| byte.is_ascii_uppercase());
            if is_ascii_letter {
                let offset = i32::from(name.as_bytes()[0] - b'A');
                assert_eq!(
                    android_keycode_to_vk(abi::AKEYCODE_A + offset),
                    code,
                    "Android letter mapping mismatch for schema key `{name}`"
                );
                continue;
            }
            let is_function_key = name.starts_with('F')
                && name.len() > 1
                && name[1..].bytes().all(|byte| byte.is_ascii_digit());
            if is_function_key {
                let number: u32 = name[1..].parse().expect("function key number");
                assert_eq!(
                    vk::F1 + (number - 1),
                    code,
                    "vk::F1 base mismatch for schema key `{name}`"
                );
                assert_eq!(
                    android_keycode_to_vk(abi::AKEYCODE_F1 + (number - 1) as i32),
                    code,
                    "Android function-key mapping mismatch for schema key `{name}`"
                );
                continue;
            }
            assert!(
                expected_named_constants
                    .insert(name.clone(), code)
                    .is_none(),
                "overlapping key `{name}` between [keys.virtual_codes] and [keys.host_virtual_codes]"
            );
        }

        let mut actual_named_constants: BTreeMap<String, u32> = BTreeMap::new();
        for &(name, code) in vk::SCHEMA_DEFINED_CONSTANTS {
            assert!(
                actual_named_constants
                    .insert(name.to_owned(), code)
                    .is_none(),
                "duplicate constant `{name}` in vk::SCHEMA_DEFINED_CONSTANTS"
            );
        }
        assert_eq!(
            actual_named_constants, expected_named_constants,
            "cuju-android vk::SCHEMA_DEFINED_CONSTANTS drifted from protocol/schema.toml"
        );

        // Verify standard Win32 / DOM extended VK codes (`0x30..=0x39`, `0x41..=0x5A`,
        // `F1..=F12`, `VK_BROWSER_BACK`/`FORWARD`, `VK_OEM_1..=VK_OEM_7`) have zero drift.
        for digit in 0..10u32 {
            assert_eq!(
                android_keycode_to_vk(abi::AKEYCODE_0 + digit as i32),
                0x30 + digit
            );
            assert_eq!(
                android_keycode_to_vk(abi::AKEYCODE_NUMPAD_0 + digit as i32),
                0x30 + digit
            );
        }
        for letter in 0..26u32 {
            assert_eq!(
                android_keycode_to_vk(abi::AKEYCODE_A + letter as i32),
                0x41 + letter
            );
        }
        for function_index in 0..12u32 {
            assert_eq!(
                android_keycode_to_vk(abi::AKEYCODE_F1 + function_index as i32),
                0x70 + function_index
            );
        }

        let expected_extended_dom_vks: &[(&str, u32, i32)] = &[
            ("VK_BROWSER_BACK", 0xA6, abi::AKEYCODE_BACK),
            ("VK_BROWSER_FORWARD", 0xA7, abi::AKEYCODE_FORWARD),
            ("VK_OEM_1", 0xBA, abi::AKEYCODE_SEMICOLON),
            ("VK_OEM_PLUS", 0xBB, abi::AKEYCODE_EQUALS),
            ("VK_OEM_COMMA", 0xBC, abi::AKEYCODE_COMMA),
            ("VK_OEM_MINUS", 0xBD, abi::AKEYCODE_MINUS),
            ("VK_OEM_PERIOD", 0xBE, abi::AKEYCODE_PERIOD),
            ("VK_OEM_2", 0xBF, abi::AKEYCODE_SLASH),
            ("VK_OEM_3", 0xC0, abi::AKEYCODE_GRAVE),
            ("VK_OEM_4", 0xDB, abi::AKEYCODE_LEFT_BRACKET),
            ("VK_OEM_5", 0xDC, abi::AKEYCODE_BACKSLASH),
            ("VK_OEM_6", 0xDD, abi::AKEYCODE_RIGHT_BRACKET),
            ("VK_OEM_7", 0xDE, abi::AKEYCODE_APOSTROPHE),
        ];
        assert_eq!(
            vk::EXTENDED_WIN32_DOM_CONSTANTS.len(),
            expected_extended_dom_vks.len()
        );
        for (&(actual_name, actual_code), &(expected_name, expected_code, android_keycode)) in
            vk::EXTENDED_WIN32_DOM_CONSTANTS
                .iter()
                .zip(expected_extended_dom_vks.iter())
        {
            assert_eq!(actual_name, expected_name);
            assert_eq!(actual_code, expected_code);
            assert_eq!(android_keycode_to_vk(android_keycode), expected_code);
            assert!(
                !actual_named_constants
                    .values()
                    .any(|&code| code == actual_code),
                "extended Win32/DOM VK `{actual_name}` collides with schema-defined key code {actual_code}"
            );
        }
    }

    #[test]
    fn keycode_and_modifier_mapping_covers_letters_digits_nav_fn_and_shortcuts() {
        assert_eq!(android_keycode_to_vk(abi::AKEYCODE_A), u32::from(b'A'));
        assert_eq!(android_keycode_to_vk(abi::AKEYCODE_Z), u32::from(b'Z'));
        assert_eq!(android_keycode_to_vk(abi::AKEYCODE_0), u32::from(b'0'));
        assert_eq!(android_keycode_to_vk(abi::AKEYCODE_9), u32::from(b'9'));
        assert_eq!(android_keycode_to_vk(abi::AKEYCODE_DEL), vk::BACKSPACE);
        assert_eq!(android_keycode_to_vk(abi::AKEYCODE_FORWARD_DEL), vk::DELETE);
        assert_eq!(android_keycode_to_vk(abi::AKEYCODE_ENTER), vk::ENTER);
        assert_eq!(android_keycode_to_vk(abi::AKEYCODE_TAB), vk::TAB);
        assert_eq!(android_keycode_to_vk(abi::AKEYCODE_ESCAPE), vk::ESCAPE);
        assert_eq!(
            android_keycode_to_vk(abi::AKEYCODE_DPAD_LEFT),
            vk::ARROW_LEFT
        );
        assert_eq!(
            android_keycode_to_vk(abi::AKEYCODE_DPAD_RIGHT),
            vk::ARROW_RIGHT
        );
        assert_eq!(android_keycode_to_vk(abi::AKEYCODE_DPAD_UP), vk::ARROW_UP);
        assert_eq!(
            android_keycode_to_vk(abi::AKEYCODE_DPAD_DOWN),
            vk::ARROW_DOWN
        );
        assert_eq!(android_keycode_to_vk(abi::AKEYCODE_F1), vk::F1);
        assert_eq!(android_keycode_to_vk(abi::AKEYCODE_F12), vk::F1 + 11);
        assert_eq!(android_keycode_to_vk(abi::AKEYCODE_BACK), vk::BROWSER_BACK);

        // Shift key down folds SHIFT even when meta_state == 0.
        let shift_down = android_meta_to_modifiers(0, abi::AKEYCODE_SHIFT_LEFT, true);
        assert!(shift_down.contains(KeyModifiers::SHIFT));

        // Plain printable 'a' emits KeyDown + TextInput("a").
        let plain = translate_android_key_event(abi::AKEYCODE_A, 0, true, 0, u32::from('a'));
        assert_eq!(
            plain,
            vec![
                WindowEvent::KeyDown {
                    key_code: u32::from(b'A'),
                    modifiers: KeyModifiers::empty(),
                    repeat: false,
                },
                WindowEvent::TextInput {
                    text: String::from("a"),
                },
            ]
        );

        // Ctrl+A suppresses TextInput.
        let ctrl_a = translate_android_key_event(
            abi::AKEYCODE_A,
            abi::AMETA_CTRL_ON,
            true,
            1,
            u32::from('a'),
        );
        assert_eq!(
            ctrl_a,
            vec![WindowEvent::KeyDown {
                key_code: u32::from(b'A'),
                modifiers: KeyModifiers::CONTROL,
                repeat: true,
            }]
        );
    }

    #[test]
    fn multitouch_tracker_handles_pointer_promotion_slop_double_tap_scroll_and_cancel() {
        let mut tracker = TouchPointerTracker::new();
        let scale = 2.0;

        // Finger 0 down at (100px, 200px) -> logical (50, 100), click_count = 1
        let down_events = tracker.process_motion(
            &AndroidMotionInput {
                raw_action: abi::AMOTION_EVENT_ACTION_DOWN,
                event_time_milliseconds: 1000,
                button_state: abi::AMOTION_EVENT_BUTTON_PRIMARY,
                meta_state: 0,
                vertical_scroll: 0.0,
                horizontal_scroll: 0.0,
                pointers: vec![TouchPointerSample {
                    pointer_id: 10,
                    x_pixels: 100.0,
                    y_pixels: 200.0,
                    tool_type: abi::AMOTION_EVENT_TOOL_TYPE_FINGER,
                    pressure: 1.0,
                }],
            },
            scale,
        );
        assert_eq!(
            down_events,
            vec![WindowEvent::PointerDown {
                x: 50.0,
                y: 100.0,
                button: PointerButton::Primary,
                click_count: 1,
                modifiers: KeyModifiers::empty(),
            }]
        );
        assert_eq!(tracker.primary_pointer_id(), Some(10));
        assert!(!tracker.is_dragging());

        // Second finger (pointer_id=20) touches down at index 1
        let pointer_down_events = tracker.process_motion(
            &AndroidMotionInput {
                raw_action: abi::AMOTION_EVENT_ACTION_POINTER_DOWN
                    | (1 << abi::AMOTION_EVENT_ACTION_POINTER_INDEX_SHIFT),
                event_time_milliseconds: 1020,
                button_state: abi::AMOTION_EVENT_BUTTON_PRIMARY,
                meta_state: 0,
                vertical_scroll: 0.0,
                horizontal_scroll: 0.0,
                pointers: vec![
                    TouchPointerSample {
                        pointer_id: 10,
                        x_pixels: 100.0,
                        y_pixels: 200.0,
                        tool_type: abi::AMOTION_EVENT_TOOL_TYPE_FINGER,
                        pressure: 1.0,
                    },
                    TouchPointerSample {
                        pointer_id: 20,
                        x_pixels: 300.0,
                        y_pixels: 400.0,
                        tool_type: abi::AMOTION_EVENT_TOOL_TYPE_FINGER,
                        pressure: 1.0,
                    },
                ],
            },
            scale,
        );
        assert!(pointer_down_events.is_empty());
        assert_eq!(tracker.active_pointer_count(), 2);
        assert_eq!(tracker.primary_pointer_id(), Some(10));

        // Move primary finger beyond touch slop (50 -> 90 dp = 40dp >= 16dp)
        let move_events = tracker.process_motion(
            &AndroidMotionInput {
                raw_action: abi::AMOTION_EVENT_ACTION_MOVE,
                event_time_milliseconds: 1040,
                button_state: abi::AMOTION_EVENT_BUTTON_PRIMARY,
                meta_state: 0,
                vertical_scroll: 0.0,
                horizontal_scroll: 0.0,
                pointers: vec![
                    TouchPointerSample {
                        pointer_id: 10,
                        x_pixels: 180.0,
                        y_pixels: 200.0,
                        tool_type: abi::AMOTION_EVENT_TOOL_TYPE_FINGER,
                        pressure: 1.0,
                    },
                    TouchPointerSample {
                        pointer_id: 20,
                        x_pixels: 320.0,
                        y_pixels: 420.0,
                        tool_type: abi::AMOTION_EVENT_TOOL_TYPE_FINGER,
                        pressure: 1.0,
                    },
                ],
            },
            scale,
        );
        assert!(tracker.is_dragging());
        assert_eq!(
            move_events,
            vec![WindowEvent::PointerMove {
                x: 90.0,
                y: 100.0,
                modifiers: KeyModifiers::empty(),
            }]
        );

        // Primary finger (index 0, id=10) lifts while finger 20 stays down ->
        // pointer 20 is promoted to primary and emits PointerMove to (160, 210)!
        let pointer_up_events = tracker.process_motion(
            &AndroidMotionInput {
                raw_action: abi::AMOTION_EVENT_ACTION_POINTER_UP
                    | (0 << abi::AMOTION_EVENT_ACTION_POINTER_INDEX_SHIFT),
                event_time_milliseconds: 1060,
                button_state: abi::AMOTION_EVENT_BUTTON_PRIMARY,
                meta_state: 0,
                vertical_scroll: 0.0,
                horizontal_scroll: 0.0,
                pointers: vec![
                    TouchPointerSample {
                        pointer_id: 10,
                        x_pixels: 180.0,
                        y_pixels: 200.0,
                        tool_type: abi::AMOTION_EVENT_TOOL_TYPE_FINGER,
                        pressure: 1.0,
                    },
                    TouchPointerSample {
                        pointer_id: 20,
                        x_pixels: 320.0,
                        y_pixels: 420.0,
                        tool_type: abi::AMOTION_EVENT_TOOL_TYPE_FINGER,
                        pressure: 1.0,
                    },
                ],
            },
            scale,
        );
        assert_eq!(tracker.primary_pointer_id(), Some(20));
        assert_eq!(tracker.active_pointer_count(), 1);
        assert_eq!(
            pointer_up_events,
            vec![WindowEvent::PointerMove {
                x: 160.0,
                y: 210.0,
                modifiers: KeyModifiers::empty(),
            }]
        );

        // Cancel clears all active pointers and emits PointerCancel.
        let cancel_events = tracker.process_motion(
            &AndroidMotionInput {
                raw_action: abi::AMOTION_EVENT_ACTION_CANCEL,
                event_time_milliseconds: 1080,
                button_state: 0,
                meta_state: 0,
                vertical_scroll: 0.0,
                horizontal_scroll: 0.0,
                pointers: vec![],
            },
            scale,
        );
        assert_eq!(cancel_events, vec![WindowEvent::PointerCancel]);
        assert_eq!(tracker.primary_pointer_id(), None);
        assert_eq!(tracker.active_pointer_count(), 0);

        // Quick second tap at same spot increments click_count to 2.
        let second_tap_events = tracker.process_motion(
            &AndroidMotionInput {
                raw_action: abi::AMOTION_EVENT_ACTION_DOWN,
                event_time_milliseconds: 1150,
                button_state: abi::AMOTION_EVENT_BUTTON_PRIMARY,
                meta_state: 0,
                vertical_scroll: 0.0,
                horizontal_scroll: 0.0,
                pointers: vec![TouchPointerSample {
                    pointer_id: 30,
                    x_pixels: 104.0,
                    y_pixels: 202.0,
                    tool_type: abi::AMOTION_EVENT_TOOL_TYPE_FINGER,
                    pressure: 1.0,
                }],
            },
            scale,
        );
        assert!(matches!(
            second_tap_events.as_slice(),
            [WindowEvent::PointerDown { click_count: 2, .. }]
        ));

        // Scroll axis conversion (vertical_scroll=+1.0 => dy=-48.0, horizontal_scroll=+0.5 => dx=+24.0).
        let scroll_events = tracker.process_motion(
            &AndroidMotionInput {
                raw_action: abi::AMOTION_EVENT_ACTION_SCROLL,
                event_time_milliseconds: 1200,
                button_state: 0,
                meta_state: 0,
                vertical_scroll: 1.0,
                horizontal_scroll: 0.5,
                pointers: vec![TouchPointerSample {
                    pointer_id: 0,
                    x_pixels: 200.0,
                    y_pixels: 100.0,
                    tool_type: abi::AMOTION_EVENT_TOOL_TYPE_MOUSE,
                    pressure: 0.0,
                }],
            },
            scale,
        );
        assert_eq!(
            scroll_events,
            vec![WindowEvent::Scroll {
                x: 100.0,
                y: 50.0,
                dx: 24.0,
                dy: -48.0,
                modifiers: KeyModifiers::empty(),
            }]
        );
    }

    #[test]
    fn utf16_utf8_ime_offsets_handle_cjk_and_emoji_surrogate_pairs_and_back_gesture() {
        // "A你🚀B":
        // 'A':  UTF-8 len 1 (byte 0..1), UTF-16 len 1 (cu 0..1)
        // '你': UTF-8 len 3 (byte 1..4), UTF-16 len 1 (cu 1..2)
        // '🚀': UTF-8 len 4 (byte 4..8), UTF-16 len 2 (cu 2..4, surrogate pair!)
        // 'B':  UTF-8 len 1 (byte 8..9), UTF-16 len 1 (cu 4..5)
        let sample = "A你🚀B";
        assert_eq!(utf16_offset_to_utf8_byte(sample, 0), 0);
        assert_eq!(utf16_offset_to_utf8_byte(sample, 1), 1);
        assert_eq!(utf16_offset_to_utf8_byte(sample, 2), 4);
        // Offset 3 falls inside '🚀' surrogate pair -> snaps safely to byte 4!
        assert_eq!(utf16_offset_to_utf8_byte(sample, 3), 4);
        assert_eq!(utf16_offset_to_utf8_byte(sample, 4), 8);
        assert_eq!(utf16_offset_to_utf8_byte(sample, 5), 9);
        assert_eq!(utf16_offset_to_utf8_byte(sample, 999), 9);

        assert_eq!(utf8_byte_to_utf16_offset(sample, 0), 0);
        assert_eq!(utf8_byte_to_utf16_offset(sample, 1), 1);
        assert_eq!(utf8_byte_to_utf16_offset(sample, 4), 2);
        // Byte 6 is inside '🚀' -> snaps cleanly to cu 2!
        assert_eq!(utf8_byte_to_utf16_offset(sample, 6), 2);
        assert_eq!(utf8_byte_to_utf16_offset(sample, 8), 4);
        assert_eq!(utf8_byte_to_utf16_offset(sample, 9), 5);

        // Reversed range (4, 1) normalizes cleanly to bytes (1, 8).
        assert_eq!(utf16_range_to_utf8(sample, 4, 1), (1, 8));

        // IME preedit + commit lifecycle with CJK & emoji
        let mut ime = AndroidImeState::new();
        let preedit_events = ime.set_composing_text("你好🚀", 1);
        assert_eq!(
            preedit_events,
            vec![WindowEvent::ImePreedit {
                cursor_start: 10, // "你好"(6) + "🚀"(4) = 10 UTF-8 bytes
                cursor_end: 10,
                text: String::from("你好🚀"),
            }]
        );
        assert!(ime.is_composing());

        // Non-positive cursor positions (`<= 0`) are relative to the start of composing text
        // per Android `InputConnection.setComposingText` semantics and clamp to `0`.
        for non_positive in [0, -1, -2, i32::MIN] {
            let start_preedit_events = ime.set_composing_text("你好🚀", non_positive);
            assert_eq!(
                start_preedit_events,
                vec![WindowEvent::ImePreedit {
                    cursor_start: 0,
                    cursor_end: 0,
                    text: String::from("你好🚀"),
                }]
            );
        }
        // Positive cursor positions (`> 0`) are relative to end of composing text (`1` = end, clamped).
        let end_preedit_events = ime.set_composing_text("你好🚀", 5);
        assert_eq!(
            end_preedit_events,
            vec![WindowEvent::ImePreedit {
                cursor_start: 10,
                cursor_end: 10,
                text: String::from("你好🚀"),
            }]
        );

        let committed = ime.commit_text("你好世界🚀");
        assert!(!ime.is_composing());
        assert_eq!(
            committed,
            vec![
                WindowEvent::ImePreedit {
                    cursor_start: 0,
                    cursor_end: 0,
                    text: String::new(),
                },
                WindowEvent::TextInput {
                    text: String::from("你好世界🚀"),
                },
            ]
        );

        // Predictive back gesture state machine
        let mut back = BackGestureState::new();
        assert_eq!(
            back.on_started(BackGestureEdge::Left),
            BackGestureAction::Progress {
                progress: 0.0,
                edge: BackGestureEdge::Left,
            }
        );
        assert_eq!(
            back.on_progressed(1.5, BackGestureEdge::Left),
            BackGestureAction::Progress {
                progress: 1.0,
                edge: BackGestureEdge::Left,
            }
        );
        assert_eq!(back.on_cancelled(), BackGestureAction::Cancelled);
        assert!(!back.is_active());
        assert_eq!(back.on_invoked(true), BackGestureAction::DismissTopPopup);
        assert_eq!(back.on_invoked(false), BackGestureAction::DispatchAppBack);
    }

    // ---- 4. Android fonts.xml Parser tests ----

    #[test]
    fn ime_commits_and_finished_compositions_insert_text_exactly_once_in_order() {
        fn inserted_text(events: &[WindowEvent]) -> String {
            events
                .iter()
                .filter_map(|event| match event {
                    WindowEvent::TextInput { text } => Some(text.as_str()),
                    _ => None,
                })
                .collect()
        }
        let cleared_preedit = WindowEvent::ImePreedit {
            cursor_start: 0,
            cursor_end: 0,
            text: String::new(),
        };

        // Per-character commits (hardware keys routed through the IME, `adb shell input text`,
        // soft-keyboard taps) insert each character once, in order, with no preedit churn.
        let mut ime = AndroidImeState::new();
        let mut events = Vec::new();
        for character in ["a", "b", "c", "1", "2", "3", "C", "u", "J", "u"] {
            let committed = ime.commit_text(character);
            assert_eq!(
                committed,
                vec![WindowEvent::TextInput {
                    text: character.to_owned(),
                }]
            );
            events.extend(committed);
        }
        assert_eq!(inserted_text(&events), "abc123CuJu");

        // Legitimate repeats are never collapsed (no adjacent-string or timing dedup).
        let mut repeats = Vec::new();
        for _ in 0..3 {
            repeats.extend(ime.commit_text("a"));
        }
        assert_eq!(inserted_text(&repeats), "aaa");
        assert_eq!(repeats.len(), 3);

        // Gboard-style word composition: `q`, `w` stay preedit; finishing commits the native
        // pending composition exactly once, then the separator commit inserts only itself.
        assert_eq!(
            ime.set_composing_text("q", 1),
            vec![WindowEvent::ImePreedit {
                cursor_start: 1,
                cursor_end: 1,
                text: String::from("q"),
            }]
        );
        assert_eq!(
            ime.set_composing_text("qw", 1),
            vec![WindowEvent::ImePreedit {
                cursor_start: 2,
                cursor_end: 2,
                text: String::from("qw"),
            }]
        );
        assert_eq!(
            ime.finish_composing_text(),
            vec![
                cleared_preedit.clone(),
                WindowEvent::TextInput {
                    text: String::from("qw"),
                },
            ]
        );
        assert!(!ime.is_composing());
        assert_eq!(ime.composing_text(), "");
        // `InputConnection.closeConnection()` / IMM focus changes may call
        // `finishComposingText()` again; a repeated finish must not re-insert the word.
        assert_eq!(ime.finish_composing_text(), Vec::new());
        assert_eq!(
            ime.commit_text(" "),
            vec![WindowEvent::TextInput {
                text: String::from(" "),
            }]
        );

        // Commit that replaces an active composition clears the preedit before inserting once.
        ime.set_composing_text("Cu", 1);
        assert_eq!(
            ime.commit_text("Cuju"),
            vec![
                cleared_preedit.clone(),
                WindowEvent::TextInput {
                    text: String::from("Cuju"),
                },
            ]
        );

        // A composition cancelled natively (focus switch / IME disabled) is never resurrected
        // by a later `finishComposingText()` coming from the stale Java Editable.
        ime.set_composing_text("stale", 1);
        assert_eq!(ime.cancel_composing(), Some(cleared_preedit));
        assert_eq!(ime.finish_composing_text(), Vec::new());

        // Empty composing text (IME backspace through the last preedit character) only clears.
        ime.set_composing_text("x", 1);
        assert_eq!(
            ime.set_composing_text("", 1),
            vec![WindowEvent::ImePreedit {
                cursor_start: 0,
                cursor_end: 0,
                text: String::new(),
            }]
        );
        assert_eq!(ime.finish_composing_text(), Vec::new());
    }

    #[test]
    fn fonts_xml_parses_aliases_weights_styles_cjk_arabic_emoji_and_survives_malformed_xml() {
        const FIXTURE_XML: &str = r#"<?xml version="1.0" encoding="utf-8"?>
        <!-- Realistic AOSP fonts.xml fixture -->
        <familyset version="23">
            <family name="sans-serif">
                <font weight="300" style="normal">Roboto-Light.ttf</font>
                <font weight="400" style="normal">Roboto-Regular.ttf</font>
                <font weight="400" style="italic">Roboto-Italic.ttf</font>
                <font weight="700" style="normal">Roboto-Bold.ttf</font>
                <font weight="700" style="italic">Roboto-BoldItalic.ttf</font>
            </family>
            <alias name="sans-serif-light" to="sans-serif" weight="300" />
            <alias name="arial" to="sans-serif" />
            <alias name="loop-a" to="loop-b" />
            <alias name="loop-b" to="loop-a" />

            <family name="serif">
                <font weight="400" style="normal">NotoSerif-Regular.ttf</font>
                <font weight="700" style="normal">NotoSerif-Bold.ttf</font>
            </family>

            <family lang="ar">
                <font weight="400" style="normal">NotoNaskhArabic-Regular.ttf</font>
                <font weight="700" style="normal">NotoNaskhArabic-Bold.ttf</font>
            </family>

            <family lang="zh-Hans">
                <font weight="400" style="normal" index="2">NotoSansCJK-Regular.ttc</font>
                <font weight="400" style="normal" index="2" fallbackFor="serif">NotoSerifCJK-Regular.ttc</font>
            </family>

            <family lang="ja">
                <font weight="400" style="normal" index="0">NotoSansCJK-Regular.ttc</font>
            </family>

            <family lang="ko">
                <font weight="400" style="normal" index="1">NotoSansCJK-Regular.ttc</font>
            </family>

            <family lang="und-Zsye">
                <font weight="400" style="normal">NotoColorEmoji.ttf</font>
            </family>
        </familyset>"#;

        let mut catalog = AndroidFontsCatalog::with_font_dirs(["/system/fonts"]);
        catalog.parse_xml_unverified(FIXTURE_XML);

        assert_eq!(catalog.family_count(), 7);
        assert_eq!(catalog.alias_count(), 4);

        // Alias with weight override (`sans-serif-light` -> Roboto-Light.ttf)
        let light = catalog
            .match_font("sans-serif-light", 400, false)
            .expect("sans-serif-light");
        assert_eq!(light.path, Path::new("/system/fonts/Roboto-Light.ttf"));
        assert_eq!(light.weight, 300);

        // Alias chain + italic + closest weight (weight 600 prefers 700 bold italic)
        let bold_italic = catalog
            .match_font("arial", 600, true)
            .expect("arial bold italic");
        assert_eq!(
            bold_italic.path,
            Path::new("/system/fonts/Roboto-BoldItalic.ttf")
        );
        assert!(bold_italic.italic);

        // Cyclic alias terminates cleanly and falls back to sans-serif
        let cyclic = catalog
            .match_font("loop-a", 400, false)
            .expect("cyclic alias fallback");
        assert_eq!(cyclic.path, Path::new("/system/fonts/Roboto-Regular.ttf"));

        // CJK zh-Hans fallback for sans-serif picks NotoSansCJK index 2 first;
        // for serif picks `fallbackFor="serif"` NotoSerifCJK first!
        let simplified_chinese_sans =
            catalog.fallback_chain("sans-serif", 400, false, Some("zh-Hans"));
        assert_eq!(
            simplified_chinese_sans[0].path,
            Path::new("/system/fonts/NotoSansCJK-Regular.ttc")
        );
        assert_eq!(simplified_chinese_sans[0].face_index, 2);

        let simplified_chinese_serif = catalog.fallback_chain("serif", 400, false, Some("zh-Hans"));
        assert_eq!(
            simplified_chinese_serif[0].path,
            Path::new("/system/fonts/NotoSerifCJK-Regular.ttc")
        );

        // Japanese, Korean, Arabic, and Emoji fallback chains
        let japanese_fallback = catalog.fallback_chain("sans-serif", 400, false, Some("ja"));
        assert_eq!(japanese_fallback[0].face_index, 0);
        let korean_fallback = catalog.fallback_chain("sans-serif", 400, false, Some("ko"));
        assert_eq!(korean_fallback[0].face_index, 1);
        let arabic_fallback = catalog.fallback_chain("sans-serif", 400, false, Some("ar"));
        assert_eq!(
            arabic_fallback[0].path,
            Path::new("/system/fonts/NotoNaskhArabic-Regular.ttf")
        );
        let emoji_fallback = catalog.fallback_chain("sans-serif", 400, false, Some("und-Zsye"));
        assert_eq!(
            emoji_fallback[0].path,
            Path::new("/system/fonts/NotoColorEmoji.ttf")
        );

        // Malformed / truncated / garbage XML never panics
        let mut resilient = AndroidFontsCatalog::with_font_dirs(["/system/fonts"]);
        resilient.parse_xml_unverified(
            "<<<broken> <!-- unterminated comment\0<family name=\"x\"><font weight=\"bad\">Foo.ttf",
        );
        resilient.parse_xml_unverified(
            "<familyset><family name=\"ok\"><font weight=\"500\">Ok.ttf</font>",
        );
        assert_eq!(
            resilient
                .match_font("ok", 500, false)
                .map(|entry| entry.path.as_path()),
            Some(Path::new("/system/fonts/Ok.ttf"))
        );
    }

    // ---- 5. AHardwareBuffer & VkSamplerYcbcrConversion planning tests ----

    #[test]
    fn ahb_video_format_planning_crop_and_ycbcr_lru_cache_eviction() {
        // 1. YUV 4:2:0 semi-planar with standard Vulkan format
        let yuv_description = abi::AHardwareBuffer_Desc {
            width: 1920,
            height: 1088, // 1080p with 8px coded height padding
            layers: 1,
            format: abi::AHARDWAREBUFFER_FORMAT_Y8Cb8Cr8_420,
            usage: abi::AHARDWAREBUFFER_USAGE_GPU_SAMPLED_IMAGE,
            stride: 1920,
            rfu0: 0,
            rfu1: 0,
        };
        let yuv_plan = AhbFormatPlan::plan(&yuv_description, 0, VideoColorimetry::bt709_narrow())
            .expect("YUV 420 plan");
        assert_eq!(
            yuv_plan.vk_format.as_raw(),
            ash_vk::Format::G8_B8R8_2PLANE_420_UNORM.as_raw()
        );
        assert_eq!(yuv_plan.format_resolution, FormatResolution::Resolved);
        assert_eq!(yuv_plan.plane_count, 2);
        assert!(yuv_plan.requires_ycbcr_conversion);
        assert_eq!(yuv_plan.colorimetry.model, YcbcrColorModel::Ycbcr709);
        assert_eq!(yuv_plan.colorimetry.range, YcbcrRange::Narrow);
        assert_eq!(
            yuv_plan.colorimetry.x_chroma_offset,
            ChromaLocation::Midpoint
        );
        assert!(yuv_plan.ycbcr_key().is_some());

        // Visible 1920x1080 crop inside 1920x1088 coded buffer
        let crop = VideoCropRect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        };
        let uv_transform = crop
            .normalized_uv_transform(1920, 1088)
            .expect("valid crop");
        assert!((uv_transform[0] - 1.0).abs() < 1e-6);
        assert!((uv_transform[1] - (1080.0 / 1088.0)).abs() < 1e-6);
        assert_eq!(uv_transform[2], 0.0);
        assert_eq!(uv_transform[3], 0.0);
        // Out-of-bounds crop rejected cleanly
        assert_eq!(
            VideoCropRect {
                x: 10,
                y: 0,
                width: 1920,
                height: 1080
            }
            .normalized_uv_transform(1920, 1088),
            None
        );

        // 2. Standard RGBA8 requires no YCbCr conversion
        let rgba_description = abi::AHardwareBuffer_Desc {
            width: 640,
            height: 480,
            layers: 1,
            format: abi::AHARDWAREBUFFER_FORMAT_R8G8B8A8_UNORM,
            usage: abi::AHARDWAREBUFFER_USAGE_GPU_SAMPLED_IMAGE,
            stride: 640,
            rfu0: 0,
            rfu1: 0,
        };
        let rgba_plan = AhbFormatPlan::plan(&rgba_description, 0, VideoColorimetry::bt709_narrow())
            .expect("RGBA8 plan");
        assert_eq!(
            rgba_plan.vk_format.as_raw(),
            ash_vk::Format::R8G8B8A8_UNORM.as_raw()
        );
        assert_eq!(rgba_plan.format_resolution, FormatResolution::Resolved);
        assert_eq!(rgba_plan.plane_count, 1);
        assert!(!rgba_plan.requires_ycbcr_conversion);
        assert!(rgba_plan.ycbcr_key().is_none());

        // 3. Vendor / implementation-defined external format:
        //    - Strict offline `AhbFormatPlan::plan` requires `driver_external_format != 0`.
        //    - Runtime `AhbFormatPlan::plan_for_vulkan_import` / `AndroidVideoInterop::plan_frame_for_vulkan_import`
        //      accepts `driver_external_format == 0` so `cuju-vulkan::VulkanRenderer::import_android_hardware_buffer`
        //      can resolve the driver format via `vkGetAndroidHardwareBufferPropertiesANDROID`.
        let vendor_description = abi::AHardwareBuffer_Desc {
            width: 3840,
            height: 2160,
            layers: 1,
            format: abi::AHARDWAREBUFFER_FORMAT_IMPLEMENTATION_DEFINED,
            usage: abi::AHARDWAREBUFFER_USAGE_GPU_SAMPLED_IMAGE
                | abi::AHARDWAREBUFFER_USAGE_PROTECTED_CONTENT,
            stride: 3840,
            rfu0: 0,
            rfu1: 0,
        };
        assert!(
            AhbFormatPlan::plan(&vendor_description, 0, VideoColorimetry::bt2020_narrow()).is_err()
        );

        let deferred_plan = AhbFormatPlan::plan_for_vulkan_import(
            &vendor_description,
            0,
            VideoColorimetry::bt2020_narrow(),
        )
        .expect("IMPLEMENTATION_DEFINED with external_format=0 must succeed for Vulkan import");
        assert_eq!(
            deferred_plan.vk_format.as_raw(),
            ash_vk::Format::UNDEFINED.as_raw()
        );
        assert_eq!(deferred_plan.external_format, 0);
        assert_eq!(
            deferred_plan.format_resolution,
            FormatResolution::DeferredToDriver
        );
        assert!(deferred_plan.requires_ycbcr_conversion);
        assert!(deferred_plan.protected_content);
        let deferred_vulkan_description = deferred_plan.to_vulkan_description();
        assert_eq!(
            deferred_vulkan_description.vk_format.as_raw(),
            ash_vk::Format::UNDEFINED.as_raw()
        );
        assert_eq!(deferred_vulkan_description.external_format, 0);
        assert_eq!(
            deferred_vulkan_description.ycbcr_model,
            YcbcrColorModel::Ycbcr2020
        );

        let vendor_custom_yuv_description = abi::AHardwareBuffer_Desc {
            format: 0x7FA3_0C06, // Qualcomm vendor MediaCodec YUV format
            ..vendor_description
        };
        let vendor_custom_plan = AhbFormatPlan::plan_for_vulkan_import(
            &vendor_custom_yuv_description,
            0,
            VideoColorimetry::bt709_narrow(),
        )
        .expect("vendor YUV format with external_format=0 must succeed for Vulkan import");
        assert_eq!(
            vendor_custom_plan.format_resolution,
            FormatResolution::DeferredToDriver
        );
        assert_eq!(
            vendor_custom_plan.to_vulkan_description().external_format,
            0
        );

        let vendor_plan = AhbFormatPlan::plan(
            &vendor_description,
            0x564E_4452,
            VideoColorimetry::bt2020_narrow(),
        )
        .expect("vendor external format plan");
        assert_eq!(
            vendor_plan.vk_format.as_raw(),
            ash_vk::Format::UNDEFINED.as_raw()
        );
        assert_eq!(vendor_plan.external_format, 0x564E_4452);
        assert_eq!(vendor_plan.format_resolution, FormatResolution::Resolved);
        assert!(vendor_plan.requires_ycbcr_conversion);
        assert!(vendor_plan.protected_content);
        let vulkan_description = vendor_plan.to_vulkan_description();
        assert_eq!(vulkan_description.external_format, 0x564E_4452);
        assert_eq!(vulkan_description.ycbcr_model, YcbcrColorModel::Ycbcr2020);

        // 4. BLOB format rejected for video sampling under both strict and Vulkan-import planning
        let blob_description = abi::AHardwareBuffer_Desc {
            width: 256,
            height: 1,
            layers: 1,
            format: abi::AHARDWAREBUFFER_FORMAT_BLOB,
            usage: 0,
            stride: 256,
            rfu0: 0,
            rfu1: 0,
        };
        assert!(AhbFormatPlan::plan(&blob_description, 0, VideoColorimetry::default()).is_err());
        assert!(
            AhbFormatPlan::plan_for_vulkan_import(
                &blob_description,
                0,
                VideoColorimetry::default()
            )
            .is_err()
        );

        // 5. Bounded YCbCr conversion LRU cache evicts least-recently-used key
        let mut cache = YcbcrConversionCache::new(2);
        let key_1 = yuv_plan.ycbcr_key().expect("key_1");
        let key_2 = AhbFormatPlan::plan(&yuv_description, 0, VideoColorimetry::bt601_narrow())
            .expect("bt601")
            .ycbcr_key()
            .expect("key_2");
        let key_3 = vendor_plan.ycbcr_key().expect("key_3");

        assert!(cache.insert(key_1, 101u32).is_none());
        assert!(cache.insert(key_2, 202u32).is_none());
        // Touch key_1 so key_2 becomes the LRU entry
        assert_eq!(cache.get(&key_1), Some(&101));
        let evicted = cache.insert(key_3, 303u32);
        assert_eq!(evicted, Some((key_2, 202)));
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.get(&key_2), None);
        assert_eq!(cache.get(&key_3), Some(&303));
        assert_eq!(cache.drain().len(), 2);
        assert!(cache.is_empty());

        // 6. AndroidVideoInterop deduplicates resolved format plans, keeps deferred plans
        //    uncached until the driver reports either a concrete `vk_format` or non-zero
        //    `external_format`, and backfills both driver resolution paths.
        let mut interop = AndroidVideoInterop::new(4);
        let _ = interop
            .plan_frame(&yuv_description, 0, VideoColorimetry::bt709_narrow())
            .expect("frame 1");
        let _ = interop
            .plan_frame(&yuv_description, 0, VideoColorimetry::bt709_narrow())
            .expect("frame 2");
        assert_eq!(interop.cached_conversions(), 1);
        let interop_deferred = interop
            .plan_frame_for_vulkan_import(&vendor_description, 0, VideoColorimetry::bt2020_narrow())
            .expect("IMPLEMENTATION_DEFINED runtime Vulkan import plan");
        assert_eq!(interop_deferred.external_format, 0);
        assert_eq!(
            interop_deferred.format_resolution,
            FormatResolution::DeferredToDriver
        );
        assert_eq!(interop.cached_conversions(), 1);

        // Still unresolved stays uncached.
        let still_deferred =
            interop.record_driver_resolved_plan(interop_deferred, ash_vk::Format::UNDEFINED, 0);
        assert_eq!(
            still_deferred.format_resolution,
            FormatResolution::DeferredToDriver
        );
        assert_eq!(interop.cached_conversions(), 1);

        // Driver resolves concrete `vk_format` with `external_format == 0` -> cached.
        let resolved_by_vk_format = interop.record_driver_resolved_plan(
            interop_deferred,
            ash_vk::Format::G8_B8R8_2PLANE_420_UNORM,
            0,
        );
        assert_eq!(
            resolved_by_vk_format.format_resolution,
            FormatResolution::Resolved
        );
        assert_eq!(interop.cached_conversions(), 2);

        // Driver resolves opaque `external_format != 0` with `vk_format == UNDEFINED` -> cached.
        let resolved_by_external_format = interop.record_driver_resolved_plan(
            interop_deferred,
            ash_vk::Format::UNDEFINED,
            0x564E_4452,
        );
        assert_eq!(
            resolved_by_external_format.format_resolution,
            FormatResolution::Resolved
        );
        assert_eq!(interop.cached_conversions(), 3);
    }

    // ---- 6. Accessibility Bridge SSoT, ImageDecoder, SurfaceHandle, and TextSystem tests ----

    #[test]
    fn accessibility_bridge_uses_cuju_platform_constants_and_dispatches_actions() {
        use accesskit::{Action, Live, Role};
        use cuju_platform::{
            A11Y_ACTION_CLICK, A11Y_ACTION_SET_VALUE, A11Y_ACTION_SHOW_CONTEXT_MENU,
            A11Y_FLAG_CLICKABLE, A11Y_FLAG_CONTEXT_MENU, A11Y_FLAG_FOCUSABLE, A11Y_ROLE_ALERT,
            A11Y_ROLE_BUTTON, A11Y_ROLE_STATUS, A11Y_ROLE_TEXT_INPUT, A11Y_ROLE_WINDOW, A11yDiffOp,
            AccessibilityBridge, InputEvent,
        };

        let mut bridge = AndroidAccessibilityBridge::new(None);
        bridge.set_scale_factor(2.0);
        bridge
            .apply_diff(&[
                A11yDiffOp::SetRoot {
                    root_id: 1,
                    focus_id: 2,
                },
                A11yDiffOp::UpsertNode {
                    node_id: 1,
                    parent_id: 0,
                    role: A11Y_ROLE_WINDOW,
                    flags: 0,
                    bounds: [0.0, 0.0, 400.0, 800.0],
                    children: vec![2, 3, 4, 5],
                    label: String::from("Main"),
                    value: String::new(),
                },
                A11yDiffOp::UpsertNode {
                    node_id: 2,
                    parent_id: 1,
                    role: A11Y_ROLE_BUTTON,
                    flags: A11Y_FLAG_FOCUSABLE | A11Y_FLAG_CLICKABLE | A11Y_FLAG_CONTEXT_MENU,
                    bounds: [10.0, 20.0, 100.0, 40.0],
                    children: Vec::new(),
                    label: String::from("Submit"),
                    value: String::new(),
                },
                A11yDiffOp::UpsertNode {
                    node_id: 3,
                    parent_id: 1,
                    role: A11Y_ROLE_TEXT_INPUT,
                    flags: A11Y_FLAG_FOCUSABLE,
                    bounds: [10.0, 80.0, 200.0, 40.0],
                    children: Vec::new(),
                    label: String::from("Name"),
                    value: String::from("Alice"),
                },
                A11yDiffOp::UpsertNode {
                    node_id: 4,
                    parent_id: 1,
                    role: A11Y_ROLE_ALERT,
                    flags: 0,
                    bounds: [0.0, 0.0, 100.0, 20.0],
                    children: Vec::new(),
                    label: String::from("Error"),
                    value: String::new(),
                },
                A11yDiffOp::UpsertNode {
                    node_id: 5,
                    parent_id: 1,
                    role: A11Y_ROLE_STATUS,
                    flags: 0,
                    bounds: [0.0, 20.0, 100.0, 20.0],
                    children: Vec::new(),
                    label: String::from("Ready"),
                    value: String::new(),
                },
            ])
            .expect("apply_diff");

        let button = bridge.virtual_node(2).expect("button virtual node");
        assert_eq!(button.role, Role::Button);
        assert_eq!(button.bounds_pixels, [20, 40, 220, 120]);
        assert!(button.focused);

        let update = bridge.latest_tree_update().expect("tree update");
        let button_node = update
            .nodes
            .iter()
            .find(|(id, _)| id.0 == 2)
            .map(|(_, node)| node)
            .expect("button accesskit node");
        assert!(button_node.supports_action(Action::ShowContextMenu));

        let alert_node = update
            .nodes
            .iter()
            .find(|(id, _)| id.0 == 4)
            .map(|(_, node)| node)
            .expect("alert accesskit node");
        assert_eq!(alert_node.live(), Some(Live::Assertive));

        let status_node = update
            .nodes
            .iter()
            .find(|(id, _)| id.0 == 5)
            .map(|(_, node)| node)
            .expect("status accesskit node");
        assert_eq!(status_node.live(), Some(Live::Polite));

        assert!(bridge.perform_android_action(2, abi::ANDROID_A11Y_ACTION_CLICK, None));
        assert!(bridge.perform_android_action(2, abi::ANDROID_A11Y_ACTION_LONG_CLICK, None));
        assert!(bridge.perform_android_action(3, abi::ANDROID_A11Y_ACTION_SET_TEXT, Some("Bob")));

        let actions = bridge.poll_actions();
        assert_eq!(
            actions,
            vec![
                InputEvent::A11yAction {
                    node_id: 2,
                    action: A11Y_ACTION_CLICK,
                    value: String::new(),
                },
                InputEvent::A11yAction {
                    node_id: 2,
                    action: A11Y_ACTION_SHOW_CONTEXT_MENU,
                    value: String::new(),
                },
                InputEvent::A11yAction {
                    node_id: 3,
                    action: A11Y_ACTION_SET_VALUE,
                    value: String::from("Bob"),
                },
            ]
        );
    }

    #[test]
    fn image_decoder_renders_svg_and_validates_empty_buffers() {
        use cuju_platform::{ImageDecoder, TextureFormat};

        let decoder = AndroidImageDecoder::new();
        assert!(decoder.decode_raster(&[]).is_err());
        assert!(decoder.decode_svg(&[], 16, 16).is_err());

        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><rect width="8" height="8" fill="#ff0000"/></svg>"##;
        let decoded = decoder.decode_svg(svg, 8, 8).expect("decode svg");
        assert_eq!(decoded.width, 8);
        assert_eq!(decoded.height, 8);
        assert_eq!(decoded.format, TextureFormat::Rgba8Premultiplied);
        assert_eq!(decoded.pixels.len(), 8 * 8 * 4);
        assert_eq!(&decoded.pixels[0..4], &[255, 0, 0, 255]);
    }

    #[test]
    fn text_system_rasterizes_outlines_with_skrifa_and_tiny_skia() {
        use cuju_platform::{TextSystem, TextureFormat};

        let candidate_fonts = [
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
            "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
            "/usr/share/fonts/TTF/DejaVuSans.ttf",
        ];
        let Some(font_path) = candidate_fonts
            .iter()
            .map(Path::new)
            .find(|path| path.is_file())
        else {
            return;
        };

        let font_dir = font_path.parent().expect("font parent dir");
        let font_file = font_path
            .file_name()
            .and_then(|name| name.to_str())
            .expect("font file name");
        let xml = format!(
            r#"<familyset><family name="sans-serif"><font weight="400" style="normal">{font_file}</font></family></familyset>"#
        );

        let mut catalog = AndroidFontsCatalog::with_font_dirs([font_dir]);
        catalog.parse_xml_with_exists(&xml, |path| path.is_file());

        let mut text_system = AndroidTextSystem::from_catalog(catalog);
        let font_id = text_system
            .resolve_font("sans-serif", 400, false)
            .expect("resolve font");
        let metrics = text_system
            .font_metrics(font_id, 24.0)
            .expect("font metrics");
        assert!(metrics.ascent > 0.0);
        assert!(metrics.units_per_em > 0);

        let glyphs = text_system
            .shape_text(font_id, 24.0, "Ag")
            .expect("shape text");
        assert_eq!(glyphs.len(), 2);

        let bitmap = text_system
            .rasterize_glyph(font_id, 24.0, glyphs[0].glyph_id)
            .expect("rasterize outline glyph");
        assert_eq!(bitmap.format, TextureFormat::Alpha8);
        assert!(bitmap.width > 0);
        assert!(bitmap.height >= 4);
        assert!(bitmap.top > 0);
        assert_eq!(bitmap.pixels.len(), (bitmap.width * bitmap.height) as usize);
        assert!(bitmap.pixels.iter().any(|&coverage| coverage > 0));

        // Verify upright Y-orientation on 'A': apex at the top has strictly less pixel coverage
        // than the wider lower rows (crossbar and two legs). Upside-down rasterization would
        // invert this relationship.
        let width_usize = bitmap.width as usize;
        let height_usize = bitmap.height as usize;
        let band_rows = (height_usize / 4).max(1);
        let top_band_coverage: u64 = bitmap.pixels[..band_rows * width_usize]
            .iter()
            .map(|&coverage| u64::from(coverage))
            .sum();
        let bottom_band_start = (height_usize - band_rows) * width_usize;
        let bottom_band_coverage: u64 = bitmap.pixels[bottom_band_start..]
            .iter()
            .map(|&coverage| u64::from(coverage))
            .sum();
        assert!(
            top_band_coverage > 0,
            "expected non-zero coverage in top band of 'A'"
        );
        assert!(
            top_band_coverage < bottom_band_coverage,
            "expected upright 'A' to have less coverage in top band ({top_band_coverage}) than bottom band ({bottom_band_coverage})"
        );
    }

    #[test]
    fn surface_handle_android_native_window_matches_cuju_vulkan_contract() {
        use cuju_platform::{PlatformError, SurfaceHandle, SurfaceSize};
        use cuju_vulkan::VulkanRenderer;

        let handle = SurfaceHandle::AndroidNativeWindow {
            native_window: core::ptr::null_mut(),
        };
        let size = SurfaceSize {
            width: 320,
            height: 240,
        };
        #[cfg(not(target_os = "android"))]
        {
            let result = unsafe { VulkanRenderer::new_for_surface_handle(handle, size) };
            assert!(matches!(result, Err(PlatformError::Unsupported(_))));
        }
        #[cfg(target_os = "android")]
        {
            let _ = (handle, size, PlatformError::Unsupported(String::new()));
            let _ = VulkanRenderer::new_for_surface_handle;
        }
    }
}
