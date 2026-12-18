//! Headless platform doubles: input, clock, popups, clipboard, and text system.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use cuju_platform::{
    Clipboard, CursorShape, FrameHit, InputEvent, KeyModifiers, NativeTextField,
    NativeTextFieldState, Platform, PlatformError, PlatformWindow, PointerButton, PopupAdjustments,
    PopupAlignment, PopupRequest, PopupSide, SurfaceSize, SystemAppearance, TextInputRect,
    TextSystem, WindowActionKind, WindowConfig, WindowEvent, WindowMaterial, WindowState,
};

use crate::{
    build_diff_rgba, resolve_popup_placement, HeadlessHarness, HeadlessPlatform, ManualClock,
    MemoryClipboard, MonospaceTextSystem, TestNativeTextField, TESTING_API_VERSION,
};
use crate::tests::support::RecordingWindowEvents;

#[test]
fn headless_harness_and_api_version_preserved() {
    assert_eq!(TESTING_API_VERSION, cuju_platform::PLATFORM_ABI_VERSION);
    let _harness = HeadlessHarness;
    assert_eq!(HeadlessHarness::abi_version(), Ok(1));
}

#[test]
fn headless_platform_input_injection_and_manual_clock_scheduling() {
    let clock = ManualClock::new(1_000);
    let mut platform = HeadlessPlatform::with_clock(clock.clone());
    platform.set_default_scale(1.5);

    let log = Rc::new(RefCell::new(Vec::new()));
    let mut window = platform
        .create_window(
            &WindowConfig {
                title: String::from("TestWin"),
                size: SurfaceSize {
                    width: 600,
                    height: 450,
                },
                ..Default::default()
            },
            Box::new(RecordingWindowEvents::with_hit(
                Rc::clone(&log),
                FrameHit::Caption,
            )),
        )
        .expect("create headless window");
    let window_id = window.id();

    assert_eq!(window.title(), "TestWin");
    assert_eq!(window.scale_factor(), 1.5);
    assert_eq!(window.hit_test_frame(10.0, 10.0), FrameHit::Caption);
    window.set_title("Updated");
    window.set_cursor(CursorShape::Pointer);
    window.set_ime_state(TextInputRect {
        enabled: true,
        x: 12.0,
        y: 34.0,
        width: 2.0,
        height: 16.0,
    });
    window.set_window_material(WindowMaterial::Blur, 16.0);
    assert_eq!(window.title(), "Updated");
    assert_eq!(window.cursor(), CursorShape::Pointer);
    assert!(window.ime_state().enabled);
    assert_eq!(window.window_material(), (WindowMaterial::Blur, 16.0));

    // Immediate frame scheduling
    assert_eq!(platform.pump_frame(), 0);
    window.request_frame();
    assert!(window.frame_requested());
    assert_eq!(platform.pump_frame(), 1);
    assert!(!window.frame_requested());
    assert_eq!(
        log.borrow().last(),
        Some(&(window_id, WindowEvent::Frame { timestamp_milliseconds: 1_000 }))
    );

    // Delayed frame scheduling via request_frame_after
    window.request_frame_after(Duration::from_millis(50));
    assert_eq!(window.scheduled_frame_ms(), Some(1_050));
    // Advancing by 30 ms must NOT trigger the frame yet.
    assert_eq!(platform.advance_and_pump(Duration::from_millis(30)), 0);
    assert_eq!(platform.now_ms(), 1_030);
    // Advancing another 20 ms hits deadline 1050 ms and triggers exactly once.
    assert_eq!(platform.advance_and_pump(Duration::from_millis(20)), 1);
    assert_eq!(platform.now_ms(), 1_050);
    assert_eq!(
        log.borrow().last(),
        Some(&(window_id, WindowEvent::Frame { timestamp_milliseconds: 1_050 }))
    );
    assert_eq!(platform.pump_frame(), 0);

    // Full synthetic event injection coverage
    log.borrow_mut().clear();
    platform
        .inject_click(window_id, 40.0, 50.0, PointerButton::Primary, KeyModifiers::SHIFT)
        .unwrap();
    platform
        .inject_drag(
            window_id,
            (10.0, 10.0),
            (30.0, 20.0),
            2,
            PointerButton::Primary,
            KeyModifiers::empty(),
        )
        .unwrap();
    platform
        .inject_scroll(window_id, 20.0, 20.0, 0.0, -24.0, KeyModifiers::CONTROL)
        .unwrap();
    platform
        .inject_key_down(window_id, 65, KeyModifiers::ALT, false)
        .unwrap();
    platform
        .inject_key_up(window_id, 65, KeyModifiers::ALT)
        .unwrap();
    platform.inject_text_input(window_id, "你好 Cuju").unwrap();
    platform.inject_ime_preedit(window_id, 0, 5, "nihao").unwrap();
    platform.inject_resize(window_id, 800, 600, 2.0).unwrap();
    assert_eq!(
        window.surface_size(),
        SurfaceSize {
            width: 800,
            height: 600
        }
    );
    assert_eq!(window.scale_factor(), 2.0);
    platform.inject_scale_change(window_id, 1.0).unwrap();
    assert_eq!(
        window.surface_size(),
        SurfaceSize {
            width: 400,
            height: 300
        }
    );
    platform.inject_focus(window_id, false).unwrap();
    assert!(!window.is_focused());
    let dark_appearance = SystemAppearance {
        dark: true,
        high_contrast: true,
        reduced_motion: true,
        accent_rgba8: 0xFF00_AAFF,
    };
    platform.inject_appearance_change(dark_appearance);
    assert_eq!(platform.appearance(), dark_appearance);
    platform.inject_close_requested(window_id).unwrap();

    let events = log.borrow();
    assert!(
        events
            .iter()
            .any(|(_, event)| matches!(event, WindowEvent::PointerDown { .. }))
    );
    assert!(
        events
            .iter()
            .any(|(_, event)| matches!(event, WindowEvent::Scroll { dy, .. } if *dy == -24.0))
    );
    assert!(events.iter().any(
        |(_, event)| matches!(event, WindowEvent::TextInput { text } if text == "你好 Cuju")
    ));
    assert!(events.iter().any(
        |(_, event)| matches!(event, WindowEvent::ImePreedit { text, .. } if text == "nihao")
    ));
    assert!(events.iter().any(
        |(_, event)| matches!(event, WindowEvent::Appearance(appearance) if *appearance == dark_appearance)
    ));
    assert!(
        events
            .iter()
            .any(|(_, event)| matches!(event, WindowEvent::CloseRequested))
    );
    drop(events);

    window.perform_window_action(WindowActionKind::Maximize, 0);
    assert_eq!(window.state(), WindowState::Maximized);
    window.close();
    assert!(window.is_closed());
}

