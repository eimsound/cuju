//! System notifications: `org.freedesktop.Notifications` over D-Bus on Linux, and a clean
//! platform-delegation stub on non-Linux targets.

#[cfg(target_os = "linux")]
pub(super) mod desktop;
#[cfg(target_os = "linux")]
pub(super) mod on_screen;

#[cfg(target_os = "linux")]
use std::sync::Arc;
#[cfg(target_os = "linux")]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(target_os = "linux")]
use std::sync::{Mutex, mpsc};
#[cfg(target_os = "linux")]
use std::thread::{self, JoinHandle};
#[cfg(target_os = "linux")]
use std::time::Duration;

use cuju_platform::NotificationCmd;
#[cfg(target_os = "linux")]
use cuju_platform::{EffectEvent, NotificationChange, NotificationSpec};
#[cfg(target_os = "linux")]
use zbus::blocking::Connection;
#[cfg(target_os = "linux")]
use zbus::blocking::connection::Builder;

use crate::effects::event_sink::EventSink;
#[cfg(target_os = "linux")]
use crate::effects::notifications::desktop::{
    Clicked, Desktop, News, Shown, call_failure, is_gone, read_news,
};
#[cfg(target_os = "linux")]
use crate::effects::notifications::on_screen::{Entry, OnScreen};

/// Enough for the bus to start a notification service on demand.
#[cfg(target_os = "linux")]
const CALL_TIMEOUT: Duration = Duration::from_secs(10);

#[cfg(target_os = "linux")]
const ERROR_NOT_SHOWN: u32 = 404;
#[cfg(not(target_os = "linux"))]
const ERROR_NOT_SUPPORTED: u32 = 501;

#[cfg(target_os = "linux")]
pub(super) type BusConnector = Arc<dyn Fn() -> zbus::Result<Connection> + Send + Sync>;

#[cfg(target_os = "linux")]
pub(super) fn session_bus() -> BusConnector {
    Arc::new(|| Builder::session()?.method_timeout(CALL_TIMEOUT).build())
}

/// Who the notifications come from.
#[derive(Clone, Debug, Default)]
pub struct NotificationSender {
    /// The name that the user reads.
    pub app_name: String,
    /// The name of the app's desktop entry; may be empty.
    pub app_id: String,
}

#[cfg(not(target_os = "linux"))]
pub(super) struct NotificationService {
    sink: EventSink,
}

#[cfg(not(target_os = "linux"))]
impl NotificationService {
    pub(super) fn spawn(sink: EventSink) -> std::io::Result<Self> {
        Ok(Self { sink })
    }

    pub(super) fn submit(&self, task_id: u64, _command: NotificationCmd) {
        if self.sink.take_cancelled(task_id) {
            return;
        }
        self.sink.fail(
            task_id,
            ERROR_NOT_SUPPORTED,
            String::from("desktop D-Bus notifications are unsupported on this platform"),
        );
    }

    pub(super) fn take_back(&self, _notification_id: u64) {}

    pub(super) fn stop(&mut self) {}
}

#[cfg(target_os = "linux")]
enum Job {
    Run {
        task_id: u64,
        command: NotificationCmd,
    },
    TakeBack {
        notification_id: u64,
    },
    News(News),
    Disconnected,
    Stop,
}

/// Runs notification commands on a thread of its own, which connects to the bus for the first one.
#[cfg(target_os = "linux")]
pub(super) struct NotificationService {
    jobs: mpsc::Sender<Job>,
    stop: Arc<AtomicBool>,
    connection: Arc<Mutex<Option<Connection>>>,
    thread: Option<JoinHandle<()>>,
}

