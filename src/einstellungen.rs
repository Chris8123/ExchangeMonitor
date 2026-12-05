//! Einstellungen des Programms: Erscheinungsbild, Logordner, Hinweis-Schwellen, Ausnahmen,
//! Meldung bei neuem Hinweis. Gespeichert als einfache Textdatei in
//! %APPDATA%\Exchange-Monitor\einstellungen.txt (portabel: nichts neben der exe).
//!
//! Die Datei ist vom Benutzer beschreibbar und wird deshalb wie jede Eingabe geprüft:
//! Größe, Anzahl der Einträge, Zahlenbereiche, Pfadlänge, keine Steuerzeichen.

use std::net::IpAddr;
use std::path::{Path, PathBuf};

pub const DATEI: &str = "einstellungen.txt";
const MAX_DATEI: u64 = 64 * 1024;
const MAX_ORDNER: usize = 32;
const MAX_AUSNAHMEN: usize = 500;
const MAX_PFAD: usize = 1024;
/// Engste erlaubte Netzmaske für Ausnahmen (größere Bereiche würden zu viel verstecken)
const MIN_PREFIX_V4: u8 = 8;
const MIN_PREFIX_V6: u8 = 32;
/// Erlaubter Bereich für die Schwellen
pub const SCHWELLE_MIN: usize = 1;
pub const SCHWELLE_MAX: usize = 10_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Erscheinung {
    /// folgt der Windows-Einstellung
    #[default]
    System,
    Hell,
    Dunkel,
}

impl Erscheinung {
    fn wort(self) -> &'static str {
        match self {
            Erscheinung::System => "system",
            Erscheinung::Hell => "hell",
            Erscheinung::Dunkel => "dunkel",
        }
    }
}

/// Oberflächensprache
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Sprache {
    /// folgt der Windows-Anzeigesprache
    #[default]
    System,
    Deutsch,
    Englisch,
}

impl Sprache {
    fn wort(self) -> &'static str {
        match self {
            Sprache::System => "system",
            Sprache::Deutsch => "de",
            Sprache::Englisch => "en",
        }
    }

    /// Stellt die Sprache für die ganze Oberfläche ein.
    pub fn anwenden(self) {
        crate::sprache::setzen(match self {
            Sprache::System => !crate::sprache::system_deutsch(),
            Sprache::Deutsch => false,
            Sprache::Englisch => true,
        });
    }
}

/// Ab wann ein Hinweis erscheint (je 60 Minuten).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Schwellen {
    /// verschiedene IPs je Benutzer
    pub ips_je_benutzer: usize,
    /// Fehlanmeldungen je Benutzer
    pub fehler_benutzer: usize,
    /// Fehlanmeldungen je IP
    pub fehler_ip: usize,
    /// verschiedene Konten je IP mit Outlook-App-Kennung (vorgetäuschte App)
    pub spray_konten: usize,
}

impl Default for Schwellen {
    fn default() -> Self {
        Schwellen {
            ips_je_benutzer: crate::model::ALERT_MANY_IPS,
            fehler_benutzer: crate::model::ALERT_FAILS_USER,
            fehler_ip: crate::model::ALERT_FAILS_IP,
            spray_konten: crate::model::ALERT_APP_SPRAY_ACCOUNTS,
        }
    }
}

/// IP-Adresse oder Netzbereich ("192.168.10.0/24", "2001:db8::/32").
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Netz {
    pub text: String,
    addr: IpAddr,
    prefix: u8,
}

impl Netz {
    pub fn parse(s: &str) -> Option<Netz> {
        let s = s.trim();
        let (a, p) = match s.split_once('/') {
            Some((a, p)) => (a, Some(p.parse::<u8>().ok()?)),
            None => (s, None),
        };
        let addr: IpAddr = a.parse().ok()?;
        let max = if addr.is_ipv4() { 32 } else { 128 };
        let prefix = p.unwrap_or(max);
        if prefix > max {
            return None;
        }
        Some(Netz { text: s.to_string(), addr, prefix })
    }

    pub fn contains(&self, ip: &IpAddr) -> bool {
        // IPv4 auch als IPv6-gemappte Adresse (::ffff:a.b.c.d) erkennen
        let ip = match ip {
            IpAddr::V6(v6) => v6.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(*ip),
            v4 => *v4,
        };
        match (self.addr, ip) {
            (IpAddr::V4(n), IpAddr::V4(i)) => {
                let mask = if self.prefix == 0 { 0 } else { u32::MAX << (32 - self.prefix) };
                u32::from(n) & mask == u32::from(i) & mask
            }
            (IpAddr::V6(n), IpAddr::V6(i)) => {
                let mask = if self.prefix == 0 { 0 } else { u128::MAX << (128 - self.prefix) };
                u128::from(n) & mask == u128::from(i) & mask
            }
            _ => false,
        }
    }
}

