# COSMIC Nebula Applet

A native COSMIC panel remote for the Anker Nebula Capsule 3 Laser and compatible Android TV / Google TV projectors. All device traffic stays on the local network or the system BlueZ D-Bus service. No ADB, cloud account, root, separate daemon or third-party system binaries are required at runtime. Automatic MAC learning uses the distribution's standard iproute2 utilities.

**Development status:** initial implementation; hardware support has not been verified. In particular, standard Wake-on-WLAN support is firmware and standby-mode dependent. Packet transmission is not proof of wake-up.

## Features

- One Power button checks the PIN-bound network remote state and selects standby when on, when standby is reported sends Android TV BACK (keycode 4) directly, and when network power is unknown attempts the existing experimental Bluetooth-assisted or standard UDP wake path. Standby is verified and retried at most once only if a fresh authenticated connection reports the projector is still on.
- Local mDNS discovery of Android TV Remote v2 services, with manual address selection.
- On-screen six-hex-digit pairing, saved private identity per local IPv4 address, explicit standby, navigation, volume, mute and media keys.
- Manual power/volume status query through Remote v2; unauthenticated TCP reachability does not imply the projector is awake.
- Optional Bluetooth wake using an explicitly selected existing system pairing. COSMIC Settings manages Bluetooth discovery, pairing, authentication and device management; the applet reads paired BlueZ devices and retains explicit BLE wake diagnostics.
- Native COSMIC panel popup with large navigation and media keys, aligned volume/program rockers and icon-only mute/TV settings, guided setup, grouped Connection/Calls/Advanced settings, English and German primary UI labels, configuration persistence, non-graphical wake and probe diagnostics.

## Build and installation

Target: Pop!_OS 24.04 / COSMIC. Rust 1.93 or newer is required by the pinned libcosmic revision. Use the distribution packages when available. Do not install an unofficial system Rust toolchain just to satisfy this requirement; use a compatible build environment instead.

```sh
sudo apt install cargo rustc iproute2 python3 build-essential cmake pkgconf libexpat1-dev libfontconfig-dev libfreetype-dev libxkbcommon-dev libwayland-dev libudev-dev libdbus-1-dev libgbm-dev libclang-dev
cargo build --release --locked
make install
```

Add **Nebula Remote** through COSMIC Settings → Desktop → Panel → Applets. `make install` requests a restart of running Nebula applets owned by the invoking desktop user after successful installation, letting COSMIC's panel supervisor relaunch them. It does not restart the panel or launch a standalone applet. Use `make restart` to request the same restart independently, or `make install RESTART=0` to skip it. Staged installs with `DESTDIR` never restart live processes. Run the command as your desktop user, not as root; only file installation needs sudo. On first installation, add the applet to the panel; a panel reload or logout/login may be needed. Uninstall with `make uninstall`; saved configuration is intentionally preserved.

Build dependencies are fetched by Cargo. The Android TV protocol module is vendored at a documented upstream revision to avoid an incompatible dependency pin. Cargo.lock is checked in; builds and CI use locked dependencies.

The remote layout uses native libcosmic buttons and containers with small geometry-only styling extensions isolated in `src/remote_ui.rs`. The rounded card, circular directional group with five separate clickable keys, pill-shaped power/media keys and vertical volume group use system theme surfaces, accent colors and native interaction states. The volume rocker has two independent, closely spaced native buttons with matching outer corners and larger +/− labels. Remote, settings and authentication use the same 408 × 740 logical-pixel preferred popup geometry, with scrolling for longer content. The compositor may constrain popups on smaller screens. The remote card and its contents are centered, and settings use symmetric padding and a permanent gutter for the native overlay scrollbar. Settings keep the header, equal-width tabs and autosave footer visible, use native COSMIC settings rows with right-aligned switches, full-width input fields and consistently aligned action buttons. There are no background images, custom rendering engines, added dependencies or hard-coded colors.

## Configuration

1. Turn the projector on using its physical remote.
2. Open **Settings → Connection**. Enter the projector's local IPv4 address or use **Find projector on Wi-Fi**. The mDNS list is not proof of device identity; select the correct device yourself.
3. Under **Advanced**, leave the **Wi-Fi MAC override** empty for automatic learning. If needed, enter the current Wi-Fi MAC shown by the projector or router; it is not the Bluetooth MAC. A manual override always takes priority over an automatically learned address.
4. Leave the broadcast destination at `255.255.255.255` for automatic subnet and limited broadcast selection, or set your actual subnet broadcast address (not necessarily an address ending in .255). When a projector IP is saved, a manually supplied MAC uses the same validated local broadcast route. With no projector IP, an explicit MAC uses the configured destination and kernel-selected route.
5. In **Connection**, choose **Register remote** and enter the six hexadecimal digits shown on the projector. Existing legacy pairings can be renewed through **Advanced → Re-register remote** to enable certificate pinning. While the projector is awake, use **Status** to refresh the last-known MAC.
6. Optionally select **Open Bluetooth settings** in Connection and pair the projector using COSMIC. Return to the applet, select **Refresh paired devices**, choose the correct projector, then select **Use selected paired device**. A previously saved address is previewed only when it is present in the paired list. No new device is automatically selected. Bluetooth is not required for network registration.

