//! Keymap, cursor shape, and IME sequence tests.

use cuju_platform::{
    CursorShape, FrameHit, KeyModifiers, PointerButton, TextInputRect, WindowActionKind,
    WindowEvent, WindowState,
};
use xkbcommon::xkb::{self, Keysym, keysyms};

use crate::clever_ffi::{self, CsdDownAction};
use crate::cursor::{cursor_shape_to_theme_names, cursor_shape_to_wp_shape, wp_shape};
use crate::ime::WaylandTextInput;
use crate::keyboard::{XkbKeyboard, evdev_to_fallback_keycode, keysym_to_keycode, vk};
use crate::sys::op;

#[test]
fn xkbcommon_keymap_translation_and_modifiers() {
    let mut keyboard = XkbKeyboard::new();
    assert!(
        keyboard.load_from_names("us"),
        "xkbcommon must compile standard US keymap"
    );

    // Evdev 30 = KEY_A (`a` unshifted, `A` shifted)
    let plain_a = keyboard.translate(30, true);
    assert_eq!(plain_a.key_code, u32::from(b'A'));
    assert_eq!(plain_a.modifiers, KeyModifiers::empty());
    assert_eq!(plain_a.text.as_deref(), Some("a"));
    assert!(keyboard.key_repeats(30));

    // Activate Shift modifier (bit 0 in standard US keymap)
    keyboard.update_mask(1 << 0, 0, 0, 0);
    assert!(keyboard.modifiers().contains(KeyModifiers::SHIFT));
    let shifted_a = keyboard.translate(30, true);
    assert_eq!(shifted_a.key_code, u32::from(b'A'));
    assert_eq!(shifted_a.text.as_deref(), Some("A"));

    // Activate Control modifier (bit 2 in standard US keymap): Ctrl+A suppresses printable text
    keyboard.update_mask(1 << 2, 0, 0, 0);
    assert!(keyboard.modifiers().contains(KeyModifiers::CONTROL));
    let control_a = keyboard.translate(30, true);
    assert_eq!(control_a.key_code, u32::from(b'A'));
    assert_eq!(control_a.text, None);

    // Clear modifiers and verify special keysym mapping
    keyboard.update_mask(0, 0, 0, 0);
    assert_eq!(keyboard.modifiers(), KeyModifiers::empty());
    let enter = keyboard.translate(28, true); // KEY_ENTER
    assert_eq!(enter.key_code, vk::ENTER);
    assert_eq!(enter.text, None);

    let escape = keyboard.translate(1, true); // KEY_ESC
    assert_eq!(escape.key_code, vk::ESCAPE);

    assert_eq!(keysym_to_keycode(xkbcommon::xkb::keysyms::KEY_BackSpace), vk::BACKSPACE);
    assert_eq!(keysym_to_keycode(xkbcommon::xkb::keysyms::KEY_Tab), vk::TAB);
    assert_eq!(keysym_to_keycode(xkbcommon::xkb::keysyms::KEY_Left), vk::ARROW_LEFT);
    assert_eq!(keysym_to_keycode(xkbcommon::xkb::keysyms::KEY_F12), vk::F1 + 11);
}

#[test]
fn cursor_shape_mapping_covers_all_variants() {
    let all = [
        CursorShape::Default,
        CursorShape::Pointer,
        CursorShape::Text,
        CursorShape::Crosshair,
        CursorShape::Move,
        CursorShape::Grab,
        CursorShape::Grabbing,
        CursorShape::Wait,
        CursorShape::Progress,
        CursorShape::NotAllowed,
        CursorShape::ResizeN,
        CursorShape::ResizeS,
        CursorShape::ResizeE,
        CursorShape::ResizeW,
        CursorShape::ResizeNe,
        CursorShape::ResizeNw,
        CursorShape::ResizeSe,
        CursorShape::ResizeSw,
        CursorShape::ResizeEw,
        CursorShape::ResizeNs,
        CursorShape::ResizeNesw,
        CursorShape::ResizeNwse,
    ];
    for shape in all {
        let protocol_shape =
            cursor_shape_to_wp_shape(shape).expect("visible cursor must map to wp shape");
        assert!(protocol_shape >= wp_shape::DEFAULT);
        let (css, x11) =
            cursor_shape_to_theme_names(shape).expect("visible cursor must have theme names");
        assert!(!css.is_empty());
        assert!(!x11.is_empty());
    }
    assert_eq!(cursor_shape_to_wp_shape(CursorShape::Hidden), None);
    assert_eq!(cursor_shape_to_theme_names(CursorShape::Hidden), None);
}

