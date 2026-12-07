//! User-initiated, time-bounded mDNS browsing. Results are untrusted candidates.
use mdns_sd::{ServiceDaemon, ServiceEvent};
use std::{collections::BTreeSet, net::{IpAddr, Ipv4Addr}, time::{Duration, Instant}};

fn browse() -> Result<Vec<Ipv4Addr>, String> {
    const SERVICE: &str = "_androidtvremote2._tcp.local.";
    let daemon = ServiceDaemon::new().map_err(|e| format!("mDNS setup failed: {e}"))?;
    let receiver = match daemon.browse(SERVICE) {
        Ok(receiver) => receiver,
        Err(e) => {
            let _ = daemon.shutdown();
            return Err(format!("mDNS browse failed: {e}"));
        }
    };
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut results = BTreeSet::new();
    while Instant::now() < deadline {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if let Ok(ServiceEvent::ServiceResolved(service)) = receiver.recv_timeout(remaining.min(Duration::from_millis(250))) {
            for addr in service.get_addresses() {
                if let IpAddr::V4(ip) = addr.to_ip_addr() {
                    if (ip.is_private() || ip.is_link_local()) && results.len() < 32 {
                        results.insert(ip);
                    }
                }
            }
        }
    }
    let _ = daemon.stop_browse(SERVICE);
    let _ = daemon.shutdown();
    Ok(results.into_iter().collect())
}

pub async fn discover() -> Result<Vec<Ipv4Addr>, String> {
    tokio::task::spawn_blocking(browse).await.map_err(|_| "Discovery task failed.".to_string())?
}
