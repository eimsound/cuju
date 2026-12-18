//! Re-entrant frame requests, events, and post-close dispatch guards.

use std::cell::RefCell;
use std::rc::Rc;

use cuju_platform::{
    Platform, PlatformWindow, PopupAdjustments, PopupAlignment, PopupRequest, PopupSide,
    SystemAppearance, WindowConfig, WindowEvent, WindowEvents, WindowState,
};

use crate::{HeadlessPlatform, HeadlessWindow};
use crate::tests::support::RecordingWindowEvents;

#[test]
fn headless_reentrant_frame_request_and_run_loop() {
    struct ReentrantHandler {
        window: Rc<RefCell<Option<crate::HeadlessWindow>>>,
        frames: Rc<RefCell<u32>>,
    }

    impl WindowEvents for ReentrantHandler {
        fn on_event(&mut self, _window_id: u64, event: WindowEvent) {
            if matches!(event, WindowEvent::Frame { .. }) {
                let mut count = self.frames.borrow_mut();
                *count += 1;
                if *count < 3
                    && let Some(ref mut window) = *self.window.borrow_mut()
                {
                    // Reentrantly call into HeadlessWindow during on_event!
                    window.set_title(&format!("Frame {}", *count));
                    window.request_frame();
                }
            }
        }
    }

    let mut platform = HeadlessPlatform::new();
    let window_slot = Rc::new(RefCell::new(None));
    let frames = Rc::new(RefCell::new(0u32));
    let mut window = platform
        .create_window(
            &WindowConfig::default(),
            Box::new(ReentrantHandler {
                window: Rc::clone(&window_slot),
                frames: Rc::clone(&frames),
            }),
        )
        .expect("create window");
    *window_slot.borrow_mut() = Some(window.clone());

    window.request_frame();
    platform.run().expect("run headless event loop");
    assert_eq!(*frames.borrow(), 3);
    assert_eq!(window.title(), "Frame 2");
}

#[test]
fn headless_reentrant_events_and_post_close_dispatch_guards() {
    let mut platform = HeadlessPlatform::new();
    assert_close_inside_close_requested(&mut platform);
    let mut second_window = assert_set_state_inside_frame_follows_frame(&mut platform);
    assert_popup_reposition_inside_frame_resizes_after_it(&mut platform, &mut second_window);
    assert_window_closed_mid_pump_gets_no_frame();
    assert_window_closed_mid_broadcast_gets_no_appearance();
}

fn assert_close_inside_close_requested(platform: &mut HeadlessPlatform) {
    // Part A: Re-entrant close() inside CloseRequested delivers BOTH CloseRequested & Closed,
    // and suppresses any post-close set_state() event.
    struct CloseOnRequest {
        window: Rc<RefCell<Option<HeadlessWindow>>>,
        log: Rc<RefCell<Vec<WindowEvent>>>,
    }
    impl WindowEvents for CloseOnRequest {
        fn on_event(&mut self, _window_id: u64, event: WindowEvent) {
            self.log.borrow_mut().push(event.clone());
            if matches!(event, WindowEvent::CloseRequested)
                && let Some(ref mut window) = *self.window.borrow_mut()
            {
                window.close();
                // Post-close state change must NOT emit StateChanged after close()
                window.set_state(WindowState::Maximized);
            }
        }
    }

    let first_window_slot = Rc::new(RefCell::new(None));
    let first_window_log = Rc::new(RefCell::new(Vec::new()));
    let first_window = platform
        .create_window(
            &WindowConfig::default(),
            Box::new(CloseOnRequest {
                window: Rc::clone(&first_window_slot),
                log: Rc::clone(&first_window_log),
            }),
        )
        .unwrap();
    *first_window_slot.borrow_mut() = Some(first_window.clone());

    platform.inject_close_requested(first_window.id()).unwrap();
    assert!(first_window.is_closed());
    assert_eq!(
        *first_window_log.borrow(),
        vec![WindowEvent::CloseRequested, WindowEvent::Closed]
    );
}

fn assert_set_state_inside_frame_follows_frame(
    platform: &mut HeadlessPlatform,
) -> HeadlessWindow {
    // Part B: Re-entrant set_state() inside Frame delivers Frame then StateChanged(Maximized).
    struct MaximizeOnFrame {
        window: Rc<RefCell<Option<HeadlessWindow>>>,
        log: Rc<RefCell<Vec<WindowEvent>>>,
    }
    impl WindowEvents for MaximizeOnFrame {
        fn on_event(&mut self, _window_id: u64, event: WindowEvent) {
            self.log.borrow_mut().push(event.clone());
            if matches!(event, WindowEvent::Frame { .. })
                && let Some(ref mut window) = *self.window.borrow_mut()
            {
                window.set_state(WindowState::Maximized);
            }
        }
    }

    let second_window_slot = Rc::new(RefCell::new(None));
    let second_window_log = Rc::new(RefCell::new(Vec::new()));
    let mut second_window = platform
        .create_window(
            &WindowConfig::default(),
            Box::new(MaximizeOnFrame {
                window: Rc::clone(&second_window_slot),
                log: Rc::clone(&second_window_log),
            }),
        )
        .unwrap();
    *second_window_slot.borrow_mut() = Some(second_window.clone());
    second_window.request_frame();
    assert_eq!(platform.pump_frame(), 1);
    assert_eq!(
        *second_window_log.borrow(),
        vec![
            WindowEvent::Frame {
                timestamp_milliseconds: 0
            },
            WindowEvent::StateChanged(WindowState::Maximized),
        ]
    );
    second_window
}

