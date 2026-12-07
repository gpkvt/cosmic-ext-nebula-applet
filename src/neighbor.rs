//! Learn the MAC only after a PIN-authenticated remote connection. Linux
//! routing/neighbour information is a local-link observation, not cryptographic
//! proof of a MAC (proxy ARP is possible). Never learn from mDNS or TCP alone.
use crate::{config::{directory, read_private, write_private}, wol::Mac};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{net::Ipv4Addr, path::PathBuf, time::{Duration, SystemTime, UNIX_EPOCH}};
use tokio::{process::Command, time::timeout};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
struct Link {
    dev: String,
    index: u64,
    address: String,
    source: Ipv4Addr,
    broadcast: Ipv4Addr,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Cache {
    link: Link,
    mac: String,
    pin: [u8; 32],
    seen: u64,
}

const MAX_AGE: u64 = 30 * 24 * 60 * 60;
const MAX_OUTPUT: usize = 64 * 1024;

fn now() -> Option<u64> {
    Some(SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs())
}

fn fingerprint(pin: &[u8]) -> [u8; 32] { Sha256::digest(pin).into() }

fn path(ip: Ipv4Addr) -> Result<PathBuf, String> {
    Ok(directory()?.join(format!("wake-mac-{ip}.json")))
}

fn load(ip: Ipv4Addr) -> Option<Cache> {
    let bytes = read_private(&path(ip).ok()?, 8192).ok()?;
    serde_json::from_slice(&bytes).ok()
}

pub(crate) fn forget(ip: Ipv4Addr) -> Result<(), String> {
    match std::fs::remove_file(path(ip)?) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("Cannot clear automatic MAC cache: {e}")),
    }
}

async fn ip_json(args: &[&str]) -> Option<Value> {
    let output = timeout(Duration::from_secs(1), Command::new("ip")
        .args(args).kill_on_drop(true).output()).await.ok()?.ok()?;
    if !output.status.success() || output.stdout.len() > MAX_OUTPUT { return None; }
    serde_json::from_slice(&output.stdout).ok()
}

fn single(value: &Value) -> Option<&Value> {
    let rows = value.as_array()?;
    if rows.len() == 1 { rows.first() } else { None }
}

fn route_fields(route: &Value) -> Option<(&str, Ipv4Addr)> {
    if route.get("gateway").is_some() || route.get("via").is_some()
        || route.get("nexthops").is_some() || route.get("encap").is_some()
        || route.get("type").is_some_and(|t| t != "unicast") { return None; }
    let dev = route["dev"].as_str()?;
    if dev.is_empty() || dev == "lo" { return None; }
    let src = route["prefsrc"].as_str().or_else(|| route["src"].as_str())?.parse().ok()?;
    Some((dev, src))
}

fn parse_link(route: &Value, iface: &Value, target: Ipv4Addr) -> Option<Link> {
    let (dev, source) = route_fields(route)?;
    if iface["ifname"].as_str()? != dev || iface["link_type"] != "ether" { return None; }
    let flags = iface["flags"].as_array()?;
    if !flags.iter().any(|flag| flag == "BROADCAST") || !flags.iter().any(|flag| flag == "UP")
        || flags.iter().any(|flag| flag == "NOARP" || flag == "POINTOPOINT") { return None; }
    let address = Mac::wifi(iface["address"].as_str()?).ok()?.to_string();
    let mut addresses = iface["addr_info"].as_array()?.iter().filter(|a| a["family"] == "inet" && a["local"].as_str().and_then(|v| v.parse::<Ipv4Addr>().ok()) == Some(source));
    let entry = addresses.next()?;
    if addresses.next().is_some() { return None; }
    let prefix = entry["prefixlen"].as_u64()?;
    if !(1..=30).contains(&prefix) { return None; }
    let mask = u32::MAX << (32 - prefix);
    let network = u32::from(source) & mask;
    let broadcast: Ipv4Addr = entry["broadcast"].as_str()?.parse().ok()?;
    if (u32::from(target) & mask) != network || target == source
        || u32::from(target) == network || target == broadcast
        || u32::from(broadcast) != (network | !mask) { return None; }
    Some(Link { dev: dev.into(), index: iface["ifindex"].as_u64()?, address, source, broadcast })
}

