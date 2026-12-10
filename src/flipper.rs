//! Local USB serial control for an explicitly prepared Flipper IR remote.
use std::{
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    os::{fd::AsRawFd, unix::fs::OpenOptionsExt},
    path::Path,
    time::{Duration, Instant},
};

const PORT_DIR: &str = "/dev/serial/by-id";
const IO_TIMEOUT: Duration = Duration::from_secs(2);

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

pub(crate) fn press_ok(port: &str, confirmed_standby: impl FnOnce() -> bool) -> Result<(), String> {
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

    let result = send_ok(|command| exchange(&mut device, command), confirmed_standby);
    // Restore the terminal even when the command outcome is unknown.
    unsafe { libc::tcsetattr(fd, libc::TCSANOW, &previous) };
    result
}

fn send_ok(
    mut exchange: impl FnMut(&str) -> Result<String, String>,
    confirmed_standby: impl FnOnce() -> bool,
) -> Result<(), String> {
    let info = exchange("info device")?;
    if !info.to_ascii_lowercase().contains("firmware") {
        return Err("The USB device did not return Flipper firmware information.".into());
    }
    if !confirmed_standby() {
        return Err(
            "Authenticated standby is no longer established. No Flipper button sent.".into(),
        );
    }
    for command in [
        "input send ok press",
        "input send ok short",
        "input send ok release",
    ] {
        // An ambiguous write is never repeated.
        exchange(command).map_err(|error| format!("Flipper button outcome unknown: {error}"))?;
    }
    Ok(())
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
        if let Some((_, response)) = text.split_once(command)
            && response.contains(">: ")
        {
            let lower = response.to_ascii_lowercase();
            if ["usage:", "unknown command", "error"]
                .iter()
                .any(|message| lower.contains(message))
            {
                return Err("Flipper rejected the serial command.".into());
            }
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
    fn sends_one_short_press_only_after_confirmed_standby() {
        for standby in [false, true] {
            let mut commands = Vec::new();
            let result = send_ok(
                |command| {
                    commands.push(command.to_owned());
                    Ok("firmware".into())
                },
                || standby,
            );
            assert_eq!(result.is_ok(), standby);
            assert_eq!(&commands[..1], ["info device"]);
            assert_eq!(
                &commands[1..],
                if standby {
                    &[
                        "input send ok press",
                        "input send ok short",
                        "input send ok release",
                    ][..]
                } else {
                    &[][..]
                }
            );
        }
    }

    #[test]
    fn ambiguous_button_write_is_never_replayed() {
        let mut commands = Vec::new();
        let result = send_ok(
            |command| {
                commands.push(command.to_owned());
                if command.ends_with("short") {
                    Err("Disconnected.".into())
                } else {
                    Ok("firmware".into())
                }
            },
            || true,
        );
        assert!(result.unwrap_err().contains("outcome unknown"));
        assert_eq!(
            commands,
            ["info device", "input send ok press", "input send ok short"]
        );
    }
}
