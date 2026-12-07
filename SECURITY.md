# Security policy

## Reporting a vulnerability

Do not disclose exploitable security issues or sensitive data in a public issue, pull request or discussion.

If private vulnerability reporting is enabled, use the repository's [Security advisories page](https://github.com/gpkvt/cosmic-ext-nebula-applet/security/advisories) and select **Report a vulnerability**. If it is unavailable, contact the maintainer privately through an existing trusted contact channel; do not post vulnerability details publicly.

Include the affected version or commit, a description of the issue, reproducible steps using non-sensitive test data, potential impact and any suggested mitigation. Never include real pairing PINs, private keys, credentials, phone numbers or unredacted identity files.

## Supported code

Report vulnerabilities against the current default branch. The applet communicates locally; see the [README security notes](README.md#security-and-privacy) for the trust model and registration limitations.

Keep testing within systems you own or are authorized to test. No real-device or destructive security testing in CI.
