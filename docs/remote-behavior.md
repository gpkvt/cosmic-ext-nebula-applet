# Remote behavior and technical reference

[Documentation index](README.md) · [Project README](../README.md)

This document supplements the [installation](installation.md) and [everyday usage](remote-controls.md) guides with transport behavior, safety constraints and controlled hardware tests. [Applet development and UI guidelines](development.md) · [Cast integration](casting.md)

## Remote session lifecycle

Opening the registered remote prepares an authenticated network connection without sending any keys.

| Parameter | Value |
| --- | --- |
| Interactive queue | 64 entries, FIFO |
| Idle connection expiration | 5 seconds |
| Readiness grace period after authentication | 250 ms |
| Unsent key expiration | 60 seconds |
| Safe connection/unsent-key retries | At most one |

- Cold connections use the full network handshake timeout.
- Buffered server pings and disconnects are processed before queued keys.
- Only a failed connection or a key known not to have begun transmission can be retried. Ambiguous writes are never replayed.
- Later independently requested keys remain queued in order.
- Closing the popup or entering settings cancels unsent work.
- Power, Status and Settings are disabled while keys are pending. Power uses the same popup command queue as Back, reusing a connected pinned session for wake. Standby and Status close that session before obtaining a fresh authenticated connection.
- The opt-in call adapter remains independent of the popup session.

Delivery failures are retained separately in Settings → Diag. No diagnostic text area or routine delivery counters appear in the remote. A flushed frame and the readiness delay do not establish that Android executed a key.

## Power and wake

Power uses the saved PIN-bound remote's reported power state. Re-register legacy identities to enable this state-based control.

### Standby

1. Establish a fresh pinned connection, allow the normal 250 ms interactive readiness window and require an explicit power-on report. When manual Power has no usable session, reuse this connection for action selection instead of immediately reconnecting. If needed, manual Power may retry connection establishment once before any key is sent.
2. Send Android POWER. Some Android TV implementations ignore SLEEP.
3. Wait up to three seconds for a standby event.
4. If standby is not confirmed, reconnect to check the reported state.
5. Retry once only if the first transmission succeeded and the fresh connection explicitly reports power still on.

Immediately before writing a guarded key, the transport rechecks the latest reported state after processing buffered inbound messages. A changed state suppresses the key without retrying it. This does not establish unreported physical state. A failed send, disconnected verification or unknown state never authorizes another toggle. Once manual Power selects standby from a verified on report, a failed fresh check stops the action and an already-standby report completes it without sending a key; neither case may fall through to wake. Diag preserves the actual POWER send error or timeout. Standby is confirmed only by the remote's explicit power report.

### Sleep timer

Selecting a duration explicitly authorizes one future standby operation for the saved PIN-bound network target. A fresh connection must authenticate the saved projector and report power on before the countdown begins. The arming check sends no power or wake commands. The in-memory countdown continues with the popup closed; it does not survive process restart and does not count system suspend time. Replacement and cancellation invalidate pending ticks. Manual Power, a changed saved network address, registration or forgetting the identity cancels the timer. At expiry wait for existing remote work to finish, close the interactive session, then use a fresh connection with the original certificate digest. The same digest is required for the existing guarded standby retry. Standby or unknown power never selects any wake path. Results are retained in Diag.

The notebook action is captured when the duration is selected. Keep on is the default for a new timer. The standby operation must finish successfully with an explicit authenticated standby report before any notebook request is made; disconnect, unknown state and still-on outcomes cannot authorize it. Suspend and PowerOff use the normal `org.freedesktop.login1.Manager` D-Bus methods with interactive authorization disabled. No elevation, force flags, inhibitor override requests or retries are used; logind may reject requests according to local policy. The applet reports request acceptance rather than claiming the notebook actually powered off. Diagnostics are in memory. Independent system suspend/shutdown policies are not changed.

### Network wake

When a pinned interactive connection reports standby, send Android BACK (4) through the same transmit_key path as the ordinary Back button, without closing or reconnecting first. When no suitable session exists, prepare the normal interactive connection. Any definitely-unsent retry must recheck pinned standby; no ambiguous or flushed BACK is replayed.

The applet's Back button has been observed waking the projector; the Power action's wake outcome must still be verified by a reported power-on state. If the expected power event is absent, recheck with a fresh pinned handshake without repeating BACK.

### Flipper Zero infrared

