# Documentation

[Project README](../README.md)

## Start here

1. [Installation and updates](installation.md) — prerequisites, installation, upgrades and removal.
2. [First-time setup](setup.md) — register the projector, verify Status and configure optional wake methods.
3. [Remote controls](remote-controls.md) — everyday controls, sleep timer and Flipper Zero.
4. [Troubleshooting](troubleshooting.md) — diagnose a failed connection, wake, call or Cast session.

## Optional integrations

- [Screen and window casting](casting.md): portal permissions, receiver discovery, stream lifecycle and runtime packages.
- [Call interruption](calls.md): choose the appropriate backend and understand what can be restored.
- [Flipper Zero infrared](remote-controls.md#flipper-zero-infrared): USB IR setup, app restoration and toggle risk.
- [Wake-on-WLAN and Bluetooth](setup.md#configure-wake-on-wlan-optional): optional wake setup; neither is needed for normal remote control.

## Reference and contribution

- [Security and privacy](privacy.md): configuration storage, certificate pins and local trust boundaries.
- [Remote behavior and technical reference](remote-behavior.md): transport, timing, power guards, MAC cache, call authentication and controlled tests.
- [Architecture and development](development.md): Rust workspace, COSMIC UI conventions and automated verification.
- [Contributing](../CONTRIBUTING.md), [security reporting](../SECURITY.md), [AI usage](../AI_USAGE.md), [changelog](../CHANGELOG.md) and [license](../LICENSE).

The user guides describe the controls and configuration. The technical references describe the underlying implementation and its limits; a transmitted command is not hardware verification.
