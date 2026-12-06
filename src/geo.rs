//! Land zu einer IP-Adresse (GeoIP), komplett offline.
//!
//! Datenquelle: "IP to Country Lite" von DB-IP.com, Lizenz CC BY 4.0
//! (Namensnennung: "IP-Geolokalisierung von DB-IP.com").
//!
//! Portabel: Die Datenbank wird beim Bauen in die exe eingebettet. Ist sie älter als 60 Tage,
//! wird beim Start eine aktuelle Version heruntergeladen und nur im Arbeitsspeicher gehalten –
//! das Programm legt dafür keine Datei an. Eine Datei neben der exe wird nur gelesen
//! (für Server ohne Internet), nie geschrieben.
//! Es werden nie IP-Adressen an Dritte geschickt – nur die Datenbank wird heruntergeladen.

use crate::dns::is_internal;
use crate::parse::sanitize;
use std::collections::HashSet;
use std::io::Read;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const FILE_NAME: &str = "dbip-country-lite.mmdb";
pub const MAX_AGE_DAYS: i64 = 60;
/// Voreinstellung der erlaubten Länder (DACH + Benelux), solange keine eigene Liste gespeichert ist.
pub const DEFAULT_ALLOWED: [&str; 6] = ["DE", "AT", "CH", "BE", "NL", "LU"];
pub const ALLOWED_FILE: &str = "erlaubte-laender.txt";
/// Obergrenze für die Listendatei (nicht vertrauenswürdige Eingabe).
const MAX_ALLOWED_FILE: u64 = 64 * 1024;
pub const ATTRIBUTION: &str = "IP Geolocation by DB-IP.com (CC BY 4.0)";
pub const MANUAL_URL: &str = "https://db-ip.com/db/download/ip-to-country-lite";

/// Obergrenzen gegen manipulierte Downloads (Zip-Bombe) und unsinnige Dateien.
const MAX_GZ: u64 = 64 * 1024 * 1024;
const MAX_MMDB: u64 = 256 * 1024 * 1024;
const MIN_MMDB: usize = 1024;

/// Beim Bauen eingebettete Datenbank (leer, wenn beim Bauen keine vorlag – siehe build.rs).
static EMBEDDED: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/geoip.mmdb"));

pub struct Geo {
    /// Eingebettete Datenbank wird direkt aus der exe gelesen (keine Kopie im Speicher),
    /// heruntergeladene bzw. von Hand abgelegte liegt als eigene Kopie vor.
    reader: maxminddb::Reader<std::borrow::Cow<'static, [u8]>>,
    /// Erstellungsdatum der Datenbank (Unix-Zeit)
    pub build_epoch: i64,
}

/// Land einer IP: ISO-Code (z. B. "DE") und deutscher Name.
#[derive(Debug, Clone, PartialEq)]
pub struct Country {
    pub code: String,
    name_de: String,
    name_en: String,
}

impl Country {
    /// Ländername in der Oberflächensprache (aus der Datenbank, sonst aus der Länderliste)
    pub fn name(&self) -> &str {
        let n = if crate::sprache::en() { &self.name_en } else { &self.name_de };
        if n.is_empty() { crate::laender::name(&self.code) } else { n }
    }
}

impl Geo {
    /// Prüft und öffnet eine Datenbank. Die Datei gilt als nicht vertrauenswürdig.
    pub fn from_bytes(buf: impl Into<std::borrow::Cow<'static, [u8]>>) -> Result<Geo, String> {
        let buf = buf.into();
        if buf.len() < MIN_MMDB && !cfg!(test) {
            return Err(crate::sprache::t("Datei zu klein", "file too small").into());
        }
        let reader = maxminddb::Reader::from_source(buf).map_err(|e| tf!("kein gültiges MMDB-Format ({e})", "not a valid MMDB format ({e})"))?;
        let m = reader.metadata();
        if !m.database_type.to_ascii_lowercase().contains("country") {
            return Err(tf!("falscher Datenbanktyp: {}", "wrong database type: {}", sanitize(&m.database_type)));
        }
        if m.binary_format_major_version != 2 || m.node_count == 0 {
            return Err(crate::sprache::t("unbekannte Formatversion", "unknown format version").into());
        }
        let build_epoch = i64::try_from(m.build_epoch).map_err(|_| crate::sprache::t("ungültiges Datum", "invalid date"))?;
        let geo = Geo { reader, build_epoch };
        // Probeabfragen: dürfen keinen Fehler liefern
        for ip in ["8.8.8.8", "2001:4860:4860::8888"] {
            geo.reader.lookup(ip.parse().unwrap()).map_err(|e| tf!("Testabfrage fehlgeschlagen ({e})", "test lookup failed ({e})"))?;
        }
        Ok(geo)
    }