/// Benutzer und IPs/Netze, für die keine Hinweise erzeugt werden.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Ausnahmen {
    /// Kurznamen, klein geschrieben
    pub benutzer: Vec<String>,
    pub netze: Vec<Netz>,
}

impl Ausnahmen {
    pub fn benutzer(&self, short_lower: &str) -> bool {
        self.benutzer.iter().any(|b| b == short_lower)
    }

    pub fn ip(&self, ip: &str) -> bool {
        ip.parse::<IpAddr>().is_ok_and(|a| self.netze.iter().any(|n| n.contains(&a)))
    }

    /// Benutzer aus Freitext (eine Zeile je Benutzer; "DOMÄNE\name" oder "name").
    pub fn benutzer_aus(text: &str) -> Vec<String> {
        let mut v: Vec<String> = text
            .lines()
            .map(|l| crate::parse::sanitize(l.trim()))
            .filter(|l| !l.is_empty())
            .map(|l| crate::parse::short_user(&l).to_lowercase())
            .filter(|l| !l.is_empty())
            .collect();
        v.sort();
        v.dedup();
        v.truncate(MAX_AUSNAHMEN);
        v
    }

    /// Netze aus Freitext; zweiter Wert: ungültige Zeilen (für die Anzeige im Fenster).
    pub fn netze_aus(text: &str) -> (Vec<Netz>, Vec<String>) {
        let (mut ok, mut falsch) = (Vec::new(), Vec::new());
        for l in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
            match Netz::parse(l) {
                // Pentest-Fix: zu weite Bereiche (z. B. 0.0.0.0/0) würden alle Hinweise abschalten
                Some(n) if n.prefix < if n.addr.is_ipv4() { MIN_PREFIX_V4 } else { MIN_PREFIX_V6 } => {
                    falsch.push(tf!("{} (Bereich zu groß)", "{} (range too large)", crate::parse::sanitize(l)))
                }
                Some(n) if ok.len() < MAX_AUSNAHMEN => ok.push(n),
                Some(_) => {}
                None => falsch.push(crate::parse::sanitize(l)),
            }
        }
        (ok, falsch)
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Einstellungen {
    pub erscheinung: Erscheinung,
    pub sprache: Sprache,
    /// Logordner; leer = Standardordner von Exchange
    pub log_dirs: Vec<PathBuf>,
    /// Ordner der Nachrichtenverfolgung; None = Standard
    pub tracking_dir: Option<PathBuf>,
    pub schwellen: Schwellen,
    pub ausnahmen: Ausnahmen,
    /// Taskleiste blinkt bei neuem Hinweis
    pub melden: bool,
}

impl Default for Einstellungen {
    fn default() -> Self {
        Einstellungen {
            erscheinung: Erscheinung::System,
            sprache: Sprache::System,
            log_dirs: Vec::new(),
            tracking_dir: None,
            schwellen: Schwellen::default(),
            ausnahmen: Ausnahmen::default(),
            melden: true,
        }
    }
}

/// Pfade aus Freitext (eine Zeile je Ordner); zweiter Wert: ungültige Zeilen.
pub fn pfade_aus(text: &str) -> (Vec<PathBuf>, Vec<String>) {
    let (mut ok, mut falsch) = (Vec::new(), Vec::new());
    for l in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        match pfad_ok(l) {
            Some(p) if ok.len() < MAX_ORDNER => ok.push(p),
            Some(_) => {}
            None => falsch.push(crate::parse::sanitize(l)),
        }
    }
    (ok, falsch)
}

/// Pfad nur übernehmen, wenn er plausibel ist (Länge, keine Steuerzeichen, absolut).
pub fn pfad_ok(s: &str) -> Option<PathBuf> {
    let s = s.trim();
    if s.is_empty() || s.len() > MAX_PFAD || s.chars().any(|c| c.is_control()) || crate::parse::sanitize(s) != s {
        return None;
    }
    let p = PathBuf::from(s);
    // unter Windows: "C:\…" oder "\\server\freigabe\…"; zum Testen auch Unix-Pfade
    (p.is_absolute() || s.starts_with("\\\\")).then_some(p)
}

impl Einstellungen {
    pub fn pfad() -> PathBuf {
        crate::geo::settings_dir().unwrap_or_else(std::env::temp_dir).join(DATEI)
    }

    /// Lädt die Datei; fehlt sie oder ist sie unbrauchbar, gelten die Voreinstellungen.
    pub fn laden() -> Einstellungen {
        Self::laden_von(&Self::pfad())
    }

    pub fn laden_von(path: &Path) -> Einstellungen {
        let Ok(md) = std::fs::symlink_metadata(path) else { return Einstellungen::default() };
        if !md.file_type().is_file() || md.len() > MAX_DATEI {
            return Einstellungen::default();
        }
        std::fs::read_to_string(path).map(|t| Self::aus_text(&t)).unwrap_or_default()
    }