#[test]
fn headless_popup_waker_clipboard_text_and_native_field() {
    let mut platform = HeadlessPlatform::new();
    platform.set_work_area([0.0, 0.0, 400.0, 300.0]);

    let window_log = Rc::new(RefCell::new(Vec::new()));
    let mut window = platform
        .create_window(
            &WindowConfig::default(),
            Box::new(RecordingWindowEvents::new(Rc::clone(&window_log))),
        )
        .expect("create owner window");

    // Popup near bottom edge should FLIP from Below to Above.
    let popup_log = Rc::new(RefCell::new(Vec::new()));
    let request = PopupRequest {
        anchor: [320.0, 260.0, 60.0, 24.0],
        size: [120.0, 80.0],
        side: PopupSide::Below,
        alignment: PopupAlignment::Leading,
        gap: 4.0,
        offset: [0.0, 0.0],
        margin: 0.0,
        adjustments: PopupAdjustments::ALL,
        opaque: true,
        light_dismiss: true,
    };
    let mut popup = window
        .create_popup(
            77,
            &request,
            Box::new(RecordingWindowEvents::new(Rc::clone(&popup_log))),
        )
        .expect("create popup");
    assert_eq!(popup.popup_id(), 77);
    assert!(!popup.is_focused());
    let placement = popup.placement();
    assert_eq!(
        placement.side,
        PopupSide::Above,
        "popup near bottom edge should flip above"
    );
    assert!(
        placement.bounds[0] + placement.bounds[2] <= 400.0,
        "popup should slide inside work area"
    );

    // Reposition with larger size emits Resize event.
    let second_request = PopupRequest {
        anchor: [10.0, 10.0, 50.0, 20.0],
        size: [160.0, 100.0],
        side: PopupSide::Below,
        ..request
    };
    popup
        .reposition(&second_request)
        .expect("reposition popup");
    assert_eq!(popup.placement().side, PopupSide::Below);
    assert!(popup_log.borrow().iter().any(|(_, event)| matches!(
        event,
        WindowEvent::Resize {
            width_pixels: 160,
            height_pixels: 100,
            ..
        }
    )));

    // Cross-thread PlatformWaker::post
    let counter = Arc::new(AtomicUsize::new(0));
    let waker = platform.waker();
    let counter_clone = Arc::clone(&counter);
    let handle = std::thread::spawn(move || {
        waker
            .post(Box::new(move || {
                counter_clone.fetch_add(42, Ordering::SeqCst);
            }))
            .expect("waker post from background thread");
    });
    handle.join().expect("join thread");
    assert_eq!(platform.headless_waker().post_count(), 1);
    assert_eq!(platform.pump_frame(), 0);
    assert_eq!(counter.load(Ordering::SeqCst), 42);

    // MemoryClipboard via Platform::clipboard
    {
        let clipboard = platform
            .clipboard()
            .expect("headless platform exposes clipboard");
        assert_eq!(clipboard.get_text().unwrap(), None);
        clipboard.set_text("hello clipboard").unwrap();
        assert_eq!(
            clipboard.get_text().unwrap().as_deref(),
            Some("hello clipboard")
        );
    }
    let mut standalone_clipboard = MemoryClipboard::with_text("seed");
    assert_eq!(standalone_clipboard.text(), Some("seed"));
    standalone_clipboard.clear();
    assert_eq!(standalone_clipboard.get_text().unwrap(), None);

    // MonospaceTextSystem determinism
    let mut text_system = MonospaceTextSystem::new();
    let regular = text_system.resolve_font("sans", 400, false).unwrap();
    let bold = text_system.resolve_font("sans", 700, false).unwrap();
    let wide = text_system.resolve_font("wide", 400, false).unwrap();
    assert_ne!(regular, bold);
    assert_ne!(regular, wide);
    let metrics = text_system.font_metrics(regular, 20.0).unwrap();
    assert_eq!(metrics.ascent, 16.0);
    assert_eq!(metrics.descent, 4.0);
    let shaped = text_system.shape_text(regular, 20.0, "HI ").unwrap();
    assert_eq!(shaped.len(), 3);
    assert_eq!(shaped[0].x_advance, 10.0);
    let glyph_letter_h = text_system
        .rasterize_glyph(regular, 20.0, shaped[0].glyph_id)
        .unwrap();
    assert_eq!(glyph_letter_h.width, 10);
    assert_eq!(glyph_letter_h.height, 16);
    assert!(glyph_letter_h.pixels.contains(&255));
    let glyph_space = text_system
        .rasterize_glyph(regular, 20.0, shaped[2].glyph_id)
        .unwrap();
    assert_eq!(glyph_space.width, 0);
    assert!(glyph_space.pixels.is_empty());

    // TestNativeTextField
    let mut field = TestNativeTextField::new(500);
    assert_eq!(field.field_id(), 500);
    field.update(&NativeTextFieldState {
        field_id: 500,
        bounds: [10.0, 20.0, 200.0, 32.0],
        field_flags: 1,
        selection_start: 0,
        selection_end: 5,
        font_size: 14.0,
        text_color_rgba8: 0xFFFF_FFFF,
        text: String::from("hello"),
    });
    assert_eq!(field.update_count(), 1);
    assert_eq!(field.text(), "hello");
    field.set_selection(5, 5);
    field.set_focused(true);
    let event = field.simulate_type("!");
    assert_eq!(field.text(), "hello!");
    assert!(matches!(
        event,
        InputEvent::NativeTextFieldEvent { field_id: 500, kind: 1, ref text, .. } if text == "hello!"
    ));

    // Closing parent cascades Closed to child popup.
    window.close();
    assert!(
        popup_log
            .borrow()
            .iter()
            .any(|(_, event)| matches!(event, WindowEvent::Closed))
    );
}

