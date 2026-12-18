//! Waker re-arming and capped surface-lost renderer recreation.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use cuju_abi::CleverApp;
use cuju_platform::{
    Platform, PlatformError, PlatformWaker, Renderer, SceneData, SurfaceSize, TextureFormat,
    TextureId, WindowConfig, WindowEvent,
};
use cuju_testing::{HeadlessPlatform, HeadlessWaker};

use crate::host::{AppHost, AppHostOptions, MAX_SURFACE_LOST_RETRIES, RewakeOnDrainWaker};
use crate::services_bridge::ServicesBridge;

#[test]
fn rewake_on_drain_waker_rearms_once_and_coalesces_without_spinning() {
    let inner = Arc::new(HeadlessWaker::new());
    let waker = RewakeOnDrainWaker::new(inner.clone());

    // 1. `post(task)` signals inner on post AND re-arms `inner.wake()` when drained,
    //    without posting a follow-up task (zero busy-spinning on subsequent drains).
    let ran = Arc::new(AtomicBool::new(false));
    let ran_callback = Arc::clone(&ran);
    waker
        .post(Box::new(move || {
            ran_callback.store(true, Ordering::SeqCst);
        }))
        .expect("post task");

    assert_eq!(inner.post_count(), 1);
    assert_eq!(inner.wake_count(), 1);
    assert_eq!(inner.pending_posts(), 1);
    assert!(!ran.load(Ordering::SeqCst));

    let drained = inner.drain_posted();
    assert_eq!(drained, 1);
    assert!(ran.load(Ordering::SeqCst));
    assert_eq!(inner.wake_count(), 2, "drain must re-arm inner waker once");
    assert_eq!(
        inner.pending_posts(),
        0,
        "re-arm must not enqueue new tasks"
    );

    // Second drain must be a complete no-op (no spin).
    assert_eq!(inner.drain_posted(), 0);
    assert_eq!(inner.wake_count(), 2);

    // 2. Coalesced `wake()` calls enqueue a single tiny re-arm closure and reset on drain.
    for _ in 0..4 {
        waker.wake().expect("coalesced wake");
    }
    assert_eq!(
        inner.post_count(),
        2,
        "burst of wake() must coalesce to one post"
    );
    assert_eq!(inner.wake_count(), 3);
    assert_eq!(inner.pending_posts(), 1);

    assert_eq!(inner.drain_posted(), 1);
    assert_eq!(
        inner.wake_count(),
        4,
        "draining coalesced wake must re-arm inner"
    );
    assert_eq!(inner.pending_posts(), 0);

    // Subsequent drain must do nothing (no spin).
    assert_eq!(inner.drain_posted(), 0);
    assert_eq!(inner.wake_count(), 4);

    // A fresh wake() after drain must arm again (flag was cleared).
    waker.wake().expect("post-drain wake");
    assert_eq!(inner.post_count(), 3);
    assert_eq!(inner.drain_posted(), 1);
    assert_eq!(inner.wake_count(), 6);
    assert_eq!(inner.drain_posted(), 0);
}

struct FailingSurfaceLostRenderer {
    id: usize,
    resize_fails: bool,
    events: Arc<Mutex<Vec<(&'static str, usize)>>>,
}

impl Drop for FailingSurfaceLostRenderer {
    fn drop(&mut self) {
        self.events
            .lock()
            .expect("events lock")
            .push(("drop", self.id));
    }
}

impl Renderer for FailingSurfaceLostRenderer {
    fn max_texture_size(&self) -> u32 {
        4096
    }

    fn resize(&mut self, _size: SurfaceSize) -> Result<(), PlatformError> {
        self.events
            .lock()
            .expect("events lock")
            .push(("resize", self.id));
        if self.resize_fails {
            Err(PlatformError::Backend(String::from(
                "simulated resize error",
            )))
        } else {
            Ok(())
        }
    }

    fn render(&mut self, _scene: &SceneData, _clear_rgba: [f32; 4]) -> Result<(), PlatformError> {
        self.events
            .lock()
            .expect("events lock")
            .push(("render", self.id));
        Err(PlatformError::SurfaceLost(String::from(
            "simulated persistent surface lost",
        )))
    }

    fn render_to_pixels(
        &mut self,
        _scene: &SceneData,
        _size: SurfaceSize,
        _clear_rgba: [f32; 4],
        _output_rgba_premultiplied: &mut [u8],
    ) -> Result<(), PlatformError> {
        Ok(())
    }

    fn create_texture(
        &mut self,
        _size: SurfaceSize,
        _format: TextureFormat,
        _mipmapped: bool,
    ) -> Result<TextureId, PlatformError> {
        Ok(TextureId(1))
    }

    fn update_texture(
        &mut self,
        _texture: TextureId,
        _x: u32,
        _y: u32,
        _width: u32,
        _height: u32,
        _pixels: &[u8],
    ) -> Result<(), PlatformError> {
        Ok(())
    }

