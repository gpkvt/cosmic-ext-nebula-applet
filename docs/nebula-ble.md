# Nebula BLE protocol research

## Evidence and limits

A [public Nebula Connect iOS diagnostic log dated 2023-10-01](https://www.scribd.com/document/820995909/LOG-2023-10-01-19-42-25) reports a D2426 device, BLE characteristic UUID 2AFC with read/write/write-without-response/notify properties, and logical power key 26 with down/up event types 1/2 and deviceType 0. Power presses are followed by volume changes consistent with toggling standby. The log also shows iBluz SDK initialization and command identifiers, so the JSON log entries do **not** establish the ATT payload, framing, checksums, authentication, notification setup, or initialization sequence. No other user's personal identifiers or network information are retained.

The [Bluetooth SIG UUID assignment database](https://github.com/NordicSemiconductor/bluetooth-numbers-database/blob/master/v1/characteristic_uuids.json) identifies 2AFC as Luminous Efficacy. Its appearance alone is not evidence that a device speaks the Nebula remote protocol. The applet checks write/notify flags and GATT service ownership against the explicitly saved device, reports ambiguity, and never writes to the candidate during normal applet operations or probing.

## Test the transport

Pair the intended projector in COSMIC Bluetooth settings, then refresh and explicitly select the existing paired device in the applet. With the phone app disconnected, put the projector into standby and run **Advanced → Connect & inspect Nebula BLE**, or:

```sh
cosmic-ext-nebula-applet --probe-ble
```

This uses only BlueZ D-Bus, the existing Bluetooth adapter and the saved paired address. It may activate existing audio profiles and leaves the connection open for inspection. It does not pair, trust, read characteristic values, subscribe to notifications or send GATT payloads. Observe whether connection alone wakes the projector; record the service UUID, characteristic flags and connection/resolve result. Repeat while awake if standby fails. No root or additional runtime packages are needed.

## Experimental Wake action

When network power is unavailable and a saved paired Bluetooth address is configured, the Power button may explicitly establish the Bluetooth connection. The CLI `cosmic-ext-nebula-applet --wake-bluetooth` explicitly establishes the Bluetooth connection. If the registered Android TV network remote is available afterwards, the applet checks its reported power state and sends one BACK key (Android keycode 4) only when standby is reported; network wake remains subject to power-state verification. The connection stays active and may enable audio profiles. The Bluetooth attempt does not require a Wi-Fi MAC or send an unknown vendor payload or power toggle. In the applet, if the pinned network remote remains unavailable after that attempt, the existing validated WoWLAN fallback may be used. The explicit --wake-bluetooth CLI remains a Bluetooth-only transport test followed by pinned network verification. A connection alone is not wake confirmation. The existing `--wake-saved` command still tests WoWLAN directly.

## Next implementation stage

Obtain a device-specific trace of the official app connecting and a single power button press/release. Confirm service UUID, ATT handles and write type, setup/notification exchange, complete wire bytes and any framing/fragmentation. Use only a redacted capture of the user's own projector; do not commit pairing secrets, addresses, or raw diagnostic logs. The logical event model is implemented independently of the unverified wire codec. Once wire evidence exists, add bounded, explicit power-control writes with a clearly labeled toggle if no reliable power state is available. Never retry a toggle with uncertain outcome or automatically use it as a wake fallback. Keep network navigation and the explicit WoWLAN diagnostic available until native Bluetooth wake is verified.

## CLI wake method research

Run `cosmic-ext-nebula-applet --find-wake` with the projector in standby and the smartphone app closed. Uses the same existing applet configuration, saved Bluetooth address and projector IP. No new pairing, trust changes, unrelated device selection, config writes or interactive prompts. The tool tries direct access under BlueZ adapter paths and validates the real Device1.Address and Paired properties. If the saved record is not exposed, it uses one bounded, address-filtered adapter refresh; it does not pair newly discovered devices. The session is reused for Bluetooth connection and GATT hypotheses. If a valid existing bond cannot be accessed, the remaining BLE tests stop rather than repeatedly failing before transmission.

With a pinned Android TV network identity, verify power via the authenticated handshake. Without registration, observe the saved IP's Remote v2 TCP service: require an initially unreachable baseline and two consecutive reachable probes before reporting a network-online candidate. This is not authenticated device identity or physical power confirmation; never use it to learn a MAC or claim wake success. If no IP is configured, or the service is already reachable without a pinned identity, no automatic transition can be measured. Each attempt has a bounded observation window. The tool stops on a confirmed power-on or network-online candidate, and reports late observations as attribution uncertain. Reproduce candidates in isolation before integrating them.

Try explicit network WAKEUP (only with a pinned identity), WoWLAN (when a usable target is configured), Bluetooth connection and raw JSON WAKEUP variants (request/command with or without notifications). Android documents [KEYCODE_WAKEUP=224](https://developer.android.com/reference/android/view/KeyEvent#KEYCODE_WAKEUP); raw JSON wire encoding and Nebula interpretation are hypotheses. No arbitrary vendor command IDs. POWER key 26 is a toggle and remains a separate single explicitly authorized experiment via `--test-ble-power request --confirmed-standby` (or command, notify-request, notify-command). Never retry the toggle. No hardware commands in CI.
