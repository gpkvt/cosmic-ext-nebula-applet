//! Local USB serial control for the Capsule 3 Laser IR remote.
use std::{
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    os::{
        fd::AsRawFd,
        unix::fs::{FileTypeExt, OpenOptionsExt},
    },
    path::Path,
    time::{Duration, Instant},
};

const PORT_DIR: &str = "/dev/serial/by-id";
const IO_TIMEOUT: Duration = Duration::from_secs(2);
// Captured Capsule 3 Laser Power entry from Nebular.ir: NEC address
// 88 00 00 00, command 10 00 00 00 (little-endian fields).
const CAPSULE_3_LASER_POWER: &str = "ir tx NEC 88 10";

pub(crate) fn valid_port(port: &str) -> bool {
    let path = Path::new(port);
    path.parent() == Some(Path::new(PORT_DIR))
        && path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| {
                name.starts_with("usb-Flipper_Devices_Inc.")
                    && name.ends_with("-if00")
                    && name
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || b"_.-".contains(&byte))
            })
}

/// List attached Flipper serial devices without opening their consoles.
pub async fn available_ports() -> Vec<String> {
    tokio::task::spawn_blocking(|| {
        let Ok(entries) = std::fs::read_dir(PORT_DIR) else {
            return Vec::new();
        };
        entries
            .flatten()
            .filter_map(|entry| {
                let path = entry.path();
                let name = path.to_str()?;
                (valid_port(name)
                    && path
                        .metadata()
                        .is_ok_and(|metadata| metadata.file_type().is_char_device()))
                .then(|| name.to_owned())
            })
            .collect()
    })
    .await
    .unwrap_or_default()
}

/// Use the configured port if it is connected, or auto-select only when one is present.
pub fn select_port<'a>(ports: &'a [String], configured: &str) -> Option<&'a str> {
    if configured.is_empty() {
        let [port] = ports else { return None };
        Some(port)
    } else {
        ports
            .iter()
            .find(|port| port.as_str() == configured)
            .map(String::as_str)
    }
}

#[derive(Clone, Debug)]
pub struct AppRestore {
    pub name: String,
    pub path: String,
}

pub(crate) fn valid_loader_value(value: &str) -> bool {
    !value.is_empty() && value.len() <= 240
        && !value.chars().any(|ch| ch.is_control() || matches!(ch, '"' | '\\'))
}

pub(crate) fn valid_app_path(path: &str) -> bool {
    valid_loader_value(path) && path.ends_with(".fap")
        && path.strip_prefix("/ext/").is_some_and(|tail| {
            tail.split('/').all(|part| !matches!(part, "" | "." | ".."))
        })
}

pub(crate) fn transmit_power(
    port: &str,
    app_restore: Option<AppRestore>,
    confirmed_standby: impl Fn() -> bool,
) -> Result<String, String> {
    if !valid_port(port) {
        return Err("Select the Flipper Zero USB serial path in Advanced settings.".into());
    }
    let mut device = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(port)
        .map_err(|error| format!("Cannot open Flipper USB serial port: {error}"))?;
    device
        .try_lock()
        .map_err(|error| format!("Cannot lock Flipper USB serial port: {error}"))?;
    let fd = device.as_raw_fd();
    let mut previous = std::mem::MaybeUninit::uninit();
    // tcgetattr initializes the provided structure on success. The file owns
    // the descriptor for the whole transaction.
    if unsafe { libc::tcgetattr(fd, previous.as_mut_ptr()) } != 0 {
        return Err(format!(
            "Cannot read Flipper serial settings: {}",
            io::Error::last_os_error()
        ));
    }
    let previous = unsafe { previous.assume_init() };
    let mut raw = previous;
    unsafe { libc::cfmakeraw(&mut raw) };
    if unsafe { libc::tcsetattr(fd, libc::TCSANOW, &raw) } != 0 {
        return Err(format!(
            "Cannot configure Flipper serial port: {}",
            io::Error::last_os_error()
        ));
    }

    let result = send_power(|command| exchange(&mut device, command), std::thread::sleep, app_restore.as_ref(), confirmed_standby);
    // Restore the terminal even when the command outcome is unknown.
    unsafe { libc::tcsetattr(fd, libc::TCSANOW, &previous) };
    result
}

