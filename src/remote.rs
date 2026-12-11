//! Android TV Remote v2 using a vendored Rust protocol module.
//! New PIN pairings bind subsequent control connections to the server certificate.
//! Legacy identities still work on trusted LANs, but cannot learn automatic MACs.
use crate::{config::{directory, read_private, write_private}, neighbor, wol::{self, Mac}};
use chromiacast::android_tv::{AndroidTvError, AndroidTvKeyCode, AndroidTvPairingSession, AndroidTvRemote, AndroidTvRemoteClientInfo, AndroidTvRemoteIdentity, AndroidTvRemoteEvent};
use std::{net::{IpAddr, Ipv4Addr, SocketAddr}, path::PathBuf, sync::{Arc, Mutex}, time::{Duration, Instant}};
use tokio::{net::TcpStream, sync::{mpsc, oneshot, watch}, time::timeout};
use zeroize::Zeroizing;

const NETWORK_TIMEOUT: Duration = Duration::from_secs(15);
const NAME: &str = "COSMIC Nebula Remote";
const MAX_DER: usize = 65536;
const BOUND_MAGIC: &[u8; 4] = b"NEB2";
const MAX_IDENTITY: u64 = (12 + 3 * MAX_DER) as u64;

#[derive(Clone, Copy, Debug)]
pub enum Key {
    Up, Down, Left, Right, Select, Back, Home, Settings,
    VolumeUp, VolumeDown, ChannelUp, ChannelDown, Mute, Pause, PlayPause, Previous, Next, Input,
}
impl Key {
    fn code(self) -> AndroidTvKeyCode {
        use AndroidTvKeyCode as K;
        match self {
            Self::Up => K::DPAD_UP, Self::Down => K::DPAD_DOWN,
            Self::Left => K::DPAD_LEFT, Self::Right => K::DPAD_RIGHT,
            Self::Select => K::DPAD_CENTER, Self::Back => K::BACK,
            Self::Home => K::HOME, Self::Settings => K::SETTINGS,
            Self::VolumeUp => K::VOLUME_UP, Self::VolumeDown => K::VOLUME_DOWN,
            Self::ChannelUp => K::CHANNEL_UP, Self::ChannelDown => K::CHANNEL_DOWN,
            Self::Mute => K::VOLUME_MUTE, Self::Pause => K::from_raw(127), Self::PlayPause => K::MEDIA_PLAY_PAUSE,
            Self::Previous => K::MEDIA_PREVIOUS, Self::Next => K::MEDIA_NEXT, Self::Input => K::TV_INPUT,
        }
    }
}

fn identity_path(ip: Ipv4Addr) -> Result<PathBuf, String> {
    Ok(directory()?.join(format!("identity-{ip}.bin")))
}

fn encode_identity(cert: &[u8], key: &[u8]) -> Result<Zeroizing<Vec<u8>>, String> {
    if cert.is_empty() || key.is_empty() || cert.len() > MAX_DER || key.len() > MAX_DER {
        return Err("Invalid identity length.".into());
    }
    let mut bytes = Zeroizing::new(Vec::with_capacity(4 + cert.len() + key.len()));
    bytes.extend_from_slice(&(cert.len() as u32).to_be_bytes());
    bytes.extend_from_slice(cert);
    bytes.extend_from_slice(key);
    Ok(bytes)
}

fn split_identity(bytes: &[u8]) -> Result<(&[u8], &[u8]), String> {
    let len = u32::from_be_bytes(bytes.get(..4).ok_or("Truncated identity.")?.try_into().map_err(|_| "Invalid identity header.")?) as usize;
    let payload = &bytes[4..];
    if len == 0 || len > MAX_DER || len >= payload.len() || payload.len() - len > MAX_DER {
        return Err("Invalid identity length.".into());
    }
    Ok(payload.split_at(len))
}

fn encode_bound(cert: &[u8], key: &[u8], pin: &[u8]) -> Result<Zeroizing<Vec<u8>>, String> {
    if pin.is_empty() || pin.len() > MAX_DER { return Err("Invalid server certificate.".into()); }
    let identity = encode_identity(cert, key)?;
    let mut bytes = Zeroizing::new(Vec::with_capacity(8 + pin.len() + identity.len()));
    bytes.extend_from_slice(BOUND_MAGIC);
    bytes.extend_from_slice(&(pin.len() as u32).to_be_bytes());
    bytes.extend_from_slice(pin);
    bytes.extend_from_slice(&identity);
    Ok(bytes)
}

fn split_bound(bytes: &[u8]) -> Result<(Option<&[u8]>, &[u8]), String> {
    if !bytes.starts_with(BOUND_MAGIC) { return Ok((None, bytes)); }
    let header = bytes.get(4..8).ok_or("Truncated server certificate length.")?;
    let len = u32::from_be_bytes(header.try_into().map_err(|_| "Invalid certificate length.")?) as usize;
    if len == 0 || len > MAX_DER { return Err("Invalid server certificate length.".into()); }
    let rest = bytes.get(8..).ok_or("Truncated bound identity.")?;
    if len >= rest.len() { return Err("Truncated bound identity.".into()); }
    let (pin, identity) = rest.split_at(len);
    Ok((Some(pin), identity))
}

fn load_identity(ip: Ipv4Addr) -> Result<(AndroidTvRemoteIdentity, Option<Vec<u8>>), String> {
    let bytes = Zeroizing::new(read_private(&identity_path(ip)?, MAX_IDENTITY)
        .map_err(|e| format!("Cannot read pairing identity; pair in the applet settings: {e}"))?);
    let (pin, identity) = split_bound(&bytes)?;
    let (cert, key) = split_identity(identity)?;
    let identity = AndroidTvRemoteIdentity::from_der(cert.to_vec(), key.to_vec()).map_err(|e| format!("Invalid pairing identity: {e}"))?;
    Ok((identity, pin.map(<[u8]>::to_vec)))
}

fn store_identity(ip: Ipv4Addr, identity: &AndroidTvRemoteIdentity, pin: &[u8]) -> Result<(), String> {
    let bytes = encode_bound(identity.certificate_der(), identity.private_key_pkcs8_der(), pin)?;
    neighbor::forget(ip)?;
    write_private(&identity_path(ip)?, &bytes).map_err(|e| format!("Cannot save pairing identity: {e}"))
}

pub fn has_identity(ip: Ipv4Addr) -> bool {
    identity_path(ip).is_ok_and(|p| p.is_file())
}

pub fn forget_identity(ip: Ipv4Addr) -> Result<(), String> {
    neighbor::forget(ip)?;
    match std::fs::remove_file(identity_path(ip)?) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("Cannot remove local pairing identity: {e}")),
    }
}

struct Pending {
    ip: Ipv4Addr,
    identity: AndroidTvRemoteIdentity,
    session: AndroidTvPairingSession,
    started: Instant,
}

/// Clonable Iced message handle; consumption is enforced even if cloned.
#[derive(Clone)]
pub struct Pairing(Arc<Mutex<Option<Pending>>>);

impl std::fmt::Debug for Pairing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Pairing(<redacted>)")
    }
}

