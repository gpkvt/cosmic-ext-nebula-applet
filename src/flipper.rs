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
    _app_restore: Option<&AppRestore>,
    confirmed_standby: impl FnOnce() -> bool,
) -> Result<String, String> {
    let info = exchange("info device")
        .map_err(|error| format!("Flipper device check failed; no IR sent: {error}"))?;
    if !info.to_ascii_lowercase().contains("firmware") {
        return Err("The USB device did not return Flipper firmware information.".into());
    }
    // The official firmware marks the IR CLI command as non-parallel-safe.
    // Read only the loader state (a parallel-safe CLI command); never close,
    // reopen or identify a launch target. Unknown replies fail closed.
    let state = exchange("loader info")
        .map_err(|error| format!("Flipper loader status unavailable; no IR sent: {error}"))?;
    require_idle_loader(&state)?;
    send_ir(&mut exchange, confirmed_standby)?;
    Ok("Flipper accepted the Capsule 3 Laser IR command.".into())
}

fn require_idle_loader(reply: &str) -> Result<(), String> {
    if reply.trim() == "No application is running" {
        Ok(())
    } else {
        Err("Flipper is running an app or its loader state is unknown. No IR sent. Return to the Flipper home screen and retry manually.".into())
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
                    Ok(match command {
                        "info device" => "firmware",
                        "loader info" => "No application is running",
                        CAPSULE_3_LASER_POWER => "",
                        _ => panic!("unexpected command: {command}"),
                    }.into())
                },
                None,
                || standby,
            );
            assert_eq!(result.is_ok(), standby);
            assert_eq!(&commands[..2], ["info device", "loader info"]);
            assert_eq!(
                &commands[2..],
                if standby {
                    &["ir tx NEC 88 10"][..]
                } else {
                    &[][..]
                }
            );
        }
    }

    #[test]
    fn legacy_app_restore_never_closes_or_reopens_apps() {
        let settings = AppRestore {
            name: "Sensor tool".into(),
            path: "/ext/apps/GPIO/Sensor tool.fap".into(),
        };
        for ir_reply in [Ok(""), Ok("INFRARED is busy. Exiting."), Err("Disconnected")] {
            let mut commands = Vec::new();
            let result = send_power(|command| {
                commands.push(command.to_owned());
                match command {
                    "info device" => Ok("firmware".into()),
                    "loader info" => Ok("No application is running".into()),
                    CAPSULE_3_LASER_POWER => ir_reply.map(str::to_owned).map_err(str::to_owned),
                    _ => panic!("unexpected loader or storage command: {command}"),
                }
            }, Some(&settings), || true);
            assert_eq!(commands, ["info device", "loader info", CAPSULE_3_LASER_POWER]);
            assert_eq!(result.is_ok(), ir_reply == Ok(""));
        }
        let mut commands = Vec::new();
        assert!(send_power(|command| {
            commands.push(command.to_owned());
            Ok(match command {
                "info device" => "firmware",
                "loader info" => "No application is running",
                _ => panic!("unexpected command: {command}"),
            }.into())
        }, Some(&settings), || false).is_err());
        assert_eq!(commands, ["info device", "loader info"]);
    }

    #[test]
    fn active_or_unknown_loader_never_sends_ir_or_changes_apps() {
        for reply in [
            Ok("Application \"Unitemp\" is running"),
            Ok("Application \"Infrared\" is running"),
            Ok(""),
            Ok("No application is running\r\nUnexpected response"),
            Err("Disconnected"),
        ] {
            let mut commands = Vec::new();
            let result = send_power(|command| {
                commands.push(command.to_owned());
                match command {
                    "info device" => Ok("firmware".into()),
                    "loader info" => reply.map(str::to_owned).map_err(str::to_owned),
                    _ => panic!("unexpected command: {command}"),
                }
            }, None, || true);
            assert!(result.unwrap_err().to_ascii_lowercase().contains("no ir sent"));
            assert_eq!(commands, ["info device", "loader info"]);
        }
        assert!(require_idle_loader("No application is running\r\n").is_ok());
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
                Ok(match command {
                    "info device" => "firmware".into(),
                    "loader info" => "No application is running".into(),
                    _ => format!("Unknown response\x1b\r\n{}", "x".repeat(200)),
                })
            },
            None,
            || true,
        ).unwrap_err();
        assert!(message.contains("Unknown response"));
        assert!(!message.contains('\x1b'));
        assert!(message.ends_with('…'));
        assert_eq!(commands, ["info device", "loader info", CAPSULE_3_LASER_POWER]);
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
                    } else if command == "loader info" {
                        Ok("No application is running".into())
                    } else {
                        Ok("firmware".into())
                    }
                },
                None,
                || true,
            );
            assert!(result.is_err());
            assert_eq!(commands, ["info device", "loader info", "ir tx NEC 88 10"]);
        }
    }
}
