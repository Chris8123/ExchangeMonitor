//! Postfachverzeichnis aus dem Active Directory: übersetzt die Postfach-GUID aus dem
//! MapiHttp-Log (Spalte "MailboxId") in Name, Adresse, Typ und Besitzer.
//!
//! Nur lesend, über die Windows-LDAP-API (wldap32) mit dem angemeldeten Konto – keine
//! PowerShell, kein Exchange-Snap-in. Ergebnisse werden nur im Arbeitsspeicher gehalten.

use crate::parse::sanitize;
use std::collections::HashMap;

/// Obergrenze gegen Speicherverbrauch (Postfächer + Archive).
pub const MAX_MAILBOXES: usize = 200_000;
/// Neu laden nach so vielen Sekunden.
pub const REFRESH_SECS: u64 = 3600;

#[derive(Debug, Clone, PartialEq)]
pub struct MbInfo {
    pub name: String,
    pub mail: String,
    /// msExchRecipientTypeDetails
    pub typ: u64,
    /// Konto, das sich mit diesem Postfach anmeldet ("DOMÄNE\name"): bei verknüpften Postfächern
    /// das Masterkonto, sonst das AD-Konto selbst. Leer bei freigegebenen/Raum-/Systempostfächern.
    pub owner: String,
    /// Eintrag gehört zum Online-Archiv des Postfachs
    pub archive: bool,
}

impl MbInfo {
    pub fn typ_text(&self) -> &'static str {
        if self.archive {
            return "Archiv";
        }
        typ_text(self.typ)
    }

    /// Gehört das Postfach dem angemeldeten Benutzer (z. B. "FIRMA\meier")?
    pub fn owned_by(&self, user_full: &str) -> bool {
        !self.owner.is_empty() && self.owner.eq_ignore_ascii_case(user_full)
    }

    /// Anzeigename, bei Archiven mit Zusatz
    pub fn label(&self) -> String {
        if self.archive { format!("Archiv {}", self.name) } else { self.name.clone() }
    }
}

/// Lesbarer Postfachtyp aus msExchRecipientTypeDetails.
pub fn typ_text(t: u64) -> &'static str {
    match t {
        1 => "Benutzer",
        2 => "Verknüpft",
        4 => "Freigegeben",
        16 | 8_589_934_592 => "Raum",
        32 => "Ressource",
        68_719_476_736 => "Öffentliche Ordner",
        8_388_608 | 536_870_912 | 549_755_813_888 => "System",
        _ => "Postfach",
    }
}

/// Typen, die niemand mit eigenem Konto öffnet – dort wird kein Besitzer aufgelöst.
#[cfg_attr(not(windows), allow(dead_code))]
fn ohne_besitzer(t: u64) -> bool {
    matches!(t, 4 | 16 | 32 | 8_589_934_592 | 68_719_476_736 | 8_388_608 | 536_870_912 | 549_755_813_888)
}

#[derive(Debug, Default)]
pub struct Directory {
    pub by_guid: HashMap<String, MbInfo>,
    /// primäre Adresse (klein) -> GUID, für EWS-Zielpostfächer ("smtp:…")
    by_mail: HashMap<String, String>,
}

impl Directory {
    /// Schlüssel ist eine Postfach-GUID oder "smtp:adresse".
    pub fn get(&self, key: &str) -> Option<&MbInfo> {
        match key.strip_prefix("smtp:") {
            Some(a) => self.by_mail.get(a).and_then(|g| self.by_guid.get(g)),
            None => self.by_guid.get(key),
        }
    }

    /// Eigene Maildomänen (aus den primären Adressen der Postfächer), klein geschrieben.
    pub fn domains(&self) -> std::collections::HashSet<String> {
        self.by_mail.keys().filter_map(|m| m.rsplit_once('@')).map(|(_, d)| d.to_string()).collect()
    }

    fn insert(&mut self, guid: String, info: MbInfo) {
        if self.by_guid.len() < MAX_MAILBOXES {
            if !info.archive && !info.mail.is_empty() {
                self.by_mail.insert(info.mail.to_ascii_lowercase(), guid.clone());
            }
            self.by_guid.insert(guid, info);
        }
    }
}

