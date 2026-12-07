//! Opt-in call notification adapter for cosmic-ext-connect-applet.
//! KDE Connect does not publish a public telephony signal in the inspected
//! implementation. Only its incoming-call desktop notification is consumed.
use crate::{config::{Config, local_ip}, remote};
use futures_util::TryStreamExt;
use std::{collections::HashMap, net::Ipv4Addr, sync::Mutex, time::{Duration, Instant}};
use zbus::{Connection, MessageStream, Variant};

// No notification text, caller identity, sender names or PIDs are retained
// in diagnostics. Counters survive monitor restarts until applet exit.
#[derive(Clone, Debug)]
pub struct Diagnostics {
    pub monitor: String,
    pub notifications: u64,
    pub incoming: u64,
    pub detected: u64,
    pub rejected: u64,
    pub duplicates: u64,
    pub last_detection: String,
    pub last_interruption: String,
    last_candidate: Option<Instant>,
    last_verified: Option<Instant>,
}
impl Diagnostics {
    const fn new() -> Self {
        Self {
            monitor: String::new(), notifications: 0, incoming: 0, detected: 0,
            rejected: 0, duplicates: 0, last_detection: String::new(),
            last_interruption: String::new(), last_candidate: None, last_verified: None,
        }
    }

    fn candidate(&mut self) {
        self.incoming = self.incoming.saturating_add(1);
        self.last_candidate = Some(Instant::now());
        self.last_detection = "Incoming-call notification matched; verifying sender.".into();
    }

    fn verified(&mut self) {
        self.detected = self.detected.saturating_add(1);
        self.last_verified = Some(Instant::now());
        self.last_detection = "Incoming call detected and sender verified.".into();
    }

    fn reject(&mut self, reason: &str) {
        self.rejected = self.rejected.saturating_add(1);
        self.last_detection = reason.into();
    }

    pub fn detection_report(&self) -> String {
        let age = |when: Option<Instant>| when.map(|time| format!("{} s ago", time.elapsed().as_secs()))
            .unwrap_or_else(|| "never".into());
        format!("KDE Connect notifications: {}\nIncoming-call matches: {} (last: {})\nVerified incoming calls: {} (last: {})\nRejected: {} · Duplicates: {}\n{}",
            self.notifications, self.incoming, age(self.last_candidate), self.detected,
            age(self.last_verified), self.rejected, self.duplicates,
            if self.last_detection.is_empty() { "No incoming call detected since applet start." } else { &self.last_detection })
    }
}
static DIAGNOSTICS: Mutex<Diagnostics> = Mutex::new(Diagnostics::new());

fn update(f: impl FnOnce(&mut Diagnostics)) {
    if let Ok(mut state) = DIAGNOSTICS.lock() { f(&mut state); }
}
fn set_monitor(message: impl Into<String>) {
    update(|state| state.monitor = message.into());
}
fn set_interruption(message: impl Into<String>) {
    update(|state| state.last_interruption = message.into());
}
pub fn diagnostics() -> Diagnostics {
    DIAGNOSTICS.lock().map(|state| state.clone()).unwrap_or_else(|_| Diagnostics::new())
}

const KDE_SERVICE: &str = "io.github.hepp3n.kdeconnect";
const RULE: &str = "type='method_call',interface='org.freedesktop.Notifications',member='Notify',path='/org/freedesktop/Notifications',arg0='KDE Connect'";
// Observe new unique bus names so notify-rust's short-lived connection can
// be authenticated before Notify arrives. No unrelated message bodies are
// monitored apart from the bus daemon's ownership-change metadata.
const OWNER_RULE: &str = "type='signal',sender='org.freedesktop.DBus',interface='org.freedesktop.DBus',member='NameOwnerChanged',path='/org/freedesktop/DBus'";
const CREDENTIAL_TTL: Duration = Duration::from_secs(30);
const CREDENTIAL_LIMIT: usize = 64;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Options { ip: Ipv4Addr, pause: bool, mute: bool }

impl Options {
    fn load() -> Option<Self> {
        let config = Config::load().ok()?;
        if !config.call_enabled || !(config.call_pause || config.call_mute) { return None; }
        Some(Self { ip: local_ip(&config.ip).ok()?, pause: config.call_pause, mute: config.call_mute })
    }
}

fn incoming(app: &str, summary: &str) -> bool {
    app == "KDE Connect" && summary.starts_with("📞 Incoming call from ")
}