pub async fn begin_pair(ip: Ipv4Addr) -> Result<Pairing, String> {
    let identity = tokio::task::spawn_blocking(|| AndroidTvRemoteIdentity::generate(NAME))
        .await.map_err(|_| "Identity generation task failed.".to_string())?
        .map_err(|e| format!("Cannot generate identity: {e}"))?;
    let session = timeout(NETWORK_TIMEOUT, AndroidTvPairingSession::begin(IpAddr::V4(ip), &identity, NAME))
        .await.map_err(|_| "Pairing connection timed out.".to_string())?
        .map_err(|e| format!("Cannot start pairing: {e}"))?;
    Ok(Pairing(Arc::new(Mutex::new(Some(Pending { ip, identity, session, started: Instant::now() })))))
}

pub fn valid_code(code: &str) -> bool {
    code.len() == 6 && code.bytes().all(|b| b.is_ascii_hexdigit())
}

impl Pairing {
    pub async fn finish(self, code: String) -> Result<String, String> {
        let code = Zeroizing::new(code);
        if !valid_code(&code) {
            return Err("Enter the six hexadecimal digits shown on the projector.".into());
        }
        let pending = self.0.lock().map_err(|_| "Pairing session unavailable.")?.take()
            .ok_or("Pairing session already used; start a new pairing.")?;
        if pending.started.elapsed() > Duration::from_secs(120) {
            return Err("Pairing expired; start again.".into());
        }
        let pin = pending.session.server_certificate().to_vec();
        timeout(NETWORK_TIMEOUT, pending.session.finish(&code)).await
            .map_err(|_| "Pairing confirmation timed out.".to_string())?
            .map_err(|_| "Pairing rejected or disconnected; start again.".to_string())?;
        store_identity(pending.ip, &pending.identity, &pin)?;
        // A separate pinned control handshake establishes that the saved
        // pairing certificate also authenticates the control endpoint.
        let mut report = "Pairing accepted; local identity and server certificate saved.".to_owned();
        if let Ok(remote) = connect(pending.ip).await {
            close(remote).await;
            if let Some(mac) = neighbor::last_known(pending.ip, &pin) {
                report.push_str(&format!(" Last known local MAC: {mac}."));
            }
        }
        Ok(report)
    }
}

async fn connect(ip: Ipv4Addr) -> Result<AndroidTvRemote, String> {
    connect_remote(ip, true).await
}

async fn load_identity_async(ip: Ipv4Addr) -> Result<(AndroidTvRemoteIdentity, Option<Vec<u8>>), String> {
    tokio::task::spawn_blocking(move || load_identity(ip))
        .await.map_err(|_| "Identity loading failed.".to_string())?
}

async fn connect_identity(ip: Ipv4Addr, identity: &AndroidTvRemoteIdentity, pin: Option<&[u8]>) -> Result<AndroidTvRemote, String> {
    timeout(NETWORK_TIMEOUT, AndroidTvRemote::connect_address_with_pin(
        SocketAddr::new(IpAddr::V4(ip), 6466), identity, AndroidTvRemoteClientInfo::default(), pin))
        .await.map_err(|_| "Remote connection timed out.".to_string())?
        .map_err(|e| format!("Remote connection failed: {e}"))
}

// Keep neighbour discovery off the interactive key delivery path. When it
// is requested, use the exact certificate pin that authenticated this session.
async fn connect_remote(ip: Ipv4Addr, learn_mac: bool) -> Result<AndroidTvRemote, String> {
    let (identity, pin) = load_identity_async(ip).await?;
    let remote = connect_identity(ip, &identity, pin.as_deref()).await?;
    if learn_mac && remote.is_connected() {
        if let Some(pin) = pin.as_deref() {
            let _ = timeout(Duration::from_secs(3), neighbor::learn(ip, pin)).await;
        }
    }
    Ok(remote)
}

async fn close(remote: AndroidTvRemote) {
    // A close error must not cause an already-flushed command to be repeated.
    let _ = timeout(Duration::from_secs(2), remote.close()).await;
}

pub const KEY_QUEUE_LIMIT: usize = 64;
const KEY_MAX_AGE: Duration = Duration::from_secs(60);
// Retire idle interactive sockets before the next burst of keys. A locally
// open TCP/TLS socket is not evidence that the remote service still accepts keys.
const KEY_IDLE: Duration = Duration::from_secs(5);
// Give a freshly started Remote Service time to process its initial state.
const KEY_READY_GRACE: Duration = Duration::from_millis(250);
type KeyResult = Result<String, String>;

struct QueuedKey {
    key: Key,
    created: Instant,
    reply: oneshot::Sender<KeyResult>,
}

enum QueuedCommand {
    Key(QueuedKey),
    Power {
        config: crate::config::Config,
        reply: oneshot::Sender<(bool, KeyResult)>,
    },
}

/// One popup-scoped owner of an ordered, bounded key queue. Closing the
/// popup or entering settings cancels the worker and any unsent keys.
pub struct KeySession {
    commands: mpsc::Sender<QueuedCommand>,
    cancel: watch::Sender<bool>,
    stopped: Option<oneshot::Receiver<()>>,
}

impl KeySession {
    pub fn new(ip: Ipv4Addr) -> (Self, impl std::future::Future<Output = ()> + Send + 'static) {
        let (commands, receiver) = mpsc::channel(KEY_QUEUE_LIMIT);
        let (cancel, cancelled) = watch::channel(false);
        let (finished, stopped) = oneshot::channel();
        (Self { commands, cancel, stopped: Some(stopped) }, async move {
            run_keys(ip, receiver, cancelled).await;
            let _ = finished.send(());
        })
    }

    /// Stop the popup transport before starting a separate power/status connection.
    pub async fn shutdown(mut self) {
        self.cancel.send_replace(true);
        if let Some(stopped) = self.stopped.take() {
            let _ = timeout(Duration::from_secs(3), stopped).await;
        }
    }

    pub fn enqueue(&self, key: Key) -> Result<oneshot::Receiver<KeyResult>, String> {
        let (reply, result) = oneshot::channel();
        self.commands.try_send(QueuedCommand::Key(QueuedKey { key, created: Instant::now(), reply }))
            .map_err(|_| "Remote key queue is full or closed; press again.".to_string())?;
        Ok(result)
    }

    pub fn enqueue_power(&self, config: crate::config::Config) -> Result<oneshot::Receiver<(bool, KeyResult)>, String> {
        let (reply, result) = oneshot::channel();
        self.commands.try_send(QueuedCommand::Power { config, reply })
            .map_err(|_| "Remote command queue is full or closed; press again.".to_string())?;
        Ok(result)
    }
}

impl Drop for KeySession {
    fn drop(&mut self) {
        self.cancel.send_replace(true);
    }
}

fn can_retry_key(error: &AndroidTvError) -> bool {
    matches!(error, AndroidTvError::KeyNotSent)
}

async fn connect_interactive(ip: Ipv4Addr) -> Result<AndroidTvRemote, String> {
    settle_interactive(connect_remote(ip, false).await?).await
}

