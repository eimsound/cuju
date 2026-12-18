//! XDG Desktop Portal integration (`org.freedesktop.portal.Settings` & `FileChooser`) via `zbus`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use cuju_platform::{InputEvent, PlatformError, PlatformWaker, SystemAppearance};
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Structure, Value};

use crate::desktop_fonts::{FontFamilies, pango_family};

const PORTAL_DEST: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const SETTINGS_IFACE: &str = "org.freedesktop.portal.Settings";
const FILE_CHOOSER_IFACE: &str = "org.freedesktop.portal.FileChooser";
const REQUEST_IFACE: &str = "org.freedesktop.portal.Request";

/// Standard XDG appearance namespace (`color-scheme`, `contrast`, `accent-color`).
pub const APPEARANCE_NAMESPACE: &str = "org.freedesktop.appearance";
/// How long startup waits for the portal; settings that come later are delivered as changes.
pub(crate) const STARTUP_TIMEOUT: Duration = Duration::from_millis(250);

/// GNOME desktop interface namespace (`enable-animations`, `font-name`, `monospace-font-name`).
pub const GNOME_INTERFACE_NAMESPACE: &str = "org.gnome.desktop.interface";
/// KDE global settings namespace (`AnimationDurationFactor`).
pub const KDE_GLOBALS_NAMESPACE: &str = "org.kde.kdeglobals.KDE";

/// Mutable state accumulator that converts XDG Portal settings into [`SystemAppearance`] and
/// [`FontFamilies`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PortalAppearanceState {
    dark: bool,
    high_contrast: bool,
    gnome_reduced_motion: bool,
    kde_reduced_motion: bool,
    accent_rgba8: u32,
    fonts: FontFamilies,
}

impl PortalAppearanceState {
    /// Returns the resolved [`SystemAppearance`] snapshot.
    pub fn to_appearance(&self) -> SystemAppearance {
        SystemAppearance {
            dark: self.dark,
            high_contrast: self.high_contrast,
            reduced_motion: self.gnome_reduced_motion || self.kde_reduced_motion,
            accent_rgba8: self.accent_rgba8,
        }
    }

    /// The `org.gnome.desktop.interface` font families.
    pub fn fonts(&self) -> &FontFamilies {
        &self.fonts
    }

    /// Applies one portal setting `(namespace, key, value)`.
    ///
    /// Returns `true` if the setting was recognized and updated the tracked state.
    pub fn apply_value(&mut self, namespace: &str, key: &str, value: &Value<'_>) -> bool {
        let inner = unwrap_nested_variant(value);
        match (namespace, key) {
            (APPEARANCE_NAMESPACE, "color-scheme") => {
                if let Some(code) = extract_u32(inner) {
                    // XDG spec: 0 = no preference, 1 = prefer dark, 2 = prefer light.
                    self.dark = code == 1;
                    return true;
                }
            }
            (APPEARANCE_NAMESPACE, "contrast") => {
                if let Some(code) = extract_u32(inner) {
                    // XDG spec: 0 = no preference, 1 = higher contrast.
                    self.high_contrast = code == 1;
                    return true;
                }
            }
            (APPEARANCE_NAMESPACE, "accent-color") => {
                if let Some((r, g, b)) = extract_rgb_f64_tuple(inner) {
                    self.accent_rgba8 = rgb_f64_to_rgba8(r, g, b);
                    return true;
                }
            }
            (GNOME_INTERFACE_NAMESPACE, "enable-animations") => {
                if let Value::Bool(enabled) = inner {
                    self.gnome_reduced_motion = !*enabled;
                    return true;
                }
            }
            (GNOME_INTERFACE_NAMESPACE, "font-name") => {
                if let Value::Str(description) = inner {
                    self.fonts.ui = pango_family(description);
                    return true;
                }
            }
            (GNOME_INTERFACE_NAMESPACE, "monospace-font-name") => {
                if let Value::Str(description) = inner {
                    self.fonts.monospace = pango_family(description);
                    return true;
                }
            }
            (KDE_GLOBALS_NAMESPACE, "AnimationDurationFactor") => {
                if let Some(factor) = extract_f64(inner) {
                    self.kde_reduced_motion = factor == 0.0;
                    return true;
                }
            }
            _ => {}
        }
        false
    }
}

