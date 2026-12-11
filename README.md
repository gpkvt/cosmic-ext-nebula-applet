# COSMIC Nebula Applet

A native COSMIC panel remote for the **Anker Nebula Capsule 3 Laser** and compatible Android TV / Google TV projectors.

Control your projector over the local network, optionally use Bluetooth-assisted wake, and pause or mute playback on incoming KDE Connect calls.

The projector controls run locally as the desktop user.

> **Compatibility:** hardware support is still being verified. Wake-on-WLAN and Bluetooth-assisted wake depend on firmware and standby mode. Sending a packet or opening a connection does not prove that the projector woke.

[Installation](#installation) · [First-time setup](#first-time-setup) · [Remote controls](#remote-controls) · [Incoming calls](#calls) · [Troubleshooting](#troubleshooting) · [Technical details](docs/remote-behavior.md)

## Features

| Feature | What it does |
| --- | --- |
| Power | Selects standby or an appropriate wake method based on the reported power state |
| Sleep timer | Puts the registered projector in standby after a selected delay |
| Remote control | Directional pad, Back, Home, Input, volume, mute, program and media controls |
| Discovery | Finds local Android TV Remote v2 services via mDNS |
| Registration | Pairs with a six-digit hexadecimal PIN and saves a private local identity |
| Status | Queries reported power and volume over Remote v2 |
| Wake-on-WLAN | Uses a manual or automatically learned Wi-Fi MAC |
| Bluetooth | Uses an explicitly selected existing COSMIC pairing for experimental wake |
| Call interruption | Optionally pauses/mutes incoming and outgoing calls; restores after verified call end |

The native COSMIC interface follows the system theme and provides English and German primary labels, with Connect, Calls, Adv. and Diag settings.

## Screen and window casting

Open **Input** in the remote view and choose **Cast**. Select a Google Cast receiver in the Nebula popup, then choose a screen or window in the desktop picker. Each receiver button shows the device name and address on separate lines. To end sharing, reopen the casting controls and select **Stop casting**. Closing the popup leaves the stream running. After stopping, select a receiver again to start another cast. Nebula refreshes expired discovery automatically when you select a receiver.

Nebula links the [COSMIC Cast](https://github.com/gpkvt/cosmic-ext-cast-applet) Rust library directly. Casting requires the desktop ScreenCast portal with PipeWire and the [distribution GStreamer runtime packages](https://github.com/gpkvt/cosmic-ext-cast-applet/tree/feature/in-process-cast-library#installation). Receiver discovery is independent of the remote’s saved projector address and pairing. Allow the receiver to connect to the notebook on TCP port 17890 for the live video stream. [Cast setup and troubleshooting](docs/casting.md)

## Installation

**Target:** Pop!_OS 24.04 / COSMIC. The pinned libcosmic revision requires Rust 1.93 or newer.

Install the build dependencies from your distribution:

```sh
sudo apt install cargo rustc iproute2 python3 build-essential cmake pkgconf \
    libexpat1-dev libfontconfig-dev libfreetype-dev libxkbcommon-dev \
    libwayland-dev libudev-dev libdbus-1-dev libgbm-dev libclang-dev
```

If the distribution's Rust version is too old, use a compatible build environment rather than installing an unofficial system toolchain.

Build and install from the repository directory as your desktop user:

```sh
make install
```

Then add **Nebula Remote** under **COSMIC Settings → Desktop → Panel → Applets**. On first installation, a panel reload or logout/login may be necessary.

### Updating and uninstalling

| Command | Effect |
| --- | --- |
| `make build` | Build using the committed lockfile |
| `make install` | Build, install and request an applet restart |
| `make install RESTART=0` | Install without restarting |
| `make restart` | Request a restart of the installed applet |
| `make uninstall` | Remove installed files; preserve saved configuration |

Only file installation needs sudo. Restart requests affect running Nebula applets owned by the invoking desktop user; COSMIC's panel supervisor relaunches them. The panel itself is not restarted, and no standalone applet is launched. Staged installs with `DESTDIR` never restart live processes. Staged uninstalls use the same `DESTDIR` and do not use sudo or touch the live installation.

## First-time setup

### Register the network remote

1. Turn on the projector and open the applet's **Settings → Connect**.
2. Enter its local IPv4 address or select **Find projector on Wi-Fi**. Choose the correct device yourself; discovery is not proof of identity.
3. Select **Register remote** and enter the six hexadecimal digits shown on the projector.
4. Return to the remote and select **Status** while the projector is awake. This also refreshes its automatically learned Wi-Fi MAC when possible.

Bluetooth is not required for network registration. Renew older registrations via **Adv. → Re-register remote** to enable certificate pinning.

### Configure Wake-on-WLAN (optional)

Open **Settings → Adv.**:

| Setting | Recommended value |
| --- | --- |
| Wi-Fi MAC override | Leave empty for automatic learning |
| Broadcast destination | Keep `255.255.255.255` for automatic local broadcast selection |

If automatic learning fails, enter the current **Wi-Fi MAC**, not the Bluetooth MAC. A manual override takes precedence over the learned address.

For a custom broadcast destination, enter the actual subnet broadcast address; it does not necessarily end in .255.

### Configure Bluetooth (optional)

1. Under Connection, select **Open Bluetooth settings** and pair the projector through COSMIC.
2. Return to the applet and select **Refresh paired devices**.
3. Select the correct projector, then choose **Use selected paired device**.

COSMIC owns all Bluetooth pairing and device management. The applet never automatically chooses or pairs a new device.

### Saving settings

Ordinary valid settings are saved automatically. Invalid or incomplete edits leave the last saved configuration active and display a warning.

Network registration and Bluetooth device selection require explicit confirmation. Refreshing the paired-device list does not change the saved target. Unreadable or malformed configuration files are never silently overwritten.

## Remote controls

| Control | Function |
| --- | --- |
| Power | Wake or standby, depending on reported state |
| Directional wheel | Up, down, left, right and OK |
| Back / Home | Android navigation |
| Input | Choose **HDMI** to open the projector’s input menu, or **Cast** to share a screen or window |
| VOL +/− | Volume up/down |
| Mute / TV settings icons | Toggle sound or open Android TV settings |
| PROG +/− | Channel up/down |
| Media | Previous, play/pause and next |
| Settings / Status | Configuration and projector status |
| Timer | Set, replace or cancel the sleep timer |

The Remote v2 connection reports power and volume but does not expose the active input to this applet. Input and program keys use standard Android keycodes; the projector or foreground app may ignore them. Vendor-specific autofocus, keystone, brightness, direct HDMI selection, application shortcuts and text entry are not implemented.

### Sleep timer

Open **Timer** below the remote and select 15, 30, 45, 60, 90 or 120 minutes. An active timer is marked by **Timer •**, and its live countdown replaces the registration caption directly below NEBULA. Reopen the menu to cancel it or choose another duration. Selecting a duration checks that the PIN-registered projector reports power on. The timer starts or replaces a previous timer after that check succeeds.

Before selecting a duration, choose the notebook action: **Keep on** (default), **Suspend** or **Shut down**. The duration button arms both actions together; changing the selection alone does not alter an already armed timer. Save your work before arming notebook shutdown. The notebook action is requested through systemd-logind only after the original projector explicitly reports standby (including if it is already asleep). If standby is unconfirmed or the projector cannot be reached, no notebook power request is made. Local authorization and inhibitors may prevent the notebook action; no sudo, forced shutdown or retries are used. This does not change independent system idle/lid policies.

The timer runs with the popup closed but requires the applet to remain running and the computer to be awake. It is not persisted across applet restarts. Manual Power, changing the saved network address, re-registering or forgetting the identity cancels the timer. If another remote operation is active at expiry, standby waits until that operation finishes. Standby uses only the original PIN-bound network target; it never wakes a projector that is already in standby or whose power state is unknown. The result appears in **Settings → Diag**.

### Power behavior

| Reported state | Action |
| --- | --- |
| On | Send POWER and verify standby |
| Standby | Send one BACK key using the same interactive session and delivery path as the Back button |
| Unknown or network unavailable | Try configured Bluetooth-assisted wake and/or validated Wake-on-WLAN |

Standby uses at most two POWER presses, and the second requires a successful first transmission and a fresh authenticated still-on report. An unknown outcome never authorizes another toggle. State-dependent power and call keys also recheck the most recently reported state at the transport write boundary; an incompatible state suppresses the key without replay. Power uses the interactive readiness delay for fresh connections and retries connection establishment once before sending any command if necessary. Once an on report selects standby, the same click cannot switch to wake, even if the fresh check fails or reports standby.

The applet's Back button has been observed waking the projector. Power now reuses its transmission path when standby is reported; wake is confirmed only by a power report. Bluetooth-assisted wake remains experimental.

The remote contains no diagnostic text area. **Settings → Diag** shows the last power/wake result, key-delivery failures, call-monitor status and diagnostic actions. Status opens this tab directly.

### Flipper Zero infrared

Open **Settings → Adv. → Flipper Zero**. Nebula detects a single connected
Flipper Zero automatically. If multiple are connected, enter the desired path
under `/dev/serial/by-id/`. Aim the Flipper at the Capsule 3 Laser. The remote
**Power** button prefers Flipper infrared once the paired projector reports
standby. **Wake via Flipper** in Advanced settings requests the same IR path
directly. When no current power report is available, either button first pings the
saved address and can attempt IR once if it gets no reply.
Diag labels this as assumed standby and still checks for a power-on report. If
the Flipper returns unfamiliar output, Diag includes a short console excerpt.
The desktop user needs access to the Flipper serial device. Close any other
application using the Flipper serial console first.

Enable **Close and reopen the Flipper app for IR** in Advanced settings to
temporarily close the running app during either Flipper wake action. Nebula
uses the loader's app list for built-in apps. For an SD-card app, enter its
exact loader name and absolute `/ext/…/app.fap` path. The previously supported
Unitemp installation keeps working with blank fields. Nebula verifies the
launch target before closing the app and reports the reopen result in Diag.
Apps that decline the graceful close request must be closed on the Flipper.

To use the remote directly on a Flipper, upload the `.ir` file to
**qFlipper → File Manager → SD Card → infrared**. On the Flipper, open
**Infrared → Saved Remotes → Nebular**. The saved **Power** button toggles the
projector. [Download the saved Capsule 3 Laser remote](data/infrared/Nebular.ir).

[Read the complete power and wake behavior](docs/remote-behavior.md#power-and-wake).

## Calls

The optional integration supports [COSMIC Connect](https://github.com/cosmic-ext-orbit/kdeconnect) and standard [KDE Connect](https://github.com/KDE/kdeconnect-kde). The running service is detected automatically; COSMIC Connect takes precedence.

1. Register the network remote.
2. Open **Settings → Calls** and enable **Call interruption**.
3. Under **Incoming calls**, select **Pause playback**, **Mute sound**, or both.
4. Optionally enable **Outgoing calls → Use incoming call options** (off by default). Both call directions use the same pause/mute choices.
5. Use **Test pause and mute** to test the saved actions without a phone call.

### COSMIC Connect (Heppen)

Uses the existing authenticated desktop notifications. No logging, service changes or extra packages are required. Missed-call notifications are ignored. Each verified ringing notification can trigger an interruption, including another call from the same number immediately afterward. With Outgoing calls enabled, call-in-progress notifications also trigger the same options; these do not distinguish answered incoming calls from outgoing calls. Commands are serialized and mute is guarded by the reported sound state.

COSMIC Connect does not expose a call-end event. Resume playback and unmute manually.

### Standard KDE Connect (optional journal integration)

Standard KDE Connect does not send Heppen's notification format. Nebula reads its Linux telephony and pausemusic debug messages from the user journal, authenticated against the running `org.kde.kdeconnect` service PID. Enable the **Pause media during calls** plugin, select **Pause as soon as phone rings**, enable **Mute system sound**, and enable **Resume automatically when call ends**. The mute setting is necessary for the pausemusic start/end log messages and also changes local desktop sound.

Enable the following Qt logging categories in the environment of the existing KDE Connect daemon and ensure its output goes to the user journal:

```sh
QT_LOGGING_RULES="kdeconnect.plugin.telephony.debug=true;kdeconnect.plugin.pausemusic.debug=true"
```

For a systemd user service, set the value in its actual unit's `[Service]` drop-in using `Environment="QT_LOGGING_RULES=kdeconnect.plugin.telephony.debug=true;kdeconnect.plugin.pausemusic.debug=true"`, then restart that unit. Use `busctl --user status org.kde.kdeconnect` to identify the running process and its unit. Preserve other logging rules. If the daemon is not managed by a user unit or its logs are not in the journal, configure its existing launch environment instead. Nebula does not change it automatically.

A verified start that performs no tracked action does not suppress later starts. If monitoring stops before a verified end, no automatic restoration is attempted. The telephony log identifies ringing separately from missed calls; the pausemusic logs identify its mute and unmute transitions, not call direction. Outgoing calls require the outgoing option. On the explicit unmute log, Nebula restores only confirmed mute changes and sends explicit PLAY after a successfully transmitted PAUSE on the same awake pinned projector. Actual playback state is unavailable, so resume is best effort and can start previously paused media. If the required logs are absent or a call-end transition is missed, restoration is not guaranteed. The plugin's cancellation events may also occur when ringing changes to talking; overlapping calls cannot be independently tracked.

After an incoming test call, open **Settings → Diag → Call detection** and select **Refresh call diagnostics**.

| Diagnostic | Meaning |
| --- | --- |
| COSMIC Connect notifications | The local notification monitor is receiving messages |
| Incoming-call matches | A notification matched the ringing-call format |
| Call-in-progress matches | A notification matched the active-call format |
| Verified call ends | An authenticated standard KDE Connect unmute log was received |
| Last restoration | Result of the post-call unmute/resume attempt |
| Verified counts | Sender credentials matched the KDE Connect service |
| Rejected / duplicates | A matching event was rejected or suppressed |
| Last automatic interruption | Connection, pause and mute results, independent of detection |

Counts and last-detection ages are kept in memory until the applet restarts. A monitor restart or unrelated operation does not clear them. If a call is matched but rejected, no projector commands are sent. The manual test in Calls checks the projector separately.

**Important limitations:**

- Commands are sent only when the projector reports power on.
- Mute requires a known unmuted state. The applet waits up to three seconds for a late volume report.
- No automatic wake is sent. Standard KDE Connect restoration requires the explicit authenticated log and original pinned projector identity; COSMIC Connect restoration is manual.
- Native apps, Cast and HDMI may respond differently to media commands.
- Session-bus monitoring and sender verification must succeed. Do not weaken D-Bus security policy.

No caller names, phone numbers, images or notification bodies are retained or logged. The call integration is not yet hardware-verified.

## Troubleshooting

| Symptom | What to check |
| --- | --- |
| Projector not found | Same local network, mDNS, local routing, firewall and AP isolation; try the local IP manually |
| Remote registration fails | Correct projector IP, on-screen PIN and network access |
| Certificate changed | Investigate the device identity; re-register only the correct projector |
| First key after inactivity | The applet queues keys during connection setup; check Diag for delivery failures |
| Wake-on-WLAN fails | Use standby rather than full shutdown; refresh Status while awake; check Wi-Fi MAC, firmware and broadcast routing |
| Bluetooth wake fails | Verify the saved paired device in COSMIC and inspect the last wake attempt in Diag |
| Call interruption fails | Check Diag for the latest call outcome; try the manual test in Calls |
| Updated applet still looks unchanged | Run `make restart` as your desktop user |

A flushed remote frame does not guarantee that Android executed the command. An open TCP port, a Bluetooth connection or a transmitted magic packet does not confirm wake.

### Command-line diagnostics

The same binary can run these commands without a Wayland session. Replace example addresses with your own.

| Command | Purpose |
| --- | --- |
| `cosmic-ext-nebula-applet --probe 192.168.1.20` | Test Remote v2 TCP reachability only |
| `cosmic-ext-nebula-applet --wake-saved` | Send WoWLAN using saved settings |
| `cosmic-ext-nebula-applet --wake 02:12:34:56:78:9A 192.168.1.255` | Send a low-level magic packet |
| `cosmic-ext-nebula-applet --wake-bluetooth` | Experimental Bluetooth-assisted wake |
| `cosmic-ext-nebula-applet --probe-ble` | Connect and inspect GATT without writes |
| `cosmic-ext-nebula-applet --pause-mute` | Send pause and guarded mute to the saved awake projector |
| `cosmic-ext-nebula-applet --help` | List command-line options |

For controlled standby tests, see [Wake testing](docs/remote-behavior.md#wake-testing).

## Security and privacy

- Device traffic remains local. Discovery uses mDNS, and optional Bluetooth access uses the system BlueZ D-Bus service.
- New registrations pin the exact projector certificate. Use a trusted LAN; do not expose ports 6466/6467 to untrusted networks.
- The private key is unencrypted on disk. Configuration directory permissions are 0700 and file permissions are 0600.
- RSA client identities use AWS-LC, not the vulnerable RustCrypto `rsa` dependency. Existing PKCS#8 identities and certificate pins retain their original format.
- No analytics or cloud calls. The optional call monitor listens locally only when enabled.
- Do not share identity files or unredacted IP/MAC addresses, device names, pairing PINs or credentials in public issues.

Configuration is stored in:

```sh
${XDG_CONFIG_HOME:-$HOME/.config}/cosmic-ext-nebula-applet/
```

**Adv. → Forget local key** removes the local registration and learned MAC cache, but does not revoke authorization on the projector. Remove the corresponding remote on the projector separately.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) for bug reports, feature requests, development and pull request requirements. Report vulnerabilities according to [SECURITY.md](SECURITY.md). See [AUTHORS.md](AUTHORS.md) for credits and [AI_USAGE.md](AI_USAGE.md) for development transparency.

## Development

```sh
make check
```

This runs the installation restart-helper tests and locked Rust workspace checks and tests, including a private D-Bus monitor test (requires the distribution's `dbus-daemon`). Real hardware tests are separate; CI never contacts a projector.

Cargo fetches the build dependencies. The Android TV protocol module is [vendored](vendor/android-tv-remote/README.md) at a documented upstream revision; the lockfile is committed.

- [Architecture, Rust and COSMIC UI guidelines](docs/development.md)
- [Cast plugin and protocol reference](docs/casting.md)
- [Detailed remote, network and wake behavior](docs/remote-behavior.md)
- [Changelog](CHANGELOG.md)
- [COSMIC libcosmic](https://github.com/pop-os/libcosmic)
- [chromiacast](https://github.com/pronkproject/chromiacast)
- [Android TV Remote v2 protocol reference](https://github.com/tronikos/androidtvremote2)
- [BlueZ Device API](https://bluez.readthedocs.io/en/latest/device-api/)

Licensed under the [MIT License](LICENSE).
