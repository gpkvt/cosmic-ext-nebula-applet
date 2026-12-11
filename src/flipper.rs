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
    pub(crate) name: String,
    pub(crate) path: String,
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
    confirmed_standby: impl FnOnce() -> bool,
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

    let result = send_power(|command| exchange(&mut device, command), app_restore.as_ref(), confirmed_standby);
    // Restore the terminal even when the command outcome is unknown.
    unsafe { libc::tcsetattr(fd, libc::TCSANOW, &previous) };
    result
}

fn send_power(
    mut exchange: impl FnMut(&str) -> Result<String, String>,
    app_restore: Option<&AppRestore>,
    confirmed_standby: impl FnOnce() -> bool,
) -> Result<String, String> {
    let info = exchange("info device")?;
    if !info.to_ascii_lowercase().contains("firmware") {
        return Err("The USB device did not return Flipper firmware information.".into());
    }
    let paused = match app_restore {
        Some(settings) => close_running_app(&mut exchange, settings)?,
        None => None,
    };
    // Even if authorization changes or the IR response is uncertain, restore
    // an app this transaction confirmed it closed. Never replay the IR write.
    let ir = send_ir(&mut exchange, confirmed_standby);
    let restored = match paused {
        Some(app) => reopen_app(&mut exchange, &app),
        None => Ok(""),
    };
    const IR_ACCEPTED: &str = "Flipper accepted the Capsule 3 Laser IR command.";
    match (ir, restored) {
        (Ok(()), Ok(note)) => Ok(format!("{IR_ACCEPTED}{note}")),
        (Err(ir), Ok(note)) => Err(format!("{ir}{note}")),
        (Ok(()), Err(restore)) => Err(format!("{IR_ACCEPTED} {restore}")),
        (Err(ir), Err(restore)) => Err(format!("{ir} {restore}")),
    }
}

const LOADER_INFO: &str = "loader info";
const NO_APP: &str = "No application is running";
struct RunningApp {
    name: String,
    launch_target: String,
}

fn running_app(response: &str) -> Result<Option<&str>, String> {
    let output = response.trim();
    if output == NO_APP {
        return Ok(None);
    }
    output.strip_prefix("Application \"")
        .and_then(|line| line.strip_suffix("\" is running"))
        .filter(|name| valid_loader_value(name))
        .map(Some)
        .ok_or_else(|| "Flipper did not report a recognized loader state.".into())
}

fn resolve_launch_target(
    exchange: &mut impl FnMut(&str) -> Result<String, String>,
    name: &str,
    settings: &AppRestore,
) -> Result<String, String> {
    let known_path = if name == settings.name && valid_app_path(&settings.path) {
        Some(settings.path.as_str())
    } else if name == "Temp sensors reader" && settings.name.is_empty() && settings.path.is_empty() {
        // Preserve the verified installation used by the earlier opt-in.
        Some("/ext/apps/GPIO/unitemp.fap")
    } else {
        None
    };
    if let Some(path) = known_path {
        let response = exchange(&format!("storage stat \"{path}\""))?;
        if response.trim().strip_prefix("File, size: ")
            .and_then(|size| size.strip_suffix('b'))
            .and_then(|size| size.parse::<u64>().ok())
            .is_some_and(|size| size > 0) {
            return Ok(path.into());
        }
        return Err(format!("Cannot verify the Flipper app file for {name}. The app was left open."));
    }
    let built_in_apps = exchange("loader list")?;
    if built_in_apps.lines().any(|line| line.strip_prefix('\t').is_some_and(|entry| entry == name)) {
        return Ok(name.into());
    }
    Err(format!("Set the SD-card app name and .fap path for {name} in Advanced settings. The app was left open."))
}

fn close_running_app(
    exchange: &mut impl FnMut(&str) -> Result<String, String>,
    settings: &AppRestore,
) -> Result<Option<RunningApp>, String> {
    let reply = exchange(LOADER_INFO)?;
    let Some(name) = running_app(&reply)? else { return Ok(None); };
    let launch_target = resolve_launch_target(exchange, name, settings)?;
    if running_app(&exchange(LOADER_INFO)?)? != Some(name) {
        return Err("The running Flipper app changed. Nebula skipped the close request.".into());
    }
    let closed = exchange("loader close").map_err(|error| format!("Flipper app close unconfirmed: {error}. No IR command sent."))?;
    if closed.trim() != format!("Application \"{name}\" was closed") {
        return Err(format!("The Flipper did not accept the close request for {name}. Close it on the device before retrying."));
    }
    if !wait_for_loader_state(exchange, None, Some(name))? {
        return Err("Flipper did not confirm that the app exited. No IR command sent.".into());
    }
    Ok(Some(RunningApp { name: name.into(), launch_target }))
}