#[test]
fn ime_preedit_and_commit_sequence() {
    let mut text_input = WaylandTextInput::new(std::ptr::null_mut());
    let active_rect = cuju_platform::TextInputRect {
        enabled: true,
        x: 10.0,
        y: 20.0,
        width: 2.0,
        height: 16.0,
    };
    unsafe {
        text_input.on_enter(7, 7, active_rect, [0.0, 0.0]);
        text_input.on_preedit_string(c"ni".as_ptr(), 0, 2);
    }
    assert_eq!(text_input.commits(), 1);
    let first_events = text_input.on_done(text_input.commits(), true);
    assert_eq!(
        first_events,
        vec![(
            7,
            WindowEvent::ImePreedit {
                cursor_start: 0,
                cursor_end: 2,
                text: String::from("ni"),
            }
        )]
    );

    unsafe {
        text_input.on_commit_string(c"你".as_ptr());
    }
    let second_events = text_input.on_done(text_input.commits(), true);
    assert_eq!(
        second_events,
        vec![
            (
                7,
                WindowEvent::ImePreedit {
                    cursor_start: 0,
                    cursor_end: 0,
                    text: String::new(),
                }
            ),
            (
                7,
                WindowEvent::TextInput {
                    text: String::from("你"),
                }
            ),
        ]
    );

    // Surrounding text deletion clears active preedit and emits exact UTF-8 byte lengths
    // via `WindowEvent::ImeDeleteSurrounding` (converting to `InputEvent::ImeDeleteSurrounding`).
    unsafe {
        text_input.on_preedit_string(c"abc".as_ptr(), 9, 1);
    }
    let third_events = text_input.on_done(text_input.commits(), true);
    assert_eq!(
        third_events,
        vec![(
            7,
            WindowEvent::ImePreedit {
                cursor_start: 1,
                cursor_end: 3,
                text: String::from("abc"),
            }
        )]
    );

    text_input.on_delete_surrounding_text(100, 70);
    unsafe {
        text_input.on_commit_string(c"好".as_ptr());
    }
    let fourth_events = text_input.on_done(text_input.commits(), true);
    assert_eq!(
        fourth_events,
        vec![
            (
                7,
                WindowEvent::ImePreedit {
                    cursor_start: 0,
                    cursor_end: 0,
                    text: String::new(),
                }
            ),
            (
                7,
                WindowEvent::ImeDeleteSurrounding {
                    before_bytes: 100,
                    after_bytes: 70,
                }
            ),
            (
                7,
                WindowEvent::TextInput {
                    text: String::from("好"),
                }
            ),
        ]
    );
    assert_eq!(
        fourth_events[1].1.to_input_event(),
        Some(cuju_platform::InputEvent::ImeDeleteSurrounding {
            before_bytes: 100,
            after_bytes: 70,
        })
    );

    // Advancing commit epoch (`update`) causes stale `done(old_serial)` to ignore stale
    // `commit_string` and `delete_surrounding_text` while still updating current preedit!
    let stale_serial = text_input.commits();
    unsafe {
        text_input.update(7, active_rect, [0.0, 0.0]);
    }
    assert_eq!(text_input.commits(), stale_serial + 1);

    text_input.on_delete_surrounding_text(6, 3);
    unsafe {
        text_input.on_commit_string(c"stale".as_ptr());
        text_input.on_preedit_string(c"fresh".as_ptr(), 0, 5);
    }
    let stale_done_events = text_input.on_done(stale_serial, true);
    assert_eq!(
        stale_done_events,
        vec![(
            7,
            WindowEvent::ImePreedit {
                cursor_start: 0,
                cursor_end: 5,
                text: String::from("fresh"),
            }
        )]
    );

    // Once compositor catches up to `text_input.commits()`, surrounding delete + commit succeed.
    text_input.on_delete_surrounding_text(3, 0);
    unsafe {
        text_input.on_commit_string(c"ok".as_ptr());
    }
    let synced_events = text_input.on_done(text_input.commits(), true);
    assert_eq!(
        synced_events,
        vec![
            (
                7,
                WindowEvent::ImePreedit {
                    cursor_start: 0,
                    cursor_end: 0,
                    text: String::new(),
                }
            ),
            (
                7,
                WindowEvent::ImeDeleteSurrounding {
                    before_bytes: 3,
                    after_bytes: 0,
                }
            ),
            (
                7,
                WindowEvent::TextInput {
                    text: String::from("ok"),
                }
            ),
        ]
    );
}