const LOADER_INFO: &str = "loader info";
const NO_APP: &str = "No application is running";
const SETTLE: Duration = Duration::from_secs(1);
const POLL_DELAY: Duration = Duration::from_millis(500);
const LOADER_POLLS: usize = 6;
const MAX_BACK_TAPS: usize = 4;

#[derive(Debug)]
struct RunningApp {
    name: String,
    target: String,
}

fn running_app(reply: &str) -> Result<Option<&str>, String> {
    let reply = reply.trim();
    if reply == NO_APP {
        return Ok(None);
    }
    reply.strip_prefix("Application \"")
        .and_then(|text| text.strip_suffix("\" is running"))
        .filter(|name| valid_loader_value(name))
        .map(Some)
        .ok_or_else(|| "Unrecognized Flipper loader state.".into())
}

fn loader_state(exchange: &mut impl FnMut(&str) -> Result<String, String>) -> Result<Option<String>, String> {
    running_app(&exchange(LOADER_INFO)?).map(|name| name.map(str::to_owned))
}

fn listed_app(reply: &str, name: &str) -> bool {
    reply.lines().any(|line| line.strip_prefix('\t').is_some_and(|entry| entry.trim_end() == name))
}

// Official firmware uses the FAP filename without its extension as the AppID.
// A one-shot top snapshot exposes that ID alongside the running thread name.
// Do not guess filenames from display names or accept ambiguous thread matches.
fn external_app_id(reply: &str, name: &str) -> Option<String> {
    if !reply.lines().any(|line| line.trim_start().starts_with("AppID") && line.contains("Name") && line.contains("State")) {
        return None;
    }
    let mut ids = reply.lines().filter_map(|line| {
        let (id, rest) = line.trim_start().split_once(char::is_whitespace)?;
        let tail = rest.trim_start().strip_prefix(name)?;
        if !tail.starts_with(char::is_whitespace) {
            return None;
        }
        let fields: Vec<_> = tail.split_whitespace().collect();
        if fields.len() != 7 || fields[1].parse::<i32>().is_err() || !fields[2].starts_with("0x")
            || !valid_loader_value(id) || id.contains('/') || id == "." || id == ".." {
            return None;
        }
        Some(id)
    });
    let first = ids.next()?;
    if ids.any(|id| id != first) { return None; }
    Some(first.into())
}

fn unique_fap(reply: &str, id: &str) -> Option<String> {
    let filename = format!("{id}.fap");
    let mut paths = reply.lines().filter_map(|line| {
        let (path, size) = line.trim().strip_prefix("[F] ")?.rsplit_once(' ')?;
        if !size.strip_suffix('b')?.parse::<u64>().ok().is_some_and(|n| n > 0) {
            return None;
        }
        if !path.starts_with("/ext/apps/") || !valid_app_path(path)
            || path.rsplit('/').next()? != filename {
            return None;
        }
        Some(path)
    });
    let first = paths.next()?;
    if paths.any(|path| path != first) { return None; }
    Some(first.into())
}

fn verify_fap(exchange: &mut impl FnMut(&str) -> Result<String, String>, path: &str) -> Result<(), String> {
    if !valid_app_path(path) {
        return Err("Invalid Flipper app path.".into());
    }
    let reply = exchange(&format!("storage stat \"{path}\""))?;
    if reply.trim().strip_prefix("File, size: ")
        .and_then(|size| size.strip_suffix('b'))
        .and_then(|size| size.parse::<u64>().ok())
        .is_some_and(|size| size > 0) {
        Ok(())
    } else {
        Err("Could not verify the Flipper app file.".into())
    }
}

fn resolve_app(
    exchange: &mut impl FnMut(&str) -> Result<String, String>,
    name: String,
    configured: Option<&AppRestore>,
) -> Result<RunningApp, String> {
    // A user-provided exact mapping can disambiguate apps outside /ext/apps.
    let target = if let Some(app) = configured.filter(|app| app.name == name) {
        verify_fap(exchange, &app.path)?;
        app.path.clone()
    } else if listed_app(&exchange("loader list")?, &name) {
        name.clone()
    } else {
        let snapshot = exchange("top 0")?;
        let id = external_app_id(&snapshot, &name)
            .ok_or_else(|| format!("Cannot identify the app ID for {name}."))?;
        let files = exchange("storage tree /ext/apps")?;
        let path = unique_fap(&files, &id)
            .ok_or_else(|| format!("Cannot identify a unique installed FAP for {name} ({id})."))?;
        verify_fap(exchange, &path)?;
        path
    };
    Ok(RunningApp { name, target })
}

