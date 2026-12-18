//! Startup with a healthy, slow, hung or old settings portal.

use std::collections::HashMap;
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use zbus::blocking::Connection;
use zbus::blocking::connection::Builder;
use zbus::zvariant::{OwnedValue, Value};
use zbus::{Guid, fdo};

use crate::portal::STARTUP_TIMEOUT;
use crate::{APPEARANCE_NAMESPACE, GNOME_INTERFACE_NAMESPACE, PortalChange, PortalSettings};

type Settings = HashMap<String, HashMap<String, OwnedValue>>;

/// Far more than a watcher may take, so that a busy machine does not fail the tests.
const HANG: Duration = Duration::from_secs(10);

struct FakePortal {
    read_all: fn() -> fdo::Result<Settings>,
    calls: Arc<Mutex<Vec<String>>>,
}

#[zbus::interface(name = "org.freedesktop.portal.Settings")]
impl FakePortal {
    fn read_all(&self, _namespaces: Vec<String>) -> fdo::Result<Settings> {
        self.calls.lock().unwrap().push(String::from("ReadAll"));
        (self.read_all)()
    }

    fn read(&self, _namespace: String, key: String) -> fdo::Result<OwnedValue> {
        self.calls.lock().unwrap().push(format!("Read {key}"));
        match key.as_str() {
            "color-scheme" => Ok(OwnedValue::from(1u32)),
            _ => Err(fdo::Error::Failed(String::from("no such setting"))),
        }
    }
}

/// A portal answering `ReadAll` with `read_all`: the client's end of its connection, the portal
/// itself, and the calls it got.
fn fake_portal(
    read_all: fn() -> fdo::Result<Settings>,
) -> (UnixStream, mpsc::Receiver<Connection>, Arc<Mutex<Vec<String>>>) {
    let (client, server) = UnixStream::pair().expect("socket pair");
    let calls = Arc::new(Mutex::new(Vec::new()));
    let portal = FakePortal {
        read_all,
        calls: Arc::clone(&calls),
    };
    let (sender, serving) = mpsc::channel();
    thread::spawn(move || {
        let connection = Builder::async_io_unix_stream(server)
            .server(Guid::generate())
            .and_then(|builder| builder.p2p().serve_at("/org/freedesktop/portal/desktop", portal))
            .and_then(Builder::build)
            .expect("fake portal");
        let _ = sender.send(connection);
    });
    (client, serving, calls)
}

fn connect(stream: UnixStream) -> impl FnOnce() -> zbus::Result<Connection> + Send + 'static {
    move || Builder::async_io_unix_stream(stream).p2p().build()
}

fn dark_with_hack() -> fdo::Result<Settings> {
    let text = |value: &'static str| OwnedValue::try_from(Value::from(value)).expect("string");
    Ok(HashMap::from([
        (
            String::from(APPEARANCE_NAMESPACE),
            HashMap::from([(String::from("color-scheme"), OwnedValue::from(1u32))]),
        ),
        (
            String::from(GNOME_INTERFACE_NAMESPACE),
            HashMap::from([(String::from("monospace-font-name"), text("Hack 10"))]),
        ),
    ]))
}

#[test]
fn a_healthy_portal_is_read_once_before_watch_returns() {
    let (client, _portal, calls) = fake_portal(dark_with_hack);
    let (changes, changed) = mpsc::channel();
    let mut watcher = PortalSettings::watch_connection(
        connect(client),
        move |change| changes.send(change).unwrap(),
        None,
    )
    .expect("watch");
    assert!(watcher.current().dark);
    assert_eq!(watcher.fonts().monospace.as_deref(), Some("Hack"));
    watcher.stop();
    assert!(changed.try_recv().is_err(), "startup values are not changes");
    assert_eq!(*calls.lock().unwrap(), ["ReadAll"]);
}

#[test]
fn a_slow_portal_delivers_its_settings_later() {
    let (client, _portal, calls) = fake_portal(|| {
        thread::sleep(STARTUP_TIMEOUT * 3);
        dark_with_hack()
    });
    let (changes, changed) = mpsc::channel();
    let watcher = PortalSettings::watch_connection(
        connect(client),
        move |change| changes.send(change).unwrap(),
        None,
    )
    .expect("watch");
    assert!(!watcher.current().dark);

    let late = changed.recv_timeout(HANG).expect("late appearance");
    assert!(matches!(late, PortalChange::Appearance(appearance) if appearance.dark));
    assert_eq!(changed.recv_timeout(HANG), Ok(PortalChange::Fonts));
    assert!(watcher.current().dark);
    assert_eq!(watcher.fonts().monospace.as_deref(), Some("Hack"));
    assert_eq!(*calls.lock().unwrap(), ["ReadAll"]);
}

#[test]
fn a_hung_portal_delays_startup_and_shutdown_only_briefly() {
    let (hung_client, _hung_portal, _) = fake_portal(|| {
        thread::sleep(HANG * 2);
        dark_with_hack()
    });
    let (release, never) = mpsc::channel::<()>();
    let hung_connect = move || {
        let _ = never.recv();
        Err(zbus::Error::InvalidReply)
    };

    let start = Instant::now();
    let watcher = PortalSettings::watch_connection(hung_connect, |_| {}, None).expect("watch");
    let elapsed = start.elapsed();
    assert!(elapsed >= STARTUP_TIMEOUT && elapsed < STARTUP_TIMEOUT * 4, "{elapsed:?}");
    drop(watcher);
    let connecting = start.elapsed();

    let watcher =
        PortalSettings::watch_connection(connect(hung_client), |_| {}, None).expect("watch");
    drop(watcher);
    let elapsed = start.elapsed();
    assert!(elapsed - connecting < HANG, "{elapsed:?}");
    drop(release);
}

#[test]
fn single_settings_are_read_only_where_read_all_does_not_exist() {
    let (client, _portal, calls) =
        fake_portal(|| Err(fdo::Error::UnknownMethod(String::from("no ReadAll"))));
    let watcher = PortalSettings::watch_connection(connect(client), |_| {}, None).expect("watch");
    assert!(watcher.current().dark);
    let calls = calls.lock().unwrap();
    assert_eq!(calls[..2], ["ReadAll", "Read color-scheme"]);
    assert_eq!(calls.len(), 8);

    let (client, _portal, calls) =
        fake_portal(|| Err(fdo::Error::ServiceUnknown(String::from("no backend"))));
    let watcher = PortalSettings::watch_connection(connect(client), |_| {}, None).expect("watch");
    assert!(!watcher.current().dark);
    assert_eq!(*calls.lock().unwrap(), ["ReadAll"]);
}
