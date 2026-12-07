//! Opt-in call interruption: COSMIC Connect notifications or standard KDE Connect journal events.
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
    pub active: u64,
    pub active_detected: u64,
    pub detected: u64,
    pub rejected: u64,
    pub duplicates: u64,
    pub last_detection: String,
    pub last_interruption: String,
    pub end_monitor: String,
    pub last_restoration: String,
    pub ended: u64,
    last_candidate: Option<Instant>,
    last_verified: Option<Instant>,
}
impl Diagnostics {
    const fn new() -> Self {
        Self {
            monitor: String::new(), notifications: 0, incoming: 0, active: 0, active_detected: 0, detected: 0,
            rejected: 0, duplicates: 0, last_detection: String::new(),
            last_interruption: String::new(), end_monitor: String::new(), last_restoration: String::new(), ended: 0, last_candidate: None, last_verified: None,
        }
    }

    fn candidate(&mut self, event: CallEvent) {
        match event {
            CallEvent::Ringing => self.incoming = self.incoming.saturating_add(1),
            CallEvent::Active => self.active = self.active.saturating_add(1),
        }
        self.last_candidate = Some(Instant::now());
        self.last_detection = format!("{} notification matched; verifying sender.", event.label());
    }

    fn verified(&mut self, event: CallEvent) {
        match event {
            CallEvent::Ringing => self.detected = self.detected.saturating_add(1),
            CallEvent::Active => self.active_detected = self.active_detected.saturating_add(1),
        }
        self.last_verified = Some(Instant::now());
        self.last_detection = format!("{} detected and sender verified.", event.label());
    }

    fn reject(&mut self, reason: &str) {
        self.rejected = self.rejected.saturating_add(1);
        self.last_detection = reason.into();
    }