async fn settle_interactive(remote: AndroidTvRemote) -> Result<AndroidTvRemote, String> {
    // The transport task processes initial messages/pings during this window.
    // No synthetic key or power command is sent. A disconnect here is
    // definitely before key transmission, so connecting again is safe.
    tokio::time::sleep(KEY_READY_GRACE).await;
    if !remote.is_connected() {
        return Err("Remote disconnected before interactive readiness.".into());
    }
    Ok(remote)
}

async fn transmit_key(ip: Ipv4Addr, session: &mut Option<AndroidTvRemote>, key: Key, created: Instant, standby_only: bool) -> KeyResult {
    for attempt in 0..2 {
        if created.elapsed() >= KEY_MAX_AGE {
            return Err(format!("{key:?}: expired before transmission."));
        }
        if session.as_ref().is_none_or(|remote| !remote.is_connected()) {
            *session = None;
            match connect_interactive(ip).await {
                Ok(remote) => *session = Some(remote),
                Err(_) if attempt == 0 => continue,
                Err(error) => return Err(format!("{key:?}: not sent; {error}")),
            }
        }
        if created.elapsed() >= KEY_MAX_AGE {
            return Err(format!("{key:?}: expired before transmission."));
        }
        let remote = session.as_ref().ok_or("Remote session unavailable.")?;
        if !remote.is_connected() {
            *session = None;
            if attempt == 0 { continue; }
            return Err(format!("{key:?}: not sent; connection closed before transmission."));
        }
        if standby_only && (!remote.is_certificate_pinned() || projector_wake_key(Some(remote.powered_on())).is_none()) {
            return Err("BACK not sent: authenticated standby is no longer established.".into());
        }
        // A closed channel before enqueue proves no key was transmitted.
        // Any failure after acceptance may have delivered the key.
        match timeout(Duration::from_secs(6), async {
            if standby_only { remote.press_key_guarded(key.code(), false, None).await }
            else { remote.press_key(key.code()).await }
        }).await {
            Ok(Ok(())) => return Ok(format!("{key:?}: sent (device action not acknowledged).")),
            Ok(Err(error)) if attempt == 0 && can_retry_key(&error) => {
                *session = None;
            }
            Ok(Err(error)) if can_retry_key(&error) || matches!(error, AndroidTvError::StateChanged) => {
                return Err(format!("{key:?}: not sent; {error}"));
            }
            Ok(Err(error)) => return Err(format!("{key:?}: transmission failed; outcome may be unknown: {error}")),
            Err(_) => return Err(format!("{key:?}: transmission timed out; outcome unknown.")),
        }
    }
    unreachable!("bounded key transmission returns on the final attempt")
}

async fn run_keys(ip: Ipv4Addr, mut queue: mpsc::Receiver<QueuedCommand>, mut cancelled: watch::Receiver<bool>) {
    // Opening the remote is an explicit user action. Prepare its connection
    // without injecting a key, so the first click does not pay the handshake
    // cost in the usual case. The FIFO remains available while connecting.
    let mut session = tokio::select! {
        biased;
        _ = cancelled.changed() => return,
        result = connect_interactive(ip) => result.ok(),
    };
    loop {
        let next = tokio::select! {
            biased;
            _ = cancelled.changed() => break,
            next = async {
                if session.is_some() {
                    timeout(KEY_IDLE, queue.recv()).await
                } else {
                    Ok(queue.recv().await)
                }
            } => next,
        };
        let command = match next {
            Ok(command) => command,
            Err(_) => {
                if let Some(remote) = session.take() {
                    close(remote).await;
                }
                continue;
            }
        };
        let Some(command) = command else { break; };
        match command {
            QueuedCommand::Key(command) => {
                let result = tokio::select! {
                    biased;
                    _ = cancelled.changed() => break,
                    result = transmit_key(ip, &mut session, command.key, command.created, false) => result,
                };
                if result.is_err() { session = None; }
                let _ = command.reply.send(result);
            }
            QueuedCommand::Power { config, reply } => {
                // Complete an already accepted explicit power action as before,
                // even if the popup is closed while verification is running.
                let _ = reply.send(toggle_power_with_session(config, &mut session).await);
                if *cancelled.borrow() { break; }
            }
        }
    }
    // Cancel queued work before closing the transport. A key already being
    // written may have been delivered; its outcome is never replayed.
    drop(queue);
    if let Some(remote) = session.take() { close(remote).await; }
}

/// A fresh PIN-bound handshake is the only evidence used to select a power
/// action or authorize a second POWER press.
fn require_pinned_identity(ip: Ipv4Addr) -> Result<(), String> {
    let (_, pin) = load_identity(ip)?;
    pin.map(|_| ()).ok_or_else(|| "Register the network remote again for PIN-bound power verification.".into())
}

fn pin_digest(pin: &[u8]) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    Sha256::digest(pin).into()
}

fn check_standby_pin(pin: &[u8], expected: Option<[u8; 32]>) -> Result<(), String> {
    if expected.is_some_and(|expected| expected != pin_digest(pin)) {
        return Err("Saved projector identity changed; no power key sent.".into());
    }
    Ok(())
}

async fn connect_power(ip: Ipv4Addr) -> Result<AndroidTvRemote, String> {
    connect_power_for(ip, None).await
}

async fn connect_power_for(ip: Ipv4Addr, expected: Option<[u8; 32]>) -> Result<AndroidTvRemote, String> {
    open_pinned_power(ip, expected).await.map(|(remote, _)| remote)
}

async fn open_pinned_power(ip: Ipv4Addr, expected: Option<[u8; 32]>) -> Result<(AndroidTvRemote, [u8; 32]), String> {
    let (identity, pin) = load_identity_async(ip).await?;
    let pin = pin.ok_or("Register the remote again to enable pinned power verification.")?;
    check_standby_pin(&pin, expected)?;
    let remote = connect_identity(ip, &identity, Some(&pin)).await
        .map_err(|error| format!("Power verification unavailable: {error}"))?;
    // Use the same readiness window as the working interactive keys.
    // A handshake alone does not mean the service is ready to act on a key.
    let remote = settle_interactive(remote).await.map_err(|error| format!("Power verification unavailable: {error}"))?;
    Ok((remote, pin_digest(&pin)))
}

pub async fn verify_timer_target(ip: Ipv4Addr) -> Result<[u8; 32], String> {
    let (remote, pin) = open_pinned_power(ip, None).await?;
    let power = remote.is_connected().then(|| remote.powered_on());
    close(remote).await;
    require_timer_power(power).map(|()| pin)
}

fn require_timer_power(power: Option<bool>) -> Result<(), String> {
    match power {
        Some(true) => Ok(()),
        Some(false) => Err("Projector reports standby.".into()),
        None => Err("Projector power state is unknown.".into()),
    }
}

// Only retry establishment before any command is sent. Never use this for
// a verification after an ambiguous or successfully transmitted power key.
async fn retry_before_power<T, F>(mut connect: impl FnMut() -> F) -> Result<T, String>
where F: std::future::Future<Output = Result<T, String>> {
    match connect().await {
        Ok(remote) => Ok(remote),
        Err(first) => connect().await.map_err(|second|
            format!("First power connection: {first} Second power connection: {second}")),
    }
}