// Use the normal UI exit path, not loader close/FuriSignalExit: some
// scene-based apps bypass worker cleanup on the latter and can reboot.
// The official GUI drops a short event without a preceding press and
// view_dispatcher waits for release before exiting, so send all three.
fn back_tap(
    exchange: &mut impl FnMut(&str) -> Result<String, String>,
    pause: &mut impl FnMut(Duration),
) -> Result<(), String> {
    let press = exchange("input send back press")?;
    if !press.trim().is_empty() {
        return Err("Flipper rejected the Back press.".into());
    }
    pause(Duration::from_millis(80));
    let short = exchange("input send back short")?;
    let release = exchange("input send back release")?;
    if !short.trim().is_empty() || !release.trim().is_empty() {
        return Err("Flipper returned an unexpected Back event reply.".into());
    }
    Ok(())
}

fn exit_app(
    exchange: &mut impl FnMut(&str) -> Result<String, String>,
    pause: &mut impl FnMut(Duration),
    previous: &str,
) -> Result<(), String> {
    for _ in 0..MAX_BACK_TAPS {
        back_tap(exchange, pause)?;
        pause(SETTLE);
        // Wait twice before sending another Back. Never press Back on a
        // different app or after observing idle. Never confirm dialogs.
        match loader_state(exchange)?.as_deref() {
            None => {
                pause(POLL_DELAY);
                return match loader_state(exchange)? {
                    None => Ok(()),
                    Some(_) => Err("Another app started while the loader was settling.".into()),
                };
            }
            Some(name) if name == previous => {}
            _ => return Err("Another app started during the exit sequence.".into()),
        }
        pause(POLL_DELAY);
        match loader_state(exchange)?.as_deref() {
            None => {
                pause(POLL_DELAY);
                return match loader_state(exchange)? {
                    None => Ok(()),
                    Some(_) => Err("Another app started while the loader was settling.".into()),
                };
            }
            Some(name) if name == previous => {}
            _ => return Err("Another app started during the exit sequence.".into()),
        }
    }
    Err("Flipper app did not exit after bounded Back navigation; no confirmation was forced.".into())
}

fn restore_app(
    exchange: &mut impl FnMut(&str) -> Result<String, String>,
    pause: &mut impl FnMut(Duration),
    app: &RunningApp,
) -> Result<String, String> {
    pause(POLL_DELAY);
    match loader_state(exchange)?.as_deref() {
        Some(name) if name == app.name => return Ok(format!(" {} is running again.", app.name)),
        None => {}
        _ => return Err("Another Flipper app is active; it was left alone.".into()),
    }
    // Never replay a launch even if the reply is lost. No further writes
    // are safe on a console that has lost synchronization.
    let reply = exchange(&format!("loader open \"{}\"", app.target))?;
    pause(SETTLE);
    for _ in 0..LOADER_POLLS {
        match loader_state(exchange)?.as_deref() {
            Some(name) if name == app.name => return Ok(format!(" {} reopened.", app.name)),
            None => {}
            _ => return Err("A different Flipper app is running; it was left alone.".into()),
        }
        if !reply.trim().is_empty() {
            return Err("Flipper returned an unexpected launch reply.".into());
        }
        pause(POLL_DELAY);
    }
    Err("Flipper did not confirm the previous app restarted.".into())
}