#[test]
fn clever_keysym_to_keycode_matches_xkb_reference_exhaustively() {
    fn reference_keysym_to_keycode(keysym: u32) -> u32 {
        if (keysyms::KEY_F1..=keysyms::KEY_F24).contains(&keysym) {
            return vk::F1 + (keysym - keysyms::KEY_F1);
        }
        match keysym {
            keysyms::KEY_BackSpace => vk::BACKSPACE,
            keysyms::KEY_Tab | keysyms::KEY_ISO_Left_Tab => vk::TAB,
            keysyms::KEY_Return | keysyms::KEY_KP_Enter => vk::ENTER,
            keysyms::KEY_Shift_L | keysyms::KEY_Shift_R => vk::SHIFT,
            keysyms::KEY_Control_L | keysyms::KEY_Control_R => vk::CONTROL,
            keysyms::KEY_Alt_L | keysyms::KEY_Alt_R | keysyms::KEY_ISO_Level3_Shift => vk::ALT,
            keysyms::KEY_Pause => vk::PAUSE,
            keysyms::KEY_Caps_Lock => vk::CAPS_LOCK,
            keysyms::KEY_Escape => vk::ESCAPE,
            keysyms::KEY_space | keysyms::KEY_KP_Space => vk::SPACE,
            keysyms::KEY_Page_Up | keysyms::KEY_KP_Page_Up => vk::PAGE_UP,
            keysyms::KEY_Page_Down | keysyms::KEY_KP_Page_Down => vk::PAGE_DOWN,
            keysyms::KEY_End | keysyms::KEY_KP_End => vk::END,
            keysyms::KEY_Home | keysyms::KEY_KP_Home => vk::HOME,
            keysyms::KEY_Left | keysyms::KEY_KP_Left => vk::ARROW_LEFT,
            keysyms::KEY_Up | keysyms::KEY_KP_Up => vk::ARROW_UP,
            keysyms::KEY_Right | keysyms::KEY_KP_Right => vk::ARROW_RIGHT,
            keysyms::KEY_Down | keysyms::KEY_KP_Down => vk::ARROW_DOWN,
            keysyms::KEY_Print => vk::PRINT_SCREEN,
            keysyms::KEY_Insert | keysyms::KEY_KP_Insert => vk::INSERT,
            keysyms::KEY_Delete | keysyms::KEY_KP_Delete => vk::DELETE,
            keysyms::KEY_Super_L
            | keysyms::KEY_Super_R
            | keysyms::KEY_Meta_L
            | keysyms::KEY_Meta_R => vk::META,
            keysyms::KEY_Menu => vk::CONTEXT_MENU,
            keysyms::KEY_Num_Lock => vk::NUM_LOCK,
            keysyms::KEY_Scroll_Lock => vk::SCROLL_LOCK,
            0x0061..=0x007A => keysym - 32,
            0x0041..=0x005A | 0x0030..=0x0039 => keysym,
            _ => {
                let utf32 = xkb::keysym_to_utf32(Keysym::new(keysym));
                if (0x20..0x7F).contains(&utf32) {
                    if (b'a' as u32..=b'z' as u32).contains(&utf32) {
                        utf32 - 32
                    } else {
                        utf32
                    }
                } else {
                    keysym
                }
            }
        }
    }

    for keysym in (0x0000..=0xFFFF)
        .chain(0x0100_0000..=0x0100_0200)
        .chain(0x1008_0000..=0x1008_FFFF)
    {
        assert_eq!(
            keysym_to_keycode(keysym),
            reference_keysym_to_keycode(keysym),
            "mismatch at keysym 0x{keysym:08x}"
        );
    }

    assert_eq!(evdev_to_fallback_keycode(1), vk::ESCAPE);
    assert_eq!(evdev_to_fallback_keycode(28), vk::ENTER);
    assert_eq!(evdev_to_fallback_keycode(96), vk::ENTER);
    assert_eq!(evdev_to_fallback_keycode(125), vk::META);
    assert_eq!(evdev_to_fallback_keycode(30), 30);
}

