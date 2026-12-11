# Contributing

Contributions to COSMIC Nebula Applet are welcome. Bug reports, documentation fixes, verified hardware compatibility reports and focused improvements are useful.

## Before opening an issue

- Read the [README](README.md), [documentation index](docs/README.md) and [technical documentation](docs/remote-behavior.md).
- Search [existing issues](https://github.com/gpkvt/cosmic-ext-nebula-applet/issues) and [pull requests](https://github.com/gpkvt/cosmic-ext-nebula-applet/pulls).
- Use the appropriate [issue form](https://github.com/gpkvt/cosmic-ext-nebula-applet/issues/new/choose).
- Include your applet version or commit, operating system, COSMIC version, projector model/firmware and clear reproduction steps. Use Settings → Diag for relevant diagnostics.
- Redact private IP/MAC addresses, device names, phone numbers, caller information, pairing PINs, certificates, private keys and credentials. Do not upload identity files or entire configuration directories.

Report security vulnerabilities using [SECURITY.md](SECURITY.md), not a public issue. See [AI_USAGE.md](AI_USAGE.md) for AI-assisted contribution requirements and [AUTHORS.md](AUTHORS.md) for attribution.

## Development

See the [architecture and COSMIC UI guidelines](docs/development.md) and the [Cast integration reference](docs/casting.md).

Use Rust 1.93 or newer and the distribution build dependencies described in the [installation instructions](docs/installation.md#prerequisites). The private D-Bus tests also require the distribution's `dbus-daemon`. Use a compatible build environment if your distribution toolchain is too old.

Fork the repository, clone your fork and create a focused branch from the current `main`.

```sh
git switch -c fix/short-description
make build
make check
```

`make check` runs the Python restart-helper tests and locked Rust workspace tests and checks. It does not install or restart the applet or communicate with a real projector. Do not run `make install` on someone else's system or from CI. Use explicit, authorized hardware testing separately when needed.

## Design principles

- **KISS:** prefer straightforward code, reuse existing helpers, and remove redundant logic. Avoid new dependencies unless they provide a clear, necessary benefit. Preserve the committed Cargo.lock and explain any dependency changes.
- Keep the native Rust/libcosmic UI, local-only operation and existing configuration compatible. No new cloud services, ADB, runtime root requirements or unofficial system binaries.
- Keep diagnostics in Diag and preserve essential setup feedback.
- Respect COSMIC-owned Bluetooth pairing, the saved device selection and certificate-pinned power verification. Never guess vendor commands or infer power from reachability or packet delivery.
- Keep hardware operations bounded and off the UI thread. Never retry ambiguous commands or run real-device commands in CI.
- Preserve the distinction between COSMIC Connect and standard KDE Connect; ignore missed calls and never infer call duration from notification expiry.

Read [AGENTS.md](AGENTS.md) for detailed repository-specific invariants and [remote behavior](docs/remote-behavior.md) before changing protocol, power, Bluetooth or call integration code.

## Pull requests

1. Keep each PR focused and explain the problem and the proposed solution.
2. Add regression tests for behavior changes. For hardware-dependent features, use isolated protocol fixtures, loopback or private D-Bus tests where possible.
3. Run `make check` and report actual results, including any checks you could not run. Do not claim hardware validation without observing the hardware.
4. Update the [README](README.md), relevant documentation and [CHANGELOG](CHANGELOG.md) for material changes.
5. Open a PR targeting this repository's `main`, complete the PR template and link related issues. Wait for review and successful CI before merging.

The project is licensed under the [MIT License](LICENSE); contributions are expected to be compatible with it. Preserve applicable third-party license notices and document any changes to vendored code.
