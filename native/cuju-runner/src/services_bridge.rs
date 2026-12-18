//! Bridge integrating native platform services (typography, image decoding, accessibility,
//! appearance watching, async `EffectExecutor`, KV storage, assets, multi-window tracking,
//! and shortcuts) with `AppHost` across Linux, Windows, macOS, Android, and iOS.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::thread;

#[cfg(target_os = "android")]
use cuju_android::{AndroidAccessibilityBridge, AndroidImageDecoder, AndroidTextSystem};
#[cfg(target_os = "ios")]
use cuju_ios::{CoreTextSystem, ImageIoDecoder, IosAccessibilityBridge};
#[cfg(target_os = "macos")]
use cuju_macos::{CoreTextSystem, ImageIoDecoder, MacAccessibilityBridge};
use cuju_platform::{
    A11yDiffOp, AccessibilityBridge, AssetError, AssetSource, ChildWindowSpec, CodecError,
    DecodedImage, EffectCmd, EffectEvent, EffectExecutor, GlyphBitmap, ImageDecodeKind,
    ImageDecoder, InputEvent, KeyModifiers, KvStorage, PlatformError, PlatformWaker, ShapedGlyph,
    ShortcutPlatformKind, StorageError, SystemAppearance, TextMetrics, TextSystem,
    decode_effect_batch, normalize_primary_shortcut, shortcut_matches,
};
#[cfg(any(target_os = "android", target_os = "ios"))]
use cuju_services::UrlLauncher;
use cuju_services::{
    AssetManager, DEFAULT_ASSET_CACHE_BUDGET_BYTES, DirAssetSource, FileKvStorage, FontFamilies,
    MemoryKvStorage, MockEffectExecutor, NativeEffectExecutor, NativeEffectExecutorConfig,
    NotificationSender,
};
#[cfg(target_os = "linux")]
use cuju_services::{
    DesktopFonts, FileDialogMode, FileDialogRequest, LinuxAccessibilityBridge, LinuxImageDecoder,
    LinuxTextSystem, PortalChange, PortalFileChooser, PortalSettings, PortalSettingsWatcher,
};
use cuju_testing::MonospaceTextSystem;
#[cfg(target_os = "windows")]
use cuju_windows::{DirectWriteTextSystem, WicImageDecoder, Win32AccessibilityBridge};

#[cfg(target_os = "linux")]
type PlatformImageDecoder = LinuxImageDecoder;
#[cfg(target_os = "windows")]
type PlatformImageDecoder = WicImageDecoder;
#[cfg(target_os = "macos")]
type PlatformImageDecoder = ImageIoDecoder;
#[cfg(target_os = "android")]
type PlatformImageDecoder = AndroidImageDecoder;
#[cfg(target_os = "ios")]
type PlatformImageDecoder = ImageIoDecoder;
#[cfg(not(any(
    target_os = "linux",
    target_os = "windows",
    target_os = "macos",
    target_os = "android",
    target_os = "ios"
)))]
type PlatformImageDecoder = cuju_services::LinuxImageDecoder;

#[cfg(target_os = "linux")]
pub type PlatformAccessibilityBridge = LinuxAccessibilityBridge;
#[cfg(target_os = "windows")]
pub type PlatformAccessibilityBridge = Win32AccessibilityBridge;
#[cfg(target_os = "macos")]
pub type PlatformAccessibilityBridge = MacAccessibilityBridge;
#[cfg(target_os = "android")]
pub type PlatformAccessibilityBridge = AndroidAccessibilityBridge;
#[cfg(target_os = "ios")]
pub type PlatformAccessibilityBridge = IosAccessibilityBridge;
#[cfg(not(any(
    target_os = "linux",
    target_os = "windows",
    target_os = "macos",
    target_os = "android",
    target_os = "ios"
)))]
pub type PlatformAccessibilityBridge = cuju_services::LinuxAccessibilityBridge;

#[cfg(target_os = "android")]
mod android_log {
    use std::ffi::{CString, c_char, c_int};

    const ANDROID_LOG_WARN: c_int = 5;

    #[link(name = "log")]
    unsafe extern "C" {
        fn __android_log_write(priority: c_int, tag: *const c_char, text: *const c_char) -> c_int;
    }

    pub(super) fn warn(message: &str) {
        let sanitized = if message.contains('\0') {
            message.replace('\0', " ")
        } else {
            message.to_owned()
        };
        if let Ok(c_message) = CString::new(sanitized) {
            // Safety: `c"cuju-runner"` and `c_message` are valid NUL-terminated C strings.
            unsafe {
                __android_log_write(
                    ANDROID_LOG_WARN,
                    c"cuju-runner".as_ptr(),
                    c_message.as_ptr(),
                );
            }
        }
    }
}

