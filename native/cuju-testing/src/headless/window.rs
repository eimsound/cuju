//! `HeadlessWindow` and its `PlatformWindow` implementation.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::Duration;

use cuju_platform::{
    CursorShape, FrameHit, KeyModifiers, MaterialSupport, PlatformError, PlatformPopup,
    PlatformWindow, PointerButton, PopupRequest, SurfaceHandle, SurfaceSize, TextInputRect,
    WindowActionKind, WindowEvent, WindowEvents, WindowMaterial, WindowState,
};

use crate::headless::popup::{resolve_popup_placement, HeadlessPopup};
use crate::headless::registry::{inject_event_into_entry, PlatformShared, WindowEntry, WindowRecord};

/// Headless top-level window handle implementing [`cuju_platform::PlatformWindow`].
#[derive(Clone)]
pub struct HeadlessWindow {
    pub(super) entry: Rc<WindowEntry>,
    pub(super) shared: Rc<RefCell<PlatformShared>>,
}

impl HeadlessWindow {
    /// Current window title.
    pub fn title(&self) -> String {
        self.entry.record.borrow().title.clone()
    }

    /// Current cursor shape requested by the application.
    pub fn cursor(&self) -> CursorShape {
        self.entry.record.borrow().cursor
    }

    /// Current IME caret rectangle and enabled state.
    pub fn ime_state(&self) -> TextInputRect {
        self.entry.record.borrow().ime_state
    }

    /// Whether dark frame decorations were requested.
    pub fn dark_appearance(&self) -> bool {
        self.entry.record.borrow().dark_appearance
    }

    /// Current requested window backdrop material and blur radius.
    pub fn window_material(&self) -> (WindowMaterial, f32) {
        let record = self.entry.record.borrow();
        (record.material, record.blur_radius)
    }

    /// Recorded [`PlatformWindow::perform_window_action`] invocations.
    pub fn window_actions(&self) -> Vec<(WindowActionKind, u8)> {
        self.entry.record.borrow().window_actions.clone()
    }

    /// Whether [`PlatformWindow::close`] has been called.
    pub fn is_closed(&self) -> bool {
        self.entry.record.borrow().closed
    }

    /// Whether an immediate frame is currently queued via [`PlatformWindow::request_frame`].
    pub fn frame_requested(&self) -> bool {
        self.entry.record.borrow().frame_requested
    }

    /// Scheduled future frame timestamp (in ms) from [`PlatformWindow::request_frame_after`].
    pub fn scheduled_frame_ms(&self) -> Option<u64> {
        self.entry.record.borrow().scheduled_frame_milliseconds
    }

    /// Invokes [`WindowEvents::hit_test_frame`] for this window.
    pub fn hit_test_frame(&self, x: f32, y: f32) -> FrameHit {
        self.entry.hit_test(x, y)
    }

    /// Injects any [`WindowEvent`] directly into this window.
    pub fn inject_event(&self, event: WindowEvent) {
        inject_event_into_entry(&self.entry, event);
    }

    /// Injects a click (`PointerMove` -> `PointerDown` -> `PointerUp`) at `(x, y)`.
    pub fn inject_click(&self, x: f32, y: f32, button: PointerButton, modifiers: KeyModifiers) {
        self.inject_event(WindowEvent::PointerMove { x, y, modifiers });
        self.inject_event(WindowEvent::PointerDown {
            x,
            y,
            button,
            click_count: 1,
            modifiers,
        });
        self.inject_event(WindowEvent::PointerUp {
            x,
            y,
            button,
            modifiers,
        });
    }
}

impl PlatformWindow for HeadlessWindow {
    fn id(&self) -> u64 {
        self.entry.record.borrow().id
    }

    fn surface_handle(&self) -> SurfaceHandle {
        SurfaceHandle::Headless {
            size: self.entry.record.borrow().surface_size,
        }
    }

    fn surface_size(&self) -> SurfaceSize {
        self.entry.record.borrow().surface_size
    }

    fn scale_factor(&self) -> f32 {
        self.entry.record.borrow().scale_factor
    }

    fn is_focused(&self) -> bool {
        self.entry.record.borrow().focused
    }

    fn state(&self) -> WindowState {
        self.entry.record.borrow().state
    }

    fn request_frame(&mut self) {
        self.entry.record.borrow_mut().frame_requested = true;
    }

    fn request_frame_after(&mut self, delay: Duration) {
        if delay.is_zero() {
            self.request_frame();
            return;
        }
        let now = self.shared.borrow().clock.now_ms();
        let mut delay_milliseconds = delay.as_millis().min(u64::MAX as u128) as u64;
        if delay_milliseconds == 0 {
            delay_milliseconds = 1;
        }
        let deadline = now.saturating_add(delay_milliseconds);
        let mut record = self.entry.record.borrow_mut();
        record.scheduled_frame_milliseconds = Some(
            record
                .scheduled_frame_milliseconds
                .map_or(deadline, |existing| existing.min(deadline)),
        );
    }

