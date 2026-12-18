//! Notifications against a fake notification service on a private connection.

mod restart;

use std::collections::HashMap;
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use cuju_platform::{
    EffectCmd, EffectEvent, EffectExecutor, NotificationAction, NotificationChange,
    NotificationCmd, NotificationSpec, NotificationUrgency,
};
use zbus::blocking::Connection;
use zbus::blocking::connection::Builder;
use zbus::zvariant::OwnedValue;
use zbus::{Guid, fdo};

use crate::effects::native::{NativeEffectExecutor, NativeEffectExecutorConfig};
use crate::effects::notifications::on_screen::MAX_ON_SCREEN;
use crate::effects::notifications::{BusConnector, NotificationSender};
use crate::effects::tests::support::poll_until;

const WAIT: Duration = Duration::from_secs(10);
const PATH: &str = "/org/freedesktop/Notifications";
const INTERFACE: &str = "org.freedesktop.Notifications";

#[derive(Clone, Debug, PartialEq)]
struct Notified {
    app_name: String,
    replaces_id: u32,
    summary: String,
    body: String,
    actions: Vec<String>,
    urgency: Option<u8>,
    desktop_entry: Option<String>,
    timeout: i32,
}

#[derive(Default)]
struct Calls {
    /// How often the daemon was asked what it can do.
    greeted: usize,
    notified: Vec<Notified>,
    closed: Vec<u32>,
}

struct FakeDaemon {
    capabilities: &'static [&'static str],
    running: bool,
    /// Gives its name up before it answers.
    leaves: bool,
    calls: Arc<Mutex<Calls>>,
}

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl FakeDaemon {
    fn get_capabilities(&self) -> fdo::Result<Vec<String>> {
        self.calls.lock().unwrap().greeted += 1;
        if !self.running {
            return Err(fdo::Error::ServiceUnknown(String::from("not activatable")));
        }
        Ok(self
            .capabilities
            .iter()
            .map(|capability| (*capability).to_owned())
            .collect())
    }

    #[allow(clippy::too_many_arguments)]
    async fn notify(
        &self,
        #[zbus(connection)] connection: &zbus::Connection,
        app_name: String,
        replaces_id: u32,
        _icon: String,
        summary: String,
        body: String,
        actions: Vec<String>,
        hints: HashMap<String, OwnedValue>,
        timeout: i32,
    ) -> u32 {
        if self.leaves {
            let _ = connection.release_name(INTERFACE).await;
        }
        let mut calls = self.calls.lock().unwrap();
        calls.notified.push(Notified {
            app_name,
            replaces_id,
            summary,
            body,
            actions,
            urgency: hints
                .get("urgency")
                .and_then(|value| u8::try_from(value).ok()),
            desktop_entry: hints
                .get("desktop-entry")
                .and_then(|value| <&str>::try_from(value).ok())
                .map(str::to_owned),
            timeout,
        });
        if replaces_id != 0 {
            return replaces_id;
        }
        100 + calls.notified.len() as u32
    }

    fn close_notification(&self, id: u32) {
        self.calls.lock().unwrap().closed.push(id);
    }
}

/// Both ends of a connection to a daemon.
fn fake_daemon(
    capabilities: &'static [&'static str],
    running: bool,
) -> (Connection, Connection, Arc<Mutex<Calls>>) {
    let (client, server) = UnixStream::pair().expect("socket pair");
    let calls = Arc::new(Mutex::new(Calls::default()));
    let daemon = FakeDaemon {
        capabilities,
        running,
        leaves: false,
        calls: Arc::clone(&calls),
    };
    let (sender, serving) = mpsc::channel();
    thread::spawn(move || {
        let connection = Builder::async_io_unix_stream(server)
            .server(Guid::generate())
            .and_then(|builder| builder.p2p().serve_at(PATH, daemon))
            .and_then(Builder::build)
            .expect("fake daemon");
        let _ = sender.send(connection);
    });
    let client = Builder::async_io_unix_stream(client)
        .p2p()
        .build()
        .expect("client connection");
    let daemon = serving.recv_timeout(WAIT).expect("daemon connection");
    (client, daemon, calls)
}