#[test]
fn monospace_text_system_positive_top_and_size_bounds() {
    let mut text_system = MonospaceTextSystem::new();
    let font = text_system.resolve_font("mono", 400, false).unwrap();

    let glyph = text_system.rasterize_glyph(font, 20.0, 'A' as u32).unwrap();
    assert_eq!(glyph.width, 10);
    assert_eq!(glyph.height, 16);
    assert_eq!(
        glyph.top, 16,
        "GlyphBitmap::top must be positive pixels above baseline matching cuju-services"
    );

    // Huge / non-finite / non-positive size_px must return InvalidArgument without OOM or overflow
    for bad_size in [0.0, -8.0, f32::NAN, f32::INFINITY, 10_000.0, f32::MAX] {
        assert!(
            matches!(
                text_system.rasterize_glyph(font, bad_size, 'A' as u32),
                Err(PlatformError::InvalidArgument(_))
            ),
            "rasterize_glyph must reject size_px={bad_size}"
        );
        assert!(
            matches!(
                text_system.font_metrics(font, bad_size),
                Err(PlatformError::InvalidArgument(_))
            ),
            "font_metrics must reject size_px={bad_size}"
        );
        assert!(
            matches!(
                text_system.shape_text(font, bad_size, "hi"),
                Err(PlatformError::InvalidArgument(_))
            ),
            "shape_text must reject size_px={bad_size}"
        );
    }
}

