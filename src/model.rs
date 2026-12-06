//! Fasst Logereignisse zu Verbindungen (Benutzer + IP) zusammen.

use crate::geo::{Country, Geo};
use crate::einstellungen::{Ausnahmen, Schwellen};
use crate::parse::{is_outlook_app, is_system_user, short_user, Event, Failure, Kind, SmtpEvent};
use std::collections::HashSet;
use std::collections::HashMap;

/// Obergrenze der gemerkten Verbindungen (Schutz vor Speicherverbrauch).
pub const MAX_ENTRIES: usize = 20_000;
/// Höchstens so viele IPs je Benutzer und Zugriffsart. Verhindert, dass ein einzelnes
/// (z. B. kompromittiertes) Konto mit wechselnden IPs echte Einträge verdrängt.
pub const MAX_IPS_PER_USER: usize = 64;
/// Höchstens so viele verschiedene Postfächer je Verbindung (ältestes fliegt raus).
pub const MAX_MAILBOXES_PER_CONN: usize = 32;

/// Höchstens so viele Einträge (IP + Absender) im Reiter „SMTP-Einlieferung“.
pub const MAX_SMTP_SENDERS: usize = 5_000;

/// Per SMTP einliefernde Quelle (Gerät/Programm) mit Absender, zusammengefasst.
#[derive(Debug, Clone, PartialEq)]
pub struct SmtpSender {
    pub ip: String,
    pub sender: String,
    pub connector: String,
    pub mails: u64,
    pub recipients: u64,
    pub first_seen: i64,
    pub last_seen: i64,
    pub last_subject: String,
    /// angemeldet ("Originating") – sonst ohne Anmeldung (anonymer Relay)
    pub authed: bool,
}

/// Reiter „SMTP-Einlieferung“: je (IP, Absender, angemeldet) ein Eintrag.
#[derive(Default)]
pub struct SmtpModel {
    pub senders: HashMap<(String, String, bool), SmtpSender>,
}

impl SmtpModel {
    pub fn add(&mut self, e: SmtpEvent) {
        let key = (e.ip.clone(), e.sender.clone(), e.authed);
        if let Some(s) = self.senders.get_mut(&key) {
            s.mails = s.mails.saturating_add(1);
            s.recipients = s.recipients.saturating_add(e.recipients as u64);
            s.first_seen = s.first_seen.min(e.ts);
            if e.ts >= s.last_seen {
                s.last_seen = e.ts;
                s.last_subject = e.subject;
                s.connector = e.connector;
            }
            return;
        }
        if self.senders.len() >= MAX_SMTP_SENDERS {
            // Flut (z. B. interner Spamfilter mit vielen Absendern): ältesten Eintrag verwerfen
            if let Some(k) = self.senders.iter().min_by_key(|(_, s)| s.last_seen).map(|(k, _)| k.clone()) {
                self.senders.remove(&k);
            }
        }
        self.senders.insert(
            key,
            SmtpSender {
                ip: e.ip,
                sender: e.sender,
                connector: e.connector,
                mails: 1,
                recipients: e.recipients as u64,
                first_seen: e.ts,
                last_seen: e.ts,
                last_subject: e.subject,
                authed: e.authed,
            },
        );
    }

    pub fn prune(&mut self, now: i64, retention_secs: i64) {
        self.senders.retain(|_, s| now - s.last_seen <= retention_secs);
    }
}

/// Zugriff einer Verbindung auf ein Postfach (aus MapiHttp\Mailbox).
#[derive(Debug, Clone, PartialEq)]
pub struct MbAccess {
    /// Postfach-GUID (klein)
    pub guid: String,
    pub last_seen: i64,
    pub hits: u64,
}

#[derive(Debug, Clone)]
pub struct Conn {
    pub kind: Kind,
    pub user_full: String,
    pub user: String,
    pub ip: String,
    pub software: String,
    pub version: String,
    pub mode: String,
    pub protocol: String,
    pub first_seen: i64,
    pub last_seen: i64,
    pub hits: u64,
    /// Land der IP (nur externe IPs, sobald die GeoIP-Datenbank geladen ist)
    /// geteilt: alle Verbindungen aus demselben Land zeigen auf einen Eintrag
    pub country: Option<std::sync::Arc<Country>>,
    pub country_checked: bool,
    /// Geöffnete Postfächer (eigenes und fremde), neuestes zuerst nicht garantiert
    pub mailboxes: Vec<MbAccess>,
}

/// Merkt den Postfachzugriff einer Verbindung, begrenzt auf MAX_MAILBOXES_PER_CONN.
fn note_mailbox(list: &mut Vec<MbAccess>, guid: String, ts: i64) {
    if guid.is_empty() {
        return;
    }
    if let Some(m) = list.iter_mut().find(|m| m.guid == guid) {
        m.hits = m.hits.saturating_add(1);
        m.last_seen = m.last_seen.max(ts);
        return;
    }
    if list.len() >= MAX_MAILBOXES_PER_CONN {
        if let Some(i) = list.iter().enumerate().min_by_key(|(_, m)| m.last_seen).map(|(i, _)| i) {
            list.swap_remove(i);
        }
    }
    list.push(MbAccess { guid, last_seen: ts, hits: 1 });
}

