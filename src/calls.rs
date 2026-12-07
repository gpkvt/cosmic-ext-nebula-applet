//! Opt-in call notification adapter for cosmic-ext-connect-applet.
//! KDE Connect does not publish a public telephony signal in the inspected
//! implementation. Only its incoming-call desktop notification is consumed.
use crate::{config::{Config, local_ip}, remote};
use futures_util::TryStreamExt;
use std::{collections::HashMap, net::Ipv4Addr, sync::Mutex, time::{Duration, Instant}};
use zbus::{Connection, MessageStream, Variant};

// Only operational status, never notification content or caller identity.
static STATUS: Mutex<String> = Mutex::new(String::new());

fn set_status(message: impl Into<String>) {
    if let Ok(mut status) = STATUS.lock() { *status = message.into(); }
}

pub fn status() -> String {
    STATUS.lock().map(|status| status.clone()).unwrap_or_default()
}

const KDE_SERVICE: &str = "io.github.hepp3n.kdeconnect";
const RULE: &str = "type='method_call',interface='org.freedesktop.Notifications',member='Notify',path='/org/freedesktop/Notifications',arg0='KDE Connect'";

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
    let reply = tokio::time::timeout(Duration::from_secs(2), connection.call_method(
        Some("org.freedesktop.DBus"), "/org/freedesktop/DBus", Some("org.freedesktop.DBus"),
        "GetConnectionUnixProcessID", &(name,),
    )).await.ok()?.ok()?;
    reply.body().deserialize().ok()
}

async fn run(options: Options) -> Result<(), String> {
    let verifier = Connection::session().await.map_err(|_| "Session bus unavailable.")?;
    let monitor = Connection::session().await.map_err(|_| "Session bus unavailable.")?;
    // Subscribe before enabling monitoring so notifications immediately after
    // BecomeMonitor are not lost before the stream is activated.
    let mut stream = MessageStream::from(monitor.clone());
    tokio::time::timeout(Duration::from_secs(3), monitor.call_method(
        Some("org.freedesktop.DBus"), "/org/freedesktop/DBus",
        Some("org.freedesktop.DBus.Monitoring"), "BecomeMonitor", &(vec![RULE], 0u32)))
        .await.map_err(|_| "Notification monitor setup timed out.")?
        .map_err(|_| "Session bus denied notification monitoring.")?;
    set_status("Listening for incoming KDE Connect calls.");
    let mut last_attempt: Option<Instant> = None;
    while Options::load() == Some(options) {
        let message = match tokio::time::timeout(Duration::from_secs(2), stream.try_next()).await {
            Ok(Ok(Some(message))) => message,
            Ok(Ok(None)) | Ok(Err(_)) => return Err("Notification monitor disconnected.".into()),
            Err(_) => continue,
        };
        let header = message.header();
        if !header.interface().is_some_and(|v| v.as_str() == "org.freedesktop.Notifications")
            || !header.member().is_some_and(|v| v.as_str() == "Notify") { continue; }
        let Some(sender) = header.sender() else { continue; };
        // notify-rust may use its own bus connection. Verify its Unix PID
        // matches the current KDE Connect service rather than trust appname.
        let body = message.body();
        // Keep notification contents inside this scope, never log, persist
        // or pass caller details to a remote command.
        let is_call = {
            type Notify<'a> = (&'a str, u32, &'a str, &'a str, &'a str, Vec<&'a str>, HashMap<&'a str, Variant<'a>>, i32);
            match body.deserialize::<Notify<'_>>() {
                Ok((app, _, _, summary, _, _, _, _)) => incoming(app, summary),
                Err(_) => false,
            }
        };
        if !is_call || Options::load() != Some(options) { continue; }
        let Some(service_pid) = process_id(&verifier, KDE_SERVICE).await else {
            set_status("Incoming notification ignored: KDE Connect service unavailable.");
            continue;
        };
        if process_id(&verifier, sender.as_str()).await != Some(service_pid) {
            set_status("Incoming notification ignored: sender could not be verified.");
            continue;
        }
        if Options::load() != Some(options) { continue; }
        if last_attempt.is_some_and(|last| last.elapsed() < Duration::from_secs(10)) { continue; }
        last_attempt = Some(Instant::now());
        if !remote::has_identity(options.ip) {
            set_status("Incoming call detected; projector is not registered.");
            continue;
        }
        set_status("Incoming call detected; checking projector.");
        // Bounded action; never retry a potentially delivered mute toggle.
        let outcome = remote::interrupt(options.ip, options.pause, options.mute).await;
        set_status(match outcome {
            Ok(report) => format!("Incoming call detected. {report}"),
            Err(error) => format!("Incoming call detected. {error}"),
        });
    }
    Ok(())
}

pub fn start() {
    let _ = std::thread::Builder::new().name("nebula-call-events".into()).spawn(|| {
        let Ok(runtime) = tokio::runtime::Builder::new_current_thread().enable_all().build() else { return; };
        runtime.block_on(async {
            loop {
                if let Some(options) = Options::load() {
                    if let Err(error) = run(options).await {
                        set_status(format!("Call integration unavailable: {error}"));
                        eprintln!("Nebula call integration unavailable: {error}");
                    }
                } else {
                    set_status("Call interruption disabled or settings incomplete.");
                }
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
        });
    });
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
}
