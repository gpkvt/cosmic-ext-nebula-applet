//! Evidence-backed Nebula Connect BLE protocol foundation.
//! The public app log identifies logical messages, not ATT wire bytes.
//! Explicit CLI-only raw JSON experiments are hypotheses, not confirmed wire encoding.
use crate::wol::Mac;
use serde::Serialize;
use std::{collections::HashMap, time::Duration};
use zbus::zvariant::Value;
use tokio::time::{sleep, timeout, Instant};
use zbus::{Connection, OwnedObjectPath, Proxy, fdo::ObjectManagerProxy};

/// Observed in a D2426 Nebula Connect log. This is a repurposed SIG UUID,
/// not a unique identifier for a Nebula device.
const REMOTE_CHARACTERISTIC: &str = "00002afc-0000-1000-8000-00805f9b34fb";

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub struct LogicalKey {
    #[serde(rename = "type")]
    phase: u8,
    keycode: u16,
    #[serde(rename = "deviceType")]
    device_type: u8,
}

/// Logical power-key events only, not a confirmed wire encoding.
/// This is a toggle, not an idempotent wake command.
pub fn logical_power_press() -> [LogicalKey; 2] {
    [LogicalKey { phase: 1, keycode: 26, device_type: 0 },
     LogicalKey { phase: 2, keycode: 26, device_type: 0 }]
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TestMode { Request, Command, NotifyRequest, NotifyCommand }

impl TestMode {
    pub const ALL: [Self; 4] = [Self::Request, Self::Command, Self::NotifyRequest, Self::NotifyCommand];
    pub fn name(self) -> &'static str {
        match self { Self::Request => "request", Self::Command => "command", Self::NotifyRequest => "notify-request", Self::NotifyCommand => "notify-command" }
    }
    pub fn parse(name: &str) -> Result<Self, String> {
        Self::ALL.into_iter().find(|mode| mode.name() == name)
            .ok_or("Choose request, command, notify-request or notify-command.".into())
    }
    fn write_type(self) -> &'static str {
        match self { Self::Request | Self::NotifyRequest => "request", _ => "command" }
    }
    fn required_flag(self) -> &'static str {
        if self.write_type() == "request" { "write" } else { "write-without-response" }
    }
    fn notify(self) -> bool { matches!(self, Self::NotifyRequest | Self::NotifyCommand) }
}

fn test_messages(power: bool) -> Result<[Vec<u8>; 2], String> {
    let mut keys = logical_power_press();
    // Android KEYCODE_WAKEUP=224 is a documented non-toggle key. Whether
    // Nebula accepts it or raw JSON at all is an explicit test hypothesis.
    if !power { for event in &mut keys { event.keycode = 224; } }
    let [down, up] = keys;
    Ok([serde_json::to_vec(&down).map_err(|e| e.to_string())?,
        serde_json::to_vec(&up).map_err(|e| e.to_string())?])
}

fn candidate(uuid: &str, flags: &[String]) -> bool {
    uuid.eq_ignore_ascii_case(REMOTE_CHARACTERISTIC)
        && flags.iter().any(|flag| flag == "write" || flag == "write-without-response")
        && flags.iter().any(|flag| flag == "notify")
}

/// Refresh a proxy on each observation; do not rely on a pre-connect cache.
async fn device<'a>(connection: &'a Connection, path: &str) -> Result<Proxy<'a>, String> {
    // Owned path avoids borrowing the caller's path through the proxy.
    Proxy::new(connection, "org.bluez", path.to_owned(), "org.bluez.Device1")
        .await.map_err(|error| error.to_string())
}

/// Connect only to an explicitly selected, previously paired device.
async fn connect_paired(connection: &Connection, path: &str, mac: Mac) -> Result<bool, String> {
    let proxy = device(connection, path).await?;
    let address: String = proxy.get_property("Address").await.map_err(|e| e.to_string())?;
    if Mac::parse(&address)? != mac {
        return Err("Saved Bluetooth address no longer matches the device.".into());
    }
    if !proxy.get_property::<bool>("Paired").await.map_err(|e| e.to_string())? {
        return Err("Pair the selected projector in COSMIC Bluetooth settings first.".into());
    }
    let already_connected = proxy.get_property::<bool>("Connected").await.map_err(|e| e.to_string())?;
    if !already_connected {
        // Device1.Connect may also enable existing audio profiles. The user
        // explicitly requested a connection; leave it connected for inspection.
        timeout(Duration::from_secs(12), proxy.call::<_, _, ()>("Connect", &())).await
            .map_err(|_| "Bluetooth connect timed out; connection state may be unknown.")?
            .map_err(|e| format!("Bluetooth connect failed: {e}"))?;
    }
    let fresh = device(connection, path).await?;
    let address: String = fresh.get_property("Address").await.map_err(|e| e.to_string())?;
    if Mac::parse(&address)? != mac || !fresh.get_property::<bool>("Paired").await.map_err(|e| e.to_string())? {
        return Err("Bluetooth identity or pairing changed; operation stopped.".into());
    }
    if !fresh.get_property::<bool>("Connected").await.map_err(|e| e.to_string())? {
        return Err("BlueZ did not confirm a connection; wake not confirmed.".into());
    }
    Ok(already_connected)
}

