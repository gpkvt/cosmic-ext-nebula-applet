//! Explicit, local configuration; no discovered device is selected automatically.
use crate::wol::{Mac, parse_destination};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, DirBuilder, File},
    io::{self, Read, Write},
    net::Ipv4Addr,
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Config {
    pub ip: String,
    pub wifi_mac: String,
    pub broadcast: String,
    pub bluetooth_mac: String,
    pub flipper_port: String,
    #[serde(alias = "flipper_restore_unitemp")]
    pub flipper_restore_app: bool,
    pub flipper_app_name: String,
    pub flipper_app_path: String,
    pub call_enabled: bool,
    pub call_mute: bool,
    pub call_pause: bool,
    #[serde(alias = "call_mute_active")]
    pub call_outgoing: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self { ip: String::new(), wifi_mac: String::new(), broadcast: "255.255.255.255".into(), bluetooth_mac: String::new(), flipper_port: String::new(), flipper_restore_app: false, flipper_app_name: String::new(), flipper_app_path: String::new(), call_enabled: false, call_mute: true, call_pause: true, call_outgoing: false }
    }
}

pub fn local_ip(input: &str) -> Result<Ipv4Addr, String> {
    let ip: Ipv4Addr = input.trim().parse().map_err(|_| "Enter the projector's local IPv4 address.")?;
    if ip.is_private() || ip.is_link_local() {
        Ok(ip)
    } else {
        Err("Only private or link-local IPv4 projector addresses are supported.".into())
    }
}

pub fn directory() -> Result<PathBuf, String> {
    let base = std::env::var_os("XDG_CONFIG_HOME").filter(|p| Path::new(p).is_absolute())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .ok_or("Cannot determine the user configuration directory.")?;
    Ok(base.join("cosmic-ext-nebula-applet"))
}

pub(crate) fn secure_directory(path: &Path) -> io::Result<()> {
    DirBuilder::new().recursive(true).mode(0o700).create(path)?;
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_dir() || metadata.permissions().mode() & 0o077 != 0 {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "Applet configuration directory must be a real private directory (0700)"));
    }
    Ok(())
}

pub(crate) fn read_private(path: &Path, max: u64) -> io::Result<Vec<u8>> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_file() || metadata.permissions().mode() & 0o077 != 0 {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "Configuration file must be a private regular file (0600)"));
    }
    let mut bytes = Vec::new();
    File::open(path)?.take(max + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "Configuration file too large"));
    }
    Ok(bytes)
}

pub(crate) fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let parent = path.parent().ok_or_else(|| io::Error::other("Missing configuration directory"))?;
    secure_directory(parent)?;
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    temp.as_file().set_permissions(fs::Permissions::from_mode(0o600))?;
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    temp.persist(path).map_err(|error| error.error)?;
    Ok(())
}

impl Config {
    pub fn validated(&self) -> Result<Self, String> {
        let ip = if self.ip.trim().is_empty() { String::new() } else { local_ip(&self.ip)?.to_string() };
        let wifi_mac = if self.wifi_mac.trim().is_empty() { String::new() } else { Mac::wifi(&self.wifi_mac)?.to_string() };
        let bluetooth_mac = if self.bluetooth_mac.trim().is_empty() { String::new() } else { Mac::parse(&self.bluetooth_mac)?.to_string() };
        let broadcast = parse_destination(&self.broadcast)?.to_string();
        if self.call_enabled && ip.is_empty() { return Err("Call interruption needs a saved projector IP address.".into()); }
        if self.call_enabled && !self.call_pause && !self.call_mute { return Err("Select at least one call interruption action.".into()); }
        let flipper_port = self.flipper_port.trim();
        if !flipper_port.is_empty() && !crate::flipper::valid_port(flipper_port) {
            return Err("Enter the Flipper Zero path under /dev/serial/by-id/.".into());
        }
        let flipper_app_name = self.flipper_app_name.trim();
        let flipper_app_path = self.flipper_app_path.trim();
        if (!flipper_app_name.is_empty() && !crate::flipper::valid_loader_value(flipper_app_name))
            || (!flipper_app_path.is_empty() && !crate::flipper::valid_app_path(flipper_app_path))
        {
            return Err("Enter a Flipper app name and an absolute /ext/ path to a .fap file.".into());
        }
        Ok(Self { ip, wifi_mac, broadcast, bluetooth_mac, flipper_port: flipper_port.into(), flipper_restore_app: self.flipper_restore_app, flipper_app_name: flipper_app_name.into(), flipper_app_path: flipper_app_path.into(), call_enabled: self.call_enabled, call_mute: self.call_mute, call_pause: self.call_pause, call_outgoing: self.call_outgoing })
    }

    pub fn flipper_app_restore(&self) -> Option<crate::flipper::AppRestore> {
        // Automatic detection does not need an opt-in. An explicitly saved
        // name/path pair can disambiguate apps outside the standard directory.
        (self.flipper_restore_app && crate::flipper::valid_loader_value(&self.flipper_app_name)
            && crate::flipper::valid_app_path(&self.flipper_app_path)).then(|| crate::flipper::AppRestore {
            name: self.flipper_app_name.clone(),
            path: self.flipper_app_path.clone(),
        })
    }

    pub fn path() -> Result<PathBuf, String> {
        Ok(directory()?.join("config.json"))
    }

    pub fn load() -> Result<Self, String> {
        Self::load_from(&Self::path()?)
    }