/// Logs a warning to Android logcat (`ANDROID_LOG_WARN`, tag `"cuju-runner"`) on Android,
/// or to stderr on all other platforms.
pub(crate) fn log_warning(message: &str) {
    #[cfg(target_os = "android")]
    {
        android_log::warn(message);
    }
    #[cfg(not(target_os = "android"))]
    {
        eprintln!("cuju-runner: warning: {message}");
    }
}

/// Android external URL launcher delegating to `AndroidPlatform`'s active JNI Activity.
#[cfg(target_os = "android")]
#[derive(Clone, Copy, Debug, Default)]
struct AndroidUrlLauncher;

#[cfg(target_os = "android")]
impl UrlLauncher for AndroidUrlLauncher {
    fn open_url(&self, url: &str) -> Result<(), String> {
        cuju_android::platform::open_url_via_active_activity(url).map_err(|error| error.to_string())
    }
}

/// iOS external URL launcher delegating to `UIApplication.sharedApplication.openURL:options:completionHandler:`
/// on the main GCD queue.
#[cfg(target_os = "ios")]
#[derive(Clone, Copy, Debug, Default)]
struct IosUrlLauncher;

#[cfg(target_os = "ios")]
impl UrlLauncher for IosUrlLauncher {
    fn open_url(&self, url: &str) -> Result<(), String> {
        cuju_ios::open_url_on_main_thread(url).map_err(|error| error.to_string())
    }
}

/// Active typography backend with deterministic headless fallback.
enum ActiveTextSystem {
    #[cfg(target_os = "linux")]
    Linux(Box<LinuxTextSystem>),
    #[cfg(target_os = "windows")]
    DirectWrite(Box<DirectWriteTextSystem>),
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    CoreText(Box<CoreTextSystem>),
    #[cfg(target_os = "android")]
    Android(Box<AndroidTextSystem>),
    Monospace(MonospaceTextSystem),
}

/// Active effect executor (`NativeEffectExecutor` on native platforms, `MockEffectExecutor` in
/// headless mode).
enum ActiveEffectExecutor {
    Native(NativeEffectExecutor),
    Mock(MockEffectExecutor),
}

impl ActiveEffectExecutor {
    fn submit(&mut self, command: EffectCmd) {
        match self {
            Self::Native(executor) => executor.submit(command),
            Self::Mock(executor) => executor.submit(command),
        }
    }

    fn poll_events(&mut self) -> Vec<EffectEvent> {
        match self {
            Self::Native(executor) => executor.poll_events(),
            Self::Mock(executor) => executor.poll_events(),
        }
    }

    fn inject_event(&mut self, event: EffectEvent) {
        match self {
            Self::Native(executor) => executor.inject_event(event),
            Self::Mock(executor) => executor.inject_event(event),
        }
    }

    fn take_activation_token(&mut self) -> Option<String> {
        match self {
            Self::Native(executor) => executor.take_activation_token(),
            Self::Mock(_) => None,
        }
    }

    fn storage(&self) -> &dyn KvStorage {
        match self {
            Self::Native(executor) => executor.storage(),
            Self::Mock(executor) => executor.storage(),
        }
    }

    fn shutdown(&mut self) {
        if let Self::Native(executor) = self {
            executor.shutdown();
        }
    }
}

/// Parameters for decoding a raster or SVG image via [`ServicesBridge`].
#[derive(Clone, Debug)]
pub struct ImageDecodeRequest {
    pub request_id: u32,
    pub kind: u32,
    pub width_pixels: u32,
    pub height_pixels: u32,
    pub data: Vec<u8>,
}

impl ActiveTextSystem {
    fn for_mode(_headless: bool) -> Self {
        #[cfg(target_os = "linux")]
        {
            match LinuxTextSystem::new() {
                Ok(text_system) => Self::Linux(Box::new(text_system)),
                Err(error) => {
                    eprintln!(
                        "cuju-runner: warning: LinuxTextSystem unavailable ({error}); falling back to MonospaceTextSystem"
                    );
                    Self::Monospace(MonospaceTextSystem::new())
                }
            }
        }
        #[cfg(target_os = "windows")]
        {
            match DirectWriteTextSystem::new() {
                Ok(text_system) => Self::DirectWrite(Box::new(text_system)),
                Err(error) => {
                    eprintln!(
                        "cuju-runner: warning: DirectWriteTextSystem unavailable ({error}); falling back to MonospaceTextSystem"
                    );
                    Self::Monospace(MonospaceTextSystem::new())
                }
            }
        }
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        {
            match CoreTextSystem::new() {
                Ok(text_system) => Self::CoreText(Box::new(text_system)),
                Err(error) => {
                    eprintln!(
                        "cuju-runner: warning: CoreTextSystem unavailable ({error}); falling back to MonospaceTextSystem"
                    );
                    Self::Monospace(MonospaceTextSystem::new())
                }
            }
        }
        #[cfg(target_os = "android")]
        {
            match AndroidTextSystem::new() {
                Ok(text_system) => Self::Android(Box::new(text_system)),
                Err(error) => {
                    log_warning(&format!(
                        "AndroidTextSystem unavailable ({error}); falling back to MonospaceTextSystem"
                    ));
                    Self::Monospace(MonospaceTextSystem::new())
                }
            }
        }
        #[cfg(not(any(
            target_os = "linux",
            target_os = "windows",
            target_os = "macos",
            target_os = "android",
            target_os = "ios"
        )))]
        {
            Self::Monospace(MonospaceTextSystem::new())
        }
    }
}