The remote **Power** button prefers Flipper IR over BACK when the pinned
projector reports standby and a Flipper can be selected. **Settings → Adv. →
Wake via Flipper** requests the IR path directly. Nebula detects a single
attached Flipper by its stable USB serial path. A configured path selects
that unit when several are attached. The Flipper only needs to be connected
over USB and aimed at the projector.

The Remote Service handshake retains power reports received before setup
finishes. When no current power report is available, either **Power** or **Wake via
Flipper** with a selected Flipper pings the saved projector address before
trying a new network handshake. A completed ping without a reply authorizes one IR attempt under
the user's standby assumption. A reply or ping error leaves the existing
non-toggle wake paths available. A missed ping can occur while the projector
is awake, and the captured NEC Power signal can then turn it off.

After either IR action, Nebula checks for an authenticated power-on report
and records the result in Diag. If the Flipper returns unfamiliar output,
Diag shows a short printable excerpt of the IR command reply. An uncertain
transmission is never retried. [Captured Flipper remote](../data/infrared/Nebular.ir).

The official firmware declares the IR CLI command non-parallel-safe.
Nebula identifies the running app with `loader info`, resolves listed app
names or a unique FAP using `top 0`, `storage tree /ext/apps` and `storage stat`,
and rechecks the original app before interacting with it. An explicit saved
name/path mapping can override automatic resolution. The CLI reports a name,
not the original external launch path or arguments; matching an AppID to a
unique installed filename is not a guarantee of the original path.

To avoid `loader close` / FuriSignalExit bypassing an app's cleanup, Nebula
uses the normal GUI Back press, short and release events, at most four taps.
It waits one second before polling, requires two idle observations separated
by 500 ms, then rechecks projector standby authorization immediately before
IR. After a complete IR reply (including rejection) or expired authorization,
it reopens only the original app and verifies its running name. If the serial
transport fails, it sends no further commands, and reports restoration as
unconfirmed. It never replays IR or launch commands or forces confirmation
dialogs. The app is restarted, not resumed at its original screen. The checks
are non-atomic; do not interact with the Flipper during the sequence. Serial
command phases, without app paths, are recorded in the applet's journal for
crash diagnosis. A transport failure also includes the failing command phase in Diag, independently of journal availability.

#### Captured Capsule 3 Laser IR codes

These hexadecimal values come from the four-byte little-endian fields in the saved remote. Button names match the capture. [Nebular.ir](../data/infrared/Nebular.ir)

| Button | Protocol | Address | Command |
| --- | --- | --- | --- |
| Power | NEC | `0x88` | `0x10` |
| Ok | NEC | `0x88` | `0x50` |
| Back | NEC | `0x88` | `0x18` |
| Settings | NEC | `0x88` | `0x1A` |
| Up | NEC | `0x88` | `0x17` |
| Down | NEC | `0x88` | `0x16` |
| Left | NEC | `0x88` | `0x4F` |
| Right | NEC | `0x88` | `0x51` |
| Home | NEC | `0x88` | `0x19` |
| Plus | NEC | `0x88` | `0x1C` |
| Minus | NEC | `0x88` | `0x46` |
| Calibrate | NEC | `0x88` | `0x48` |
| Voice | NEC | `0x88` | `0x45` |

### Bluetooth-assisted fallback

If network power is unavailable and a Bluetooth address is configured:

1. Connect to the saved, existing paired Bluetooth device.
2. Preserve diagnostics from the connection attempt, whether successful or failed.
3. Recheck the pinned network connection.
4. If standby is reported, send at most one BACK key.
5. If the network is still unavailable, try the validated WoWLAN target and recheck authenticated power if possible.

This is an experimental connection-based path, not a confirmed Nebula vendor wake command. Connecting may activate audio profiles and leaves Bluetooth connected. No guessed GATT writes, power toggles or changes to system pairings are made.

To skip Bluetooth wake, clear the saved Bluetooth address or explicitly invoke `--wake-saved`.

### Wake-on-WLAN

When network power is unknown and no Bluetooth target is configured, Power sends a standard magic packet to the manual or validated cached Wi-Fi MAC.

A standard magic packet comprises six FF bytes followed by sixteen copies of the MAC. Each eligible endpoint receives one packet (up to four in total), on UDP ports 9 and 7. A manually configured subnet broadcast uses only that address.

No VPN or firewall policies are changed. There is no acknowledgement. A successful send, missing BlueZ pairing or open TCP service cannot prove power state.