const MAX_STANDBY_ATTEMPTS: usize = 2;

fn retry_standby(attempt: usize, sent: bool, fresh_power: Option<bool>) -> bool {
    attempt < MAX_STANDBY_ATTEMPTS && sent && fresh_power == Some(true)
}

async fn standby_on(ip: Ipv4Addr, mut remote: AndroidTvRemote, expected: Option<[u8; 32]>) -> KeyResult {
    for attempt in 1..=MAX_STANDBY_ATTEMPTS {
        if !remote.is_connected() {
            close(remote).await;
            return Err("Projector connection closed; power state unknown. No further power key sent.".into());
        }
        if !remote.powered_on() {
            close(remote).await;
            return Ok("Projector reports standby; no further power key sent.".into());
        }
        let mut events = remote.subscribe();
        let send_error = match timeout(Duration::from_secs(5), remote.press_power_if_on()).await {
            Ok(Ok(())) => None,
            Ok(Err(error)) => Some(format!("POWER transmission failed: {error}.")),
            Err(_) => Some("POWER transmission timed out; outcome unknown.".into()),
        };
        let sent = send_error.is_none();
        let observed = if sent {
            timeout(Duration::from_secs(3), async {
                loop {
                    if !remote.is_connected() { break false; }
                    if !remote.powered_on() { break true; }
                    match events.recv().await {
                        Ok(AndroidTvRemoteEvent::PowerChanged { powered_on: false }) => break true,
                        Ok(AndroidTvRemoteEvent::Disconnected { .. }) | Err(_) => break false,
                        _ => {}
                    }
                }
            }).await.unwrap_or(false)
        } else { false };
        close(remote).await;
        if observed {
            return Ok(format!("Projector reports standby (attempt {attempt})."));
        }
        // A missing event or disconnect is not proof of standby or failure.
        // Reconnect, and only retry a successfully transmitted key when the
        // new handshake positively reports that the projector is still on.
        remote = match connect_power_for(ip, expected).await {
            Ok(remote) => remote,
            Err(error) => return Err(format!("{} Standby not confirmed; power unknown, not retried: {error}",
                send_error.as_deref().unwrap_or("POWER sent; no standby event observed."))),
        };
        let fresh = remote.is_connected().then(|| remote.powered_on());
        if fresh == Some(false) {
            close(remote).await;
            return Ok(format!("Projector reports standby (attempt {attempt})."));
        }
        if !retry_standby(attempt, sent, fresh) {
            close(remote).await;
            let outcome = if fresh == Some(true) {
                format!("Projector still reports power on after {attempt} standby attempt(s); no further retry.")
            } else {
                "Standby not confirmed; power unknown, not retried.".into()
            };
            return Err(match send_error {
                Some(error) => format!("{error} {outcome}"),
                None => outcome,
            });
        }
    }
    unreachable!("bounded standby loop returns on the final attempt")
}

/// Explicitly armed timer: verify the same PIN-bound target and reuse only
/// the standby path. Already asleep or unknown never authorizes a wake.
/// Ok means authenticated standby was explicitly reported; the notebook
/// power action relies on that contract. Unknown or still-on must be Err.
pub async fn timed_standby(ip: Ipv4Addr, pin: [u8; 32]) -> Result<String, String> {
    let remote = connect_power_for(ip, Some(pin)).await?;
    standby_on(ip, remote, Some(pin)).await
}

/// Explicit UI power action: standby only on verified power-on; otherwise
/// use the existing non-toggle wake path. Unknown never means confirmed off.
pub async fn toggle_power(config: crate::config::Config) -> (bool, KeyResult) {
    let mut session = None;
    let result = toggle_power_with_session(config, &mut session).await;
    if let Some(remote) = session { close(remote).await; }
    result
}

async fn toggle_power_with_session(config: crate::config::Config, session: &mut Option<AndroidTvRemote>) -> (bool, KeyResult) {
    let ip = if config.ip.is_empty() { None } else {
        match crate::config::local_ip(&config.ip) {
            Ok(ip) => Some(ip),
            Err(error) => return (false, Err(error)),
        }
    };
    let mut initial = "No registered network remote; power unknown.".to_owned();
    if let Some(ip) = ip.filter(|ip| has_identity(*ip)) {
        if let Err(error) = require_pinned_identity(ip) { return (false, Err(error)); }
        // Reuse a valid interactive standby session for wake. Once an on
        // report selects standby, never switch this click to a wake action.
        let previous_power = session.as_ref()
            .filter(|remote| remote.is_connected() && remote.is_certificate_pinned())
            .map(AndroidTvRemote::powered_on);
        if previous_power == Some(false) {
            return (true, wake_preferred(ip, session, "Network remote reports standby.".into(), &config).await);
        }
        if let Some(remote) = session.take() { close(remote).await; }
        let mut flipper_note = None;
        if previous_power.is_none() {
            if let Some(port) = attached_flipper(&config.flipper_port).await {
                match try_ping_flipper_wake(ip, port, config.flipper_app_restore()).await {
                    Ok(result) => return (true, result),
                    Err(reason) => flipper_note = Some(reason),
                }
            } else {
                flipper_note = Some("No eligible Flipper USB port selected.".into());
            }
        }

        // If no usable interactive session exists, a single fresh settled
        // handshake can both choose the action and authorize standby. Avoid
        // connecting, closing and immediately reconnecting unnecessarily.
        match retry_before_power(|| connect_power(ip)).await {
            Ok(remote) if previous_power == Some(true) || remote.powered_on() =>
                return (false, standby_on(ip, remote, None).await),
            Ok(remote) => {
                *session = Some(remote);
                return (true, wake_preferred(ip, session, "Network remote reports standby.".into(), &config).await);
            }
            Err(error) if previous_power == Some(true) => {
                return (false, Err(format!("Standby selected, but fresh power verification failed; no wake or POWER sent: {error}")));
            }
            Err(error) => {
                initial = format!("Initial network power check unavailable: {error}");
                if let Some(reason) = flipper_note {
                    initial.push_str(&format!(" {reason}"));
                }
            }
        }
    }
    let result: KeyResult = async {
        if !config.bluetooth_mac.is_empty() {
            let mac = Mac::parse(&config.bluetooth_mac)?;
            match crate::bluetooth::wake(mac).await {
                Ok(report) => initial.push_str(&format!(" {report}")),
                Err(error) => initial.push_str(&format!(" Bluetooth wake unavailable: {error}")),
            }
            if let Some(ip) = ip.filter(|ip| has_identity(*ip)) {
                match recheck_wake(ip).await {
                    Ok(remote) => return wake_network(ip, remote, initial, Some(&config)).await,
                    Err(error) => initial.push_str(&format!(" Network recheck unavailable: {error}")),
                }
            }
            // A successful Bluetooth connection alone is not a confirmed wake.
            // If network verification remains unavailable, try only the saved
            // Wi-Fi target, without changing either pairing.
        }
        let magic: KeyResult = async {
            let mac = if config.wifi_mac.is_empty() { None } else { Some(Mac::wifi(&config.wifi_mac)?) };
            magic_packet(ip, mac, wol::parse_destination(&config.broadcast)?).await
        }.await;
        let report = describe_magic_fallback(initial, magic)?;
        if let Some(ip) = ip.filter(|ip| has_identity(*ip)) {
            match recheck_wake(ip).await {
                Ok(remote) => return wake_network(ip, remote, format!("{report} Subsequent network check:"), Some(&config)).await,
                Err(error) => return Ok(format!("{report} Network verification unavailable: {error}")),
            }
        }
        Ok(report)
    }.await;
    (true, result)
}