/// Experimental connection-based wake: the Bluetooth link itself may wake
/// the device. Never send an unverified vendor payload or toggle power.
pub(crate) async fn wake_connection(connection: &Connection, path: &str, mac: Mac) -> Result<String, String> {
    let already_connected = connect_paired(connection, path, mac).await?;
    Ok(if already_connected {
        "Bluetooth connection already active; no new connection or GATT command sent.".into()
    } else {
        "Bluetooth connected to the saved paired device; no GATT command sent.".into()
    })
}

/// Connect explicitly to the saved paired device and resolve its GATT database.
/// No characteristic reads, notifications, writes, pairing or trust changes.
pub(crate) async fn probe(connection: &Connection, path: &str, mac: Mac) -> Result<String, String> {
    let already_connected = connect_paired(connection, path, mac).await?;
    let found = resolve_candidates(connection, path, mac).await?;
    let compatible = found.iter().filter(|entry| entry.compatible).count();
    let mut report = format!("Bluetooth {mac}: connected, GATT services resolved. {}.\n", if already_connected { "Connection was already active" } else { "New connection established; left connected for inspection" });
    if found.is_empty() { report.push_str("No 2AFC characteristic found on the selected device.\n"); }
    for entry in found {
        report.push_str(&format!("Service: {}\nCharacteristic: {REMOTE_CHARACTERISTIC}\nFlags: {}\nCompatible properties: {}\n", entry.service, entry.flags.join(", "), entry.compatible));
    }
    report.push_str(&format!("Compatible candidates: {compatible}. UUID and properties do not prove protocol compatibility. No GATT command sent; wake not confirmed."));
    Ok(report)
}

struct CandidateGatt {
    path: String,
    service: String,
    flags: Vec<String>,
    compatible: bool,
}

async fn resolve_candidates(connection: &Connection, path: &str, mac: Mac) -> Result<Vec<CandidateGatt>, String> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let fresh = device(connection, path).await?;
        let address: String = fresh.get_property("Address").await.map_err(|e| e.to_string())?;
        if Mac::parse(&address)? != mac || !fresh.get_property::<bool>("Paired").await.map_err(|e| e.to_string())? {
            return Err("Bluetooth identity or pairing changed; probe stopped.".into());
        }
        let connected = fresh.get_property::<bool>("Connected").await.map_err(|e| e.to_string())?;
        let resolved = fresh.get_property::<bool>("ServicesResolved").await.map_err(|e| e.to_string())?;
        if connected && resolved { break; }
        if Instant::now() >= deadline {
            return Err(format!("Bluetooth connected={connected}, services resolved={resolved}; no GATT command sent. Check whether the projector woke."));
        }
        sleep(Duration::from_millis(250)).await;
    }

    let manager = ObjectManagerProxy::new(connection, "org.bluez", "/").await.map_err(|e| e.to_string())?;
    let objects = manager.get_managed_objects().await.map_err(|e| e.to_string())?;
    let prefix = format!("{path}/");
    let mut found = Vec::new();
    for (object, interfaces) in &objects {
        if !object.as_str().starts_with(&prefix) ||
            !interfaces.keys().any(|name| name.as_str() == "org.bluez.GattCharacteristic1") { continue; }
        let characteristic = Proxy::new(connection, "org.bluez", object.as_str(), "org.bluez.GattCharacteristic1").await.map_err(|e| e.to_string())?;
        let uuid: String = characteristic.get_property("UUID").await.map_err(|e| e.to_string())?;
        if !uuid.eq_ignore_ascii_case(REMOTE_CHARACTERISTIC) { continue; }
        let flags: Vec<String> = characteristic.get_property("Flags").await.map_err(|e| e.to_string())?;
        let service_path: OwnedObjectPath = characteristic.get_property("Service").await.map_err(|e| e.to_string())?;
        if !service_path.as_str().starts_with(&prefix) {
            return Err("Candidate characteristic refers to a different device.".into());
        }
        let service = Proxy::new(connection, "org.bluez", service_path.as_str(), "org.bluez.GattService1").await.map_err(|e| e.to_string())?;
        let owner: OwnedObjectPath = service.get_property("Device").await.map_err(|e| e.to_string())?;
        if owner.as_str() != path { return Err("Candidate service belongs to a different device.".into()); }
        let service_uuid: String = service.get_property("UUID").await.map_err(|e| e.to_string())?;
        let matches = candidate(&uuid, &flags);
        found.push(CandidateGatt { path: object.as_str().to_owned(), service: service_uuid, flags, compatible: matches });
    }
    Ok(found)
}