#[cfg(target_os = "linux")]
impl NotificationService {
    pub(super) fn spawn(
        sender: NotificationSender,
        connect: BusConnector,
        sink: EventSink,
    ) -> std::io::Result<Self> {
        let (jobs, queue) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let connection = Arc::new(Mutex::new(None));
        let worker = Worker {
            sender,
            connect,
            sink,
            jobs: jobs.clone(),
            stop: Arc::clone(&stop),
            connection: Arc::clone(&connection),
            desktop: None,
            on_screen: OnScreen::default(),
        };
        let thread = thread::Builder::new()
            .name(String::from("cuju-notifications"))
            .spawn(move || worker.run(&queue))?;
        Ok(Self {
            jobs,
            stop,
            connection,
            thread: Some(thread),
        })
    }

    pub(super) fn submit(&self, task_id: u64, command: NotificationCmd) {
        let _ = self.jobs.send(Job::Run { task_id, command });
    }

    /// Takes a notification off the screen that the app was not told about.
    pub(super) fn take_back(&self, notification_id: u64) {
        let _ = self.jobs.send(Job::TakeBack { notification_id });
    }

    /// Closing the connection interrupts whatever the thread waits for; one that is still
    /// connecting is left to exit by itself.
    pub(super) fn stop(&mut self) {
        let connection = self.connection.lock().ok().and_then(|mut connection| {
            self.stop.store(true, Ordering::Release);
            connection.take()
        });
        let _ = self.jobs.send(Job::Stop);
        let thread = self.thread.take();
        if let Some(connection) = connection {
            let _ = connection.close();
            if let Some(thread) = thread {
                let _ = thread.join();
            }
        }
    }
}

#[cfg(target_os = "linux")]
struct Worker {
    sender: NotificationSender,
    connect: BusConnector,
    sink: EventSink,
    jobs: mpsc::Sender<Job>,
    stop: Arc<AtomicBool>,
    connection: Arc<Mutex<Option<Connection>>>,
    desktop: Option<Desktop>,
    on_screen: OnScreen,
}

/// `error_code` and message of a failed task.
#[cfg(target_os = "linux")]
pub(super) type Failure = (u32, String);

#[cfg(target_os = "linux")]
impl Worker {
    fn run(mut self, queue: &mpsc::Receiver<Job>) {
        for job in queue {
            if self.stop.load(Ordering::Acquire) {
                return;
            }
            match job {
                Job::Run { task_id, command } => self.run_cmd(task_id, command),
                Job::TakeBack { notification_id } => self.take_back(notification_id),
                Job::News(news) => self.on_news(news),
                Job::Disconnected => {
                    self.desktop = None;
                    self.lose(None);
                }
                Job::Stop => return,
            }
        }
    }

    fn run_cmd(&mut self, task_id: u64, command: NotificationCmd) {
        if self.sink.take_cancelled(task_id) {
            return;
        }
        let result = match command {
            NotificationCmd::Show {
                notification_id,
                specification,
            } => self.show(task_id, notification_id, specification),
            NotificationCmd::Withdraw { notification_id } => {
                self.withdraw(task_id, notification_id)
            }
        };
        if let Err((error_code, message)) = result {
            self.sink.fail(task_id, error_code, message);
        }
    }

    fn show(
        &mut self,
        task_id: u64,
        notification_id: u64,
        specification: NotificationSpec,
    ) -> Result<(), Failure> {
        let desktop = self.desktop()?;
        let Shown {
            service,
            id,
            interactive,
        } = desktop
            .show(&self.sender, &specification, &self.on_screen)
            .map_err(|error| call_failure(&error))?;

        let shown = EffectEvent::Notification {
            task_id: notification_id,
            change: NotificationChange::Shown { interactive },
        };
        if !self.sink.finish(task_id, shown) {
            let _ = desktop.close(&service, id);
            return Ok(());
        }
        let too_old = self.on_screen.add(Entry {
            service,
            id,
            notification_id,
            tag: specification.tag,
            activation_token: None,
        });
        if let Some(entry) = too_old {
            self.tell(&entry, NotificationChange::Lost);
        }
        Ok(())
    }

