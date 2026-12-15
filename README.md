# COSMIC Nebula Applet

A native COSMIC panel remote for the **Anker Nebula Capsule 3 Laser** and compatible Android TV / Google TV projectors.

Control your projector from the panel without cloud services, ADB or runtime root access. The applet follows the COSMIC theme and includes English and German primary labels.

> **Compatibility:** hardware support is still being verified. Wake methods depend on firmware and standby mode; successful command delivery does not prove that the projector woke.

## Features

- Local Android TV Remote v2 control with PIN registration and status reporting.
- State-aware power control, optional Wake-on-WLAN, Bluetooth-assisted wake and Flipper Zero infrared.
- Sleep timer with optional notebook suspend or shutdown after confirmed projector standby.
- Screen and window casting through the desktop portal and Google Cast.
- Optional call interruption via COSMIC Connect or standard KDE Connect (restoration differs by backend).

## Installation

Target: Pop!_OS 24.04 / COSMIC. Rust 1.93 or newer is required. Install the [distribution build dependencies](docs/installation.md#prerequisites), then run from the repository directory as your desktop user:

```sh
make install
```

Add **Nebula Remote** under **COSMIC Settings → Desktop → Panel → Applets**. Turn on the projector and register it using **Settings → Connect** and the on-screen PIN. See the [first-time setup guide](docs/setup.md) for the full procedure.

Flipper IR wake detects the running app, exits it through normal Back navigation, sends IR once after confirmed idle, and reopens the app. Unresolved app identities or failed exit checks are reported without forced closure.

Copy the current diagnostic report to the clipboard using **Settings → Diag → Copy diagnostics**. Review it for private device details before sharing.

## Documentation

| Guide | Contents |
| --- | --- |
| [Installation and updates](docs/installation.md) | Dependencies, build, install, restart, uninstall and packaging |
| [First-time setup](docs/setup.md) | Network pairing, Wi-Fi wake, Bluetooth and configuration |
| [Remote controls](docs/remote-controls.md) | Power, sleep timer, notebook actions and Flipper IR |
| [Screen and window casting](docs/casting.md) | Receiver selection, runtime requirements and troubleshooting |
| [Call interruption](docs/calls.md) | COSMIC Connect, KDE Connect, diagnostics and restoration limitations |
| [Troubleshooting](docs/troubleshooting.md) | Common problems, diagnostic workflow and CLI |
| [Security and privacy](docs/privacy.md) | Local trust model, configuration and identity management |
| [Remote protocol and behavior](docs/remote-behavior.md) | Power verification, wake methods, key delivery and hardware tests |
| [Development and architecture](docs/development.md) | Rust workspace, native COSMIC UI and test workflow |

See the [documentation index](docs/README.md) for recommended reading paths.

## Development and contributing

Run `make check` for locked Rust checks and tests plus restart-helper tests. CI does not contact a projector. See [CONTRIBUTING.md](CONTRIBUTING.md), [CHANGELOG.md](CHANGELOG.md), [SECURITY.md](SECURITY.md), [AUTHORS.md](AUTHORS.md) and [AI_USAGE.md](AI_USAGE.md).

Licensed under the [MIT License](LICENSE).
