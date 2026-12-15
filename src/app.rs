//! COSMIC popup. Network work is performed by bounded asynchronous tasks.
use cosmic::{iced::{Length, Limits, window::Id, platform_specific::shell::wayland::commands::popup::{destroy_popup, get_popup}}, prelude::*, widget};
use cosmic_ext_nebula_applet::{bluetooth, config::{Config, local_ip}, discovery, remote::{self, Key, Pairing}, wol::Mac};
use cosmic_ext_cast_applet::{CastSession, ReceiverInfo};
use std::{net::Ipv4Addr, sync::Arc, time::{Duration, Instant}};

// Both libcosmic autosize and the Wayland positioner need matching limits.
const POPUP_WIDTH: f32 = 408.0;
// Match the existing remote geometry, including theme-dependent spacing.
// A single viewport is shared by the remote, settings and authentication.
const POPUP_HEIGHT: f32 = 840.0;
const POPUP_PADDING: u16 = 12;
// libcosmic's vertical scrollbar overlays the rightmost 8 logical pixels.
// Reserve the same gutter on both sides, even when it is hidden.
const SCROLL_GUTTER: u16 = 16;

async fn start_cast(
    cast: &CastSession,
    receiver: ReceiverInfo,
    discover: impl Future<Output = Result<Vec<ReceiverInfo>, String>>,
) -> (Result<(), String>, Option<Vec<ReceiverInfo>>) {
    let result = cast.start(&receiver.id).await;
    if !matches!(result, Err(zbus::fdo::Error::InvalidArgs(_))) {
        return (result.map(|_| ()).map_err(|error| error.to_string()), None);
    }

    // Only an expired or missing discovery entry can be retried before capture starts.
    let receivers = match discover.await {
        Ok(receivers) => receivers,
        Err(error) => return (Err(error), None),
    };
    let result = if receivers.iter().any(|entry| entry.id == receiver.id && entry.address == receiver.address) {
        cast.start(&receiver.id).await.map(|_| ()).map_err(|error| error.to_string())
    } else {
        Err("The selected receiver changed address or is no longer available.".into())
    };
    (result, Some(receivers))
}

fn popup_limits() -> Limits {
    Limits::NONE.min_width(POPUP_WIDTH).max_width(POPUP_WIDTH)
        .min_height(POPUP_HEIGHT).max_height(POPUP_HEIGHT)
}

fn inset<'a>(content: impl Into<Element<'a, Message>>) -> widget::Container<'a, Message, cosmic::Theme, cosmic::Renderer> {
    widget::container(content).width(Length::Fill).padding([0, SCROLL_GUTTER])
}

fn settings_scroll<'a>(content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    widget::scrollable(widget::container(content).width(Length::Fill)
        .padding([8, SCROLL_GUTTER]))
        .width(Length::Fill).height(Length::Fill).into()
}

const SLEEP_MINUTES: [u64; 6] = [15, 30, 45, 60, 90, 120];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NotebookAction {
    #[default]
    KeepOn,
    Suspend,
    Shutdown,
}

impl NotebookAction {
    fn method(self) -> Option<&'static str> {
        match self {
            Self::KeepOn => None,
            Self::Suspend => Some("Suspend"),
            Self::Shutdown => Some("PowerOff"),
        }
    }

    fn label(self, german: bool) -> &'static str {
        match (self, german) {
            (Self::KeepOn, false) => "Keep on",
            (Self::Suspend, false) => "Suspend",
            (Self::Shutdown, false) => "Shut down",
            (Self::KeepOn, true) => "Anlassen",
            (Self::Suspend, true) => "Standby",
            (Self::Shutdown, true) => "Ausschalten",
        }
    }
}

// Use the existing D-Bus dependency and normal logind authorization. Never
// elevate privileges, force power changes, prompt unattended, or retry.
async fn request_notebook_action(action: NotebookAction) -> Result<(), String> {
    let Some(method) = action.method() else { return Ok(()); };
    tokio::time::timeout(Duration::from_secs(30), async {
        let connection = zbus::Connection::system().await.map_err(|e| e.to_string())?;
        let manager = zbus::Proxy::new(&connection, "org.freedesktop.login1",
            "/org/freedesktop/login1", "org.freedesktop.login1.Manager")
            .await.map_err(|e| e.to_string())?;
        let result: () = manager.call(method, &(false,)).await.map_err(|e| e.to_string())?;
        Ok(result)
    }).await.map_err(|_| "Notebook power request timed out; outcome unknown, not retried.".to_owned())?
}

// The projector future must resolve to confirmed standby before the host
// request is even constructed. Inject the request in tests; no live power
// operations are ever performed by the test suite.
async fn finish_sleep_timer<P, F>(projector: P, action: NotebookAction,
    request: impl FnOnce(NotebookAction) -> F) -> Result<String, String>
where
    P: std::future::Future<Output = Result<String, String>>,
    F: std::future::Future<Output = Result<(), String>>,
{
    let report = projector.await.map_err(|error| {
        if action == NotebookAction::KeepOn { error }
        else { format!("{error} Notebook power action skipped: projector standby not confirmed.") }
    })?;
    if action == NotebookAction::KeepOn { return Ok(report); }
    match request(action).await {
        Ok(()) => Ok(format!("{report} Notebook {} requested via logind.", action.label(false))),
        Err(error) => Err(format!("{report} Notebook power request failed or unconfirmed: {error}")),
    }
}

#[derive(Clone, Copy)]
struct SleepTimer {
    generation: u64,
    deadline: Instant,
    ip: Ipv4Addr,
    pin: [u8; 32],
    notebook_action: NotebookAction,
}

impl SleepTimer {
    fn remaining(self, now: Instant) -> Duration {
        self.deadline.saturating_duration_since(now)
    }

    fn countdown(self, now: Instant) -> String {
        let remaining = self.remaining(now);
        // Round up so an active timer never displays zero before its deadline.
        let left = remaining.as_secs() + u64::from(remaining.subsec_nanos() != 0);
        format!("Standby in {:02}:{:02}:{:02}", left / 3600, (left / 60) % 60, left % 60)
    }

    fn accepts(self, generation: u64) -> bool {
        self.generation == generation
    }
}

// One outstanding tick per active generation. Stale ticks cannot execute
// a replaced or cancelled timer, even after the popup has closed.
fn timer_tick(generation: u64) -> AppTask {
    Task::perform(async { tokio::time::sleep(Duration::from_secs(1)).await },
        move |_| cosmic::Action::App(Message::TimerTick(generation)))
}

pub struct App {
    core: cosmic::Core,
    popup: Option<Id>,
    config: Config,
    draft: Config,
    settings_error: Option<String>,
    settings: bool,
    timer_menu: bool,
    sleep_timer: Option<SleepTimer>,
    timer_generation: u64,
    timer_start_failed: bool,
    timer_notebook_action: NotebookAction,
    section: Section,
    bluetooth_preview: Option<Mac>,
    flipper_ports: Vec<String>,
    busy: bool,
    key_session: Option<remote::KeySession>,
    key_generation: u64,
    pending_keys: usize,
    status: String,
    last_wake: Option<String>,
    last_power: Option<String>,
    last_key_failure: Option<String>,
    setup_feedback: Option<String>,
    input_menu_open: bool,
    cast_view_open: bool,
    cast: Arc<CastSession>,
    cast_pending: bool,
    cast_receivers: Vec<ReceiverInfo>,
    cast_error: Option<String>,
    candidates: Vec<Ipv4Addr>,
    bluetooth_candidates: Vec<bluetooth::Candidate>,
    pairing: Option<Pairing>,
    pin: String,
    german: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Section { Connection, Calls, Advanced, Diagnostics }

/// Only preview the previously saved paired device; never auto-select a new one.
fn preview_bluetooth(candidates: &[bluetooth::Candidate], saved: Option<Mac>) -> Option<Mac> {
    saved.filter(|mac| candidates.iter().any(|d| d.mac == *mac && d.paired))
}

#[derive(Clone)]
pub enum Message {
    Toggle, Closed(Id), Settings, Ip(String), WifiMac(String), Broadcast(String), BluetoothMac(String),
    ToggleCalls, ToggleCallMute, ToggleCallPause, ToggleOutgoingCalls, InterruptNow,
    TimerMenu, TimerSet(u64), TimerOff, TimerTick(u64), TimerNotebookAction(NotebookAction),
    TimerVerified(Id, Ipv4Addr, u64, NotebookAction, Result<[u8; 32], String>),
    Section(Section), CopyDiagnostics, Discover, Discovered(Result<Vec<Ipv4Addr>, String>), Select(Ipv4Addr),
    Power, PowerDone((bool, Result<String, String>)), Status, Key(Key), KeyDone(u64, Result<String, String>), KeySessionEnded(u64), ProbeBluetooth, Done(Result<String, String>),
    DiscoverBluetooth, BluetoothDiscovered(Result<Vec<bluetooth::Candidate>, String>), SelectBluetooth(Mac),
    SaveBluetooth, OpenBluetoothSettings, FlipperPort(String), ScanFlipper, FlipperScanned(Id, Vec<String>), WakeFlipper,
    InputMenu, CloseInputMenu, OpenCast, CloseCast, DiscoverCast, CastDiscovered(Result<Vec<ReceiverInfo>, String>),
    StartCast(String), CastStarted(Result<(), String>, Option<Vec<ReceiverInfo>>), StopCast, CastTick,
    Pair, PairStarted(Result<Pairing, String>), PairFinished(Result<String, String>), Pin(String), ConfirmPair, CancelPair, Forget,
}

// Do not expose PINs or pairing identities through UI debug logging.
impl std::fmt::Debug for Message {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("NebulaMessage(<redacted>)")
    }
}