/// Converts normalized sRGB `(r, g, b)` components in `[0.0, 1.0]` into packed `0xRRGGBBFF`.
///
/// Out-of-range or non-finite components denote "no accent color" (`0`), per XDG portal spec.
pub fn rgb_f64_to_rgba8(r: f64, g: f64, b: f64) -> u32 {
    if !r.is_finite()
        || !g.is_finite()
        || !b.is_finite()
        || !(0.0..=1.0).contains(&r)
        || !(0.0..=1.0).contains(&g)
        || !(0.0..=1.0).contains(&b)
    {
        return 0;
    }
    let red_byte = (r * 255.0).round().clamp(0.0, 255.0) as u32;
    let green_byte = (g * 255.0).round().clamp(0.0, 255.0) as u32;
    let blue_byte = (b * 255.0).round().clamp(0.0, 255.0) as u32;
    (red_byte << 24) | (green_byte << 16) | (blue_byte << 8) | 0xFF
}

fn unwrap_nested_variant<'a>(mut value: &'a Value<'a>) -> &'a Value<'a> {
    // Portal `Read` (v1) double-wraps values as `v(v(...))`; `ReadOne`/`SettingChanged` unwrap once.
    while let Value::Value(inner) = value {
        value = inner.as_ref();
    }
    value
}

fn extract_u32(value: &Value<'_>) -> Option<u32> {
    match value {
        Value::U32(number) => Some(*number),
        Value::I32(number) => u32::try_from(*number).ok(),
        Value::U64(number) => u32::try_from(*number).ok(),
        Value::U8(number) => Some(u32::from(*number)),
        _ => None,
    }
}

fn extract_f64(value: &Value<'_>) -> Option<f64> {
    match value {
        Value::F64(number) => Some(*number),
        Value::I32(number) => Some(f64::from(*number)),
        Value::U32(number) => Some(f64::from(*number)),
        Value::Str(string) => string.trim().parse::<f64>().ok(),
        _ => None,
    }
}

fn extract_rgb_f64_tuple(value: &Value<'_>) -> Option<(f64, f64, f64)> {
    let Value::Structure(structure) = value else {
        return None;
    };
    let fields = structure.fields();
    if fields.len() != 3 {
        return None;
    }
    let r = extract_f64(&fields[0])?;
    let g = extract_f64(&fields[1])?;
    let b = extract_f64(&fields[2])?;
    Some((r, g, b))
}

/// A desktop setting that changed while the application runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PortalChange {
    Appearance(SystemAppearance),
    Fonts,
}

/// Follows the appearance and font settings of `org.freedesktop.portal.Settings`.
pub struct PortalSettings;

impl PortalSettings {
    /// Reads the settings and subscribes to `SettingChanged`, on a background thread.
    ///
    /// Waits only briefly for the settings: those of a slow portal reach `on_change` once they
    /// come, and without a portal the defaults stay.
    pub fn watch<F>(
        on_change: F,
        waker: Option<Arc<dyn PlatformWaker>>,
    ) -> Result<PortalSettingsWatcher, PlatformError>
    where
        F: Fn(PortalChange) + Send + Sync + 'static,
    {
        Self::watch_connection(Connection::session, on_change, waker)
    }