    fn withdraw(&mut self, task_id: u64, notification_id: u64) -> Result<(), Failure> {
        let not_shown = || {
            (
                ERROR_NOT_SHOWN,
                String::from("The notification is not on the screen any more"),
            )
        };
        let entry = self.on_screen.notification(notification_id);
        let (Some(entry), Some(desktop)) = (entry, &self.desktop) else {
            return Err(not_shown());
        };
        desktop.close(&entry.service, entry.id).map_err(|error| {
            if is_gone(&error) {
                not_shown()
            } else {
                call_failure(&error)
            }
        })?;
        self.sink.finish(task_id, EffectEvent::TaskOk { task_id });
        if let Some(entry) = self.on_screen.remove_notification(notification_id) {
            self.tell(&entry, NotificationChange::Withdrawn);
        }
        Ok(())
    }

    fn take_back(&mut self, notification_id: u64) {
        if let Some(entry) = self.on_screen.remove_notification(notification_id)
            && let Some(desktop) = &self.desktop
        {
            let _ = desktop.close(&entry.service, entry.id);
        }
    }

    /// The connected desktop; one whose connection was lost is connected to again.
    fn desktop(&mut self) -> Result<Desktop, Failure> {
        if let Some(desktop) = &self.desktop {
            return Ok(desktop.clone());
        }
        let desktop = self.connect().map_err(|error| call_failure(&error))?;
        self.desktop = Some(desktop.clone());
        Ok(desktop)
    }

    fn connect(&self) -> zbus::Result<Desktop> {
        let connection = (self.connect)()?;
        {
            let mut shared = self
                .connection
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if self.stop.load(Ordering::Acquire) {
                return Err(zbus::Error::Failure(String::from("the app is closing")));
            }
            *shared = Some(connection.clone());
        }
        let (desktop, messages) = Desktop::new(connection)?;
        let jobs = self.jobs.clone();
        thread::Builder::new()
            .name(String::from("cuju-notification-signals"))
            .spawn(move || {
                for message in messages.map_while(Result::ok) {
                    if let Some(news) = read_news(&message)
                        && jobs.send(Job::News(news)).is_err()
                    {
                        return;
                    }
                }
                let _ = jobs.send(Job::Disconnected);
            })
            .map_err(|error| zbus::Error::InputOutput(Arc::new(error)))?;
        Ok(desktop)
    }

    fn on_news(&mut self, news: News) {
        match news {
            News::ActivationToken { service, id, token } => {
                if let Some(entry) = self.on_screen.get_mut(&service, id) {
                    entry.activation_token = Some(token);
                }
            }
            News::Clicked {
                service,
                id,
                action,
            } => self.on_click(&service, id, action),
            News::Closed {
                service,
                id,
                reason,
            } => {
                if let Some(entry) = self.on_screen.remove(&service, id) {
                    self.tell(&entry, change_for_close_reason(reason));
                }
            }
            News::ServiceLost { service } => self.lose(Some(&service)),
        }
    }

    fn on_click(&mut self, service: &str, id: u32, action: Clicked) {
        let Some(entry) = self.on_screen.get_mut(service, id) else {
            return;
        };
        let token = entry.activation_token.take();
        let task_id = entry.notification_id;
        let change = match action {
            Clicked::Notification => {
                if let Some(token) = token {
                    self.sink.activate_window(token);
                }
                NotificationChange::Activated
            }
            Clicked::Action(action_id) => NotificationChange::ActionClicked { action_id },
        };
        self.sink
            .push(EffectEvent::Notification { task_id, change });
    }

    /// Gives up on the notifications of a service that ended, or on all of them.
    fn lose(&mut self, service: Option<&str>) {
        for entry in self.on_screen.remove_all(service) {
            self.tell(&entry, NotificationChange::Lost);
        }
    }

    fn tell(&self, entry: &Entry, change: NotificationChange) {
        self.sink.push(EffectEvent::Notification {
            task_id: entry.notification_id,
            change,
        });
    }
}

#[cfg(target_os = "linux")]
fn change_for_close_reason(reason: u32) -> NotificationChange {
    match reason {
        1 => NotificationChange::Expired,
        3 => NotificationChange::Withdrawn,
        _ => NotificationChange::Dismissed,
    }
}
