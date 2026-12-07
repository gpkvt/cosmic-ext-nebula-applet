//! CLI-only bounded wake research, using the existing applet configuration.
//! No pairing, trust changes, automatic toggles, user prompts or settings writes.
use crate::{bluetooth::{Action, WakeSession}, config::{Config, local_ip}, nebula_ble::TestMode, remote, wol::{self, Mac}};
use std::{net::Ipv4Addr, time::Duration};
use tokio::time::{Instant, sleep, timeout};

struct Target { ip: Ipv4Addr, pinned: bool, bluetooth: Mac, wifi: Option<Mac>, broadcast: Ipv4Addr }

fn target(config: &Config) -> Result<Target, String> {
    let bluetooth = Mac::parse(&config.bluetooth_mac).map_err(|_| "No Bluetooth target saved in the applet configuration.")?;
    println!("Applet's saved Bluetooth target: {bluetooth}");
    let ip = local_ip(&config.ip).map_err(|_| "No saved projector IP for automatic wake observation. No wake commands sent.")?;
    let wifi = if config.wifi_mac.is_empty() { None } else { Some(Mac::wifi(&config.wifi_mac)?) };
    let broadcast = wol::parse_destination(&config.broadcast)?;
    let pinned = remote::require_test_identity(ip).is_ok();
    if pinned {
        println!("Automatic verification: pinned Android TV power state.");
    } else {
        println!("Automatic observation: saved IP's Remote v2 TCP service changing from unreachable to reachable. This is a network-online candidate only, not confirmed projector power. No registration required.");
    }
    Ok(Target { ip, pinned, bluetooth, wifi, broadcast })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Method { Network, Magic, Bluetooth, Ble(TestMode) }
impl Method {
    fn name(self) -> String {
        match self {
            Self::Network => "network-WAKEUP".into(),
            Self::Magic => "WoWLAN".into(),
            Self::Bluetooth => "Bluetooth-connect".into(),
            Self::Ble(mode) => format!("BLE-JSON-WAKEUP-{}", mode.name()),
        }
    }
    fn bluetooth_action(self) -> Option<Action> {
        match self {
            Self::Bluetooth => Some(Action::WakeNebula),
            Self::Ble(mode) => Some(Action::TestNebula(false, mode)),
            _ => None,
        }
    }
}

fn methods(network: bool, magic: bool) -> impl Iterator<Item=Method> {
    [(network, Method::Network), (magic, Method::Magic), (true, Method::Bluetooth)]
        .into_iter().filter_map(|(enabled, method)| enabled.then_some(method))
        .chain(TestMode::ALL.into_iter().map(Method::Ble))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Observation { On, Off, Unknown, Online, Offline }

async fn observe(target: &Target) -> Observation {
    if target.pinned {
        match remote::test_observe(target.ip, false).await {
            Ok(true) => Observation::On,
            Ok(false) => Observation::Off,
            Err(_) => Observation::Unknown,
        }
    } else if remote::reachable(target.ip).await {
        Observation::Online
    } else {
        Observation::Offline
    }
}

fn baseline_allowed(state: Observation) -> bool {
    matches!(state, Observation::Off | Observation::Unknown | Observation::Offline)
}

async fn baseline(target: &Target) -> Result<(), String> {
    for _ in 0..2 {
        let state = observe(target).await;
        if !baseline_allowed(state) {
            return Err(match state {
                Observation::On => "Projector already reports power on; no wake commands sent.",
                _ => "Remote service is already reachable and no pinned power verifier is available. An offline-to-online transition cannot be measured; no wake commands sent.",
            }.into());
        }
        sleep(Duration::from_secs(1)).await;
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Outcome { Confirmed, NetworkCandidate, Unconfirmed }

fn outcome(state: Observation, consecutive_online: usize) -> Outcome {
    match state {
        Observation::On => Outcome::Confirmed,
        Observation::Online if consecutive_online >= 2 => Outcome::NetworkCandidate,
        _ => Outcome::Unconfirmed,
    }
}

async fn wait_for_wake(target: &Target) -> Outcome {
    let deadline = Instant::now() + Duration::from_secs(25);
    let mut consecutive_online = 0;
    loop {
        let state = match timeout(deadline.saturating_duration_since(Instant::now()), observe(target)).await {
            Ok(state) => state,
            Err(_) => return Outcome::Unconfirmed,
        };
        consecutive_online = if state == Observation::Online { consecutive_online + 1 } else { 0 };
        let result = outcome(state, consecutive_online);
        if result != Outcome::Unconfirmed { return result; }
        if Instant::now() >= deadline { return Outcome::Unconfirmed; }
        sleep(Duration::from_secs(2).min(deadline.saturating_duration_since(Instant::now()))).await;
    }
}

fn report(name: &str, result: Outcome) -> Option<String> {
    match result {
        Outcome::Confirmed => Some(format!("CONFIRMED POWER ON: candidate method {name}. Pinned Remote v2 reports power on. No further commands sent.")),
        Outcome::NetworkCandidate => Some(format!("NETWORK-ONLINE CANDIDATE: {name}. Saved IP's Remote v2 service returned and remained reachable on two probes. Physical power is unverified. No further commands sent.")),
        Outcome::Unconfirmed => None,
    }
}

pub async fn find(config: &Config) -> Result<String, String> {
    let target = target(config)?;
    println!("Automatic wake research; reusing saved addresses. No prompts or new pairing.");
    baseline(&target).await?;
    let magic = target.wifi.is_some() || target.pinned;
    let mut session: Option<WakeSession> = None;
    for method in methods(target.pinned, magic) {
        let state = observe(&target).await;
        if !baseline_allowed(state) {
            let result = wait_for_wake(&target).await;
            if let Some(message) = report("late observation (attribution uncertain)", result) { return Ok(message); }
        }
        let name = method.name();
        println!("Trying {name} ...");
        let result = if let Some(action) = method.bluetooth_action() {
            if session.is_none() {
                let opened = WakeSession::open(target.bluetooth).await;
                // Refresh or connection setup may itself have woken the device.
                let state = observe(&target).await;
                if !baseline_allowed(state) {
                    if let Some(message) = report("Bluetooth transport preparation", wait_for_wake(&target).await) { return Ok(message); }
                }
                session = Some(opened.map_err(|e| format!("Bluetooth transport unavailable: {e} Remaining BLE sequences were not executed."))?);
            }
            let session = session.as_ref().ok_or("Bluetooth session unavailable.")?;
            timeout(Duration::from_secs(5), session.check()).await
                .map_err(|_| "Bluetooth identity verification timed out; remaining BLE sequences not executed.")?
                .map_err(|e| format!("{e} Remaining BLE sequences not executed."))?;
            session.attempt(action).await
        } else {
            match method {
                Method::Network => remote::test_observe(target.ip, true).await.map(|on| format!("Network remote reports power on={on} after explicit wake attempt.")),
                Method::Magic => remote::magic_packet(Some(target.ip), target.wifi, target.broadcast).await,
                _ => unreachable!(),
            }
        };
        match result {
            Ok(message) => println!("  {message}"),
            Err(error) => println!("  Attempt error: {error}"),
        }
        if let Some(message) = report(&name, wait_for_wake(&target).await) { return Ok(message); }
        println!("  No automatic wake signal observed; continuing.");
    }
    Err("No tested method produced an automatic wake signal. Power remains unverified; no automatic POWER toggle was sent.".into())
}

pub async fn manual_power(config: &Config, mode: TestMode) -> Result<String, String> {
    let target = target(config)?;
    baseline(&target).await?;
    let session = WakeSession::open(target.bluetooth).await?;
    let state = observe(&target).await;
    if !baseline_allowed(state) {
        return Err("Power or network service already on after Bluetooth preparation; refusing POWER toggle.".into());
    }
    println!("One explicitly authorized POWER experiment, no retry.");
    let result = session.attempt(Action::TestNebula(true, mode)).await;
    match result { Ok(message) => println!("{message}"), Err(error) => println!("{error}") }
    report(&format!("POWER-{}", mode.name()), wait_for_wake(&target).await)
        .ok_or("Wake not verified; no further POWER commands sent.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn automatic_search_is_bounded_and_contains_no_toggle() {
        assert_eq!(methods(true, true).map(Method::name).collect::<Vec<_>>(), vec![
            "network-WAKEUP", "WoWLAN", "Bluetooth-connect", "BLE-JSON-WAKEUP-request", "BLE-JSON-WAKEUP-command", "BLE-JSON-WAKEUP-notify-request", "BLE-JSON-WAKEUP-notify-command"
        ]);
        assert_eq!(methods(false, false).next(), Some(Method::Bluetooth));
        assert!(methods(false, false).all(|m| matches!(m.bluetooth_action(), Some(Action::WakeNebula | Action::TestNebula(false, _)))));
    }
    #[test]
    fn network_reachability_is_never_confirmed_power() {
        assert_eq!(outcome(Observation::Online, 1), Outcome::Unconfirmed);
        assert_eq!(outcome(Observation::Online, 2), Outcome::NetworkCandidate);
        assert_eq!(outcome(Observation::On, 0), Outcome::Confirmed);
        assert_eq!(outcome(Observation::Unknown, 9), Outcome::Unconfirmed);
        assert!(!baseline_allowed(Observation::Online));
        assert!(!baseline_allowed(Observation::On));
        assert!(baseline_allowed(Observation::Offline));
        assert!(report("test", Outcome::NetworkCandidate).unwrap().contains("Physical power is unverified"));
    }
    #[test]
    fn target_needs_saved_addresses_not_new_registration() {
        assert!(target(&Config::default()).is_err());
        let config = Config { bluetooth_mac: "02:00:00:00:00:01".into(), ip: "192.168.1.23".into(), ..Config::default() };
        let selected = target(&config).unwrap();
        assert_eq!(selected.bluetooth, Mac([2, 0, 0, 0, 0, 1]));
        assert_eq!(selected.ip, Ipv4Addr::new(192,168,1,23));
    }
}