    pub fn age_days(&self, now: i64) -> i64 {
        (now - self.build_epoch) / 86_400
    }

    /// Land einer externen IP. Interne Adressen und Loopback liefern None.
    pub fn country(&self, ip: &str) -> Option<Country> {
        let ip: IpAddr = ip.parse().ok()?;
        if is_internal(&ip) || ip.is_loopback() || ip.is_unspecified() {
            return None;
        }
        let res = self.reader.lookup(ip).ok()?;
        let rec: maxminddb::geoip2::Country = res.decode().ok()??;
        let code = rec.country.iso_code?;
        // Nur echte ISO-Codes (2 Großbuchstaben) übernehmen
        if code.len() != 2 || !code.bytes().all(|b| b.is_ascii_uppercase()) {
            return None;
        }
        let (de, en) = (rec.country.names.german.map(sanitize), rec.country.names.english.map(sanitize));
        Some(Country { code: code.to_string(), name_de: de.clone().or(en.clone()).unwrap_or_default(), name_en: en.or(de).unwrap_or_default() })
    }
}

pub fn default_allowed() -> HashSet<String> {
    DEFAULT_ALLOWED.iter().map(|s| s.to_string()).collect()
}

/// Nur bekannte ISO-Codes aus der Länderliste.
pub fn is_known_code(code: &str) -> bool {
    crate::laender::LAENDER.iter().any(|(c, ..)| *c == code)
}

/// Eigene Einstellungen liegen je Benutzer unter %APPDATA%\Exchange-Monitor (portabel:
/// im Programmordner wird nichts angelegt).
pub fn settings_dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("Exchange-Monitor"))
}

pub fn allowed_path() -> PathBuf {
    settings_dir().unwrap_or_else(std::env::temp_dir).join(ALLOWED_FILE)
}

/// Liste aus %APPDATA%; gibt es dort keine, wird eine ältere neben der exe nur gelesen.
pub fn load_allowed_any() -> HashSet<String> {
    let p = allowed_path();
    if p.exists() {
        return load_allowed(&p);
    }
    load_allowed(&db_path().with_file_name(ALLOWED_FILE))
}

/// Liest die erlaubten Länder (ein ISO-Code je Zeile, '#' = Kommentar).
/// Fehlt die Datei oder ist sie unbrauchbar, gilt die Voreinstellung.
pub fn load_allowed(path: &Path) -> HashSet<String> {
    let Ok(md) = std::fs::symlink_metadata(path) else { return default_allowed() };
    if !md.file_type().is_file() || md.len() > MAX_ALLOWED_FILE {
        return default_allowed();
    }
    let Ok(text) = std::fs::read_to_string(path) else { return default_allowed() };
    text.lines()
        .map(|l| l.split('#').next().unwrap_or("").trim().to_ascii_uppercase())
        .filter(|c| is_known_code(c))
        .collect()
}

/// Speichert die Liste (Temp-Datei, dann umbenennen).
pub fn save_allowed(path: &Path, set: &HashSet<String>) -> std::io::Result<()> {
    let mut codes: Vec<&String> = set.iter().filter(|c| is_known_code(c)).collect();
    codes.sort();
    let mut text = String::from("# Länder, aus denen Anmeldungen als normal gelten (ISO-Code je Zeile)\r\n");
    for c in codes {
        let name = crate::laender::LAENDER.iter().find(|(k, ..)| *k == c.as_str()).map(|(_, n, _)| *n).unwrap_or("");
        text.push_str(&format!("{c}  # {name}\r\n"));
    }
    crate::export::speichern_ersetzen(path, text)
}

