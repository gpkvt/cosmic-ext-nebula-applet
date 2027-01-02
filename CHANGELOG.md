# Changelog

## Unreleased

- `make install` now clears the terminal and pulls with fast-forward only before building, installing and restarting. Use `UPDATE=0` to skip the pull; staged installs never pull.

- Add a native Copy diagnostics button to the Diag tab, including the latest operation, power/wake, key-delivery and call reports without running hardware operations.

- Include the failing Flipper serial command phase directly in Diag, even when stderr is not captured by the desktop journal. Redact app launch and storage paths.

- Automatically resolve the running Flipper app before IR wake, exit via bounded normal Back navigation rather than `loader close`, wait for confirmed idle, and restart and verify the original app. Resolve listed apps and uniquely matched SD-card FAPs without manual configuration; retain an optional exact mapping. Preserve one-shot IR and avoid further writes after transport failure. Add mocked lifecycle, ambiguity and failure tests and serial phase diagnostics.

- Fix Flipper IR wake reboots associated with app lifecycle commands by removing automatic loader inspection, closure and reopening. Send IR directly, leave running apps alone and report busy or uncertain transmission without replay. Legacy app-restoration settings no longer activate loader operations.

- Shorten the README and reorganize user documentation into focused installation, setup, remote, call, troubleshooting and privacy guides. Expand configuration defaults, diagnostic workflows and integration limitations; retain the technical references.

- Generalize Flipper app restoration to built-in apps and configured SD-card FAPs, with the existing Unitemp setting carried forward.

- Add an opt-in setting to close the verified Unitemp app before a Flipper IR wake and reopen it afterwards, with loader verification and Diag feedback.

- Wait for a complete Flipper console prompt after the IR command and include a short reply excerpt when transmission remains unconfirmed.

- Share the Flipper wake decision between the Advanced Wake via Flipper button and the main Power button, and ping before waiting for a network handshake when power is unknown.

- Let a manual Power press try one Flipper IR command after a missed ping to the saved projector when authenticated power verification is unavailable. Label the standby assumption in Diag.

- Prefer an attached Flipper for confirmed standby wake from the Power button. Preserve early Remote Service power reports during setup and identify missing standby evidence in Diag.

- Detect a single connected Flipper Zero and offer an explicit USB IR wake action for the Capsule 3 Laser. Send the captured signal directly after authenticated standby, then check reported power.

- Require a fresh PIN-bound power-on report before arming or replacing a sleep timer.

- Reduce Cast lag by preparing four one-second segments before playback and keeping six seconds in the live playlist.

- Embed the COSMIC Cast library in Nebula. Discover receivers, select a screen or window through the desktop portal, and stop casting from the remote popup. Choose **Cast** or **HDMI** from the Input button’s popover. Receiver buttons show the full device name and address on separate lines. Start another cast after stopping without manually searching for receivers again.

- Reject duplicate applet instances before starting the UI or call monitor. Use a standard-library nonblocking file lock in the private user runtime directory, released automatically on process exit; keep CLI commands independent. Add isolated locking and restart regression tests.
- Fix review findings: preserve unknown power on disconnected Status checks and label legacy unpinned status; avoid latching no-op standard KDE Connect interruptions, report journal termination and honor COSMIC Connect precedence on incoming journal events; register the newly saved IP instead of the previous draft target; confine staged uninstall to DESTDIR without sudo. Add regression tests for no-op restoration and staged uninstall.

- Use the existing interactive readiness window for fresh power connections, avoid unnecessary duplicate handshakes, and allow one connection-only retry before manual Power sends any key. Keep a selected standby action from falling through to wake and preserve actual POWER send failures in Diag. Existing standby retry limits and timer confirmation rules remain unchanged.

- Recheck reported power and mute preconditions inside the remote transport immediately before guarded writes, preventing queued automatic actions from using superseded state. Keep ordinary explicit remote keys and existing Power sequencing unchanged. Add isolated duplex regression tests.

