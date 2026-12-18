//! Window, popup, and frame-callback tests against a running compositor.

use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use std::{env, thread};

use cuju_platform::{
    Platform, PlatformCaps, PlatformWindow, PopupAdjustments, PopupAlignment, PopupRequest,
    PopupSide, SurfaceHandle, SurfaceSize, WindowActionKind, WindowConfig, WindowEvent,
    WindowEvents,
};

use crate::*;

struct RecordingEvents {
    events: Arc<Mutex<Vec<(u64, WindowEvent)>>>,
    frame_count: Arc<AtomicUsize>,
}

impl WindowEvents for RecordingEvents {
    fn on_event(&mut self, window_id: u64, event: WindowEvent) {
        if matches!(event, WindowEvent::Frame { .. }) {
            self.frame_count.fetch_add(1, Ordering::SeqCst);
        }
        self.events
            .lock()
            .expect("events mutex")
            .push((window_id, event));
    }
}

/// Whether `test` has a compositor to run against.
///
/// Without `WAYLAND_DISPLAY` the test is skipped with a notice, or fails when `CUJU_REQUIRE_WAYLAND`
/// is set to anything but `0`. The notice bypasses `eprintln!`, whose output libtest hides for
/// passing tests.
fn has_wayland_session(test: &str) -> bool {
    if env::var_os("WAYLAND_DISPLAY").is_some() {
        return true;
    }
    let required =
        env::var_os("CUJU_REQUIRE_WAYLAND").is_some_and(|value| !value.is_empty() && value != "0");
    assert!(
        !required,
        "{test} needs a Wayland session: CUJU_REQUIRE_WAYLAND is set but WAYLAND_DISPLAY is not"
    );
    let _ = writeln!(
        io::stderr(),
        "SKIPPED {test}: WAYLAND_DISPLAY is unset (CUJU_REQUIRE_WAYLAND=1 makes this a failure)"
    );
    false
}

#[test]
fn live_wayland_display_probe_and_waker_and_window_frame_timer() {
    if !has_wayland_session("live_wayland_display_probe_and_waker_and_window_frame_timer") {
        return;
    }

    let mut platform =
        WaylandPlatform::connect().expect("WaylandPlatform::connect must succeed on live compositor");
    let globals = platform.discovered_globals();
    assert!(globals.has_compositor, "wl_compositor must be discovered");
    assert!(
        globals.compositor_version >= 4,
        "wl_compositor version must be >= 4, got {}",
        globals.compositor_version
    );
    assert!(globals.has_shm, "wl_shm must be discovered");
    assert!(globals.has_xdg_wm_base, "xdg_wm_base must be discovered");
    assert!(globals.has_seat, "wl_seat must be discovered");

    let capabilities = platform.capabilities();
    assert!(capabilities.contains(PlatformCaps::WAYLAND_SURFACE));

    // Verify cross-thread PlatformWaker wakes poll_once cleanly.
    assert_waker_wakes_poll_once(&mut platform);

    // Verify creating a real WaylandWindow, SurfaceHandle::Wayland, and timerfd delayed frame.
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let frame_count = Arc::new(AtomicUsize::new(0));
    let config = WindowConfig {
        title: String::from("Cuju Wayland Probe"),
        app_id: String::from("org.cuju.Probe"),
        size: SurfaceSize {
            width: 320,
            height: 240,
        },
        ..WindowConfig::default()
    };
    let mut window = platform
        .create_window(
            &config,
            Box::new(RecordingEvents {
                events: Arc::clone(&recorded),
                frame_count: Arc::clone(&frame_count),
            }),
        )
        .expect("create_window must complete initial configure handshake");

    assert_window_surface_and_delayed_frame(&mut platform, &mut window, &frame_count);

    // Verify popup creation, SurfaceHandle::Wayland, reposition, and clean teardown on live compositor.
    assert_popup_lifecycle(&mut window);

    // Verify clipboard handle availability and owned text roundtrip when data_device_manager exists.
    if globals.has_data_device_manager {
        let clipboard = platform
            .clipboard()
            .expect("clipboard must be available when wl_data_device_manager is bound");
        clipboard
            .set_text("hello cuju wayland")
            .expect("clipboard.set_text must succeed");
        assert_eq!(
            clipboard
                .get_text()
                .expect("clipboard.get_text must succeed"),
            Some(String::from("hello cuju wayland"))
        );
    }

    window.close();
    drop(window);
    platform.quit();
    drop(platform);
}