    fn close(&mut self) {
        let already_closed = {
            let mut record = self.entry.record.borrow_mut();
            let previous = record.closed;
            record.closed = true;
            record.frame_requested = false;
            record.scheduled_frame_milliseconds = None;
            previous
        };
        if !already_closed {
            // Also close owned child popups.
            let children: Vec<Rc<WindowEntry>> = {
                let ids = self.entry.record.borrow().child_popups.clone();
                let shared = self.shared.borrow();
                ids.iter()
                    .filter_map(|child_id| shared.windows.get(child_id))
                    .cloned()
                    .collect()
            };
            for child in children {
                let child_already_closed = {
                    let mut child_record = child.record.borrow_mut();
                    let previous = child_record.closed;
                    child_record.closed = true;
                    child_record.frame_requested = false;
                    child_record.scheduled_frame_milliseconds = None;
                    previous
                };
                if !child_already_closed {
                    child.deliver(WindowEvent::Closed);
                }
            }
            self.entry.deliver(WindowEvent::Closed);
        }
    }

    fn set_title(&mut self, title: &str) {
        let mut record = self.entry.record.borrow_mut();
        record.title.clear();
        record.title.push_str(title);
    }

    fn set_cursor(&mut self, shape: CursorShape) {
        self.entry.record.borrow_mut().cursor = shape;
    }

    fn set_ime_state(&mut self, text_input_rectangle: TextInputRect) {
        self.entry.record.borrow_mut().ime_state = text_input_rectangle;
    }

    fn set_state(&mut self, state: WindowState) {
        let changed = {
            let mut record = self.entry.record.borrow_mut();
            let changed_state = record.state != state;
            record.state = state;
            changed_state
        };
        if changed {
            self.entry.deliver(WindowEvent::StateChanged(state));
        }
    }

    fn set_size_limits(&mut self, minimum: Option<SurfaceSize>, maximum: Option<SurfaceSize>) {
        let mut record = self.entry.record.borrow_mut();
        record.minimum_size = minimum;
        record.maximum_size = maximum;
    }

    fn set_appearance(&mut self, dark: bool) {
        self.entry.record.borrow_mut().dark_appearance = dark;
    }

    fn material_support(&self, material: WindowMaterial) -> MaterialSupport {
        let support = self.shared.borrow().material_support;
        match material {
            WindowMaterial::None => MaterialSupport::Full,
            _ => support,
        }
    }

    fn set_window_material(&mut self, material: WindowMaterial, blur_radius: f32) {
        let mut record = self.entry.record.borrow_mut();
        record.material = material;
        record.blur_radius = blur_radius;
    }

    fn perform_window_action(&mut self, action: WindowActionKind, edge_flags: u8) {
        self.entry
            .record
            .borrow_mut()
            .window_actions
            .push((action, edge_flags));
        match action {
            WindowActionKind::Close => self.close(),
            WindowActionKind::Minimize => self.set_state(WindowState::Minimized),
            WindowActionKind::Maximize => self.set_state(WindowState::Maximized),
            WindowActionKind::Restore | WindowActionKind::UnsetFullscreen => {
                self.set_state(WindowState::Normal)
            }
            WindowActionKind::SetFullscreen => self.set_state(WindowState::Fullscreen),
            WindowActionKind::BeginDrag | WindowActionKind::BeginResize => {}
        }
    }

    fn create_popup(
        &mut self,
        popup_id: u64,
        request: &PopupRequest,
        events: Box<dyn WindowEvents>,
    ) -> Result<Box<dyn PlatformPopup>, PlatformError> {
        let (supports, work_area, owner_scale, owner_id, dark) = {
            let shared = self.shared.borrow();
            let record = self.entry.record.borrow();
            (
                shared.supports_popups,
                shared.work_area,
                record.scale_factor,
                record.id,
                record.dark_appearance,
            )
        };
        if !supports {
            return Err(PlatformError::Unsupported(String::from(
                "popups are disabled on this HeadlessPlatform",
            )));
        }

        let placement = resolve_popup_placement(request, work_area);
        let surface_size = SurfaceSize {
            width: ((placement.bounds[2] + 2.0 * request.margin) * owner_scale)
                .round()
                .max(1.0) as u32,
            height: ((placement.bounds[3] + 2.0 * request.margin) * owner_scale)
                .round()
                .max(1.0) as u32,
        };

        let id = self.shared.borrow_mut().alloc_id();
        let entry = Rc::new(WindowEntry {
            record: RefCell::new(WindowRecord {
                id,
                popup_id: Some(popup_id),
                parent_window_id: Some(owner_id),
                title: format!("popup-{popup_id}"),
                surface_size,
                scale_factor: owner_scale,
                focused: false, // Popups do not steal keyboard focus
                state: WindowState::Normal,
                cursor: CursorShape::Default,
                ime_state: TextInputRect::default(),
                minimum_size: None,
                maximum_size: None,
                dark_appearance: dark,
                material: WindowMaterial::None,
                blur_radius: 0.0,
                window_actions: Vec::new(),
                frame_requested: false,
                scheduled_frame_milliseconds: None,
                closed: false,
                popup_request: Some(*request),
                popup_placement: Some(placement),
                reposition_count: 1,
                child_popups: Vec::new(),
            }),
            events: RefCell::new(Some(events)),
            pending_events: RefCell::new(VecDeque::new()),
            closed_delivered: Cell::new(false),
        });

        {
            let mut shared = self.shared.borrow_mut();
            shared.windows.insert(id, Rc::clone(&entry));
            shared.window_order.push(id);
        }
        self.entry.record.borrow_mut().child_popups.push(id);

        Ok(Box::new(HeadlessPopup {
            window: HeadlessWindow {
                entry,
                shared: Rc::clone(&self.shared),
            },
        }))
    }
}
