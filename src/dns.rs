//! Rechnernamen per Reverse-DNS – nur für interne IP-Adressen, im Hintergrund, mit Cache.

use crate::parse::sanitize;
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Namen nach einer Stunde neu auflösen.
const TTL: Duration = Duration::from_secs(3600);
/// Obergrenze des Caches (Schutz vor Speicherverbrauch).
const MAX_CACHE: usize = 10_000;
/// Längster zulässiger DNS-Name.
const MAX_NAME: usize = 253;

enum Entry {
    Pending,
    Done { name: Option<String>, at: Instant },
}

pub struct Resolver {
    tx: Sender<IpAddr>,
    cache: Arc<Mutex<HashMap<IpAddr, Entry>>>,
}

/// Private/interne Adressen (RFC 1918, Link-Local, IPv6 ULA). Für externe IPs wird
/// bewusst nicht aufgelöst: keine DNS-Anfragen nach außen, keine Namen vom Angreifer.
pub fn is_internal(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_private() || v4.is_link_local(),
        IpAddr::V6(v6) => {
            let s = v6.segments()[0];
            (s & 0xfe00) == 0xfc00 || (s & 0xffc0) == 0xfe80
        }
    }
}

/// Nur gültige Hostnamen übernehmen (Buchstaben, Ziffern, '-', '_', '.').
fn clean_name(raw: &str, ip: &IpAddr) -> Option<String> {
    let n = sanitize(raw).trim_end_matches('.').to_string();
    let valid = !n.is_empty()
        && n.len() <= MAX_NAME
        && n.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        && n.parse::<IpAddr>().is_err()
        && n != ip.to_string();
    valid.then_some(n)
}

impl Resolver {
    pub fn new() -> Self {
        let (tx, rx) = channel::<IpAddr>();
        let cache: Arc<Mutex<HashMap<IpAddr, Entry>>> = Arc::default();
        let c = cache.clone();
        std::thread::spawn(move || {
            for ip in rx {
                let name = dns_lookup::lookup_addr(&ip).ok().and_then(|n| clean_name(&n, &ip));
                c.lock().unwrap_or_else(|p| p.into_inner()).insert(ip, Entry::Done { name, at: Instant::now() });
            }
        });
        Resolver { tx, cache }
    }

    /// Vollständiger Name (FQDN), falls bekannt. Stößt die Auflösung bei Bedarf an.
    pub fn name(&self, ip: &str) -> Option<String> {
        let ip: IpAddr = ip.parse().ok()?;
        if !is_internal(&ip) {
            return None;
        }
        let mut cache = self.cache.lock().unwrap_or_else(|p| p.into_inner());
        match cache.get(&ip) {
            Some(Entry::Done { name, at }) if at.elapsed() < TTL => return name.clone(),
            Some(Entry::Pending) => return None,
            _ => {}
        }
        if cache.len() >= MAX_CACHE {
            cache.retain(|_, e| matches!(e, Entry::Pending));
        }
        cache.insert(ip, Entry::Pending);
        let _ = self.tx.send(ip);
        None
    }
}

/// Kurzname: "pc-empfang01.firma.local" -> "pc-empfang01"
pub fn short(name: &str) -> &str {
    name.split('.').next().unwrap_or(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn internal_ranges() {
        for ip in ["10.1.2.3", "172.16.0.1", "172.31.255.255", "192.168.10.5", "169.254.1.1", "fd00::1", "fe80::1"] {
            assert!(is_internal(&ip.parse().unwrap()), "{ip}");
        }
        for ip in ["8.8.8.8", "172.32.0.1", "127.0.0.1", "52.98.3.11", "2a00::1", "::1"] {
            assert!(!is_internal(&ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn names_are_validated() {
        let ip: IpAddr = "10.0.0.1".parse().unwrap();
        assert_eq!(clean_name("PC-01.firma.local.", &ip).as_deref(), Some("PC-01.firma.local"));
        assert_eq!(clean_name("10.0.0.1", &ip), None);
        assert_eq!(clean_name("evil\u{202E}name", &ip).as_deref(), Some("evilname"));
        assert_eq!(clean_name("<script>", &ip), None);
        assert_eq!(clean_name("a b", &ip), None);
        assert_eq!(clean_name(&"a".repeat(300), &ip), None);
        assert_eq!(short("pc-01.firma.local"), "pc-01");
    }

    #[test]
    fn external_ips_are_never_resolved() {
        let r = Resolver::new();
        assert_eq!(r.name("8.8.8.8"), None);
        assert!(r.cache.lock().unwrap().is_empty());
    }
}