    pub(crate) fn watch_connection<F>(
        connect: impl FnOnce() -> zbus::Result<Connection> + Send + 'static,
        on_change: F,
        waker: Option<Arc<dyn PlatformWaker>>,
    ) -> Result<PortalSettingsWatcher, PlatformError>
    where
        F: Fn(PortalChange) + Send + Sync + 'static,
    {
        let state = Arc::new(Mutex::new(PortalAppearanceState::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let connection = Arc::new(Mutex::new(None));
        let worker = SettingsWorker {
            state: Arc::clone(&state),
            stop: Arc::clone(&stop),
            connection: Arc::clone(&connection),
            publisher: ChangePublisher {
                on_change: Arc::new(on_change),
                waker,
            },
        };
        let (ready, startup) = mpsc::channel();
        let thread = thread::Builder::new()
            .name(String::from("cuju-portal-settings"))
            .spawn(move || {
                if let Ok(connection) = connect() {
                    worker.run(&connection, ready);
                }
            })
            .map_err(|error| {
                PlatformError::Backend(format!("failed to spawn portal settings watcher: {error}"))
            })?;
        let _ = startup.recv_timeout(STARTUP_TIMEOUT);

        Ok(PortalSettingsWatcher {
            state,
            stop,
            connection,
            thread: Some(thread),
        })
    }
}

/// The background thread's side of a [`PortalSettingsWatcher`].
struct SettingsWorker<F> {
    state: Arc<Mutex<PortalAppearanceState>>,
    stop: Arc<AtomicBool>,
    connection: Arc<Mutex<Option<Connection>>>,
    publisher: ChangePublisher<F>,
}

impl<F: Fn(PortalChange) + Send + Sync + 'static> SettingsWorker<F> {
    /// Reads the settings, reports them to `ready`, then follows their changes until stopped.
    fn run(self, connection: &Connection, ready: mpsc::Sender<()>) {
        {
            let Ok(mut shared) = self.connection.lock() else {
                return;
            };
            if self.stopped() {
                return;
            }
            *shared = Some(connection.clone());
        }
        let initial = read_settings(connection);
        if self.stopped() {
            return;
        }
        if let Ok(mut guard) = self.state.lock() {
            guard.clone_from(&initial);
        }
        if ready.send(()).is_err() {
            self.publisher
                .publish(&PortalAppearanceState::default(), &initial);
        }

        let Ok(proxy) = Proxy::new(connection, PORTAL_DEST, PORTAL_PATH, SETTINGS_IFACE) else {
            return;
        };
        let Ok(signals) = proxy.receive_signal("SettingChanged") else {
            return;
        };
        for message in signals {
            if self.stopped() {
                break;
            }
            let Ok((namespace, key, value)) =
                message.body().deserialize::<(String, String, OwnedValue)>()
            else {
                continue;
            };
            let (before, after) = {
                let Ok(mut guard) = self.state.lock() else {
                    break;
                };
                let before = guard.clone();
                guard.apply_value(&namespace, &key, &Value::from(value));
                (before, guard.clone())
            };
            self.publisher.publish(&before, &after);
        }
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }
}

/// Delivers changed settings to the watcher's callback, on the UI thread when there is a waker.
struct ChangePublisher<F> {
    on_change: Arc<F>,
    waker: Option<Arc<dyn PlatformWaker>>,
}

impl<F: Fn(PortalChange) + Send + Sync + 'static> ChangePublisher<F> {
    fn publish(&self, before: &PortalAppearanceState, after: &PortalAppearanceState) {
        let appearance = after.to_appearance();
        if appearance != before.to_appearance() {
            self.deliver(PortalChange::Appearance(appearance));
        }
        if after.fonts != before.fonts {
            self.deliver(PortalChange::Fonts);
        }
    }

    fn deliver(&self, change: PortalChange) {
        let Some(waker) = &self.waker else {
            (self.on_change)(change);
            return;
        };
        let on_change = Arc::clone(&self.on_change);
        let _ = waker.post(Box::new(move || on_change(change)));
        let _ = waker.wake();
    }
}

/// Active background subscription to `org.freedesktop.portal.Settings.SettingChanged`.
pub struct PortalSettingsWatcher {
    state: Arc<Mutex<PortalAppearanceState>>,
    stop: Arc<AtomicBool>,
    /// The worker's connection, once it has one.
    connection: Arc<Mutex<Option<Connection>>>,
    thread: Option<JoinHandle<()>>,
}

impl PortalSettingsWatcher {
    /// Returns the most recently observed [`SystemAppearance`].
    pub fn current(&self) -> SystemAppearance {
        self.state
            .lock()
            .map(|state| state.to_appearance())
            .unwrap_or_default()
    }