fn describe_magic_fallback(context: String, result: KeyResult) -> KeyResult {
    result.map(|report| if report.to_ascii_lowercase().contains("wake not confirmed") {
        format!("{context} {report}")
    } else {
        format!("{context} {report} Wake not confirmed.")
    })
        .map_err(|error| format!("{context} WoWLAN unavailable: {error} Wake not confirmed."))
}

// Remote v2 may report volume after the initial power handshake. Subscribe
// before reading the current state so a late volume frame is not missed.
async fn wait_for_mute_state(
    events: &mut tokio::sync::broadcast::Receiver<AndroidTvRemoteEvent>,
    current: impl Fn() -> Option<bool>,
) -> Option<bool> {
    timeout(Duration::from_secs(3), async {
        loop {
            if let Some(muted) = current() { return Some(muted); }
            match events.recv().await {
                Ok(AndroidTvRemoteEvent::Disconnected { .. } | AndroidTvRemoteEvent::PowerChanged { powered_on: false })
                | Err(tokio::sync::broadcast::error::RecvError::Closed) => return None,
                _ => {}
            }
        }
    }).await.ok().flatten()
}

// Mute and unmute share the same guarded toggle and confirmation path.
async fn set_muted(remote: &AndroidTvRemote, desired: bool) -> (bool, String) {
    let action = if desired { "Mute" } else { "Unmute" };
    let state = if desired { "muted" } else { "unmuted" };
    let current = || remote.volume().map(|volume| volume.muted)
        .filter(|_| remote.is_connected() && remote.powered_on());
    if !remote.is_connected() || !remote.powered_on() {
        return (false, format!("{action} skipped: projector is not confirmed awake."));
    }
    let mut events = remote.subscribe();
    let observed = wait_for_mute_state(&mut events, current).await;
    match observed.and_then(|_| current()) {
        Some(value) if value == desired => return (false, format!("Already {state}; no key sent.")),
        None => return (false, format!("{action} skipped: sound or power state unknown.")),
        Some(_) => {}
    }
    match timeout(Duration::from_secs(6), remote.press_key_guarded(Key::Mute.code(), true, Some(!desired))).await {
        Ok(Ok(())) => {
            let confirmed = wait_for_mute_state(&mut events, || current().filter(|value| *value == desired)).await.is_some();
            let report = if confirmed {
                format!("{action} key sent; projector reports {state}.")
            } else {
                format!("{action} key sent; sound outcome not confirmed.")
            };
            (confirmed, report)
        }
        Ok(Err(error)) => (false, format!("{action} failed: {error}; not retried.")),
        Err(_) => (false, format!("{action} timed out; outcome unknown, not retried.")),
    }
}

/// Explicit, generic media pause; mute only when current volume is known to be
/// unmuted. Do not send power, play or toggle-playback keys.
pub async fn interrupt(ip: Ipv4Addr, pause: bool, mute: bool) -> Result<String, String> {
    interrupt_tracked(ip, pause, mute).await.map(|(_, report)| report)
}

// Keep only the certificate digest and actions attributable to this interruption.
// Remote v2 has no playback status; pause_sent is transmission, not execution.
#[derive(Default)]
pub(crate) struct CallChanges {
    pin_digest: Option<[u8; 32]>,
    pause_sent: bool,
    muted: bool,
}

impl CallChanges {
    pub(crate) fn needs_restore(&self) -> bool {
        self.pause_sent || self.muted
    }
}

pub(crate) async fn interrupt_tracked(ip: Ipv4Addr, pause: bool, mute: bool) -> Result<(CallChanges, String), String> {
    use sha2::{Digest, Sha256};
    let (identity, pin) = load_identity_async(ip).await?;
    let mut changes = CallChanges {
        pin_digest: pin.as_deref().map(|pin| Sha256::digest(pin).into()),
        ..CallChanges::default()
    };
    // Record the exact pin used to authenticate this settled connection.
    let remote = settle_interactive(connect_identity(ip, &identity, pin.as_deref()).await?).await?;
    if !remote.is_connected() {
        return Err("Projector connection closed; no commands sent.".into());
    }
    if !remote.powered_on() {
        close(remote).await;
        return Ok((changes, "Projector reports standby; no commands sent.".into()));
    }
    let mut report = Vec::new();
    if pause {
        if remote.is_connected() && remote.powered_on() {
            match timeout(Duration::from_secs(6), remote.press_key_guarded(Key::Pause.code(), true, None)).await {
                Ok(Ok(())) => {
                    changes.pause_sent = true;
                    report.push("Pause key sent; playback outcome unknown.".to_owned());
                }
                Ok(Err(error)) => report.push(format!("Pause failed: {error}; not retried.")),
                Err(_) => report.push("Pause timed out; outcome unknown, not retried.".into()),
            }
        } else {
            report.push("Pause skipped: projector is not confirmed awake.".into());
        }
    }
    if mute {
        let (confirmed, message) = set_muted(&remote, true).await;
        changes.muted = confirmed;
        report.push(message);
    }
    close(remote).await;
    Ok((changes, report.join(" ")))
}

pub(crate) async fn restore_call(ip: Ipv4Addr, changes: CallChanges) -> KeyResult {
    if !changes.needs_restore() {
        return Ok("No confirmed mute or transmitted pause to restore.".into());
    }
    // Require the same PIN-bound device. Never restore on an unpinned,
    // forgotten or changed identity, or if the projector is now in standby.
    use sha2::{Digest, Sha256};
    let (identity, pin) = load_identity_async(ip).await?;
    let pin = pin.ok_or("Call restoration skipped: projector is not certificate-pinned.")?;
    let digest: [u8; 32] = Sha256::digest(&pin).into();
    if changes.pin_digest != Some(digest) {
        return Err("Call restoration skipped: projector identity changed or was unpinned.".into());
    }
    let remote = settle_interactive(connect_identity(ip, &identity, Some(&pin)).await?).await?;
    if !remote.is_connected() || !remote.powered_on() {
        close(remote).await;
        return Ok("Restoration skipped: projector not confirmed awake.".into());
    }
    let mut report: Vec<String> = Vec::new();
    if changes.muted {
        let (_, message) = set_muted(&remote, false).await;
        report.push(message);
    }
    if changes.pause_sent {
        if remote.is_connected() && remote.powered_on() {
            // Explicit MEDIA_PLAY, never a toggle. Actual prior playback state
            // and execution are not exposed by Android TV Remote v2.
            match timeout(Duration::from_secs(6), remote.press_key_guarded(AndroidTvKeyCode::from_raw(126), true, None)).await {
                Ok(Ok(())) => report.push("Play key sent after pause; playback outcome unknown.".into()),
                Ok(Err(error)) => report.push(format!("Resume failed: {error}; not retried.")),
                Err(_) => report.push("Resume timed out; not retried.".into()),
            }
        } else {
            report.push("Resume skipped: projector not confirmed awake.".into());
        }
    }
    close(remote).await;
    Ok(report.join(" "))
}

