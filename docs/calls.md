# Call interruption

[Documentation index](README.md) · [Project README](../README.md)

Choose the backend you actually use. Both are opt-in and act only on a paired projector reporting power on.

## Set up call interruption

The optional integration supports [COSMIC Connect](https://github.com/cosmic-ext-orbit/kdeconnect) and standard [KDE Connect](https://github.com/KDE/kdeconnect-kde). The running service is detected automatically; COSMIC Connect takes precedence.

1. Register the network remote.
2. Open **Settings → Calls** and enable **Call interruption**.
3. Under **Incoming calls**, select **Pause playback**, **Mute sound**, or both.
4. Optionally enable **Outgoing calls → Use incoming call options** (off by default). Both call directions use the same pause/mute choices.
5. Use **Test pause and mute** to test the saved actions without a phone call.

## COSMIC Connect (Heppen)

Uses the existing authenticated desktop notifications. No logging, service changes or extra packages are required. Missed-call notifications are ignored. Each verified ringing notification can trigger an interruption, including another call from the same number immediately afterward. With Outgoing calls enabled, call-in-progress notifications also trigger the same options; these do not distinguish answered incoming calls from outgoing calls. Commands are serialized and mute is guarded by the reported sound state.

COSMIC Connect does not expose a call-end event. Resume playback and unmute manually.

## Standard KDE Connect (optional journal integration)

Standard KDE Connect does not send Heppen's notification format. Nebula reads its Linux telephony and pausemusic debug messages from the user journal, authenticated against the running `org.kde.kdeconnect` service PID. Enable the **Pause media during calls** plugin, select **Pause as soon as phone rings**, enable **Mute system sound**, and enable **Resume automatically when call ends**. The mute setting is necessary for the pausemusic start/end log messages and also changes local desktop sound.

Enable the following Qt logging categories in the environment of the existing KDE Connect daemon and ensure its output goes to the user journal:

```sh
QT_LOGGING_RULES="kdeconnect.plugin.telephony.debug=true;kdeconnect.plugin.pausemusic.debug=true"
```

For a systemd user service, set the value in its actual unit's `[Service]` drop-in using `Environment="QT_LOGGING_RULES=kdeconnect.plugin.telephony.debug=true;kdeconnect.plugin.pausemusic.debug=true"`, then restart that unit. Use `busctl --user status org.kde.kdeconnect` to identify the running process and its unit. Preserve other logging rules. If the daemon is not managed by a user unit or its logs are not in the journal, configure its existing launch environment instead. Nebula does not change it automatically.

A verified start that performs no tracked action does not suppress later starts. If monitoring stops before a verified end, no automatic restoration is attempted. The telephony log identifies ringing separately from missed calls; the pausemusic logs identify its mute and unmute transitions, not call direction. Outgoing calls require the outgoing option. On the explicit unmute log, Nebula restores only confirmed mute changes and sends explicit PLAY after a successfully transmitted PAUSE on the same awake pinned projector. Actual playback state is unavailable, so resume is best effort and can start previously paused media. If the required logs are absent or a call-end transition is missed, restoration is not guaranteed. The plugin's cancellation events may also occur when ringing changes to talking; overlapping calls cannot be independently tracked.

After an incoming test call, open **Settings → Diag → Call detection** and select **Refresh call diagnostics**.

| Diagnostic | Meaning |
| --- | --- |
| COSMIC Connect notifications | The local notification monitor is receiving messages |
| Incoming-call matches | A notification matched the ringing-call format |
| Call-in-progress matches | A notification matched the active-call format |
| Verified call ends | An authenticated standard KDE Connect unmute log was received |
| Last restoration | Result of the post-call unmute/resume attempt |
| Verified counts | Sender credentials matched the KDE Connect service |
| Rejected / duplicates | A matching event was rejected or suppressed |
| Last automatic interruption | Connection, pause and mute results, independent of detection |

Counts and last-detection ages are kept in memory until the applet restarts. A monitor restart or unrelated operation does not clear them. If a call is matched but rejected, no projector commands are sent. The manual test in Calls checks the projector separately.

## Important limitations

- Commands are sent only when the projector reports power on.
- Mute requires a known unmuted state. The applet waits up to three seconds for a late volume report.
- No automatic wake is sent. Standard KDE Connect restoration requires the explicit authenticated log and original pinned projector identity; COSMIC Connect restoration is manual.
- Native apps, Cast and HDMI may respond differently to media commands.
- Session-bus monitoring and sender verification must succeed. Do not weaken D-Bus security policy.

No caller names, phone numbers, images or notification bodies are retained or logged. The call integration is not yet hardware-verified.

## Backend comparison

| Behavior | COSMIC Connect | Standard KDE Connect |
| --- | --- | --- |
| Event source | Authenticated local notifications | Authenticated user-journal debug messages |
| Additional setup | None beyond call notifications | Pause media during calls plugin and logging rules |
| Missed calls | Ignored | Ignored |
| Repeated calls | Each verified enabled notification is accepted | Tracked interruption suppresses duplicate starts until an explicit end |
| Restore after end | Manual only | Best effort on explicit verified unmute log |
| Outgoing option | Talking notification; direction not distinguished | Supported active-call events; direction not distinguished by pausemusic |

If both services are present, COSMIC Connect takes precedence. Do not enable extra journal logging expecting COSMIC Connect to restore automatically.

## Diagnose an interruption

1. With the projector awake and registered, use **Test pause and mute**. This isolates remote delivery from call detection.
2. Make an incoming test call and check **Diag → Call detection**. Compare verified event counts and the last interruption rather than assuming a match means delivery.
3. For standard KDE Connect only, check whether a verified end and restoration result appeared when the call ended. If not, check the actual daemon unit, plugin options and logging environment; do not infer an end or weaken D-Bus security.
4. If testing an already paused or muted projector, remember that the protocol cannot report previous playback state; restoration is not a reliable playback-state reconstruction.

See the [call adapter internals](remote-behavior.md#call-interruption) and [privacy notes](privacy.md).