- Add a recognizable arrow-entering-circle source icon to the Input button while retaining its text label, tooltip and existing navigation-row geometry. Render Back, Home and Input with a shared native 16px symbolic-icon size and 15px labels.

- Replace the remote registration caption with the live sleep-timer countdown while a timer is active; share countdown formatting with the timer menu and restore the normal caption when the timer ends or is cancelled.

- Add optional notebook suspend or shutdown to the sleep timer (default: keep on). Request normal logind power actions only after confirmed standby of the original projector; fail closed on unknown state or transport errors, without forced power changes or retries. Add mocked sequencing and failure regression tests.

- Add a native sleep-timer menu with 15–120 minute presets, remaining time, cancellation and an active indicator. Reuse verified standby for the original pinned projector only, without wake fallbacks; retain results in Diag and cancel on manual power or network identity changes.

- Separate COSMIC Connect notification-based interruption from optional standard KDE Connect journal-based interruption/restoration. Remove COSMIC Connect's call-end latch and logging requirement; accept consecutive verified calls without caller-based or timed suppression. Ignore missed calls in both integrations. Detect standard KDE Connect using its actual telephony/pausemusic log messages and authenticate the daemon PID. Document required plugin settings and logging.

- Remove experimental wake CLI commands, the research runner, speculative BLE writes, and research-only Bluetooth discovery. Retain ordinary wake and read-only diagnostics. Remove unused vendored wire tracing and the unnecessary X.509 signature-verification feature.

- Rename the outgoing-call option and reuse the incoming pause/mute choices. Track interruptions across ringing/talking and restore confirmed mute changes and transmitted pause after a verified KDE Connect call-end journal event. Require the original pinned projector identity and report end detection/restoration in Diag; document INFO logging and playback-state limitations.

- Add an independent, default-off active-call mute option for KDE Connect call-in-progress notifications (outgoing or answered incoming). Keep incoming pause/mute settings unchanged, deduplicate actions separately, and show active-call detection counts in Diag.

- Authenticate short-lived KDE Connect notification senders at unique-name registration as well as on incoming notification receipt. Retain independent monitor status, notification/match/verified/rejected/duplicate counts and last automatic pause/mute outcome in Diag. Keep monitoring during bounded interruptions, use settled interactive connections, and verify reported mute state when available. Add isolated D-Bus monitor and sender-cache regression tests.

- Shorten the connection and advanced settings tab labels so all four tabs fit within the shared popup width, including German labels.

- Route Power's standby-to-wake BACK through the same popup command queue and interactive key transmission as the Back button, retaining the pinned standby guard and fresh power-on checks before POWER. Move power, wake, key delivery, call-monitor and BLE diagnostics into a dedicated Diag settings tab and remove the remote feedback area completely.

- Remove RustCrypto `rsa` (GHSA-c38w-74pg-36hr / CVE-2023-49092) and its unused dependencies. Generate RSA identities via rcgen's AWS-LC backend and validate imported PKCS#8 keys against their certificates with the existing rustls AWS-LC provider. Preserve saved pairing format and certificate pins.

- Retire idle interactive sessions after five seconds, allow newly authenticated sessions 250 ms to settle, and process already buffered server pings/disconnects before queued keys. Retain safe retry of demonstrably unsent keys only; no synthetic or duplicated key presses.

- Remove the reserved feedback gap between Power and the directional pad. Display power feedback below the controls only when available.

- Activate the call notification stream before enabling monitoring, bound monitor setup, and expose the last call interruption outcome in Calls settings only. Wait for a late Remote v2 volume report before guarded mute, without replaying toggles or sending wake commands.

- Increase shared popup height to 840 logical pixels, remove the ineffective Focus button, align Back/Home/Input and the three media controls, and remove routine key delivery counters from the remote. Preserve the ordered command queue and power-operation feedback.