pub async fn reachable(ip: Ipv4Addr) -> bool {
    matches!(timeout(Duration::from_secs(3), TcpStream::connect((ip, 6466))).await, Ok(Ok(_)))
}

pub async fn status(ip: Ipv4Addr) -> Result<String, String> {
    if !has_identity(ip) {
        return Ok(if reachable(ip).await {
            "Remote TCP service reachable; power state unknown. Pair to read device state.".into()
        } else {
            "Remote TCP service not reachable; projector power state unknown.".into()
        });
    }
    let remote = connect(ip).await?;
    if !remote.is_connected() {
        close(remote).await;
        return Err("Remote disconnected during status check; power state unknown.".into());
    }
    let mut text = if remote.powered_on() { "Remote reports power on".to_owned() } else { "Remote reports power off/standby".to_owned() };
    if !remote.is_certificate_pinned() {
        text.push_str(" (legacy unpinned connection; re-register to verify identity)");
    }
    if let Some(volume) = remote.volume() {
        text.push_str(&format!("; volume {}/{}{}", volume.level, volume.maximum, if volume.muted { " (muted)" } else { "" }));
    }
    close(remote).await;
    match load_identity(ip) {
        Ok((_, Some(pin))) => match neighbor::last_known(ip, &pin) {
            Some(mac) => text.push_str(&format!("; last known local MAC: {mac}")),
            None => text.push_str("; no eligible MAC cached (same subnet and reachable neighbour required)"),
        },
        Ok((_, None)) => text.push_str("; pair again to enable automatic MAC learning"),
        Err(_) => {}
    }
    Ok(text)
}

/// Pinned power verification without neighbour learning or a power toggle.
/// Try the saved paired Bluetooth connection as an experimental wake transport.
/// If the registered network endpoint becomes available, try BACK (never
/// POWER) while it reports standby and observe the reported state.
pub async fn wake_bluetooth(ip: Option<Ipv4Addr>, mac: Mac) -> KeyResult {
    let report = crate::bluetooth::wake(mac).await?;
    let Some(ip) = ip.filter(|ip| has_identity(*ip)) else {
        return Ok(format!("{report} No registered network remote; wake not confirmed."));
    };
    match recheck_wake(ip).await {
        Ok(remote) => wake_network(ip, remote, report, None).await,
        Err(error) => Ok(format!("{report} Pinned network verification unavailable: {error} Wake not confirmed.")),
    }
}

// One bounded, authenticated network recheck after a transport wake attempt.
/// Explicit Flipper action for the registered Capsule 3 Laser.
pub async fn wake_flipper(ip: Ipv4Addr, port: String, app_restore: Option<crate::flipper::AppRestore>) -> KeyResult {
    require_pinned_identity(ip)?;
    match try_ping_flipper_wake(ip, port.clone(), app_restore.clone()).await {
        Ok(result) => result,
        Err(reason) => match retry_before_power(|| connect_power(ip)).await {
            Ok(remote) => wake_flipper_on(ip, remote, port, app_restore).await,
            Err(error) => Err(format!("{reason} Network power check unavailable: {error}")),
        },
    }
}

async fn attached_flipper(configured: &str) -> Option<String> {
    let ports = crate::flipper::available_ports().await;
    crate::flipper::select_port(&ports, configured).map(str::to_owned)
}

fn flipper_standby(remote: &AndroidTvRemote) -> bool {
    remote.is_connected() && remote.is_certificate_pinned() && !remote.powered_on()
}

async fn wake_preferred(ip: Ipv4Addr, session: &mut Option<AndroidTvRemote>, report: String, config: &crate::config::Config) -> KeyResult {
    if session.as_ref().is_some_and(flipper_standby) {
        if let Some(port) = attached_flipper(&config.flipper_port).await {
            let remote = session.take().expect("checked standby session");
            return wake_flipper_on(ip, remote, port, config.flipper_app_restore()).await;
        }
    }
    wake_on_session(ip, session, report).await
}

async fn wake_flipper_on(ip: Ipv4Addr, remote: AndroidTvRemote, port: String, app_restore: Option<crate::flipper::AppRestore>) -> KeyResult {
    if !flipper_standby(&remote) {
        close(remote).await;
        return Err("Flipper wake requires confirmed standby. No IR command sent.".into());
    }
    let (remote, result) = tokio::task::spawn_blocking(move || {
        let result = crate::flipper::transmit_power(&port, app_restore, || flipper_standby(&remote));
        (remote, result)
    }).await.map_err(|error| format!("Flipper wake worker stopped: {error}"))?;
    close(remote).await;
    verify_flipper_wake(ip, "", result).await
}

async fn require_unanswered_ping(ip: Ipv4Addr) -> Result<(), String> {
    let mut ping = tokio::process::Command::new("ping");
    ping.args(["-n", "-c", "1", "-W", "1", &ip.to_string()])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    let status = timeout(Duration::from_secs(2), ping.status()).await
        .map_err(|_| "Ping process timed out; no Flipper IR sent.")?
        .map_err(|error| format!("Ping check unavailable; no Flipper IR sent: {error}"))?;
    check_unanswered_ping(status.code())
}

fn check_unanswered_ping(code: Option<i32>) -> Result<(), String> {
    match code {
        Some(1) => Ok(()),
        Some(0) => Err("Projector answered ping; no Flipper IR sent.".into()),
        _ => Err("Ping did not complete successfully; no Flipper IR sent.".into()),
    }
}

// Outer error means the ping declined the IR path. Once selected, the
// inner result ends this action, including an uncertain transmission.
async fn try_ping_flipper_wake(ip: Ipv4Addr, port: String, app_restore: Option<crate::flipper::AppRestore>) -> Result<KeyResult, String> {
    require_unanswered_ping(ip).await?;
    const BASIS: &str = "Standby assumed from no ping reply. ";
    let result = tokio::task::spawn_blocking(move || crate::flipper::transmit_power(&port, app_restore, || true)).await;
    Ok(match result {
        Ok(result) => verify_flipper_wake(ip, BASIS, result).await,
        Err(error) => Err(format!("{BASIS}Flipper wake worker stopped: {error}")),
    })
}

async fn verify_flipper_wake(ip: Ipv4Addr, basis: &str, result: Result<String, String>) -> KeyResult {
    let report = match result {
        Ok(message) => format!("{basis}{message}"),
        Err(error) => format!("{basis}{error}"),
    };
    match recheck_wake(ip).await {
        Ok(fresh) => {
            let on = fresh.is_connected().then(|| fresh.powered_on());
            close(fresh).await;
            Ok(match on {
                Some(true) => format!("{report} Network remote reports power on."),
                Some(false) => format!("{report} Fresh network check reports standby. Wake not confirmed."),
                None => format!("{report} Fresh network check disconnected. Wake not confirmed."),
            })
        }
        Err(error) => Err(format!("{report} Wake not confirmed: {error}")),
    }
}