fn new_headless_accessibility_bridge(
    waker: Option<Arc<dyn PlatformWaker>>,
) -> PlatformAccessibilityBridge {
    #[cfg(target_os = "linux")]
    {
        LinuxAccessibilityBridge::new_headless(waker)
    }
    #[cfg(any(
        target_os = "windows",
        target_os = "macos",
        target_os = "android",
        target_os = "ios"
    ))]
    {
        PlatformAccessibilityBridge::new(waker)
    }
    #[cfg(not(any(
        target_os = "linux",
        target_os = "windows",
        target_os = "macos",
        target_os = "android",
        target_os = "ios"
    )))]
    {
        cuju_services::LinuxAccessibilityBridge::new_headless(waker)
    }
}

fn new_native_accessibility_bridge(waker: Arc<dyn PlatformWaker>) -> PlatformAccessibilityBridge {
    #[cfg(target_os = "linux")]
    {
        LinuxAccessibilityBridge::new_unix(Some(waker))
    }
    #[cfg(any(
        target_os = "windows",
        target_os = "macos",
        target_os = "android",
        target_os = "ios"
    ))]
    {
        PlatformAccessibilityBridge::new(Some(waker))
    }
    #[cfg(not(any(
        target_os = "linux",
        target_os = "windows",
        target_os = "macos",
        target_os = "android",
        target_os = "ios"
    )))]
    {
        cuju_services::LinuxAccessibilityBridge::new_headless(Some(waker))
    }
}

fn build_native_effect_executor(
    app_id: &str,
    app_name: &str,
    storage_directory: Option<&Path>,
    waker: Arc<dyn PlatformWaker>,
) -> NativeEffectExecutor {
    let storage: Box<dyn KvStorage + Send> = match storage_directory {
        Some(directory) => match FileKvStorage::for_app_in(directory, app_id) {
            Ok(store) => Box::new(store),
            Err(error) => {
                log_warning(&format!(
                    "FileKvStorage unavailable in {} ({error}); using MemoryKvStorage",
                    directory.display()
                ));
                Box::new(MemoryKvStorage::new())
            }
        },
        None => {
            #[cfg(target_os = "android")]
            {
                log_warning(
                    "RunnerConfig::storage_directory is None on Android (supply Context.getFilesDir() for persistent FileKvStorage); using MemoryKvStorage",
                );
                Box::new(MemoryKvStorage::new())
            }
            #[cfg(not(target_os = "android"))]
            {
                match FileKvStorage::for_app(app_id) {
                    Ok(store) => Box::new(store),
                    Err(error) => {
                        log_warning(&format!(
                            "FileKvStorage unavailable ({error}); using MemoryKvStorage"
                        ));
                        Box::new(MemoryKvStorage::new())
                    }
                }
            }
        }
    };

    #[cfg(target_os = "android")]
    let config = NativeEffectExecutorConfig {
        storage,
        waker: Some(waker),
        url_launcher: Arc::new(AndroidUrlLauncher),
        notification_sender: NotificationSender {
            app_name: app_name.to_owned(),
            app_id: app_id.to_owned(),
        },
        ..NativeEffectExecutorConfig::default()
    };

    #[cfg(target_os = "ios")]
    let config = NativeEffectExecutorConfig {
        storage,
        waker: Some(waker),
        url_launcher: Arc::new(IosUrlLauncher),
        notification_sender: NotificationSender {
            app_name: app_name.to_owned(),
            app_id: app_id.to_owned(),
        },
        ..NativeEffectExecutorConfig::default()
    };

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    let config = NativeEffectExecutorConfig {
        storage,
        waker: Some(waker),
        notification_sender: NotificationSender {
            app_name: app_name.to_owned(),
            app_id: app_id.to_owned(),
        },
        ..NativeEffectExecutorConfig::default()
    };

    NativeEffectExecutor::with_config(config)
}