#[test]
fn manual_clock_saturating_advance_popup_shrink_and_imaging_diff_guards() {
    // ManualClock saturates near u64::MAX without wrapping
    let clock = ManualClock::new(u64::MAX - 5);
    assert_eq!(clock.advance_ms(20), u64::MAX);
    assert_eq!(clock.now_ms(), u64::MAX);
    assert_eq!(clock.advance_ms(100), u64::MAX);
    assert_eq!(clock.now_ms(), u64::MAX);

    // resolve_popup_placement with SHRINK only (no SLIDE) clamps left/top overflow
    let request = PopupRequest {
        anchor: [120.0, 80.0, 20.0, 20.0],
        size: [100.0, 80.0],
        side: PopupSide::Left,
        alignment: PopupAlignment::Trailing,
        gap: 0.0,
        offset: [0.0, -40.0],
        margin: 0.0,
        adjustments: PopupAdjustments::SHRINK,
        opaque: true,
        light_dismiss: true,
    };
    let placement = resolve_popup_placement(&request, [100.0, 50.0, 400.0, 300.0]);
    // Raw placement: x = 120 - 100 = 20 (< wx=100), y = (80+20-80) - 40 = -20 (< wy=50).
    // SHRINK clamps origin to (100, 50) and shrinks w = 100 - 80 = 20, h = 80 - 70 = 10.
    assert_eq!(placement.bounds, [100.0, 50.0, 20.0, 10.0]);

    // build_diff_rgba returns empty Vec without allocating when buffers are too short
    assert!(build_diff_rgba(&[0u8; 4], &[0u8; 4], 1000, 1000, 0).is_empty());
    assert!(build_diff_rgba(&[], &[], u32::MAX, u32::MAX, 0).is_empty());
}

