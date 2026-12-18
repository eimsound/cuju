//! Window records shared between the platform, windows, and popups, plus event delivery.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::rc::Rc;

use cuju_platform::{
    CursorShape, FrameHit, MaterialSupport, PopupPlacement, PopupRequest, SurfaceSize,
    SystemAppearance, TextInputRect, WindowActionKind, WindowEvent, WindowEvents, WindowMaterial,
    WindowState,
};

use crate::headless::clock::ManualClock;

#[derive(Clone, Debug)]
pub(super) struct WindowRecord {
    pub(super) id: u64,
    pub(super) popup_id: Option<u64>,
    pub(super) parent_window_id: Option<u64>,
    pub(super) title: String,
    pub(super) surface_size: SurfaceSize,
    pub(super) scale_factor: f32,
    pub(super) focused: bool,
    pub(super) state: WindowState,
    pub(super) cursor: CursorShape,
    pub(super) ime_state: TextInputRect,
    pub(super) minimum_size: Option<SurfaceSize>,
    pub(super) maximum_size: Option<SurfaceSize>,
    pub(super) dark_appearance: bool,
    pub(super) material: WindowMaterial,
    pub(super) blur_radius: f32,
    pub(super) window_actions: Vec<(WindowActionKind, u8)>,
    pub(super) frame_requested: bool,
    pub(super) scheduled_frame_milliseconds: Option<u64>,
    pub(super) closed: bool,
    pub(super) popup_request: Option<PopupRequest>,
    pub(super) popup_placement: Option<PopupPlacement>,
    pub(super) reposition_count: usize,
    pub(super) child_popups: Vec<u64>,
}

pub(super) struct WindowEntry {
    pub(super) record: RefCell<WindowRecord>,
    pub(super) events: RefCell<Option<Box<dyn WindowEvents>>>,
    pub(super) pending_events: RefCell<VecDeque<WindowEvent>>,
    pub(super) closed_delivered: Cell<bool>,
}

impl WindowEntry {
    pub(super) fn deliver(&self, event: WindowEvent) {
        if self.closed_delivered.get() {
            return;
        }
        let is_closed_event = matches!(event, WindowEvent::Closed);
        if self.record.borrow().closed && !is_closed_event {
            return;
        }

        // Take the callback out before invoking so reentrant calls into window/platform state
        // never trigger a RefCell double-borrow panic. Any events emitted reentrantly while the
        // handler is taken are buffered in FIFO order and drained before restoring the handler.
        let taken = self.events.borrow_mut().take();
        let Some(mut handler) = taken else {
            self.pending_events.borrow_mut().push_back(event);
            return;
        };

        let id = self.record.borrow().id;
        if is_closed_event {
            self.closed_delivered.set(true);
        }
        handler.on_event(id, event);

        while !self.closed_delivered.get() {
            let next_event = self.pending_events.borrow_mut().pop_front();
            let Some(next_event) = next_event else {
                break;
            };
            if matches!(next_event, WindowEvent::Closed) {
                self.closed_delivered.set(true);
            }
            handler.on_event(id, next_event);
        }
        if self.closed_delivered.get() {
            self.pending_events.borrow_mut().clear();
        }

        let mut slot = self.events.borrow_mut();
        if slot.is_none() {
            *slot = Some(handler);
        }
    }

    pub(super) fn hit_test(&self, x: f32, y: f32) -> FrameHit {
        let id = self.record.borrow().id;
        let taken = self.events.borrow_mut().take();
        if let Some(mut handler) = taken {
            let result = handler.hit_test_frame(id, x, y);
            while !self.closed_delivered.get() {
                let next_event = self.pending_events.borrow_mut().pop_front();
                let Some(next_event) = next_event else {
                    break;
                };
                if matches!(next_event, WindowEvent::Closed) {
                    self.closed_delivered.set(true);
                }
                handler.on_event(id, next_event);
            }
            if self.closed_delivered.get() {
                self.pending_events.borrow_mut().clear();
            }
            let mut slot = self.events.borrow_mut();
            if slot.is_none() {
                *slot = Some(handler);
            }
            result
        } else {
            FrameHit::Client
        }
    }
}

pub(super) struct PlatformShared {
    pub(super) clock: ManualClock,
    pub(super) next_window_id: u64,
    pub(super) default_scale: f32,
    pub(super) work_area: [f32; 4],
    pub(super) supports_popups: bool,
    pub(super) material_support: MaterialSupport,
    pub(super) appearance: SystemAppearance,
    pub(super) windows: BTreeMap<u64, Rc<WindowEntry>>,
    pub(super) window_order: Vec<u64>,
}

impl PlatformShared {
    pub(super) fn alloc_id(&mut self) -> u64 {
        let id = self.next_window_id;
        self.next_window_id += 1;
        id
    }
}

pub(super) fn inject_event_into_entry(entry: &WindowEntry, event: WindowEvent) {
    if entry.record.borrow().closed && !matches!(event, WindowEvent::Closed) {
        return;
    }
    match &event {
        WindowEvent::Resize {
            width_pixels,
            height_pixels,
            scale,
        } => {
            let mut record = entry.record.borrow_mut();
            record.surface_size = SurfaceSize {
                width: *width_pixels,
                height: *height_pixels,
            };
            record.scale_factor = *scale;
        }
        WindowEvent::Focus { focused } => {
            entry.record.borrow_mut().focused = *focused;
        }
        WindowEvent::Closed => {
            let mut record = entry.record.borrow_mut();
            record.closed = true;
            record.frame_requested = false;
            record.scheduled_frame_milliseconds = None;
        }
        WindowEvent::StateChanged(state) => {
            entry.record.borrow_mut().state = *state;
        }
        _ => {}
    }
    entry.deliver(event);
}