fn assert_waker_wakes_poll_once(platform: &mut WaylandPlatform) {
    let waker = platform.waker();
    let woke = Arc::new(AtomicBool::new(false));
    let woke_background = Arc::clone(&woke);
    let background_thread = thread::spawn(move || {
        thread::sleep(Duration::from_millis(15));
        waker
            .post(Box::new(move || {
                woke_background.store(true, Ordering::SeqCst);
            }))
            .expect("waker.post must succeed");
    });

    let deadline = Instant::now() + Duration::from_secs(2);
    while !woke.load(Ordering::SeqCst) && Instant::now() < deadline {
        let should_continue = platform
            .poll_once(200)
            .expect("poll_once must succeed on live Wayland display");
        assert!(should_continue);
    }
    assert!(woke.load(Ordering::SeqCst), "waker must wake poll_once");
    background_thread.join().expect("waker thread must join");
}

fn assert_window_surface_and_delayed_frame(
    platform: &mut WaylandPlatform,
    window: &mut WaylandWindow,
    frame_count: &AtomicUsize,
) {
    match window.surface_handle() {
        SurfaceHandle::Wayland { display, surface } => {
            assert!(!display.is_null(), "wl_display* must be non-null");
            assert!(!surface.is_null(), "wl_surface* must be non-null");
        }
        other => panic!("expected SurfaceHandle::Wayland, got {other:?}"),
    }
    let surface_size = window.surface_size();
    assert!(surface_size.width > 0 && surface_size.height > 0);
    assert!(window.scale_factor() > 0.0);

    let start_time = Instant::now();
    window.request_frame_after(Duration::from_millis(25));
    let frame_deadline = Instant::now() + Duration::from_secs(2);
    while frame_count.load(Ordering::SeqCst) == 0 && Instant::now() < frame_deadline {
        let _ = platform.poll_once(100).expect("poll_once for frame timer");
    }
    let elapsed = start_time.elapsed();
    assert!(
        frame_count.load(Ordering::SeqCst) >= 1,
        "request_frame_after must deliver WindowEvent::Frame"
    );
    assert!(
        elapsed >= Duration::from_millis(20),
        "delayed frame fired too early: {elapsed:?}"
    );
}

fn assert_popup_lifecycle(window: &mut WaylandWindow) {
    let popup_events = Arc::new(Mutex::new(Vec::new()));
    let popup_frames = Arc::new(AtomicUsize::new(0));
    let popup_request = PopupRequest {
        anchor: [16.0, 24.0, 80.0, 24.0],
        size: [140.0, 100.0],
        side: PopupSide::Below,
        alignment: PopupAlignment::Leading,
        gap: 4.0,
        margin: 6.0,
        adjustments: PopupAdjustments::ALL,
        opaque: false,
        light_dismiss: false,
        ..PopupRequest::default()
    };
    let mut popup = window
        .create_popup(
            42,
            &popup_request,
            Box::new(RecordingEvents {
                events: popup_events,
                frame_count: popup_frames,
            }),
        )
        .expect("create_popup must succeed on live Wayland compositor");
    assert_eq!(popup.popup_id(), 42);
    assert!(!popup.is_focused());
    match popup.surface_handle() {
        SurfaceHandle::Wayland { display, surface } => {
            assert!(!display.is_null());
            assert!(!surface.is_null());
        }
        other => panic!("expected SurfaceHandle::Wayland for popup, got {other:?}"),
    }
    let moved_request = PopupRequest {
        anchor: [32.0, 48.0, 80.0, 24.0],
        ..popup_request
    };
    popup
        .reposition(&moved_request)
        .expect("popup.reposition must succeed");
    popup.close();
    drop(popup);
}

