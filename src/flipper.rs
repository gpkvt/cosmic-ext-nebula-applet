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

pub(crate) fn transmit_power(
    port: &str,
    restore_unitemp: bool,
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

    let result = send_power(|command| exchange(&mut device, command), restore_unitemp, confirmed_standby);
    // Restore the terminal even when the command outcome is unknown.
    unsafe { libc::tcsetattr(fd, libc::TCSANOW, &previous) };
    result
}

fn send_power(
    mut exchange: impl FnMut(&str) -> Result<String, String>,
    restore_unitemp: bool,
    confirmed_standby: impl FnOnce() -> bool,
) -> Result<String, String> {
    let info = exchange("info device")?;
    if !info.to_ascii_lowercase().contains("firmware") {
        return Err("The USB device did not return Flipper firmware information.".into());
    }
    let paused = restore_unitemp && close_unitemp(&mut exchange)?;
    // Even if authorization changes or the IR response is uncertain, restore
    // an app this transaction confirmed it closed. Never replay the IR write.
    let ir = send_ir(&mut exchange, confirmed_standby);
    let restored = if paused { reopen_unitemp(&mut exchange) } else { Ok("") };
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
const UNITEMP_RUNNING: &str = "Application \"Temp sensors reader\" is running";
const UNITEMP_CLOSED: &str = "Application \"Temp sensors reader\" was closed";
const UNITEMP_DIRECTORY: &str = "storage list /ext/apps/GPIO";
const OPEN_UNITEMP: &str = "loader open /ext/apps/GPIO/unitemp.fap";

fn close_unitemp(exchange: &mut impl FnMut(&str) -> Result<String, String>) -> Result<bool, String> {
    match exchange(LOADER_INFO)?.trim() {
        NO_APP => return Ok(false),
        UNITEMP_RUNNING => {}
        _ => return Err("Flipper reported another app or an unknown loader state. No IR command sent.".into()),
    }
    let files = exchange(UNITEMP_DIRECTORY)?;
    if !files.lines().any(|line| {
        line.trim().strip_prefix("[F] unitemp.fap ")
            .and_then(|size| size.strip_suffix('b'))
            .and_then(|size| size.parse::<u64>().ok())
            .is_some_and(|size| size > 0)
    }) {
        return Err("Cannot verify /ext/apps/GPIO/unitemp.fap. Unitemp was left open.".into());
    }
    if exchange(LOADER_INFO)?.trim() != UNITEMP_RUNNING {
        return Err("Flipper app changed before closing Unitemp. No IR command sent.".into());
    }
    let closed = exchange("loader close").map_err(|error| format!("Unitemp close unconfirmed: {error}. No IR command sent."))?;
    if closed.trim() != UNITEMP_CLOSED {
        return Err("Flipper did not accept the Unitemp close request. Close Unitemp on the device before retrying.".into());
    }
    if !wait_for_loader_state(exchange, NO_APP, UNITEMP_RUNNING)? {
        return Err("Flipper did not confirm that Unitemp exited. No IR command sent.".into());
    }
    Ok(true)
}

fn reopen_unitemp(exchange: &mut impl FnMut(&str) -> Result<String, String>) -> Result<&'static str, String> {
    const FAILURE: &str = "Unitemp was closed, but reopening it could not be confirmed.";
    match exchange(LOADER_INFO).map_err(|error| format!("{FAILURE} {error}"))?.trim() {
        UNITEMP_RUNNING => return Ok(" Unitemp is running."),
        NO_APP => {}
        _ => return Err("Unitemp was closed. Another Flipper app is active or the loader state is unknown.".into()),
    }
    // A reply can be lost after the launch begins. Verify state without
    // sending another launch request.
    let launched = exchange(OPEN_UNITEMP);
    if wait_for_loader_state(exchange, UNITEMP_RUNNING, NO_APP).unwrap_or(false) {
        Ok(" Unitemp reopened.")
    } else {
        Err(match launched {
            Ok(_) => FAILURE.into(),
            Err(error) => format!("{FAILURE} {error}"),
        })
    }
}

fn wait_for_loader_state(
    exchange: &mut impl FnMut(&str) -> Result<String, String>,
    expected: &str,
    pending: &str,
) -> Result<bool, String> {
    for attempt in 0..3 {
        if attempt != 0 {
            std::thread::sleep(Duration::from_millis(150));
        }
        let status = exchange(LOADER_INFO)?;
        match status.trim() {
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
                false,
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
    fn reopens_unitemp_after_ir_even_when_transmission_is_uncertain() {
        for ir_result in [Ok(""), Err("Disconnected")] {
            let mut replies = [
                ("info device", Ok("firmware")),
                (LOADER_INFO, Ok(UNITEMP_RUNNING)),
                (UNITEMP_DIRECTORY, Ok("\t[F] unitemp.fap 108252b\r\n")),
                (LOADER_INFO, Ok(UNITEMP_RUNNING)),
                ("loader close", Ok(UNITEMP_CLOSED)),
                (LOADER_INFO, Ok(NO_APP)),
                (CAPSULE_3_LASER_POWER, ir_result),
                (LOADER_INFO, Ok(NO_APP)),
                (OPEN_UNITEMP, Ok("")),
                (LOADER_INFO, Ok(UNITEMP_RUNNING)),
            ].into_iter();
            let result = send_power(|command| {
                let (expected, reply) = replies.next().unwrap();
                assert_eq!(command, expected);
                reply.map(str::to_owned).map_err(str::to_owned)
            }, true, || true);
            assert!(replies.next().is_none());
            assert_eq!(result.is_ok(), ir_result.is_ok());
            assert!(result.unwrap_or_else(|error| error).contains("Unitemp reopened."));
        }
    }

    #[test]
    fn unitemp_close_requires_the_expected_app_and_a_verified_installation() {
        for (running, listing, recheck, allowed_calls) in [
            ("Application \"Another app\" is running", "", "", 2),
            (UNITEMP_RUNNING, "[D] unitemp.fap", "", 3),
            (UNITEMP_RUNNING, "[F] unitemp.fap 10b", NO_APP, 4),
            (UNITEMP_RUNNING, "[F] unitemp.fap 10b", UNITEMP_RUNNING, 5),
        ] {
            let mut calls = Vec::new();
            let result = send_power(|command| {
                calls.push(command.to_owned());
                Ok(match calls.len() {
                    1 => "firmware",
                    2 => running,
                    3 => listing,
                    4 => recheck,
                    5 if command == "loader close" => "Application \"Temp sensors reader\" has to be closed manually",
                    _ => panic!("unexpected command: {command}"),
                }.into())
            }, true, || true);
            assert!(result.is_err());
            assert_eq!(calls.len(), allowed_calls);
        }
    }

    #[test]
    fn does_not_reopen_unitemp_over_another_app() {
        let result = reopen_unitemp(&mut |command| {
            assert_eq!(command, LOADER_INFO);
            Ok("Application \"Another app\" is running".into())
        });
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
            false,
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
                false,
                || true,
            );
            assert!(result.is_err());
            assert_eq!(commands, ["info device", "ir tx NEC 88 10"]);
        }
    }
}