- Align three equal-width remote columns with Back/Home/Focus; add matching volume and program rockers, icon-only mute and TV settings, and replace unused Menu and Stop with standard Android Focus and TV Input keys. Program, focus and input handling remain device/app dependent.

- Prepare the registered network session when the remote opens, allow full cold handshakes, increase the bounded FIFO to 64 keys, retry only demonstrably unsent keys, and preserve independently queued presses after errors. Show sent/pending/failed counts and persistent delivery diagnostics without shifting remote controls. Add transport tests for repeated frames and connection closure before or after a key write begins.
- Remove unused separate Wake/Standby key variants and the obsolete generic Bluetooth operation dispatch. Share pinned wake verification across transports, recheck unconfirmed BACK without replay, and close the interactive connection before power/status actions. Retain the explicitly invoked research CLI separately.

- Use Android TV BACK (keycode 4) for the projector's network wake action when authenticated standby is reported, based on the observed BACK wake trigger. Confirm power via the remote and never send BACK as a wake action when power is on or unknown.

- Delegate Bluetooth discovery, pairing and authentication to COSMIC Settings. Remove the applet-owned BlueZ agent and pairing UI; select only an explicitly confirmed existing paired device, preserve saved targets and network PIN identities, and retain explicit wake/diagnostic access to the saved projector.

- Use an already authenticated network session for standby or explicit WAKEUP without requiring Bluetooth; allow the normal network handshake timeout and preserve network and Bluetooth diagnostics. If Bluetooth wake fails, recheck the network and otherwise attempt the existing validated WoWLAN path without changing pairings.

- Combine wake and standby into a single remote power control; select standby only on a fresh pinned power-on report, verify the outcome, and allow one retry only after a successful send and a fresh still-on report. Keep unknown power distinct from standby and show power-operation feedback in the remote view.

- Add native COSMIC applet with manually configured Wi-Fi and Bluetooth addresses.
- Add standard UDP wake packet and explicit Android TV Remote v2 wake/sleep and remote keys.
- Add local mDNS discovery, on-screen PIN pairing and private per-address identity files.
- Add network status checks and BlueZ device inspection, connect/disconnect, and exposed battery/GATT service diagnostics.
- Add unit tests, GitHub Actions checks, desktop entry, icon, and Makefile-based installation.

- Vendor the MIT-licensed Android TV Remote v2 module to resolve an incompatible time dependency pin.

- Add opt-in incoming-call interruption using local KDE Connect notifications and generic Android TV pause/mute keys; no additional phone connection.
- Include missing tracing dependency in the vendored protocol module.


- Prefer the explicit paired Android TV wake command; fall back to a manually supplied or automatically learned Wi-Fi MAC.
- Learn randomized MACs after pinned remote connections, validate local routes and neighbour state, and expire the private cache after 30 days. Existing pairings must be renewed to enable automatic learning.
- Pin the server certificate on new PIN pairings and reject certificate changes.

- Add in-applet Bluetooth discovery and explicit pairing with the existing BlueZ authentication agent; allow selected or manually entered Bluetooth addresses to be used before saving settings.

- Keep operation status visible while scrolling, use a Bluetooth device dropdown, and distinguish BlueZ authentication failures in pairing feedback.

- Use the maintained AWS-LC rustls provider for remote TLS, replacing the deprecated ring provider without changing PIN pairing or certificate pinning.

- Request a restart of the invoking user's running, COSMIC-panel-managed Nebula applets after successful installation; add a standalone restart target and opt-out.

- Persist valid settings and device selections immediately, preserve the last valid configuration on invalid edits, and report persistence errors without overwriting corrupt settings.
- Handle Bluetooth authentication directly with a temporary, device-scoped BlueZ agent, explicit user confirmation/PIN entry, cancellation and verified paired-address persistence.

- Route manually configured wake MACs through the validated local subnet when an IP is saved, report source and destination, and add an explicit magic-packet-only wake action and CLI diagnostic.