async fn process_id(connection: &Connection, name: &str) -> Option<u32> {
    let reply = tokio::time::timeout(Duration::from_millis(750), connection.call_method(
        Some("org.freedesktop.DBus"), "/org/freedesktop/DBus", Some("org.freedesktop.DBus"),
        "GetConnectionUnixProcessID", &(name,),
    )).await.ok()?.ok()?;
    reply.body().deserialize().ok()
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ServiceIdentity { owner: String, pid: u32 }

async fn service_identity(connection: &Connection) -> Option<ServiceIdentity> {
    let reply = tokio::time::timeout(Duration::from_millis(750), connection.call_method(
        Some("org.freedesktop.DBus"), "/org/freedesktop/DBus", Some("org.freedesktop.DBus"),
        "GetNameOwner", &(KDE_SERVICE,),
    )).await.ok()?.ok()?;
    let owner: String = reply.body().deserialize().ok()?;
    let pid = process_id(connection, &owner).await?;
    Some(ServiceIdentity { owner, pid })
}

#[derive(Default)]
struct VerifiedSenders {
    service: Option<ServiceIdentity>,
    names: HashMap<String, Instant>,
}
impl VerifiedSenders {
    fn set_service(&mut self, service: Option<ServiceIdentity>) {
        if self.service != service {
            self.names.clear();
            self.service = service;
        }
    }
    fn prune(&mut self) {
        self.names.retain(|_, seen| seen.elapsed() < CREDENTIAL_TTL);
    }
    fn remember(&mut self, name: &str, pid: Option<u32>) {
        self.prune();
        if self.service.as_ref().is_some_and(|service| pid == Some(service.pid)) {
            if self.names.len() >= CREDENTIAL_LIMIT {
                if let Some(oldest) = self.names.iter().min_by_key(|(_, seen)| *seen).map(|(name, _)| name.clone()) {
                    self.names.remove(&oldest);
                }
            }
            self.names.insert(name.to_owned(), Instant::now());
        }
    }
    fn verified(&mut self, name: &str) -> bool {
        self.prune();
        self.service.as_ref().is_some_and(|service| service.owner == name || self.names.contains_key(name))
    }
}

fn is_incoming_notification(message: &zbus::Message) -> Result<bool, ()> {
    type Notify<'a> = (&'a str, u32, &'a str, &'a str, &'a str, Vec<&'a str>, HashMap<&'a str, Variant<'a>>, i32);
    message.body().deserialize::<Notify<'_>>()
        .map(|(app, _, _, summary, _, _, _, _)| incoming(app, summary))
        .map_err(|_| ())
}

async fn monitor_stream(monitor: Connection) -> Result<MessageStream, String> {
    let stream = MessageStream::from(monitor.clone());
    // NameOwnerChanged is delivered before Notify from a newly connected
    // client. Capture only verified KDE Connect names, bounded and short lived.
    tokio::time::timeout(Duration::from_secs(3), monitor.call_method(
        Some("org.freedesktop.DBus"), "/org/freedesktop/DBus",
        Some("org.freedesktop.DBus.Monitoring"), "BecomeMonitor", &(vec![RULE, OWNER_RULE], 0u32)))
        .await.map_err(|_| "Notification monitor setup timed out.")?
        .map_err(|_| "Session bus denied notification monitoring.")?;
    Ok(stream)
}