#[test]
fn headless_text_system_utf8_shaping_patterns_and_counters_parity() {
    let mut text_system = MonospaceTextSystem::new();
    assert_eq!(
        text_system.resolve_font("WiDe", 700, true).unwrap(),
        MonospaceTextSystem::FONT_WIDE
    );
    assert_eq!(
        text_system.resolve_font("mono", 600, true).unwrap(),
        MonospaceTextSystem::FONT_BOLD
    );
    assert_eq!(
        text_system.resolve_font("mono", 400, true).unwrap(),
        MonospaceTextSystem::FONT_ITALIC
    );
    assert_eq!(
        text_system.resolve_font("mono", 400, false).unwrap(),
        MonospaceTextSystem::FONT_REGULAR
    );
    assert_eq!(text_system.resolve_calls(), 4);

    // Invalid size must not increment shape_calls or rasterize_calls
    assert!(
        text_system
            .shape_text(MonospaceTextSystem::FONT_REGULAR, 0.0, "abc")
            .is_err()
    );
    assert_eq!(text_system.shape_calls(), 0);
    assert!(
        text_system
            .rasterize_glyph(MonospaceTextSystem::FONT_REGULAR, -1.0, 'A' as u32)
            .is_err()
    );
    assert_eq!(text_system.rasterize_calls(), 0);

    // Multi-byte UTF-8 shaping (1 + 2 + 3 + 4 bytes -> clusters 0, 1, 3, 6)
    let shaped = text_system
        .shape_text(MonospaceTextSystem::FONT_WIDE, 16.0, "Aé中😀")
        .unwrap();
    assert_eq!(text_system.shape_calls(), 1);
    assert_eq!(shaped.len(), 4);
    assert_eq!(
        (shaped[0].glyph_id, shaped[0].cluster, shaped[0].x_advance),
        ('A' as u32, 0, 16.0)
    );
    assert_eq!(
        (shaped[1].glyph_id, shaped[1].cluster, shaped[1].x_advance),
        ('é' as u32, 1, 16.0)
    );
    assert_eq!(
        (shaped[2].glyph_id, shaped[2].cluster, shaped[2].x_advance),
        ('中' as u32, 3, 16.0)
    );
    assert_eq!(
        (shaped[3].glyph_id, shaped[3].cluster, shaped[3].x_advance),
        ('😀' as u32, 6, 16.0)
    );

    // Empty text shapes cleanly
    assert!(
        text_system
            .shape_text(MonospaceTextSystem::FONT_REGULAR, 16.0, "")
            .unwrap()
            .is_empty()
    );

    // Exact 5x7 glyph rasterization for case-insensitive ASCII + digits + fallback even/odd boxes
    let glyph_a_upper = text_system
        .rasterize_glyph(MonospaceTextSystem::FONT_REGULAR, 10.0, 'A' as u32)
        .unwrap();
    let glyph_a_lower = text_system
        .rasterize_glyph(MonospaceTextSystem::FONT_REGULAR, 10.0, 'a' as u32)
        .unwrap();
    assert_eq!(glyph_a_upper.width, 5);
    assert_eq!(glyph_a_upper.height, 8);
    assert_eq!(glyph_a_upper.pixels, glyph_a_lower.pixels);

    // Distinct patterns for all special glyphs and even/odd fallback codepoints
    let glyph_zero = text_system
        .rasterize_glyph(MonospaceTextSystem::FONT_REGULAR, 10.0, '0' as u32)
        .unwrap();
    let glyph_one = text_system
        .rasterize_glyph(MonospaceTextSystem::FONT_REGULAR, 10.0, '1' as u32)
        .unwrap();
    let glyph_even = text_system
        .rasterize_glyph(MonospaceTextSystem::FONT_REGULAR, 10.0, 'Z' as u32)
        .unwrap(); // 90
    let glyph_odd = text_system
        .rasterize_glyph(MonospaceTextSystem::FONT_REGULAR, 10.0, 'Y' as u32)
        .unwrap(); // 89
    assert_ne!(glyph_zero.pixels, glyph_one.pixels);
    assert_ne!(glyph_even.pixels, glyph_odd.pixels);
    assert_eq!(
        text_system
            .rasterize_glyph(MonospaceTextSystem::FONT_REGULAR, 10.0, 0)
            .unwrap()
            .width,
        0
    );
}