/// Optionale, von Hand abgelegte Datenbank neben der exe (wird nur gelesen).
pub fn db_path() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
        .join(FILE_NAME)
}

fn load_file(path: &Path) -> Result<Geo, String> {
    let md = std::fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !md.file_type().is_file() {
        return Err(crate::sprache::t("keine reguläre Datei", "not a regular file").into());
    }
    if md.len() > MAX_MMDB {
        return Err(crate::sprache::t("Datei zu groß", "file too large").into());
    }
    Geo::from_bytes(std::fs::read(path).map_err(|e| e.to_string())?)
}

/// Ergebnis der Startprüfung.
pub struct Outcome {
    pub geo: Option<Geo>,
    /// Meldung für das Fenster (None = alles aktuell, kein Fenster nötig)
    pub message: Option<String>,
    pub error: bool,
}

fn base_url() -> String {
    // Nur in Testbuilds umlenkbar (lokaler Testserver); im Release fest auf DB-IP.
    #[cfg(debug_assertions)]
    if let Ok(u) = std::env::var("EXOUTLOOK_GEO_BASE") {
        return u;
    }
    "https://download.db-ip.com/free".into()
}

fn date(epoch: i64) -> String {
    time::OffsetDateTime::from_unix_timestamp(epoch)
        .ok()
        .and_then(|d| {
            if crate::sprache::en() {
                d.format(time::macros::format_description!("[year]-[month]-[day]")).ok()
            } else {
                d.format(time::macros::format_description!("[day].[month].[year]")).ok()
            }
        })
        .unwrap_or_default()
}

/// Lädt die aktuelle (oder vorige Monats-)Datenbank und prüft sie – nur im Arbeitsspeicher.
fn download(now: i64, base: &str) -> Result<Geo, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .tls_config(
            ureq::tls::TlsConfig::builder()
                // Windows-Zertifikatsspeicher (funktioniert auch mit SSL-Inspection der Firewall)
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .https_only(!cfg!(debug_assertions))
        .max_redirects(3)
        .timeout_global(Some(Duration::from_secs(120)))
        .proxy(ureq::Proxy::try_from_env())
        .user_agent("ExOutlookMonitor")
        .build()
        .into();
    let today = time::OffsetDateTime::from_unix_timestamp(now).map_err(|e| e.to_string())?;
    let this = (today.year(), u8::from(today.month()));
    let prev = if this.1 == 1 { (this.0 - 1, 12) } else { (this.0, this.1 - 1) };
    let mut last_err = String::new();
    for (y, m) in [this, prev] {
        let url = format!("{base}/dbip-country-lite-{y}-{m:02}.mmdb.gz");
        let gz = match agent.get(&url).call() {
            Ok(mut r) => match r.body_mut().with_config().limit(MAX_GZ).read_to_vec() {
                Ok(b) => b,
                Err(e) => {
                    last_err = format!("{url}: {e}");
                    continue;
                }
            },
            Err(e) => {
                last_err = format!("{url}: {e}");
                continue;
            }
        };
        let mut mmdb = Vec::new();
        flate2::read::GzDecoder::new(&gz[..])
            .take(MAX_MMDB + 1)
            .read_to_end(&mut mmdb)
            .map_err(|e| tf!("Entpacken fehlgeschlagen: {e}", "unpacking failed: {e}"))?;
        if mmdb.len() as u64 > MAX_MMDB {
            return Err(crate::sprache::t("entpackte Datei zu groß – Download verworfen", "unpacked file too large – download discarded").into());
        }
        return Geo::from_bytes(mmdb).map_err(|e| tf!("Download ungültig: {e}", "download invalid: {e}"));
    }
    Err(last_err)
}

/// Startprüfung: eingebettete Datenbank (oder eine von Hand neben die exe gelegte, falls neuer)
/// verwenden; ist sie älter als 60 Tage oder fehlt, eine aktuelle nur in den Speicher laden.
pub fn ensure(now: i64, on_download: impl FnOnce(&str)) -> Outcome {
    ensure_from(EMBEDDED, &db_path(), now, &base_url(), on_download)
}

