# Troubleshooting and diagnostics

[Documentation index](README.md) · [Project README](../README.md)

Start with the symptom and record the actual device state separately from network reachability or key delivery.

## Common problems

| Symptom | What to check |
| --- | --- |
| Projector not found | Same local network, mDNS, local routing, firewall and AP isolation; try the local IP manually |
| Remote registration fails | Correct projector IP, on-screen PIN and network access |
| Certificate changed | Investigate the device identity; re-register only the correct projector |
| First key after inactivity | The applet queues keys during connection setup; check Diag for delivery failures |
| Wake-on-WLAN fails | Use standby rather than full shutdown; refresh Status while awake; check Wi-Fi MAC, firmware and broadcast routing |
| Bluetooth wake fails | Verify the saved paired device in COSMIC and inspect the last wake attempt in Diag |
| Call interruption fails | Check Diag for the latest call outcome; try the manual test in Calls |
| Flipper reboots or displays `furi_check failed` | Copy the last wake result from **Settings → Diag**, including the `Flipper serial command [...]` error; the command is reported even if the desktop journal is empty. Do not retry repeatedly. |
| Updated applet still looks unchanged | Run `make restart` as your desktop user |

A flushed remote frame does not guarantee that Android executed the command. An open TCP port, a Bluetooth connection or a transmitted magic packet does not confirm wake.

## Command-line diagnostics

The same binary can run these commands without a Wayland session. Replace example addresses with your own.

| Command | Purpose |
| --- | --- |
| `cosmic-ext-nebula-applet --probe 192.168.1.20` | Test Remote v2 TCP reachability only |
| `cosmic-ext-nebula-applet --wake-saved` | Send WoWLAN using saved settings |
| `cosmic-ext-nebula-applet --wake 02:12:34:56:78:9A 192.168.1.255` | Send a low-level magic packet |
| `cosmic-ext-nebula-applet --wake-bluetooth` | Experimental Bluetooth-assisted wake |
| `cosmic-ext-nebula-applet --probe-ble` | Connect and inspect GATT without writes |
| `cosmic-ext-nebula-applet --pause-mute` | Send pause and guarded mute to the saved awake projector |
| `cosmic-ext-nebula-applet --version` | Print the installed applet version |
| `cosmic-ext-nebula-applet --help` | List command-line options |

For controlled standby tests, see [Wake testing](remote-behavior.md#wake-testing).

## Diagnostic workflow

Use **Settings → Diag → Copy diagnostics** to copy the current report, including multiline errors, to the desktop clipboard. It does not refresh device status or send any commands. Review and redact private device details before sharing.

1. Keep the projector awake with its physical remote. Confirm the saved IP and use **Status**. A certificate mismatch is a security warning, not a reason to bypass pinning.
2. Try a single navigation key. Inspect **Settings → Diag** for delivery errors. Avoid repeating a command when its outcome is unknown.
3. Test standby and wake separately. Note whether AC or battery was used and how long standby lasted. See [controlled wake testing](remote-behavior.md#wake-testing).
4. For a failed sleep timer, inspect the arming or standby result before troubleshooting logind. No host action is expected without an authenticated standby report; independent idle and lid policies can still apply.
5. For casting, separate receiver discovery, portal selection, encoder preparation, receiver requests and visible playback; see [Cast troubleshooting](casting.md#encoding-and-playback-delay).
6. For call interruption, compare the detected backend, verified events and actual pause/mute delivery; see [call diagnostics](calls.md#diagnose-an-interruption).

The CLI is independent of the panel and may actively send keys, magic packets or initiate a Bluetooth connection. `--probe` is only a TCP reachability test; `--probe-ble` connects to the saved device without GATT writes. Use only on your own projector. `--wake-saved` bypasses remote power-state selection and directly sends WoWLAN.

## Panel and installation

- If an update is not visible, run `make restart` from the repository as your desktop user. The panel supervisor should relaunch the installed applet; no separate standalone applet is started.
- If a second no-argument applet invocation exits, check whether the panel already runs it. The OS lock is released on process exit; the presence of the lock file alone does not mean an applet is running. Do not remove the lock file to bypass a live instance.
- Check that `XDG_RUNTIME_DIR` is an absolute private runtime directory and that the applet lock is a private regular file. The applet refuses to start when it cannot acquire its lock.
- If configuration cannot be saved, check that the configuration directory is private and the settings file is valid. The applet deliberately refuses to overwrite a malformed or unreadable file. Back up the private data securely before repairing it; see [storage](privacy.md#configuration-and-identity-storage).

## Reporting a problem

Use the [bug report form](https://github.com/gpkvt/cosmic-ext-nebula-applet/issues/new/choose). Include the applet version or commit, distribution and COSMIC version, projector model and firmware, reproduction steps, the relevant redacted Diag results and the physical behavior you observed. Do not include pairing PINs, identities, private keys, caller details or unredacted IP/MAC addresses and device names. For vulnerabilities follow the [security policy](../SECURITY.md).