    fn destroy_texture(&mut self, _texture: TextureId) -> Result<(), PlatformError> {
        Ok(())
    }
}

#[test]
fn surface_lost_retries_are_capped_and_recreation_drops_old_renderer_first() {
    let window_config = WindowConfig {
        title: String::from("SurfaceLost"),
        size: SurfaceSize {
            width: 160,
            height: 120,
        },
        ..WindowConfig::default()
    };

    assert_fixed_renderer_gives_up_after_retry_cap(&window_config);
    assert_factory_drops_old_renderer_before_creating_next(&window_config);
    assert_resize_error_without_factory_propagates(&window_config);
}

// Part A: Fixed renderer returning persistent SurfaceLost (with no-op Ok resize) fails cleanly
// on attempt MAX_SURFACE_LOST_RETRIES + 1 instead of looping forever.
fn assert_fixed_renderer_gives_up_after_retry_cap(window_config: &WindowConfig) {
    let events = Arc::new(Mutex::new(Vec::new()));
    let platform = HeadlessPlatform::new();
    let services = ServicesBridge::new_headless(Some(platform.waker()));
    let app = CleverApp::new_static(160, 120, 1.0, false).expect("new_static");
    let renderer = FailingSurfaceLostRenderer {
        id: 1,
        resize_fails: false,
        events: Arc::clone(&events),
    };
    let options = AppHostOptions {
        offscreen_render: false,
        ..AppHostOptions::default()
    };
    let mut host = AppHost::new(platform, window_config, app, renderer, services, options)
        .expect("AppHost::new");

    host.request_frame();
    let mut failed_at: Option<u32> = None;
    let mut error_message = String::new();
    for attempt in 1..=10u32 {
        match host.pump_headless_frame() {
            Ok(_) => {}
            Err(error) => {
                failed_at = Some(attempt);
                error_message = error.to_string();
                break;
            }
        }
    }
    assert_eq!(
        failed_at,
        Some(MAX_SURFACE_LOST_RETRIES + 1),
        "persistent SurfaceLost must fail right after retry cap"
    );
    assert!(
        error_message.contains("simulated persistent surface lost"),
        "unexpected error: {error_message}"
    );
    assert!(host.should_quit());
    host.shutdown();
}

// Part B: Lazy renderer factory at same surface size drops the old renderer BEFORE creating
// the replacement on every recovery attempt, and still fails cleanly after the retry cap.
fn assert_factory_drops_old_renderer_before_creating_next(window_config: &WindowConfig) {
    let events = Arc::new(Mutex::new(Vec::new()));
    let events_factory = Arc::clone(&events);
    let next_id = Arc::new(Mutex::new(0usize));
    let next_id_factory = Arc::clone(&next_id);

    let platform = HeadlessPlatform::new();
    let services = ServicesBridge::new_headless(Some(platform.waker()));
    let app = CleverApp::new_static(160, 120, 1.0, false).expect("new_static");
    let options = AppHostOptions {
        offscreen_render: false,
        ..AppHostOptions::default()
    };

    let mut host = AppHost::new_lazy_renderer(
        platform,
        window_config,
        app,
        Box::new(move |_handle, _size| {
            let mut id_guard = next_id_factory.lock().expect("id lock");
            *id_guard += 1;
            let id = *id_guard;
            events_factory
                .lock()
                .expect("events lock")
                .push(("create", id));
            Ok(FailingSurfaceLostRenderer {
                id,
                resize_fails: false,
                events: Arc::clone(&events_factory),
            })
        }),
        services,
        options,
    )
    .expect("AppHost::new_lazy_renderer");

    host.request_frame();
    let mut failed_at: Option<u32> = None;
    for attempt in 1..=10u32 {
        if host.pump_headless_frame().is_err() {
            failed_at = Some(attempt);
            break;
        }
    }
    assert_eq!(failed_at, Some(MAX_SURFACE_LOST_RETRIES + 1));

    let log = events.lock().expect("events lock").clone();
    // Verify strict safe destruction order: old renderer `k` is dropped BEFORE `k + 1` is created.
    for k in 1..=(MAX_SURFACE_LOST_RETRIES as usize) {
        let drop_position = log
            .iter()
            .position(|&event| event == ("drop", k))
            .expect("old renderer must be dropped");
        let next_create_position = log
            .iter()
            .position(|&event| event == ("create", k + 1))
            .expect("replacement renderer must be created");
        assert!(
            drop_position < next_create_position,
            "renderer {k} must drop before renderer {} is created; log={log:?}",
            k + 1
        );
    }
    host.shutdown();
}

// Part C: resize() error without a factory must NOT be discarded.
fn assert_resize_error_without_factory_propagates(window_config: &WindowConfig) {
    let events = Arc::new(Mutex::new(Vec::new()));
    let platform = HeadlessPlatform::new();
    let services = ServicesBridge::new_headless(Some(platform.waker()));
    let app = CleverApp::new_static(160, 120, 1.0, false).expect("new_static");
    let renderer = FailingSurfaceLostRenderer {
        id: 1,
        resize_fails: true,
        events,
    };
    let options = AppHostOptions {
        offscreen_render: false,
        ..AppHostOptions::default()
    };
    let mut host = AppHost::new(platform, window_config, app, renderer, services, options)
        .expect("AppHost::new");

    host.request_frame();
    let error = host
        .pump_headless_frame()
        .expect_err("resize failure must propagate immediately");
    assert!(
        error.to_string().contains("simulated resize error"),
        "expected resize error to propagate, got: {error}"
    );
    host.shutdown();
}

struct TrackingRenderer {
    identifier: usize,
    events: Arc<Mutex<Vec<(&'static str, usize)>>>,
}

impl Drop for TrackingRenderer {
    fn drop(&mut self) {
        self.events
            .lock()
            .expect("events lock")
            .push(("drop", self.identifier));
    }
}

impl Renderer for TrackingRenderer {
    fn max_texture_size(&self) -> u32 {
        4096
    }