/// Aggregates platform services (typography, image decoding, accessibility, appearance watching,
/// async `EffectExecutor`, KV storage, LRU `AssetManager`, multi-window child tracking, and
/// cross-platform shortcut normalization) with clean headless fallbacks and deterministic
/// background thread shutdown.
pub struct ServicesBridge {
    headless: bool,
    text_system: ActiveTextSystem,
    #[cfg(target_os = "linux")]
    desktop_fonts: DesktopFonts,
    image_decoder: Arc<PlatformImageDecoder>,
    accessibility: PlatformAccessibilityBridge,
    #[cfg(target_os = "linux")]
    appearance_watcher: Option<PortalSettingsWatcher>,
    effects: ActiveEffectExecutor,
    assets: AssetManager<Box<dyn AssetSource + Send + Sync>>,
    child_windows: BTreeMap<u64, ChildWindowSpec>,
    shortcut_platform: ShortcutPlatformKind,
}

impl ServicesBridge {
    /// Creates a services bridge for headless execution (no OS background watchers, deterministic
    /// [`MockEffectExecutor`] + [`MemoryKvStorage`]).
    pub fn new_headless(waker: Option<Arc<dyn PlatformWaker>>) -> Self {
        let mock_executor =
            MockEffectExecutor::with_storage(Box::new(MemoryKvStorage::new()), waker.clone());
        let asset_source: Box<dyn AssetSource + Send + Sync> =
            Box::new(DirAssetSource::new("assets"));
        Self {
            headless: true,
            text_system: ActiveTextSystem::for_mode(true),
            #[cfg(target_os = "linux")]
            desktop_fonts: DesktopFonts::detect(),
            image_decoder: Arc::new(PlatformImageDecoder::new()),
            accessibility: new_headless_accessibility_bridge(waker),
            #[cfg(target_os = "linux")]
            appearance_watcher: None,
            effects: ActiveEffectExecutor::Mock(mock_executor),
            assets: AssetManager::new(asset_source, DEFAULT_ASSET_CACHE_BUDGET_BYTES),
            child_windows: BTreeMap::new(),
            shortcut_platform: ShortcutPlatformKind::current(),
        }
    }

    /// Creates a services bridge for live Linux Wayland desktop execution, optionally starting the
    /// XDG Portal settings watcher, AT-SPI accessibility adapter, and native effect executor.
    /// `app_id` names the app's own key-value store; notifications show `app_name`.
    #[cfg(target_os = "linux")]
    pub fn new_desktop<F>(
        app_id: &str,
        app_name: &str,
        waker: Arc<dyn PlatformWaker>,
        on_portal_change: F,
    ) -> Self
    where
        F: Fn(PortalChange) + Send + Sync + 'static,
    {
        Self::new_desktop_with_storage(app_id, app_name, None, waker, on_portal_change)
    }

    /// Creates a services bridge for live Linux Wayland desktop execution with an optional explicit
    /// base directory for persistent [`FileKvStorage`].
    #[cfg(target_os = "linux")]
    pub fn new_desktop_with_storage<F>(
        app_id: &str,
        app_name: &str,
        storage_directory: Option<&Path>,
        waker: Arc<dyn PlatformWaker>,
        on_portal_change: F,
    ) -> Self
    where
        F: Fn(PortalChange) + Send + Sync + 'static,
    {
        let appearance_watcher = match PortalSettings::watch(
            on_portal_change,
            Some(Arc::clone(&waker)),
        ) {
            Ok(watcher) => Some(watcher),
            Err(error) => {
                eprintln!(
                    "cuju-runner: warning: PortalSettingsWatcher unavailable ({error}); live theme updates disabled"
                );
                None
            }
        };

        let native_executor =
            build_native_effect_executor(app_id, app_name, storage_directory, Arc::clone(&waker));
        let asset_source: Box<dyn AssetSource + Send + Sync> =
            Box::new(DirAssetSource::new("assets"));

        Self {
            headless: false,
            text_system: ActiveTextSystem::for_mode(false),
            desktop_fonts: DesktopFonts::detect(),
            image_decoder: Arc::new(PlatformImageDecoder::new()),
            accessibility: new_native_accessibility_bridge(waker),
            appearance_watcher,
            effects: ActiveEffectExecutor::Native(native_executor),
            assets: AssetManager::new(asset_source, DEFAULT_ASSET_CACHE_BUDGET_BYTES),
            child_windows: BTreeMap::new(),
            shortcut_platform: ShortcutPlatformKind::current(),
        }
    }