async fn run(options: Options) -> Result<(), String> {
    let verifier = Connection::session().await.map_err(|_| "Session bus unavailable.")?;
    let monitor = Connection::session().await.map_err(|_| "Session bus unavailable.")?;
    let mut senders = VerifiedSenders::default();
    senders.set_service(service_identity(&verifier).await);
    let mut stream = monitor_stream(monitor).await?;
    set_monitor(if senders.service.is_some() {
        "Listening for KDE Connect incoming calls; service identified."
    } else {
        "Listening for KDE Connect incoming calls; service not currently registered."
    });
    let mut last_attempt: Option<Instant> = None;
    let mut action: Option<tokio::task::JoinHandle<()>> = None;
    let outcome = loop {
        if Options::load() != Some(options) { break Ok(()); }
        let message = match tokio::time::timeout(Duration::from_secs(2), stream.try_next()).await {
            Ok(Ok(Some(message))) => message,
            Ok(Ok(None)) | Ok(Err(_)) => break Err("Notification monitor disconnected.".into()),
            Err(_) => {
                let current = service_identity(&verifier).await;
                senders.set_service(current);
                set_monitor(if senders.service.is_some() {
                    "Listening for KDE Connect incoming calls; service identified."
                } else {
                    "Listening for KDE Connect incoming calls; service not currently registered."
                });
                continue;
            }
        };
        let header = message.header();
        if header.interface().is_some_and(|v| v.as_str() == "org.freedesktop.DBus")
            && header.member().is_some_and(|v| v.as_str() == "NameOwnerChanged")
            && header.sender().is_some_and(|v| v.as_str() == "org.freedesktop.DBus") {
            if let Ok((name, old, new)) = message.body().deserialize::<(String, String, String)>() {
                if name == KDE_SERVICE {
                    senders.set_service(service_identity(&verifier).await);
                } else if name.starts_with(':') && old.is_empty() && new == name && senders.service.is_some() {
                    // Query this unique connection before it sends its short-lived notification.
                    let pid = process_id(&verifier, &name).await;
                    senders.remember(&name, pid);
                }
            }
            continue;
        }
        if !header.interface().is_some_and(|v| v.as_str() == "org.freedesktop.Notifications")
            || !header.member().is_some_and(|v| v.as_str() == "Notify") { continue; }
        update(|state| state.notifications = state.notifications.saturating_add(1));
        // Inspect only the first four fields semantically. Do not retain or
        // log the body, notification hints, actions, or any caller data.
        let is_call = match is_incoming_notification(&message) {
            Ok(is_call) => is_call,
            Err(()) => {
                update(|state| state.last_detection = "KDE Connect notification received, but Notify arguments could not be decoded.".into());
                false
            }
        };
        if !is_call || Options::load() != Some(options) { continue; }
        update(Diagnostics::candidate);
        let Some(sender) = header.sender() else {
            update(|state| state.reject("Incoming-call match rejected: missing sender."));
            continue;
        };
        // Query the short-lived sender FIRST rather than spending its
        // remaining lifetime looking up the stable service. Recheck the
        // service owner so cached evidence cannot survive a service restart.
        let (pid, current) = tokio::join!(process_id(&verifier, sender.as_str()), service_identity(&verifier));
        senders.set_service(current);
        senders.remember(sender.as_str(), pid);
        if !senders.verified(sender.as_str()) {
            update(|state| state.reject(if senders.service.is_none() {
                "Incoming-call match rejected: KDE Connect service unavailable."
            } else {
                "Incoming-call match rejected: notification sender could not be authenticated (possibly disconnected)."
            }));
            continue;
        }
        update(Diagnostics::verified);
        if Options::load() != Some(options) {
            set_interruption("Skipped: call settings changed.");
            continue;
        }
        if last_attempt.is_some_and(|last| last.elapsed() < Duration::from_secs(10))
            || action.as_ref().is_some_and(|task| !task.is_finished()) {
            update(|state| state.duplicates = state.duplicates.saturating_add(1));
            continue;
        }
        last_attempt = Some(Instant::now());
        if !remote::has_identity(options.ip) {
            set_interruption("Skipped: projector is not registered.");
            continue;
        }
        set_interruption("Incoming call detected; checking projector.");
        // Keep listening while the bounded hardware action runs, including
        // while a cold connection is being established.
        action = Some(tokio::spawn(async move {
            if Options::load() != Some(options) {
                set_interruption("Skipped: call settings changed.");
                return;
            }
            let outcome = remote::interrupt(options.ip, options.pause, options.mute).await;
            set_interruption(match outcome {
                Ok(report) => report,
                Err(error) => format!("Interruption failed: {error}"),
            });
        }));
    };
    // A started command may already be on the wire. Let that bounded action
    // finish before restarting the monitor with changed settings.
    if let Some(task) = action { let _ = task.await; }
    outcome
}