async fn recheck_wake(ip: Ipv4Addr) -> Result<AndroidTvRemote, String> {
    tokio::time::sleep(Duration::from_millis(500)).await;
    connect_power(ip).await
}

// The observed projector wake trigger is BACK. Do not send it to an
// already awake or unknown-state device: it is also a navigation key.
fn projector_wake_key(power: Option<bool>) -> Option<AndroidTvKeyCode> {
    (power == Some(false)).then(|| Key::Back.code())
}

// Wake uses exactly the same queue transmission/retry path as a normal Back
// press, with the additional pinned-standby guard on every send attempt.
async fn wake_on_session(ip: Ipv4Addr, session: &mut Option<AndroidTvRemote>, mut report: String) -> KeyResult {
    let result = transmit_key(ip, session, Key::Back, Instant::now(), true).await;
    if result.is_ok() {
        if let Some(remote) = session.as_ref() {
            let mut events = remote.subscribe();
            let observed = timeout(Duration::from_secs(3), async {
                loop {
                    if !remote.is_connected() { break false; }
                    if remote.powered_on() { break true; }
                    match events.recv().await {
                        Ok(AndroidTvRemoteEvent::PowerChanged { powered_on: true }) => break true,
                        Ok(AndroidTvRemoteEvent::Disconnected { .. }) | Err(_) => break false,
                        _ => {}
                    }
                }
            }).await.unwrap_or(false);
            if observed {
                return Ok(format!("{report} BACK (key 4) sent; network remote reports power on."));
            }
        }
    }
    // Verify only; never repeat a flushed or ambiguously written BACK.
    if let Some(remote) = session.take() { close(remote).await; }
    match connect_power(ip).await {
        Ok(fresh) => {
            let on = fresh.is_connected().then(|| fresh.powered_on());
            close(fresh).await;
            if on == Some(true) {
                return Ok(format!("{report} Subsequent authenticated check reports power on; BACK not repeated."));
            }
            report.push_str(if on == Some(false) { " Fresh check reports standby." } else { " Fresh check disconnected; power unknown." });
        }
        Err(error) => report.push_str(&format!(" Fresh network verification unavailable: {error}")),
    }
    match result {
        Ok(_) => Ok(format!("{report} BACK (key 4) sent once; wake not confirmed.")),
        Err(error) => Err(format!("{report} {error} Wake not confirmed.")),
    }
}

async fn wake_network(ip: Ipv4Addr, remote: AndroidTvRemote, report: String, flipper_config: Option<&crate::config::Config>) -> KeyResult {
    // All callers already use the settled pinned power connection.
    if remote.is_connected() && remote.powered_on() {
        close(remote).await;
        return Ok(format!("{report} Network remote reports power on; no key sent."));
    }
    let mut session = Some(remote);
    let result = match flipper_config {
        Some(config) => wake_preferred(ip, &mut session, report, config).await,
        None => wake_on_session(ip, &mut session, report).await,
    };
    if let Some(remote) = session { close(remote).await; }
    result
}

/// Send a magic packet directly, without opening a Remote v2 session.
pub async fn magic_packet(ip: Option<Ipv4Addr>, mac: Option<Mac>, broadcast: Ipv4Addr) -> Result<String, String> {
    let (mac, plan) = match (mac, ip) {
        (Some(mac), Some(ip)) => (mac, neighbor::manual_target(ip, broadcast).await?),
        (Some(mac), None) => {
            let endpoints = wol::WAKE_PORTS.into_iter().map(|port| std::net::SocketAddrV4::new(broadcast, port)).collect();
            return wol::wake_endpoints(mac, endpoints, None).await;
        }
        (None, Some(ip)) => {
            let (_, pin) = load_identity(ip)?;
            let pin = pin.ok_or("Pair again to enable automatic MAC learning.")?;
            neighbor::target(ip, &pin, broadcast).await?
        }
        (None, None) => return Err("Configure a projector IP or a manual Wi-Fi MAC first.".into()),
    };
    let result = wol::wake_endpoints(mac, plan.endpoints, Some(plan.source)).await;
    let context = format!(" Interface: {}.{}", plan.interface, if plan.rejected.is_empty() { String::new() } else { format!(" Skipped routes: {}", plan.rejected.join("; ")) });
    result.map(|report| report + &context).map_err(|error| error + &context)
}

#[cfg(test)]
mod tests {
    #[test]
    fn timer_arming_requires_confirmed_power_on() {
        assert!(super::require_timer_power(Some(true)).is_ok());
        assert!(super::require_timer_power(Some(false)).is_err());
        assert!(super::require_timer_power(None).is_err());
    }

    use super::*;
    #[tokio::test]
    async fn key_queue_is_bounded_and_preserves_explicit_order() {
        let (commands, mut queue) = mpsc::channel(KEY_QUEUE_LIMIT);
        let (cancel, cancelled) = watch::channel(false);
        let session = KeySession { commands, cancel, stopped: None };
        let mut replies = Vec::new();
        for index in 0..KEY_QUEUE_LIMIT {
            replies.push(session.enqueue(if index % 2 == 0 { Key::Up } else { Key::Down }).unwrap());
        }
        assert!(session.enqueue(Key::Select).is_err());
        let QueuedCommand::Key(first) = queue.try_recv().unwrap() else { panic!("expected key"); };
        assert!(matches!(first.key, Key::Up));
        let QueuedCommand::Key(second) = queue.try_recv().unwrap() else { panic!("expected key"); };
        assert!(matches!(second.key, Key::Down));
        let _ = first.reply.send(Err("first key failed".into()));
        let _ = second.reply.send(Ok("second key sent".into()));
        assert!(replies.remove(0).await.unwrap().is_err());
        assert!(replies.remove(0).await.unwrap().is_ok());
        assert!(matches!(queue.try_recv().unwrap(), QueuedCommand::Key(QueuedKey { key: Key::Up, .. })));
        drop(queue);
        assert!(replies.pop().unwrap().await.is_err());
        drop(session);
        assert!(*cancelled.borrow());
    }
    #[tokio::test]
    async fn power_uses_same_ordered_popup_command_queue_as_back() {
        let (commands, mut queue) = mpsc::channel(KEY_QUEUE_LIMIT);
        let (cancel, _) = watch::channel(false);
        let session = KeySession { commands, cancel, stopped: None };
        let _back = session.enqueue(Key::Back).unwrap();
        let _power = session.enqueue_power(crate::config::Config::default()).unwrap();
        assert!(matches!(queue.try_recv().unwrap(), QueuedCommand::Key(QueuedKey { key: Key::Back, .. })));
        assert!(matches!(queue.try_recv().unwrap(), QueuedCommand::Power { .. }));
    }