    pub fn aus_text(text: &str) -> Einstellungen {
        let mut e = Einstellungen::default();
        let mut netze = String::new();
        let mut benutzer = String::new();
        for l in text.lines() {
            let l = l.trim();
            if l.starts_with('#') {
                continue;
            }
            let Some((k, v)) = l.split_once('=') else { continue };
            let (k, v) = (k.trim(), v.trim());
            let zahl = || v.parse::<usize>().ok().filter(|n| (SCHWELLE_MIN..=SCHWELLE_MAX).contains(n));
            match k {
                "erscheinung" => {
                    e.erscheinung = match v {
                        "hell" => Erscheinung::Hell,
                        "dunkel" => Erscheinung::Dunkel,
                        _ => Erscheinung::System,
                    }
                }
                "sprache" => {
                    e.sprache = match v {
                        "de" => Sprache::Deutsch,
                        "en" => Sprache::Englisch,
                        _ => Sprache::System,
                    }
                }
                "logordner" if e.log_dirs.len() < MAX_ORDNER => e.log_dirs.extend(pfad_ok(v)),
                "nachrichtenverfolgung" => e.tracking_dir = pfad_ok(v),
                "schwelle_ips_je_benutzer" => e.schwellen.ips_je_benutzer = zahl().unwrap_or(e.schwellen.ips_je_benutzer),
                "schwelle_fehler_benutzer" => e.schwellen.fehler_benutzer = zahl().unwrap_or(e.schwellen.fehler_benutzer),
                "schwelle_fehler_ip" => e.schwellen.fehler_ip = zahl().unwrap_or(e.schwellen.fehler_ip),
                "schwelle_spray_konten" => e.schwellen.spray_konten = zahl().unwrap_or(e.schwellen.spray_konten),
                "ausnahme_benutzer" => {
                    benutzer.push_str(v);
                    benutzer.push('\n');
                }
                "ausnahme_ip" => {
                    netze.push_str(v);
                    netze.push('\n');
                }
                "melden" => e.melden = v != "0",
                _ => {}
            }
        }
        e.ausnahmen.benutzer = Ausnahmen::benutzer_aus(&benutzer);
        e.ausnahmen.netze = Ausnahmen::netze_aus(&netze).0;
        e
    }

    pub fn als_text(&self) -> String {
        let mut t = String::from("# Exchange-Monitor – Einstellungen (wird vom Programm geschrieben)\r\n");
        t.push_str(&format!("erscheinung={}\r\n", self.erscheinung.wort()));
        t.push_str(&format!("sprache={}\r\n", self.sprache.wort()));
        for d in &self.log_dirs {
            t.push_str(&format!("logordner={}\r\n", d.display()));
        }
        if let Some(d) = &self.tracking_dir {
            t.push_str(&format!("nachrichtenverfolgung={}\r\n", d.display()));
        }
        let s = &self.schwellen;
        t.push_str(&format!(
            "schwelle_ips_je_benutzer={}\r\nschwelle_fehler_benutzer={}\r\nschwelle_fehler_ip={}\r\nschwelle_spray_konten={}\r\n",
            s.ips_je_benutzer, s.fehler_benutzer, s.fehler_ip, s.spray_konten
        ));
        for b in &self.ausnahmen.benutzer {
            t.push_str(&format!("ausnahme_benutzer={b}\r\n"));
        }
        for n in &self.ausnahmen.netze {
            t.push_str(&format!("ausnahme_ip={}\r\n", n.text));
        }
        t.push_str(&format!("melden={}\r\n", u8::from(self.melden)));
        t
    }

    /// Speichert (Temp-Datei, dann umbenennen).
    pub fn speichern(&self) -> std::io::Result<()> {
        self.speichern_nach(&Self::pfad())
    }