    /// Creates a services bridge for live native execution on the current target OS without
    /// Linux-specific XDG Portal watcher callbacks.
    ///
    /// On Android, prefer [`Self::new_native_with_storage`] passing `Context.getFilesDir()` so
    /// key-value storage persists across process restarts.
    pub fn new_native(app_id: &str, app_name: &str, waker: Arc<dyn PlatformWaker>) -> Self {
        Self::new_native_with_storage(app_id, app_name, None, waker)
    }

    /// Creates a services bridge for live native execution on the current target OS, opening
    /// persistent [`FileKvStorage`] under `storage_directory` when supplied (e.g. Android
    /// `Context.getFilesDir()` or iOS Application Support) or the platform default directory
    /// otherwise.
    pub fn new_native_with_storage(
        app_id: &str,
        app_name: &str,
        storage_directory: Option<&Path>,
        waker: Arc<dyn PlatformWaker>,
    ) -> Self {
        let native_executor =
            build_native_effect_executor(app_id, app_name, storage_directory, Arc::clone(&waker));
        let asset_source: Box<dyn AssetSource + Send + Sync> =
            Box::new(DirAssetSource::new("assets"));

        Self {
            headless: false,
            text_system: ActiveTextSystem::for_mode(false),
            #[cfg(target_os = "linux")]
            desktop_fonts: DesktopFonts::detect(),
            image_decoder: Arc::new(PlatformImageDecoder::new()),
            accessibility: new_native_accessibility_bridge(waker),
            #[cfg(target_os = "linux")]
            appearance_watcher: None,
            effects: ActiveEffectExecutor::Native(native_executor),
            assets: AssetManager::new(asset_source, DEFAULT_ASSET_CACHE_BUDGET_BYTES),
            child_windows: BTreeMap::new(),
            shortcut_platform: ShortcutPlatformKind::current(),
        }
    }

    /// Returns the most recently observed system appearance from the active platform watcher or
    /// system settings query, if available.
    pub fn watched_appearance(&self) -> Option<SystemAppearance> {
        #[cfg(target_os = "linux")]
        {
            self.appearance_watcher
                .as_ref()
                .map(PortalSettingsWatcher::current)
        }
        #[cfg(target_os = "windows")]
        {
            if self.headless {
                None
            } else {
                Some(cuju_windows::platform::read_system_appearance())
            }
        }
        #[cfg(target_os = "macos")]
        {
            if self.headless {
                None
            } else {
                Some(cuju_macos::read_system_appearance())
            }
        }
        #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
        {
            None
        }
    }

    /// The desktop's current UI and monospace font families; `None` where the platform font stack
    /// decides natively.
    pub fn desktop_font_families(&self) -> FontFamilies {
        #[cfg(target_os = "linux")]
        {
            let portal = self
                .appearance_watcher
                .as_ref()
                .map(PortalSettingsWatcher::fonts)
                .unwrap_or_default();
            self.desktop_fonts
                .resolve(&portal, &|family| match &self.text_system {
                    ActiveTextSystem::Linux(text_system) => text_system.has_family(family),
                    ActiveTextSystem::Monospace(_) => false,
                })
        }
        #[cfg(not(target_os = "linux"))]
        {
            FontFamilies::default()
        }
    }

    /// Returns `true` when operating in headless mode.
    pub const fn is_headless(&self) -> bool {
        self.headless
    }

    /// Returns `true` when backed by `LinuxTextSystem` rather than `MonospaceTextSystem`.
    pub const fn uses_linux_text_system(&self) -> bool {
        #[cfg(target_os = "linux")]
        {
            matches!(self.text_system, ActiveTextSystem::Linux(_))
        }
        #[cfg(not(target_os = "linux"))]
        {
            false
        }
    }

    /// Applies a decoded batch of [`A11yDiffOp`] updates to the accessibility bridge.
    pub fn apply_a11y_diff(&mut self, operations: &[A11yDiffOp]) -> Result<(), PlatformError> {
        if operations.is_empty() {
            return Ok(());
        }
        self.accessibility.apply_diff(operations)
    }

    /// Drains pending assistive-technology [`InputEvent::A11yAction`] events.
    pub fn poll_a11y_actions(&mut self) -> Vec<InputEvent> {
        self.accessibility.poll_actions()
    }

    /// Updates window focus state on the accessibility adapter.
    pub fn set_window_focused(&mut self, focused: bool) {
        self.accessibility.set_window_focused(focused);
    }

    /// Exposes the underlying platform accessibility bridge for inspection in tests.
    pub fn accessibility(&self) -> &PlatformAccessibilityBridge {
        &self.accessibility
    }