#[derive(Default)]
pub struct Model {
    /// Outlook-Version und Modus je Benutzer (Kurzname, klein) aus dem RPC-Client-Access-Log.
    /// Dort steht bei MAPI über HTTP nur die IP des Exchange-Frontends, deshalb dienen diese
    /// Zeilen nur zur Ergänzung der Verbindungen aus HttpProxy\Mapi.
    pub outlook_info: HashMap<String, (String, String)>,
    /// Schlüssel: Zugriffsart, Benutzer, IP
    pub conns: HashMap<(Kind, String, String), Conn>,
    /// Länder, auf die die Verbindungen verweisen (höchstens ~250)
    laender: HashMap<String, std::sync::Arc<Country>>,
    /// seit dem letzten prune() kam mindestens eine neue Verbindung dazu
    neu_eingefuegt: bool,
}

impl Model {
    /// Ergänzt Outlook-Version und Modus (Cached/Classic) aus dem RPC-Client-Access-Log.
    pub fn apply_outlook_info(&mut self) {
        for c in self.conns.values_mut().filter(|c| c.kind == Kind::Outlook && c.mode.is_empty()) {
            if let Some((v, m)) = self.outlook_info.get(&c.user.to_lowercase()) {
                c.mode = m.clone();
                if c.version.is_empty() {
                    c.version = v.clone();
                }
            }
        }
    }

    /// Ergänzt das Land für noch nicht geprüfte Verbindungen.
    pub fn fill_countries(&mut self, geo: &Geo) {
        for c in self.conns.values_mut().filter(|c| !c.country_checked) {
            c.country = geo.country(&c.ip).map(|cc| {
                let laender = &mut self.laender;
                laender.entry(cc.code.clone()).or_insert_with(|| std::sync::Arc::new(cc)).clone()
            });
            c.country_checked = true;
        }
    }

    pub fn add(&mut self, e: Event) {
        let local = e.ip.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback());
        if e.from_rca && local {
            let key = short_user(&e.user).to_lowercase();
            if self.outlook_info.len() < MAX_ENTRIES || self.outlook_info.contains_key(&key) {
                let info = self.outlook_info.entry(key).or_default();
                if !e.version.is_empty() {
                    info.0 = e.version;
                }
                if !e.mode.is_empty() {
                    info.1 = e.mode;
                }
            }
            return;
        }
        let key = (e.kind, e.user.clone(), e.ip.clone());
        if let Some(c) = self.conns.get_mut(&key) {
            c.hits = c.hits.saturating_add(1);
            note_mailbox(&mut c.mailboxes, e.mailbox, e.ts);
            c.first_seen = c.first_seen.min(e.ts);
            if e.ts >= c.last_seen {
                c.last_seen = e.ts;
                // Neuere Angaben übernehmen, leere Werte nicht überschreiben
                for (dst, src) in [
                    (&mut c.software, e.software),
                    (&mut c.version, e.version),
                    (&mut c.mode, e.mode),
                    (&mut c.protocol, e.protocol),
                ] {
                    if !src.is_empty() {
                        *dst = src;
                    }
                }
            }
            return;
        }
        let mut mailboxes = Vec::new();
        note_mailbox(&mut mailboxes, e.mailbox, e.ts);
        self.neu_eingefuegt = true;
        self.conns.insert(
            key,
            Conn {
                kind: e.kind,
                user: short_user(&e.user),
                user_full: e.user,
                ip: e.ip,
                software: e.software,
                version: e.version,
                mode: e.mode,
                protocol: e.protocol,
                first_seen: e.ts,
                last_seen: e.ts,
                hits: 1,
                country: None,
                country_checked: false,
                mailboxes,
            },
        );
    }

    /// Entfernt alles, was älter als `retention_secs` ist, und hält die Größe begrenzt.
    pub fn prune(&mut self, now: i64, retention_secs: i64) {
        self.conns.retain(|_, c| now - c.last_seen <= retention_secs);
        // Obergrenzen nur prüfen, wenn seit dem letzten Mal Verbindungen dazugekommen sind
        // (spart bei ruhigem Betrieb das Gruppieren aller Einträge alle 2 Sekunden)
        if !std::mem::take(&mut self.neu_eingefuegt) {
            return;
        }
        let mut per_user: HashMap<(Kind, &str), Vec<(i64, &(Kind, String, String))>> = HashMap::new();
        for (k, c) in &self.conns {
            per_user.entry((k.0, k.1.as_str())).or_default().push((c.last_seen, k));
        }
        let mut drop = Vec::new();
        for (_, mut v) in per_user {
            if v.len() > MAX_IPS_PER_USER {
                v.sort_unstable_by(|a, b| b.0.cmp(&a.0));
                drop.extend(v.into_iter().skip(MAX_IPS_PER_USER).map(|(_, k)| k.clone()));
            }
        }
        for k in drop {
            self.conns.remove(&k);
        }
        if self.conns.len() > MAX_ENTRIES {
            let mut times: Vec<i64> = self.conns.values().map(|c| c.last_seen).collect();
            times.sort_unstable_by(|a, b| b.cmp(a));
            let cutoff = times[MAX_ENTRIES - 1];
            self.conns.retain(|_, c| c.last_seen >= cutoff);
            // Bei vielen gleichen Zeitstempeln hart kappen
            if self.conns.len() > MAX_ENTRIES {
                let extra: Vec<_> = self.conns.keys().skip(MAX_ENTRIES).cloned().collect();
                for k in extra {
                    self.conns.remove(&k);
                }
            }
        }
        // Die Tabelle wächst beim Einlesen großer Schübe kurz über die Obergrenze; danach den
        // ungenutzten Platz zurückgeben (sonst bleibt ein Vielfaches des Bedarfs belegt)
        if self.conns.capacity() > 2 * self.conns.len() + 1024 {
            self.conns.shrink_to_fit();
        }

    }
}

