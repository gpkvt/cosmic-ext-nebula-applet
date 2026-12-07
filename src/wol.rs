//! Standard Wake-on-LAN datagram construction. WLAN firmware support is not assumed.
use std::{io, net::{Ipv4Addr, SocketAddrV4, UdpSocket}, time::Duration};

pub(crate) const WAKE_PORTS: [u16; 2] = [9, 7];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Mac(pub [u8; 6]);

impl Mac {
    pub fn parse(input: &str) -> Result<Self, String> {
        let input = input.trim();
        let hex = if input.len() == 17 {
            let separator = input.as_bytes()[2];
            if !matches!(separator, b':' | b'-') || ![2, 5, 8, 11, 14].iter().all(|i| input.as_bytes()[*i] == separator) {
                return Err("Use six hexadecimal octets, separated by colons or hyphens.".into());
            }
            input.chars().filter(|c| *c != char::from(separator)).collect::<String>()
        } else {
            input.to_owned()
        };
        if hex.len() != 12 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("Invalid MAC address.".into());
        }
        let mut bytes = [0; 6];
        for (i, byte) in bytes.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&hex[2*i..2*i+2], 16).map_err(|_| "Invalid MAC address.")?;
        }
        if bytes == [0; 6] || bytes == [255; 6] {
            return Err("The MAC address must identify a device.".into());
        }
        Ok(Self(bytes))
    }

    pub fn wifi(input: &str) -> Result<Self, String> {
        let mac = Self::parse(input)?;
        if mac.0[0] & 1 != 0 {
            return Err("Wake requires the projector's individual Wi-Fi MAC, not a multicast MAC.".into());
        }
        Ok(mac)
    }

    pub fn packet(self) -> [u8; 102] {
        let mut packet = [255; 102];
        for chunk in packet[6..].chunks_exact_mut(6) {
            chunk.copy_from_slice(&self.0);
        }
        packet
    }
}

impl std::fmt::Display for Mac {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let [a,b,c,d,e,g] = self.0;
        write!(f, "{a:02X}:{b:02X}:{c:02X}:{d:02X}:{e:02X}:{g:02X}")
    }
}

pub fn parse_destination(input: &str) -> Result<Ipv4Addr, String> {
    let ip: Ipv4Addr = input.trim().parse().map_err(|_| "Enter an IPv4 broadcast address.")?;
    if ip == Ipv4Addr::BROADCAST || ip.is_private() || ip.is_link_local() {
        Ok(ip)
    } else {
        Err("Wake destination must be a local IPv4 address or 255.255.255.255.".into())
    }
}

fn send(mac: Mac, destination: SocketAddrV4, source: Option<Ipv4Addr>) -> io::Result<()> {
    let socket = UdpSocket::bind((source.unwrap_or(Ipv4Addr::UNSPECIFIED), 0))?;
    socket.set_broadcast(true)?;
    socket.set_write_timeout(Some(Duration::from_secs(2)))?;
    if socket.send_to(&mac.packet(), destination)? != 102 {
        return Err(io::Error::other("Incomplete magic packet"));
    }
    Ok(())
}

pub async fn wake(mac: Mac, destination: Ipv4Addr) -> Result<(), String> {
    wake_from(mac, destination, None).await
}

pub(crate) async fn wake_from(mac: Mac, destination: Ipv4Addr, source: Option<Ipv4Addr>) -> Result<(), String> {
    tokio::task::spawn_blocking(move || send(mac, SocketAddrV4::new(destination, 9), source))
        .await.map_err(|_| "Wake task failed.".to_string())?
        .map_err(|e| format!("Could not transmit magic packet: {e}"))
}