    fn load_from(path: &Path) -> Result<Self, String> {
        match read_private(path, 8192) {
            Ok(bytes) => serde_json::from_slice::<Self>(&bytes).map_err(|e| format!("Invalid settings: {e}"))?.validated(),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(format!("Cannot read settings: {e}")),
        }
    }

    pub fn save(&self) -> Result<Self, String> {
        self.save_to(&Self::path()?)
    }

    fn save_to(&self, path: &Path) -> Result<Self, String> {
        let valid = self.validated()?;
        // Do not replace an unreadable or corrupt existing file with defaults.
        // The atomic writer keeps the last valid settings if validation fails.
        let previous = Self::load_from(path)?;
        if path.exists() && previous == valid { return Ok(valid); }
        let bytes = serde_json::to_vec_pretty(&valid).map_err(|e| e.to_string())?;
        write_private(path, &bytes).map_err(|e| format!("Cannot save settings: {e}"))?;
        Ok(valid)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn round_trip_and_private_permissions() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app/config.json");
        let config = Config { ip: "192.168.1.15".into(), wifi_mac: "02123456789a".into(), flipper_restore_app: true, ..Config::default() };
        let saved = config.save_to(&path).unwrap();
        assert_eq!(saved.wifi_mac, "02:12:34:56:78:9A");
        assert!(saved.flipper_restore_app);
        assert_eq!(Config::load_from(&path).unwrap(), saved);
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(fs::metadata(path.parent().unwrap()).unwrap().permissions().mode() & 0o777, 0o700);
    }
    #[test]
    fn rejects_public_target_and_preserves_saved_config() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app/config.json");
        let original = Config::default().save_to(&path).unwrap();
        let invalid = Config { ip: "1.1.1.1".into(), ..original.clone() };
        assert!(invalid.save_to(&path).is_err());
        assert_eq!(Config::load_from(&path).unwrap(), original);
    }
    #[test]
    fn exact_flipper_app_mapping_is_optional_and_validated() {
        assert!(Config::default().flipper_app_restore().is_none());
        let mut config = Config {
            flipper_app_name: "Temp sensors reader".into(),
            flipper_app_path: "/ext/apps/GPIO/unitemp.fap".into(),
            ..Config::default()
        };
        assert!(config.flipper_app_restore().is_none());
        config.flipper_restore_app = true;
        let mapping = config.flipper_app_restore().unwrap();
        assert_eq!(mapping.name, "Temp sensors reader");
        assert_eq!(mapping.path, "/ext/apps/GPIO/unitemp.fap");
        config.flipper_app_path = "/ext/apps/../unitemp.fap".into();
        assert!(config.flipper_app_restore().is_none());
    }

    #[test]
    fn desktop_integration_is_opt_in() {
        let config: Config = serde_json::from_str(r#"{}"#).unwrap();
        assert!(!config.flipper_restore_app);
        let legacy: Config = serde_json::from_str(r#"{"flipper_restore_unitemp":true}"#).unwrap();
        assert!(legacy.flipper_restore_app);
        assert!(legacy.flipper_app_path.is_empty());
        assert!(!config.call_enabled && config.call_mute && config.call_pause && !config.call_outgoing);
        assert!(Config { call_enabled: true, ..config }.validated().is_err());
    }
    #[test]
    fn outgoing_calls_share_actions_and_preserve_legacy_opt_in() {
        let config = Config {
            ip: "192.168.1.20".into(), call_enabled: true,
            call_pause: false, call_mute: true, call_outgoing: true,
            ..Config::default()
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app/config.json");
        assert_eq!(config.save_to(&path).unwrap(), config);
        assert_eq!(Config::load_from(&path).unwrap(), config);
        assert!(Config { call_mute: false, ..config.clone() }.validated().is_err());
        let legacy: Config = serde_json::from_str(r#"{"call_mute_active":true}"#).unwrap();
        assert!(legacy.call_outgoing);
    }

    #[test]
    fn malformed_settings_are_not_silently_discarded() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app/config.json");
        write_private(&path, b"not-json").unwrap();
        assert!(Config::load_from(&path).is_err());
        assert!(Config::default().save_to(&path).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"not-json");
    }

    #[test]
    fn all_settings_survive_reopening_and_invalid_edit_preserves_last_good() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app/config.json");
        let mut config = Config {
            ip: "192.168.1.20".into(),
            wifi_mac: "02:12:34:56:78:9a".into(),
            broadcast: "192.168.1.255".into(),
            bluetooth_mac: "aa:bb:cc:dd:ee:ff".into(),
            flipper_port: "/dev/serial/by-id/usb-Flipper_Devices_Inc._Fixture-if00".into(),
            flipper_restore_app: true,
            flipper_app_name: "Example".into(),
            flipper_app_path: "/ext/apps/Example.fap".into(),
            call_enabled: true, call_pause: false, call_mute: true, call_outgoing: true,
        };
        let persisted = config.save_to(&path).unwrap();
        assert_eq!(Config::load_from(&path).unwrap(), persisted);
        config.bluetooth_mac = "11".into();
        assert!(config.save_to(&path).is_err());
        assert_eq!(Config::load_from(&path).unwrap(), persisted);
        config.bluetooth_mac = "02:00:00:00:00:01".into();
        config.call_pause = true;
        config.call_mute = false;
        let updated = config.save_to(&path).unwrap();
        assert_eq!(Config::load_from(&path).unwrap(), updated);
        assert_ne!(persisted, updated);
    }
}