fn ensure_from(embedded: &'static [u8], manual: &Path, now: i64, base: &str, on_download: impl FnOnce(&str)) -> Outcome {
    let eingebettet = (!embedded.is_empty()).then(|| Geo::from_bytes(embedded).ok()).flatten();
    let datei = manual.exists().then(|| load_file(manual).ok()).flatten();
    // die neuere von beiden verwenden
    let vorhanden = match (eingebettet, datei) {
        (Some(a), Some(b)) => Some(if b.build_epoch > a.build_epoch { b } else { a }),
        (a, b) => a.or(b),
    };
    let reason = match &vorhanden {
        Some(g) if g.age_days(now) <= MAX_AGE_DAYS => {
            return Outcome { geo: vorhanden, message: None, error: false };
        }
        Some(g) => tf!("Die GeoIP-Datenbank ist {} Tage alt (Stand {}).", "The GeoIP database is {} days old (as of {}).", g.age_days(now), date(g.build_epoch)),
        None => crate::sprache::t("In diese Version ist keine GeoIP-Datenbank eingebaut.", "This version has no built-in GeoIP database.").to_string(),
    };
    on_download(&reason);
    match download(now, base) {
        Ok(g) => Outcome {
            message: Some(tf!(
                "{reason}\n\nEine aktuelle Datenbank wurde heruntergeladen und geprüft (Stand {}).\n\
                 Sie wird nur im Arbeitsspeicher gehalten – es wird keine Datei angelegt.\n\
                 Eine neuere Programmversion bringt sie wieder fest eingebaut mit.",
                "{reason}\n\nA current database was downloaded and verified (as of {}).\n\
                 It is kept in memory only – no file is created.\n\
                 A newer program version will have it built in again.",
                date(g.build_epoch)
            )),
            geo: Some(g),
            error: false,
        },
        Err(e) => {
            let manual_hint = tf!(
                "Ohne Internet: Datei „IP to Country Lite“ (MMDB) von {MANUAL_URL} laden, entpacken und als\n{}\nablegen (wird nur gelesen).",
                "Without internet: download “IP to Country Lite” (MMDB) from {MANUAL_URL}, unpack it and save it as\n{}\n(read only).",
                manual.display()
            );
            match vorhanden {
                Some(old) => Outcome {
                    message: Some(tf!(
                        "{reason}\n\nDie Aktualisierung ist fehlgeschlagen:\n{e}\n\nDie vorhandene Datenbank wird weiter verwendet.\n{manual_hint}",
                        "{reason}\n\nThe update failed:\n{e}\n\nThe existing database is still used.\n{manual_hint}"
                    )),
                    geo: Some(old),
                    error: true,
                },
                None => Outcome {
                    message: Some(tf!(
                        "{reason}\n\nDer Download ist fehlgeschlagen:\n{e}\n\nDie Spalte „Land“ bleibt leer, alles andere funktioniert.\n{manual_hint}",
                        "{reason}\n\nThe download failed:\n{e}\n\nThe “Country” column stays empty, everything else works.\n{manual_hint}"
                    )),
                    geo: None,
                    error: true,
                },
            }
        }
    }
}

/// Kurzform für die Seitenleiste; die Quellenangabe (DB-IP.com) bleibt sichtbar,
/// die vollständige Angabe steht im Tooltip (status_line).
pub fn status_kurz(geo: Option<&Geo>) -> String {
    match geo {
        Some(g) => format!("GeoIP: DB-IP.com · {}", date(g.build_epoch)),
        None => crate::sprache::t("GeoIP: nicht verfügbar", "GeoIP: not available").into(),
    }
}