async fn link(ip: Ipv4Addr) -> Option<Link> {
    if !(ip.is_private() || ip.is_link_local()) { return None; }
    let address = ip.to_string();
    let routes = ip_json(&["-4", "-j", "route", "get", &address]).await?;
    let route = single(&routes)?;
    let (dev, _) = route_fields(route)?;
    let interfaces = ip_json(&["-j", "addr", "show", "dev", dev]).await?;
    parse_link(route, single(&interfaces)?, ip)
}

fn parse_neighbor(value: &Value, ip: Ipv4Addr, link: &Link, fresh: bool) -> Result<Option<Mac>, ()> {
    let rows = value.as_array().ok_or(())?;
    if rows.is_empty() { return Ok(None); }
    let row = single(value).ok_or(())?;
    if row["dst"].as_str().and_then(|v| v.parse::<Ipv4Addr>().ok()) != Some(ip)
        || row.get("dev").is_some_and(|dev| dev.as_str() != Some(link.dev.as_str()))
        || row.get("proxy").is_some() || row["flags"].as_array().is_some_and(|flags| flags.iter().any(|f| f.as_str().is_some_and(|s| s.eq_ignore_ascii_case("proxy")))) {
        return Err(());
    }
    let states = row["state"].as_array().ok_or(())?;
    if states.iter().any(|s| s == "FAILED" || s == "INCOMPLETE" || s == "NONE") { return Ok(None); }
    if fresh && !states.iter().any(|s| s == "REACHABLE") { return Ok(None); }
    if !states.iter().any(|s| s == "REACHABLE" || s == "STALE" || s == "DELAY" || s == "PROBE" || s == "PERMANENT") { return Err(()); }
    let mac = Mac::wifi(row["lladdr"].as_str().ok_or(())?).map_err(|_| ())?;
    if mac.to_string() == link.address { return Err(()); }
    Ok(Some(mac))
}

async fn neighbor(ip: Ipv4Addr, link: &Link, fresh: bool) -> Result<Option<Mac>, ()> {
    let value = ip_json(&["-4", "-j", "neigh", "show", "to", &ip.to_string(), "dev", &link.dev]).await.ok_or(())?;
    parse_neighbor(&value, ip, link, fresh)
}

/// Only called after a successful pinned remote handshake; no packet probing.
/// Recheck link context before committing the observation.
pub(crate) async fn learn(ip: Ipv4Addr, pin: &[u8]) -> Option<Mac> {
    let route = link(ip).await?;
    let mac = neighbor(ip, &route, true).await.ok()??;
    if link(ip).await? != route { return None; }
    let record = Cache { link: route, mac: mac.to_string(), pin: fingerprint(pin), seen: now()? };
    let bytes = serde_json::to_vec(&record).ok()?;
    write_private(&path(ip).ok()?, &bytes).ok()?;
    Some(mac)
}

pub(crate) fn last_known(ip: Ipv4Addr, pin: &[u8]) -> Option<Mac> {
    let record = load(ip)?;
    valid_cache(&record, pin, now()?)
}

fn valid_cache(record: &Cache, pin: &[u8], now: u64) -> Option<Mac> {
    if record.pin != fingerprint(pin) || now.checked_sub(record.seen)? > MAX_AGE { return None; }
    Mac::wifi(&record.mac).ok()
}

fn valid_broadcast_route(route: &Value, link: &Link) -> bool {
    route["type"] == "broadcast" && route["dev"].as_str() == Some(link.dev.as_str())
        && route.get("gateway").is_none() && route.get("via").is_none()
        && route.get("nexthops").is_none() && route.get("encap").is_none()
}