type AppTask = Task<cosmic::Action<Message>>;

fn german_locale() -> bool {
    ["LC_ALL", "LC_MESSAGES", "LANG"].into_iter()
        .filter_map(|key| std::env::var(key).ok())
        .find(|value| !value.is_empty())
        .is_some_and(|locale| locale.starts_with("de"))
}

// Copy only the report fields, not settings, pairing material or raw notifications.
fn format_diagnostics(fields: &[(&str, &str)], empty: &str) -> String {
    fields.iter().map(|(label, value)| {
        let value = if value.is_empty() { empty } else { value };
        format!("{label}:\n{value}")
    }).collect::<Vec<_>>().join("\n\n")
}

impl App {
    fn tr(&self, en: &'static str, de: &'static str) -> &'static str {
        if self.german { de } else { en }
    }

    fn button<'a>(&self, label: &'static str, message: Message, enabled: bool) -> Element<'a, Message> {
        let button = widget::button::standard(label);
        if enabled { button.on_press(message).into() } else { button.into() }
    }

    fn cancel_pairing(&mut self) {
        self.pairing = None;
        self.pin.clear();
    }

    fn persist_settings(&mut self, normalize: bool) -> bool {
        match self.draft.save() {
            Ok(config) => {
                if self.config.ip != config.ip { self.sleep_timer = None; }
                self.config = config.clone();
                if normalize { self.draft = config; }
                self.settings_error = None;
                true
            }
            Err(error) => {
                self.settings_error = Some(format!("Settings not saved: {error}. Last saved settings remain active."));
                false
            }
        }
    }

    fn begin_registration(&mut self, ip: Ipv4Addr) -> AppTask {
        self.sleep_timer = None;
        self.settings = true;
        self.section = Section::Connection;
        self.busy = true;
        self.status = "Requesting the Android TV remote registration code…".into();
        self.setup_feedback = Some(self.status.clone());
        Task::perform(remote::begin_pair(ip), |result| cosmic::Action::App(Message::PairStarted(result)))
    }

    fn discover_network(&mut self) -> AppTask {
        self.busy = true;
        self.candidates.clear();
        self.status = "Looking for local Android TV Remote v2 services…".into();
        self.setup_feedback = Some(self.status.clone());
        Task::perform(discovery::discover(), |result| cosmic::Action::App(Message::Discovered(result)))
    }

    fn network_pair_view(&self) -> widget::Column<'_, Message, cosmic::Theme, cosmic::Renderer> {
        widget::Column::new().spacing(14)
            .push(widget::text::title3(self.tr("Register remote", "Fernbedienung registrieren")))
            .push(widget::text::body(self.tr("Enter the six hexadecimal digits shown on your projector.", "Sechs Hex-Zeichen vom Projektor eingeben.")))
            .push(widget::text::caption(self.config.ip.as_str()))
            .push(widget::text_input("ABC123", &self.pin).on_input(Message::Pin))
            .push(widget::button::suggested(self.tr("Register", "Registrieren"))
                .on_press_maybe((!self.busy && remote::valid_code(&self.pin)).then_some(Message::ConfirmPair)))
            .push(self.button(self.tr("Cancel", "Abbrechen"), Message::CancelPair, !self.busy))
    }

    fn operation(&mut self, future: impl std::future::Future<Output = Result<String, String>> + Send + 'static) -> AppTask {
        self.busy = true;
        self.status = self.tr("Working…", "Vorgang läuft…").into();
        Task::perform(future, |result| cosmic::Action::App(Message::Done(result)))
    }

    fn ip(&self) -> Result<Ipv4Addr, String> {
        local_ip(&self.config.ip)
    }

    fn fail(&mut self, error: String) -> AppTask {
        self.status = error;
        Task::none()
    }

    fn take_keys(&mut self) -> Option<remote::KeySession> {
        if self.pending_keys > 0 {
            self.last_key_failure = Some("Remote closed; pending key delivery cancelled or unconfirmed.".into());
        }
        self.key_generation = self.key_generation.wrapping_add(1);
        self.pending_keys = 0;
        self.key_session.take()
    }

    fn stop_keys(&mut self) {
        drop(self.take_keys());
    }

    fn start_keys(&mut self, ip: Ipv4Addr) -> AppTask {
        if self.key_session.is_some() { return Task::none(); }
        let (session, worker) = remote::KeySession::new(ip);
        self.key_session = Some(session);
        let generation = self.key_generation;
        Task::perform(worker, move |_| cosmic::Action::App(Message::KeySessionEnded(generation)))
    }

    fn prepare_remote(&mut self) -> AppTask {
        if self.settings || self.timer_menu || self.cast_view_open || self.busy || self.pairing.is_some() || self.popup.is_none() {
            return Task::none();
        }
        match self.ip() {
            Ok(ip) if remote::has_identity(ip) => self.start_keys(ip),
            _ => Task::none(),
        }
    }

    fn queue_key(&mut self, ip: Ipv4Addr, key: Key) -> AppTask {
        let mut tasks = vec![self.start_keys(ip)];
        if let Some(session) = self.key_session.as_ref() {
            match session.enqueue(key) {
                Ok(reply) => {
                    self.pending_keys += 1;
                    let generation = self.key_generation;
                    tasks.push(Task::perform(async move {
                        reply.await.unwrap_or_else(|_| Err("Remote session ended; key outcome may be unknown.".into()))
                    }, move |result| cosmic::Action::App(Message::KeyDone(generation, result))));
                }
                Err(error) => self.last_key_failure = Some(error),
            }
        }
        Task::batch(tasks)
    }

    fn remote_view(&self) -> widget::Column<'static, Message, cosmic::Theme, cosmic::Renderer> {
        let available = !self.busy && self.pairing.is_none();
        let paired = self.ip().is_ok_and(remote::has_identity);
        crate::remote_ui::view(available, self.pending_keys == 0, paired, Mac::parse(&self.config.bluetooth_mac).is_ok() || !self.config.wifi_mac.is_empty() || paired, self.ip().is_ok(), self.german, self.pending_keys, self.sleep_timer.map(|timer| timer.countdown(Instant::now())), self.input_menu_open)
    }

    fn discover_cast(&mut self) -> AppTask {
        if self.cast_pending || self.cast.status().active() {
            return Task::none();
        }
        self.cast_pending = true;
        self.cast_error = None;
        self.cast_receivers.clear();
        let cast = self.cast.clone();
        Task::perform(async move { cast.discover().await }, |result| {
            cosmic::Action::App(Message::CastDiscovered(result))
        })
    }

    fn cast_view(&self) -> Element<'_, Message> {
        let status = self.cast.status();
        let active = status.active();
        let mut controls = widget::Column::new().spacing(8).width(Length::Fill);
        if !status.message.is_empty() {
            controls = controls.push(widget::text::body(status.message));
        }
        if let Some(error) = &self.cast_error {
            controls = controls.push(widget::text::caption(error.as_str()));
        }
        if active {
            controls = controls.push(self.button(
                self.tr("Stop casting", "Übertragung beenden"),
                Message::StopCast,
                status.state != "stopping",
            ));
        } else {
            let label = if self.cast_pending {
                self.tr("Please wait…", "Bitte warten…")
            } else {
                self.tr("Find receivers", "Empfänger suchen")
            };
            controls = controls.push(self.button(label, Message::DiscoverCast, !self.cast_pending));
            let theme = cosmic::theme::active();
            let padding = [theme.cosmic().space_xxs(), theme.cosmic().space_s()];
            for receiver in &self.cast_receivers {
                controls = controls.push(
                    widget::button::standard(format!("{}\n({})", receiver.name, receiver.address))
                        .width(Length::Fill)
                        .height(Length::Shrink)
                        .padding(padding)
                        .on_press_maybe((!self.cast_pending).then(|| Message::StartCast(receiver.id.clone()))),
                );
            }
        }
        widget::Column::new().spacing(8).width(Length::Fill).height(Length::Fill)
            .push(inset(self.button(self.tr("Back to remote", "Zurück zur Fernbedienung"), Message::CloseCast, true)))
            .push(settings_scroll(controls))
            .into()
    }

    fn timer_view(&self) -> widget::Column<'_, Message, cosmic::Theme, cosmic::Renderer> {
        let available = !self.busy && self.pairing.is_none();
        let paired = self.ip().is_ok_and(remote::has_identity);
        let status = match self.sleep_timer {
            Some(timer) => timer.countdown(Instant::now()),
            None => self.tr("Timer off", "Timer aus").to_owned(),
        };
        let mut content = widget::Column::new().spacing(12).width(Length::Fill)
            .push(widget::text::title3(self.tr("Sleep timer", "Ausschalttimer")))
            .push(widget::text::body(status));
        if let Some(timer) = self.sleep_timer {
            content = content.push(widget::text::caption(format!("{} {}",
                self.tr("Armed notebook action:", "Geplante Notebook-Aktion:"),
                timer.notebook_action.label(self.german))));
        }
        let mut actions = widget::Row::new().spacing(6).width(Length::Fill);
        for action in [NotebookAction::KeepOn, NotebookAction::Suspend, NotebookAction::Shutdown] {
            let label = action.label(self.german);
            let button = if self.timer_notebook_action == action {
                widget::button::suggested(label)
            } else {
                widget::button::standard(label)
            };
            actions = actions.push(button.width(Length::Fill)
                .on_press_maybe(available.then_some(Message::TimerNotebookAction(action))));
        }
        content = content
            .push(widget::text::heading(self.tr("Notebook after projector standby", "Notebook nach Projektor-Standby")))
            .push(actions)
            .push(widget::text::caption(self.tr(
                "Choose the action, then a duration to start or replace the timer. The notebook action runs only after confirmed projector standby.",
                "Aktion und danach Dauer wählen, um den Timer zu starten oder zu ersetzen. Die Notebook-Aktion erfolgt nur nach bestätigtem Projektor-Standby.")))
            .push(widget::text::caption(self.tr("Put the projector in standby after:", "Projektor in den Standby versetzen nach:")));
        for minutes in SLEEP_MINUTES {
            content = content.push(widget::button::standard(format!("{minutes} min"))
                .width(Length::Fill)
                .on_press_maybe((available && paired).then_some(Message::TimerSet(minutes))));
        }
        content = content.push(widget::button::standard(self.tr("Cancel timer", "Timer abbrechen"))
            .width(Length::Fill).on_press_maybe((available && self.sleep_timer.is_some()).then_some(Message::TimerOff)))
            .push(widget::text::caption(self.tr("The projector must report power on when you set the timer. The applet must remain running.",
                "Beim Einstellen muss der Projektor eingeschaltet sein. Das Applet muss weiterlaufen.")));
        if self.timer_start_failed {
            content = content.push(widget::text::caption(self.tr("Timer not set. See Diag.", "Timer nicht gesetzt. Siehe Diag.")));
        }
        widget::Column::new().spacing(12).width(Length::Fill).height(Length::Fill)
            .push(inset(self.button(self.tr("← Remote", "← Fernbedienung"), Message::TimerMenu, available)))
            .push(inset(widget::divider::horizontal::default()))
            .push(settings_scroll(content))
    }

    fn settings_action<'a>(&self, control: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
        widget::container(control).width(Length::Fill)
            .align_x(cosmic::iced::alignment::Horizontal::Right).into()
    }

    fn settings_view(&self) -> widget::Column<'_, Message, cosmic::Theme, cosmic::Renderer> {
        let available = !self.busy && self.pairing.is_none();
        let tab = |label, section| {
            let b = if self.section == section { widget::button::suggested(label) } else { widget::button::standard(label) };
            b.width(Length::Fill).on_press_maybe(available.then_some(Message::Section(section)))
        };
        let heading = widget::Row::new().spacing(6).width(Length::Fill)
            .push(tab(self.tr("Connect", "Verbind."), Section::Connection))
            .push(tab(self.tr("Calls", "Anrufe"), Section::Calls))
            .push(tab(self.tr("Adv.", "Erw."), Section::Advanced))
            .push(tab("Diag", Section::Diagnostics));
        let content = match self.section {
            Section::Connection => self.connection_view(available),
            Section::Calls => self.calls_view(available),
            Section::Advanced => self.advanced_view(available),
            Section::Diagnostics => self.diagnostics_view(available),
        };
        widget::Column::new().spacing(12).width(Length::Fill).height(Length::Fill)
            .push(inset(widget::Row::new().spacing(8).align_y(cosmic::iced::Alignment::Center)
                .push(widget::text::title3(self.tr("Projector setup", "Projektor einrichten")).width(Length::Fill))
                .push(self.button(self.tr("← Remote", "← Fernbedienung"), Message::Settings, available))))
            .push(inset(heading))
            .push(inset(widget::divider::horizontal::default()))
            .push(settings_scroll(content.width(Length::Fill)))
            .push(inset(widget::divider::horizontal::default()))
            .push(inset(widget::text::caption(self.tr("Valid settings save automatically.", "Gültige Einstellungen werden automatisch gespeichert."))))
    }

    fn connection_view(&self, available: bool) -> widget::Column<'_, Message, cosmic::Theme, cosmic::Renderer> {
        let saved = self.ip().ok();
        let paired = saved.is_some_and(remote::has_identity);
        let mut column = widget::Column::new().spacing(12).width(Length::Fill);
        column = column
            .push_maybe(self.setup_feedback.as_ref().map(|message| widget::text::caption(message.as_str())))
            .push(widget::text::heading(self.tr("1. Network connection", "1. Netzwerkverbindung")))
            .push(widget::text::caption(self.tr("Projector IPv4 address", "IPv4-Adresse des Projektors")))
            .push(widget::text_input("192.168.1.20", &self.draft.ip).width(Length::Fill).on_input(Message::Ip))
            .push(self.settings_action(self.button(self.tr("Find projector on Wi-Fi", "Projektor im WLAN suchen"), Message::Discover, available)));
        if !self.candidates.is_empty() {
            let labels: Vec<String> = self.candidates.iter().map(ToString::to_string).collect();
            let selected = self.candidates.iter().position(|ip| Some(*ip) == saved);
            if available {
                let addresses = self.candidates.clone();
                column = column.push(widget::dropdown(labels, selected, move |index| Message::Select(addresses[index])));
            }
        }
        column = column
            .push(widget::text::caption(if paired { self.tr("Network remote: pairing identity saved", "Netzwerkfernbedienung: Kopplung gespeichert") } else { self.tr("Network remote: not registered", "Netzwerkfernbedienung: nicht registriert") }))
            .push(self.settings_action(widget::button::suggested(self.tr("Register remote", "Fernbedienung registrieren"))
                .on_press_maybe((available && saved.is_some() && !paired).then_some(Message::Pair))))
            .push(widget::divider::horizontal::default())
            .push(widget::text::heading(self.tr("2. Bluetooth (optional)", "2. Bluetooth (optional)")))
            .push(widget::text::caption(self.tr("Pair the projector in COSMIC Bluetooth settings, then choose the existing paired device here. Network registration is separate.", "Projektor in den COSMIC-Bluetooth-Einstellungen koppeln und hier das bereits gekoppelte Gerät auswählen. Netzwerkregistrierung ist unabhängig.")))
            .push(self.settings_action(self.button(self.tr("Open Bluetooth settings", "Bluetooth-Einstellungen öffnen"), Message::OpenBluetoothSettings, available)))
            .push(self.settings_action(self.button(self.tr("Refresh paired devices", "Gekoppelte Geräte aktualisieren"), Message::DiscoverBluetooth, available)));
        if !self.bluetooth_candidates.is_empty() {
            let labels: Vec<String> = self.bluetooth_candidates.iter().map(|candidate| candidate.label()).collect();
            let selected = self.bluetooth_candidates.iter().position(|candidate| Some(candidate.mac) == self.bluetooth_preview);
            if available {
                let addresses: Vec<Mac> = self.bluetooth_candidates.iter().map(|candidate| candidate.mac).collect();
                column = column.push(widget::dropdown(labels, selected, move |index| Message::SelectBluetooth(addresses[index])));
            }
        }
        let target = self.bluetooth_preview;
        if let Some(mac) = target {
            column = column.push(widget::text::caption(format!("{}: {mac}", self.tr("Selected target", "Ausgewähltes Gerät"))));
        }
        if !self.config.bluetooth_mac.is_empty() {
            column = column.push(widget::text::caption(format!("{}: {}", self.tr("Saved Bluetooth target", "Gespeichertes Bluetooth-Gerät"), self.config.bluetooth_mac)));
        }
        column
            .push(widget::button::suggested(self.tr("Use selected paired device", "Gekoppeltes Gerät verwenden"))
                .width(Length::Fill).on_press_maybe((available && target.is_some()).then_some(Message::SaveBluetooth)))
            .push(widget::text::caption(self.tr("Bluetooth is optional and only used for experimental wake. Pairing and connection management belong to COSMIC.", "Bluetooth ist optional und dient nur dem experimentellen Aufwecken. Kopplung und Verbindungsverwaltung erfolgen über COSMIC.")))
    }

    fn calls_view(&self, available: bool) -> widget::Column<'_, Message, cosmic::Theme, cosmic::Renderer> {
        let enabled = available && self.draft.call_enabled;
        widget::Column::new().spacing(12).width(Length::Fill)
            .push(widget::settings::section()
                .title(self.tr("Call interruption", "Anrufunterbrechung"))
                .add(widget::settings::item::builder(self.tr("Enabled", "Aktiviert"))
                    .toggler_maybe(self.draft.call_enabled, available.then_some(|_| Message::ToggleCalls))))
            .push(widget::settings::section()
                .title(self.tr("Incoming calls", "Eingehende Anrufe"))
                .add(widget::settings::item::builder(self.tr("Pause playback", "Wiedergabe pausieren"))
                    .toggler_maybe(self.draft.call_pause, enabled.then_some(|_| Message::ToggleCallPause)))
                .add(widget::settings::item::builder(self.tr("Mute sound", "Ton stummschalten"))
                    .toggler_maybe(self.draft.call_mute, enabled.then_some(|_| Message::ToggleCallMute))))
            .push(widget::settings::section()
                .title(self.tr("Outgoing calls", "Ausgehende Anrufe"))
                .add(widget::settings::item::builder(self.tr("Use incoming call options", "Optionen für eingehende Anrufe verwenden"))
                    .toggler_maybe(self.draft.call_outgoing, enabled.then_some(|_| Message::ToggleOutgoingCalls))))
            .push(widget::text::caption(self.tr("Uses the same pause and mute options. Call-in-progress events do not distinguish outgoing from answered incoming calls.", "Nutzt dieselben Pause- und Stummoptionen. Laufende Anrufe haben keine Richtungsangabe.")))
            .push(widget::text::caption(self.tr("COSMIC Connect: resume manually. Standard KDE Connect: optional restoration via journal events (see README). Never wakes the projector.", "COSMIC Connect: manuell fortsetzen. Standard-KDE-Connect: Wiederherstellung über Journal-Ereignisse (siehe README). Kein Aufwecken.")))
            .push(widget::text::caption(self.tr("View the call monitor and test results in Diag.", "Anrufüberwachung und Testergebnisse unter Diag.")))
            .push(self.settings_action(self.button(self.tr("Test pause and mute", "Pause und Stumm testen"), Message::InterruptNow, available && self.ip().is_ok_and(remote::has_identity))))
    }

    fn selected_flipper(&self) -> Option<&str> {
        if self.draft.flipper_port.trim() != self.config.flipper_port {
            return None;
        }
        cosmic_ext_nebula_applet::flipper::select_port(&self.flipper_ports, &self.config.flipper_port)
    }

    fn scan_flipper(&self) -> AppTask {
        let Some(popup) = self.popup else { return Task::none(); };
        Task::perform(cosmic_ext_nebula_applet::flipper::available_ports(), move |ports| {
            cosmic::Action::App(Message::FlipperScanned(popup, ports))
        })
    }

    fn advanced_view(&self, available: bool) -> widget::Column<'_, Message, cosmic::Theme, cosmic::Renderer> {
        widget::Column::new().spacing(12).width(Length::Fill)
            .push(widget::text::heading(self.tr("Wake-on-WLAN", "Wake-on-WLAN")))
            .push(widget::text::caption(self.tr("Wi-Fi MAC override (blank = automatic)", "WLAN-MAC überschreiben (leer = automatisch)")))
            .push(widget::text_input("Automatic / optional", &self.draft.wifi_mac).width(Length::Fill).on_input(Message::WifiMac))
            .push(widget::text::caption(self.tr("IPv4 broadcast destination", "IPv4-Broadcast-Adresse")))
            .push(widget::text_input("255.255.255.255", &self.draft.broadcast).width(Length::Fill).on_input(Message::Broadcast))
            .push(widget::divider::horizontal::default())
            .push(widget::text::heading("Bluetooth"))
            .push(widget::text::caption(self.tr("Manual Bluetooth address", "Manuelle Bluetooth-Adresse")))
            .push(widget::text_input("AA:BB:CC:DD:EE:FF", &self.draft.bluetooth_mac).width(Length::Fill).on_input(Message::BluetoothMac))
            .push(widget::text::caption(self.tr("Bluetooth pairing does not establish a proprietary remote-control protocol.", "Bluetooth-Kopplung stellt kein proprietäres Fernbedienungsprotokoll her.")))
            .push(widget::text::caption(self.tr("Power checks the registered network remote first. If unavailable, wake may use the saved paired Bluetooth device, then recheck the network or try WoWLAN if Bluetooth fails. Bluetooth may activate audio profiles.", "Ein / Aus prüft zuerst die registrierte Netzwerkfernbedienung. Falls nicht verfügbar, kann Aufwecken Bluetooth nutzen, das Netzwerk erneut prüfen oder bei Bluetooth-Fehler WoWLAN versuchen. Audioprofile können aktiviert werden.")))
            .push(widget::divider::horizontal::default())
            .push(widget::text::heading("Flipper Zero"))
            .push(widget::text::caption(self.tr("USB serial path (blank = automatic)", "USB-Seriell-Pfad (leer = automatisch)")))
            .push(widget::text_input("/dev/serial/by-id/usb-Flipper_Devices_Inc.…-if00", &self.draft.flipper_port)
                .width(Length::Fill).on_input(Message::FlipperPort))
            .push(widget::text::caption(self.tr(
                "Aim the Flipper at your Capsule 3 Laser. Nebula checks power or uses the ping fallback before sending infrared over USB.",
                "Flipper auf den Capsule 3 Laser richten. Nebula prüft den Stromstatus oder verwendet den Ping-Ersatz vor dem Infrarotbefehl über USB.")))
            .push(self.settings_action(self.button(self.tr("Wake via Flipper", "Mit Flipper aufwecken"), Message::WakeFlipper,
                available && self.selected_flipper().is_some() && self.ip().is_ok_and(remote::has_identity))))
            .push(widget::divider::horizontal::default())
            .push(widget::text::heading(self.tr("Network pairing", "Netzwerkkopplung")))
            .push(self.settings_action(self.button(self.tr("Re-register remote", "Fernbedienung neu registrieren"), Message::Pair, available && self.ip().is_ok())))
            .push(self.settings_action(self.button(self.tr("Forget local key", "Schlüssel löschen"), Message::Forget, available && self.ip().is_ok_and(remote::has_identity))))
            .push(widget::text::caption(self.tr("Use only on a trusted LAN. Re-register legacy pairings for certificate pinning.", "Nur im vertrauenswürdigen LAN nutzen. Ältere Kopplungen für Zertifikatsprüfung erneuern.")))
    }

    fn diagnostic_report(&self) -> String {
        let calls = cosmic_ext_nebula_applet::calls::diagnostics();
        let detection = calls.detection_report();
        format_diagnostics(&[
            (self.tr("Latest operation", "Letzter Vorgang"), &self.status),
            (self.tr("Last power action", "Letzter Ein-/Aus-Vorgang"), self.last_power.as_deref().unwrap_or_default()),
            (self.tr("Last wake attempt", "Letzter Aufweckversuch"), self.last_wake.as_deref().unwrap_or_default()),
            (self.tr("Last key delivery failure", "Letzter Tastenübertragungsfehler"), self.last_key_failure.as_deref().unwrap_or_default()),
            (self.tr("Call monitor", "Anrufüberwachung"), &calls.monitor),
            (self.tr("Call detection", "Anruferkennung"), &detection),
            (self.tr("Call-end monitor", "Anrufende-Überwachung"), &calls.end_monitor),
            (self.tr("Last restoration", "Letzte Wiederherstellung"), &calls.last_restoration),
            (self.tr("Last automatic interruption", "Letzte automatische Unterbrechung"), &calls.last_interruption),
        ], self.tr("No report yet.", "Noch kein Bericht."))
    }

    fn diagnostics_view(&self, available: bool) -> widget::Column<'_, Message, cosmic::Theme, cosmic::Renderer> {
        let calls = cosmic_ext_nebula_applet::calls::diagnostics();
        let empty = self.tr("No report yet.", "Noch kein Bericht.");
        widget::Column::new().spacing(12).width(Length::Fill)
            .push(widget::text::heading(self.tr("Diagnostics", "Diagnose")))
            .push(self.settings_action(self.button(self.tr("Copy diagnostics", "Diagnose kopieren"), Message::CopyDiagnostics, true)))
            .push(self.settings_action(self.button(self.tr("Refresh projector status", "Projektorstatus aktualisieren"), Message::Status, available && self.ip().is_ok())))
            .push(widget::text::caption(self.tr("Latest operation", "Letzter Vorgang")))
            .push(widget::text::body(if self.status.is_empty() { empty } else { self.status.as_str() }))
            .push(widget::divider::horizontal::default())
            .push(widget::text::caption(self.tr("Last power action", "Letzter Ein-/Aus-Vorgang")))
            .push(widget::text::body(self.last_power.as_deref().unwrap_or(empty)))
            .push_maybe(self.last_wake.as_ref().filter(|report| Some(report.as_str()) != self.last_power.as_deref())
                .map(|report| widget::Column::new().spacing(4)
                    .push(widget::text::caption(self.tr("Last wake attempt", "Letzter Aufweckversuch")))
                    .push(widget::text::body(report.as_str()))))
            .push(widget::text::caption(self.tr("Last key delivery failure", "Letzter Tastenübertragungsfehler")))
            .push(widget::text::body(self.last_key_failure.as_deref().unwrap_or(empty)))
            .push(widget::divider::horizontal::default())
            .push(widget::text::heading(self.tr("Call detection", "Anruferkennung")))
            .push(widget::text::caption(self.tr("Monitor", "Überwachung")))
            .push(widget::text::body(if calls.monitor.is_empty() { empty.to_owned() } else { calls.monitor.clone() }))
            .push(widget::text::body(calls.detection_report()))
            .push(widget::text::caption(self.tr("Call-end monitor", "Anrufende-Überwachung")))
            .push(widget::text::body(if calls.end_monitor.is_empty() { empty.to_owned() } else { calls.end_monitor.clone() }))
            .push(widget::text::caption(self.tr("Last restoration", "Letzte Wiederherstellung")))
            .push(widget::text::body(if calls.last_restoration.is_empty() { empty.to_owned() } else { calls.last_restoration.clone() }))
            .push(widget::text::caption(self.tr("Last automatic interruption", "Letzte automatische Unterbrechung")))
            .push(widget::text::body(if calls.last_interruption.is_empty() { empty.to_owned() } else { calls.last_interruption }))
            .push(self.settings_action(self.button(self.tr("Refresh call diagnostics", "Anrufdiagnose aktualisieren"), Message::Section(Section::Diagnostics), available)))
            .push(widget::divider::horizontal::default())
            .push(widget::text::heading(self.tr("Bluetooth diagnostics", "Bluetooth-Diagnose")))
            .push(self.settings_action(self.button(self.tr("Connect & inspect Nebula BLE", "Nebula-BLE verbinden & prüfen"), Message::ProbeBluetooth, available && Mac::parse(&self.config.bluetooth_mac).is_ok())))
            .push(widget::text::caption(self.tr("Experimental: connect to the saved paired device and resolve GATT services. May activate audio profiles; leaves the device connected. No power command is sent.", "Experimentell: Gespeichertes gekoppeltes Gerät verbinden und GATT-Dienste ermitteln. Audioprofile können aktiviert werden; Verbindung bleibt bestehen. Kein Einschaltbefehl.")))
    }

}