- Redesign the taller popup with remote-style key spacing, a centered directional pad, a vertical volume group, dedicated playback controls, and grouped Connection/Calls/Advanced settings. Use native COSMIC widgets with isolated geometry-only styling for the circular directional group, rounded card, pill-shaped buttons and grouped volume controls. Preserve theme colors and native interaction states, and apply the taller popup to the remote as well as setup.
- Preview the first Bluetooth scan result (preserve a matching saved selection), require explicit confirmation before pairing, and guide Bluetooth pairing directly into network registration with a dedicated PIN screen. Remove redundant Save/Connect/Disconnect controls from setup.

- Match popup autosize and Wayland positioner limits, size to content rather than a fixed height, and avoid reserving blank status space. Simplify the volume group into a two-part rocker with larger plus/minus labels and no surrounding pill.

- Reuse a short-lived authenticated remote session with a bounded FIFO of explicit key presses, expire stale input and discard pending commands on errors or closing the popup. Keep diagnostics in settings and remove the remote status banner.
- Consolidate wake into one direct magic-packet button. Use a fresh, state-guarded single POWER press for standby instead of SLEEP, without retries or wake toggles.

- Center the remote card and footer in the full popup width, and align the volume rocker, Mute and TV settings in shared equal-height rows.
- Send saved-settings wake packets to validated UDP ports 9 and 7 on the configured subnet broadcast (also limited broadcast in automatic mode); report rejected routes and individual transmission failures, retain the last wake attempt in Advanced settings, and keep the existing learned-MAC safeguards.

- Keep settings and pairing screens at a stable preferred height with scrollable content, pinned settings navigation and autosave footer, equal-width tabs, native right-aligned switch rows and consistent form/action alignment.

- Begin evidence-backed Nebula BLE support: model the observed logical power press/release, add explicit saved-paired-device connection/GATT capability probing with service ownership verification, and expose the probe in Advanced settings and the CLI. Keep wire writes disabled pending validated framing.

- Route Wake to an explicit connection attempt on the saved paired Bluetooth address when configured; if the registered network remote becomes available, send at most one explicit WAKEUP key and report observed state. Retain direct WoWLAN for configurations without Bluetooth and the existing CLI. Add --wake-bluetooth; do not send speculative GATT writes or toggles.

- Use the non-deprecated zbus OwnedObjectPath re-export for Nebula BLE GATT inspection.

- Use identical preferred popup geometry in remote, settings and authentication views. Center the remote card and its inner controls, and reserve symmetric padding and scrollbar gutters in settings without changing button sizes or commands.

- Add CLI-only wake method discovery using the existing saved Bluetooth pairing and pinned network identity. Test bounded non-toggle wake hypotheses, verify reported power and report the first candidate; keep single POWER experiments explicitly separate.

- Allow wake research with the existing Bluetooth pairing alone when a network identity is absent or invalid; skip unsupported network methods and use explicit physical confirmation instead of claiming automatic power verification.

- Resolve Bluetooth devices by their current BlueZ Address property rather than object-path suffix; require the existing applet configuration for wake research, print its path and allow explicit session-only selection of an already paired device if the saved address is stale.

- Restrict wake research to the applet's saved Bluetooth target, remove the unrelated system-pairing fallback, and keep dropdown selections pending until pairing succeeds. Document shared BlueZ bond ownership versus private network registration.

- Remove the wake CLI's redundant Bluetooth pairing preflight and share the applet's typed BlueZ property reader for actual commands. Keep the saved target and pairing unchanged.

- Access the saved Bluetooth target directly and reuse one paired research session, with bounded exact-address refresh if necessary. Stop on transport preparation failure. Remove interactive wake confirmations; distinguish authenticated power on from an automatically observed, unverified network-online transition.

Hardware wake, remote and Bluetooth interoperability are not yet verified.
