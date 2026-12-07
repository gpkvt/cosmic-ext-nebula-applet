//! BlueZ system D-Bus integration. No proprietary GATT writes are guessed.
use crate::wol::Mac;
use std::{collections::HashMap, time::Duration};
use zbus::zvariant::Value;
use futures_util::{stream, StreamExt};
use tokio::time::{sleep, timeout};
use zbus::{Connection, Proxy, fdo::ObjectManagerProxy};

#[derive(Clone, Copy, Debug)]
pub(crate) enum Action { WakeNebula, TestNebula(bool, crate::nebula_ble::TestMode) }

#[derive(Clone, Debug)]
pub struct Candidate {
    pub mac: Mac,
    pub name: String,
    pub paired: bool,
}

impl Candidate {
    pub fn label(&self) -> String {
        let name = if self.name.is_empty() { "Unknown device" } else { &self.name };
        format!("{} ({}){}", name, self.mac, if self.paired { " · paired" } else { "" })
    }
}

fn display_name(name: &str) -> String {
    name.chars().filter(|c| !c.is_control()).take(48).collect()
}

fn rank(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    !(name.contains("nebula") || name.contains("capsule"))
}

/// Read existing system pairings only; COSMIC owns discovery and pairing.
pub async fn paired_devices() -> Result<Vec<Candidate>, String> {
    timeout(Duration::from_secs(15), async {
        let connection = Connection::system().await.map_err(|e| format!("System D-Bus unavailable: {e}"))?;
        let manager = ObjectManagerProxy::new(&connection, "org.bluez", "/").await.map_err(|e| format!("BlueZ unavailable: {e}"))?;
        let objects = manager.get_managed_objects().await.map_err(|e| format!("Cannot enumerate Bluetooth devices: {e}"))?;
        Ok(selectable_devices(&known_devices(&connection, &objects).await))
    }).await.map_err(|_| "Reading paired Bluetooth devices timed out.".to_owned())?
}

fn selectable_devices(records: &[KnownDevice]) -> Vec<Candidate> {
    let mut devices: Vec<_> = records.iter()
        .filter(|record| record.candidate.paired
            && records.iter().filter(|other| other.candidate.mac == record.candidate.mac).count() == 1)
        .map(|record| record.candidate.clone()).collect();
    devices.sort_by_key(|d| (rank(&d.name), d.name.to_ascii_lowercase(), d.mac.to_string()));
    devices
}

// Device1.Address is authoritative, not the spelling of the object path.
// In particular an address can change when BlueZ resolves a private LE identity.
#[derive(Clone, Debug)]
struct KnownDevice {
    path: String,
    candidate: Candidate,
}

// Use typed property reads for the existing system-paired device list.
// Do not decode a separate snapshot of dynamically typed Address values.
async fn read_devices(connection: &Connection, paths: impl IntoIterator<Item = String>) -> Vec<KnownDevice> {
    stream::iter(paths).map(|path| async move {
        timeout(Duration::from_secs(2), async {
            let device = Proxy::new(connection, "org.bluez", path.as_str(), "org.bluez.Device1").await.ok()?;
            let address: String = device.get_property("Address").await.ok()?;
            let mac = Mac::parse(&address).ok()?;
            let name: String = device.get_property("Alias").await.unwrap_or_default();
            let paired: bool = device.get_property("Paired").await.unwrap_or(false);
            Some(KnownDevice { path: path.clone(), candidate: Candidate { mac, name: display_name(&name), paired } })
        }).await.ok().flatten()
    }).buffer_unordered(16).filter_map(|value| async move { value }).collect().await
}

async fn known_devices(connection: &Connection, objects: &zbus::fdo::ManagedObjects) -> Vec<KnownDevice> {
    let paths = objects.iter().filter(|(_, interfaces)| interfaces.keys().any(|name| name.as_str() == "org.bluez.Device1"))
        .map(|(path, _)| path.as_str().to_owned()).collect::<Vec<_>>();
    read_devices(connection, paths).await
}

fn adapter_paths(objects: &zbus::fdo::ManagedObjects) -> Vec<String> {
    objects.iter().filter(|(_, interfaces)| interfaces.keys().any(|name| name.as_str() == "org.bluez.Adapter1"))
        .map(|(path, _)| path.as_str().to_owned()).collect()
}

fn address_path(adapter: &str, mac: Mac) -> String {
    format!("{adapter}/dev_{}", mac.to_string().replace(':', "_"))
}