impl cosmic::Application for App {
    type Executor = cosmic::executor::Default;
    type Flags = ();
    type Message = Message;
    const APP_ID: &'static str = "com.gpkvt.CosmicNebulaApplet";

    fn core(&self) -> &cosmic::Core { &self.core }
    fn core_mut(&mut self) -> &mut cosmic::Core { &mut self.core }

    fn init(core: cosmic::Core, _: ()) -> (Self, AppTask) {
        let (config, settings_error) = match Config::load() {
            Ok(config) => (config, None),
            Err(error) => (Config::default(), Some(format!("Cannot load saved settings: {error}"))),
        };
        let status = String::new();
        let settings = !local_ip(&config.ip).is_ok_and(remote::has_identity) && config.wifi_mac.is_empty() && Mac::parse(&config.bluetooth_mac).is_err();
        (Self { core, popup: None, draft: config.clone(), config, settings_error, settings, timer_menu: false, sleep_timer: None, timer_generation: 0, timer_start_failed: false, timer_notebook_action: NotebookAction::KeepOn, section: Section::Connection, bluetooth_preview: None, flipper_ports: Vec::new(), busy: false, key_session: None, key_generation: 0, pending_keys: 0, status, last_wake: None, last_power: None, last_key_failure: None, setup_feedback: None, input_menu_open: false, cast_view_open: false, cast: Arc::default(), cast_pending: false, cast_receivers: Vec::new(), cast_error: None, candidates: Vec::new(), bluetooth_candidates: Vec::new(), pairing: None, pin: String::new(), german: german_locale() }, Task::none())
    }