/// Zeitfenster für Hinweise (Sekunden).
pub const ALERT_WINDOW: i64 = 3600;
/// Ab so vielen verschiedenen IPs eines Benutzers in 60 min gibt es einen Hinweis.
pub const ALERT_MANY_IPS: usize = 5;
/// Ab so vielen Fehlanmeldungen je Benutzer bzw. je IP in 60 min gibt es einen Hinweis.
pub const ALERT_FAILS_USER: usize = 10;
pub const ALERT_FAILS_IP: usize = 20;
/// Ab so vielen verschiedenen Konten mit Outlook-App-Kennung von einer IP: Verdacht auf
/// Passwort-Spraying mit vorgetäuschtem User-Agent.
pub const ALERT_APP_SPRAY_ACCOUNTS: usize = 5;
/// So lange bleiben Fehlanmeldungen im Reiter „Fehlanmeldungen“.
const LOG_RETENTION: i64 = 24 * 3600;
/// Obergrenzen gegen Speicher-DoS (z. B. Passwort-Spraying mit zufälligen Namen).
const MAX_FAIL_KEYS: usize = 5_000;
const MAX_FAIL_PER_KEY: usize = 1_000;

/// Eine Zeile im Reiter „Fehlanmeldungen“: je Benutzer, IP und Typ über 24 h zusammengefasst.
#[derive(Debug, Clone, PartialEq)]
pub struct FailRow {
    /// Kurzname, klein
    pub user: String,
    pub ip: String,
    pub kind: Kind,
    pub count: u64,
    pub first: i64,
    pub last: i64,
    /// über die Outlook-App (Microsoft-Cloud)
    pub via_app: bool,
}

/// Fehlgeschlagene Anmeldungen der letzten 60 Minuten, je Benutzer (Kurzname) und je IP.
#[derive(Default)]
pub struct Failures {
    /// Reiter „Fehlanmeldungen“ (24 h), unabhängig von Ausnahmen
    pub log: HashMap<(String, String, Kind), FailRow>,
    pub by_user: HashMap<String, Vec<i64>>,
    pub by_ip: HashMap<String, Vec<i64>>,
    /// Anteil je Benutzer, der über die Outlook-App (Microsoft-Cloud) kam
    pub by_user_app: HashMap<String, Vec<i64>>,
    /// App-Fehlanmeldungen je IP mit Benutzer – um vorgetäuschte App-Kennungen zu erkennen
    /// (echte Apps: ein, zwei Konten je Fehler-IP; Passwort-Spraying: viele Konten)
    by_ip_app: HashMap<String, Vec<(i64, String)>>,
}

fn push_capped<T>(map: &mut HashMap<String, Vec<T>>, key: String, val: T) {
    if !map.contains_key(&key) && map.len() >= MAX_FAIL_KEYS {
        // Pentest-Fix: Nicht neue Einträge ablehnen (sonst kann ein Angreifer die Liste erst mit
        // Rauschen füllen und danach unbemerkt angreifen), sondern die unauffälligsten verdrängen.
        let min = map.values().map(Vec::len).min().unwrap_or(0);
        map.retain(|_, v| v.len() > min);
        if map.len() >= MAX_FAIL_KEYS {
            return;
        }
    }
    let v = map.entry(key).or_default();
    if v.len() < MAX_FAIL_PER_KEY {
        v.push(val);
    }
}

impl Failures {
    #[cfg(test)]
    pub fn add(&mut self, f: &Failure) {
        self.add_gefiltert(f, false);
    }