    fn resize(&mut self, _size: SurfaceSize) -> Result<(), PlatformError> {
        Ok(())
    }

    fn render(&mut self, _scene: &SceneData, _clear_rgba: [f32; 4]) -> Result<(), PlatformError> {
        self.events
            .lock()
            .expect("events lock")
            .push(("render", self.identifier));
        Ok(())
    }

    fn render_to_pixels(
        &mut self,
        _scene: &SceneData,
        _size: SurfaceSize,
        _clear_rgba: [f32; 4],
        _output_rgba_premultiplied: &mut [u8],
    ) -> Result<(), PlatformError> {
        Ok(())
    }

    fn create_texture(
        &mut self,
        _size: SurfaceSize,
        _format: TextureFormat,
        _mipmapped: bool,
    ) -> Result<TextureId, PlatformError> {
        Ok(TextureId(1))
    }

    fn update_texture(
        &mut self,
        _id: TextureId,
        _x: u32,
        _y: u32,
        _width: u32,
        _height: u32,
        _data: &[u8],
    ) -> Result<(), PlatformError> {
        Ok(())
    }

    fn destroy_texture(&mut self, _id: TextureId) -> Result<(), PlatformError> {
        Ok(())
    }
}

#[test]
fn renderer_reset_synchronously_drops_lazy_renderer_and_recreates_on_next_frame() {
    let events: Arc<Mutex<Vec<(&'static str, usize)>>> = Arc::new(Mutex::new(Vec::new()));
    let next_identifier = Arc::new(Mutex::new(0usize));
    let platform = HeadlessPlatform::new();
    let services = ServicesBridge::new_headless(Some(platform.waker()));
    let app = CleverApp::new_static(160, 120, 1.0, false).expect("new_static");
    let window_config = WindowConfig {
        title: String::from("RendererReset Safety"),
        size: SurfaceSize {
            width: 160,
            height: 120,
        },
        ..WindowConfig::default()
    };
    let options = AppHostOptions {
        offscreen_render: false,
        ..AppHostOptions::default()
    };

    let events_for_factory = Arc::clone(&events);
    let next_identifier_for_factory = Arc::clone(&next_identifier);
    let mut host = AppHost::new_lazy_renderer(
        platform,
        &window_config,
        app,
        Box::new(move |_handle, _size| {
            let mut counter = next_identifier_for_factory.lock().expect("counter lock");
            *counter += 1;
            let identifier = *counter;
            events_for_factory
                .lock()
                .expect("events lock")
                .push(("create", identifier));
            Ok(TrackingRenderer {
                identifier,
                events: Arc::clone(&events_for_factory),
            })
        }),
        services,
        options,
    )
    .expect("AppHost::new_lazy_renderer");

    let window_id = host.window_id();
    host.request_frame();
    host.pump_headless_frame().expect("first frame");
    assert_eq!(
        events.lock().expect("events lock").as_slice(),
        &[("create", 1), ("render", 1)]
    );

    // Injecting RendererReset (matching Android surfaceDestroyed) must drop renderer 1
    // synchronously inside the event callback before inject_event returns!
    host.platform_mut()
        .inject_event(window_id, WindowEvent::RendererReset)
        .expect("inject RendererReset");
    assert_eq!(
        events.lock().expect("events lock").as_slice(),
        &[("create", 1), ("render", 1), ("drop", 1)],
        "renderer must be dropped synchronously inside WindowEvent::RendererReset"
    );

    // Next frame lazily constructs renderer 2 cleanly.
    host.pump_headless_frame()
        .expect("second frame after reset");
    assert_eq!(
        events.lock().expect("events lock").as_slice(),
        &[
            ("create", 1),
            ("render", 1),
            ("drop", 1),
            ("create", 2),
            ("render", 2),
        ]
    );

    host.shutdown();
    assert_eq!(
        events.lock().expect("events lock").last().copied(),
        Some(("drop", 2))
    );
}
