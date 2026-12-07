//! Paired Bluetooth connection and read-only GATT diagnostics.
use crate::wol::Mac;
use std::time::Duration;
use tokio::time::{sleep, timeout, Instant};
use zbus::{Connection, OwnedObjectPath, Proxy, fdo::ObjectManagerProxy};

/// Observed in a D2426 Nebula Connect log. This is a repurposed SIG UUID,
/// not a unique identifier for a Nebula device.
const REMOTE_CHARACTERISTIC: &str = "00002afc-0000-1000-8000-00805f9b34fb";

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
        found.push(CandidateGatt { service: service_uuid, flags, compatible: matches });
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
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