#[test]
fn headless_text_field_utf8_boundaries_selection_and_focus_parity() {
    let mut field = TestNativeTextField::new(99);
    field.set_text("a中😀b"); // byte offsets: a=[0..1], 中=[1..4], 😀=[4..8], b=[8..9]
    assert_eq!(
        crate::clever_ffi::hl_tf_snap_char_boundary(field.text().as_bytes(), 2),
        1
    );
    assert_eq!(
        crate::clever_ffi::hl_tf_snap_char_boundary(field.text().as_bytes(), 3),
        1
    );
    assert_eq!(
        crate::clever_ffi::hl_tf_snap_char_boundary(field.text().as_bytes(), 6),
        4
    );
    assert_eq!(
        crate::clever_ffi::hl_tf_snap_char_boundary(field.text().as_bytes(), 99),
        9
    );

    // simulate_select clamps out-of-bounds while preserving reversed order
    let selection_event = field.simulate_select(50, 2);
    assert_eq!(field.selection(), (9, 2));
    assert!(matches!(
        selection_event,
        InputEvent::NativeTextFieldEvent {
            field_id: 99,
            kind: 2,
            selection_start: 9,
            selection_end: 2,
            ..
        }
    ));

    // Typing over reversed mid-UTF8 selection (9, 2) snaps to (1, 9) and replaces "中😀b" with "!"
    let type_event = field.simulate_type("!");
    assert_eq!(field.text(), "a!");
    assert_eq!(field.selection(), (2, 2));
    assert!(matches!(
        type_event,
        InputEvent::NativeTextFieldEvent {
            field_id: 99,
            kind: 1,
            selection_start: 2,
            selection_end: 2,
            ref text,
        } if text == "a!"
    ));

    // Deleting selection via empty input
    field.set_selection(0, 1);
    let delete_event = field.simulate_type("");
    assert_eq!(field.text(), "!");
    assert_eq!(field.selection(), (0, 0));
    assert!(matches!(
        delete_event,
        InputEvent::NativeTextFieldEvent {
            kind: 1,
            selection_start: 0,
            selection_end: 0,
            ..
        }
    ));

    // Focus / blur event kinds
    assert!(matches!(
        field.simulate_focus(true),
        InputEvent::NativeTextFieldEvent { kind: 3, .. }
    ));
    assert!(field.is_focused());
    assert!(matches!(
        field.simulate_focus(false),
        InputEvent::NativeTextFieldEvent { kind: 4, .. }
    ));
    assert!(!field.is_focused());
}

#[test]
fn headless_popup_placement_sides_alignments_flip_slide_and_shrink_parity() {
    let work = [0.0, 0.0, 200.0, 200.0];

    // Right + Center alignment with gap and offset
    let request_center = PopupRequest {
        anchor: [40.0, 60.0, 20.0, 40.0],
        size: [50.0, 20.0],
        side: PopupSide::Right,
        alignment: PopupAlignment::Center,
        gap: 6.0,
        offset: [2.0, -4.0],
        margin: 0.0,
        adjustments: PopupAdjustments::NONE,
        opaque: true,
        light_dismiss: true,
    };
    let placement_center = resolve_popup_placement(&request_center, work);
    assert_eq!(placement_center.side, PopupSide::Right);
    assert_eq!(placement_center.bounds, [68.0, 66.0, 50.0, 20.0]);

    // Above overflows top slightly (y = -5), Below overflows bottom more (y+h = 220) -> must NOT flip
    let request_no_flip = PopupRequest {
        anchor: [20.0, 95.0, 40.0, 25.0],
        size: [60.0, 100.0],
        side: PopupSide::Above,
        alignment: PopupAlignment::Leading,
        gap: 0.0,
        offset: [0.0, 0.0],
        margin: 0.0,
        adjustments: PopupAdjustments::FLIP,
        opaque: true,
        light_dismiss: true,
    };
    let placement_no_flip = resolve_popup_placement(&request_no_flip, work);
    assert_eq!(placement_no_flip.side, PopupSide::Above);
    assert_eq!(placement_no_flip.bounds, [20.0, -5.0, 60.0, 100.0]);

    // Zero/negative requested size clamps to 1.0x1.0; Right overflows -> flips Left
    let request_flip_horizontal = PopupRequest {
        anchor: [180.0, 50.0, 10.0, 20.0],
        size: [40.0, 0.0],
        side: PopupSide::Right,
        alignment: PopupAlignment::Trailing,
        gap: 5.0,
        offset: [0.0, 0.0],
        margin: 0.0,
        adjustments: PopupAdjustments::FLIP,
        opaque: true,
        light_dismiss: true,
    };
    let placement_flip_horizontal = resolve_popup_placement(&request_flip_horizontal, work);
    assert_eq!(placement_flip_horizontal.side, PopupSide::Left);
    assert_eq!(placement_flip_horizontal.bounds, [135.0, 69.0, 40.0, 1.0]);
}
