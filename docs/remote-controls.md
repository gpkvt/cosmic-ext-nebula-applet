# Remote controls and power

[Documentation index](README.md) · [Project README](../README.md)

Open the Nebula panel popup after [network registration](setup.md#register-the-network-remote). The remote controls use standard Android TV keys unless noted.

## Controls

| Control | Function |
| --- | --- |
| Power | Wake or standby, depending on reported state |
| Directional wheel | Up, down, left, right and OK |
| Back / Home | Android navigation |
| Input | Choose **HDMI** to open the projector’s input menu, or **Cast** to share a screen or window |
| VOL +/− | Volume up/down |
| Mute / TV settings icons | Toggle sound or open Android TV settings |
| PROG +/− | Channel up/down |
| Media | Previous, play/pause and next |
| Settings / Status | Configuration and projector status |
| Timer | Set, replace or cancel the sleep timer |

The Remote v2 connection reports power and volume but does not expose the active input to this applet. Input and program keys use standard Android keycodes; the projector or foreground app may ignore them. Vendor-specific autofocus, keystone, brightness, direct HDMI selection, application shortcuts and text entry are not implemented.

## Sleep timer

Open **Timer** below the remote and select 15, 30, 45, 60, 90 or 120 minutes. An active timer is marked by **Timer •**, and its live countdown replaces the registration caption directly below NEBULA. Reopen the menu to cancel it or choose another duration. Selecting a duration checks that the PIN-registered projector reports power on. The timer starts or replaces a previous timer after that check succeeds.

Before selecting a duration, choose the notebook action: **Keep on** (default), **Suspend** or **Shut down**. The duration button arms both actions together; changing the selection alone does not alter an already armed timer. Save your work before arming notebook shutdown. The notebook action is requested through systemd-logind only after the original projector explicitly reports standby (including if it is already asleep). If standby is unconfirmed or the projector cannot be reached, no notebook power request is made. Local authorization and inhibitors may prevent the notebook action; no sudo, forced shutdown or retries are used. This does not change independent system idle/lid policies.

The timer runs with the popup closed but requires the applet to remain running and the computer to be awake. It is not persisted across applet restarts. Manual Power, changing the saved network address, re-registering or forgetting the identity cancels the timer. If another remote operation is active at expiry, standby waits until that operation finishes. Standby uses only the original PIN-bound network target; it never wakes a projector that is already in standby or whose power state is unknown. The result appears in **Settings → Diag**.

## Power behavior

| Reported state | Action |
| --- | --- |
| On | Send POWER and verify standby |
| Standby | Prefer a selected Flipper IR device when available; otherwise send one BACK key through the interactive remote session |
| Unknown or network unavailable | With a selected Flipper, a missed ping can authorize one IR attempt under an assumed standby state; otherwise use the eligible non-toggle wake paths |

Standby uses at most two POWER presses, and the second requires a successful first transmission and a fresh authenticated still-on report. An unknown outcome never authorizes another toggle. State-dependent power and call keys also recheck the most recently reported state at the transport write boundary; an incompatible state suppresses the key without replay. Power uses the interactive readiness delay for fresh connections and retries connection establishment once before sending any command if necessary. Once an on report selects standby, the same click cannot switch to wake, even if the fresh check fails or reports standby.

The applet's Back button has been observed waking the projector. Power now reuses its transmission path when standby is reported; wake is confirmed only by a power report. Bluetooth-assisted wake remains experimental.

The remote contains no diagnostic text area. **Settings → Diag** shows the last power/wake result, key-delivery failures, call-monitor status and diagnostic actions. Status opens this tab directly.

## Flipper Zero infrared

Open **Settings → Adv. → Flipper Zero**. Nebula detects a single connected
Flipper Zero automatically. If multiple are connected, enter the desired path
under `/dev/serial/by-id/`. Aim the Flipper at the Capsule 3 Laser. The remote
**Power** button prefers Flipper infrared once the paired projector reports
standby. **Wake via Flipper** in Advanced settings requests the same IR path
directly. When no current power report is available, either button first pings the
saved address and can attempt IR once if it gets no reply.
**Warning:** a missed ping does not prove standby. The captured IR Power command is a toggle and can turn an awake projector off. Diag labels this as assumed standby and still checks for a power-on report. If
the Flipper returns unfamiliar output, Diag includes a short console excerpt.
The desktop user needs access to the Flipper serial device. Close any other
application using the Flipper serial console first.

Nebula automatically detects the running Flipper app, resolves its restart
target, and exits it through normal Back-button navigation (not `loader close`).
It waits for two idle loader reports, sends IR once, reopens the original app
and verifies its name. Built-in apps use their listed names; SD-card apps use
a unique installed FAP matching the running thread's AppID. No configuration
is required for uniquely identified apps. Unknown or ambiguous targets, apps
that do not exit with Back, and transport failures are reported in Diag.
Nebula never forces an exit or confirms a dialog. Do not interact with the
Flipper during the sequence. Reopening starts the app afresh; its original
screen, unsaved data and launch arguments are not restored. See [configuration
options](setup.md#settings-overview) for an optional exact path override.

To use the remote directly on a Flipper, upload the `.ir` file to
**qFlipper → File Manager → SD Card → infrared**. On the Flipper, open
**Infrared → Saved Remotes → Nebular**. The saved **Power** button toggles the
projector. [Download the saved Capsule 3 Laser remote](../data/infrared/Nebular.ir).

[Read the complete power and wake behavior](remote-behavior.md#power-and-wake).

## Everyday use checklist

- Open **Status** to refresh the authenticated power and volume report. The Diag tab separates reported state from key-delivery outcomes.
- If a key does not respond immediately, allow the session to connect; queued keys are bounded and ambiguous writes are not replayed. See [session lifecycle](remote-behavior.md#remote-session-lifecycle).
- To test wake, use standby rather than full shutdown, and compare the actual projected image with the reported state. Keep the physical remote available.
- Before using notebook Suspend or Shut down, save your work and keep the applet running. A timer that fails to arm or cannot confirm projector standby will not request notebook power changes.
- To share the notebook display, use [Input → Cast](casting.md#using-cast). HDMI and Android navigation behavior depend on the projector and foreground app.

For failures, see [troubleshooting](troubleshooting.md).