    /// Dispatches a file chooser request.
    ///
    /// In Linux desktop mode, invokes [`PortalFileChooser::open_async`] on a background thread and
    /// posts the resulting [`InputEvent::FileDialogResult`] back via `waker`. In headless mode (or
    /// on platforms without an async file chooser wired yet), delivers an immediate cancelled result.
    pub fn open_file_dialog<F>(
        &self,
        request_id: u32,
        mode: u32,
        title: String,
        waker: Arc<dyn PlatformWaker>,
        on_result: F,
    ) -> Result<(), PlatformError>
    where
        F: FnOnce(InputEvent) + Send + 'static,
    {
        #[cfg(target_os = "linux")]
        if !self.headless {
            let request = FileDialogRequest {
                request_id,
                mode: FileDialogMode::from_wire(mode),
                title,
                parent_window: String::new(),
                current_name: None,
                current_folder: None,
            };
            return PortalFileChooser::open_async(request, on_result, waker);
        }

        let _ = (mode, title);
        let cancelled = InputEvent::FileDialogResult {
            request_id,
            accepted: false,
            path: String::new(),
        };
        waker.post(Box::new(move || on_result(cancelled)))?;
        let _ = waker.wake();
        Ok(())
    }

    /// Decodes raster or SVG image bytes synchronously using the active platform [`ImageDecoder`].
    ///
    /// Wire `kind` conventions:
    /// - `1`: explicit SVG/SVGZ
    /// - `2`: explicit raster (PNG/JPEG/WebP/GIF)
    /// - `0` or other: auto-detect SVG/SVGZ vs raster
    pub fn decode_image_sync(
        &self,
        kind: u32,
        width_pixels: u32,
        height_pixels: u32,
        data: &[u8],
    ) -> Result<DecodedImage, PlatformError> {
        decode_image_with(
            self.image_decoder.as_ref(),
            kind,
            width_pixels,
            height_pixels,
            data,
        )
    }

    /// Spawns a worker thread to decode image/SVG bytes and delivers the result back onto the UI
    /// thread through `waker`.
    pub fn decode_image_async<F>(
        &self,
        request: ImageDecodeRequest,
        waker: Arc<dyn PlatformWaker>,
        on_decoded: F,
    ) -> Result<(), PlatformError>
    where
        F: FnOnce(u32, Result<DecodedImage, PlatformError>) + Send + 'static,
    {
        if self.headless {
            let decoded = self.decode_image_sync(
                request.kind,
                request.width_pixels,
                request.height_pixels,
                &request.data,
            );
            let request_id = request.request_id;
            waker.post(Box::new(move || on_decoded(request_id, decoded)))?;
            let _ = waker.wake();
            return Ok(());
        }

        let decoder = Arc::clone(&self.image_decoder);
        thread::Builder::new()
            .name(format!("cuju-img-decode-{}", request.request_id))
            .spawn(move || {
                let decoded = decode_image_with(
                    decoder.as_ref(),
                    request.kind,
                    request.width_pixels,
                    request.height_pixels,
                    &request.data,
                );
                let _ = waker.post(Box::new(move || on_decoded(request.request_id, decoded)));
                let _ = waker.wake();
            })
            .map_err(|error| {
                PlatformError::Backend(format!("failed to spawn image decode worker: {error}"))
            })?;
        Ok(())
    }

    /// Submits a single [`EffectCmd`], updating multi-window child tracking for
    /// `OpenWindow`/`CloseWindow` before forwarding to the active [`EffectExecutor`].
    pub fn submit_effect(&mut self, command: EffectCmd) {
        match &command {
            EffectCmd::OpenWindow {
                window_id,
                parent_window_id,
                width_pixels,
                height_pixels,
                modal,
                title,
                ..
            } => {
                self.child_windows.insert(
                    *window_id,
                    ChildWindowSpec {
                        window_id: *window_id,
                        parent_window_id: *parent_window_id,
                        title: title.clone(),
                        width_pixels: *width_pixels,
                        height_pixels: *height_pixels,
                        modal: *modal,
                    },
                );
            }
            EffectCmd::CloseWindow { window_id, .. } => {
                self.child_windows.remove(window_id);
            }
            _ => {}
        }
        self.effects.submit(command);
    }

    /// Submits a batch of [`EffectCmd`]s in order.
    pub fn submit_effect_batch(&mut self, commands: impl IntoIterator<Item = EffectCmd>) {
        for command in commands {
            self.submit_effect(command);
        }
    }

    /// Decodes a `CJEF` wire command batch and submits every command to the active executor.
    pub fn submit_effect_wire(&mut self, wire_bytes: &[u8]) -> Result<usize, CodecError> {
        let commands = decode_effect_batch(wire_bytes)?;
        let count = commands.len();
        self.submit_effect_batch(commands);
        Ok(count)
    }