    /// Returns the most recently observed `org.gnome.desktop.interface` font families.
    pub fn fonts(&self) -> FontFamilies {
        self.state
            .lock()
            .map(|state| state.fonts().clone())
            .unwrap_or_default()
    }

    /// Stops the background thread: closing its D-Bus connection interrupts whatever it waits for,
    /// and one still connecting is left to exit by itself.
    pub fn stop(&mut self) {
        let connection = self.connection.lock().ok().and_then(|mut connection| {
            self.stop.store(true, Ordering::Release);
            connection.take()
        });
        let thread = self.thread.take();
        let Some(connection) = connection else {
            return;
        };
        let _ = connection.close();
        if let Some(thread) = thread
            && thread.thread().id() != thread::current().id()
        {
            let _ = thread.join();
        }
    }
}

impl Drop for PortalSettingsWatcher {
    fn drop(&mut self) {
        self.stop();
    }
}

fn read_settings(connection: &Connection) -> PortalAppearanceState {
    let mut state = PortalAppearanceState::default();
    let Ok(proxy) = Proxy::new(connection, PORTAL_DEST, PORTAL_PATH, SETTINGS_IFACE) else {
        return state;
    };

    let namespaces: &[&str] = &[
        APPEARANCE_NAMESPACE,
        GNOME_INTERFACE_NAMESPACE,
        KDE_GLOBALS_NAMESPACE,
    ];
    match proxy.call::<_, _, HashMap<String, HashMap<String, OwnedValue>>>(
        "ReadAll",
        &(namespaces,),
    ) {
        Ok(all) => {
            for (namespace, entries) in all {
                for (key, value) in entries {
                    state.apply_value(&namespace, &key, &Value::from(value));
                }
            }
        }
        Err(error) if is_unknown_method(&error) => read_each_setting(&proxy, &mut state),
        Err(_) => {}
    }
    state
}

fn is_unknown_method(error: &zbus::Error) -> bool {
    matches!(
        error,
        zbus::Error::MethodError(name, ..) if *name == "org.freedesktop.DBus.Error.UnknownMethod"
    )
}

/// Reads a portal without `ReadAll`, using `ReadOne` (Settings v2) or `Read` (v1).
fn read_each_setting(proxy: &Proxy<'_>, state: &mut PortalAppearanceState) {
    let settings = [
        (APPEARANCE_NAMESPACE, "color-scheme"),
        (APPEARANCE_NAMESPACE, "contrast"),
        (APPEARANCE_NAMESPACE, "accent-color"),
        (GNOME_INTERFACE_NAMESPACE, "enable-animations"),
        (GNOME_INTERFACE_NAMESPACE, "font-name"),
        (GNOME_INTERFACE_NAMESPACE, "monospace-font-name"),
        (KDE_GLOBALS_NAMESPACE, "AnimationDurationFactor"),
    ];
    let mut method = "ReadOne";
    for (namespace, key) in settings {
        let mut value = proxy.call::<_, _, OwnedValue>(method, &(namespace, key));
        if method == "ReadOne" && value.as_ref().is_err_and(is_unknown_method) {
            method = "Read";
            value = proxy.call(method, &(namespace, key));
        }
        if let Ok(value) = value {
            state.apply_value(namespace, key, &Value::from(value));
        }
    }
}

/// File chooser dialog mode corresponding to `PlatformCmd::OpenFileDialog { mode }`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FileDialogMode {
    #[default]
    OpenFile,
    OpenMultiple,
    OpenDirectory,
    SaveFile,
}

impl FileDialogMode {
    /// Converts the wire `u32` mode from `PlatformCmd::OpenFileDialog`.
    pub const fn from_wire(mode: u32) -> Self {
        match mode {
            0 => Self::OpenFile,
            1 => Self::OpenMultiple,
            2 => Self::OpenDirectory,
            3 => Self::SaveFile,
            _ => Self::OpenFile,
        }
    }
}

/// Parameters for an asynchronous XDG Portal FileChooser request.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileDialogRequest {
    pub request_id: u32,
    pub mode: FileDialogMode,
    pub title: String,
    /// Optional XDG foreign parent window identifier (e.g. `wayland:<handle>`), or empty string.
    pub parent_window: String,
    /// Optional suggested filename for `SaveFile`.
    pub current_name: Option<String>,
    /// Optional starting directory path.
    pub current_folder: Option<String>,
}