struct Desk {
    executor: NativeEffectExecutor,
    daemon: Connection,
    calls: Arc<Mutex<Calls>>,
}

impl Desk {
    fn new(capabilities: &'static [&'static str]) -> Self {
        Self::with_daemon(capabilities, true)
    }

    fn with_daemon(capabilities: &'static [&'static str], running: bool) -> Self {
        let (client, daemon, calls) = fake_daemon(capabilities, running);
        Self {
            executor: executor(Arc::new(move || Ok(client.clone()))),
            daemon,
            calls,
        }
    }

    fn show(&mut self, id: u64, specification: NotificationSpec) {
        self.executor.submit(show(id, specification));
    }

    fn events(&mut self, count: usize) -> Vec<EffectEvent> {
        let events = poll_until(&mut self.executor, count, WAIT);
        assert_eq!(events.len(), count, "{events:?}");
        events
    }

    fn shown(&mut self, id: u64, specification: NotificationSpec) {
        self.show(id, specification);
        assert!(matches!(
            self.events(1)[..],
            [EffectEvent::Notification {
                change: NotificationChange::Shown { .. },
                ..
            }]
        ));
    }

    fn emit_text(&self, signal: &str, id: u32, text: &str) {
        self.daemon
            .emit_signal(None::<&str>, PATH, INTERFACE, signal, &(id, text))
            .expect("emit");
    }

    fn emit_closed(&self, id: u32, reason: u32) {
        self.daemon
            .emit_signal(
                None::<&str>,
                PATH,
                INTERFACE,
                "NotificationClosed",
                &(id, reason),
            )
            .expect("emit");
    }

    fn last_notified(&self) -> Notified {
        self.calls
            .lock()
            .unwrap()
            .notified
            .last()
            .cloned()
            .expect("a notification")
    }
}

fn executor(bus: BusConnector) -> NativeEffectExecutor {
    NativeEffectExecutor::with_notification_bus(
        NativeEffectExecutorConfig {
            notification_sender: NotificationSender {
                app_name: String::from("Mail"),
                app_id: String::from("org.example.Mail"),
            },
            ..NativeEffectExecutorConfig::default()
        },
        bus,
    )
}

fn show(notification_id: u64, specification: NotificationSpec) -> EffectCmd {
    show_in_task(notification_id, notification_id, specification)
}

fn show_in_task(
    task_id: u64,
    notification_id: u64,
    specification: NotificationSpec,
) -> EffectCmd {
    EffectCmd::Notification {
        task_id,
        command: NotificationCmd::Show {
            notification_id,
            specification,
        },
    }
}

fn withdraw(task_id: u64, notification_id: u64) -> EffectCmd {
    EffectCmd::Notification {
        task_id,
        command: NotificationCmd::Withdraw { notification_id },
    }
}

fn changed(task_id: u64, change: NotificationChange) -> EffectEvent {
    EffectEvent::Notification { task_id, change }
}

fn tagged(tag: &str) -> NotificationSpec {
    NotificationSpec {
        title: String::from("New mail"),
        body: String::from("Tea & <cake>?"),
        subtitle: String::from("Ada"),
        tag: String::from(tag),
        urgency: NotificationUrgency::Critical,
        actions: vec![NotificationAction {
            action_id: String::from("reply"),
            label: String::from("Reply"),
        }],
    }
}

