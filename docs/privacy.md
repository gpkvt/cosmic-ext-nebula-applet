# Security and privacy

[Documentation index](README.md) · [Project README](../README.md)

This is the user-facing trust and data-handling reference. Report vulnerabilities according to the [security policy](../SECURITY.md).

## Local trust model

- Device traffic remains local. Discovery uses mDNS, and optional Bluetooth access uses the system BlueZ D-Bus service.
- New registrations pin the exact projector certificate. Use a trusted LAN; do not expose ports 6466/6467 to untrusted networks.
- The private key is unencrypted on disk. Configuration directory permissions are 0700 and file permissions are 0600.
- RSA client identities use AWS-LC rather than the RustCrypto `rsa` dependency. Existing PKCS#8 identities and certificate pins retain their original format.
- No analytics or cloud calls. The optional call monitor listens locally only when enabled.
- Do not share identity files or unredacted IP/MAC addresses, device names, pairing PINs or credentials in public issues.

## Configuration and identity storage

Configuration is stored in:

```sh
${XDG_CONFIG_HOME:-$HOME/.config}/cosmic-ext-nebula-applet/
```

**Adv. → Forget local key** removes the local registration and learned MAC cache, but does not revoke authorization on the projector. Remove the corresponding remote on the projector separately.

The ordinary settings are stored in `config.json` within this directory. `XDG_CONFIG_HOME` must be absolute to be used; otherwise the applet falls back to `$HOME/.config`. The applet creates private directories and files with 0700 and 0600 permissions respectively and rejects group/world-accessible or non-regular configuration files. Protect backups of this directory as carefully as the original identity. Configuration edits are validated before an atomic replacement; unreadable or malformed settings are not silently replaced.

## Optional integrations

| Integration | Trust boundary |
| --- | --- |
| Remote v2 | Local PIN registration and exact certificate pinning for new identities; legacy identities need re-registration for pinning |
| Bluetooth | Existing system BlueZ pairings selected explicitly; no applet pairing or trust changes |
| Wake-on-WLAN | Local UDP broadcast; no authentication or acknowledgement from the magic packet |
| Flipper Zero | Local USB serial console; the recorded Power IR signal toggles state and a missed ping is not proof of standby |
| Calls | Local authenticated notifications or journal events; no retained caller details, no cloud services |
| Cast | Desktop portal grants capture; receiver discovery is not authenticated, TLS control lacks certificate pinning, and HLS uses plain local HTTP on TCP 17890 |
| Notebook power | Explicit timer opt-in; normal logind request only after confirmed pinned projector standby |

Use a trusted LAN, limit inbound Cast access to the intended local network, and do not share live media URLs. The portal grants a specific screen or window; closing the Nebula popup does not stop capture. Use Stop casting when done. See [Cast protocols and security](casting.md#protocols-and-security), [registration security](remote-behavior.md#registration-security) and [call interruption](calls.md).
