//! Calls to the desktop's notification service, and the signals about it.

use std::collections::HashMap;

use cuju_platform::{NotificationSpec, NotificationUrgency};
use zbus::MatchRule;
use zbus::blocking::fdo::DBusProxy;
use zbus::blocking::{Connection, MessageIterator};
use zbus::export::serde::Serialize;
use zbus::message::{Message, Type};
use zbus::zvariant::{DynamicType, Value};

use super::{Failure, NotificationSender, OnScreen};

const SERVICE: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";
const BUS: &str = "org.freedesktop.DBus";

/// The action that a click on the notification itself invokes.
const DEFAULT_ACTION: &str = "default";
/// Keeps the app's action ids apart from the ones that services give a meaning to.
const ACTION_PREFIX: &str = "app.";

const ERROR_FAILED: u32 = 500;
const ERROR_UNAVAILABLE: u32 = 503;

#[derive(Clone)]
pub(in crate::effects) struct Desktop {
    connection: Connection,
}

/// A notification that now shows.
pub(in crate::effects) struct Shown {
    pub(in crate::effects) service: String,
    pub(in crate::effects) id: u32,
    pub(in crate::effects) interactive: bool,
}

/// The service that runs, and what it can do.
struct Greeting {
    service: String,
    capabilities: Vec<String>,
}

/// What a signal tells. A `service` is the bus name of the one that sent it.
pub(in crate::effects) enum News {
    ActivationToken {
        service: String,
        id: u32,
        token: String,
    },
    Clicked {
        service: String,
        id: u32,
        action: Clicked,
    },
    Closed {
        service: String,
        id: u32,
        reason: u32,
    },
    ServiceLost {
        service: String,
    },
}

pub(in crate::effects) enum Clicked {
    Notification,
    Action(String),
}

impl Desktop {
    /// Also returns every message that comes in, in the order of the bus.
    pub(in crate::effects) fn new(connection: Connection) -> zbus::Result<(Self, MessageIterator)> {
        let messages = MessageIterator::from(&connection);
        if connection.is_bus() {
            let bus = DBusProxy::new(&connection)?;
            let rule = || MatchRule::builder().msg_type(Type::Signal);
            bus.add_match_rule(
                rule()
                    .sender(SERVICE)?
                    .interface(SERVICE)?
                    .path(PATH)?
                    .build(),
            )?;
            bus.add_match_rule(
                rule()
                    .sender(BUS)?
                    .interface(BUS)?
                    .member("NameOwnerChanged")?
                    .arg(0, SERVICE)?
                    .build(),
            )?;
        }
        Ok((Self { connection }, messages))
    }

    pub(in crate::effects) fn show(
        &self,
        sender: &NotificationSender,
        specification: &NotificationSpec,
        on_screen: &OnScreen,
    ) -> zbus::Result<Shown> {
        match self.notify(self.greet()?, sender, specification, on_screen) {
            // The service stopped meanwhile, and calling it again starts it again.
            Err(error) if is_gone(&error) => {
                self.notify(self.greet()?, sender, specification, on_screen)
            }
            shown => shown,
        }
    }

    /// Starts the service if need be.
    fn greet(&self) -> zbus::Result<Greeting> {
        let reply = self.call(SERVICE, "GetCapabilities", &())?;
        Ok(Greeting {
            service: sender_name(&reply),
            capabilities: reply.body().deserialize()?,
        })
    }

    /// Calls the service that answered the greeting, as the notification to replace is another app's
    /// in any other one.
    fn notify(
        &self,
        Greeting {
            service,
            capabilities,
        }: Greeting,
        sender: &NotificationSender,
        specification: &NotificationSpec,
        on_screen: &OnScreen,
    ) -> zbus::Result<Shown> {
        let can = |capability: &str| capabilities.iter().any(|known| known == capability);
        let interactive = can("actions");

        let mut hints =
            HashMap::from([("urgency", Value::from(urgency_level(specification.urgency)))]);
        if !sender.app_id.is_empty() {
            hints.insert("desktop-entry", Value::from(sender.app_id.as_str()));
        }
        let reply = self.call(
            service_or_default(&service),
            "Notify",
            &(
                sender.app_name.as_str(),
                on_screen
                    .id_with_tag(&service, &specification.tag)
                    .unwrap_or(0),
                "",
                specification.title.as_str(),
                body_text(specification, can("body-markup")),
                if interactive {
                    actions(specification)
                } else {
                    Vec::new()
                },
                hints,
                -1i32,
            ),
        )?;
        Ok(Shown {
            id: reply.body().deserialize()?,
            service,
            interactive,
        })
    }

