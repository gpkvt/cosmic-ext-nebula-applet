# First-time setup

[Documentation index](README.md) · [Project README](../README.md)

Register the projector over the local network first. Optional wake and call integrations can be configured independently afterward.

## Register the network remote

1. Turn on the projector and open the applet's **Settings → Connect**.
2. Enter its local IPv4 address or select **Find projector on Wi-Fi**. Choose the correct device yourself; discovery is not proof of identity.
3. Select **Register remote** and enter the six hexadecimal digits shown on the projector.
4. Return to the remote and select **Status** while the projector is awake. This also refreshes its automatically learned Wi-Fi MAC when possible.

Bluetooth is not required for network registration. Renew older registrations via **Adv. → Re-register remote** to enable certificate pinning.

## Configure Wake-on-WLAN (optional)

Open **Settings → Adv.**:

| Setting | Recommended value |
| --- | --- |
| Wi-Fi MAC override | Leave empty for automatic learning |
| Broadcast destination | Keep `255.255.255.255` for automatic local broadcast selection |

If automatic learning fails, enter the current **Wi-Fi MAC**, not the Bluetooth MAC. A manual override takes precedence over the learned address.

For a custom broadcast destination, enter the actual subnet broadcast address; it does not necessarily end in .255.

## Configure Bluetooth (optional)

1. Under **Settings → Connect**, select **Open Bluetooth settings** and pair the projector through COSMIC.
2. Return to the applet and select **Refresh paired devices**.
3. Select the correct projector, then choose **Use selected paired device**.

COSMIC owns all Bluetooth pairing and device management. The applet never automatically chooses or pairs a new device.

## Saving settings

Ordinary valid settings are saved automatically. Invalid or incomplete edits leave the last saved configuration active and display a warning.

Network registration and Bluetooth device selection require explicit confirmation. Refreshing the paired-device list does not change the saved target. Unreadable or malformed configuration files are never silently overwritten.

## Network and identity checklist

- Use a private or link-local IPv4 address. mDNS discovery proposes candidates but does not authenticate the projector.
- Allow local connectivity to the projector on TCP 6467 (pairing) and 6466 (control). Do not expose these ports outside a trusted LAN.
- Confirm the PIN on the projector itself and check Status after registration. An open port is not a successful registration or a power report.
- If the projector changes IP address, save its new address and register that endpoint if needed. Do not ignore a changed certificate; confirm that the selected device is the intended projector before re-registering.
- The Bluetooth MAC and Wi-Fi MAC are different. The automatic Wi-Fi cache is bound to the pinned certificate and local link; see [MAC learning](remote-behavior.md#randomized-wi-fi-macs).

## Settings overview

The settings UI is the supported way to change configuration. These are the defaults from `src/config.rs`; a blank value means no explicit override or target is saved.

| JSON field | Default | Purpose |
| --- | --- | --- |
| `ip` | empty | Saved local projector IPv4 address |
| `wifi_mac` | empty | Manual Wi-Fi MAC override |
| `broadcast` | `255.255.255.255` | Automatic local broadcast selection |
| `bluetooth_mac` | empty | Explicitly saved paired Bluetooth address |
| `flipper_port` | empty | Automatic single-Flipper selection |
| `flipper_restore_app`, `flipper_app_name`, `flipper_app_path` | `false`, empty, empty | Optional exact name and absolute FAP path override for auto-detection; set the flag and both fields only for apps that cannot be uniquely located |
| `call_enabled` | `false` | Enable call interruption |
| `call_pause` | `true` | Pause media when interruption is enabled |
| `call_mute` | `true` | Mute sound when interruption is enabled |
| `call_outgoing` | `false` | Also handle supported call-in-progress events |

Legacy `flipper_restore_unitemp` and `call_mute_active` configuration names remain readable. See [storage and privacy](privacy.md#configuration-and-identity-storage) before inspecting or backing up configuration. Use the **Adv. → Forget local key** action when intentionally removing the local network identity; remove projector-side authorization separately.

Continue with [remote controls](remote-controls.md), [casting](casting.md) or [call interruption](calls.md).