#[test]
fn parent_window_events_owning_popup_closes_without_reentrant_borrow_panic() {
    if !has_wayland_session("parent_window_events_owning_popup_closes_without_reentrant_borrow_panic") {
        return;
    }

    use std::cell::RefCell;
    use std::rc::Rc;

    struct DropTrackedEvents {
        dropped: Arc<AtomicBool>,
    }

    impl WindowEvents for DropTrackedEvents {
        fn on_event(&mut self, _window_id: u64, _event: WindowEvent) {}
    }

    impl Drop for DropTrackedEvents {
        fn drop(&mut self) {
            self.dropped.store(true, Ordering::SeqCst);
        }
    }

    struct ParentEventsOwningPopup {
        owned_popup: Rc<RefCell<Option<Box<dyn cuju_platform::PlatformPopup>>>>,
        parent_dropped: Arc<AtomicBool>,
    }

    impl WindowEvents for ParentEventsOwningPopup {
        fn on_event(&mut self, _window_id: u64, _event: WindowEvent) {}
    }

    impl Drop for ParentEventsOwningPopup {
        fn drop(&mut self) {
            // Explicitly drop the owned `PlatformPopup` handle during parent `WindowEvents` drop.
            drop(self.owned_popup.borrow_mut().take());
            self.parent_dropped.store(true, Ordering::SeqCst);
        }
    }

    let mut platform =
        WaylandPlatform::connect().expect("WaylandPlatform::connect must succeed");

    for use_explicit_close in [true, false] {
        let popup_slot: Rc<RefCell<Option<Box<dyn cuju_platform::PlatformPopup>>>> =
            Rc::new(RefCell::new(None));
        let parent_dropped = Arc::new(AtomicBool::new(false));
        let popup_dropped = Arc::new(AtomicBool::new(false));

        let config = WindowConfig {
            title: String::from("Cuju Popup Owner Teardown"),
            app_id: String::from("org.cuju.TeardownTest"),
            size: SurfaceSize {
                width: 300,
                height: 200,
            },
            ..WindowConfig::default()
        };
        let mut window = platform
            .create_window(
                &config,
                Box::new(ParentEventsOwningPopup {
                    owned_popup: Rc::clone(&popup_slot),
                    parent_dropped: Arc::clone(&parent_dropped),
                }),
            )
            .expect("create_window must succeed");

        let popup_request = PopupRequest {
            anchor: [10.0, 10.0, 40.0, 20.0],
            size: [120.0, 80.0],
            side: PopupSide::Below,
            alignment: PopupAlignment::Leading,
            ..PopupRequest::default()
        };
        let popup = window
            .create_popup(
                99,
                &popup_request,
                Box::new(DropTrackedEvents {
                    dropped: Arc::clone(&popup_dropped),
                }),
            )
            .expect("create_popup must succeed");
        *popup_slot.borrow_mut() = Some(popup);
        // Release our test's Rc clone so `ParentEventsOwningPopup` exclusively owns the popup.
        drop(popup_slot);

        if use_explicit_close {
            window.close();
        }
        drop(window);

        assert!(
            parent_dropped.load(Ordering::SeqCst),
            "parent WindowEvents must be dropped cleanly"
        );
        assert!(
            popup_dropped.load(Ordering::SeqCst),
            "child popup WindowEvents must be dropped cleanly"
        );
    }

    platform.quit();
    drop(platform);
}

#[test]
fn request_frame_twice_without_buffer_commit_does_not_deadlock() {
    if !has_wayland_session("request_frame_twice_without_buffer_commit_does_not_deadlock") {
        return;
    }

    let mut platform =
        WaylandPlatform::connect().expect("WaylandPlatform::connect must succeed");
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let frame_count = Arc::new(AtomicUsize::new(0));
    let config = WindowConfig {
        title: String::from("Cuju Frame Pacing Test"),
        app_id: String::from("org.cuju.FrameTest"),
        size: SurfaceSize {
            width: 320,
            height: 240,
        },
        ..WindowConfig::default()
    };
    let mut window = platform
        .create_window(
            &config,
            Box::new(RecordingEvents {
                events: Arc::clone(&recorded),
                frame_count: Arc::clone(&frame_count),
            }),
        )
        .expect("create_window must succeed");

    // First request_frame: handler does NO Vulkan present and NO buffer commit.
    window.request_frame();
    let deadline1 = Instant::now() + Duration::from_secs(1);
    while frame_count.load(Ordering::SeqCst) < 1 && Instant::now() < deadline1 {
        let _ = platform.poll_once(50).expect("poll_once for first frame");
    }
    assert_eq!(
        frame_count.load(Ordering::SeqCst),
        1,
        "first request_frame must deliver WindowEvent::Frame"
    );

    // Second request_frame right after a skipped present must NOT deadlock.
    window.request_frame();
    let deadline2 = Instant::now() + Duration::from_secs(1);
    while frame_count.load(Ordering::SeqCst) < 2 && Instant::now() < deadline2 {
        let _ = platform.poll_once(50).expect("poll_once for second frame");
    }
    assert_eq!(
        frame_count.load(Ordering::SeqCst),
        2,
        "second request_frame after unmapped/no-op frame must also deliver WindowEvent::Frame promptly"
    );

    window.close();
    drop(window);
    platform.quit();
    drop(platform);
}

