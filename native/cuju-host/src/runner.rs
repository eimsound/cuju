//! Generic pull-driven backend runner owning `NativeCore`, `Platform`, and `AutoQuitGuard`.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use cuju_platform::{
    Platform, PlatformWaker, PlatformWindow, RenderMode, Renderer, SurfaceSize, SystemAppearance,
    WindowConfig,
};
use cuju_runner::{
    AutoQuitGuard, HostAsyncInbox, HostEngine, HostEngineConfig, HostEventBridge, HostWindow,
    RendererFactory, ServicesBridge, execute_deferred_platform_ops, with_forced_dark,
};
use cuju_testing::imaging::{write_png, write_ppm};

use crate::env_overrides::ResolvedEnvConfig;
use crate::native::NativeCore;

/// Generic backend runner holding `NativeCore` before `Platform` so drop order is always safe.
pub(super) struct BackendRunner<P: Platform, R: Renderer>
where
    P::Window: HostWindow,
{
    _auto_quit: Option<AutoQuitGuard>,
    pub(super) inner: Rc<RefCell<NativeCore<P::Window, R>>>,
    pub(super) platform: P,
}

impl<P: Platform, R: Renderer> BackendRunner<P, R>
where
    P::Window: HostWindow + 'static,
    R: 'static,
{
    #[allow(clippy::too_many_arguments)]
    pub(super) fn build(
        mut platform: P,
        waker: Arc<dyn PlatformWaker>,
        window_config: &WindowConfig,
        renderer: Option<R>,
        renderer_factory: Option<RendererFactory<R>>,
        services: ServicesBridge,
        environment_config: &ResolvedEnvConfig,
        desktop_appearance: SystemAppearance,
        offscreen_render: bool,
        auto_quit_inbox_holder: Option<&Arc<Mutex<Option<HostAsyncInbox>>>>,
    ) -> Result<Self, String> {
        let forced_dark = environment_config.dark_mode;
        let initial_appearance = with_forced_dark(desktop_appearance, forced_dark);
        let async_inbox = Arc::new(Mutex::new(VecDeque::new()));
        let reentrant_events = Arc::new(Mutex::new(VecDeque::new()));

        if let Some(holder) = auto_quit_inbox_holder
            && let Ok(mut guard) = holder.lock()
        {
            *guard = Some(Arc::clone(&async_inbox));
        }

        let engine = HostEngine::new(
            HostEngineConfig {
                base_render_mode: if environment_config.test_paint_sink {
                    RenderMode::PaintSink
                } else {
                    RenderMode::GpuScene
                },
                disable_memo: environment_config.disable_memoization,
                disable_patch: environment_config.disable_patch,
                offscreen_render,
                performance_hud: environment_config.performance_hud,
                initial_title: window_config.title.clone(),
                surface_size: window_config.size,
                scale_factor: environment_config.scale,
                title_bar: window_config.title_bar,
                resizable: window_config.resizable,
                window_state: window_config.state,
                initial_appearance,
                forced_dark,
                log_prefix: "cuju-host",
            },
            renderer,
            renderer_factory,
            services,
            Arc::clone(&waker),
            Arc::clone(&async_inbox),
            Arc::clone(&reentrant_events),
        );
        let core = Rc::new(RefCell::new(NativeCore::new(engine)));

        let bridge = Box::new(HostEventBridge::new(
            Rc::downgrade(&core),
            reentrant_events,
            Arc::clone(&waker),
        ));
        let mut window = platform
            .create_window(window_config, bridge)
            .map_err(|error| error.to_string())?;
        window.set_appearance(initial_appearance.dark);
        core.borrow_mut().engine.attach_window(window);

        let auto_quit = environment_config
            .auto_quit_milliseconds
            .and_then(|milliseconds| {
                AutoQuitGuard::spawn(
                    "cuju-host-auto-quit",
                    milliseconds,
                    Arc::clone(&async_inbox),
                    Arc::clone(&waker),
                )
                .ok()
            });

        Ok(Self {
            _auto_quit: auto_quit,
            inner: core,
            platform,
        })
    }

    pub(super) fn drain_async_and_deferred(&mut self) -> Result<(), String> {
        let (popups_to_close, operations, log_prefix) = {
            let mut core = self.inner.borrow_mut();
            core.drain_reentrant_events();
            core.engine.drain_async_messages();
            let (popups, operations) = core.engine.take_deferred_work();
            (popups, operations, core.engine.log_prefix())
        };

        let clipboard_inputs = execute_deferred_platform_ops(
            &mut self.platform,
            popups_to_close,
            operations,
            log_prefix,
        );
        if !clipboard_inputs.is_empty() {
            self.inner
                .borrow_mut()
                .engine
                .enqueue_inputs(clipboard_inputs);
        }

        if let Some(error) = self.inner.borrow().engine.fatal_error() {
            return Err(error.to_owned());
        }
        Ok(())
    }

    pub(super) fn present(&mut self, frame_bytes: &[u8]) -> Result<(), String> {
        self.drain_async_and_deferred()?;
        let result = self.inner.borrow_mut().present_frame(frame_bytes);
        if result.is_err() {
            let _ = self.drain_async_and_deferred();
            return result;
        }
        self.drain_async_and_deferred()?;
        Ok(())
    }

    pub(super) fn dump_screenshot_if_requested(&self, screenshot_path: Option<&Path>) {
        let Some(path) = screenshot_path else {
            return;
        };
        let core = self.inner.borrow();
        let Some((size, pixels)) = core.engine.last_pixels() else {
            return;
        };
        if size.width == 0 || size.height == 0 {
            return;
        }
        let is_ppm = path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("ppm"));
        let result = if is_ppm {
            write_ppm(path, size.width, size.height, pixels)
        } else {
            write_png(path, size.width, size.height, pixels)
        };
        if let Err(error) = result {
            eprintln!(
                "cuju-host: failed to write screenshot {}: {error}",
                path.display()
            );
        }
    }

    pub(super) fn headless_summary(&self) -> (u64, SurfaceSize, String) {
        let core = self.inner.borrow();
        let surface_size = core
            .engine
            .last_pixels()
            .map(|(size, _)| size)
            .filter(|size| size.width > 0 && size.height > 0)
            .unwrap_or_else(|| core.engine.surface_size());
        (
            core.engine.frames_rendered(),
            surface_size,
            core.engine.last_title().to_owned(),
        )
    }

    pub(super) fn shutdown(&mut self) {
        self._auto_quit = None;
        let resources = self.inner.borrow_mut().engine.begin_shutdown();
        resources.finish();
        self.platform.quit();
    }
}

impl<P: Platform, R: Renderer> Drop for BackendRunner<P, R>
where
    P::Window: HostWindow,
{
    fn drop(&mut self) {
        self._auto_quit = None;
        let resources = self.inner.borrow_mut().engine.begin_shutdown();
        resources.finish();
    }
}