    pub fn speichern_nach(&self, path: &Path) -> std::io::Result<()> {
        crate::export::speichern_ersetzen(path, self.als_text())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Vollständiger Pfad für das jeweilige System (unter Windows z. B. "C:\\log\\a")
    fn abs(teil: &str) -> String {
        if cfg!(windows) { format!("C:\\{}", teil.replace('/', "\\")) } else { format!("/{teil}") }
    }

    #[test]
    fn netze() {
        let n = Netz::parse("192.168.10.0/24").unwrap();
        assert!(n.contains(&"192.168.10.77".parse().unwrap()));
        assert!(!n.contains(&"192.168.11.1".parse().unwrap()));
        assert!(n.contains(&"::ffff:192.168.10.5".parse().unwrap()));
        assert!(Netz::parse("10.0.0.1").unwrap().contains(&"10.0.0.1".parse().unwrap()));
        assert!(!Netz::parse("10.0.0.1").unwrap().contains(&"10.0.0.2".parse().unwrap()));
        assert!(Netz::parse("0.0.0.0/0").unwrap().contains(&"8.8.8.8".parse().unwrap()));
        // als Ausnahme zu weit: abgelehnt
        let (ok, falsch) = Ausnahmen::netze_aus("0.0.0.0/0\n10.0.0.0/7\n10.0.0.0/8\n::/0\n2001:db8::/32");
        assert_eq!(ok.len(), 2);
        assert_eq!(falsch.len(), 3);
        assert!(falsch[0].ends_with("(Bereich zu groß)"));
        assert!(Netz::parse("2001:db8::/32").unwrap().contains(&"2001:db8:1::5".parse().unwrap()));
        for bad in ["", "300.1.1.1", "10.0.0.0/33", "10.0.0.0/x", "abc", "::/129", "10.0.0.0/-1"] {
            assert!(Netz::parse(bad).is_none(), "{bad}");
        }
        let (ok, falsch) = Ausnahmen::netze_aus("10.0.0.0/8\n\n murks \n2001:db8::1\n");
        assert_eq!((ok.len(), falsch), (2, vec!["murks".to_string()]));
    }

    #[test]
    fn hin_und_zurueck() {
        let mut e = Einstellungen::default();
        e.erscheinung = Erscheinung::Dunkel;
        e.sprache = Sprache::Englisch;
        e.log_dirs = vec![PathBuf::from(abs("log/a")), PathBuf::from(abs("log/b"))];
        e.tracking_dir = Some(PathBuf::from(abs("log/trk")));
        e.schwellen.fehler_benutzer = 25;
        e.ausnahmen.benutzer = Ausnahmen::benutzer_aus("FIRMA\\Svc-Scan\nmeier\nmeier\n");
        e.ausnahmen.netze = Ausnahmen::netze_aus("203.0.113.0/24").0;
        e.melden = false;
        let t = e.als_text();
        assert_eq!(Einstellungen::aus_text(&t), e);
        assert_eq!(e.ausnahmen.benutzer, vec!["meier".to_string(), "svc-scan".to_string()]);
        assert!(e.ausnahmen.ip("203.0.113.9") && !e.ausnahmen.ip("203.0.114.9") && !e.ausnahmen.ip("kein"));
        assert!(e.ausnahmen.benutzer("svc-scan"));
    }

    #[test]
    fn unsaubere_datei() {
        let t = format!(
            "erscheinung=lila\nsprache=klingonisch\nlogordner=relativ\\pfad\nlogordner={}\nlogordner={}\n\
             schwelle_fehler_ip=0\nschwelle_fehler_benutzer=99999999\nschwelle_ips_je_benutzer=7\n\
             ausnahme_ip=murks\nunbekannt=1\nohne_gleich\nmelden=0\n",
            abs("ok"),
            abs("mit\u{202E}bidi")
        );
        let e = Einstellungen::aus_text(&t);
        assert_eq!((e.erscheinung, e.sprache), (Erscheinung::System, Sprache::System));
        assert_eq!(e.log_dirs, vec![PathBuf::from(abs("ok"))]);
        assert_eq!(e.schwellen.fehler_ip, crate::model::ALERT_FAILS_IP);
        assert_eq!(e.schwellen.fehler_benutzer, crate::model::ALERT_FAILS_USER);
        assert_eq!(e.schwellen.ips_je_benutzer, 7);
        assert!(e.ausnahmen.netze.is_empty() && !e.melden);
        let (ok, falsch) = pfade_aus(&format!("{}\nrelativ\n\n{}\n", abs("a"), abs("b")));
        assert_eq!((ok.len(), falsch), (2, vec!["relativ".to_string()]));
        // zu viele Ordner werden begrenzt
        let viele: String = (0..100).map(|i| format!("logordner={}\n", abs(&format!("d{i}")))).collect();
        assert_eq!(Einstellungen::aus_text(&viele).log_dirs.len(), MAX_ORDNER);
    }

    #[test]
    fn speichern_und_laden() {
        let d = std::env::temp_dir().join(format!("exo_einst_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let p = d.join(DATEI);
        assert_eq!(Einstellungen::laden_von(&p), Einstellungen::default());
        let mut e = Einstellungen::default();
        e.erscheinung = Erscheinung::Hell;
        e.speichern_nach(&p).unwrap();
        e.melden = false;
        e.speichern_nach(&p).unwrap(); // Überschreiben klappt
        assert_eq!(Einstellungen::laden_von(&p), e);
        // zu große Datei wird ignoriert
        std::fs::write(&p, "x".repeat(MAX_DATEI as usize + 1)).unwrap();
        assert_eq!(Einstellungen::laden_von(&p), Einstellungen::default());
        let _ = std::fs::remove_dir_all(&d);
    }
}