/// GUID aus den 16 Bytes eines AD-Attributs (Windows-Reihenfolge: die ersten drei Felder
/// little-endian), Ausgabe klein geschrieben wie im Log.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn guid_from_bytes(b: &[u8]) -> Option<String> {
    let b: &[u8; 16] = b.try_into().ok()?;
    Some(format!(
        "{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
        u16::from_le_bytes([b[4], b[5]]),
        u16::from_le_bytes([b[6], b[7]]),
        b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]
    ))
}

/// SID "S-1-5-10" (NT-AUTORITÄT\SELBST) steht bei freigegebenen Postfächern als Masterkonto.
#[cfg_attr(not(windows), allow(dead_code))]
fn is_self_sid(b: &[u8]) -> bool {
    b == [1, 1, 0, 0, 0, 0, 0, 5, 10, 0, 0, 0]
}

/// Ein AD-Objekt mit den gelesenen Rohwerten (für Tests ohne AD getrennt von der Abfrage).
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Default)]
struct Roh {
    name: String,
    mail: String,
    typ: String,
    mailbox_guid: Vec<u8>,
    archive_guid: Vec<u8>,
    master_sid: Vec<u8>,
    object_sid: Vec<u8>,
}

/// Übernimmt ein AD-Objekt; `lookup` übersetzt eine SID in "DOMÄNE\name".
#[cfg_attr(not(windows), allow(dead_code))]
fn aufnehmen(dir: &mut Directory, r: Roh, lookup: &mut dyn FnMut(&[u8]) -> Option<String>) {
    let typ: u64 = r.typ.trim().parse().unwrap_or(0);
    let owner = if ohne_besitzer(typ) {
        String::new()
    } else if !r.master_sid.is_empty() && !is_self_sid(&r.master_sid) {
        lookup(&r.master_sid).unwrap_or_default()
    } else if !r.object_sid.is_empty() {
        lookup(&r.object_sid).unwrap_or_default()
    } else {
        String::new()
    };
    let name = sanitize(&r.name);
    let mail = sanitize(&r.mail);
    let owner = sanitize(&owner);
    let name = if name.is_empty() { mail.clone() } else { name };
    if let Some(g) = guid_from_bytes(&r.mailbox_guid) {
        dir.insert(g, MbInfo { name: name.clone(), mail: mail.clone(), typ, owner: owner.clone(), archive: false });
    }
    if let Some(g) = guid_from_bytes(&r.archive_guid) {
        dir.insert(g, MbInfo { name, mail, typ, owner, archive: true });
    }
}

/// Lädt das Verzeichnis. Fehlertext ist für die Anzeige gedacht.
#[cfg(windows)]
pub fn load() -> Result<Directory, String> {
    win::load()
}

/// Außerhalb von Windows gibt es kein AD; im Debug-Build kann zum Testen eine
/// Tabelle (GUID, Typ, Besitzer, Name, Adresse – tabgetrennt) angegeben werden.
#[cfg(not(windows))]
pub fn load() -> Result<Directory, String> {
    #[cfg(debug_assertions)]
    if let Some(p) = std::env::var_os("EXOUTLOOK_DIRECTORY") {
        let text = std::fs::read_to_string(p).map_err(|e| e.to_string())?;
        let mut dir = Directory::default();
        for l in text.lines() {
            let f: Vec<&str> = l.split('\t').collect();
            if let [g, t, o, n, m] = f[..] {
                let archive = g.starts_with('A');
                let g = g.trim_start_matches('A').to_string();
                dir.insert(g, MbInfo { name: n.into(), mail: m.into(), typ: t.parse().unwrap_or(0), owner: o.into(), archive });
            }
        }
        return Ok(dir);
    }
    Err("Active Directory nur unter Windows verfügbar".into())
}

#[cfg(windows)]
mod win {
    use super::{aufnehmen, Directory, Roh, MAX_MAILBOXES};
    use std::collections::HashMap;
    use windows_sys::Win32::Networking::Ldap::*;
    use windows_sys::Win32::Security::{LookupAccountSidW, SID_NAME_USE};

    /// LDAP_AUTH_NEGOTIATE (Kerberos/NTLM mit dem angemeldeten Konto)
    const AUTH_NEGOTIATE: u32 = 0x0486;
    /// LDAP_OPT_ON aus winldap.h: Windows erwartet hier wörtlich den Zeigerwert 1 (wird nicht gelesen)
    #[allow(clippy::manual_dangling_ptr)]
    const OPT_ON: *const core::ffi::c_void = 1 as *const _;
    const LDAP_PORT: u32 = 389;
    const TIMEOUT_SECS: i32 = 30;