**Settings → Diag** retains the last power action and last wake attempt, including network, Bluetooth and WoWLAN diagnostics, until the corresponding action is repeated or the applet restarts. The tab also contains key-delivery failures, call-monitor status, status refresh and BLE inspection. The remote has no diagnostic text area.

## Randomized Wi-Fi MACs

### Automatic learning

A MAC is learned only after a successful PIN-bound, server-certificate-pinned Remote v2 control connection, using the distribution's iproute2 utilities:

- `ip route get` (JSON output)
- `ip addr show` (JSON output)
- `ip neigh show` (JSON output)

The projector must be on the same IPv4 subnet, the route must be directly on an ARP-capable broadcast link and the neighbour must be REACHABLE.

Discovery results and bare TCP reachability never authorize learning. No root privileges, ARP scanning or background polling are used.

### Cache and broadcast validation

| Property | Behavior |
| --- | --- |
| Scope | Private per-IP cache bound to the paired server certificate, local interface, local address and subnet broadcast |
| Lifetime | 30 days |
| Refresh | Successful pairing and Status connections, when possible |
| Invalidation | Re-pairing or forgetting the local identity |
| Before use | Recheck link context; refuse conflicting neighbours or routes through another interface |

Interactive key delivery does not wait for neighbour discovery.

With the default broadcast setting, the applet validates directed subnet and limited broadcast routes, skipping routes that leave the selected local interface. Broadcasts are source-bound.

The manual MAC override bypasses learning and cache checks, but does not bypass local broadcast route validation when the projector IP is configured. Without a projector IP, an explicit MAC uses the configured destination and kernel-selected route.

### Limitations

- A new randomized MAC cannot be learned while the projector is completely offline.
- Wake depends on firmware support for the address used in standby.
- Proxy ARP, repeated subnet/interface configurations on different networks, VLANs and AP isolation can make neighbour information ambiguous.

The cache is a best-effort local-link observation, not proof of hardware identity. If it fails, wake the projector with its physical remote and refresh Status.

## Bluetooth device management

Bluetooth authentication and Android TV network registration are separate.

COSMIC Settings manages pairing, unpairing, connection and authentication. The applet reads existing BlueZ paired records without initiating discovery, changing trust or requesting authentication. The dropdown lists paired devices with unambiguous addresses and prioritizes Nebula/Capsule names for convenience; names are not proof of identity.

A saved address is previewed only when it appears in the paired list. The saved Bluetooth address remains compatible with existing configurations. A manual address override is available in Adv. and is checked against an existing paired record before use.

If the matching record is absent, manage the pairing in COSMIC, refresh the list and explicitly confirm the correct projector. The applet does not pair or substitute alternative devices.

### Inspect BLE

Use **Diag → Connect & inspect Nebula BLE** or:

```sh
cosmic-ext-nebula-applet --probe-ble
```

This explicitly connects to the saved paired device and resolves GATT, even in standby. It reports service UUIDs and characteristic flags for the observed 2AFC candidate. It does not read arbitrary GATT values, send GATT writes or send power commands.

The test may activate audio profiles and leaves the Bluetooth connection active. A standard BlueZ connection alone is not the proprietary Nebula Connect remote protocol and cannot confirm wake.

Do not send undocumented writes.

## Wake testing

### Controlled WoWLAN test

1. Keep the projector on the same Wi-Fi network and initially connected to AC.
2. Use Status while awake to learn its current Wi-Fi MAC.
3. Put it in standby, not a long-press full shutdown.
4. Run `cosmic-ext-nebula-applet --wake-saved`, or press Power with no Bluetooth address configured.
5. Check the actual projected image and repeat after several minutes of standby and while on battery.

The saved-settings CLI reports the destination and source binding, or a routing error; it never consults remote power state. The explicit MAC CLI remains a low-level send using the supplied broadcast.

If Wi-Fi sleeps completely, the physical remote may be the only available wake method. Local routing, firewall rules and AP isolation can affect discovery and UDP delivery.

## Call interruption

The existing COSMIC Connect KDE Connect service does not publish a public telephony signal; it sends a desktop notification on ringing. The applet uses a filtered session D-Bus notification monitor and matches its ringing and active-call notification prefixes. The notification client opens a short-lived connection; the monitor observes unique-name registration signals and caches only names whose Unix process ID matches the current KDE Connect service. A direct sender lookup and fresh service-owner verification are performed for each matching call. The bounded in-memory cache expires after 30 seconds and is cleared when the service identity changes. Unverified notifications never trigger commands.