fn send_power(
    mut exchange: impl FnMut(&str) -> Result<String, String>,
    mut pause: impl FnMut(Duration),
    app_restore: Option<&AppRestore>,
    confirmed_standby: impl Fn() -> bool,
) -> Result<String, String> {
    let info = exchange("info device").map_err(|error| format!("Flipper device check failed: {error}"))?;
    if !info.to_ascii_lowercase().contains("firmware") {
        return Err("The USB device did not return Flipper firmware information.".into());
    }
    if !confirmed_standby() {
        return Err("Authenticated standby is no longer established. No IR command sent.".into());
    }
    let name = loader_state(&mut exchange)
        .map_err(|error| format!("Flipper loader inspection failed: {error}. No IR command sent."))?;
    let app = if let Some(name) = name {
        let app = resolve_app(&mut exchange, name, app_restore)
            .map_err(|error| format!("{error} The app was left open; no IR command sent."))?;
        if loader_state(&mut exchange)?.as_deref() != Some(app.name.as_str()) || !confirmed_standby() {
            return Err("Flipper app or projector state changed before close. No IR command sent.".into());
        }
        exit_app(&mut exchange, &mut pause, &app.name)
            .map_err(|error| format!("{} exit not confirmed: {error}. No IR command sent.", app.name))?;
        Some(app)
    } else {
        None
    };

    // Restore after a completed IR reply (success or rejection) and if
    // projector authorization expired. If transport broke, avoid sending
    // anything more to the potentially reset or desynchronized device.
    let mut transport_failed = false;
    let ir = send_ir(&mut |command| {
        let result = exchange(command);
        transport_failed = result.is_err();
        result
    }, confirmed_standby);
    let restored = match app {
        Some(app) if transport_failed => Err(format!("{} was closed; serial transport failed, so it was not reopened automatically.", app.name)),
        Some(app) => restore_app(&mut exchange, &mut pause, &app)
            .map_err(|error| format!("{} restart unconfirmed: {error}", app.name)),
        None => Ok(String::new()),
    };
    match (ir, restored) {
        (Ok(()), Ok(note)) => Ok(format!("Flipper accepted the Capsule 3 Laser IR command.{note}")),
        (Ok(()), Err(error)) => Ok(format!("Flipper accepted the Capsule 3 Laser IR command. {error}")),
        (Err(error), Ok(note)) => Err(format!("{error}{note}")),
        (Err(error), Err(restore)) => Err(format!("{error} {restore}")),
    }
}

fn send_ir(
    exchange: &mut impl FnMut(&str) -> Result<String, String>,
    confirmed_standby: impl FnOnce() -> bool,
) -> Result<(), String> {
    if !confirmed_standby() {
        return Err("Authenticated standby is no longer established. No IR command sent.".into());
    }
    // Official Flipper firmware returns to the prompt without printing on
    // success. A busy emitter or uncertain serial write must not be retried.
    let response = exchange(CAPSULE_3_LASER_POWER)
        .map_err(|error| format!("Flipper IR outcome unknown: {error}"))?;
    let output = response.trim();
    let lower = output.to_ascii_lowercase();
    if output.is_empty() {
        Ok(())
    } else if lower.contains("infrared is busy") {
        Err("Flipper infrared is busy. Close any active IR operation and try again.".into())
    } else if ["wrong arguments", "usage:", "unknown command"].iter().any(|message| lower.contains(message)) {
        Err("Flipper rejected the IR command. Check the firmware's ir tx support.".into())
    } else {
        let detail = output.chars()
            .map(|ch| if ch.is_ascii_graphic() || ch == ' ' { ch } else { ' ' })
            .collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ");
        let mut detail = detail.chars();
        let preview: String = detail.by_ref().take(140).collect();
        let suffix = if detail.next().is_some() { "…" } else { "" };
        Err(format!("Flipper IR transmission unconfirmed. Console response: {preview}{suffix}"))
    }
}

// Read only the body following the echoed command and ending at a complete
// prompt on its own line. Earlier serial traffic cannot complete this reply.
fn response_body<'a>(text: &'a str, command: &str) -> Option<&'a str> {
    let (_, after_echo) = text.split_once(command)?;
    let after_echo = after_echo.strip_prefix("\r\n").or_else(|| after_echo.strip_prefix('\n'))?;
    if after_echo == ">: " {
        Some("")
    } else {
        after_echo.strip_suffix("\n>: ")
    }
}

// Keep diagnostics independent of the desktop's stderr routing and never
// expose an SD-card launch path in the serial phase.
fn command_phase(command: &str) -> &str {
    if command.starts_with("loader open ") { "loader open" }
    else if command.starts_with("storage stat ") { "storage stat" }
    else { command }
}

fn report_phase<T>(command: &str, result: Result<T, String>) -> Result<T, String> {
    result.map_err(|error| format!("Flipper serial command [{}]: {error}", command_phase(command)))
}

fn exchange(device: &mut File, command: &str) -> Result<String, String> {
    eprintln!("Nebula Flipper serial: {}", command_phase(command));
    report_phase(command, exchange_inner(device, command))
}