#[test]
fn clever_csd_and_ime_helpers_match_expected_decisions() {
    assert_eq!(
        clever_ffi::frame_hit_to_cursor_shape(FrameHit::ResizeSe),
        Some(CursorShape::ResizeSe)
    );
    assert_eq!(
        clever_ffi::frame_hit_to_cursor_shape(FrameHit::Caption),
        None
    );
    assert_eq!(
        clever_ffi::frame_hit_to_resize_edge(FrameHit::ResizeNw),
        Some(op::XDG_TOPLEVEL_RESIZE_EDGE_TOP_LEFT as u8)
    );
    assert_eq!(
        clever_ffi::validate_resize_edge(op::XDG_TOPLEVEL_RESIZE_EDGE_BOTTOM_RIGHT as u8),
        Some(op::XDG_TOPLEVEL_RESIZE_EDGE_BOTTOM_RIGHT)
    );
    assert_eq!(clever_ffi::validate_resize_edge(3), None);

    assert_eq!(
        clever_ffi::csd_route_pointer_move(FrameHit::ResizeE, None),
        Some(Some(CursorShape::ResizeE))
    );
    assert_eq!(
        clever_ffi::csd_route_pointer_move(FrameHit::ResizeE, Some(CursorShape::ResizeE)),
        None
    );
    assert_eq!(
        clever_ffi::csd_route_pointer_move(FrameHit::Client, Some(CursorShape::ResizeE)),
        Some(None)
    );

    let double_click = clever_ffi::csd_route_pointer_down(
        FrameHit::Caption,
        PointerButton::Primary,
        2,
        WindowState::Maximized,
        FrameHit::Client,
    );
    assert!(double_click.consumed);
    assert_eq!(
        double_click.action,
        CsdDownAction::ToggleState(WindowState::Normal)
    );

    let resize = clever_ffi::csd_route_pointer_down(
        FrameHit::ResizeS,
        PointerButton::Primary,
        1,
        WindowState::Normal,
        FrameHit::Client,
    );
    assert!(resize.consumed);
    assert_eq!(
        resize.action,
        CsdDownAction::BeginResize(op::XDG_TOPLEVEL_RESIZE_EDGE_BOTTOM as u8)
    );

    let pointer_up = clever_ffi::csd_route_pointer_up(
        FrameHit::Maximize,
        PointerButton::Primary,
        WindowState::Maximized,
        FrameHit::Maximize,
    );
    assert_eq!(pointer_up.pressed, FrameHit::Client);
    assert_eq!(pointer_up.post_action, Some(WindowActionKind::Restore));

    let rectangle = clever_ffi::ime_cursor_rect(
        TextInputRect {
            enabled: true,
            x: 100.7,
            y: 50.2,
            width: 0.0,
            height: 16.1,
        },
        [20.5, 10.5],
    );
    assert_eq!(rectangle, (80, 39, 1, 17));
}