The COSMIC Connect adapter handles ringing and, when Outgoing calls is enabled, talking with the same configured actions. Missed calls and SMS are ignored. There is no caller-based deduplication, cooldown or pending-call latch: verified enabled notifications are serialized, and repeated calls from the same number are accepted. Talking may also describe an answered incoming call. No automatic restoration or journal monitor is used for COSMIC Connect.

If only standard KDE Connect owns its D-Bus service name, the adapter instead follows the authenticated daemon PID's new user-journal entries matching its telephony and pausemusic debug events. The telephony callReceived log represents ringing; missedCall does not trigger anything. The pausemusic mute log represents ringing or talking; the explicit unmute log ends the tracked interruption. Require the plugin and logging configuration in the [call interruption guide](calls.md#standard-kde-connect-optional-journal-integration). A tracked interruption suppresses duplicate start events until an end log, after which a new start is accepted. A start that neither transmits pause nor confirms a new mute does not create a restoration latch. Journal closure or a backend/settings change clears the latch without inferring a call end. Missing logs and concurrent calls remain limitations. No call duration is inferred from notification expiry or silence. Diag reports the selected backend, detection counts and standard KDE Connect restoration results. No caller details are retained or logged.

| Action | Key or condition |
| --- | --- |
| Pause | Explicit Android media pause (127), never play/pause toggle |
| Mute | Send a single mute key only if the projector reports power on and known unmuted sound |
| Unknown volume | Wait up to three seconds for a late initial report, then skip mute if still unknown |

The interruption uses the same interactive connection readiness delay as normal keys. Pause has no application-level execution acknowledgement; mute additionally waits up to three seconds for a reported muted state. For standard KDE Connect only, on a verified unmute log, restore only confirmed mute changes (if currently muted) and send explicit PLAY (126) only after a successfully transmitted PAUSE (127). Since Remote v2 cannot report prior playback state, this may start previously paused media. Restoration requires the original pinned projector certificate and a fresh power-on report. Do not retry ambiguous writes or wake the projector. If session-bus monitoring is denied, sender verification fails or the notification format changes, automatic triggering does not work. The manual command remains available. Do not weaken bus security policy to enable it.

## Native layout and key mapping

The remote uses native libcosmic buttons and containers with limited geometry-only styling in `src/remote_ui.rs`.

- Rounded card, circular directional group with five separate clickable keys, and pill-shaped power/media keys.
- Volume and program rockers with two independent native buttons, matching outer corners and larger +/− labels.
- Three equal-width columns, aligned with Back/Home/Input and the media row.
- Shared 408 × 840 logical-pixel popup for remote, settings and authentication; scrollable on smaller screens subject to compositor constraints.
- Centered card and controls, symmetric settings padding, reserved native overlay scrollbar gutter.
- Fixed settings header, equal-width tabs and autosave footer; native rows, right-aligned switches, full-width fields and aligned actions.
- System theme colors and native interaction states; no background images, custom rendering engine, hard-coded palette or extra UI dependencies.

Input uses TV_INPUT (178). Program up/down uses CHANNEL_UP (166) and CHANNEL_DOWN (167). The ineffective Focus control is removed. Device-specific handling remains unverified.

## Registration security

New pairings pin the exact server certificate on control connections. A changed certificate or different certificate on the pairing/control ports requires investigation or re-pairing.

Legacy identities remain usable on a trusted LAN but cannot learn or use cached automatic MACs until re-paired. The applet rejects public IP addresses.

Valid explicit address edits, network selections and call-interruption options are written atomically once the complete configuration is valid. Existing unreadable or malformed configuration files are never silently overwritten.

## Automated tests

```sh
cargo check --workspace --all-targets --locked
cargo test --workspace --all-targets --locked
python3 -m unittest discover -s tests -p 'test_restart_applet.py'
```

Coverage includes configuration persistence, address validation, Bluetooth preview selection, magic packet structure and UDP loopback, file permissions, identity framing and matching, certificate pinning, pairing PIN format, key delivery and connection races, power-state guards, delayed call-mute volume reports, local route/neighbour validation and MAC cache expiry.

CI uses the committed lockfile and does not contact a projector. Hardware interoperability remains separate from automated test success.