    pub(in crate::effects) fn close(&self, service: &str, id: u32) -> zbus::Result<()> {
        self.call(service_or_default(service), "CloseNotification", &(id,))?;
        Ok(())
    }

    fn call<B>(&self, destination: &str, method: &str, body: &B) -> zbus::Result<Message>
    where
        B: Serialize + DynamicType,
    {
        self.connection
            .call_method(Some(destination), PATH, Some(SERVICE), method, body)
    }
}

/// `None` for a message about something else.
pub(in crate::effects) fn read_news(message: &Message) -> Option<News> {
    if message.message_type() != Type::Signal {
        return None;
    }
    let header = message.header();
    let interface = header.interface()?.as_str();
    let member = header.member()?.as_str();
    let service = sender_name(message);
    let body = message.body();
    if interface == BUS && member == "NameOwnerChanged" && service == BUS {
        let (name, old, _new): (&str, &str, &str) = body.deserialize().ok()?;
        return (name == SERVICE && !old.is_empty()).then(|| News::ServiceLost {
            service: old.to_owned(),
        });
    }
    if interface != SERVICE {
        return None;
    }
    match member {
        "ActivationToken" => {
            let (id, token) = body.deserialize().ok()?;
            Some(News::ActivationToken { service, id, token })
        }
        "ActionInvoked" => {
            let (id, action): (u32, &str) = body.deserialize().ok()?;
            let action = if action == DEFAULT_ACTION {
                Clicked::Notification
            } else {
                Clicked::Action(action.strip_prefix(ACTION_PREFIX)?.to_owned())
            };
            Some(News::Clicked {
                service,
                id,
                action,
            })
        }
        "NotificationClosed" => {
            let (id, reason) = body.deserialize().ok()?;
            Some(News::Closed {
                service,
                id,
                reason,
            })
        }
        _ => None,
    }
}

/// Empty without a bus, on a connection straight to the service.
fn sender_name(message: &Message) -> String {
    let header = message.header();
    header
        .sender()
        .map_or_else(String::new, ToString::to_string)
}

fn service_or_default(service: &str) -> &str {
    if service.is_empty() { SERVICE } else { service }
}

fn urgency_level(urgency: NotificationUrgency) -> u8 {
    match urgency {
        NotificationUrgency::Low => 0,
        NotificationUrgency::Normal => 1,
        NotificationUrgency::Critical => 2,
    }
}

fn actions(specification: &NotificationSpec) -> Vec<String> {
    let mut actions = vec![String::from(DEFAULT_ACTION), String::from("Open")];
    for action in &specification.actions {
        actions.extend([
            format!("{ACTION_PREFIX}{}", action.action_id),
            action.label.clone(),
        ]);
    }
    actions
}

/// The service has no subtitle, so it becomes the first line of the body.
fn body_text(specification: &NotificationSpec, markup: bool) -> String {
    let text = match (specification.subtitle.as_str(), specification.body.as_str()) {
        ("", body) => body.to_owned(),
        (subtitle, "") => subtitle.to_owned(),
        (subtitle, body) => format!("{subtitle}\n{body}"),
    };
    if !markup {
        return text;
    }
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Whether the service that was called does not run.
pub(in crate::effects) fn is_gone(error: &zbus::Error) -> bool {
    matches!(
        error,
        zbus::Error::MethodError(name, ..) if matches!(
            name.as_str(),
            "org.freedesktop.DBus.Error.ServiceUnknown"
                | "org.freedesktop.DBus.Error.NameHasNoOwner"
        )
    )
}

pub(in crate::effects) fn call_failure(error: &zbus::Error) -> Failure {
    if is_gone(error) {
        return (
            ERROR_UNAVAILABLE,
            String::from("No notification service is running"),
        );
    }
    match error {
        zbus::Error::MethodError(_, Some(message), _) => (ERROR_FAILED, message.clone()),
        zbus::Error::MethodError(name, None, _) => (ERROR_FAILED, name.to_string()),
        error => (
            ERROR_UNAVAILABLE,
            format!("The notification service cannot be reached: {error}"),
        ),
    }
}