    fn view(&self) -> Element<'_, Message> {
        self.core.applet.icon_button("video-display-symbolic").on_press(Message::Toggle).into()
    }

    fn subscription(&self) -> cosmic::iced::Subscription<Message> {
        if self.popup.is_some() && self.cast_view_open {
            cosmic::iced::time::every(Duration::from_secs(1)).map(|_| Message::CastTick)
        } else if self.popup.is_some() && self.settings && self.section == Section::Advanced {
            cosmic::iced::time::every(Duration::from_secs(1)).map(|_| Message::ScanFlipper)
        } else {
            cosmic::iced::Subscription::none()
        }
    }

    fn view_window(&self, id: Id) -> Element<'_, Message> {
        if self.popup != Some(id) { return widget::text("").into(); }
        let content: Element<'_, Message> = if self.cast_view_open {
            self.cast_view()
        } else if self.timer_menu && self.pairing.is_none() {
            self.timer_view().into()
        } else if !self.settings && self.pairing.is_none() {
            // Fixed-width card and footer inside a full-width centered viewport.
            // The overlay scrollbar lives in the outer margin, not the card.
            widget::scrollable(widget::container(self.remote_view())
                .center_x(Length::Fill))
                .width(Length::Fill).height(Length::Fill).into()
        } else {
            let mut layout = widget::Column::new().spacing(6)
                .width(Length::Fill).height(Length::Fill);
            if let Some(error) = &self.settings_error {
                layout = layout.push(widget::container(widget::scrollable(inset(widget::text::body(error.as_str())))
                    .width(Length::Fill).height(Length::Shrink)).max_height(70.0));
            }
            if self.pairing.is_some() && !self.status.is_empty() {
                layout = layout.push(widget::container(widget::scrollable(inset(widget::text::body(self.status.as_str())))
                    .width(Length::Fill).height(Length::Shrink)).max_height(100.0))
                    .push(inset(widget::divider::horizontal::default()));
            }
            if self.pairing.is_some() {
                layout = layout.push(settings_scroll(self.network_pair_view().width(Length::Fill)));
            } else {
                layout = layout.push(self.settings_view());
            }
            layout.into()
        };
        // Apply exactly the same outer geometry for every screen.
        self.core.applet.popup_container(widget::container(content)
            .width(Length::Fill).height(Length::Fill).padding(POPUP_PADDING))
            .limits(popup_limits()).into()
    }

    fn update(&mut self, message: Message) -> AppTask {
        match message {
            Message::CopyDiagnostics => return cosmic::iced::clipboard::write(self.diagnostic_report()),
            Message::Toggle => {
                if let Some(id) = self.popup.take() {
                    self.timer_menu = false;
                    self.input_menu_open = false;
                    self.cast_view_open = false;
                    self.stop_keys();
                    self.cancel_pairing();
                    return destroy_popup(id);
                }
                let Some(parent) = self.core.main_window_id() else { return Task::none(); };
                let id = Id::unique();
                self.popup = Some(id);
                let mut settings = self.core.applet.get_popup_settings(parent, id, Some((POPUP_WIDTH as u32, POPUP_HEIGHT as u32)), None, None);
                settings.positioner.size_limits = popup_limits();
                settings.positioner.constraint_adjustment |= 1 << 5;
                return Task::batch([get_popup(settings), self.prepare_remote()]);
            }
            Message::Closed(id) => {
                if self.popup == Some(id) { self.popup = None; self.timer_menu = false; self.input_menu_open = false; self.cast_view_open = false; self.stop_keys(); self.cancel_pairing(); }
            }
            Message::KeyDone(generation, result) => {
                if generation == self.key_generation {
                    self.pending_keys = self.pending_keys.saturating_sub(1);
                    if let Err(error) = result { self.last_key_failure = Some(error); }
                }
            }
            Message::KeySessionEnded(generation) => {
                if generation == self.key_generation {
                    self.stop_keys();
                }
            }
            Message::PowerDone((wake, result)) => {
                self.busy = false;
                let report = result.unwrap_or_else(|error| error);
                if wake { self.last_wake = Some(report.clone()); }
                self.last_power = Some(report);
            }
            Message::Done(result) => {
                self.busy = false;
                self.status = result.unwrap_or_else(|error| error);
            }
            Message::Discovered(result) => {
                self.busy = false;
                match result {
                    Ok(candidates) => {
                        self.candidates = candidates;
                        self.status = if self.candidates.is_empty() { "No Remote v2 services discovered. Enter the IP manually.".into() } else { "Select the correct projector; valid settings are saved automatically.".into() };
                    }
                    Err(error) => self.status = error,
                }
                self.setup_feedback = Some(self.status.clone());
            }
            Message::BluetoothDiscovered(result) => {
                self.busy = false;
                match result {
                    Ok(devices) => {
                        self.bluetooth_candidates = devices;
                        self.bluetooth_preview = preview_bluetooth(&self.bluetooth_candidates, Mac::parse(&self.config.bluetooth_mac).ok());
                        self.status = if self.bluetooth_candidates.is_empty() { "No unambiguous paired Bluetooth devices found. Manage pairing in COSMIC settings, then refresh.".into() } else { "Select the paired projector, then choose Use selected paired device.".into() };
                    }
                    Err(error) => self.status = error,
                }
                self.setup_feedback = Some(self.status.clone());
            }
            Message::PairStarted(result) => {
                self.busy = false;
                match result {
                    Ok(pairing) if self.popup.is_some() && self.settings => {
                        self.pairing = Some(pairing);
                        self.status = "Pairing requested; check the projector screen.".into();
                    }
                    Ok(_) => self.status = "Pairing cancelled.".into(),
                    Err(error) => self.status = error,
                }
                self.setup_feedback = Some(self.status.clone());
            }
            Message::PairFinished(result) => {
                self.busy = false;
                match result {
                    Ok(message) => { self.status = message; self.setup_feedback = None; self.settings = false; return self.prepare_remote(); }
                    Err(error) => { self.status = error; self.setup_feedback = Some(self.status.clone()); self.settings = true; self.section = Section::Connection; }
                }
            }
            Message::TimerTick(generation) => {
                let Some(timer) = self.sleep_timer.filter(|timer| timer.accepts(generation)) else {
                    return Task::none();
                };
                if !timer.remaining(Instant::now()).is_zero() || self.busy || self.pending_keys != 0 {
                    return timer_tick(generation);
                }
                self.sleep_timer = None;
                if self.pairing.is_some() || self.ip().ok() != Some(timer.ip) {
                    self.last_power = Some("Sleep timer cancelled: projector configuration changed.".into());
                    return Task::none();
                }
                let keys = self.take_keys();
                self.busy = true;
                return Task::perform(async move {
                    if let Some(keys) = keys { keys.shutdown().await; }
                    let result = finish_sleep_timer(remote::timed_standby(timer.ip, timer.pin),
                        timer.notebook_action, request_notebook_action).await;
                    (false, result.map(|report| format!("Sleep timer: {report}"))
                        .map_err(|error| format!("Sleep timer: {error}")))
                }, |result| cosmic::Action::App(Message::PowerDone(result)));
            }
            Message::TimerVerified(popup, ip, minutes, action, result) => {
                self.busy = false;
                if self.popup != Some(popup) || !self.timer_menu || self.ip().ok() != Some(ip) {
                    return self.prepare_remote();
                }
                match result {
                    Ok(pin) => {
                        self.timer_generation = self.timer_generation.wrapping_add(1);
                        self.sleep_timer = Some(SleepTimer {
                            generation: self.timer_generation,
                            deadline: Instant::now() + Duration::from_secs(minutes * 60),
                            ip, pin,
                            notebook_action: action,
                        });
                        return timer_tick(self.timer_generation);
                    }
                    Err(error) => {
                        self.timer_start_failed = true;
                        self.last_power = Some(format!("Cannot set sleep timer: {error}"));
                    }
                }
            }
            Message::ScanFlipper => {
                if self.settings && self.section == Section::Advanced {
                    return self.scan_flipper();
                }
            }
            Message::FlipperScanned(popup, ports) => {
                if self.popup == Some(popup) { self.flipper_ports = ports; }
            }
            _ if self.busy => {}
            Message::Pin(pin) if self.pairing.is_some() => {
                if pin.len() <= 6 && pin.bytes().all(|b| b.is_ascii_hexdigit()) { self.pin = pin; }
            }
            Message::ConfirmPair if self.pairing.is_some() && remote::valid_code(&self.pin) => {
                if let Some(pairing) = self.pairing.take() {
                    let pin = std::mem::take(&mut self.pin);
                    self.busy = true;
                    self.status = "Registering remote…".into();
                    self.setup_feedback = Some(self.status.clone());
                    return Task::perform(pairing.finish(pin), |result| cosmic::Action::App(Message::PairFinished(result)));
                }
            }
            Message::CancelPair => { self.cancel_pairing(); self.status = "Pairing cancelled.".into(); self.setup_feedback = Some(self.status.clone()); }
            _ if self.pairing.is_some() => {}
            Message::TimerMenu => {
                self.input_menu_open = false;
                if self.settings || self.popup.is_none() || self.pending_keys != 0 { return Task::none(); }
                self.stop_keys();
                self.timer_menu = !self.timer_menu;
                self.timer_notebook_action = self.sleep_timer.map_or(NotebookAction::KeepOn, |timer| timer.notebook_action);
                self.timer_start_failed = false;
                return self.prepare_remote();
            }
            Message::TimerNotebookAction(action) => {
                if self.timer_menu && self.popup.is_some() { self.timer_notebook_action = action; }
            }
            Message::TimerSet(minutes) => {
                let Some(popup) = self.popup else { return Task::none(); };
                if !self.timer_menu || !SLEEP_MINUTES.contains(&minutes) {
                    return Task::none();
                }
                let ip = match self.ip() {
                    Ok(ip) => ip,
                    Err(error) => {
                        self.timer_start_failed = true;
                        self.last_power = Some(format!("Cannot set sleep timer: {error}"));
                        return Task::none();
                    }
                };
                let action = self.timer_notebook_action;
                self.timer_start_failed = false;
                self.busy = true;
                return Task::perform(remote::verify_timer_target(ip), move |result| {
                    cosmic::Action::App(Message::TimerVerified(popup, ip, minutes, action, result))
                });
            }
            Message::TimerOff => {
                self.sleep_timer = None;
                self.timer_notebook_action = NotebookAction::KeepOn;
                self.timer_start_failed = false;
            }
            Message::Settings => { self.input_menu_open = false; self.stop_keys(); self.settings = !self.settings; self.section = Section::Connection; return self.prepare_remote(); }
            Message::Section(section) => {
                self.section = section;
                if section == Section::Advanced { return self.scan_flipper(); }
            }
            Message::Ip(ip) => { self.draft.ip = ip; self.persist_settings(false); }
            Message::WifiMac(mac) => { self.draft.wifi_mac = mac; self.persist_settings(false); }
            Message::Broadcast(destination) => { self.draft.broadcast = destination; self.persist_settings(false); }
            Message::FlipperPort(port) => { self.draft.flipper_port = port; self.persist_settings(false); }
            Message::WakeFlipper if self.popup.is_some() && self.settings && self.section == Section::Advanced => {
                let Some(port) = self.selected_flipper().map(str::to_owned) else { return Task::none(); };
                let ip = match self.ip() { Ok(ip) => ip, Err(error) => return self.fail(error) };
                self.sleep_timer = None;
                let keys = self.take_keys();
                let app_restore = self.config.flipper_app_restore();
                self.section = Section::Diagnostics;
                self.busy = true;
                return Task::perform(async move {
                    if let Some(keys) = keys { keys.shutdown().await; }
                    (true, remote::wake_flipper(ip, port, app_restore).await)
                }, |result| cosmic::Action::App(Message::PowerDone(result)));
            }
            Message::WakeFlipper => {}
            Message::BluetoothMac(mac) => { self.bluetooth_preview = None; self.draft.bluetooth_mac = mac; self.persist_settings(false); }
            Message::SelectBluetooth(mac) => {
                self.bluetooth_preview = Some(mac);
                self.status = "Paired device selected; saved target unchanged until confirmed.".into();
                self.setup_feedback = Some(self.status.clone());
            }
            Message::DiscoverBluetooth => {
                self.busy = true;
                self.bluetooth_candidates.clear();
                self.bluetooth_preview = None;
                self.status = "Reading existing paired Bluetooth devices…".into();
                self.setup_feedback = Some(self.status.clone());
                return Task::perform(bluetooth::paired_devices(), |result| cosmic::Action::App(Message::BluetoothDiscovered(result)));
            }
            Message::Select(ip) => {
                self.draft.ip = ip.to_string();
                self.persist_settings(false);
            }
            Message::ToggleCalls => { self.draft.call_enabled = !self.draft.call_enabled; self.persist_settings(false); }
            Message::ToggleCallMute => { self.draft.call_mute = !self.draft.call_mute; self.persist_settings(false); }
            Message::ToggleCallPause => { self.draft.call_pause = !self.draft.call_pause; self.persist_settings(false); }
            Message::ToggleOutgoingCalls => { self.draft.call_outgoing = !self.draft.call_outgoing; self.persist_settings(false); }
            Message::InterruptNow => {
                self.section = Section::Diagnostics;
                let ip = match self.ip() { Ok(ip) => ip, Err(error) => return self.fail(error) };
                return self.operation(remote::interrupt(ip, self.config.call_pause, self.config.call_mute));
            }
            Message::Discover => return self.discover_network(),
            Message::Power => {
                if self.pending_keys != 0 || self.settings || self.timer_menu || self.cast_view_open || self.popup.is_none() { return Task::none(); }
                self.sleep_timer = None;
                let config = self.config.clone();
                if let Ok(ip) = self.ip() {
                    if remote::has_identity(ip) {
                        let worker = self.start_keys(ip);
                        let result = self.key_session.as_ref().expect("started key session").enqueue_power(config);
                        match result {
                            Ok(reply) => {
                                self.busy = true;
                                return Task::batch([worker, Task::perform(async move {
                                    reply.await.unwrap_or_else(|_| (false, Err("Power action cancelled or unconfirmed.".into())))
                                }, |result| cosmic::Action::App(Message::PowerDone(result)))]);
                            }
                            Err(error) => {
                                self.last_power = Some(error);
                                return worker;
                            }
                        }
                    }
                }
                self.busy = true;
                return Task::perform(remote::toggle_power(config), |result| cosmic::Action::App(Message::PowerDone(result)));
            }
            Message::Status => {
                if self.pending_keys != 0 { return Task::none(); }
                let keys = self.take_keys();
                self.settings = true;
                self.section = Section::Diagnostics;
                let ip = match self.ip() { Ok(ip) => ip, Err(error) => return self.fail(error) };
                return self.operation(async move {
                    if let Some(keys) = keys { keys.shutdown().await; }
                    remote::status(ip).await
                });
            }
            Message::InputMenu if self.popup.is_some() && !self.settings && !self.timer_menu && !self.cast_view_open => {
                self.input_menu_open = !self.input_menu_open;
            }
            Message::CloseInputMenu => self.input_menu_open = false,
            Message::Key(key) => {
                if self.settings || self.timer_menu || self.cast_view_open || self.popup.is_none() { return Task::none(); }
                let ip = match self.ip() { Ok(ip) => ip, Err(error) => return self.fail(error) };
                self.input_menu_open = false;
                return self.queue_key(ip, key);
            }
            Message::OpenCast if self.popup.is_some() && !self.settings && !self.timer_menu => {
                self.stop_keys();
                self.input_menu_open = false;
                self.cast_view_open = true;
                if self.cast_receivers.is_empty() {
                    return self.discover_cast();
                }
            }
            Message::CloseCast if self.cast_view_open => {
                self.cast_view_open = false;
                return self.prepare_remote();
            }
            Message::DiscoverCast if self.cast_view_open => return self.discover_cast(),
            Message::CastDiscovered(result) => {
                self.cast_pending = false;
                match result {
                    Ok(receivers) if receivers.is_empty() => {
                        self.cast_error = Some(self.tr("No Google Cast receivers found.", "Keine Google Cast-Empfänger gefunden.").into());
                    }
                    Ok(receivers) => self.cast_receivers = receivers,
                    Err(error) => self.cast_error = Some(error),
                }
            }
            Message::StartCast(receiver_id) if self.cast_view_open && !self.cast_pending => {
                let Some(receiver) = self.cast_receivers.iter().find(|receiver| receiver.id == receiver_id).cloned() else {
                    return Task::none();
                };
                self.cast_pending = true;
                self.cast_error = None;
                let cast = self.cast.clone();
                return Task::perform(async move {
                    start_cast(&cast, receiver, cast.discover()).await
                }, |(result, refreshed)| cosmic::Action::App(Message::CastStarted(result, refreshed)));
            }
            Message::CastStarted(result, refreshed) => {
                self.cast_pending = false;
                if let Some(receivers) = refreshed {
                    self.cast_receivers = receivers;
                }
                self.cast_error = result.err();
            }
            Message::StopCast if self.cast_view_open => {
                let status = self.cast.status();
                if status.active() {
                    self.cast_error = self.cast.stop(&status.session_id).err().map(|error| error.to_string());
                }
            }
            Message::InputMenu | Message::OpenCast | Message::CloseCast | Message::DiscoverCast |
            Message::StartCast(_) | Message::StopCast | Message::CastTick => {}
            Message::OpenBluetoothSettings => {
                return self.operation(async {
                    let mut child = tokio::process::Command::new("cosmic-settings").arg("bluetooth").spawn()
                        .map_err(|error| format!("Cannot open COSMIC Bluetooth settings: {error}"))?;
                    tokio::spawn(async move { let _ = child.wait().await; });
                    Ok("Manage pairing in COSMIC Bluetooth settings, then refresh paired devices.".into())
                });
            }
            Message::SaveBluetooth => {
                let Some(mac) = self.bluetooth_preview.filter(|mac| self.bluetooth_candidates.iter().any(|d| d.mac == *mac && d.paired)) else {
                    return self.fail("Refresh and select an existing paired projector first.".into());
                };
                self.draft.bluetooth_mac = mac.to_string();
                if self.persist_settings(true) {
                    self.status = "Existing Bluetooth target saved; system pairing unchanged.".into();
                    self.setup_feedback = Some(self.status.clone());
                } else {
                    self.draft.bluetooth_mac = self.config.bluetooth_mac.clone();
                }
            }
            Message::ProbeBluetooth => {
                let mac = match Mac::parse(&self.config.bluetooth_mac) { Ok(mac) => mac, Err(error) => return self.fail(error) };
                return self.operation(bluetooth::probe(mac));
            }
            Message::Pair => {
                if !self.persist_settings(true) { return self.fail("Correct the unsaved settings before registration.".into()); }
                // Read the target after saving, not from the previous config.
                let ip = match self.ip() { Ok(ip) => ip, Err(error) => return self.fail(error) };
                return self.begin_registration(ip);
            }
            Message::Forget => {
                self.sleep_timer = None;
                self.status = match self.ip().and_then(remote::forget_identity) {
                    Ok(()) => "Local identity removed. Remove the old remote from the TV separately if desired.".into(),
                    Err(error) => error,
                };
            }
            Message::Pin(_) | Message::ConfirmPair => {}
        }
        Task::none()
    }

    fn on_close_requested(&self, id: Id) -> Option<Message> { Some(Message::Closed(id)) }
    fn style(&self) -> Option<cosmic::iced::theme::Style> { Some(cosmic::applet::style()) }
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn expired_cast_selection_refreshes_without_switching_targets() {
        let session = cosmic_ext_cast_applet::CastSession::default();
        let receiver = cosmic_ext_cast_applet::ReceiverInfo {
            id: "fixture".into(),
            name: "Fixture".into(),
            address: "192.0.2.1:8009".into(),
        };
        let moved = cosmic_ext_cast_applet::ReceiverInfo {
            address: "192.0.2.2:8009".into(),
            ..receiver.clone()
        };

        let (result, refreshed) = super::start_cast(&session, receiver, async { Ok(vec![moved]) }).await;

        assert_eq!(result.unwrap_err(), "The selected receiver changed address or is no longer available.");
        assert_eq!(refreshed.unwrap()[0].address, "192.0.2.2:8009");
        assert_eq!(session.status().state, "idle");
    }

    #[tokio::test]
    async fn embedded_cast_requires_a_discovered_receiver() {
        let session = cosmic_ext_cast_applet::CastSession::default();

        assert!(session.start("undiscovered-receiver").await.is_err());
        assert_eq!(session.status().state, "idle");
    }

    use super::*;
    #[test]
    fn diagnostic_copy_preserves_multiline_reports_and_missing_fields() {
        let report = format_diagnostics(&[
            ("Last power action", "Flipper serial command [loader info]: Flipper serial port closed."),
            ("Last wake attempt", ""),
            ("Call detection", "First line\nSecond line"),
        ], "No report yet.");
        assert_eq!(report, "Last power action:\nFlipper serial command [loader info]: Flipper serial port closed.\n\nLast wake attempt:\nNo report yet.\n\nCall detection:\nFirst line\nSecond line");
    }

    #[test]
    fn sleep_timer_uses_deadline_and_rejects_stale_ticks() {
        let now = Instant::now();
        let timer = SleepTimer {
            generation: 2,
            deadline: now + Duration::from_secs(60),
            ip: Ipv4Addr::LOCALHOST,
            pin: [0; 32],
            notebook_action: NotebookAction::KeepOn,
        };
        assert_eq!(timer.countdown(now), "Standby in 00:01:00");
        assert_eq!(timer.countdown(now + Duration::from_millis(1)), "Standby in 00:01:00");
        assert_eq!(timer.countdown(now + Duration::from_secs(59)), "Standby in 00:00:01");
        assert_eq!(timer.countdown(now + Duration::from_millis(59_999)), "Standby in 00:00:01");
        assert_eq!(timer.countdown(now + Duration::from_secs(60)), "Standby in 00:00:00");
        assert_eq!(timer.countdown(now + Duration::from_secs(90)), "Standby in 00:00:00");
        assert!(!timer.accepts(1));
        assert!(timer.accepts(2));
        assert_eq!(timer.remaining(now), Duration::from_secs(60));
        assert_eq!(timer.remaining(now + Duration::from_secs(59)), Duration::from_secs(1));
        assert!(timer.remaining(now + Duration::from_secs(60)).is_zero());
        assert!(timer.remaining(now + Duration::from_secs(90)).is_zero());
    }

    #[tokio::test]
    async fn notebook_action_follows_projector_confirmation() {
        use std::{cell::Cell, future::ready};
        assert_eq!(NotebookAction::default(), NotebookAction::KeepOn);
        assert_eq!(NotebookAction::KeepOn.method(), None);
        assert_eq!(NotebookAction::Suspend.method(), Some("Suspend"));
        assert_eq!(NotebookAction::Shutdown.method(), Some("PowerOff"));
        for action in [NotebookAction::Suspend, NotebookAction::Shutdown] {
            let confirmed = Cell::new(false);
            let invoked = Cell::new(0);
            let result = finish_sleep_timer(async {
                tokio::task::yield_now().await;
                confirmed.set(true);
                Ok("Projector reports standby.".into())
            }, action, |requested| {
                assert!(confirmed.get());
                assert_eq!(requested, action);
                invoked.set(invoked.get() + 1);
                ready(Ok(()))
            }).await;
            assert!(result.unwrap().contains("requested via logind"));
            assert_eq!(invoked.get(), 1);
            let result = finish_sleep_timer(ready(Err("Power unknown".into())), action, |_| {
                invoked.set(invoked.get() + 1);
                ready(Ok(()))
            }).await;
            assert!(result.unwrap_err().contains("skipped"));
            assert_eq!(invoked.get(), 1);
            let result = finish_sleep_timer(ready(Ok("Projector reports standby.".into())), action, |_| {
                invoked.set(invoked.get() + 1);
                ready(Err("Not authorized".into()))
            }).await;
            assert!(result.unwrap_err().contains("Not authorized"));
            assert_eq!(invoked.get(), 2);
        }
        let result = finish_sleep_timer(ready(Ok("Projector reports standby.".into())),
            NotebookAction::KeepOn, |_| -> std::future::Ready<Result<(), String>> {
                panic!("Projector-only timer must not request notebook power changes");
            }).await;
        assert_eq!(result.unwrap(), "Projector reports standby.");
    }

    fn candidate(address: &str) -> bluetooth::Candidate {
        bluetooth::Candidate { mac: Mac::parse(address).unwrap(), name: "test".into(), paired: true }
    }
    #[test]
    fn popup_limits_match_the_remote_design() {
        let limits = popup_limits();
        assert_eq!(limits.min().width, POPUP_WIDTH);
        assert_eq!(limits.max().width, POPUP_WIDTH);
        assert_eq!(limits.min().height, POPUP_HEIGHT);
        assert_eq!(limits.max().height, POPUP_HEIGHT);
        assert_eq!(POPUP_HEIGHT, 840.0);
        // Keep the 8px native overlay scrollbar outside the centered card.
        let side_margin = (POPUP_WIDTH - 2.0 * f32::from(POPUP_PADDING)
            - crate::remote_ui::REMOTE_CARD_WIDTH) / 2.0;
        assert!(side_margin >= 8.0);
        assert!(SCROLL_GUTTER >= 8 + 8);
    }
    #[test]
    fn only_existing_saved_pairing_is_previewed() {
        let devices = vec![candidate("02:00:00:00:00:01"), candidate("02:00:00:00:00:02")];
        assert_eq!(preview_bluetooth(&devices, None), None);
        assert_eq!(preview_bluetooth(&devices, Some(devices[1].mac)), Some(devices[1].mac));
        assert_eq!(preview_bluetooth(&[], Some(devices[1].mac)), None);
        assert_eq!(preview_bluetooth(&devices, Mac::parse("02:00:00:00:00:03").ok()), None);
    }
}