/// Send one standard datagram per eligible endpoint; report partial failures.
/// Never claim that a successful local socket write woke the device.
pub(crate) async fn wake_endpoints(mac: Mac, endpoints: Vec<SocketAddrV4>, source: Option<Ipv4Addr>) -> Result<String, String> {
    tokio::task::spawn_blocking(move || {
        let mut sent = Vec::new();
        let mut failed = Vec::new();
        for endpoint in endpoints {
            match send(mac, endpoint, source) {
                Ok(()) => sent.push(endpoint.to_string()),
                Err(error) => failed.push(format!("{endpoint}: {error}")),
            }
        }
        let source = source.map(|ip| ip.to_string()).unwrap_or_else(|| "kernel-selected source".into());
        if sent.is_empty() {
            return Err(format!("No magic packet transmitted from {source}: {}", failed.join("; ")));
        }
        let mut report = format!("Magic packets for {mac} sent from {source} to {}; wake not confirmed.", sent.join(", "));
        if !failed.is_empty() {
            report.push_str(&format!(" Send failures: {}.", failed.join("; ")));
        }
        Ok(report)
    }).await.map_err(|_| "Wake task failed.".to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_standard_magic_packet() {
        let mac = Mac::wifi("02:12:34:56:78:9a").unwrap();
        let packet = mac.packet();
        assert_eq!(&packet[..6], &[255; 6]);
        for chunk in packet[6..].chunks_exact(6) {
            assert_eq!(chunk, &[2, 0x12, 0x34, 0x56, 0x78, 0x9a]);
        }
        assert_eq!(packet.len(), 102);
    }
    #[test]
    fn rejects_invalid_and_group_wifi_addresses() {
        for input in ["", "AA-BB:CC-DD-EE-FF", "02:1:34:56:78:9A", "zzzzzzzzzzzz", "00:00:00:00:00:00", "FF:FF:FF:FF:FF:FF", "01:00:00:00:00:01", "éééééééé"] {
            assert!(Mac::wifi(input).is_err(), "{input}");
        }
        assert_eq!(Mac::wifi("02123456789a").unwrap(), Mac::wifi("02-12-34-56-78-9A").unwrap());
        assert_eq!(Mac::wifi("02123456789a").unwrap().to_string(), "02:12:34:56:78:9A");
    }
    #[test]
    fn destination_is_local() {
        for input in ["255.255.255.255", "192.168.10.255", "10.1.2.255"] {
            assert!(parse_destination(input).is_ok());
        }
        for input in ["8.8.8.8", "224.1.2.3", "0.0.0.0", "127.0.0.1", "::1"] {
            assert!(parse_destination(input).is_err());
        }
    }
    #[tokio::test]
    async fn wake_endpoints_sends_one_exact_datagram_to_each_receiver() {
        let first = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let second = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let endpoints = [&first, &second].into_iter().map(|socket| {
            let std::net::SocketAddr::V4(address) = socket.local_addr().unwrap() else { panic!("expected IPv4") };
            socket.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            address
        }).collect::<Vec<_>>();
        let mac = Mac::wifi("02:12:34:56:78:9a").unwrap();
        let report = wake_endpoints(mac, endpoints.clone(), Some(Ipv4Addr::LOCALHOST)).await.unwrap();
        for (socket, endpoint) in [&first, &second].into_iter().zip(endpoints) {
            let mut buffer = [0; 102];
            assert_eq!(socket.recv(&mut buffer).unwrap(), 102);
            assert_eq!(buffer, mac.packet());
            assert!(report.contains(&endpoint.to_string()));
        }
        assert!(report.contains("wake not confirmed"));
    }
    #[test]
    fn udp_round_trip_without_network_hardware() {
        let receiver = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        receiver.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let std::net::SocketAddr::V4(address) = receiver.local_addr().unwrap() else { panic!("expected IPv4") };
        let mac = Mac::wifi("02:12:34:56:78:9A").unwrap();
        send(mac, address, Some(Ipv4Addr::LOCALHOST)).unwrap();
        let mut buffer = [0; 102];
        assert_eq!(receiver.recv(&mut buffer).unwrap(), 102);
        assert_eq!(buffer, mac.packet());
    }
}
