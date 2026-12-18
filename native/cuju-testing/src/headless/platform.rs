//! `HeadlessPlatform`: configuration, frame pumping, and the `Platform` implementation.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use cuju_platform::{
    Clipboard, CursorShape, MaterialSupport, Platform, PlatformCaps, PlatformError, PlatformWaker,
    SystemAppearance, TextInputRect, WindowConfig, WindowEvent, WindowEvents,
};

use crate::headless::clipboard::MemoryClipboard;
use crate::headless::clock::ManualClock;
use crate::headless::registry::{PlatformShared, WindowEntry, WindowRecord};
use crate::headless::text_system::MonospaceTextSystem;
use crate::headless::waker::HeadlessWaker;
use crate::headless::window::HeadlessWindow;

/// Deterministic headless platform implementing [`cuju_platform::Platform`].
pub struct HeadlessPlatform {
    pub(super) shared: Rc<RefCell<PlatformShared>>,
    waker: Arc<HeadlessWaker>,
    clipboard: MemoryClipboard,
    text_system: MonospaceTextSystem,
    quit_requested: bool,
}

impl Default for HeadlessPlatform {
    fn default() -> Self {
        Self::new()
    }
}

impl HeadlessPlatform {
    /// Creates a headless platform at timestamp 0 ms, scale 1.0, and 1920x1080 virtual work area.
    pub fn new() -> Self {
        Self::with_clock(ManualClock::new(0))
    }

    /// Creates a headless platform driven by an externally shared [`ManualClock`].
    pub fn with_clock(clock: ManualClock) -> Self {
        Self {
            shared: Rc::new(RefCell::new(PlatformShared {
                clock,
                next_window_id: 1,
                default_scale: 1.0,
                work_area: [0.0, 0.0, 1920.0, 1080.0],
                supports_popups: true,
                material_support: MaterialSupport::Blur,
                appearance: SystemAppearance {
                    dark: false,
                    high_contrast: false,
                    reduced_motion: false,
                    accent_rgba8: 0x3584_E4FF,
                },
                windows: BTreeMap::new(),
                window_order: Vec::new(),
            })),
            waker: Arc::new(HeadlessWaker::new()),
            clipboard: MemoryClipboard::new(),
            text_system: MonospaceTextSystem::new(),
            quit_requested: false,
        }
    }

    /// Returns a clone of the platform's [`ManualClock`].
    pub fn clock(&self) -> ManualClock {
        self.shared.borrow().clock.clone()
    }

    /// Returns the current deterministic clock timestamp in milliseconds.
    pub fn now_ms(&self) -> u64 {
        self.shared.borrow().clock.now_ms()
    }

    /// Returns the concrete [`HeadlessWaker`] for inspecting post/wake counts or draining tasks.
    pub fn headless_waker(&self) -> Arc<HeadlessWaker> {
        Arc::clone(&self.waker)
    }

    /// Sets the default scale factor used for subsequently created top-level windows.
    pub fn set_default_scale(&mut self, scale: f32) {
        self.shared.borrow_mut().default_scale = scale.max(0.25);
    }

    /// Sets the virtual screen work area `[x, y, width, height]` used for popup placement.
    pub fn set_work_area(&mut self, work_area: [f32; 4]) {
        self.shared.borrow_mut().work_area = work_area;
    }

    /// Immutable access to the deterministic [`MonospaceTextSystem`].
    pub fn text_system(&self) -> &MonospaceTextSystem {
        &self.text_system
    }

    /// Immutable access to the in-memory clipboard.
    pub fn memory_clipboard(&self) -> &MemoryClipboard {
        &self.clipboard
    }

    /// Whether [`Platform::quit`] has been requested.
    pub const fn quit_requested(&self) -> bool {
        self.quit_requested
    }

    /// Runs all queued closures posted via [`Platform::post`] / [`PlatformWaker::post`].
    pub fn drain_posted(&mut self) -> usize {
        self.waker.drain_posted()
    }

    /// Returns all currently open (non-closed) window & popup IDs in creation order.
    pub fn open_window_ids(&self) -> Vec<u64> {
        let shared = self.shared.borrow();
        shared
            .window_order
            .iter()
            .copied()
            .filter(|id| {
                shared
                    .windows
                    .get(id)
                    .is_some_and(|window| !window.record.borrow().closed)
            })
            .collect()
    }