#[test]
fn popup_reposition_with_new_size_emits_resize_event() {
    if !has_wayland_session("popup_reposition_with_new_size_emits_resize_event") {
        return;
    }

    let mut platform =
        WaylandPlatform::connect().expect("WaylandPlatform::connect must succeed");
    let window_events = Arc::new(Mutex::new(Vec::new()));
    let window_frames = Arc::new(AtomicUsize::new(0));
    let config = WindowConfig {
        title: String::from("Cuju Popup Reposition Resize"),
        app_id: String::from("org.cuju.PopupResizeTest"),
        size: SurfaceSize {
            width: 400,
            height: 300,
        },
        ..WindowConfig::default()
    };
    let mut window = platform
        .create_window(
            &config,
            Box::new(RecordingEvents {
                events: Arc::clone(&window_events),
                frame_count: Arc::clone(&window_frames),
            }),
        )
        .expect("create_window must succeed");

    let popup_events = Arc::new(Mutex::new(Vec::new()));
    let popup_frames = Arc::new(AtomicUsize::new(0));
    let initial_request = PopupRequest {
        anchor: [20.0, 24.0, 80.0, 24.0],
        size: [140.0, 100.0],
        side: PopupSide::Below,
        alignment: PopupAlignment::Leading,
        gap: 4.0,
        margin: 6.0,
        adjustments: PopupAdjustments::ALL,
        opaque: false,
        light_dismiss: false,
        ..PopupRequest::default()
    };
    let mut popup = window
        .create_popup(
            77,
            &initial_request,
            Box::new(RecordingEvents {
                events: Arc::clone(&popup_events),
                frame_count: Arc::clone(&popup_frames),
            }),
        )
        .expect("create_popup must succeed");

    // Wait for initial popup configure -> initial WindowEvent::Resize.
    let initial_deadline = Instant::now() + Duration::from_secs(2);
    let mut initial_resize = None;
    while initial_resize.is_none() && Instant::now() < initial_deadline {
        let _ = platform.poll_once(50).expect("poll_once for initial popup configure");
        initial_resize = popup_events.lock().expect("popup_events").iter().find_map(
            |(_, event)| match *event {
                WindowEvent::Resize {
                    width_pixels,
                    height_pixels,
                    scale,
                } => Some((width_pixels, height_pixels, scale)),
                _ => None,
            },
        );
    }
    let initial_resize = initial_resize.expect("popup must emit initial WindowEvent::Resize");
    popup_events.lock().expect("popup_events").clear();

    // Reposition popup with a larger content size and updated margin.
    let resized_request = PopupRequest {
        anchor: [24.0, 32.0, 80.0, 24.0],
        size: [220.0, 160.0],
        margin: 8.0,
        ..initial_request
    };
    popup
        .reposition(&resized_request)
        .expect("popup.reposition with new size must succeed");

    let reposition_deadline = Instant::now() + Duration::from_secs(2);
    let mut reposition_resize = None;
    while reposition_resize.is_none() && Instant::now() < reposition_deadline {
        let _ = platform.poll_once(50).expect("poll_once for popup reposition configure");
        reposition_resize = popup_events.lock().expect("popup_events").iter().find_map(
            |(_, event)| match *event {
                WindowEvent::Resize {
                    width_pixels,
                    height_pixels,
                    scale,
                } => Some((width_pixels, height_pixels, scale)),
                _ => None,
            },
        );
    }
    let (new_width, new_height, _scale) = reposition_resize
        .expect("popup.reposition with a new size must emit WindowEvent::Resize");
    let surface_size = popup.surface_size();
    assert_eq!(new_width, surface_size.width);
    assert_eq!(new_height, surface_size.height);
    assert_ne!(
        (new_width, new_height),
        (initial_resize.0, initial_resize.1),
        "repositioned popup Resize must reflect updated dimensions"
    );
    assert!(
        new_width > initial_resize.0 && new_height > initial_resize.1,
        "expected resized popup ({new_width}x{new_height}) to be larger than initial ({}x{})",
        initial_resize.0,
        initial_resize.1
    );

    popup.close();
    drop(popup);
    window.close();
    drop(window);
    platform.quit();
    drop(platform);
}

#[test]
fn handing_the_pointer_to_the_compositor_cancels_the_press() {
    if !has_wayland_session("handing_the_pointer_to_the_compositor_cancels_the_press") {
        return;
    }

    let mut platform = WaylandPlatform::connect().expect("WaylandPlatform::connect must succeed");
    let events = Arc::new(Mutex::new(Vec::new()));
    let mut window = platform
        .create_window(
            &WindowConfig {
                app_id: String::from("org.cuju.PointerTest"),
                ..WindowConfig::default()
            },
            Box::new(RecordingEvents {
                events: Arc::clone(&events),
                frame_count: Arc::new(AtomicUsize::new(0)),
            }),
        )
        .expect("create_window must succeed");

    let mut cancels_after = |window: &mut WaylandWindow, action, edge| {
        events.lock().expect("events").clear();
        window.perform_window_action(action, edge);
        let _ = platform.poll_once(0).expect("poll_once after the action");
        let events = events.lock().expect("events");
        events
            .iter()
            .filter(|(_, event)| *event == WindowEvent::PointerCancel)
            .count()
    };
    let (drag, resize) = (WindowActionKind::BeginDrag, WindowActionKind::BeginResize);
    assert_eq!(cancels_after(&mut window, drag, 0), 0, "nothing is pressed yet");
    window.pretend_input();
    assert_eq!(cancels_after(&mut window, drag, 0), 1);
    assert_eq!(cancels_after(&mut window, resize, 1), 1);
    assert_eq!(cancels_after(&mut window, resize, 0xff), 0, "not an edge");
}