pub fn start() {
    set_monitor("Call monitor starting.");
    if std::thread::Builder::new().name("nebula-call-events".into()).spawn(|| {
        let Ok(runtime) = tokio::runtime::Builder::new_current_thread().enable_all().build() else {
            set_monitor("Call monitor runtime could not start.");
            return;
        };
        runtime.block_on(async {
            loop {
                if let Some(options) = Options::load() {
                    if let Err(error) = run(options).await {
                        set_monitor(format!("Call integration unavailable: {error}"));
                        eprintln!("Nebula call integration unavailable: {error}");
                    }
                } else {
                    set_monitor("Call interruption disabled or settings incomplete.");
                }
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
        });
    }).is_err() { set_monitor("Call monitor thread could not start."); }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_incoming_calls_trigger() {
        assert!(incoming("KDE Connect", "📞 Incoming call from Example"));
        assert!(!incoming("KDE Connect", "📞 Call in progress with Example"));
        assert!(!incoming("KDE Connect", "📵 Missed call from Example"));
        assert!(!incoming("Other", "📞 Incoming call from Example"));
        assert!(!incoming("KDE Connect", "SMS from Example"));
    }
    #[test]
    fn decodes_actual_notify_signature_without_retaining_caller_data() {
        let hints: HashMap<&str, Variant<'_>> = HashMap::new();
        let notification = zbus::Message::method_call("/org/freedesktop/Notifications", "Notify").unwrap()
            .interface("org.freedesktop.Notifications").unwrap()
            .destination("org.freedesktop.Notifications").unwrap()
            .build(&("KDE Connect", 0u32, "call-start-symbolic", "📞 Incoming call from Example", "Device: Example", Vec::<&str>::new(), hints, 10_000i32)).unwrap();
        assert_eq!(is_incoming_notification(&notification), Ok(true));
        let malformed = zbus::Message::method_call("/org/freedesktop/Notifications", "Notify").unwrap()
            .build(&("KDE Connect",)).unwrap();
        assert_eq!(is_incoming_notification(&malformed), Err(()));
    }

    #[tokio::test]
    async fn private_bus_monitor_receives_notify_and_verifies_short_lived_sender() {
        use tokio::io::{AsyncBufReadExt, BufReader};
        // Isolated session bus, never the desktop bus or real notifications.
        let mut daemon = tokio::process::Command::new("dbus-daemon")
            .args(["--session", "--nofork", "--print-address=1"])
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true)
            .spawn().expect("dbus-daemon is required for the private-bus test");
        let mut reader = BufReader::new(daemon.stdout.take().unwrap());
        let mut address = String::new();
        tokio::time::timeout(Duration::from_secs(3), reader.read_line(&mut address)).await.unwrap().unwrap();
        let address = address.trim();
        assert!(!address.is_empty());
        let service = zbus::connection::Builder::address(address).name(KDE_SERVICE).build().await.unwrap();
        let verifier = zbus::connection::Builder::address(address).build().await.unwrap();
        let monitor = zbus::connection::Builder::address(address).build().await.unwrap();
        let mut stream = monitor_stream(monitor).await.unwrap();
        let mut senders = VerifiedSenders::default();
        senders.set_service(service_identity(&verifier).await);
        assert!(senders.service.is_some());
        // notify-rust opens a separate client bus connection. Capture its
        // ownership signal using the exact same monitor rules as production.
        let client = zbus::connection::Builder::address(address).build().await.unwrap();
        let client_name = client.unique_name().unwrap().as_str().to_owned();
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                let message = stream.try_next().await.unwrap().unwrap();
                if message.header().member().is_some_and(|v| v.as_str() == "NameOwnerChanged") {
                    if let Ok((name, old, new)) = message.body().deserialize::<(String, String, String)>() {
                        if name == client_name && old.is_empty() && new == name {
                            senders.remember(&name, process_id(&verifier, &name).await);
                            break;
                        }
                    }
                }
            }
        }).await.expect("monitor did not receive unique-name registration");
        assert!(senders.verified(&client_name));
        let hints: HashMap<&str, Variant<'_>> = HashMap::new();
        let notification = zbus::Message::method_call("/org/freedesktop/Notifications", "Notify").unwrap()
            .interface("org.freedesktop.Notifications").unwrap()
            .destination(KDE_SERVICE).unwrap()
            .build(&("KDE Connect", 0u32, "call-start-symbolic", "📞 Incoming call from Example", "Device: Example", Vec::<&str>::new(), hints, 10_000i32)).unwrap();
        client.send(&notification).await.unwrap();
        let message = tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                let message = stream.try_next().await.unwrap().unwrap();
                if message.header().member().is_some_and(|v| v.as_str() == "Notify") { break message; }
            }
        }).await.expect("monitor did not receive Notify");
        drop(client);
        assert_eq!(is_incoming_notification(&message), Ok(true));
        assert_eq!(message.header().sender().unwrap().as_str(), client_name);
        senders.set_service(service_identity(&verifier).await);
        assert!(senders.verified(&client_name));
        drop(service);
        // kill_on_drop terminates the private daemon even on test failure.
    }

    #[test]
    fn verified_short_lived_sender_survives_disconnect_but_not_service_restart() {
        let mut senders = VerifiedSenders::default();
        senders.set_service(Some(ServiceIdentity { owner: ":1.1".into(), pid: 123 }));
        senders.remember(":1.2", Some(123));
        senders.remember(":1.3", Some(456));
        senders.remember(":1.4", None);
        assert!(senders.verified(":1.1"));
        assert!(senders.verified(":1.2"));
        assert!(!senders.verified(":1.3"));
        assert!(!senders.verified(":1.4"));
        // Even a recycled PID must not preserve old verification.
        senders.set_service(Some(ServiceIdentity { owner: ":1.5".into(), pid: 123 }));
        assert!(!senders.verified(":1.2"));
    }
    #[test]
    fn diagnostics_distinguish_candidate_verified_and_action_outcome() {
        let mut state = Diagnostics::new();
        assert!(state.detection_report().contains("No incoming call detected"));
        state.candidate();
        state.reject("Sender unavailable.");
        assert_eq!((state.incoming, state.detected, state.rejected), (1, 0, 1));
        state.candidate();
        state.verified();
        state.last_interruption = "Mute skipped.".into();
        state.monitor = "Reconnecting.".into();
        assert_eq!((state.incoming, state.detected, state.rejected), (2, 1, 1));
        assert!(state.detection_report().contains("Verified incoming calls: 1"));
        assert_eq!(state.last_interruption, "Mute skipped.");
    }
}