/// Asynchronous XDG Desktop Portal `org.freedesktop.portal.FileChooser` client.
pub struct PortalFileChooser;

impl PortalFileChooser {
    /// Opens a file/folder chooser dialog on a background thread and posts the resulting
    /// [`InputEvent::FileDialogResult`] back onto the UI thread through `waker`.
    pub fn open_async<F>(
        request: FileDialogRequest,
        on_result: F,
        waker: Arc<dyn PlatformWaker>,
    ) -> Result<(), PlatformError>
    where
        F: FnOnce(InputEvent) + Send + 'static,
    {
        thread::Builder::new()
            .name(format!("cuju-portal-filechooser-{}", request.request_id))
            .spawn(move || {
                let request_id = request.request_id;
                let event = match run_file_chooser_blocking(&request) {
                    Ok(Some(path)) => InputEvent::FileDialogResult {
                        request_id,
                        accepted: true,
                        path,
                    },
                    Ok(None) | Err(_) => InputEvent::FileDialogResult {
                        request_id,
                        accepted: false,
                        path: String::new(),
                    },
                };
                let _ = waker.post(Box::new(move || on_result(event)));
                let _ = waker.wake();
            })
            .map_err(|error| {
                PlatformError::Backend(format!(
                    "failed to spawn portal file chooser thread: {error}"
                ))
            })?;
        Ok(())
    }
}

fn next_handle_token() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(1);
    let sequence = COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("cuju_{}_{}", std::process::id(), sequence)
}

fn predicted_request_path(connection: &Connection, token: &str) -> Option<String> {
    let unique = connection.unique_name()?;
    let sender = unique.as_str().trim_start_matches(':').replace('.', "_");
    Some(format!(
        "/org/freedesktop/portal/desktop/request/{sender}/{token}"
    ))
}

/// `current_folder` as the NUL-terminated byte string the portal expects.
fn current_folder_bytes(request: &FileDialogRequest) -> Option<Vec<u8>> {
    request.current_folder.as_ref().and_then(|folder| {
        if folder.is_empty() {
            None
        } else {
            let mut bytes = folder.as_bytes().to_vec();
            bytes.push(0);
            Some(bytes)
        }
    })
}

fn chooser_options<'a>(
    request: &'a FileDialogRequest,
    token: &'a str,
    folder_null_terminated: Option<&'a [u8]>,
) -> HashMap<&'static str, Value<'a>> {
    let mut options: HashMap<&'static str, Value<'a>> = HashMap::new();
    options.insert("handle_token", Value::from(token));
    options.insert("modal", Value::from(true));
    match request.mode {
        FileDialogMode::OpenFile => {
            options.insert("multiple", Value::from(false));
        }
        FileDialogMode::OpenMultiple => {
            options.insert("multiple", Value::from(true));
        }
        FileDialogMode::OpenDirectory => {
            options.insert("directory", Value::from(true));
            options.insert("multiple", Value::from(false));
        }
        FileDialogMode::SaveFile => {}
    }
    if let Some(ref name) = request.current_name
        && !name.is_empty()
    {
        options.insert("current_name", Value::from(name.as_str()));
    }
    if let Some(bytes) = folder_null_terminated {
        options.insert("current_folder", Value::from(bytes));
    }
    options
}

/// First local path in the portal's `Response` signal; `None` when cancelled or empty.
fn chosen_path_from_response(
    signals: impl Iterator<Item = zbus::message::Message>,
) -> Result<Option<String>, PlatformError> {
    for message in signals {
        let Ok((response_code, results)) = message
            .body()
            .deserialize::<(u32, HashMap<String, OwnedValue>)>()
        else {
            continue;
        };
        if response_code != 0 {
            return Ok(None);
        }
        if let Some(uris_value) = results.get("uris")
            && let Ok(uris) = Vec::<String>::try_from(uris_value.clone())
        {
            for uri in uris {
                if let Some(path) = path_from_file_uri(&uri) {
                    return Ok(Some(path));
                }
            }
        }
        return Ok(None);
    }

    Ok(None)
}