fn assert_popup_reposition_inside_frame_resizes_after_it(
    platform: &mut HeadlessPlatform,
    second_window: &mut HeadlessWindow,
) {
    // Part C: Re-entrant popup.reposition() inside Frame delivers Frame then Resize.
    struct RepositionPopupOnFrame {
        popup: Rc<RefCell<Option<Box<dyn cuju_platform::PlatformPopup>>>>,
        log: Rc<RefCell<Vec<WindowEvent>>>,
    }
    impl WindowEvents for RepositionPopupOnFrame {
        fn on_event(&mut self, _window_id: u64, event: WindowEvent) {
            self.log.borrow_mut().push(event.clone());
            if matches!(event, WindowEvent::Frame { .. })
                && let Some(ref mut popup) = *self.popup.borrow_mut()
            {
                let request = PopupRequest {
                    anchor: [10.0, 10.0, 40.0, 20.0],
                    size: [140.0, 90.0],
                    side: PopupSide::Below,
                    alignment: PopupAlignment::Leading,
                    gap: 2.0,
                    offset: [0.0, 0.0],
                    margin: 0.0,
                    adjustments: PopupAdjustments::ALL,
                    opaque: true,
                    light_dismiss: true,
                };
                popup.reposition(&request).unwrap();
            }
        }
    }

    let popup_slot = Rc::new(RefCell::new(None));
    let popup_log = Rc::new(RefCell::new(Vec::new()));
    let initial_request = PopupRequest {
        anchor: [10.0, 10.0, 40.0, 20.0],
        size: [80.0, 40.0],
        side: PopupSide::Below,
        alignment: PopupAlignment::Leading,
        gap: 2.0,
        offset: [0.0, 0.0],
        margin: 0.0,
        adjustments: PopupAdjustments::ALL,
        opaque: true,
        light_dismiss: true,
    };
    let mut popup = second_window
        .create_popup(
            10,
            &initial_request,
            Box::new(RepositionPopupOnFrame {
                popup: Rc::clone(&popup_slot),
                log: Rc::clone(&popup_log),
            }),
        )
        .unwrap();
    popup.request_frame();
    *popup_slot.borrow_mut() = Some(popup);
    assert_eq!(platform.pump_frame(), 1);
    assert_eq!(
        *popup_log.borrow(),
        vec![
            WindowEvent::Frame {
                timestamp_milliseconds: 0
            },
            WindowEvent::Resize {
                width_pixels: 140,
                height_pixels: 90,
                scale: 1.0,
            },
        ]
    );
}

fn assert_window_closed_mid_pump_gets_no_frame() {
    let mut second_platform = HeadlessPlatform::new();
    let victim_slot = Rc::new(RefCell::new(None));
    let mut killer = second_platform
        .create_window(
            &WindowConfig::default(),
            Box::new(CloseOtherWindow {
                other: Rc::clone(&victim_slot),
            }),
        )
        .unwrap();
    let victim_log = Rc::new(RefCell::new(Vec::new()));
    let mut victim = second_platform
        .create_window(
            &WindowConfig::default(),
            Box::new(RecordingWindowEvents::new(Rc::clone(&victim_log))),
        )
        .unwrap();
    *victim_slot.borrow_mut() = Some(victim.clone());

    killer.request_frame();
    victim.request_frame();
    assert_eq!(
        second_platform.pump_frame(),
        1,
        "only killer window's frame should be counted as dispatched"
    );
    assert!(victim.is_closed());
    assert!(
        !victim_log
            .borrow()
            .iter()
            .any(|(_, event)| matches!(event, WindowEvent::Frame { .. })),
        "closed victim must not receive Frame"
    );
    assert!(
        victim_log
            .borrow()
            .iter()
            .any(|(_, event)| matches!(event, WindowEvent::Closed)),
        "closed victim must still receive Closed"
    );
}

fn assert_window_closed_mid_broadcast_gets_no_appearance() {
    // Repeat with inject_appearance_change
    let mut third_platform = HeadlessPlatform::new();
    let second_victim_slot = Rc::new(RefCell::new(None));
    let _second_killer = third_platform
        .create_window(
            &WindowConfig::default(),
            Box::new(CloseOtherWindow {
                other: Rc::clone(&second_victim_slot),
            }),
        )
        .unwrap();
    let second_victim_log = Rc::new(RefCell::new(Vec::new()));
    let second_victim = third_platform
        .create_window(
            &WindowConfig::default(),
            Box::new(RecordingWindowEvents::new(Rc::clone(&second_victim_log))),
        )
        .unwrap();
    *second_victim_slot.borrow_mut() = Some(second_victim.clone());

    third_platform.inject_appearance_change(SystemAppearance {
        dark: true,
        high_contrast: false,
        reduced_motion: false,
        accent_rgba8: 0x1122_33FF,
    });
    assert!(second_victim.is_closed());
    assert!(
        !second_victim_log
            .borrow()
            .iter()
            .any(|(_, event)| matches!(event, WindowEvent::Appearance(_))),
        "victim closed mid-broadcast must not receive Appearance"
    );
}

// Part D: Window A closing Window B mid-pump_frame & mid-inject_appearance_change
// must prevent Window B from receiving Frame or Appearance, and pump_frame must count
// only actually delivered frames.
struct CloseOtherWindow {
    other: Rc<RefCell<Option<HeadlessWindow>>>,
}
impl WindowEvents for CloseOtherWindow {
    fn on_event(&mut self, _window_id: u64, event: WindowEvent) {
        if matches!(event, WindowEvent::Frame { .. } | WindowEvent::Appearance(_))
            && let Some(ref mut target) = *self.other.borrow_mut()
        {
            target.close();
        }
    }
}