fn exchange_inner(device: &mut File, command: &str) -> Result<String, String> {
    // Large read-only inventory replies are still bounded.
    let inventory = matches!(command, "top 0" | "storage tree /ext/apps");
    let (timeout, limit) = if inventory { (Duration::from_secs(5), 32768) } else { (IO_TIMEOUT, 8192) };
    let deadline = Instant::now() + timeout;
    let fd = device.as_raw_fd();
    wait_ready(fd, libc::POLLOUT, deadline)?;
    device
        .write_all(format!("{command}\r").as_bytes())
        .map_err(|error| error.to_string())?;
    let mut reply = Vec::new();
    while reply.len() < limit {
        wait_ready(fd, libc::POLLIN, deadline)?;
        let mut bytes = [0; 512];
        match device.read(&mut bytes) {
            Ok(0) => return Err("Flipper serial port closed.".into()),
            Ok(count) => reply.extend_from_slice(&bytes[..count]),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => continue,
            Err(error) => return Err(error.to_string()),
        }
        let text = String::from_utf8_lossy(&reply);
        if let Some(response) = response_body(&text, command) {
            return Ok(response.into());
        }
    }
    Err("Flipper response exceeded the size limit.".into())
}

fn wait_ready(fd: i32, events: i16, deadline: Instant) -> Result<(), String> {
    let mut poll = libc::pollfd {
        fd,
        events,
        revents: 0,
    };
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err("Flipper serial response timed out.".into());
        }
        let result = unsafe { libc::poll(&mut poll, 1, remaining.as_millis().max(1) as i32) };
        if result > 0 && poll.revents & events != 0 {
            return Ok(());
        }
        if result < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
            continue;
        }
        return Err(if result == 0 {
            "Flipper serial response timed out."
        } else {
            "Flipper serial port unavailable."
        }
        .into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_flipper_by_id_port_may_be_configured() {
        assert!(valid_port(
            "/dev/serial/by-id/usb-Flipper_Devices_Inc._Flipper_fixture-if00"
        ));
        assert!(!valid_port("/dev/ttyACM0"));
        assert!(!valid_port(
            "/tmp/usb-Flipper_Devices_Inc._Flipper_fixture-if00"
        ));
        assert!(!valid_port("/dev/serial/by-id/usb-Unrelated-if00"));
    }

    #[test]
    fn auto_selection_requires_one_device_and_respects_manual_override() {
        let first = "/dev/serial/by-id/usb-Flipper_Devices_Inc._FixtureA-if00";
        let second = "/dev/serial/by-id/usb-Flipper_Devices_Inc._FixtureB-if00";
        assert_eq!(select_port(&[], ""), None);
        let ports = vec![first.to_owned()];
        assert_eq!(select_port(&ports, ""), Some(first));
        assert_eq!(select_port(&ports, second), None);
        let ports = vec![first.to_owned(), second.to_owned()];
        assert_eq!(select_port(&ports, ""), None);
        assert_eq!(select_port(&ports, second), Some(second));
    }

    fn scripted(
        steps: &[(&str, Result<&str, &str>)],
        standby: impl Fn() -> bool,
    ) -> Result<String, String> {
        let mut steps = steps.iter();
        let result = send_power(|command| {
            let (expected, reply) = steps.next().expect("unexpected serial command");
            assert_eq!(command, *expected);
            reply.map(str::to_owned).map_err(str::to_owned)
        }, |_| {}, None, standby);
        assert!(steps.next().is_none(), "serial steps left over");
        result
    }

    #[test]
    fn idle_flipper_sends_ir_once() {
        assert!(scripted(&[
            ("info device", Ok("firmware")), (LOADER_INFO, Ok(NO_APP)),
            (CAPSULE_3_LASER_POWER, Ok("")),
        ], || true).is_ok());
        assert!(scripted(&[("info device", Ok("firmware"))], || false).is_err());
    }

    #[test]
    fn back_exit_waits_for_idle_and_restores_builtin_after_ir() {
        const NAME: &str = "Application \"Infrared\" is running";
        for ir in [Ok(""), Ok("INFRARED is busy. Exiting.")] {
            let result = scripted(&[
                ("info device", Ok("firmware")), (LOADER_INFO, Ok(NAME)),
                ("loader list", Ok("Apps:\r\n\tInfrared\r\n")),
                (LOADER_INFO, Ok(NAME)),
                ("input send back press", Ok("")), ("input send back short", Ok("")), ("input send back release", Ok("")),
                (LOADER_INFO, Ok(NAME)), (LOADER_INFO, Ok(NAME)),
                ("input send back press", Ok("")), ("input send back short", Ok("")), ("input send back release", Ok("")),
                (LOADER_INFO, Ok(NO_APP)), (LOADER_INFO, Ok(NO_APP)),
                (CAPSULE_3_LASER_POWER, ir),
                (LOADER_INFO, Ok(NO_APP)), ("loader open \"Infrared\"", Ok("")),
                (LOADER_INFO, Ok(NAME)),
            ], || true);
            assert_eq!(result.is_ok(), ir == Ok(""));
            assert!(result.unwrap_or_else(|error| error).contains("Infrared reopened."));
        }
    }

    #[test]
    fn discovers_external_app_by_thread_id_and_unique_file() {
        let top = "AppID             Name                 State Prio Stack start Stack Stack Min Heap %CPU\r\nunitemp           Temp sensors reader  Blocked  3  0x1234  100  20  50  0.0\r\n";
        let tree = "\t[D] /ext/apps/GPIO\r\n\t[F] /ext/apps/GPIO/unitemp.fap 123b\r\n";
        assert_eq!(external_app_id(top, "Temp sensors reader").as_deref(), Some("unitemp"));
        assert_eq!(unique_fap(tree, "unitemp").as_deref(), Some("/ext/apps/GPIO/unitemp.fap"));
        assert!(external_app_id(&format!("{top}different Temp sensors reader Blocked 3 0x1234 100 20 50 0.0"), "Temp sensors reader").is_none());
        assert!(unique_fap(&format!("{tree}\t[F] /ext/apps/Other/unitemp.fap 123b"), "unitemp").is_none());
        assert!(unique_fap("[F] /ext/apps/../unitemp.fap 123b", "unitemp").is_none());
        const NAME: &str = "Application \"Temp sensors reader\" is running";
        let result = scripted(&[
            ("info device", Ok("firmware")), (LOADER_INFO, Ok(NAME)),
            ("loader list", Ok("Apps:\r\n\tInfrared\r\n")), ("top 0", Ok(top)),
            ("storage tree /ext/apps", Ok(tree)), ("storage stat \"/ext/apps/GPIO/unitemp.fap\"", Ok("File, size: 123b")),
            (LOADER_INFO, Ok(NAME)), ("input send back press", Ok("")), ("input send back short", Ok("")), ("input send back release", Ok("")),
            (LOADER_INFO, Ok(NO_APP)), (LOADER_INFO, Ok(NO_APP)),
            (CAPSULE_3_LASER_POWER, Ok("")), (LOADER_INFO, Ok(NO_APP)),
            ("loader open \"/ext/apps/GPIO/unitemp.fap\"", Ok("")), (LOADER_INFO, Ok(NAME)),
        ], || true);
        assert!(result.unwrap().contains("Temp sensors reader reopened."));
    }

    #[test]
    fn changed_app_or_lost_back_reply_never_transmits_ir() {
        const NAME: &str = "Application \"Infrared\" is running";
        assert!(scripted(&[
            ("info device", Ok("firmware")), (LOADER_INFO, Ok(NAME)),
            ("loader list", Ok("Apps:\r\n\tInfrared\r\n")), (LOADER_INFO, Ok(NO_APP)),
        ], || true).is_err());
        assert!(scripted(&[
            ("info device", Ok("firmware")), (LOADER_INFO, Ok(NAME)),
            ("loader list", Ok("Apps:\r\n\tInfrared\r\n")), (LOADER_INFO, Ok(NAME)),
            ("input send back press", Ok("")), ("input send back short", Err("Disconnected")),
        ], || true).is_err());
        assert!(scripted(&[
            ("info device", Ok("firmware")), (LOADER_INFO, Ok(NAME)),
            ("loader list", Ok("Apps:\r\n\tInfrared\r\n")), (LOADER_INFO, Ok(NAME)),
            ("input send back press", Ok("")), ("input send back short", Ok("")),
            ("input send back release", Ok("")), (LOADER_INFO, Ok("Application \"Other\" is running")),
        ], || true).is_err());
    }

    #[test]
    fn app_that_does_not_exit_never_gets_forced_or_ir() {
        const NAME: &str = "Application \"Infrared\" is running";
        let mut steps = vec![("info device", Ok("firmware")), (LOADER_INFO, Ok(NAME)),
            ("loader list", Ok("Apps:\r\n\tInfrared\r\n")), (LOADER_INFO, Ok(NAME))];
        for _ in 0..MAX_BACK_TAPS {
            steps.extend([
                ("input send back press", Ok("")), ("input send back short", Ok("")),
                ("input send back release", Ok("")), (LOADER_INFO, Ok(NAME)), (LOADER_INFO, Ok(NAME)),
            ]);
        }
        assert!(scripted(&steps, || true).unwrap_err().contains("no confirmation was forced"));
    }

    #[test]
    fn lost_ir_transport_never_replays_or_launches_on_desynchronized_console() {
        const NAME: &str = "Application \"Infrared\" is running";
        let result = scripted(&[
            ("info device", Ok("firmware")), (LOADER_INFO, Ok(NAME)),
            ("loader list", Ok("Apps:\r\n\tInfrared\r\n")), (LOADER_INFO, Ok(NAME)),
            ("input send back press", Ok("")), ("input send back short", Ok("")), ("input send back release", Ok("")),
            (LOADER_INFO, Ok(NO_APP)), (LOADER_INFO, Ok(NO_APP)),
            (CAPSULE_3_LASER_POWER, Err("Disconnected")),
        ], || true);
        assert!(result.unwrap_err().contains("not reopened automatically"));
    }

    #[test]
    fn standby_change_after_close_restores_without_ir() {
        use std::cell::Cell;
        const NAME: &str = "Application \"Infrared\" is running";
        let checks = Cell::new(0);
        let result = scripted(&[
            ("info device", Ok("firmware")), (LOADER_INFO, Ok(NAME)),
            ("loader list", Ok("Apps:\r\n\tInfrared\r\n")), (LOADER_INFO, Ok(NAME)),
            ("input send back press", Ok("")), ("input send back short", Ok("")), ("input send back release", Ok("")),
            (LOADER_INFO, Ok(NO_APP)), (LOADER_INFO, Ok(NO_APP)),
            (LOADER_INFO, Ok(NO_APP)), ("loader open \"Infrared\"", Ok("")), (LOADER_INFO, Ok(NAME)),
        ], || { let n = checks.get(); checks.set(n + 1); n < 2 });
        assert!(result.unwrap_err().contains("Infrared reopened."));
    }

    #[test]
    fn serial_failure_identifies_command_without_app_paths() {
        for (command, phase) in [
            ("info device", "info device"),
            ("loader info", "loader info"),
            ("top 0", "top 0"),
            ("input send back short", "input send back short"),
            (CAPSULE_3_LASER_POWER, CAPSULE_3_LASER_POWER),
            ("loader open \"/ext/apps/Private.fap\"", "loader open"),
            ("storage stat \"/ext/apps/Private.fap\"", "storage stat"),
        ] {
            let error = report_phase::<String>(command, Err("Disconnected".into())).unwrap_err();
            assert_eq!(error, format!("Flipper serial command [{phase}]: Disconnected"));
            assert!(!error.contains("Private.fap"));
        }
        assert_eq!(report_phase("loader info", Ok(NO_APP)).unwrap(), NO_APP);
    }

    #[test]
    fn response_parser_waits_for_the_prompt_after_the_echo() {
        let command = CAPSULE_3_LASER_POWER;
        assert_eq!(response_body(&format!(">: {command}\r\n>: "), command), Some(""));
        assert_eq!(response_body(&format!(">: {command}\r\n\r\n>: "), command), Some("\r"));
        assert_eq!(response_body(&format!("{command}\r\nwrong >: detail\r\n>:"), command), None);
        assert_eq!(
            response_body(&format!("{command}\r\nWrong arguments.\r\n>: "), command),
            Some("Wrong arguments.\r")
        );
    }

    #[test]
    fn unexpected_ir_output_is_visible_and_bounded_without_replay() {
        let output = format!("Unknown response\x1b\r\n{}", "x".repeat(200));
        let message = scripted(&[
            ("info device", Ok("firmware")), (LOADER_INFO, Ok(NO_APP)),
            (CAPSULE_3_LASER_POWER, Ok(&output)),
        ], || true).unwrap_err();
        assert!(message.contains("Unknown response"));
        assert!(!message.contains('\x1b'));
        assert!(message.ends_with('…'));
    }

    #[test]
    fn busy_or_ambiguous_ir_transmission_is_never_replayed() {
        for response in [Ok("INFRARED is busy. Exiting."), Err("Disconnected.")] {
            assert!(scripted(&[
                ("info device", Ok("firmware")), (LOADER_INFO, Ok(NO_APP)),
                (CAPSULE_3_LASER_POWER, response),
            ], || true).is_err());
        }
    }
}