async fn check_broadcast_route(link: &Link, destination: Ipv4Addr, port: u16) -> Result<(), String> {
    let routes = ip_json(&["-4", "-j", "route", "get", &destination.to_string(), "from", &link.source.to_string(), "ipproto", "udp", "dport", &port.to_string()])
        .await.ok_or("Cannot resolve the local UDP broadcast route; check LAN/VPN routing.")?;
    if !single(&routes).is_some_and(|route| valid_broadcast_route(route, link)) {
        return Err("Broadcast route does not use the projector's local interface; check LAN/VPN routing.".into());
    }
    Ok(())
}

fn broadcast_destinations(link: &Link, requested: Ipv4Addr) -> Vec<Ipv4Addr> {
    if requested == Ipv4Addr::BROADCAST {
        vec![link.broadcast, Ipv4Addr::BROADCAST]
    } else if requested == link.broadcast {
        vec![requested]
    } else {
        Vec::new()
    }
}

pub(crate) struct WakePlan {
    pub source: Ipv4Addr,
    pub interface: String,
    pub endpoints: Vec<std::net::SocketAddrV4>,
    pub rejected: Vec<String>,
}

async fn wake_plan(link: Link, requested: Ipv4Addr) -> Result<WakePlan, String> {
    let destinations = broadcast_destinations(&link, requested);
    if destinations.is_empty() {
        return Err(format!("Configured broadcast {requested} differs from the projector subnet broadcast {}. Use automatic broadcast selection or correct the address.", link.broadcast));
    }
    let mut endpoints = Vec::new();
    let mut rejected = Vec::new();
    for destination in destinations {
        for port in crate::wol::WAKE_PORTS {
            let endpoint = std::net::SocketAddrV4::new(destination, port);
            match check_broadcast_route(&link, destination, port).await {
                Ok(()) => endpoints.push(endpoint),
                Err(error) => rejected.push(format!("{endpoint}: {error}")),
            }
        }
    }
    if endpoints.is_empty() {
        return Err(format!("No eligible wake route via {} (source {}): {}", link.dev, link.source, rejected.join("; ")));
    }
    Ok(WakePlan { source: link.source, interface: link.dev, endpoints, rejected })
}

/// A manual MAC requires no pairing or live ARP entry; preserve local routing.
pub(crate) async fn manual_target(ip: Ipv4Addr, requested: Ipv4Addr) -> Result<WakePlan, String> {
    let route = link(ip).await.ok_or_else(|| format!("No direct broadcast-capable local IPv4 route to saved projector IP {ip}; check LAN/VPN routing."))?;
    wake_plan(route, requested).await
}