    /// `ausgenommen`: IP steht in den Ausnahmen – nur im Reiter zeigen, nicht für Hinweise zählen.
    pub fn add_gefiltert(&mut self, f: &Failure, ausgenommen: bool) {
        let user = short_user(&f.user).to_lowercase();
        let key = (user.clone(), f.ip.clone(), f.kind);
        if let Some(r) = self.log.get_mut(&key) {
            r.count = r.count.saturating_add(1);
            r.first = r.first.min(f.ts);
            r.last = r.last.max(f.ts);
        } else {
            if self.log.len() >= MAX_FAIL_KEYS {
                // ältesten Eintrag verdrängen (Flut mit zufälligen Namen)
                if let Some(k) = self.log.iter().min_by_key(|(_, r)| r.last).map(|(k, _)| k.clone()) {
                    self.log.remove(&k);
                }
            }
            self.log.insert(key, FailRow { user: user.clone(), ip: f.ip.clone(), kind: f.kind, count: 1, first: f.ts, last: f.ts, via_app: f.via_app });
        }
        if ausgenommen {
            return;
        }
        push_capped(&mut self.by_user, user.clone(), f.ts);
        if f.via_app {
            // Die IP ist ein Microsoft-Server, über den viele Apps laufen: nur beim Benutzer zählen
            push_capped(&mut self.by_user_app, user.clone(), f.ts);
            push_capped(&mut self.by_ip_app, f.ip.clone(), (f.ts, user));
        } else {
            push_capped(&mut self.by_ip, f.ip.clone(), f.ts);
        }
    }

    pub fn prune(&mut self, now: i64) {
        self.log.retain(|_, r| now - r.last <= LOG_RETENTION);
        for map in [&mut self.by_user, &mut self.by_ip, &mut self.by_user_app] {
            map.retain(|_, v| {
                v.retain(|&t| now - t <= ALERT_WINDOW);
                !v.is_empty()
            });
        }
        self.by_ip_app.retain(|_, v| {
            v.retain(|(t, _)| now - *t <= ALERT_WINDOW);
            !v.is_empty()
        });
    }