Valid explicit address edits, network selections and call-interruption options are written atomically as soon as the complete configuration is valid. Bluetooth dropdown selections remain pending until explicitly confirmed. Refreshing or opening COSMIC settings never changes the saved target. Incomplete or invalid edits leave the last saved settings active and display a persistent warning. Existing unreadable or malformed configuration files are never silently overwritten. Ordinary settings save automatically; the paired-device selector requires explicit confirmation. The applet sends no commands on startup, does not perform Bluetooth pairing, and does not retry ambiguous remote key actions. Network registration requires explicit confirmation. Public IP addresses are rejected. Opening the registered remote prepares a network session without sending a key. Navigation and media keys use a 64-entry FIFO queue and reuse an authenticated connection for up to 20 seconds of idle time. A cold connection uses the full network handshake timeout; a failed connection or a key known not to have begun transmission can be retried once. An ambiguous write is never replayed, and later independently requested keys remain queued. Unsent keys expire after 60 seconds or are cancelled on closing the popup or entering settings. The remote does not display routine key transmission diagnostics or counters. Power-operation feedback appears below the controls only when available; no space is reserved between Power and the directional pad. Delivery failures are retained in the settings status. A flushed frame does not establish that Android performed the action. Settings, Status and Power are disabled while keys are pending; the opt-in call adapter remains independent. Power and Status close the interactive session before opening a fresh connection.

## Randomized Wi-Fi MACs

The applet learns a current neighbour MAC only after a successful PIN-bound, server-certificate-pinned Remote v2 control connection, using `ip route get`, `ip addr show` and `ip neigh show` in JSON mode. Discovery results and bare TCP reachability never authorize learning. The route must be directly on an ARP-capable broadcast link with the projector on the same IPv4 subnet, and the neighbour must be REACHABLE. No root, ARP scanning or background polling is used.

The private per-IP cache is tied to the paired server certificate and the local interface, local address and subnet broadcast. It expires after 30 days. Pairing again or forgetting pairing clears it. Successful pairing and Status connections refresh it when possible; interactive key delivery does not wait for neighbour discovery. Before using a cached MAC the applet rechecks the local link and refuses a conflicting neighbour or a broadcast route through another interface. It uses source-bound local broadcasts; the default setting validates both the directed subnet broadcast and limited broadcast for UDP ports 9 and 7, skipping routes that leave the selected local interface. The manual override bypasses MAC learning and cache checks, not local broadcast-route validation when a projector IP is configured.

The **Power** button first checks the saved PIN-bound remote's reported power state. If power is on, it selects standby; if standby is reported, it sends one BACK key (Android keycode 4) over that authenticated network connection without involving Bluetooth. BACK was observed waking the projector; whether the Remote v2 transport reproduces this behavior must be confirmed by the reported power state. If the initial power event is absent, recheck using a fresh pinned handshake without repeating BACK. If the network state is unavailable, the power action attempts the configured Bluetooth wake path or WoWLAN. After Bluetooth wake preparation (successful or failed), it preserves diagnostics and rechecks the pinned network connection. If the network is still unavailable, it tries WoWLAN only for the existing configured or validated cached Wi-Fi target and rechecks authenticated power if possible. Neither a missing BlueZ pairing record nor a sent magic packet proves standby or wake. No pairing is changed automatically. Legacy registered identities must be renewed to enable this state-based control. When network power is initially unknown, the Bluetooth wake path connects to the saved paired Bluetooth device if a Bluetooth address is configured. If the registered network remote becomes available, it checks the reported power state and sends at most one BACK key only when standby is reported. This is an experimental connection-based path, not a verified Nebula vendor wake command; it can activate audio profiles and leaves Bluetooth connected. It does not send guessed GATT writes or power toggles; the applet can try WoWLAN when Bluetooth preparation does not produce an available network remote. Clear the saved Bluetooth address to skip Bluetooth wake when network power is unknown, or use the existing `--wake-saved` CLI directly. When network power is unknown and no Bluetooth address is configured, Power sends a magic packet using the manual or validated cached MAC. Each eligible endpoint receives one packet (up to four total, ports 9 and 7). An explicitly configured subnet broadcast uses only that address. No VPN or firewall policies are changed. **Settings → Advanced → Last wake attempt** retains network, Bluetooth or WoWLAN diagnostics until another wake attempt or applet restart. For standby, the applet sends Android's POWER key only on a fresh PIN-bound connection reporting power on, because some Android TV implementations ignore SLEEP. It waits up to three seconds for a standby event. If not confirmed, it reconnects to check the reported state. A successful first send followed by an explicit still-on report permits one retry (two sends maximum). A failed send, disconnected verification or unknown state never authorizes another toggle. Standby is confirmed only by the remote's explicit power report; the outcome is shown in the remote view. A new randomized MAC cannot be learned while the projector is completely offline; wake also depends on firmware support for the address used in standby. Proxy ARP, repeated subnet/interface configurations on different networks, VLANs and AP isolation can make local neighbour information ambiguous; the cache is a best-effort local-link observation, not proof of hardware identity. If it fails, wake with the physical remote and refresh Status.

