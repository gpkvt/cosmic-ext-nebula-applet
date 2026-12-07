# Security policy

## Reporting a vulnerability

Do not disclose exploitable security issues or sensitive data in a public issue, pull request or discussion.

If private vulnerability reporting is enabled, use the repository's [Security advisories page](https://github.com/gpkvt/cosmic-ext-nebula-applet/security/advisories) and select **Report a vulnerability**. If it is unavailable, contact the maintainer privately through an existing trusted contact channel; do not post vulnerability details publicly.

Include the affected version or commit, a description of the issue, reproducible steps using non-sensitive test data, potential impact and any suggested mitigation. Never include real pairing PINs, private keys, credentials, phone numbers or unredacted identity files.

## Supported code

Report vulnerabilities against the current default branch. The applet communicates locally; see the [README security notes](README.md#security-and-privacy) for the trust model and registration limitations.

Keep testing within systems you own or are authorized to test. No real-device or destructive security testing in CI.

## Security model and limitations

- Use the applet on a trusted local network. Do not expose Android TV Remote v2 ports 6466 or 6467 to untrusted networks.
- PIN-based registration pins the projector certificate for subsequent connections. Older registrations may be unpinned; re-register to enable pinning. Pairing itself uses a self-signed certificate and the displayed PIN.
- The private registration key is stored locally, unencrypted, with restrictive permissions (0700 for the configuration directory and 0600 for files). Protect the desktop account and its backups.
- Bluetooth uses explicitly selected existing COSMIC pairings. Automatic MAC learning requires a pinned authenticated network connection.
- Optional call interruption uses local D-Bus notifications or authenticated standard KDE Connect journal events. Caller details are not retained by the applet. Never weaken D-Bus policy to enable monitoring.
- A successful packet or key transmission is not proof of device state. Power and mute actions must preserve the safeguards described in [AGENTS.md](AGENTS.md) and [remote behavior](docs/remote-behavior.md).

The applet is not a security boundary against a compromised desktop account or a hostile local environment. Review [AI usage](AI_USAGE.md) and development guidelines when assessing contributions.