pub fn status_line(geo: Option<&Geo>, now: i64) -> String {
    match geo {
        Some(g) => tf!("GeoIP: Stand {} ({} Tage) – {ATTRIBUTION}", "GeoIP: as of {} ({} days) – {ATTRIBUTION}", date(g.build_epoch), g.age_days(now)),
        None => crate::sprache::t("GeoIP: nicht verfügbar", "GeoIP: not available").into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_db() -> Vec<u8> {
        std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/test.mmdb")).expect("testdata/test.mmdb fehlt")
    }

    #[test]
    fn lookup_countries() {
        let g = Geo::from_bytes(test_db()).unwrap();
        assert_eq!(g.country("80.187.1.2").unwrap().code, "DE");
        assert_eq!(g.country("80.187.1.2").unwrap().name(), "Deutschland");
        assert_eq!(g.country("45.1.2.3").unwrap().code, "RU");
        assert_eq!(g.country("192.168.1.1"), None);
        assert_eq!(g.country("127.0.0.1"), None);
        assert_eq!(g.country("kein-ip"), None);
        assert!(default_allowed().contains("DE") && default_allowed().contains("LU") && !default_allowed().contains("RU"));
    }

    #[test]
    fn rejects_garbage() {
        assert!(Geo::from_bytes(vec![0u8; 5000]).is_err());
        assert!(Geo::from_bytes(Vec::new()).is_err());
        let mut d = test_db();
        let n = d.len();
        d.truncate(n / 2);
        assert!(Geo::from_bytes(d).is_err());
        // zufällig verfälschte Bytes dürfen nicht zum Absturz führen
        let mut seed: u64 = 42;
        for _ in 0..300 {
            let mut d = test_db();
            for _ in 0..8 {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                let i = (seed as usize) % d.len();
                d[i] = (seed >> 32) as u8;
            }
            if let Ok(g) = Geo::from_bytes(d) {
                for ip in ["80.1.1.1", "45.1.1.1", "52.1.1.1", "1.1.1.1", "2a00::1"] {
                    let _ = g.country(ip);
                }
            }
        }
    }

    #[test]
    fn ensure_uses_fresh_embedded_db_without_files() {
        let dir = std::env::temp_dir().join(format!("exoutlook-geo-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let g = Geo::from_bytes(test_db()).unwrap();
        let o = ensure_from(test_db().leak(), &dir.join(FILE_NAME), g.build_epoch + 86_400, "http://127.0.0.1:9", |_| {
            panic!("kein Download erwartet")
        });
        assert!(o.geo.is_some() && o.message.is_none() && !o.error);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0, "es darf keine Datei angelegt werden");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod tests_update {
    use super::*;

    #[test]
    fn stale_file_kept_when_download_fails() {
        // Download-Ziel nicht erreichbar -> alte Datei bleibt, Meldung mit Anleitung
        let dir = std::env::temp_dir().join(format!("exoutlook-geo-stale-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join(FILE_NAME);
        let db = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/test.mmdb")).unwrap();
        std::fs::write(&p, &db).unwrap();
        let epoch = Geo::from_bytes(db.clone()).unwrap().build_epoch;
        let mut called = false;
        let o = ensure_from(&[], &p, epoch + 61 * 86_400, "http://127.0.0.1:9", |_| called = true);
        assert!(called);
        assert!(o.error && o.geo.is_some());
        assert!(o.message.unwrap().contains("vorhandene Datenbank wird weiter verwendet"));
        assert_eq!(std::fs::read(&p).unwrap(), db);
        // nur die von Hand abgelegte Datei, keine neuen
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn nothing_embedded_and_offline() {
        let dir = std::env::temp_dir().join(format!("exoutlook-geo-none-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let o = ensure_from(&[], &dir.join(FILE_NAME), 2_000_000_000, "http://127.0.0.1:9", |_| {});
        assert!(o.error && o.geo.is_none());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod tests_allowed {
    use super::*;

    #[test]
    fn allowed_list_roundtrip_and_validation() {
        let dir = std::env::temp_dir().join(format!("exoutlook-allowed-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join(ALLOWED_FILE);
        // fehlt -> Voreinstellung
        assert_eq!(load_allowed(&p), default_allowed());
        let mut set: HashSet<String> = ["DE", "PL", "XX", "<script>"].iter().map(|s| s.to_string()).collect();
        save_allowed(&p, &set).unwrap();
        set.retain(|c| is_known_code(c));
        assert_eq!(load_allowed(&p), set); // nur DE und PL
        // manipulierte Datei: unbekannte Codes, Steuerzeichen, Überlänge werden ignoriert
        std::fs::write(&p, "de\n\u{202E}RU\nZZ\nAT # Österreich\n").unwrap();
        let l = load_allowed(&p);
        assert!(l.contains("DE") && l.contains("AT") && !l.contains("RU") && l.len() == 2);
        std::fs::write(&p, "A".repeat(100_000)).unwrap();
        assert_eq!(load_allowed(&p), default_allowed());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