// Prefer direct access to the already configured address, independently of
// whether BlueZ included its Device1 object in the ObjectManager snapshot.
async fn lookup_saved(connection: &Connection, objects: &zbus::fdo::ManagedObjects, mac: Mac) -> Result<Option<String>, String> {
    let paths = adapter_paths(objects).iter().map(|adapter| address_path(adapter, mac)).collect::<Vec<_>>();
    let mut devices = read_devices(connection, paths).await;
    // Include alternate object-path spellings with the same current address.
    // Never use a path suffix alone as proof of the remote identity.
    let mut other = known_devices(connection, objects).await;
    other.retain(|d| !devices.iter().any(|direct| direct.path == d.path));
    devices.extend(other);
    paired_path(&devices, mac)
}

fn paired_path(devices: &[KnownDevice], mac: Mac) -> Result<Option<String>, String> {
    let matches: Vec<_> = devices.iter().filter(|d| d.candidate.mac == mac).collect();
    match matches.as_slice() {
        [] => Ok(None),
        [record] if record.candidate.paired => Ok(Some(record.path.clone())),
        [_] => Err(format!("Saved Bluetooth target {mac} is exposed by BlueZ but its existing bond is not marked paired. No pairing or commands performed.")),
        _ => Err(format!("Saved Bluetooth target {mac} is ambiguous across adapters. No commands performed.")),
    }
}

/// One explicitly requested research session, bound to the exact saved
/// already-paired device. No alternate devices or pairing/trust changes.
pub(crate) struct WakeSession {
    connection: Connection,
    path: String,
    mac: Mac,
}

impl WakeSession {
    pub(crate) async fn open(mac: Mac) -> Result<Self, String> {
        timeout(Duration::from_secs(40), Self::open_inner(mac)).await
            .map_err(|_| "Saved Bluetooth transport preparation timed out; no wake sequence executed.".to_owned())?
    }

    async fn open_inner(mac: Mac) -> Result<Self, String> {
        let connection = Connection::system().await.map_err(|e| format!("System D-Bus unavailable: {e}"))?;
        let manager = ObjectManagerProxy::new(&connection, "org.bluez", "/").await.map_err(|e| format!("BlueZ unavailable: {e}"))?;
        let objects = manager.get_managed_objects().await.map_err(|e| format!("Cannot enumerate BlueZ adapters: {e}"))?;
        let path = if let Some(path) = lookup_saved(&connection, &objects, mac).await? {
            path
        } else {
            // Recover only the configured device's record when it is missing.
            // This is a finite address-filtered refresh, not a pairing flow.
            let mut powered = Vec::new();
            for path in adapter_paths(&objects) {
                let adapter = Proxy::new(&connection, "org.bluez", path.as_str(), "org.bluez.Adapter1").await.map_err(|e| e.to_string())?;
                if adapter.get_property::<bool>("Powered").await.map_err(|e| e.to_string())? { powered.push(path); }
            }
            let [adapter_path] = powered.as_slice() else {
                return Err("Cannot refresh the saved device: exactly one powered Bluetooth adapter is required.".into());
            };
            let adapter = Proxy::new(&connection, "org.bluez", adapter_path.as_str(), "org.bluez.Adapter1").await.map_err(|e| e.to_string())?;
            let address = mac.to_string();
            let filter: HashMap<&str, Value<'_>> = HashMap::from([
                ("Pattern", Value::from(address.as_str())), ("Transport", Value::from("auto"))
            ]);
            timeout(Duration::from_secs(4), adapter.call::<_, _, ()>("SetDiscoveryFilter", &(filter,))).await
                .map_err(|_| "Saved-address refresh filter timed out.")?.map_err(|e| format!("Saved-address refresh filter failed: {e}"))?;
            timeout(Duration::from_secs(4), adapter.call::<_, _, ()>("StartDiscovery", &())).await
                .map_err(|_| "Saved-address refresh could not start.")?.map_err(|e| format!("Saved-address refresh failed: {e}"))?;
            let result = async {
                let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
                loop {
                    let snapshot = manager.get_managed_objects().await.map_err(|e| e.to_string())?;
                    if let Some(path) = lookup_saved(&connection, &snapshot, mac).await? { break Ok(path); }
                    if tokio::time::Instant::now() >= deadline {
                        break Err(format!("BlueZ has no paired device record for saved target {mac}, even after an address-filtered refresh. No wake sequence executed."));
                    }
                    sleep(Duration::from_millis(500)).await;
                }
            }.await;
            let stopped = timeout(Duration::from_secs(3), adapter.call::<_, _, ()>("StopDiscovery", &())).await;
            if !matches!(stopped, Ok(Ok(()))) {
                return Err("Saved-address refresh cleanup failed; closing the session.".into());
            }
            result?
        };
        drop(manager);
        Ok(Self { connection, path, mac })
    }

    pub(crate) async fn check(&self) -> Result<(), String> {
        let proxy = Proxy::new(&self.connection, "org.bluez", self.path.as_str(), "org.bluez.Device1").await.map_err(|e| e.to_string())?;
        let address: String = proxy.get_property("Address").await.map_err(|e| e.to_string())?;
        if Mac::parse(&address)? != self.mac || !proxy.get_property::<bool>("Paired").await.map_err(|e| e.to_string())? {
            return Err("Saved Bluetooth identity or pairing changed; aborting remaining Bluetooth tests.".into());
        }
        Ok(())
    }

    pub(crate) async fn attempt(&self, action: Action) -> Result<String, String> {
        self.check().await?;
        timeout(Duration::from_secs(40), async {
            match action {
                Action::WakeNebula => crate::nebula_ble::wake_connection(&self.connection, &self.path, self.mac).await,
                Action::TestNebula(power, mode) => crate::nebula_ble::test_key(&self.connection, &self.path, self.mac, power, mode).await,
            }
        }).await.map_err(|_| "Bluetooth attempt timed out; outcome unknown.".to_owned())?
    }
}