    /// Drains all completed [`EffectEvent`]s ready for delivery on the next UI frame.
    pub fn poll_effect_events(&mut self) -> Vec<EffectEvent> {
        self.effects.poll_events()
    }

    /// A token that lets the window come to the front, after a click on a notification.
    pub fn take_activation_token(&mut self) -> Option<String> {
        self.effects.take_activation_token()
    }

    /// Forwards an OS file-drop gesture as an [`EffectEvent::FilesDropped`] event.
    pub fn inject_files_dropped<S: AsRef<str>>(&mut self, paths: &[S]) {
        self.effects
            .inject_event(EffectEvent::files_dropped_from_paths(0, paths));
    }

    /// Exposes the deterministic [`MockEffectExecutor`] mutably in headless mode.
    pub fn mock_effects_mut(&mut self) -> Option<&mut MockEffectExecutor> {
        match &mut self.effects {
            ActiveEffectExecutor::Mock(mock_executor) => Some(mock_executor),
            ActiveEffectExecutor::Native(_) => None,
        }
    }

    /// Reads a value directly from the bridge's attached [`KvStorage`].
    pub fn kv_get(&self, key: &str) -> Result<Option<Vec<u8>>, StorageError> {
        self.effects.storage().get(key)
    }

    /// Replaces the active [`AssetManager`] (e.g. to point at a project's `assets/` or embedded pack).
    pub fn set_asset_manager(&mut self, manager: AssetManager<Box<dyn AssetSource + Send + Sync>>) {
        self.assets = manager;
    }

    /// Exposes the active [`AssetManager`] immutably.
    pub fn assets(&self) -> &AssetManager<Box<dyn AssetSource + Send + Sync>> {
        &self.assets
    }

    /// Loads an asset by logical path through the LRU [`AssetManager`].
    pub fn load_asset(&mut self, logical_path: &str) -> Result<Arc<[u8]>, AssetError> {
        self.assets.get_or_load(logical_path)
    }

    /// Returns all currently open child windows tracked from `EffectCmd::OpenWindow`.
    pub fn open_child_windows(&self) -> Vec<ChildWindowSpec> {
        self.child_windows.values().cloned().collect()
    }

    /// Returns `true` when any currently open modal child window targets `parent_window_id`.
    pub fn has_modal_child_for(&self, parent_window_id: u64) -> bool {
        self.child_windows
            .values()
            .any(|window| window.modal && window.parent_window_id == parent_window_id)
    }

    /// Returns the active [`ShortcutPlatformKind`] used for `Primary` shortcut normalization.
    pub const fn shortcut_platform(&self) -> ShortcutPlatformKind {
        self.shortcut_platform
    }

    /// Overrides the [`ShortcutPlatformKind`] (useful for cross-platform shortcut tests).
    pub fn set_shortcut_platform(&mut self, platform: ShortcutPlatformKind) {
        self.shortcut_platform = platform;
    }

    /// Resolves abstract shortcut modifier bits (`SHORTCUT_PRIMARY`, etc.) for the active platform.
    pub const fn normalize_shortcut(&self, abstract_modifiers: u32) -> KeyModifiers {
        normalize_primary_shortcut(abstract_modifiers, self.shortcut_platform)
    }

    /// Checks whether a key event matches `(chord_key_code, abstract_modifiers)` on the active platform.
    pub const fn matches_shortcut(
        &self,
        chord_key_code: u32,
        abstract_modifiers: u32,
        event_key_code: u32,
        event_modifiers: KeyModifiers,
    ) -> bool {
        shortcut_matches(
            chord_key_code,
            abstract_modifiers,
            event_key_code,
            event_modifiers,
            self.shortcut_platform,
        )
    }

    /// Explicitly stops background service watchers and effect workers so threads join cleanly.
    pub fn shutdown(&mut self) {
        #[cfg(target_os = "linux")]
        if let Some(mut watcher) = self.appearance_watcher.take() {
            watcher.stop();
        }
        self.effects.shutdown();
    }
}

impl Drop for ServicesBridge {
    fn drop(&mut self) {
        self.shutdown();
    }
}

impl TextSystem for ServicesBridge {
    fn resolve_font(
        &mut self,
        family: &str,
        weight: u16,
        italic: bool,
    ) -> Result<u32, PlatformError> {
        match &mut self.text_system {
            #[cfg(target_os = "linux")]
            ActiveTextSystem::Linux(text_system) => {
                text_system.resolve_font(family, weight, italic)
            }
            #[cfg(target_os = "windows")]
            ActiveTextSystem::DirectWrite(text_system) => {
                text_system.resolve_font(family, weight, italic)
            }
            #[cfg(any(target_os = "macos", target_os = "ios"))]
            ActiveTextSystem::CoreText(text_system) => {
                text_system.resolve_font(family, weight, italic)
            }
            #[cfg(target_os = "android")]
            ActiveTextSystem::Android(text_system) => {
                text_system.resolve_font(family, weight, italic)
            }
            ActiveTextSystem::Monospace(text_system) => {
                text_system.resolve_font(family, weight, italic)
            }
        }
    }