#[test]
fn a_notification_carries_its_text_actions_and_sender() {
    let mut desktop = Desk::new(&["actions", "body", "body-markup"]);
    desktop.show(7, tagged(""));
    assert_eq!(
        desktop.events(1),
        [changed(7, NotificationChange::Shown { interactive: true })]
    );
    assert_eq!(
        desktop.last_notified(),
        Notified {
            app_name: String::from("Mail"),
            replaces_id: 0,
            summary: String::from("New mail"),
            body: String::from("Ada\nTea &amp; &lt;cake&gt;?"),
            actions: ["default", "Open", "app.reply", "Reply"]
                .map(String::from)
                .to_vec(),
            urgency: Some(2),
            desktop_entry: Some(String::from("org.example.Mail")),
            timeout: -1,
        }
    );
}

#[test]
fn a_daemon_without_actions_or_markup_gets_neither() {
    let mut desktop = Desk::new(&["body"]);
    desktop.show(7, tagged(""));
    assert_eq!(
        desktop.events(1),
        [changed(7, NotificationChange::Shown { interactive: false })]
    );
    let notified = desktop.last_notified();
    assert!(notified.actions.is_empty());
    assert_eq!(notified.body, "Ada\nTea & <cake>?");
}

#[test]
fn clicks_and_closing_come_back_under_the_notification_id() {
    let mut desktop = Desk::new(&["actions"]);
    desktop.shown(7, tagged(""));
    desktop.emit_text("ActionInvoked", 101, "app.reply");
    desktop.emit_text("ActivationToken", 101, "token-1");
    desktop.emit_text("ActionInvoked", 101, "default");
    desktop.emit_closed(101, 2);
    desktop.emit_text("ActionInvoked", 101, "default");
    desktop.emit_closed(555, 2);
    let reply = NotificationChange::ActionClicked {
        action_id: String::from("reply"),
    };
    assert_eq!(
        desktop.events(3),
        [
            changed(7, reply),
            changed(7, NotificationChange::Activated),
            changed(7, NotificationChange::Dismissed),
        ]
    );
    assert_eq!(
        desktop.executor.take_activation_token().as_deref(),
        Some("token-1")
    );
    assert_eq!(desktop.executor.take_activation_token(), None);
    desktop.shown(8, tagged(""));
}

#[test]
fn an_action_button_does_not_raise_the_window() {
    let mut desktop = Desk::new(&["actions"]);
    desktop.shown(7, tagged(""));
    desktop.emit_text("ActivationToken", 101, "token-1");
    desktop.emit_text("ActionInvoked", 101, "app.reply");
    desktop.events(1);
    assert_eq!(desktop.executor.take_activation_token(), None);
}

#[test]
fn each_close_reason_has_its_own_change() {
    let mut desktop = Desk::new(&[]);
    for (index, (reason, change)) in [
        (1u32, NotificationChange::Expired),
        (2, NotificationChange::Dismissed),
        (3, NotificationChange::Withdrawn),
        (4, NotificationChange::Dismissed),
    ]
    .into_iter()
    .enumerate()
    {
        let id = 7 + index as u64;
        desktop.shown(id, tagged(""));
        desktop.emit_closed(101 + index as u32, reason);
        assert_eq!(desktop.events(1), [changed(id, change)]);
    }
}

#[test]
fn the_same_tag_replaces_the_notification_on_screen() {
    let mut desktop = Desk::new(&["actions"]);
    desktop.shown(7, tagged("inbox"));
    desktop.shown(8, tagged("chat"));
    desktop.shown(9, tagged("inbox"));
    assert_eq!(desktop.last_notified().replaces_id, 101);
    desktop.emit_closed(101, 2);
    assert_eq!(
        desktop.events(1),
        [changed(9, NotificationChange::Dismissed)]
    );
    desktop.shown(10, tagged("inbox"));
    assert_eq!(desktop.last_notified().replaces_id, 0);
}

