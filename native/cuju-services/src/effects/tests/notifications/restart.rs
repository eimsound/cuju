//! The notification service stops or is replaced, on a message bus that only the test uses.

use std::env;
use std::fs;
use std::io::{BufRead, BufReader, ErrorKind};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};

use super::*;
use crate::effects::notifications::desktop::{Desktop, is_gone};
use crate::effects::notifications::on_screen::{Entry, OnScreen};

/// A bus that cannot start any service.
struct PrivateBus {
    process: Child,
    address: String,
    directory: PathBuf,
}

impl PrivateBus {
    /// `None` where no `dbus-daemon` is installed.
    fn start() -> Option<Self> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let directory = env::temp_dir().join(format!(
            "cuju-bus-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&directory).expect("bus directory");
        let config = directory.join("bus.conf");
        let socket = directory.join("socket");
        fs::write(
            &config,
            format!(
                "<busconfig><type>session</type><listen>unix:path={}</listen>\
                 <auth>EXTERNAL</auth><policy context=\"default\">\
                 <allow send_destination=\"*\"/><allow receive_sender=\"*\"/><allow own=\"*\"/>\
                 </policy></busconfig>",
                socket.display()
            ),
        )
        .expect("bus configuration");
        let spawned = Command::new("dbus-daemon")
            .arg("--config-file")
            .arg(&config)
            .args(["--nofork", "--print-address"])
            .stdout(Stdio::piped())
            .spawn();
        let mut process = match spawned {
            Ok(process) => process,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                eprintln!("skipped: dbus-daemon is not installed");
                let _ = fs::remove_dir_all(&directory);
                return None;
            }
            Err(error) => panic!("dbus-daemon: {error}"),
        };
        let mut address = String::new();
        BufReader::new(process.stdout.take().expect("bus output"))
            .read_line(&mut address)
            .expect("bus address");
        Some(Self {
            process,
            address: address.trim().to_owned(),
            directory,
        })
    }

    fn connect(&self) -> Builder<'static> {
        Builder::address(self.address.as_str()).expect("bus address")
    }

    fn daemon(&self, leaves: bool) -> (Connection, Arc<Mutex<Calls>>) {
        let calls = Arc::new(Mutex::new(Calls::default()));
        let daemon = FakeDaemon {
            capabilities: &["actions"],
            running: true,
            leaves,
            calls: Arc::clone(&calls),
        };
        let connection = self
            .connect()
            .serve_at(PATH, daemon)
            .and_then(|builder| builder.name(INTERFACE))
            .expect("fake daemon")
            .build()
            .expect("fake daemon connection");
        (connection, calls)
    }

    fn desktop(&self, leaves: bool) -> Desk {
        let (daemon, calls) = self.daemon(leaves);
        let address = self.address.clone();
        Desk {
            executor: executor(Arc::new(move || {
                Builder::address(address.as_str())?.build()
            })),
            daemon,
            calls,
        }
    }
}

impl Drop for PrivateBus {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
        let _ = fs::remove_dir_all(&self.directory);
    }
}

fn restart(bus: &PrivateBus, desktop: &mut Desk) {
    desktop.daemon.clone().close().expect("stop the daemon");
    (desktop.daemon, desktop.calls) = bus.daemon(false);
}

fn lost(id: u64) -> EffectEvent {
    changed(id, NotificationChange::Lost)
}

fn is_not_shown(event: &EffectEvent, id: u64) -> bool {
    matches!(event, EffectEvent::TaskError { task_id, error_code: 404, .. } if *task_id == id)
}

#[test]
fn a_service_that_stops_takes_its_notifications_with_it() {
    let Some(bus) = PrivateBus::start() else {
        return;
    };
    let mut desktop = bus.desktop(false);
    desktop.shown(7, tagged("inbox"));
    desktop.shown(8, tagged(""));
    desktop.daemon.clone().close().expect("stop the daemon");
    assert_eq!(desktop.events(2), [lost(7), lost(8)]);
}

#[test]
fn a_restarted_service_gives_the_same_ids_to_other_notifications() {
    let Some(bus) = PrivateBus::start() else {
        return;
    };
    let mut desktop = bus.desktop(false);
    desktop.shown(7, tagged("inbox"));
    restart(&bus, &mut desktop);
    // The new service's 101 belongs to another app.
    desktop.emit_text("ActionInvoked", 101, "default");
    desktop.emit_closed(101, 2);
    desktop.executor.submit(withdraw(8, 7));
    let events = desktop.events(2);
    assert!(events.contains(&lost(7)), "{events:?}");
    assert!(
        events.iter().any(|event| is_not_shown(event, 8)),
        "{events:?}"
    );

    desktop.shown(9, tagged("inbox"));
    assert_eq!(desktop.last_notified().replaces_id, 0);
    assert!(desktop.calls.lock().unwrap().closed.is_empty());
    desktop.emit_text("ActionInvoked", 101, "default");
    assert_eq!(
        desktop.events(1),
        [changed(9, NotificationChange::Activated)]
    );
}

#[test]
fn a_call_meant_for_a_stopped_service_does_not_reach_the_next() {
    let Some(bus) = PrivateBus::start() else {
        return;
    };
    let (first, _) = bus.daemon(false);
    let client = bus.connect().build().expect("client connection");
    let (desktop, _) = Desktop::new(client).expect("desktop");
    let sender = NotificationSender::default();
    let mut on_screen = OnScreen::default();
    let shown = desktop
        .show(&sender, &tagged("inbox"), &on_screen)
        .expect("shown");
    on_screen.add(Entry {
        service: shown.service.clone(),
        id: shown.id,
        notification_id: 7,
        tag: String::from("inbox"),
        activation_token: None,
    });

    first.close().expect("stop the daemon");
    let (_second, calls) = bus.daemon(false);
    let closed = desktop.close(&shown.service, shown.id);
    assert!(closed.is_err_and(|error| is_gone(&error)));
    let next = desktop
        .show(&sender, &tagged("inbox"), &on_screen)
        .expect("shown");
    assert_eq!(next.id, shown.id);
    assert_ne!(next.service, shown.service);
    let calls = calls.lock().unwrap();
    assert!(calls.closed.is_empty());
    assert_eq!(calls.notified[0].replaces_id, 0);
}

#[test]
fn a_service_that_is_replaced_while_it_answers_takes_its_notification_with_it() {
    let Some(bus) = PrivateBus::start() else {
        return;
    };
    let mut desktop = bus.desktop(true);
    desktop.show(7, tagged("inbox"));
    assert_eq!(
        desktop.events(2),
        [
            changed(7, NotificationChange::Shown { interactive: true }),
            lost(7),
        ]
    );
    let (_next, calls) = bus.daemon(false);
    desktop.calls = calls;
    desktop.shown(8, tagged("inbox"));
    assert_eq!(desktop.last_notified().replaces_id, 0);
    // The old service is still connected, and its 101 is not the new one's.
    desktop.emit_closed(101, 2);
    desktop.executor.submit(withdraw(9, 8));
    assert_eq!(
        desktop.events(2),
        [
            EffectEvent::TaskOk { task_id: 9 },
            changed(8, NotificationChange::Withdrawn),
        ]
    );
    assert_eq!(desktop.calls.lock().unwrap().closed, [101]);
}