/// Explicit CLI-only experiment. Never called by the normal applet Wake button.
/// Require a unique candidate on the saved paired device; never pair or trust.
pub(crate) async fn test_key(connection: &Connection, path: &str, mac: Mac, power: bool, mode: TestMode) -> Result<String, String> {
    connect_paired(connection, path, mac).await?;
    let found = resolve_candidates(connection, path, mac).await?;
    let mut candidates = found.iter().filter(|entry| entry.compatible);
    let entry = candidates.next().ok_or("No matching writable/notifiable 2AFC characteristic on saved paired device; no payload sent.")?;
    if candidates.next().is_some() { return Err("Ambiguous 2AFC characteristics; no payload sent.".into()); }
    if !entry.flags.iter().any(|flag| flag == mode.required_flag()) {
        return Err(format!("Characteristic does not support {}; no payload sent.", mode.write_type()));
    }
    let characteristic = Proxy::new(connection, "org.bluez", entry.path.as_str(), "org.bluez.GattCharacteristic1").await.map_err(|e| e.to_string())?;
    let uuid: String = characteristic.get_property("UUID").await.map_err(|e| e.to_string())?;
    if !uuid.eq_ignore_ascii_case(REMOTE_CHARACTERISTIC) { return Err("Characteristic changed; no payload sent.".into()); }
    let fresh = device(connection, path).await?;
    let address: String = fresh.get_property("Address").await.map_err(|e| e.to_string())?;
    if Mac::parse(&address)? != mac || !fresh.get_property::<bool>("Paired").await.map_err(|e| e.to_string())? ||
        !fresh.get_property::<bool>("Connected").await.map_err(|e| e.to_string())? {
        return Err("Bluetooth identity or connection changed; no payload sent.".into());
    }
    let payloads = test_messages(power)?;
    let subscribed = if mode.notify() {
        timeout(Duration::from_secs(4), characteristic.call::<_, _, ()>("StartNotify", &())).await
            .map_err(|_| "Notification setup timed out; no power payload sent.")?
            .map_err(|e| format!("Notification setup failed; no power payload sent: {e}"))?;
        true
    } else { false };
    let result = async {
        for (index, payload) in payloads.into_iter().enumerate() {
            let options: HashMap<&str, Value<'_>> = HashMap::from([("type", Value::from(mode.write_type()))]);
            timeout(Duration::from_secs(4), characteristic.call::<_, _, ()>("WriteValue", &(payload, options))).await
                .map_err(|_| format!("GATT write {} timed out; outcome unknown, no retry.", index + 1))?
                .map_err(|e| format!("GATT write {} failed; outcome may be unknown, no retry: {e}", index + 1))?;
            if index == 0 { sleep(Duration::from_millis(100)).await; }
        }
        Ok::<String, String>(format!("Experimental raw JSON {} press/release, {} mode, service {}: writes returned successfully; action unconfirmed.", if power { "POWER" } else { "WAKEUP" }, mode.name(), entry.service))
    }.await;
    if subscribed {
        let _ = timeout(Duration::from_secs(3), characteristic.call::<_, _, ()>("StopNotify", &())).await;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn observed_power_messages_are_logical_press_and_release() {
        let [down, up] = logical_power_press();
        assert_eq!(serde_json::to_value(down).unwrap(), serde_json::json!({"type":1,"keycode":26,"deviceType":0}));
        assert_eq!(serde_json::to_value(up).unwrap(), serde_json::json!({"type":2,"keycode":26,"deviceType":0}));
    }
    #[test]
    fn cli_experiments_use_only_named_modes_and_standard_key_codes() {
        assert_eq!(TestMode::ALL.map(TestMode::name), ["request", "command", "notify-request", "notify-command"]);
        assert!(TestMode::parse("anything").is_err());
        let [down, up] = test_messages(false).unwrap();
        assert_eq!(serde_json::from_slice::<serde_json::Value>(&down).unwrap(), serde_json::json!({"type":1,"keycode":224,"deviceType":0}));
        assert_eq!(serde_json::from_slice::<serde_json::Value>(&up).unwrap(), serde_json::json!({"type":2,"keycode":224,"deviceType":0}));
        let [down, _] = test_messages(true).unwrap();
        assert_eq!(serde_json::from_slice::<serde_json::Value>(&down).unwrap()["keycode"], 26);
    }
    #[test]
    fn candidate_requires_exact_uuid_and_write_and_notify() {
        let flags = vec!["read".into(), "write".into(), "notify".into()];
        assert!(candidate(REMOTE_CHARACTERISTIC, &flags));
        assert!(candidate(REMOTE_CHARACTERISTIC, &["write-without-response".into(), "notify".into()]));
        assert!(!candidate("00002afd-0000-1000-8000-00805f9b34fb", &flags));
        assert!(!candidate(REMOTE_CHARACTERISTIC, &["read".into(), "notify".into()]));
        assert!(!candidate(REMOTE_CHARACTERISTIC, &["write".into()]));
    }
}