// Normal applet operations never start discovery, pair or choose another
// address. The explicitly invoked research session retains its own refresh.
async fn open_saved(mac: Mac) -> Result<WakeSession, String> {
    let connection = Connection::system().await.map_err(|e| format!("System D-Bus unavailable: {e}"))?;
    let manager = ObjectManagerProxy::new(&connection, "org.bluez", "/").await.map_err(|e| format!("BlueZ unavailable: {e}"))?;
    let objects = manager.get_managed_objects().await.map_err(|e| format!("Cannot enumerate BlueZ devices: {e}"))?;
    let path = lookup_saved(&connection, &objects, mac).await?
        .ok_or_else(|| format!("No paired BlueZ record for saved address {mac}. Manage pairing in COSMIC Bluetooth settings, then refresh paired devices in the applet."))?;
    drop(manager);
    let session = WakeSession { connection, path, mac };
    session.check().await?;
    Ok(session)
}

pub async fn wake(mac: Mac) -> Result<String, String> {
    timeout(Duration::from_secs(20), async {
        let session = open_saved(mac).await?;
        crate::nebula_ble::wake_connection(&session.connection, &session.path, session.mac).await
    }).await.map_err(|_| "Bluetooth wake timed out; connection state may be unknown.".to_owned())?
}

pub async fn probe(mac: Mac) -> Result<String, String> {
    timeout(Duration::from_secs(40), async {
        let session = open_saved(mac).await?;
        crate::nebula_ble::probe(&session.connection, &session.path, session.mac).await
    }).await.map_err(|_| "Bluetooth diagnostic timed out; connection state may be unknown.".to_owned())?
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn direct_paths_use_only_the_configured_mac_and_adapter() {
        let mac = Mac::parse("02:00:00:00:00:01").unwrap();
        assert_eq!(address_path("/org/bluez/hci3", mac), "/org/bluez/hci3/dev_02_00_00_00_00_01");
    }
    #[test]
    fn address_matching_does_not_depend_on_path_suffix() {
        let mac = Mac::parse("02:00:00:00:00:01").unwrap();
        let other = Mac::parse("02:00:00:00:00:02").unwrap();
        let record = |path: &str, address| KnownDevice { path: path.into(), candidate: Candidate { mac: address, name: "test".into(), paired: true } };
        let devices = vec![record("/org/bluez/hci0/dev_02_00_00_00_00_02", mac), record("/org/bluez/hci0/dev_02_00_00_00_00_01", other)];
        assert_eq!(paired_path(&devices, mac).unwrap().as_deref(), Some("/org/bluez/hci0/dev_02_00_00_00_00_02"));
        assert_eq!(paired_path(&devices, Mac::parse("02:00:00:00:00:03").unwrap()).unwrap(), None);
        let ambiguous = vec![devices[0].clone(), record("/org/bluez/hci1/dev_02_00_00_00_00_01", mac)];
        assert!(paired_path(&ambiguous, mac).is_err());
        assert!(selectable_devices(&ambiguous).is_empty());
        let mut unpaired = devices[0].clone();
        unpaired.candidate.paired = false;
        assert!(paired_path(&[unpaired.clone()], mac).is_err());
        assert!(selectable_devices(&[unpaired, devices[1].clone()]).iter().all(|d| d.mac == other));
    }
    #[test]
    fn projector_names_are_prioritized_but_never_auto_selected() {
        assert!(!rank("Nebula Capsule 3 Laser"));
        assert!(!rank("CAPSULE"));
        assert!(rank("Other device"));
        assert_eq!(display_name("hello\nworld"), "helloworld");
        assert_eq!(display_name(&"a".repeat(60)).len(), 48);
    }
}