    fn w(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// Verbindung, wird beim Verlassen immer getrennt
    struct Ld(*mut LDAP);
    impl Drop for Ld {
        fn drop(&mut self) {
            unsafe { ldap_unbind(self.0) };
        }
    }

    unsafe fn strings(ld: *mut LDAP, e: *mut LDAPMessage, attr: &[u16]) -> String {
        let v = unsafe { ldap_get_valuesW(ld, e, attr.as_ptr()) };
        if v.is_null() {
            return String::new();
        }
        let first = unsafe { *v };
        let mut out = String::new();
        if !first.is_null() {
            let mut n = 0usize;
            // Länge begrenzen (Attribute im AD sind ohnehin kurz)
            while n < 1024 && unsafe { *first.add(n) } != 0 {
                n += 1;
            }
            out = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(first, n) });
        }
        unsafe { ldap_value_freeW(v as *const _) };
        out
    }

    unsafe fn bytes(ld: *mut LDAP, e: *mut LDAPMessage, attr: &[u16]) -> Vec<u8> {
        let v = unsafe { ldap_get_values_lenW(ld, e, attr.as_ptr()) };
        if v.is_null() {
            return Vec::new();
        }
        let first = unsafe { *v };
        let mut out = Vec::new();
        if !first.is_null() {
            let bv = unsafe { &*first };
            // GUID 16 Byte, SID max. 68 Byte – alles andere ist kein gültiger Wert
            if !bv.bv_val.is_null() && bv.bv_len <= 68 {
                out = unsafe { std::slice::from_raw_parts(bv.bv_val as *const u8, bv.bv_len as usize) }.to_vec();
            }
        }
        unsafe { ldap_value_free_len(v) };
        out
    }

    fn sid_name(sid: &[u8]) -> Option<String> {
        // Mindestlänge einer SID: 8 Byte Kopf; Anzahl der Unterautoritäten muss passen
        if sid.len() < 8 || sid[0] != 1 || sid.len() != 8 + 4 * sid[1] as usize {
            return None;
        }
        let (mut name, mut dom) = ([0u16; 256], [0u16; 256]);
        let (mut nl, mut dl) = (name.len() as u32, dom.len() as u32);
        let mut use_: SID_NAME_USE = 0;
        let ok = unsafe {
            LookupAccountSidW(std::ptr::null(), sid.as_ptr() as *mut _, name.as_mut_ptr(), &mut nl, dom.as_mut_ptr(), &mut dl, &mut use_)
        };
        if ok == 0 {
            return None;
        }
        let n = String::from_utf16_lossy(&name[..(nl as usize).min(name.len())]);
        let d = String::from_utf16_lossy(&dom[..(dl as usize).min(dom.len())]);
        Some(if d.is_empty() { n } else { format!("{d}\\{n}") })
    }

    fn err(what: &str, rc: u32) -> String {
        format!("AD-Abfrage fehlgeschlagen ({what}, LDAP-Fehler {rc})")
    }

    pub fn load() -> Result<Directory, String> {
        unsafe {
            // Ohne Servernamen: Domänencontroller der eigenen Domäne (wie "serverless binding")
            let raw = ldap_initW(std::ptr::null(), LDAP_PORT);
            if raw.is_null() {
                return Err(err("Verbindung", LdapGetLastError()));
            }
            let ld = Ld(raw);
            let v3: u32 = 3;
            ldap_set_optionW(ld.0, LDAP_OPT_PROTOCOL_VERSION as i32, &v3 as *const u32 as *const _);
            // Keine Verweise auf fremde Server verfolgen
            ldap_set_optionW(ld.0, LDAP_OPT_REFERRALS as i32, std::ptr::null());
            // Signieren und verschlüsseln (Kerberos/NTLM) – nichts im Klartext
            ldap_set_optionW(ld.0, LDAP_OPT_SIGN as i32, OPT_ON);
            ldap_set_optionW(ld.0, LDAP_OPT_ENCRYPT as i32, OPT_ON);
            let limit: u32 = TIMEOUT_SECS as u32;
            ldap_set_optionW(ld.0, LDAP_OPT_TIMELIMIT as i32, &limit as *const u32 as *const _);
            let mut tv = LDAP_TIMEVAL { tv_sec: TIMEOUT_SECS, tv_usec: 0 };
            let rc = ldap_connect(ld.0, &mut tv);
            if rc != 0 {
                return Err(err("Verbindung zum Domänencontroller", rc));
            }
            let rc = ldap_bind_sW(ld.0, std::ptr::null(), std::ptr::null(), AUTH_NEGOTIATE);
            if rc != 0 {
                return Err(err("Anmeldung", rc));
            }

            // Basis der Suche: Standard-Namenskontext der Domäne (RootDSE)
            let dnc = w("defaultNamingContext");
            let attrs_root = [dnc.as_ptr(), std::ptr::null()];
            let mut res: *mut LDAPMessage = std::ptr::null_mut();
            let rc = ldap_search_sW(ld.0, w("").as_ptr(), LDAP_SCOPE_BASE, w("(objectClass=*)").as_ptr(), attrs_root.as_ptr(), 0, &mut res);
            if rc != 0 {
                if !res.is_null() {
                    ldap_msgfree(res);
                }
                return Err(err("RootDSE", rc));
            }
            let e = ldap_first_entry(ld.0, res);
            let base = if e.is_null() { String::new() } else { strings(ld.0, e, &dnc) };
            ldap_msgfree(res);
            if base.is_empty() {
                return Err("AD-Abfrage fehlgeschlagen (kein Namenskontext)".into());
            }

            let names = ["displayName", "mail", "msExchRecipientTypeDetails", "msExchMailboxGuid", "msExchArchiveGUID", "msExchMasterAccountSid", "objectSid"];
            let wnames: Vec<Vec<u16>> = names.iter().map(|n| w(n)).collect();
            let mut attrs: Vec<*const u16> = wnames.iter().map(|n| n.as_ptr()).collect();
            attrs.push(std::ptr::null());
            let filter = w("(|(msExchMailboxGuid=*)(msExchArchiveGUID=*))");
            let wbase = w(&base);
            let search = ldap_search_init_pageW(ld.0, wbase.as_ptr(), LDAP_SCOPE_SUBTREE, filter.as_ptr(), attrs.as_ptr(), 0, std::ptr::null_mut(), std::ptr::null_mut(), TIMEOUT_SECS as u32, 0, std::ptr::null_mut());
            if search == 0 {
                return Err(err("Suche", LdapGetLastError()));
            }

            let mut dir = Directory::default();
            // Gleiche SIDs nur einmal auflösen
            let mut cache: HashMap<Vec<u8>, Option<String>> = HashMap::new();
            let mut lookup = |sid: &[u8]| cache.entry(sid.to_vec()).or_insert_with(|| sid_name(sid)).clone();
            let mut fehler = None;
            loop {
                let mut res: *mut LDAPMessage = std::ptr::null_mut();
                let mut total = 0u32;
                let mut tv = LDAP_TIMEVAL { tv_sec: TIMEOUT_SECS, tv_usec: 0 };
                let rc = ldap_get_next_page_s(ld.0, search, &mut tv, 500, &mut total, &mut res);
                if !res.is_null() {
                    let mut e = ldap_first_entry(ld.0, res);
                    while !e.is_null() && dir.by_guid.len() < MAX_MAILBOXES {
                        let r = Roh {
                            name: strings(ld.0, e, &wnames[0]),
                            mail: strings(ld.0, e, &wnames[1]),
                            typ: strings(ld.0, e, &wnames[2]),
                            mailbox_guid: bytes(ld.0, e, &wnames[3]),
                            archive_guid: bytes(ld.0, e, &wnames[4]),
                            master_sid: bytes(ld.0, e, &wnames[5]),
                            object_sid: bytes(ld.0, e, &wnames[6]),
                        };
                        aufnehmen(&mut dir, r, &mut lookup);
                        e = ldap_next_entry(ld.0, e);
                    }
                    ldap_msgfree(res);
                }
                if rc == LDAP_NO_RESULTS_RETURNED as u32 || dir.by_guid.len() >= MAX_MAILBOXES {
                    break;
                }
                if rc != 0 {
                    fehler = Some(err("Seitenabruf", rc));
                    break;
                }
            }
            ldap_search_abandon_page(ld.0, search);
            match fehler {
                // Teilergebnis ist besser als nichts – Fehler nur melden, wenn gar nichts kam
                Some(e) if dir.by_guid.is_empty() => Err(e),
                _ => Ok(dir),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guid_byte_order() {
        // [guid]::new("266a27a8-3e6a-4625-a728-01568845a80d").ToByteArray()
        let b = [0xa8, 0x27, 0x6a, 0x26, 0x6a, 0x3e, 0x25, 0x46, 0xa7, 0x28, 0x01, 0x56, 0x88, 0x45, 0xa8, 0x0d];
        assert_eq!(guid_from_bytes(&b).unwrap(), "266a27a8-3e6a-4625-a728-01568845a80d");
        assert_eq!(guid_from_bytes(&b[..15]), None);
        assert_eq!(guid_from_bytes(&[]), None);
    }

    #[test]
    fn owner_rules() {
        let sid_user = vec![1, 2, 0, 0, 0, 0, 0, 5, 21, 0, 0, 0, 1, 0, 0, 0];
        let sid_master = vec![1, 2, 0, 0, 0, 0, 0, 5, 21, 0, 0, 0, 2, 0, 0, 0];
        let self_sid = vec![1, 1, 0, 0, 0, 0, 0, 5, 10, 0, 0, 0];
        let mut lookup = |s: &[u8]| -> Option<String> {
            Some(if s == [1, 2, 0, 0, 0, 0, 0, 5, 21, 0, 0, 0, 1, 0, 0, 0] { "FIRMA\\meier".into() } else { "ALTDOM\\beratung".into() })
        };
        let g = |n: u8| -> Vec<u8> { vec![n; 16] };
        let mut d = Directory::default();
        // Benutzerpostfach: Besitzer = Konto selbst, mit Archiv
        aufnehmen(&mut d, Roh { name: "Meier".into(), typ: "1".into(), mailbox_guid: g(1), archive_guid: g(2), object_sid: sid_user.clone(), ..Default::default() }, &mut lookup);
        // Verknüpft: Besitzer = Masterkonto
        aufnehmen(&mut d, Roh { name: "Beratung".into(), typ: "2".into(), mailbox_guid: g(3), master_sid: sid_master, object_sid: sid_user.clone(), ..Default::default() }, &mut lookup);
        // Freigegeben: Masterkonto SELBST, kein Besitzer
        aufnehmen(&mut d, Roh { name: "Info\u{202E}".into(), typ: "4".into(), mailbox_guid: g(4), master_sid: self_sid, object_sid: sid_user, ..Default::default() }, &mut lookup);
        // Ohne Namen: Adresse wird angezeigt; ungültige GUID wird ignoriert
        aufnehmen(&mut d, Roh { mail: "x@firma.de".into(), typ: "zz".into(), mailbox_guid: vec![1, 2, 3], archive_guid: g(5), ..Default::default() }, &mut lookup);

        let k = |n: u8| guid_from_bytes(&g(n)).unwrap();
        let m = d.get(&k(1)).unwrap();
        assert!(m.owned_by("firma\\MEIER") && !m.owned_by("FIRMA\\mei") && m.typ_text() == "Benutzer");
        let a = d.get(&k(2)).unwrap();
        assert!(a.archive && a.owned_by("FIRMA\\meier") && a.label() == "Archiv Meier");
        assert_eq!(d.get(&k(3)).unwrap().owner, "ALTDOM\\beratung");
        let s = d.get(&k(4)).unwrap();
        assert_eq!((s.name.as_str(), s.owner.as_str(), s.typ_text()), ("Info", "", "Freigegeben"));
        assert!(!s.owned_by(""));
        let x = d.get(&k(5)).unwrap();
        assert_eq!((x.name.as_str(), x.typ), ("x@firma.de", 0));
        assert_eq!(d.by_guid.len(), 5);
        // Suche über die Adresse (EWS), Archiv nicht über die Adresse
        assert_eq!(d.get("smtp:x@firma.de").map(|i| i.archive), None);
        aufnehmen(&mut d, Roh { name: "Info".into(), mail: "Info@Firma.de".into(), typ: "4".into(), mailbox_guid: g(6), ..Default::default() }, &mut lookup);
        assert_eq!(d.get("smtp:info@firma.de").unwrap().typ_text(), "Freigegeben");
        assert_eq!(d.domains(), ["firma.de".to_string()].into_iter().collect());
    }
}