#[test]
fn withdrawing_closes_the_notification_once() {
    let mut desktop = Desk::new(&["actions"]);
    desktop.shown(7, tagged(""));
    desktop.executor.submit(withdraw(8, 7));
    assert_eq!(
        desktop.events(2),
        [
            EffectEvent::TaskOk { task_id: 8 },
            changed(7, NotificationChange::Withdrawn),
        ]
    );
    assert_eq!(desktop.calls.lock().unwrap().closed, [101]);
    desktop.emit_closed(101, 3);
    desktop.executor.submit(withdraw(9, 7));
    assert!(matches!(
        desktop.events(1)[..],
        [EffectEvent::TaskError {
            task_id: 9,
            error_code: 404,
            ..
        }]
    ));
}

#[test]
fn an_app_without_an_id_sends_no_desktop_entry() {
    let (client, _daemon, calls) = fake_daemon(&[], true);
    let mut effect_executor = NativeEffectExecutor::with_notification_bus(
        NativeEffectExecutorConfig::default(),
        Arc::new(move || Ok(client.clone())),
    );
    effect_executor.submit(show(7, tagged("")));
    assert_eq!(poll_until(&mut effect_executor, 1, WAIT).len(), 1);
    assert_eq!(calls.lock().unwrap().notified[0].desktop_entry, None);
}

#[test]
fn a_service_that_reports_no_closing_does_not_fill_the_memory() {
    let mut desktop = Desk::new(&[]);
    let count = MAX_ON_SCREEN as u64;
    for id in 1..=count {
        desktop.show(id, tagged(""));
    }
    desktop.events(MAX_ON_SCREEN);
    desktop.show(count + 1, tagged(""));
    assert_eq!(
        desktop.events(2),
        [
            changed(count + 1, NotificationChange::Shown { interactive: false }),
            changed(1, NotificationChange::Lost),
        ]
    );
    desktop.executor.submit(withdraw(count + 2, 1));
    assert!(matches!(
        desktop.events(1)[..],
        [EffectEvent::TaskError {
            error_code: 404,
            ..
        }]
    ));
    desktop.emit_closed(102, 2);
    assert_eq!(
        desktop.events(1),
        [changed(2, NotificationChange::Dismissed)]
    );
}

#[test]
fn a_notification_id_that_is_used_again_means_the_new_one() {
    let mut desktop = Desk::new(&["actions"]);
    desktop.shown(7, tagged(""));
    desktop.shown(7, tagged(""));
    desktop.emit_text("ActionInvoked", 101, "default");
    desktop.emit_closed(102, 2);
    assert_eq!(
        desktop.events(1),
        [changed(7, NotificationChange::Dismissed)]
    );
}

#[test]
fn a_notification_cancelled_before_it_is_shown_leaves_nothing() {
    let (client, _daemon, calls) = fake_daemon(&[], true);
    let (open_gate, gate) = mpsc::channel::<()>();
    let (entered, connecting) = mpsc::channel();
    let gate = Mutex::new((gate, entered));
    let mut effect_executor = executor(Arc::new(move || {
        let (gate, entered) = &*gate.lock().unwrap();
        let _ = entered.send(());
        let _ = gate.recv_timeout(WAIT);
        Ok(client.clone())
    }));
    effect_executor.submit(show(7, tagged("")));
    connecting.recv_timeout(WAIT).expect("connecting");
    effect_executor.submit(show(8, tagged("")));
    effect_executor.submit(show(9, tagged("")));
    assert!(effect_executor.cancel(7));
    assert!(effect_executor.cancel(8));
    open_gate.send(()).expect("open the gate");

    let shown = changed(9, NotificationChange::Shown { interactive: false });
    assert_eq!(poll_until(&mut effect_executor, 1, WAIT), [shown]);
    let calls = calls.lock().unwrap();
    assert_eq!(calls.notified.len(), 2, "the one in progress, and the last");
    assert_eq!(calls.closed, [101]);
    assert_eq!(effect_executor.pending_count(), 0);
}