    /// Drains posted tasks and delivers [`WindowEvent::Frame`] to every open window/popup that has
    /// an immediate `request_frame()` or a `request_frame_after()` deadline `<= now_ms()`.
    ///
    /// Returns the number of frame events dispatched.
    pub fn pump_frame(&mut self) -> usize {
        self.waker.drain_posted();
        let now = self.shared.borrow().clock.now_ms();

        let due: Vec<Rc<WindowEntry>> = {
            let shared = self.shared.borrow();
            let mut list = Vec::new();
            for &id in &shared.window_order {
                let Some(entry) = shared.windows.get(&id) else {
                    continue;
                };
                let mut record = entry.record.borrow_mut();
                if record.closed {
                    continue;
                }
                let immediate = record.frame_requested;
                let timer_due = record
                    .scheduled_frame_milliseconds
                    .is_some_and(|deadline| deadline <= now);
                if immediate || timer_due {
                    record.frame_requested = false;
                    if timer_due {
                        record.scheduled_frame_milliseconds = None;
                    }
                    list.push(Rc::clone(entry));
                }
            }
            list
        };

        let mut dispatched = 0usize;
        for entry in due {
            if entry.record.borrow().closed {
                continue;
            }
            entry.deliver(WindowEvent::Frame {
                timestamp_milliseconds: now,
            });
            dispatched += 1;
        }
        self.waker.drain_posted();
        dispatched
    }

    /// Advances the deterministic [`ManualClock`] by `delta` and pumps all due frames and posted tasks.
    pub fn advance_and_pump(&mut self, delta: Duration) -> usize {
        self.shared.borrow().clock.advance(delta);
        self.pump_frame()
    }
}

impl Platform for HeadlessPlatform {
    type Window = HeadlessWindow;

    fn capabilities(&self) -> PlatformCaps {
        PlatformCaps::VULKAN_HEADLESS
            | PlatformCaps::CLIPBOARD
            | PlatformCaps::FRACTIONAL_SCALE
            | PlatformCaps::TEXT_INPUT_V3
            | PlatformCaps::WINDOW_BLUR
    }

    fn create_window(
        &mut self,
        config: &WindowConfig,
        events: Box<dyn WindowEvents>,
    ) -> Result<Self::Window, PlatformError> {
        let mut shared = self.shared.borrow_mut();
        let id = shared.alloc_id();
        let scale = shared.default_scale;
        let dark = shared.appearance.dark;
        let entry = Rc::new(WindowEntry {
            record: RefCell::new(WindowRecord {
                id,
                popup_id: None,
                parent_window_id: None,
                title: config.title.clone(),
                surface_size: config.size,
                scale_factor: scale,
                focused: true,
                state: config.state,
                cursor: CursorShape::Default,
                ime_state: TextInputRect::default(),
                minimum_size: config.minimum_size,
                maximum_size: config.maximum_size,
                dark_appearance: dark,
                material: config.material,
                blur_radius: 0.0,
                window_actions: Vec::new(),
                frame_requested: false,
                scheduled_frame_milliseconds: None,
                closed: false,
                popup_request: None,
                popup_placement: None,
                reposition_count: 0,
                child_popups: Vec::new(),
            }),
            events: RefCell::new(Some(events)),
            pending_events: RefCell::new(VecDeque::new()),
            closed_delivered: Cell::new(false),
        });
        shared.windows.insert(id, Rc::clone(&entry));
        shared.window_order.push(id);
        drop(shared);

        Ok(HeadlessWindow {
            entry,
            shared: Rc::clone(&self.shared),
        })
    }

    fn appearance(&self) -> SystemAppearance {
        self.shared.borrow().appearance
    }

    fn waker(&self) -> Arc<dyn PlatformWaker> {
        Arc::clone(&self.waker) as Arc<dyn PlatformWaker>
    }

    fn post(&self, task: Box<dyn FnOnce() + Send>) -> Result<(), PlatformError> {
        self.waker.post(task)
    }

    fn run(&mut self) -> Result<(), PlatformError> {
        // Deterministically drain posted tasks and due frames until `quit()` is requested
        // or the loop becomes idle (no pending posts and no immediately due frames).
        while !self.quit_requested {
            let ran_posts = self.waker.drain_posted();
            let pumped = self.pump_frame();
            if ran_posts == 0 && pumped == 0 {
                break;
            }
        }
        Ok(())
    }

    fn quit(&mut self) {
        self.quit_requested = true;
    }

    fn clipboard(&mut self) -> Option<&mut dyn Clipboard> {
        Some(&mut self.clipboard)
    }
}