/// Validate the learned MAC against its paired identity, local link and neighbours.
pub(crate) async fn target(ip: Ipv4Addr, pin: &[u8], requested: Ipv4Addr) -> Result<(Mac, WakePlan), String> {
    let record = load(ip).ok_or("No learned MAC; use Status while awake or set the manual Wi-Fi MAC.")?;
    let mac = valid_cache(&record, pin, now().ok_or("Cannot read cache time.")?).ok_or("Learned MAC expired or pairing changed; refresh Status or set a manual MAC.")?;
    let route = link(ip).await.ok_or_else(|| format!("No direct local route to saved projector IP {ip}; check LAN/VPN routing."))?;
    if route != record.link {
        return Err("Local link changed since MAC learning; refresh Status while awake.".into());
    }
    if neighbor(ip, &route, false).await.map_err(|_| "Cannot validate the cached neighbour; use the manual Wi-Fi MAC.")?.is_some_and(|observed| observed != mac) {
        return Err("Current neighbour MAC conflicts with learned MAC; refresh Status while awake.".into());
    }
    Ok((mac, wake_plan(route, requested).await?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn route() -> Value { json!({"dev":"wlan0","prefsrc":"192.168.1.10"}) }
    fn iface() -> Value { json!({"ifname":"wlan0","ifindex":3,"link_type":"ether","address":"02:00:00:00:00:10","flags":["UP","BROADCAST"],"addr_info":[{"family":"inet","local":"192.168.1.10","prefixlen":24,"broadcast":"192.168.1.255"}]}) }
    fn projector() -> Ipv4Addr { Ipv4Addr::new(192,168,1,20) }
    #[test]
    fn only_direct_ethernet_subnet_is_eligible() {
        let good = parse_link(&route(), &iface(), projector()).unwrap();
        assert_eq!(good.broadcast, Ipv4Addr::new(192,168,1,255));
        assert!(parse_link(&json!({"dev":"wlan0","prefsrc":"192.168.1.10","gateway":"192.168.1.1"}), &iface(), projector()).is_none());
        assert!(parse_link(&route(), &iface(), Ipv4Addr::new(192,168,2,20)).is_none());
        assert!(parse_link(&route(), &iface(), good.broadcast).is_none());
        let mut tunnel = iface(); tunnel["flags"] = json!(["UP","NOARP","POINTOPOINT"]);
        assert!(parse_link(&route(), &tunnel, projector()).is_none());
    }
    #[test]
    fn manual_and_cached_wake_share_subnet_broadcast_validation() {
        let link = parse_link(&route(), &iface(), projector()).unwrap();
        assert_eq!(broadcast_destinations(&link, Ipv4Addr::BROADCAST), vec![link.broadcast, Ipv4Addr::BROADCAST]);
        assert_eq!(broadcast_destinations(&link, link.broadcast), vec![link.broadcast]);
        assert!(broadcast_destinations(&link, Ipv4Addr::new(192,168,2,255)).is_empty());
        assert!(broadcast_destinations(&link, projector()).is_empty());
        assert!(valid_broadcast_route(&json!({"type":"broadcast","dev":"wlan0"}), &link));
        assert!(!valid_broadcast_route(&json!({"type":"broadcast","dev":"tun0"}), &link));
        assert!(!valid_broadcast_route(&json!({"type":"unicast","dev":"wlan0"}), &link));
        assert!(!valid_broadcast_route(&json!({"type":"broadcast","dev":"wlan0","gateway":"192.168.1.1"}), &link));
    }
    #[test]
    fn learn_only_reachable_individual_mac() {
        let link = parse_link(&route(), &iface(), projector()).unwrap();
        let mut row = json!({"dst":projector().to_string(),"dev":"wlan0","lladdr":"02:12:34:56:78:9a","state":["REACHABLE"]});
        let mac = Mac::wifi("02:12:34:56:78:9a").unwrap();
        assert_eq!(parse_neighbor(&json!([row.clone()]), projector(), &link, true), Ok(Some(mac)));
        row["state"] = json!(["STALE"]);
        assert_eq!(parse_neighbor(&json!([row.clone()]), projector(), &link, true), Ok(None));
        assert_eq!(parse_neighbor(&json!([row.clone()]), projector(), &link, false), Ok(Some(mac)));
        row.as_object_mut().unwrap().remove("dev");
        assert_eq!(parse_neighbor(&json!([row.clone()]), projector(), &link, false), Ok(Some(mac)));
        row["dev"] = json!("tun0");
        assert!(parse_neighbor(&json!([row]), projector(), &link, false).is_err());
    }
    #[test]
    fn cache_is_bound_to_pairing_and_has_expiry() {
        let record = Cache { link: parse_link(&route(), &iface(), projector()).unwrap(), mac: "02:12:34:56:78:9a".into(), pin: fingerprint(b"pin"), seen: 100 };
        assert!(valid_cache(&record, b"pin", 101).is_some());
        assert!(valid_cache(&record, b"other", 101).is_none());
        assert!(valid_cache(&record, b"pin", 99).is_none());
        assert!(valid_cache(&record, b"pin", 101 + MAX_AGE).is_none());
    }
}
