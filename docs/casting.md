# Screen and window casting

[Documentation index](README.md) · [Project README](../README.md)

Nebula sends a desktop screen or application window to a Google Cast receiver on the local network. **Input → Cast** opens the receiver picker. The desktop portal then asks which screen or window to share.

## Using Cast

1. Open **Input → Cast** and select a receiver by name and address. Use **Find receivers** to refresh the list manually.
2. Select one screen or window in the COSMIC desktop picker. A monitor shares its visible desktop. A window shares only the source granted by the portal.
3. Reopen **Input → Cast** and choose **Stop casting** to end the session. Closing the Nebula popup leaves the stream running. After it stops, select a receiver again. If its cached discovery record expired, Nebula refreshes discovery and proceeds only when the same receiver ID and address are found.

Nebula embeds the Cast library; installing or launching the standalone COSMIC Cast applet is not required. Receiver discovery is separate from network remote registration. Install the distribution's GStreamer tools, PipeWire source, H.264 and AAC encoders and HLS plugins. The desktop needs a working ScreenCast portal and PipeWire session. The receiver needs a network route back to TCP **17890** on the sender. [Cast runtime packages](https://github.com/gpkvt/cosmic-ext-cast-applet/tree/eaaea13aba02d598b3c86eb086291cd0f6bdf2ac#installation) · [ScreenCast portal API](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.ScreenCast.html)

## Plugin infrastructure

Nebula links the pinned `cosmic-ext-cast-applet` Rust library at build time. The integration uses the crate's public `CastSession`, `ReceiverInfo` and `Status` types. The app keeps one session controller and calls its Rust methods through asynchronous tasks. There is no runtime plugin discovery, dynamic library installation or requirement to start the standalone Cast applet. GStreamer runs as a child encoder when capture is active. The standalone applet and its local D-Bus service remain separate clients of the same backend design. [Pinned Cast library source](https://github.com/gpkvt/cosmic-ext-cast-applet/tree/eaaea13aba02d598b3c86eb086291cd0f6bdf2ac)

| Rust API | Role in Nebula |
| --- | --- |
| `discover()` | Browse for receivers and return IDs, names and endpoints for display. Discovered receiver records expire after two minutes. |
| `start(receiver_id)` | Reserve the session and begin asynchronous portal selection and capture after the user picks a receiver. |
| `status()` | Read a snapshot of the session ID, receiver, state and message. The visible Cast view refreshes once per second. |
| `stop(session_id)` | Cancel the identified session. A stale ID cannot stop a later cast. |

The standalone service exposes **Discover**, **Start**, **Status** and **Stop** on the session D-Bus interface and service name `com.gpkvt.CosmicCastApplet.Plugin1` at object path `/com/gpkvt/CosmicCastApplet/Plugin1`. Its CLI wraps those methods and prints JSON. A standalone client uses that service's session. Nebula owns its embedded session locally. A per-user capture lock prevents both from capturing at once. [Standalone API and CLI reference](https://github.com/gpkvt/cosmic-ext-cast-applet/tree/eaaea13aba02d598b3c86eb086291cd0f6bdf2ac#plugin-api)

To update the integration, change the Cast crate in its repository, verify the library and retain compatibility with the standalone API. Publish the exact revision and update Nebula's manifest and lockfile together. Test Nebula's receiver selection, status, stop and repeat-cast paths against that revision.

## Session lifecycle

1. The backend browses `_googlecast._tcp.local.` for local IPv4 receivers. It uses the service's advertised address and port and excludes receivers that explicitly advertise no video capability.
2. The desktop portal creates a ScreenCast session and offers monitor or window sources supported by the desktop backend. The user selects a single source. The applet requests no persistent capture grant.
3. The portal returns a PipeWire node ID and a file descriptor. GStreamer inherits that descriptor. The parent keeps its copy close-on-exec for unrelated child processes.
4. The sender connects to the selected Cast receiver and starts a local HTTP server on the interface used to reach it. GStreamer prepares the first four HLS segments, then the sender launches the Google Cast Default Media Receiver and tells it to load the playlist.
5. The receiver requests the playlist and video segments. The UI distinguishes source selection, preparation, receiver launch, and a video request. A video request establishes that the receiver requested data. Visible playback requires separate confirmation.
6. Stop, portal closure, or a terminal failure cancels capture, closes the portal session, cleans up the encoder and HTTP server, and attempts to stop the session's receiver media. The capture lock prevents a second start until the first session finishes cleaning up. [ScreenCast portal API](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.ScreenCast.html) · [Default Media Receiver](https://developers.google.com/cast/docs/web_receiver)

## Protocols and security

- **Cast control** uses TLS and length-delimited Cast v2 Protocol Buffer envelopes with JSON messages in the receiver, media and heartbeat namespaces. The TLS handshake verifies possession of the presented key. There is no receiver certificate pin or discovery authentication. Use a trusted LAN.
- **Media delivery** uses plain HTTP HLS at TCP **17890**. The media server binds only to the route's local interface and checks the selected receiver's source IP and a random session URL token. It serves only the playlist and named MPEG-TS segments. Treat the live URLs as private and keep the port off untrusted networks.
- **Capture permission** comes from the desktop ScreenCast portal. Receiver discovery does not grant capture permission and does not reuse the PIN-bound Remote v2 identity. Cast starts only after explicit receiver and capture-source selection. [Google Cast streaming protocols](https://developers.google.com/cast/docs/media/streaming_protocols) · [Portal ScreenCast API](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.ScreenCast.html)

## Encoding and playback delay

The pinned pipeline normalizes video to **1280 × 720 at 30 fps** and encodes baseline H.264 at a **2 Mb/s** target. It muxes a generated silent AAC track for receiver compatibility. The sender captures video, while desktop sound stays on the computer.

HLS uses one-second MPEG-TS segments, four completed segments before receiver launch and a six-segment live playlist. The receiver independently decides how far behind the live edge it plays. A stable offset from the desktop comes from the encoding and buffering path. Repeated pauses or a picture stuck on one frame call for checking whether capture continues and whether the receiver is still pulling segments. The applet can cast an existing monitor, but adding an extended display is a compositor or display setup function. [Google Cast HLS support](https://developers.google.com/cast/docs/media/streaming_protocols#http_live_streaming_hls)

| Symptom | Check |
| --- | --- |
| No receiver appears | Confirm the projector offers Google Cast and that both devices are on a LAN where mDNS can reach the sender. |
| The picker offers no window or screen | Check the COSMIC portal and PipeWire session. The portal decides which capture modes and sources it exposes. |
| The projector launches but never requests video | Check the sender interface, inbound TCP 17890 and wireless client isolation. |
| One window buffers or stops while full-screen playback works | Compare another window or a monitor. Separate encoder output, playlist fetches, segment delivery and the projector's display before attributing the failure. |
| The receiver says it rejected the stream | Keep the full error from the Cast view. An explicit receiver error shows where failure was reported. It can still be caused by media, receiver behavior or network delivery. |
| Another session cannot start immediately | Wait for **Stopping** to finish. Select the receiver again once the receiver list returns. |

## Verification

Run the applet's `make check` and the Cast checkout's locked tests. For changes to encoding or packaging, run the synthetic GStreamer test in the Cast checkout:

```sh
cargo test --locked --lib --bins
cargo test --locked test_pattern_produces_playable_hls_files -- --ignored
```

The generated test pattern verifies HLS production without opening a desktop source or contacting a projector. For an explicitly authorized hardware verification, record the projector model and firmware, monitor or window selection, time until a first frame is visible, live delay and any rebuffering. State which stages were confirmed in diagnostics and which were observed on the display.