    pub fn user_count(&self, user_short_lower: &str) -> usize {
        self.by_user.get(user_short_lower).map_or(0, Vec::len)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Alert {
    /// Betroffener Benutzer (Kurzname, klein) – None bei IP-bezogenen Hinweisen
    pub user: Option<String>,
    pub text: String,
    count: usize,
}

/// Outlook für iOS/Android holt Mails über Microsofts Cloud – deren IPs liegen oft im
/// Ausland und sagen nichts über den Standort des Benutzers.
pub fn via_microsoft_cloud(c: &Conn) -> bool {
    is_outlook_app(&c.software)
}

/// Erzeugt Hinweise auf auffällige Zugriffe.
pub fn alerts(
    model: &Model,
    fails: &Failures,
    now: i64,
    geo: Option<&Geo>,
    allowed: &HashSet<String>,
    schwellen: &Schwellen,
    ausnahmen: &Ausnahmen,
) -> Vec<Alert> {
    let mut out = Vec::new();
    // Erfolgreiche Anmeldungen aus Ländern, die nicht als erlaubt angehakt sind
    let mut foreign: HashMap<(String, String), (String, Vec<&str>)> = HashMap::new();
    for c in model.conns.values() {
        if now - c.last_seen > ALERT_WINDOW || is_system_user(&c.user_full) || via_microsoft_cloud(c) || ausnahmen.ip(&c.ip) {
            continue;
        }
        if let Some(cc) = c.country.as_ref().filter(|cc| !allowed.contains(&cc.code)) {
            let e = foreign.entry((c.user.to_lowercase(), cc.code.clone())).or_insert_with(|| (cc.name().to_string(), Vec::new()));
            e.1.push(&c.ip);
        }
    }
    for ((user, code), (name, ips)) in foreign {
        out.push(Alert {
            text: tf!("{user}: Anmeldung aus {name} ({code}) – IP {}", "{user}: sign-in from {name} ({code}) – IP {}", ips.join(", ")),
            user: Some(user),
            count: 1_000_000, // Auslandsanmeldungen zuerst
        });
    }
    // EWS-Zugriffe von Skript-Werkzeugen (curl, PowerShell, Python …) statt eines Mailprogramms
    let mut skripte: HashMap<(String, &str), Vec<&str>> = HashMap::new();
    for c in model.conns.values() {
        if c.kind != Kind::Ews || now - c.last_seen > ALERT_WINDOW || is_system_user(&c.user_full) || ausnahmen.ip(&c.ip) {
            continue;
        }
        if let Some(tool) = crate::parse::script_client(&c.software) {
            skripte.entry((c.user.to_lowercase(), tool)).or_default().push(&c.ip);
        }
    }
    for ((user, tool), ips) in skripte {
        out.push(Alert {
            text: tf!("{user}: EWS-Zugriff per Skript ({tool}) – IP {}", "{user}: EWS access by script ({tool}) – IP {}", ips.join(", ")),
            user: Some(user),
            count: 500_000, // nach den Auslandsanmeldungen
        });
    }
    let mut ips: HashMap<String, HashSet<&str>> = HashMap::new();
    for c in model.conns.values() {
        if now - c.last_seen <= ALERT_WINDOW && !is_system_user(&c.user_full) && !ausnahmen.ip(&c.ip) {
            ips.entry(c.user.to_lowercase()).or_default().insert(&c.ip);
        }
    }
    for (user, set) in ips {
        if set.len() >= schwellen.ips_je_benutzer {
            out.push(Alert {
                text: tf!("{user}: {} verschiedene IP-Adressen in 60 min", "{user}: {} different IP addresses in 60 min", set.len()),
                user: Some(user),
                count: set.len(),
            });
        }
    }
    let more = |n: usize| if n >= MAX_FAIL_PER_KEY { tf!("mind. {n}", "at least {n}") } else { n.to_string() };
    for (user, v) in &fails.by_user {
        if v.len() >= schwellen.fehler_benutzer {
            let app = fails.by_user_app.get(user).map_or(0, Vec::len);
            let zusatz = match app {
                0 => String::new(),
                n if n == v.len() => crate::sprache::t(
                    " über die Outlook-App (Microsoft-Cloud) – oft ein altes Passwort in der App",
                    " via the Outlook app (Microsoft cloud) – often an old password in the app",
                )
                .to_string(),
                n => tf!(", davon {} über die Outlook-App", ", {} of them via the Outlook app", more(n)),
            };
            out.push(Alert {
                text: tf!("{user}: {} fehlgeschlagene Anmeldungen in 60 min{zusatz}", "{user}: {} failed sign-ins in 60 min{zusatz}", more(v.len())),
                user: Some(user.clone()),
                count: v.len(),
            });
        }
    }
    for (ip, v) in &fails.by_ip {
        if v.len() >= schwellen.fehler_ip {
            let land = geo.and_then(|g| g.country(ip)).map(|c| tf!(" aus {} ({})", " from {} ({})", c.name(), c.code)).unwrap_or_default();
            out.push(Alert {
                text: tf!("IP {ip}{land}: {} fehlgeschlagene Anmeldungen in 60 min", "IP {ip}{land}: {} failed sign-ins in 60 min", more(v.len())),
                user: None,
                count: v.len(),
            });
        }
    }
    // Pentest-Fix: Die Outlook-App-Kennung (User-Agent) kann ein Angreifer vortäuschen. Viele
    // verschiedene Konten von einer IP passen nicht zu echten Apps mit altem Passwort.
    for (ip, v) in &fails.by_ip_app {
        let konten: HashSet<&str> = v.iter().map(|(_, u)| u.as_str()).collect();
        if konten.len() >= schwellen.spray_konten && v.len() >= schwellen.fehler_ip {
            let land = geo.and_then(|g| g.country(ip)).map(|c| tf!(" aus {} ({})", " from {} ({})", c.name(), c.code)).unwrap_or_default();
            out.push(Alert {
                text: tf!(
                    "IP {ip}{land}: {} fehlgeschlagene Anmeldungen auf {} Konten mit Outlook-App-Kennung – möglicherweise vorgetäuscht",
                    "IP {ip}{land}: {} failed sign-ins on {} accounts with Outlook app ID – possibly spoofed",
                    more(v.len()),
                    konten.len()
                ),
                user: None,
                count: v.len(),
            });
        }
    }
    // Ausgenommene Benutzer bekommen keine Hinweise (IP-Hinweise bleiben)
    out.retain(|a| a.user.as_deref().is_none_or(|u| !ausnahmen.benutzer(u)));
    out.sort_by(|a, b| b.count.cmp(&a.count).then(a.text.cmp(&b.text)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(user: &str, ip: &str, ts: i64) -> Event {
        Event { from_rca: false, kind: Kind::Outlook, ts, user: user.into(), ip: ip.into(), software: "OUTLOOK.EXE".into(), version: String::new(), mode: "Cached".into(), protocol: String::new(), mailbox: String::new() }
    }

    #[test]
    fn aggregates_and_prunes() {
        let mut m = Model::default();
        m.add(ev("/cn=a", "1.1.1.1", 100));
        m.add(ev("/cn=a", "1.1.1.1", 200));
        m.add(ev("/cn=a", "1.1.1.1", 50)); // ältere Zeile später gelesen
        m.add(ev("/cn=a", "2.2.2.2", 10));
        m.add(Event { kind: Kind::Owa, ..ev("/cn=a", "1.1.1.1", 150) });
        assert_eq!(m.conns.len(), 3);
        let c = &m.conns[&(Kind::Outlook, "/cn=a".into(), "1.1.1.1".into())];
        assert_eq!((c.first_seen, c.last_seen, c.hits), (50, 200, 3));
        assert_eq!(c.user, "a");
        m.prune(210, 100);
        assert_eq!(m.conns.len(), 2);
    }

    #[test]
    fn one_user_cannot_flood() {
        let mut m = Model::default();
        m.add(ev("/cn=echt", "10.0.0.1", 900));
        for i in 0..5000 {
            m.add(ev("/cn=angreifer", &format!("45.0.{}.{}", i / 256, i % 256), 1000));
        }
        m.prune(1000, 10_000);
        assert_eq!(m.conns.len(), MAX_IPS_PER_USER + 1);
        assert!(m.conns.contains_key(&(Kind::Outlook, "/cn=echt".into(), "10.0.0.1".into())));
    }

    #[test]
    fn obergrenze_auch_ueber_mehrere_runden() {
        // prune() prüft die Obergrenzen nur nach neuen Verbindungen – auch wenn gleichzeitig
        // gleich viele alte wegfallen, muss die Grenze greifen
        let mut m = Model::default();
        for i in 0..MAX_IPS_PER_USER {
            m.add(ev("/cn=x", &format!("45.1.0.{i}"), 100));
        }
        m.prune(100, 10_000);
        assert_eq!(m.conns.len(), MAX_IPS_PER_USER);
        m.prune(100, 10_000); // ohne Neues: nichts zu tun
        for i in 0..MAX_IPS_PER_USER {
            m.add(ev("/cn=x", &format!("45.2.0.{i}"), 20_000));
        }
        m.add(ev("/cn=x", "45.3.0.1", 20_000));
        m.prune(20_000, 10_000); // alte fallen weg, neue sind eine zu viel
        assert_eq!(m.conns.len(), MAX_IPS_PER_USER);
    }

    #[test]
    fn rca_loopback_only_enriches() {
        let mut m = Model::default();
        let mut rca = ev("/o=Firma/cn=Recipients/cn=0123456789abcdef0123456789abcdef-meier", "::1", 100);
        rca.from_rca = true;
        rca.mode = "Cached".into();
        rca.version = "16.0.1".into();
        m.add(rca);
        assert!(m.conns.is_empty());
        let mut mapi = ev("FIRMA\\meier", "192.168.18.40", 100);
        mapi.mode = String::new();
        m.add(mapi);
        m.apply_outlook_info();
        let c = m.conns.values().next().unwrap();
        assert_eq!((c.ip.as_str(), c.mode.as_str()), ("192.168.18.40", "Cached"));
    }

    #[test]
    fn alerts_many_ips_and_failures() {
        let mut m = Model::default();
        for i in 0..6 {
            m.add(ev("/cn=reisender", &format!("80.1.1.{i}"), 1000));
        }
        m.add(ev("/cn=normal", "10.0.0.1", 1000));
        let mut f = Failures::default();
        for i in 0..12 {
            f.add(&Failure { ts: 1000, kind: Kind::Owa, user: "FIRMA\\Opfer".into(), ip: format!("45.0.0.{i}"), via_app: false });
        }
        for _ in 0..25 {
            f.add(&Failure { ts: 1000, kind: Kind::Owa, user: "x".into(), ip: "45.9.9.9".into(), via_app: false });
        }
        let a = alerts(&m, &f, 1100, None, &crate::geo::default_allowed(), &Schwellen::default(), &Ausnahmen::default());
        assert_eq!(a.len(), 4, "{a:?}"); // reisender, opfer, x, IP 45.9.9.9
        assert!(a.iter().any(|x| x.user.as_deref() == Some("reisender")));
        assert!(a.iter().any(|x| x.user.as_deref() == Some("opfer")));
        assert!(a.iter().any(|x| x.text.starts_with("IP 45.9.9.9")));
        // nach 60 min ist alles verfallen
        f.prune(1000 + ALERT_WINDOW + 1);
        assert!(f.by_user.is_empty() && f.by_ip.is_empty());
    }

    #[test]
    fn noise_flood_does_not_hide_attacker() {
        let mut f = Failures::default();
        for i in 0..50_000 {
            f.add(&Failure { ts: 1, kind: Kind::Owa, user: format!("u{i}"), ip: format!("45.{}.{}.1", i / 256, i % 256), via_app: false });
        }
        for i in 0..30 {
            f.add(&Failure { ts: 1, kind: Kind::Owa, user: format!("ziel{i}"), ip: "185.220.101.7".into(), via_app: false });
        }
        assert!(f.by_ip.len() <= MAX_FAIL_KEYS);
        let a = alerts(&Model::default(), &f, 2, None, &crate::geo::default_allowed(), &Schwellen::default(), &Ausnahmen::default());
        assert!(a.iter().any(|x| x.text.starts_with("IP 185.220.101.7: 30")), "{a:?}");
    }

    #[test]
    fn foreign_login_alert() {
        let geo = Geo::from_bytes(std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/test.mmdb")).unwrap()).unwrap();
        let mut m = Model::default();
        m.add(Event { kind: Kind::Owa, ..ev("FIRMA\\reise", "45.1.2.3", 1000) });
        m.add(Event { kind: Kind::Owa, ..ev("FIRMA\\daheim", "80.1.2.3", 1000) });
        m.add(Event { kind: Kind::Owa, ..ev("FIRMA\\holland", "84.1.2.3", 1000) });
        let mut app = ev("FIRMA\\app", "52.98.3.11", 1000);
        app.software = "Outlook-iOS-Android/1.0".into();
        m.add(app);
        m.fill_countries(&geo);
        let a = alerts(&m, &Failures::default(), 1100, Some(&geo), &crate::geo::default_allowed(), &Schwellen::default(), &Ausnahmen::default());
        assert_eq!(a.len(), 1, "{a:?}");
        assert!(a[0].text.contains("reise: Anmeldung aus Russland (RU)"));
    }

    #[test]
    fn outlook_app_failures_count_only_for_user() {
        let mut f = Failures::default();
        for i in 0..30 {
            f.add(&Failure { ts: 1, kind: Kind::Mobile, user: "FIRMA\\boese".into(), ip: format!("40.104.129.{}", i % 2), via_app: true });
        }
        assert!(f.by_ip.is_empty());
        let a = alerts(&Model::default(), &f, 2, None, &crate::geo::default_allowed(), &Schwellen::default(), &Ausnahmen::default());
        assert_eq!(a.len(), 1, "{a:?}");
        assert!(a[0].text.starts_with("boese: 30 fehlgeschlagene Anmeldungen in 60 min über die Outlook-App"));
    }

    #[test]
    fn spoofed_app_agent_spraying_is_detected() {
        let mut f = Failures::default();
        for i in 0..30 {
            f.add(&Failure { ts: 1, kind: Kind::Mobile, user: format!("FIRMA\\konto{i}"), ip: "185.220.101.7".into(), via_app: true });
        }
        let a = alerts(&Model::default(), &f, 2, None, &crate::geo::default_allowed(), &Schwellen::default(), &Ausnahmen::default());
        assert!(a.iter().any(|x| x.text.contains("185.220.101.7") && x.text.contains("30 Konten")), "{a:?}");
    }

    #[test]
    fn failures_are_capped() {
        let mut f = Failures::default();
        for i in 0..(MAX_FAIL_KEYS * 2) {
            f.add(&Failure { ts: 1, kind: Kind::Owa, user: format!("u{i}"), ip: "1.1.1.1".into(), via_app: false });
        }
        assert!(f.by_user.len() <= MAX_FAIL_KEYS);
        assert_eq!(f.by_ip["1.1.1.1"].len(), MAX_FAIL_PER_KEY);
    }

    #[test]
    fn size_is_capped() {
        let mut m = Model::default();
        for i in 0..(MAX_ENTRIES + 500) {
            m.add(ev(&format!("/cn=u{i}"), "1.1.1.1", 1000));
        }
        m.prune(1000, 10_000);
        assert_eq!(m.conns.len(), MAX_ENTRIES);
    }

    #[test]
    fn mailbox_access_is_tracked_and_capped() {
        let mut m = Model::default();
        let g = |n: usize| format!("{n:08x}-0000-0000-0000-000000000000");
        m.add(Event { mailbox: g(1), ..ev("FIRMA\\meier", "10.0.0.1", 100) });
        m.add(Event { mailbox: g(2), ..ev("FIRMA\\meier", "10.0.0.1", 110) });
        m.add(Event { mailbox: g(2), ..ev("FIRMA\\meier", "10.0.0.1", 120) });
        m.add(ev("FIRMA\\meier", "10.0.0.1", 130)); // HttpProxy ohne Postfach
        let c = m.conns.values().next().unwrap();
        assert_eq!(c.mailboxes.len(), 2);
        let b = c.mailboxes.iter().find(|x| x.guid == g(2)).unwrap();
        assert_eq!((b.hits, b.last_seen), (2, 120));
        // Flut mit zufälligen Postfächern: Liste bleibt begrenzt, das neueste ist dabei
        for n in 0..1000 {
            m.add(Event { mailbox: g(100 + n), ..ev("FIRMA\\meier", "10.0.0.1", 200 + n as i64) });
        }
        let c = m.conns.values().next().unwrap();
        assert_eq!(c.mailboxes.len(), MAX_MAILBOXES_PER_CONN);
        assert!(c.mailboxes.iter().any(|x| x.guid == g(1099)));
    }

    #[test]
    fn ews_script_alert() {
        let mut m = Model::default();
        m.add(Event { kind: Kind::Ews, software: "curl/8.13.0".into(), ..ev("FIRMA\\meier", "192.168.1.5", 1000) });
        m.add(Event { kind: Kind::Ews, software: "Nine/4.9".into(), ..ev("FIRMA\\otto", "192.168.1.6", 1000) });
        m.add(Event { kind: Kind::Owa, software: "curl/8.13.0".into(), ..ev("FIRMA\\owa", "192.168.1.7", 1000) });
        let a = alerts(&m, &Failures::default(), 1000, None, &HashSet::new(), &Schwellen::default(), &Ausnahmen::default());
        let t: Vec<&str> = a.iter().map(|a| a.text.as_str()).collect();
        assert_eq!(t, vec!["meier: EWS-Zugriff per Skript (curl) – IP 192.168.1.5"]);
        // nach Ablauf des Zeitfensters kein Hinweis mehr
        assert!(alerts(&m, &Failures::default(), 1000 + ALERT_WINDOW + 1, None, &HashSet::new(), &Schwellen::default(), &Ausnahmen::default()).is_empty());
    }

    #[test]
    fn smtp_senders_grouped_and_capped() {
        let ev = |ip: &str, sender: &str, ts: i64, subj: &str| SmtpEvent {
            ts,
            ip: ip.into(),
            sender: sender.into(),
            connector: "Client Proxy".into(),
            recipients: 2,
            subject: subj.into(),
            authed: true,
        };
        let mut m = SmtpModel::default();
        m.add(ev("10.0.0.5", "scanin@firma.de", 100, "Scan 1"));
        m.add(ev("10.0.0.5", "scanin@firma.de", 200, "Scan 2"));
        m.add(ev("10.0.0.5", "scanin@firma.de", 150, "alt"));
        m.add(ev("10.0.0.6", "scanin@firma.de", 120, "x"));
        let s = &m.senders[&("10.0.0.5".to_string(), "scanin@firma.de".to_string(), true)];
        assert_eq!((s.mails, s.recipients, s.first_seen, s.last_seen, s.last_subject.as_str()), (3, 6, 100, 200, "Scan 2"));
        assert_eq!(m.senders.len(), 2);
        for i in 0..(MAX_SMTP_SENDERS + 100) {
            m.add(ev("10.9.9.9", &format!("x{i}@spam.de"), 1000 + i as i64, ""));
        }
        assert_eq!(m.senders.len(), MAX_SMTP_SENDERS);
        m.prune(1000 + MAX_SMTP_SENDERS as i64 + 100, 10);
        assert!(m.senders.len() <= 11);
    }

    #[test]
    fn schwellen_und_ausnahmen() {
        let fail = |user: &str, ip: &str, ts: i64| Failure { ts, kind: Kind::Owa, user: user.into(), ip: ip.into(), via_app: false };
        let mut f = Failures::default();
        for i in 0..4 {
            f.add(&fail("FIRMA\\meier", "203.0.113.5", 100 + i));
        }
        let leer = Model::default();
        let erlaubt = crate::geo::default_allowed();
        // Standard (10) reicht nicht, eigene Schwelle 3 schon
        assert!(alerts(&leer, &f, 200, None, &erlaubt, &Schwellen::default(), &Ausnahmen::default()).is_empty());
        let s3 = Schwellen { fehler_benutzer: 3, ..Schwellen::default() };
        assert_eq!(alerts(&leer, &f, 200, None, &erlaubt, &s3, &Ausnahmen::default()).len(), 1);
        // Benutzer ausgenommen: kein Hinweis
        let aus = Ausnahmen { benutzer: vec!["meier".into()], netze: vec![] };
        assert!(alerts(&leer, &f, 200, None, &erlaubt, &s3, &aus).is_empty());
        // IP ausgenommen: Fehler zählen nicht für Hinweise, erscheinen aber im Reiter
        let netz = Ausnahmen { benutzer: vec![], netze: Ausnahmen::netze_aus("203.0.113.0/24").0 };
        let mut g = Failures::default();
        for i in 0..4 {
            g.add_gefiltert(&fail("FIRMA\\otto", "203.0.113.5", 100 + i), netz.ip("203.0.113.5"));
        }
        assert!(alerts(&leer, &g, 200, None, &erlaubt, &s3, &netz).is_empty());
        let r = &g.log[&("otto".to_string(), "203.0.113.5".to_string(), Kind::Owa)];
        assert_eq!((r.count, r.first, r.last), (4, 100, 103));
        // Reiter-Liste bleibt 24 h, Hinweis-Zähler nur 60 min
        g.prune(100 + 2 * ALERT_WINDOW);
        assert_eq!((g.log.len(), g.by_user.len()), (1, 0));
        g.prune(103 + LOG_RETENTION + 1);
        assert!(g.log.is_empty());
    }

    #[test]
    fn fail_log_begrenzt() {
        let mut f = Failures::default();
        for i in 0..(MAX_FAIL_KEYS + 50) {
            f.add(&Failure { ts: i as i64, kind: Kind::Owa, user: format!("x{i}"), ip: "198.51.100.1".into(), via_app: false });
        }
        assert_eq!(f.log.len(), MAX_FAIL_KEYS);
        assert!(f.log.contains_key(&(format!("x{}", MAX_FAIL_KEYS + 49), "198.51.100.1".to_string(), Kind::Owa)));
    }
}