fn run_file_chooser_blocking(request: &FileDialogRequest) -> Result<Option<String>, PlatformError> {
    let connection = Connection::session().map_err(|error| {
        PlatformError::Unsupported(format!("D-Bus session bus unavailable: {error}"))
    })?;
    let token = next_handle_token();
    let expected_path = predicted_request_path(&connection, &token).ok_or_else(|| {
        PlatformError::Backend(String::from("D-Bus connection missing unique name"))
    })?;

    // Subscribe to `Request.Response` before issuing `OpenFile`/`SaveFile` to prevent races.
    let request_proxy = Proxy::new(
        &connection,
        PORTAL_DEST,
        expected_path.as_str(),
        REQUEST_IFACE,
    )
    .map_err(|error| PlatformError::Backend(format!("portal Request proxy error: {error}")))?;
    let signals = request_proxy.receive_signal("Response").map_err(|error| {
        PlatformError::Backend(format!("portal Response subscription error: {error}"))
    })?;

    let chooser = Proxy::new(&connection, PORTAL_DEST, PORTAL_PATH, FILE_CHOOSER_IFACE)
        .map_err(|error| {
            PlatformError::Backend(format!("portal FileChooser proxy error: {error}"))
        })?;

    let folder_null_terminated = current_folder_bytes(request);
    let options = chooser_options(request, &token, folder_null_terminated.as_deref());

    let method = match request.mode {
        FileDialogMode::SaveFile => "SaveFile",
        FileDialogMode::OpenFile | FileDialogMode::OpenMultiple | FileDialogMode::OpenDirectory => {
            "OpenFile"
        }
    };

    let actual_path: OwnedObjectPath = chooser
        .call(method, &(&request.parent_window, &request.title, options))
        .map_err(|error| {
            PlatformError::Backend(format!("portal FileChooser.{method} failed: {error}"))
        })?;

    // If the portal returned a different object path than predicted, subscribe to it instead.
    let active_signals = if actual_path.as_str() != expected_path {
        let actual_proxy = Proxy::new(
            &connection,
            PORTAL_DEST,
            actual_path.as_str(),
            REQUEST_IFACE,
        )
        .map_err(|error| {
            PlatformError::Backend(format!("portal actual Request proxy error: {error}"))
        })?;
        actual_proxy.receive_signal("Response").map_err(|error| {
            PlatformError::Backend(format!("portal actual Response error: {error}"))
        })?
    } else {
        signals
    };

    chosen_path_from_response(active_signals)
}

/// Decodes a local `file://` URI (`file:///path` or `file://localhost/path`) into a UTF-8 path.
///
/// Rejects non-`file://` schemes, remote hosts, embedded NUL bytes, and invalid UTF-8 sequences.
pub fn path_from_file_uri(uri: &str) -> Option<String> {
    let rest = if uri
        .as_bytes()
        .get(..7)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"file://"))
    {
        &uri[7..]
    } else {
        return None;
    };

    let slash = rest.find('/')?;
    let host = &rest[..slash];
    if !host.is_empty() && !host.eq_ignore_ascii_case("localhost") {
        return None;
    }

    let path_part = &rest[slash..];
    let path_part = match path_part.find(['?', '#']) {
        Some(index) => &path_part[..index],
        None => path_part,
    };

    let bytes = path_part.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(high_nibble), Some(low_nibble)) =
                (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            let byte = (high_nibble << 4) | low_nibble;
            if byte == 0 {
                return None;
            }
            decoded.push(byte);
            i += 3;
            continue;
        }
        if bytes[i] == 0 {
            return None;
        }
        decoded.push(bytes[i]);
        i += 1;
    }

    String::from_utf8(decoded).ok()
}

fn hex_val(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Helper to construct a D-Bus `(ddd)` `Value::Structure` for unit tests and accent parsing.
pub fn make_rgb_value(r: f64, g: f64, b: f64) -> Value<'static> {
    Value::Structure(Structure::from((r, g, b)))
}