fn reopen_app(
    exchange: &mut impl FnMut(&str) -> Result<String, String>,
    app: &RunningApp,
) -> Result<&'static str, String> {
    let name = app.name.as_str();
    let failure = format!("{name} was closed, but reopening it could not be confirmed.");
    match running_app(&exchange(LOADER_INFO).map_err(|error| format!("{failure} {error}"))?) {
        Ok(Some(current)) if current == name => return Ok(" The previous Flipper app is running."),
        Ok(None) => {}
        _ => return Err(format!("{name} was closed. Another Flipper app is active or the loader state is unknown.")),
    }
    let launched = exchange(&format!("loader open \"{}\"", app.launch_target));
    if wait_for_loader_state(exchange, Some(name), None).unwrap_or(false) {
        Ok(" The previous Flipper app reopened.")
    } else {
        Err(match launched {
            Ok(_) => failure,
            Err(error) => format!("{failure} {error}"),
        })
    }
}

fn wait_for_loader_state(
    exchange: &mut impl FnMut(&str) -> Result<String, String>,
    expected: Option<&str>,
    pending: Option<&str>,
) -> Result<bool, String> {
    for attempt in 0..3 {
        if attempt != 0 {
            std::thread::sleep(Duration::from_millis(150));
        }
        let status = exchange(LOADER_INFO)?;
        match running_app(&status)? {
            status if status == expected => return Ok(true),
            status if status == pending => {}
            _ => return Ok(false),
        }
    }
    Ok(false)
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

fn exchange(device: &mut File, command: &str) -> Result<String, String> {
    let deadline = Instant::now() + IO_TIMEOUT;
    let fd = device.as_raw_fd();
    wait_ready(fd, libc::POLLOUT, deadline)?;
    device
        .write_all(format!("{command}\r").as_bytes())
        .map_err(|error| error.to_string())?;
    let mut reply = Vec::new();
    while reply.len() < 8192 {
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

    #[test]
    fn sends_the_captured_signal_once_and_only_after_confirmed_standby() {
        for standby in [false, true] {
            let mut commands = Vec::new();
            let result = send_power(
                |command| {
                    commands.push(command.to_owned());
                    Ok(if command == "info device" {
                        "firmware"
                    } else {
                        ""
                    }
                    .into())
                },
                None,
                || standby,
            );
            assert_eq!(result.is_ok(), standby);
            assert_eq!(&commands[..1], ["info device"]);
            assert_eq!(
                &commands[1..],
                if standby {
                    &["ir tx NEC 88 10"][..]
                } else {
                    &[][..]
                }
            );
        }
    }

    #[test]
    fn reopens_built_in_and_sd_card_apps_even_when_ir_is_uncertain() {
        let custom = AppRestore { name: "Sensor tool".into(), path: "/ext/apps/GPIO/Sensor tool.fap".into() };
        let default = AppRestore { name: String::new(), path: String::new() };
        for (settings, name, lookup, lookup_reply, launch_target, ir_result) in [
            (&default, "Infrared", "loader list", "Apps:\r\n\tInfrared", "Infrared", Ok("")),
            (&custom, "Sensor tool", "storage stat \"/ext/apps/GPIO/Sensor tool.fap\"", "File, size: 31b", "/ext/apps/GPIO/Sensor tool.fap", Err("Disconnected")),
            (&default, "Temp sensors reader", "storage stat \"/ext/apps/GPIO/unitemp.fap\"", "File, size: 31b", "/ext/apps/GPIO/unitemp.fap", Ok("")),
        ] {
            let running = format!("Application \"{name}\" is running");
            let closed = format!("Application \"{name}\" was closed");
            let open = format!("loader open \"{launch_target}\"");
            let mut replies = [
                ("info device", Ok("firmware")),
                (LOADER_INFO, Ok(running.as_str())),
                (lookup, Ok(lookup_reply)),
                (LOADER_INFO, Ok(running.as_str())),
                ("loader close", Ok(closed.as_str())),
                (LOADER_INFO, Ok(NO_APP)),
                (CAPSULE_3_LASER_POWER, ir_result),
                (LOADER_INFO, Ok(NO_APP)),
                (open.as_str(), Ok("")),
                (LOADER_INFO, Ok(running.as_str())),
            ].into_iter();
            let result = send_power(|command| {
                let (expected, reply) = replies.next().unwrap();
                assert_eq!(command, expected);
                reply.map(str::to_owned).map_err(str::to_owned)
            }, Some(settings), || true);
            assert!(replies.next().is_none());
            assert_eq!(result.is_ok(), ir_result.is_ok());
            assert!(result.unwrap_or_else(|error| error).contains("previous Flipper app reopened"));
        }
    }

    #[test]
    fn close_requires_a_launch_target_and_the_same_running_app() {
        let custom = AppRestore { name: "Example".into(), path: "/ext/apps/Example.fap".into() };
        for replies in [
            vec![("loader info", "Application \"Unknown\" is running"), ("loader list", "Apps:\r\n\tInfrared")],
            vec![("loader info", "Application \"Example\" is running"), ("storage stat \"/ext/apps/Example.fap\"", "Directory")],
            vec![("loader info", "Application \"Example\" is running"), ("storage stat \"/ext/apps/Example.fap\"", "File, size: 10b"), ("loader info", NO_APP)],
            vec![("loader info", "Application \"Example\" is running"), ("storage stat \"/ext/apps/Example.fap\"", "File, size: 10b"), ("loader info", "Application \"Example\" is running"), ("loader close", "Application \"Example\" has to be closed manually")],
        ] {
            let mut replies = replies.into_iter();
            assert!(close_running_app(&mut |command| {
                let (expected, reply) = replies.next().unwrap();
                assert_eq!(command, expected);
                Ok(reply.into())
            }, &custom).is_err());
            assert!(replies.next().is_none());
        }
    }

    #[test]
    fn loader_arguments_reject_console_injection_and_unverified_paths() {
        assert!(valid_app_path("/ext/apps/GPIO/Sensor tool.fap"));
        assert!(!valid_app_path("/ext/apps/../Other.fap"));
        assert!(!valid_app_path("/int/Other.fap"));
        assert!(!valid_app_path("/ext/apps/A\".fap"));
        assert!(running_app("Application \"Infrared\rloader close\" is running").is_err());
    }

    #[test]
    fn does_not_reopen_over_another_app() {
        let app = RunningApp { name: "Infrared".into(), launch_target: "Infrared".into() };
        let result = reopen_app(&mut |command| {
            assert_eq!(command, LOADER_INFO);
            Ok("Application \"Another app\" is running".into())
        }, &app);
        assert!(result.unwrap_err().contains("Another Flipper app is active"));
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
        let mut commands = Vec::new();
        let message = send_power(
            |command| {
                commands.push(command.to_owned());
                Ok(if command == "info device" { "firmware".into() } else {
                    format!("Unknown response\x1b\r\n{}", "x".repeat(200))
                })
            },
            None,
            || true,
        ).unwrap_err();
        assert!(message.contains("Unknown response"));
        assert!(!message.contains('\x1b'));
        assert!(message.ends_with('…'));
        assert_eq!(commands, ["info device", CAPSULE_3_LASER_POWER]);
    }

    #[test]
    fn busy_or_ambiguous_ir_transmission_is_never_replayed() {
        for response in [
            Ok("INFRARED is busy. Exiting.\r\n".to_owned()),
            Err("Disconnected.".to_owned()),
        ] {
            let mut commands = Vec::new();
            let result = send_power(
                |command| {
                    commands.push(command.to_owned());
                    if command.starts_with("ir tx ") {
                        response.clone()
                    } else {
                        Ok("firmware".into())
                    }
                },
                None,
                || true,
            );
            assert!(result.is_err());
            assert_eq!(commands, ["info device", "ir tx NEC 88 10"]);
        }
    }
}