    fn font_metrics(&self, font_id: u32, size_pixels: f32) -> Result<TextMetrics, PlatformError> {
        match &self.text_system {
            #[cfg(target_os = "linux")]
            ActiveTextSystem::Linux(text_system) => text_system.font_metrics(font_id, size_pixels),
            #[cfg(target_os = "windows")]
            ActiveTextSystem::DirectWrite(text_system) => {
                text_system.font_metrics(font_id, size_pixels)
            }
            #[cfg(any(target_os = "macos", target_os = "ios"))]
            ActiveTextSystem::CoreText(text_system) => {
                text_system.font_metrics(font_id, size_pixels)
            }
            #[cfg(target_os = "android")]
            ActiveTextSystem::Android(text_system) => {
                text_system.font_metrics(font_id, size_pixels)
            }
            ActiveTextSystem::Monospace(text_system) => {
                text_system.font_metrics(font_id, size_pixels)
            }
        }
    }

    fn shape_text(
        &mut self,
        font_id: u32,
        size_pixels: f32,
        text: &str,
    ) -> Result<Vec<ShapedGlyph>, PlatformError> {
        match &mut self.text_system {
            #[cfg(target_os = "linux")]
            ActiveTextSystem::Linux(text_system) => {
                text_system.shape_text(font_id, size_pixels, text)
            }
            #[cfg(target_os = "windows")]
            ActiveTextSystem::DirectWrite(text_system) => {
                text_system.shape_text(font_id, size_pixels, text)
            }
            #[cfg(any(target_os = "macos", target_os = "ios"))]
            ActiveTextSystem::CoreText(text_system) => {
                text_system.shape_text(font_id, size_pixels, text)
            }
            #[cfg(target_os = "android")]
            ActiveTextSystem::Android(text_system) => {
                text_system.shape_text(font_id, size_pixels, text)
            }
            ActiveTextSystem::Monospace(text_system) => {
                text_system.shape_text(font_id, size_pixels, text)
            }
        }
    }

    fn rasterize_glyph(
        &mut self,
        font_id: u32,
        size_pixels: f32,
        glyph_id: u32,
    ) -> Result<GlyphBitmap, PlatformError> {
        match &mut self.text_system {
            #[cfg(target_os = "linux")]
            ActiveTextSystem::Linux(text_system) => {
                text_system.rasterize_glyph(font_id, size_pixels, glyph_id)
            }
            #[cfg(target_os = "windows")]
            ActiveTextSystem::DirectWrite(text_system) => {
                text_system.rasterize_glyph(font_id, size_pixels, glyph_id)
            }
            #[cfg(any(target_os = "macos", target_os = "ios"))]
            ActiveTextSystem::CoreText(text_system) => {
                text_system.rasterize_glyph(font_id, size_pixels, glyph_id)
            }
            #[cfg(target_os = "android")]
            ActiveTextSystem::Android(text_system) => {
                text_system.rasterize_glyph(font_id, size_pixels, glyph_id)
            }
            ActiveTextSystem::Monospace(text_system) => {
                text_system.rasterize_glyph(font_id, size_pixels, glyph_id)
            }
        }
    }
}

fn decode_image_with<D: ImageDecoder>(
    decoder: &D,
    kind: u32,
    width_pixels: u32,
    height_pixels: u32,
    data: &[u8],
) -> Result<DecodedImage, PlatformError> {
    match ImageDecodeKind::from_u32(kind).unwrap_or(ImageDecodeKind::Auto) {
        ImageDecodeKind::Svg => decoder.decode_svg(data, width_pixels.max(1), height_pixels.max(1)),
        ImageDecodeKind::Raster => decoder.decode_raster(data),
        ImageDecodeKind::Auto => {
            if looks_like_svg(data) {
                decoder.decode_svg(data, width_pixels.max(1), height_pixels.max(1))
            } else {
                decoder.decode_raster(data)
            }
        }
    }
}

fn looks_like_svg(data: &[u8]) -> bool {
    if data.len() >= 2 && data[0] == 0x1F && data[1] == 0x8B {
        return true;
    }
    let trimmed = data
        .iter()
        .position(|byte| !byte.is_ascii_whitespace())
        .map_or(&[][..], |index| &data[index..]);
    trimmed.starts_with(b"<svg") || trimmed.starts_with(b"<?xml")
}
