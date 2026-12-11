# Applet architecture and development

[Documentation index](README.md) · [Project README](../README.md)

Nebula Remote is a local COSMIC panel applet for Android TV Remote v2 projectors. It combines a libcosmic interface with a Rust transport library. The Google Cast sender is a separate Rust package linked into the applet. Protocol behavior and recovery rules are detailed in the [remote reference](remote-behavior.md) and [Cast reference](casting.md).

## Rust workspace

The workspace uses Rust edition 2024 and requires Rust 1.93 or later. Cargo resolves the applet, the vendored Android TV Remote crate and their dependencies using the committed lockfile. The manifest pins the libcosmic and COSMIC Cast Git revisions. The distribution supplies the native build libraries and the optional Cast runtime. [Installation dependencies](installation.md#prerequisites)

| Component | Responsibility |
| --- | --- |
| `src/main.rs`, `src/instance.rs` | Select the panel or CLI entry point. The no-argument panel instance takes a nonblocking file lock in the user runtime directory before starting the call monitor and UI. |
| `src/app.rs` | Own popup state, settings drafts, explicit actions, async task results and diagnostics. |
| `src/remote_ui.rs` | Compose the remote controls with native widgets and geometry-only button styling. |
| `src/remote.rs`, `vendor/android-tv-remote/` | Manage connection and queue policy, pairing, pinned transport, Android TV wire framing and key delivery. |
| `src/config.rs`, `src/discovery.rs`, `src/neighbor.rs`, `src/wol.rs` | Store private settings, discover untrusted network candidates and validate local wake destinations. |
| `src/bluetooth.rs`, `src/nebula_ble.rs`, `src/flipper.rs` | Use existing BlueZ pairings, inspect Bluetooth capabilities and send the documented Flipper USB IR command when the power guard permits it. |
| `src/calls.rs` | Monitor the supported COSMIC Connect or KDE Connect event source when call interruption is enabled. |

The panel supervisor starts the applet using `data/com.gpkvt.CosmicNebulaApplet.desktop`. The app ID matches the desktop entry and icon. The instance holds its lock until exit. Standalone CLI diagnostics have their own entry path and do not claim the panel instance lock.

### Tasks, state and cancellation

A widget emits a typed `Message`. The application update handler validates the current view and user action, then delegates network, Bluetooth or USB work to bounded Tokio tasks. Task results return through messages. Keep blocking syscalls off the UI thread, including serial I/O and blocking service discovery. Associate view-specific results with the originating popup or generation so a late result cannot act on a superseded view, timer or queue.

The remote sends bounded FIFO key work through its interactive session. Closing the remote or entering settings cancels unsent keys. Delivery after a write began can be ambiguous, so preserve the diagnostic result without replaying the key. A sleep timer has its own generation and remains active while the popup is closed. A Cast session has its own lifetime and can also outlive the popup. [Remote session lifecycle](remote-behavior.md#remote-session-lifecycle) · [Cast session lifecycle](casting.md#session-lifecycle)

Settings drafts are kept separate from accepted configuration. Valid settings save atomically. Pairing identities belong to the desktop user, and the private key stays out of debug output, fixtures and commits. [Registration and storage](remote-behavior.md#registration-security)

## COSMIC UI and UX

System76's COSMIC design system provides theme colors, type, component states and spacing. Nebula uses libcosmic's native controls with a fixed-width remote card inside a scrollable panel popup. Keep custom styling limited to geometry in `src/remote_ui.rs`. [COSMIC UX](https://system76.com/cosmic/ux) · [libcosmic](https://github.com/pop-os/libcosmic) · [COSMIC applet template](https://github.com/pop-os/cosmic-applet-template)

### Popup geometry and navigation

- The panel icon toggles one Wayland popup, identified by its window ID. The applet requests **408 × 840 logical pixels** with matching content limits and Wayland positioner limits. The compositor determines the final placement. The requested size is shared by the remote, settings, registration, timer and Cast views.
- A **12 px** outer padding surrounds the popup. The **336 px** remote card and its controls are centered in the viewport. The settings inset reserves a **16 px** gutter on each side so the overlay scrollbar has its own space. Use the existing scroll containers to keep overflow reachable on small screens.
- Place Power directly above the directional pad with normal group spacing. Keep Back, Home and Input on three equal-width columns aligned with the volume, mute/settings and program groups and the three media controls.
- Input opens a floating popover over the remote. Keep its trigger aligned with Back and Home and its choices compact. The Cast view uses the same shell and shows receiver names and addresses on separate lines. [Cast controls](casting.md#using-cast)
- Keep settings tabs equal-width, the header and autosave footer outside the scroll area, and switches right-aligned in native settings rows. Preserve symmetric insets, aligned actions and consistent field widths.

### Interaction and feedback

- Use theme-derived colors, spacing and interaction states. Keep rounded surfaces, rocker segments and pill or circular keys implemented with native buttons and containers. Give each key its own hit target and give icon-only controls an accessible label or tooltip.
- Preserve the English and German primary labels. Check long translated labels, the narrow Input popover and the selected theme at common desktop scales.
- Keep routine network, key-delivery, Bluetooth, call and power reports in **Diag**. Use visible feedback for setup errors, the PIN prompt and active operations that require a decision. The Cast view shows its own session state and Stop action.
- Pairing, remote commands, Cast receiver selection and host power choices require explicit user actions. Passive discovery can populate choices without selecting a projector or sending a remote key.

## Protocol map

| Path | Transport and boundary |
| --- | --- |
| Projector discovery | mDNS `_androidtvremote2._tcp.local.`. The resulting private or link-local IPv4 addresses are candidates for user selection. |
| Android TV Remote v2 | TLS on TCP **6467** for PIN registration and **6466** for control. Control messages use length-prefixed Protocol Buffers. New registrations pin the exact projector certificate. Power and volume reports are distinct from key transmission. |
| Wake-on-WLAN | UDP magic packets on ports **9** and **7** via eligible local broadcasts. Automatic MAC learning requires a pinned remote connection and matching local link context. |
| Bluetooth | BlueZ `Device1` on the system bus. COSMIC Settings manages pairing. Nebula reads existing pairings and uses the explicitly saved device for eligible wake or diagnostics. BlueZ connection success leaves projector power unconfirmed. |
| Flipper Zero | Local USB serial CLI sends the captured Capsule 3 Laser NEC signal through a separate action. A fresh PIN-bound standby report permits IR; when power is unknown, the explicit wake paths can attempt IR after a missed ping under a standby assumption. The signal toggles power; this fallback can turn an awake device off. |
| Calls and host power | COSMIC Connect notifications or authenticated KDE Connect journal events drive opt-in call actions. An explicitly armed timer may request normal systemd-logind suspend or shutdown only after the original projector reports standby. |
| Google Cast | mDNS receiver discovery, Cast v2 control over TLS, portal/PipeWire capture, and HLS on local HTTP TCP **17890**. Cast receiver discovery and identity are independent of projector pairing. |

See the [power rules and IR codes](remote-behavior.md#power-and-wake), the [vendored protocol notes](../vendor/android-tv-remote/README.md), and the [Cast protocol and security details](casting.md#protocols-and-security).

## Build and verification

```sh
cargo build --locked
make check
```

`make check` runs the restart-helper tests and locked Rust checks and tests for the workspace and all targets. Unit tests use in-memory transports, loopback UDP, a private D-Bus instance or mocked commands. CI does not contact a projector, send IR or request real host power changes. Keep real-device verification explicit and record the hardware, firmware and observed state. For changes to the Cast pipeline, also run the generated-video HLS fixture from the matching Cast checkout. [Contribution workflow](../CONTRIBUTING.md) · [Cast verification](casting.md#verification)

## Protocol and upstream references

- [Android TV Remote v2 protocol reference](https://github.com/tronikos/androidtvremote2)
- [chromiacast](https://github.com/pronkproject/chromiacast) and [vendored protocol notes](../vendor/android-tv-remote/README.md)
- [BlueZ Device API](https://bluez.readthedocs.io/en/latest/device-api/)
- [Installation and update guide](installation.md) and [security model](privacy.md)