    pub fn detection_report(&self) -> String {
        let age = |when: Option<Instant>| when.map(|time| format!("{} s ago", time.elapsed().as_secs()))
            .unwrap_or_else(|| "never".into());
        format!("COSMIC Connect notifications: {}\nIncoming-call matches: {} · Verified: {}\nCall-in-progress matches: {} · Verified: {}\nVerified call ends: {}\nLast match: {} · Last verified: {}\nRejected: {} · Duplicates: {}\n{}",
            self.notifications, self.incoming, self.detected, self.active, self.active_detected, self.ended,
            age(self.last_candidate), age(self.last_verified), self.rejected, self.duplicates,
            if self.last_detection.is_empty() { "No call detected since applet start." } else { &self.last_detection })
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
const STANDARD_SERVICE: &str = "org.kde.kdeconnect";
const RULE: &str = "type='method_call',interface='org.freedesktop.Notifications',member='Notify',path='/org/freedesktop/Notifications',arg0='KDE Connect'";
// Observe new unique bus names so notify-rust's short-lived connection can
// be authenticated before Notify arrives. No unrelated message bodies are
// monitored apart from the bus daemon's ownership-change metadata.
const OWNER_RULE: &str = "type='signal',sender='org.freedesktop.DBus',interface='org.freedesktop.DBus',member='NameOwnerChanged',path='/org/freedesktop/DBus'";
const CREDENTIAL_TTL: Duration = Duration::from_secs(30);
const CREDENTIAL_LIMIT: usize = 64;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Options { ip: Ipv4Addr, pause: bool, mute: bool, outgoing: bool }

impl Options {
    fn load() -> Option<Self> {
        let config = Config::load().ok()?;
        if !config.call_enabled || !(config.call_pause || config.call_mute) { return None; }
        Some(Self { ip: local_ip(&config.ip).ok()?, pause: config.call_pause, mute: config.call_mute, outgoing: config.call_outgoing })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CallEvent { Ringing, Active }

impl CallEvent {
    fn label(self) -> &'static str {
        match self { Self::Ringing => "Incoming call", Self::Active => "Active call" }
    }
}

fn classify(app: &str, summary: &str) -> Option<CallEvent> {
    if app != "KDE Connect" { return None; }
    if summary.starts_with("📞 Incoming call from ") { Some(CallEvent::Ringing) }
    else if summary.starts_with("📞 Call in progress with ") { Some(CallEvent::Active) }
    else { None }
}

fn actions(options: Options, event: CallEvent) -> (bool, bool) {
    match event {
        CallEvent::Ringing => (options.pause, options.mute),
        // No direction flag: a talking event without a preceding observed
        // ring is the best available outgoing-call indication.
        CallEvent::Active if options.outgoing => (options.pause, options.mute),
        CallEvent::Active => (false, false),
    }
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
    service_identity_for(connection, KDE_SERVICE).await
}

async fn service_identity_for(connection: &Connection, service: &str) -> Option<ServiceIdentity> {
    let reply = tokio::time::timeout(Duration::from_millis(750), connection.call_method(
        Some("org.freedesktop.DBus"), "/org/freedesktop/DBus", Some("org.freedesktop.DBus"),
        "GetNameOwner", &(service,),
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

fn call_notification(message: &zbus::Message) -> Result<Option<CallEvent>, ()> {
    type Notify<'a> = (&'a str, u32, &'a str, &'a str, &'a str, Vec<&'a str>, HashMap<&'a str, Variant<'a>>, i32);
    message.body().deserialize::<Notify<'_>>()
        .map(|(app, _, _, summary, _, _, _, _)| classify(app, summary))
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
    // Prefer COSMIC Connect when both services are present.
    if service_identity(&verifier).await.is_none() {
        if let Some(service) = service_identity_for(&verifier, STANDARD_SERVICE).await {
            return run_standard(options, &verifier, service).await;
        }
    }
    run_cosmic(options, verifier).await
}

async fn run_cosmic(options: Options, verifier: Connection) -> Result<(), String> {
    update(|state| {
        state.end_monitor = "COSMIC Connect: no public call-end event; manual resume/unmute.".into();
        state.last_restoration.clear();
    });
    let monitor = Connection::session().await.map_err(|_| "Session bus unavailable.")?;
    let mut senders = VerifiedSenders::default();
    senders.set_service(service_identity(&verifier).await);
    let mut stream = monitor_stream(monitor).await?;
    set_monitor(if senders.service.is_some() {
        "Listening for KDE Connect calls; service identified."
    } else {
        "Listening for KDE Connect calls; service not currently registered."
    });
    let mut action: Option<tokio::task::JoinHandle<()>> = None;
    let outcome = loop {
        if Options::load() != Some(options) { break Ok(()); }
        let next = tokio::time::timeout(Duration::from_secs(2), stream.try_next()).await;
        let message = match next {
            Ok(Ok(Some(message))) => message,
            Ok(Ok(None)) | Ok(Err(_)) => break Err("Notification monitor disconnected.".into()),
            Err(_) => {
                let current = service_identity(&verifier).await;
                if current.is_none() && service_identity_for(&verifier, STANDARD_SERVICE).await.is_some() {
                    break Ok(());
                }
                senders.set_service(current);
                set_monitor(if senders.service.is_some() {
                    "Listening for KDE Connect calls; service identified."
                } else {
                    "Listening for KDE Connect calls; service not currently registered."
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
        let event = match call_notification(&message) {
            Ok(event) => event,
            Err(()) => {
                update(|state| state.last_detection = "KDE Connect notification received, but Notify arguments could not be decoded.".into());
                None
            }
        };
        let Some(event) = event else { continue; };
        if Options::load() != Some(options) { continue; }
        update(|state| state.candidate(event));
        let Some(sender) = header.sender() else {
            update(|state| state.reject("Call match rejected: missing sender."));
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
                "Call match rejected: KDE Connect service unavailable."
            } else {
                "Call match rejected: notification sender could not be authenticated (possibly disconnected)."
            }));
            continue;
        }
        update(|state| state.verified(event));
        if Options::load() != Some(options) {
            set_interruption("Skipped: call settings changed.");
            continue;
        }
        let (pause, mute) = actions(options, event);
        if !pause && !mute {
            update(|state| state.last_detection = format!("{} verified; no action enabled for this event.", event.label()));
            continue;
        }
        // No caller-based or time-based deduplication: without an end
        // event, a new ring may be another call from the same person.
        // Serialize commands, rechecking options after the prior action.
        if let Some(task) = action.take() { let _ = task.await; }
        if Options::load() != Some(options) { continue; }
        if !remote::has_identity(options.ip) {
            set_interruption("Skipped: projector is not registered.");
            continue;
        }
        set_interruption(format!("{} detected; checking projector.", event.label()));
        action = Some(tokio::spawn(async move {
            if Options::load() != Some(options) {
                set_interruption("Skipped: call settings changed.");
                return;
            }
            let outcome = remote::interrupt(options.ip, pause, mute).await;
            set_interruption(match outcome {
                Ok(report) => format!("{}: {report}", event.label()),
                Err(error) => format!("{}: interruption failed: {error}", event.label()),
            });
        }));
    };
    // A started command may already be on the wire. Let that bounded action
    // finish before restarting the monitor with changed settings.
    if let Some(task) = action { let _ = task.await; }
    outcome
}

// Standard KDE Connect's Linux pausemusic plugin logs these explicit
// transitions only when its "Mute system sound" option is enabled.
// Its telephony plugin logs callReceived separately from missedCall.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum JournalEvent { Ringing, Active, End }

fn journal_event(line: &str, pid: u32) -> Option<JournalEvent> {
    let entry: serde_json::Value = serde_json::from_str(line).ok()?;
    if entry.get("_PID")?.as_str()?.parse::<u32>().ok()? != pid { return None; }
    let message = entry.get("MESSAGE")?.as_str()?;
    // Qt's default category prefix can be absent, depending on its log
    // formatter. Require exact event text, not a match in arbitrary payloads.
    let message = message.strip_prefix("kdeconnect.plugin.telephony: ")
        .or_else(|| message.strip_prefix("kdeconnect.plugin.pausemusic: "))
        .unwrap_or(message);
    match message.trim() {
        "Creating notification with type: \"callReceived\"" => Some(JournalEvent::Ringing),
        "Muting system volume" => Some(JournalEvent::Active),
        "Unmuting system volume" => Some(JournalEvent::End),
        _ => None,
    }
}

async fn run_standard(options: Options, verifier: &Connection, service: ServiceIdentity) -> Result<(), String> {
    use tokio::io::AsyncBufReadExt;
    set_monitor("Standard KDE Connect: following call-related journal messages.");
    update(|state| {
        state.end_monitor = "Waiting for pausemusic debug events; see README setup.".into();
        state.last_restoration.clear();
    });
    let mut child = tokio::process::Command::new("journalctl")
        .args(["--user", "--follow", "--lines=0", "--output=json", "--no-pager",
            "--grep=Creating notification with type:|Muting system volume|Unmuting system volume"])
        .arg(format!("_PID={}", service.pid))
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true).spawn()
        .map_err(|error| format!("Standard KDE Connect journal monitor unavailable: {error}"))?;
    let stdout = child.stdout.take().ok_or("Journal stream unavailable.")?;
    let mut lines = tokio::io::BufReader::new(stdout).lines();
    let mut changes = None;
    let outcome = loop {
        if Options::load() != Some(options) { break Ok(()); }
        let line = match tokio::time::timeout(Duration::from_secs(2), lines.next_line()).await {
            Ok(Ok(Some(line))) => line,
            Ok(Ok(None)) | Ok(Err(_)) => break Err("Standard KDE Connect journal stream closed.".into()),
            Err(_) => {
                if service_identity_for(verifier, STANDARD_SERVICE).await.as_ref() != Some(&service)
                    || service_identity(verifier).await.is_some() { break Ok(()); }
                continue;
            }
        };
        let Some(event) = journal_event(&line, service.pid) else { continue; };
        if service_identity_for(verifier, STANDARD_SERVICE).await.as_ref() != Some(&service)
            || Options::load() != Some(options) || service_identity(verifier).await.is_some() { break Ok(()); }
        if event == JournalEvent::End {
            update(|state| {
                state.ended = state.ended.saturating_add(1);
                state.end_monitor = "Verified standard KDE Connect cancellation log received.".into();
            });
            if let Some(previous) = changes.take() {
                let result = remote::restore_call(options.ip, previous).await;
                update(|state| state.last_restoration = result.unwrap_or_else(|error| error));
            }
            continue;
        }
        let call = match event {
            JournalEvent::Ringing => CallEvent::Ringing,
            JournalEvent::Active => CallEvent::Active,
            JournalEvent::End => unreachable!(),
        };
        update(|state| { state.candidate(call); state.verified(call); });
        let (pause, mute) = actions(options, call);
        if !pause && !mute { continue; }
        if changes.is_some() {
            update(|state| state.duplicates = state.duplicates.saturating_add(1));
            continue;
        }
        if !remote::has_identity(options.ip) {
            set_interruption("Skipped: projector is not registered.");
            continue;
        }
        match remote::interrupt_tracked(options.ip, pause, mute).await {
            Ok((previous, report)) => {
                // A standby report, failed delivery or already-muted state
                // without a transmitted pause is not a tracked interruption.
                // Do not suppress a later verified start because of a no-op.
                if previous.needs_restore() {
                    changes = Some(previous);
                    update(|state| state.last_restoration = "Awaiting standard KDE Connect cancellation log.".into());
                }
                set_interruption(format!("{}: {report}", call.label()));
            }
            Err(error) => set_interruption(format!("{}: interruption failed: {error}", call.label())),
        }
    };
    if changes.is_some() {
        update(|state| state.last_restoration = "Monitoring stopped before a verified end; no automatic restore.".into());
    }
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
    fn only_documented_call_notifications_are_classified() {
        assert_eq!(classify("KDE Connect", "📞 Incoming call from Example"), Some(CallEvent::Ringing));
        assert_eq!(classify("KDE Connect", "📞 Call in progress with Example"), Some(CallEvent::Active));
        assert_eq!(classify("KDE Connect", "📵 Missed call from Example"), None);
        assert_eq!(classify("Other", "📞 Incoming call from Example"), None);
        assert_eq!(classify("KDE Connect", "SMS from Example"), None);
    }

    #[test]
    fn outgoing_calls_use_the_same_actions_when_enabled() {
        let options = Options { ip: Ipv4Addr::new(192, 168, 1, 20), pause: true, mute: true, outgoing: false };
        assert_eq!(actions(options, CallEvent::Ringing), (true, true));
        assert_eq!(actions(options, CallEvent::Active), (false, false));
        let enabled = Options { outgoing: true, ..options };
        assert_eq!(actions(enabled, CallEvent::Active), (true, true));
        assert_eq!(actions(Options { pause: false, mute: true, ..enabled }, CallEvent::Active), (false, true));
        assert_eq!(actions(Options { pause: true, mute: false, ..enabled }, CallEvent::Active), (true, false));
    }
    #[test]
    fn standard_journal_events_are_explicit_and_pid_bound() {
        let record = |pid: u32, message: &str| serde_json::json!({
            "_PID": pid.to_string(), "MESSAGE": message,
        }).to_string();
        let ring = "kdeconnect.plugin.telephony: Creating notification with type: \"callReceived\"";
        let start = "kdeconnect.plugin.pausemusic: Muting system volume";
        let end = "kdeconnect.plugin.pausemusic: Unmuting system volume";
        assert_eq!(journal_event(&record(123, ring), 123), Some(JournalEvent::Ringing));
        assert_eq!(journal_event(&record(123, start), 123), Some(JournalEvent::Active));
        assert_eq!(journal_event(&record(123, end), 123), Some(JournalEvent::End));
        assert_eq!(journal_event(&record(456, end), 123), None);
        assert_eq!(journal_event(&record(123, "Creating notification with type: \"missedCall\""), 123), None);
        assert_eq!(journal_event(&record(123, "notification expired"), 123), None);
    }

    #[test]
    fn repeated_cosmic_ringing_events_are_not_suppressed_by_caller_or_time() {
        let options = Options { ip: Ipv4Addr::new(192, 168, 1, 20), pause: true, mute: true, outgoing: false };
        let first = classify("KDE Connect", "📞 Incoming call from Example").unwrap();
        let second = classify("KDE Connect", "📞 Incoming call from Example").unwrap();
        assert_eq!(actions(options, first), (true, true));
        assert_eq!(actions(options, second), (true, true));
        assert_eq!(classify("KDE Connect", "📵 Missed call from Example"), None);
    }

    #[test]
    fn decodes_actual_notify_signature_without_retaining_caller_data() {
        let hints: HashMap<&str, Variant<'_>> = HashMap::new();
        let notification = zbus::Message::method_call("/org/freedesktop/Notifications", "Notify")
            .interface("org.freedesktop.Notifications")
            .destination("org.freedesktop.Notifications")
            .build(&("KDE Connect", 0u32, "call-start-symbolic", "📞 Incoming call from Example", "Device: Example", Vec::<&str>::new(), hints, 10_000i32)).unwrap();
        assert_eq!(call_notification(&notification), Ok(Some(CallEvent::Ringing)));
        let malformed = zbus::Message::method_call("/org/freedesktop/Notifications", "Notify")
            .build(&("KDE Connect",)).unwrap();
        assert_eq!(call_notification(&malformed), Err(()));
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
        let notification = zbus::Message::method_call("/org/freedesktop/Notifications", "Notify")
            .interface("org.freedesktop.Notifications")
            .destination(KDE_SERVICE)
            .build(&("KDE Connect", 0u32, "call-start-symbolic", "📞 Incoming call from Example", "Device: Example", Vec::<&str>::new(), hints, 10_000i32)).unwrap();
        client.send(&notification).await.unwrap();
        let message = tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                let message = stream.try_next().await.unwrap().unwrap();
                if message.header().member().is_some_and(|v| v.as_str() == "Notify") { break message; }
            }
        }).await.expect("monitor did not receive Notify");
        drop(client);
        assert_eq!(call_notification(&message), Ok(Some(CallEvent::Ringing)));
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
        assert!(state.detection_report().contains("No call detected"));
        state.candidate(CallEvent::Ringing);
        state.reject("Sender unavailable.");
        assert_eq!((state.incoming, state.detected, state.rejected), (1, 0, 1));
        state.candidate(CallEvent::Ringing);
        state.verified(CallEvent::Ringing);
        state.last_interruption = "Mute skipped.".into();
        state.monitor = "Reconnecting.".into();
        assert_eq!((state.incoming, state.detected, state.rejected), (2, 1, 1));
        assert!(state.detection_report().contains("Incoming-call matches: 2 · Verified: 1"));
        state.candidate(CallEvent::Active);
        state.verified(CallEvent::Active);
        assert_eq!((state.active, state.active_detected), (1, 1));
        assert_eq!(state.last_interruption, "Mute skipped.");
    }
}