    #[test]
    fn only_a_completed_ping_with_no_reply_authorizes_the_manual_flipper_fallback() {
        assert!(check_unanswered_ping(Some(1)).is_ok());
        assert!(check_unanswered_ping(Some(0)).unwrap_err().contains("answered ping"));
        for code in [Some(2), None] {
            assert!(check_unanswered_ping(code).unwrap_err().contains("no Flipper IR sent"));
        }
    }

    #[test]
    fn missing_bluetooth_record_preserves_diagnostics_and_unknown_wake() {
        let context = "Network power unknown. Bluetooth wake unavailable: no paired record.";
        let report = describe_magic_fallback(context.into(), Ok("Magic packet sent.".into())).unwrap();
        assert!(report.contains(context));
        assert!(report.contains("Wake not confirmed."));
        let error = describe_magic_fallback(context.into(), Err("No eligible MAC.".into())).unwrap_err();
        assert!(error.contains(context));
        assert!(error.contains("No eligible MAC."));
        assert!(error.contains("Wake not confirmed."));
    }

    #[test]
    fn only_actual_interruption_changes_need_restoration() {
        assert!(!CallChanges::default().needs_restore());
        assert!(!CallChanges { pin_digest: Some([1; 32]), ..CallChanges::default() }.needs_restore());
        assert!(CallChanges { pause_sent: true, ..CallChanges::default() }.needs_restore());
        assert!(CallChanges { muted: true, ..CallChanges::default() }.needs_restore());
    }

    #[test]
    fn timer_rejects_changed_projector_pin() {
        let expected = pin_digest(b"original certificate");
        assert!(check_standby_pin(b"original certificate", Some(expected)).is_ok());
        assert!(check_standby_pin(b"different certificate", Some(expected)).is_err());
        assert!(check_standby_pin(b"different certificate", None).is_ok());
    }

    #[tokio::test]
    async fn power_connection_retries_only_before_command() {
        use std::{cell::Cell, future::ready};
        let count = Cell::new(0);
        let recovered = retry_before_power(|| {
            count.set(count.get() + 1);
            ready(if count.get() == 1 { Err("cold connection failed".into()) } else { Ok(42) })
        }).await;
        assert_eq!(recovered.unwrap(), 42);
        assert_eq!(count.get(), 2);
        count.set(0);
        let error = retry_before_power(|| {
            count.set(count.get() + 1);
            ready(Err::<(), _>(format!("failure {}", count.get())))
        }).await.unwrap_err();
        assert_eq!(count.get(), 2);
        assert!(error.contains("failure 1") && error.contains("failure 2"));
        count.set(0);
        assert_eq!(retry_before_power(|| {
            count.set(count.get() + 1);
            ready(Ok(42))
        }).await.unwrap(), 42);
        assert_eq!(count.get(), 1);
    }

    #[test]
    fn standby_retry_requires_fresh_positive_power_and_successful_send() {
        assert!(retry_standby(1, true, Some(true)));
        for state in [Some(false), None] {
            assert!(!retry_standby(1, true, state));
        }
        assert!(!retry_standby(1, false, Some(true)));
        assert!(!retry_standby(2, true, Some(true)));
    }
    #[test]
    fn identity_framing_roundtrip() {
        let bytes = encode_identity(b"certificate", b"key").unwrap();
        assert_eq!(split_identity(&bytes).unwrap(), (&b"certificate"[..], &b"key"[..]));
        assert!(split_identity(b"bad").is_err());
        assert!(split_identity(&[0,0,0,0,1]).is_err());
        assert!(split_identity(&[0,0,0,9,1,2]).is_err());
        assert!(encode_identity(b"", b"key").is_err());
    }
    #[test]
    fn bound_identity_preserves_legacy_and_rejects_truncation() {
        let old = encode_identity(b"cert", b"key").unwrap();
        assert_eq!(split_bound(&old).unwrap(), (None, old.as_slice()));
        let bound = encode_bound(b"cert", b"key", b"server").unwrap();
        let (pin, identity) = split_bound(&bound).unwrap();
        assert_eq!(pin, Some(&b"server"[..]));
        assert_eq!(split_identity(identity).unwrap(), (&b"cert"[..], &b"key"[..]));
        assert!(split_bound(b"NEB2").is_err());
        assert!(split_bound(b"NEB2\0\0\0\x06abc").is_err());
    }
    #[test]
    fn pairing_code_is_exact_hex() {
        assert!(valid_code("aB012f"));
        for code in ["12345", "1234567", "12zz56", " 12345"] { assert!(!valid_code(code)); }
    }
    #[test]
    fn projector_wake_uses_back_only_when_standby_is_reported() {
        assert_eq!(projector_wake_key(Some(false)), Some(AndroidTvKeyCode::BACK));
        assert_eq!(projector_wake_key(Some(false)).unwrap().raw(), 4);
        assert_eq!(projector_wake_key(Some(true)), None);
        assert_eq!(projector_wake_key(None), None);
    }
    #[tokio::test]
    async fn call_mute_waits_for_late_volume_state() {
        use std::cell::Cell;
        use chromiacast::android_tv::AndroidTvVolume;
        let (sender, mut events) = tokio::sync::broadcast::channel(4);
        let current = Cell::new(None);
        let (_, muted) = tokio::join!(async {
            tokio::task::yield_now().await;
            current.set(Some(false));
            sender.send(AndroidTvRemoteEvent::VolumeChanged(AndroidTvVolume {
                level: 5, maximum: 10, muted: false,
            })).unwrap();
        }, wait_for_mute_state(&mut events, || current.get()));
        assert_eq!(muted, Some(false));
    }

    #[tokio::test]
    async fn call_mute_aborts_wait_when_projector_enters_standby() {
        let (sender, mut events) = tokio::sync::broadcast::channel(4);
        sender.send(AndroidTvRemoteEvent::PowerChanged { powered_on: false }).unwrap();
        assert_eq!(wait_for_mute_state(&mut events, || None).await, None);
    }

    #[test]
    fn only_definitely_unsent_keys_can_be_retried() {
        assert!(can_retry_key(&AndroidTvError::KeyNotSent));
        assert!(!can_retry_key(&AndroidTvError::ConnectionClosed));
        assert!(!can_retry_key(&AndroidTvError::TimedOut("key injection")));
        assert!(!can_retry_key(&AndroidTvError::UnsupportedFeature("key injection")));
    }

    #[test]
    fn projector_and_program_keys_use_documented_android_codes() {
        for (key, code) in [(Key::ChannelUp, 166),
            (Key::ChannelDown, 167), (Key::Input, 178)] {
            assert_eq!(key.code().raw(), code);
        }
    }

    #[test]
    fn ordinary_keys_are_not_power_toggles() {
        for key in [Key::Up, Key::Down, Key::Left, Key::Right, Key::Select, Key::Back,
            Key::Home, Key::Settings, Key::VolumeUp, Key::VolumeDown, Key::Mute,
            Key::ChannelUp, Key::ChannelDown, Key::Pause, Key::PlayPause, Key::Previous, Key::Next, Key::Input] {
            assert_ne!(key.code(), AndroidTvKeyCode::POWER);
        }
        assert_eq!(Key::Pause.code().raw(), 127);
        assert_ne!(Key::Pause.code(), Key::PlayPause.code());
    }
}