#[test]
fn a_notification_cancelled_before_the_app_hears_of_it_is_taken_back() {
    for task_id in [7, 70] {
        let mut desktop = Desk::new(&["actions"]);
        desktop
            .executor
            .submit(show_in_task(task_id, 7, tagged("")));
        let start = Instant::now();
        while desktop.executor.pending_count() > 0 && start.elapsed() < WAIT {
            thread::sleep(Duration::from_millis(5));
        }
        desktop.executor.cancel(task_id);
        desktop.emit_text("ActionInvoked", 101, "default");
        desktop.shown(8, tagged(""));
        assert_eq!(desktop.calls.lock().unwrap().closed, [101]);
        assert!(desktop.executor.poll_events().is_empty());
    }
}

#[test]
fn the_task_that_shows_a_notification_ends() {
    let mut desktop = Desk::new(&[]);
    desktop.executor.submit(show_in_task(70, 7, tagged("")));
    assert_eq!(
        desktop.events(1),
        [changed(7, NotificationChange::Shown { interactive: false })]
    );
    assert_eq!(desktop.executor.pending_count(), 0);
}

#[test]
fn no_notification_service_is_an_error() {
    let mut desktop = Desk::with_daemon(&[], false);
    desktop.show(7, tagged(""));
    assert_eq!(
        desktop.events(1),
        [EffectEvent::TaskError {
            task_id: 7,
            error_code: 503,
            message: String::from("No notification service is running"),
        }]
    );
    assert_eq!(desktop.calls.lock().unwrap().greeted, 1);
}

#[test]
fn no_session_bus_is_an_error_each_time() {
    let mut effect_executor = executor(Arc::new(|| {
        Err(zbus::Error::Address(String::from("no session bus")))
    }));
    for id in [7, 8] {
        effect_executor.submit(show(id, tagged("")));
        assert!(matches!(
            poll_until(&mut effect_executor, 1, WAIT)[..],
            [EffectEvent::TaskError { task_id, error_code: 503, .. }] if task_id == id
        ));
    }
}

#[test]
fn a_lost_connection_is_opened_again() {
    let (first, first_daemon, _) = fake_daemon(&[], true);
    let (second, _second_daemon, _) = fake_daemon(&[], true);
    let connections = Mutex::new(vec![second, first]);
    let mut effect_executor = executor(Arc::new(move || {
        let next = connections.lock().unwrap().pop();
        next.ok_or_else(|| zbus::Error::Address(String::from("no more connections")))
    }));
    let shown = changed(7, NotificationChange::Shown { interactive: false });
    effect_executor.submit(show(7, tagged("")));
    assert_eq!(poll_until(&mut effect_executor, 1, WAIT), [shown]);

    first_daemon.close().expect("close");
    assert_eq!(
        poll_until(&mut effect_executor, 1, WAIT),
        [changed(7, NotificationChange::Lost)]
    );
    let shown = changed(8, NotificationChange::Shown { interactive: false });
    effect_executor.submit(show(8, tagged("")));
    assert_eq!(poll_until(&mut effect_executor, 1, WAIT), [shown]);
}

#[test]
fn closing_does_not_wait_for_a_service_that_hangs() {
    let (client, _server) = UnixStream::pair().expect("socket pair");
    let client = Mutex::new(Some(client));
    let mut effect_executor = executor(Arc::new(move || {
        let stream = client.lock().unwrap().take().expect("one connection");
        Builder::async_io_unix_stream(stream).p2p().build()
    }));
    effect_executor.submit(show(7, tagged("")));
    let start = Instant::now();
    drop(effect_executor);
    assert!(start.elapsed() < Duration::from_secs(2));
}

#[test]
fn closing_with_a_notification_on_screen_leaves_it_there() {
    let mut desktop = Desk::new(&["actions"]);
    desktop.shown(7, tagged(""));
    let calls = Arc::clone(&desktop.calls);
    drop(desktop);
    assert!(calls.lock().unwrap().closed.is_empty());
}