## Wake method research tool

Put the projector into standby, close the phone remote app, then run `cosmic-ext-nebula-applet --find-wake`. It reads the same private applet configuration and uses the saved Bluetooth MAC and projector IP. No new pairing, unrelated device selection or interactive confirmation. The tester accesses the saved BlueZ device directly, attempts a bounded address-filtered refresh only if its paired record is missing, and reuses a single existing paired Bluetooth session. If the transport cannot be prepared, remaining Bluetooth sequences are not executed. A valid pinned network identity allows automatic power confirmation; without one, an initially unreachable Remote v2 TCP service becoming reachable on two successive probes is reported only as a **network-online candidate**, not confirmed power. An already reachable service without a power verifier cannot provide a transition; the tool stops without commands. See [Bluetooth protocol research](docs/nebula-ble.md#cli-wake-method-research). Raw JSON BLE variants are hypotheses only. A single explicit POWER experiment remains available via `--test-ble-power MODE --confirmed-standby`. The applet's normal wake transport is unchanged.

## Test wake on the Capsule 3 Laser

Use standby, not a long-press full shutdown. Keep the projector on the same Wi-Fi network and initially connected to AC. Use Status while awake to learn the current Wi-Fi MAC, then use the saved-settings WoWLAN CLI in standby (or the Power button with no Bluetooth address configured). A standard magic packet is six FF bytes followed by sixteen copies of the MAC, transmitted to UDP port 9 or 7. There is no acknowledgement.

The applet can also be run without a Wayland session for a controlled test:

```sh
cosmic-ext-nebula-applet --wake-saved
cosmic-ext-nebula-applet --wake 02:12:34:56:78:9A 192.168.1.255
cosmic-ext-nebula-applet --probe 192.168.1.20
```

Replace the example addresses. The saved-settings command reports the destination and source binding, or a routing error; it never consults the remote power state. The explicit MAC CLI remains a low-level send using the supplied broadcast. Check the actual projected image and repeat after several minutes of standby and while on battery. A successful UDP send or an open TCP port does not indicate wake success. If Wi-Fi sleeps completely, the physical remote may be the only available wake method. Local routing, firewall rules and AP isolation can affect discovery and UDP delivery.

## Pause and mute on incoming calls

Enable **Call interruption** under **Settings → Calls** and choose **Pause**, **Mute**, or both. Save a paired projector address first. Use **Test pause and mute** to test the saved options without a phone call. The CLI command `cosmic-ext-nebula-applet --pause-mute` sends both commands to the saved paired projector, only if it reports being awake.

The existing [cosmic-ext-connect-applet service](https://github.com/cosmic-ext-orbit/kdeconnect/blob/master/kdeconnect-core/src/plugins/telephony.rs) does not publish a public telephony signal; it sends a desktop notification on ringing. This opt-in adapter uses a filtered session D-Bus notification monitor, verifies the sender's Unix process ID against the KDE Connect service and matches its current incoming-call notification prefix. It does not retain or log caller names, phone numbers, images or notification bodies. No extra phone connection, daemon, cloud service or system package is needed. If session-bus monitoring is denied, the sender cannot be verified or the notification format changes, automatic triggering does not work; the manual command remains available. Do not weaken bus security policy to enable it.

The projector receives Android TV's explicit media pause key (127), never play/pause toggle, and a mute key only when the remote reports sound is not already muted. If sound state is unavailable, muting is skipped to avoid accidentally unmuting. Neither command guarantees application-level acknowledgement; compatibility with native apps, Cast and HDMI depends on their handling of Android media keys. No power-on command or automatic resume/unmute is sent. The adapter ignores talking, missed-call and SMS notifications and suppresses duplicate attempts for ten seconds. These behaviors are not hardware-tested.

## Bluetooth and projector-specific controls

Bluetooth authentication and Android TV network registration are separate. Pair, unpair, connect and manage devices through COSMIC Settings. The applet reads the existing paired BlueZ records without starting a discovery session, changing trust or requesting authentication. The dropdown lists only paired devices with unambiguous addresses, prioritizing Nebula/Capsule names for convenience; names are not proof of identity. Confirm the correct projector explicitly. The saved Bluetooth address remains compatible with existing configurations; a manual address override is available in Advanced and is checked against an existing paired record before use.

The applet no longer provides a Bluetooth authentication agent or pairing workflow. The only Bluetooth connections initiated by the applet are explicit experimental wake and diagnostic operations on the saved paired target. The separate network registration PIN screen is unchanged. If BlueZ does not expose a matching paired record, manage the pairing in COSMIC, refresh the list and explicitly select the correct target. No new or alternative device is paired automatically.


The standard BlueZ connection alone is not the proprietary Nebula Connect remote protocol. Use **Advanced → Connect & inspect Nebula BLE** (or `cosmic-ext-nebula-applet --probe-ble`) with the saved, paired Bluetooth address to establish a connection and resolve GATT, even in standby. The explicit test may activate audio profiles and leaves the connection active. It reports the service UUID and characteristic flags for the observed 2AFC candidate, but sends no power or GATT commands. Check the physical projector separately; a successful connection does not confirm wake. See [Bluetooth protocol research](docs/nebula-ble.md). Use the diagnostic report to establish available services and characteristics. Do not send undocumented writes. Experimental Bluetooth-assisted wake is available via the Power button or `cosmic-ext-nebula-applet --wake-bluetooth`; actual Bluetooth wake capability is unverified. The Input button sends the documented Android TV_INPUT (178) code. It sits alongside Back and Home; the ineffective Focus control has been removed. Program +/- sends CHANNEL_UP (166) and CHANNEL_DOWN (167). The projector or foreground app may ignore these keys; their physical effect is not verified. Native vendor GATT wake, confirmed autofocus/keystone, brightness, direct HDMI selection, application shortcuts and text entry are not implemented. Further development requires device-specific evidence and interoperability testing.

## Security and privacy

- Settings and pairing identities are saved in `${XDG_CONFIG_HOME:-$HOME/.config}/cosmic-ext-nebula-applet/`; directory mode 0700, files mode 0600. The private key is unencrypted on disk; protect the user account and disk. Do not share identity files.
- Pairing uses the PIN displayed on the selected projector and the Android TV Remote v2 protocol. New pairings pin the exact server certificate on subsequent control connections; a certificate change or different certificate on the pairing/control ports requires investigation or re-pairing. Legacy identities remain usable on a trusted LAN but cannot learn or use cached automatic MACs until re-paired. Use only a trusted LAN. Do not forward ports 6466/6467 or expose the projector to untrusted networks.
- Remove local pairing identity through settings if no longer needed. Revoke the corresponding remote on the projector separately; deleting the local key clears its automatic MAC cache but does not revoke authorization on the TV.
- Discovery is local mDNS. No analytics or cloud calls. The optional call adapter listens locally only while enabled; it does not poll the projector. Bluetooth inspection lists service identifiers only; it does not read arbitrary GATT values.
- Keep MAC addresses, IP addresses, device names, pairing codes and credentials out of public issues unless explicitly redacted.

## Testing

```sh
cargo check --workspace --all-targets --locked
cargo test --workspace --all-targets --locked
```

Tests cover Bluetooth preview selection, exact magic packet structure, UDP loopback, address validation, configuration persistence, file permissions, identity framing, certificate pinning, pairing code format, distinct wake/sleep keys, local route/neighbour validation and MAC cache expiry. CI must pass before this draft is treated as buildable. Real hardware tests are separate; CI does not contact a projector.

## Protocol references

- [COSMIC libcosmic](https://github.com/pop-os/libcosmic)
- [chromiacast Android TV Remote v2](https://github.com/pronkproject/chromiacast)
- [Android TV Remote v2 protocol reference](https://github.com/tronikos/androidtvremote2)
- [BlueZ Device API](https://bluez.readthedocs.io/en/latest/device-api/)

Licensed under the [MIT License](LICENSE).
