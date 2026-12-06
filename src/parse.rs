//! Parser für Exchange-Logdateien im CSV-Format mit "#Fields:"-Kopfzeile
//! (RpcClientAccess, MapiHttp). Alle Feldinhalte gelten als nicht vertrauenswürdig:
//! Teile davon (z. B. client-software) setzt der Client selbst.

use std::net::{IpAddr, SocketAddr};

/// Maximale Länge eines angezeigten Feldes (Zeichen).
pub const MAX_FIELD_CHARS: usize = 256;
/// Maximale Anzahl Felder pro Zeile (Schutz vor Speicherverbrauch).
pub const MAX_FIELDS: usize = 128;

/// Art des Zugriffs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Outlook,
    Owa,
    Mobile,
    /// Exchange Web Services (ohne die Nebenzugriffe von Office selbst)
    Ews,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::Outlook => "Outlook",
            Kind::Owa => "OWA",
            Kind::Mobile => crate::sprache::t("Handy", "Mobile"),
            Kind::Ews => "EWS",
        }
    }

    /// RCA-Logs: "MapiHttp"/"RpcHttp" -> Outlook; HttpProxy-Logs: "Owa", "Eas", "Ews".
    fn from_protocol(p: &str) -> Kind {
        let p = p.to_ascii_lowercase();
        if p.starts_with("owa") {
            Kind::Owa
        } else if p == "eas" || p == "activesync" {
            Kind::Mobile
        } else if p == "ews" {
            Kind::Ews
        } else {
            Kind::Outlook
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Columns {
    time: Option<usize>,
    user: Option<usize>,
    ip: Option<usize>,
    software: Option<usize>,
    version: Option<usize>,
    mode: Option<usize>,
    protocol: Option<usize>,
    /// HttpProxy: "IsAuthenticated" (True/False)
    authed: Option<usize>,
    /// HttpProxy: "UrlQuery" (ActiveSync: DeviceType, DeviceId …)
    query: Option<usize>,
    /// HttpProxy: "HttpStatus"
    status: Option<usize>,
    /// MapiHttp\Mailbox: "MailboxId" (GUID@Domäne des geöffneten Postfachs)
    mailbox: Option<usize>,
    /// HttpProxy: "AnchorMailbox" (z. B. "Smtp~name@firma.de" = Zielpostfach bei EWS)
    anchor: Option<usize>,
    // Nachrichtenverfolgung (MSGTRK*.LOG)
    event_id: Option<usize>,
    source: Option<usize>,
    direction: Option<usize>,
    orig_ip: Option<usize>,
    sender: Option<usize>,
    connector: Option<usize>,
    rcount: Option<usize>,
    subject: Option<usize>,
    /// true bei RPC-Client-Access-Logs (Spalte "client-name")
    rca: bool,
}

/// Fehlgeschlagene Anmeldung (HTTP 401 mit bekanntem Benutzernamen).
#[derive(Debug, Clone, PartialEq)]
pub struct Failure {
    pub ts: i64,
    pub kind: Kind,
    pub user: String,
    pub ip: String,
    /// Über die Outlook-App (iOS/Android): die IP gehört dann einem Microsoft-Server,
    /// über den viele Benutzer laufen – nicht dem Benutzer oder einem Angreifer
    pub via_app: bool,
}

/// Outlook für iOS/Android greift über Microsofts Cloud zu (User-Agent "Outlook-iOS-Android/…").
pub fn is_outlook_app(user_agent: &str) -> bool {
    user_agent.to_ascii_lowercase().contains("outlook-ios-android")
}

/// Ergebnis einer Logzeile.
#[derive(Debug, Clone, PartialEq)]
pub enum Record {
    Access(Event),
    Failed(Failure),
    /// Nachrichtenverfolgung: per SMTP eingelieferte Mail (Reiter „SMTP-Einlieferung“)
    Smtp(SmtpEvent),
}

/// Eine per SMTP eingelieferte Mail aus der Nachrichtenverfolgung (MSGTRK*.LOG).
#[derive(Debug, Clone, PartialEq)]
pub struct SmtpEvent {
    pub ts: i64,
    /// IP des einliefernden Geräts (original-client-ip, sonst client-ip)
    pub ip: String,
    pub sender: String,
    /// Empfangsconnector ohne Servernamen, z. B. "Client Proxy EXCHANGE19"
    pub connector: String,
    pub recipients: u32,
    pub subject: String,
    /// true = mit Anmeldung bzw. als interner Absender ("Originating"),
    /// false = ohne Anmeldung ("Incoming", z. B. anonymer Relay)
    pub authed: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub kind: Kind,
    /// Unix-Zeit (Sekunden, UTC)
    pub ts: i64,
    pub user: String,
    pub ip: String,
    pub software: String,
    pub version: String,
    pub mode: String,
    pub protocol: String,
    /// Stammt aus dem RPC-Client-Access-Log (dort ist die IP bei MAPI über HTTP die des
    /// Exchange-Frontends, nicht die des Clients)
    pub from_rca: bool,
    /// Geöffnetes Postfach (GUID, klein), nur Outlook aus MapiHttp\Mailbox; sonst leer
    pub mailbox: String,
}

fn find(names: &[String], candidates: &[&str]) -> Option<usize> {
    candidates
        .iter()
        .find_map(|c| names.iter().position(|n| n.eq_ignore_ascii_case(c)))
}

impl Columns {
    /// `line` ist die komplette Zeile, z. B. "#Fields: date-time,session-id,..."
    pub fn from_fields_line(line: &str) -> Option<Columns> {
        let rest = line.strip_prefix("#Fields:")?;
        let names: Vec<String> = split_csv(rest).into_iter().map(|s| s.trim().to_string()).collect();
        let cols = Columns {
            time: find(&names, &["date-time", "DateTime"]),
            // MapiHttp\Mailbox: "AuthenticatedUser" enthält dort "Anonymous", der Benutzer steht in
            // "AuthenticatedUserEmail" (z. B. "FIRMA\meier") – deshalb zuerst danach suchen
            user: find(&names, &["client-name", "AuthenticatedUserEmail", "AuthenticatedUser", "ActAsUser"]),
            ip: find(&names, &["client-ip", "ClientIp", "ClientIpAddress"]),
            software: find(&names, &["client-software", "ClientSoftware", "UserAgent", "ClientInfo"]),
            version: find(&names, &["client-software-version", "ClientSoftwareVersion", "ClientVersion"]),
            mode: find(&names, &["client-mode", "ClientMode"]),
            protocol: find(&names, &["protocol", "Protocol"]),
            authed: find(&names, &["IsAuthenticated"]),
            query: find(&names, &["UrlQuery"]),
            status: find(&names, &["HttpStatus"]),
            mailbox: find(&names, &["MailboxId"]),
            anchor: find(&names, &["AnchorMailbox"]),
            event_id: find(&names, &["event-id"]),
            source: find(&names, &["source"]),
            direction: find(&names, &["directionality"]),
            orig_ip: find(&names, &["original-client-ip"]),
            sender: find(&names, &["sender-address"]),
            connector: find(&names, &["connector-id"]),
            rcount: find(&names, &["recipient-count"]),
            subject: find(&names, &["message-subject"]),
            rca: names.iter().any(|n| n.eq_ignore_ascii_case("client-name")),
        };
        // Ohne Benutzer und IP ist die Datei für uns wertlos – außer der Nachrichtenverfolgung
        let tracking = cols.event_id.is_some() && cols.direction.is_some() && cols.sender.is_some();
        if cols.ip.is_some() && (cols.user.is_some() || tracking) {
            Some(cols)
        } else {
            None
        }
    }
}

/// CSV-Zerlegung mit Anführungszeichen ("" = escaptes Anführungszeichen).
/// Bricht nach MAX_FIELDS Feldern ab.
/// "1ebf05d5-67ba-496c-9f59-9b5cb863d453@firma.de" -> GUID klein geschrieben.
/// Alles, was keine gültige GUID ist, wird verworfen (Logs sind nicht vertrauenswürdig).
pub fn mailbox_guid(s: &str) -> Option<String> {
    let g = s.split('@').next()?.trim().trim_start_matches('{').trim_end_matches('}');
    let ok = g.len() == 36
        && g.char_indices().all(|(i, c)| if matches!(i, 8 | 13 | 18 | 23) { c == '-' } else { c.is_ascii_hexdigit() });
    ok.then(|| g.to_ascii_lowercase())
}

/// Nachrichtenverfolgung: nur Mails, die per SMTP eingeliefert wurden (RECEIVE/SMTP), und zwar
/// "Originating" (angemeldet bzw. interner Absender) oder "Incoming" (ohne Anmeldung – ob das ein
/// Gerät im eigenen Netz ist, entscheidet die Anzeige anhand IP und eigener Domäne).
fn parse_tracking(cols: &Columns, get: &dyn Fn(Option<usize>) -> String) -> Option<Record> {
    if !get(cols.event_id).eq_ignore_ascii_case("RECEIVE") || !get(cols.source).eq_ignore_ascii_case("SMTP") {
        return None;
    }
    let authed = match get(cols.direction).to_ascii_lowercase().as_str() {
        "originating" => true,
        "incoming" => false,
        _ => return None,
    };
    let ts = parse_time(&get(cols.time))?;
    let ip = normalize_ip(&get(cols.orig_ip)).or_else(|| normalize_ip(&get(cols.ip)))?;
    let sender = get(cols.sender).to_lowercase();
    // "EXCHANGE19\Client Proxy EXCHANGE19" -> "Client Proxy EXCHANGE19"
    let connector = get(cols.connector);
    let connector = connector.rsplit_once('\\').map(|(_, c)| c.to_string()).unwrap_or(connector);
    // Über "Default <Server>" gibt der Postfachdienst jede Outlook-/OWA-Mail an den Transport weiter
    // (mit der IP des PCs als Ursprung) – das ist keine Geräte-Einlieferung. Mit Konto zählen daher nur
    // "Client Proxy" (Port 587) und eigene Connectors; ohne Anmeldung (anonymer Relay) jeder Connector.
    if authed && connector.get(..8).is_some_and(|p| p.eq_ignore_ascii_case("Default ")) {
        return None;
    }
    Some(Record::Smtp(SmtpEvent {
        ts,
        ip,
        sender,
        connector,
        recipients: get(cols.rcount).parse().unwrap_or(0),
        subject: get(cols.subject),
        authed,
    }))
}

/// "Smtp~Name@Firma.de" -> "name@firma.de". Nur einfache, gültige Adressen (max. 254 Zeichen).
pub fn anchor_smtp(s: &str) -> Option<String> {
    let s = s.trim();
    let a = s.get(..5).filter(|p| p.eq_ignore_ascii_case("smtp~")).map(|_| &s[5..])?;
    let (lokal, domain) = a.split_once('@')?;
    let erlaubt = |c: char| c.is_ascii_alphanumeric() || ".!#$%&'*+/=?^_`{|}~-".contains(c);
    let ok = a.len() <= 254
        && !lokal.is_empty()
        && domain.contains('.')
        && !domain.starts_with('.')
        && lokal.chars().all(erlaubt)
        && domain.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    ok.then(|| a.to_ascii_lowercase())
}

/// Skript-Werkzeuge und Bibliotheken statt eines Mailprogramms (für den EWS-Hinweis).
pub fn script_client(ua: &str) -> Option<&'static str> {
    let u = ua.to_ascii_lowercase();
    [
        ("curl/", "curl"),
        ("wget/", "wget"),
        ("python", "Python"),
        ("powershell", "PowerShell"),
        ("go-http-client", "Go"),
        ("java/", "Java"),
        ("okhttp", "OkHttp"),
        ("libwww-perl", "Perl"),
        ("postmanruntime", "Postman"),
        ("insomnia", "Insomnia"),
        ("ruler", "Ruler"),
        ("mailsniper", "MailSniper"),
        ("exchangelib", "Python"),
    ]
    .iter()
    .find(|(k, _)| u.contains(k))
    .map(|(_, n)| *n)
}

pub fn split_csv(line: &str) -> Vec<std::borrow::Cow<'_, str>> {
    use std::borrow::Cow;
    let mut out = Vec::with_capacity(72);
    let mut rest = line;
    loop {
        match rest.find([',', '"']) {
            // schneller Weg (fast alle Felder): ohne Anführungszeichen -> Teilstück der Zeile, keine Kopie
            Some(p) if rest.as_bytes()[p] == b',' => {
                out.push(Cow::Borrowed(&rest[..p]));
                rest = &rest[p + 1..];
                if out.len() >= MAX_FIELDS {
                    return out;
                }
            }
            None => {
                out.push(Cow::Borrowed(rest));
                return out;
            }
            // Feld mit Anführungszeichen: Zeichen für Zeichen wie bisher
            Some(_) => {
                let mut cur = String::new();
                let mut in_q = false;
                let mut weiter = None;
                let mut chars = rest.char_indices().peekable();
                while let Some((i, c)) = chars.next() {
                    match c {
                        '"' if in_q && chars.peek().is_some_and(|(_, n)| *n == '"') => {
                            chars.next();
                            cur.push('"');
                        }
                        '"' => in_q = !in_q,
                        ',' if !in_q => {
                            weiter = Some(i + 1);
                            break;
                        }
                        _ => cur.push(c),
                    }
                }
                out.push(Cow::Owned(cur));
                match weiter {
                    Some(i) if out.len() < MAX_FIELDS => rest = &rest[i..],
                    _ => return out,
                }
            }
        }
    }
}

/// Entfernt Steuerzeichen sowie unsichtbare/richtungsändernde Unicode-Zeichen
/// (Bidi-Overrides, Zero-Width), damit Logeinträge keine Anzeige fälschen können,
/// und kürzt auf MAX_FIELD_CHARS.
pub fn sanitize(s: &str) -> String {
    // schneller Weg: nichts zu entfernen und kurz genug (der Normalfall)
    if s.len() <= MAX_FIELD_CHARS && !s.chars().any(is_dangerous_char) {
        return s.trim().to_string();
    }
    s.chars()
        .filter(|&c| !is_dangerous_char(c))
        .take(MAX_FIELD_CHARS)
        .collect::<String>()
        .trim()
        .to_string()
}

fn is_dangerous_char(c: char) -> bool {
    c.is_control()
        || matches!(c,
            '\u{200B}'..='\u{200F}'   // Zero-Width, LRM, RLM
            | '\u{202A}'..='\u{202E}' // Bidi Embedding/Override
            | '\u{2060}'..='\u{2064}' // Word Joiner, unsichtbare Operatoren
            | '\u{2066}'..='\u{2069}' // Bidi Isolates
            | '\u{FEFF}'              // BOM / ZWNBSP
            | '\u{FFF9}'..='\u{FFFB}')
}

/// Kurzname für Anzeige und Suche:
/// "/o=Org/ou=.../cn=Recipients/cn=0123abcd...-mustermann" -> "mustermann",
/// "FIRMA\\mustermann" -> "mustermann", "mustermann@firma.de" -> "mustermann".
pub fn short_user(full: &str) -> String {
    let lower = full.to_ascii_lowercase();
    let Some(pos) = lower.rfind("/cn=") else {
        if let Some((_, u)) = full.rsplit_once('\\') {
            return u.to_string();
        }
        if let Some((u, _)) = full.split_once('@') {
            return u.to_string();
        }
        return full.to_string();
    };
    let cn = &full[pos + 4..];
    // Exchange 2013+ hängt eine 32-stellige Hex-GUID mit '-' vor den Alias.
    let b = cn.as_bytes();
    if b.len() > 33 && b[32] == b'-' && b[..32].iter().all(u8::is_ascii_hexdigit) {
        cn[33..].to_string()
    } else {
        cn.to_string()
    }
}

/// Exchange-interne Konten (Überwachung, Systempostfächer).
pub fn is_system_user(full: &str) -> bool {
    let short = short_user(full).to_ascii_lowercase();
    let full = full.to_ascii_lowercase();
    short.starts_with("healthmailbox")
        || short.starts_with("systemmailbox")
        || short.starts_with("sm_")
        || short.starts_with("extest_")
        || full.contains("nt authority")
        || full.contains("s-1-5-18")
}

/// Wert eines Parameters aus einer URL-Abfrage ("?Cmd=Ping&DeviceType=iPhone").
fn query_param(q: &str, key: &str) -> Option<String> {
    q.trim_start_matches('?')
        .split('&')
        .filter_map(|part| part.split_once('='))
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| sanitize(&percent_decode(v)))
        .filter(|v| !v.is_empty())
}

/// Outlook-Modus einheitlich anzeigen. MapiHttp-Logs schreiben ihn als Zahl
/// (1 = Online/"Classic", 2 = Cached), RPC-Client-Access-Logs als Text.
fn mode_text(m: &str) -> String {
    match m.to_ascii_lowercase().as_str() {
        "2" | "cached" => "Cached".into(),
        "1" | "classic" | "online" => "Online".into(),
        "" | "0" | "unknown" => String::new(),
        _ => m.to_string(),
    }
}

/// Outlook-Version aus dem User-Agent ("… Microsoft Outlook 16.0.17928; …" -> "16.0.17928").
fn outlook_version(ua: &str) -> Option<String> {
    let pos = ua.find("Microsoft Outlook ")? + "Microsoft Outlook ".len();
    let v: String = ua[pos..].chars().take_while(|c| c.is_ascii_digit() || *c == '.').take(32).collect();
    (!v.is_empty()).then_some(v)
}

/// URL-Dekodierung (%40 -> @). Ungültige Sequenzen bleiben unverändert.
fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let hex = |c: u8| (c as char).to_digit(16);
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(if b[i] == b'+' { b' ' } else { b[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Entfernt Port und Klammern. Liefert None, wenn es keine gültige IP ist.
pub fn normalize_ip(s: &str) -> Option<String> {
    let s = s.trim();
    if let Ok(ip) = s.parse::<IpAddr>() {
        return Some(ip.to_canonical().to_string());
    }
    if let Ok(sa) = s.parse::<SocketAddr>() {
        return Some(sa.ip().to_canonical().to_string());
    }
    let inner = s.trim_start_matches('[').trim_end_matches(']');
    inner.parse::<IpAddr>().ok().map(|ip| ip.to_canonical().to_string())
}

pub fn parse_time(s: &str) -> Option<i64> {
    time::OffsetDateTime::parse(s.trim(), &time::format_description::well_known::Rfc3339)
        .ok()
        .map(|d| d.unix_timestamp())
}

/// Wertet eine Datenzeile aus. Zeilen ohne Benutzer, gültige IP oder Zeit werden verworfen.
/// Nur erfolgreiche Zugriffe (für Tests und einfache Aufrufer).
#[cfg(test)]
pub fn parse_line(cols: &Columns, line: &str) -> Option<Event> {
    match parse_record(cols, line)? {
        Record::Access(e) => Some(e),
        Record::Failed(_) | Record::Smtp(_) => None,
    }
}

/// Wertet eine Logzeile aus: erfolgreicher Zugriff, fehlgeschlagene Anmeldung oder nichts.
pub fn parse_record(cols: &Columns, line: &str) -> Option<Record> {
    if line.starts_with('#') || line.is_empty() {
        return None;
    }
    let f = split_csv(line);
    let get = |i: Option<usize>| -> String { i.and_then(|i| f.get(i)).map(|s| sanitize(s)).unwrap_or_default() };
    if cols.event_id.is_some() {
        return parse_tracking(cols, &get);
    }
    let query = cols.query.and_then(|i| f.get(i)).map(|q| q.as_ref()).unwrap_or("");
    let protocol = get(cols.protocol);
    let kind = Kind::from_protocol(&protocol);
    let mut user = get(cols.user);
    // Nicht angemeldete Anfragen (HttpProxy): nur als Fehlanmeldung zählen, wenn der Server
    // mit 401 abgelehnt hat und ein Benutzername bekannt ist. Anonyme Vorab-Anfragen
    // (Anmeldeseite, NTLM-Aushandlung) haben keinen Benutzernamen und werden ignoriert.
    if cols.authed.is_some() && !get(cols.authed).eq_ignore_ascii_case("true") {
        if get(cols.status) != "401" {
            return None;
        }
        if user.is_empty() && kind == Kind::Mobile {
            user = query_param(query, "User").unwrap_or_default();
        }
        if user.is_empty() {
            return None;
        }
        let ip = normalize_ip(&get(cols.ip))?;
        let ts = parse_time(&get(cols.time))?;
        let via_app = is_outlook_app(&get(cols.software));
        return Some(Record::Failed(Failure { ts, kind, user, ip, via_app }));
    }
    if user.is_empty() {
        return None;
    }
    let ip = normalize_ip(&get(cols.ip))?;
    let ts = parse_time(&get(cols.time))?;
    let mut software = get(cols.software);
    // EWS: Nebenzugriffe von Office (Abwesenheit, Frei/Gebucht, E-Mail-Infos), die
    // Exchange-Überwachung und Server-zu-Server-Abfragen (Exchange Online/Hybrid, andere
    // Gesamtstrukturen: "ASProxy/CrossForest …; MailTips") sind keine eigenen Verbindungen –
    // Fehlanmeldungen zählen oben trotzdem
    if kind == Kind::Ews && ["Microsoft Office/", "AMProbe/", "ASProxy/"].iter().any(|p| software.starts_with(p)) {
        return None;
    }
    let mut version = get(cols.version);
    // HttpProxy\Mapi: User-Agent "Microsoft Office/16.0 (…; Microsoft Outlook 16.0.17928; Pro)"
    if kind == Kind::Outlook && !cols.rca {
        if let Some(v) = outlook_version(&software) {
            software = "Outlook".into();
            version = v;
        }
    }
    if kind == Kind::Outlook && software.eq_ignore_ascii_case("OUTLOOK.EXE") {
        software = "Outlook".into();
    }
    if kind == Kind::Mobile {
        // Abfrage ungekürzt auswerten, Ergebnis wird bereinigt
        if let Some(dt) = query_param(query, "DeviceType") {
            software = sanitize(&format!("{dt} – {software}"));
        }
    }
    Some(Record::Access(Event {
        kind,
        ts,
        user,
        ip,
        software,
        version,
        mode: mode_text(&get(cols.mode)),
        protocol,
        from_rca: cols.rca,
        mailbox: match kind {
            Kind::Outlook => cols.mailbox.and_then(|i| f.get(i)).and_then(|s| mailbox_guid(s)).unwrap_or_default(),
            // EWS: Zielpostfach als "smtp:adresse" (Sid~… = eigenes Konto, wird nicht gebraucht)
            Kind::Ews => cols.anchor.and_then(|i| f.get(i)).and_then(|s| anchor_smtp(s)).map(|a| format!("smtp:{a}")).unwrap_or_default(),
            _ => String::new(),
        },
    }))
}

#[cfg(test)]
mod tests {
    /// Bisherige Fassung als Referenz
    fn split_csv_alt(line: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut cur = String::new();
        let mut in_q = false;
        let mut chars = line.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '"' if in_q && chars.peek() == Some(&'"') => {
                    chars.next();
                    cur.push('"');
                }
                '"' => in_q = !in_q,
                ',' if !in_q => {
                    out.push(std::mem::take(&mut cur));
                    if out.len() >= MAX_FIELDS {
                        return out;
                    }
                }
                _ => cur.push(c),
            }
        }
        out.push(cur);
        out
    }

    #[test]
    fn split_csv_wie_bisher() {
        let teile = ["", "a", "abc", "\"", "\"\"", ",", "\"x,y\"", "ü", "\u{202E}", " ", "\"\"\"q\"\""];
        let mut z = 99u32;
        for _ in 0..20_000 {
            let mut l = String::new();
            for _ in 0..(z % 9) {
                z ^= z << 13;
                z ^= z >> 17;
                z ^= z << 5;
                l.push_str(teile[(z % teile.len() as u32) as usize]);
            }
            let neu: Vec<String> = super::split_csv(&l).into_iter().map(|c| c.into_owned()).collect();
            assert_eq!(neu, split_csv_alt(&l), "{l:?}");
        }
        let lang = ",".repeat(500);
        assert_eq!(super::split_csv(&lang).len(), split_csv_alt(&lang).len());
        let lang = "\"a\",".repeat(500);
        assert_eq!(super::split_csv(&lang).len(), split_csv_alt(&lang).len());
    }

    use super::*;

    const HDR: &str = "#Fields: date-time,session-id,seq-number,client-name,organization-info,client-software,client-software-version,client-mode,client-ip,client-connection-info,server-ip,protocol,application-id,request-ids,session-cookie,operation,rpc-status,processing-time,operation-specific,failures,authentication-type,resource-throttling,activity-context-data";

    #[test]
    fn rca_line() {
        let c = Columns::from_fields_line(HDR).unwrap();
        let l = "2026-11-29T16:40:01.123Z,3,0,/o=Firma/ou=Exchange Administrative Group (FYDIBOHF23SPDLT)/cn=Recipients/cn=0123456789abcdef0123456789abcdef-cstrunk,,OUTLOOK.EXE,16.0.17928.20114,Cached,192.168.10.25,,10.0.0.5,MapiHttp,,,,Connect,0,00:00:00.015,\"a,b\",,,";
        let e = parse_line(&c, l).unwrap();
        assert_eq!(e.ip, "192.168.10.25");
        assert_eq!(e.software, "Outlook");
        assert_eq!(e.mode, "Cached");
        assert_eq!(e.protocol, "MapiHttp");
        assert_eq!(short_user(&e.user), "cstrunk");
        assert_eq!(e.ts, 1795970401);
    }

    const PROXY_HDR: &str = "#Fields: DateTime,RequestId,MajorVersion,MinorVersion,BuildVersion,RevisionVersion,ClientRequestId,Protocol,UrlHost,UrlStem,ProtocolAction,AuthenticationType,IsAuthenticated,AuthenticatedUser,Organization,AnchorMailbox,UserAgent,ClientIpAddress,ServerHostName,HttpStatus,BackEndStatus,ErrorCode,Method,ProxyAction,TargetServer,TargetServerVersion,RoutingType,RoutingHint,BackEndCookie,ServerLocatorHost,ServerLocatorLatency,RequestBytes,ResponseBytes,TargetOutstandingRequests,AuthModulePerfContext,HttpPipelineLatency,CalculateTargetBackEndLatency,GlsLatencyBreakup,TotalGlsLatency,AccountForestLatencyBreakup,TotalAccountForestLatency,ResourceForestLatencyBreakup,TotalResourceForestLatency,ADLatency,SharedCacheLatency,ActivityContextLifeTime,ModuleToHandlerSwitchingLatency,ClientReqStreamLatency,BackendReqInitLatency,BackendReqStreamLatency,BackendProcessingLatency,BackendRespInitLatency,BackendRespStreamLatency,ClientRespStreamLatency,KerberosAuthHeaderLatency,HandlerCompletionLatency,RequestHandlerLatency,HandlerToModuleSwitchingLatency,ProxyTime,CoreLatency,RoutingLatency,HttpProxyOverhead,TotalRequestTime,RouteRefresherLatency,UrlQuery,BackEndGenericInfo,GenericInfo,GenericErrors,EdgeTraceId,DatabaseGuid,UserADObjectGuid,PartitionEndpointLookupLatency,RoutingStatus";

    fn proxy_line(proto: &str, authed: &str, user: &str, ua: &str, ip: &str, query: &str) -> String {
        proxy_line_status(proto, authed, user, ua, ip, query, "200")
    }

    fn proxy_line_status(proto: &str, authed: &str, user: &str, ua: &str, ip: &str, query: &str, status: &str) -> String {
        let mut f = vec![String::new(); 74];
        f[19] = status.into();
        f[0] = "2026-11-29T16:40:01.123Z".into();
        f[7] = proto.into();
        f[12] = authed.into();
        f[13] = user.into();
        f[16] = ua.into();
        f[17] = ip.into();
        f[64] = query.into();
        f.join(",")
    }

    #[test]
    fn httpproxy_owa_and_eas() {
        let c = Columns::from_fields_line(PROXY_HDR).unwrap();
        let e = parse_line(&c, &proxy_line("Owa", "True", "FIRMA\\meier", "\"Mozilla/5.0 (Windows NT 10.0, Win64) Edg/131\"", "84.1.2.3", "")).unwrap();
        assert_eq!(e.kind, Kind::Owa);
        assert_eq!(e.software, "Mozilla/5.0 (Windows NT 10.0, Win64) Edg/131");
        let e = parse_line(&c, &proxy_line("Eas", "True", "meier@firma.de", "Apple-iPhone15C2/2201.100", "80.187.1.2", "?Cmd=Ping&User=meier&DeviceId=ABC&DeviceType=iPhone")).unwrap();
        assert_eq!(e.kind, Kind::Mobile);
        assert_eq!(e.software, "iPhone – Apple-iPhone15C2/2201.100");
        // Fehlgeschlagene Anmeldung wird ignoriert
        assert!(parse_line(&c, &proxy_line("Owa", "False", "FIRMA\\admin", "x", "1.2.3.4", "")).is_none());
        assert!(parse_line(&c, &proxy_line("Eas", "", "FIRMA\\admin", "x", "1.2.3.4", "")).is_none());
        // Bösartige DeviceType-Werte werden bereinigt und gekürzt
        let q = format!("?DeviceType=\u{202E}{}", "A".repeat(10_000));
        let e = parse_line(&c, &proxy_line("Eas", "True", "u@x", "ua", "1.2.3.4", &q)).unwrap();
        assert!(!e.software.contains('\u{202E}'));
        assert!(e.software.chars().count() <= MAX_FIELD_CHARS);
    }

    #[test]
    fn httpproxy_mapi_is_outlook() {
        let c = Columns::from_fields_line(PROXY_HDR).unwrap();
        let ua = "\"Microsoft Office/16.0 (Windows NT 10.0; Microsoft Outlook 16.0.17928; Pro)\"";
        let e = parse_line(&c, &proxy_line("Mapi", "True", "FIRMA\\meier", ua, "192.168.18.40", "")).unwrap();
        assert_eq!(e.kind, Kind::Outlook);
        assert_eq!((e.software.as_str(), e.version.as_str()), ("Outlook", "16.0.17928"));
        assert!(!e.from_rca);
        // RCA-Zeile wird als solche markiert
        let r = Columns::from_fields_line(HDR).unwrap();
        let l = "2026-11-29T16:40:01Z,3,0,/o=Firma/cn=Recipients/cn=meier,,OUTLOOK.EXE,16.0.1,Cached,::1,,10.0.0.5,MapiHttp";
        let e = parse_line(&r, l).unwrap();
        assert!(e.from_rca && e.ip == "::1");
        assert_eq!(outlook_version("Microsoft Outlook "), None);
    }

    #[test]
    fn mapihttp_mailbox_log() {
        // Kopf und Zeile wie im echten Log (Exchange SE), Namen anonymisiert
        let hdr = "#Fields: DateTime,RequestId,MapiRequestId,ClientRequestId,RequestType,HttpStatusCode,ResponseCode,StatusCode,ReturnCode,TotalRequestLatency,DeploymentRing,MajorVersion,MinorVersion,BuildVersion,RevisionVersion,AuthenticatedUserEmail,UPN,Puid,TenantGuid,MailboxId,MDBGuid,ActAsUserEmail,ClientIP,SourceCafeServer,EdgeInfo,NetworkDeviceInfo,SessionCookie,SequenceCookie,MapiClientInfo,ClientSoftware,ClientSoftwareVersion,ClientMode,AuthenticationType,AuthModuleLatency,LiveIdBasicLog,LiveIdBasicError,LiveIdNegotiateError,OAuthLatency,OAuthError,OAuthErrorCategory,OAuthExtraInfo,AuthenticatedUser,RopIds,OperationSpecific,GenericInfo,GenericErrors";
        let line = "2026-11-30T07:00:17.234Z,46a9b647-4477-4baa-a4a6-4fd70d3c8eb6,{381A4DFA}:85,{B18B0D39},Execute,200,0,0,0,160,Unknown,15,2,2562,49,FIRMA\\Gruppe,,,,1ebf05d5@firma.de,bc22bc12,gruppe@firma.de,192.168.28.50,EX02.FIRMA.LOCAL,<null>,,MAPIAAAA=,82-ypbfTw==,{4EF893B3}:178840018,OUTLOOK.EXE,16.0.10417.20236,2,Negotiate,,,,,,,,,Anonymous,>[117]<[117],,cpn=M_ABR/;I32:ADS.C[DC02]=3,";
        let c = Columns::from_fields_line(hdr).unwrap();
        let e = parse_line(&c, line).unwrap();
        assert_eq!(e.kind, Kind::Outlook);
        assert_eq!(e.user, "FIRMA\\Gruppe");
        assert_eq!(e.ip, "192.168.28.50");
        assert_eq!((e.software.as_str(), e.version.as_str(), e.mode.as_str()), ("Outlook", "16.0.10417.20236", "Cached"));
        assert!(!e.from_rca);
        assert_eq!(e.mailbox, "");
        // echte GUID wie im Log
        let line2 = line.replace("1ebf05d5@firma.de", "1EBF05D5-67ba-496c-9f59-9b5cb863d453@firma.de");
        assert_eq!(parse_line(&c, &line2).unwrap().mailbox, "1ebf05d5-67ba-496c-9f59-9b5cb863d453");
        assert_eq!(mailbox_guid("{266a27a8-3e6a-4625-a728-01568845a80d}"), Some("266a27a8-3e6a-4625-a728-01568845a80d".into()));
        assert_eq!(mailbox_guid("266a27a8-3e6a-4625-a728-01568845a80dX"), None);
        assert_eq!(mailbox_guid("266a27a8x3e6a-4625-a728-01568845a80d"), None);
        assert_eq!(mailbox_guid("ä66a27a8-3e6a-4625-a728-01568845a80"), None);
        assert_eq!(mailbox_guid(""), None);
        assert_eq!(mode_text("1"), "Online");
        assert_eq!(mode_text("Classic"), "Online");
        assert_eq!(mode_text("0"), "");
    }

    #[test]
    fn percent_decoding() {
        assert_eq!(percent_decode("a%40b"), "a@b");
        assert_eq!(percent_decode("%"), "%");
        assert_eq!(percent_decode("%4"), "%4");
        assert_eq!(percent_decode("%zz%41"), "%zzA");
        assert_eq!(percent_decode("%E2%80%AE"), "\u{202E}"); // wird danach von sanitize entfernt
        assert_eq!(sanitize(&percent_decode("x%E2%80%AEy%00")), "xy");
    }

    #[test]
    fn failed_logins() {
        let c = Columns::from_fields_line(PROXY_HDR).unwrap();
        // 401 mit Benutzer -> Fehlanmeldung
        let r = parse_record(&c, &proxy_line_status("Owa", "False", "FIRMA\\meier", "x", "45.1.2.3", "", "401")).unwrap();
        assert!(matches!(r, Record::Failed(ref f) if f.user == "FIRMA\\meier" && f.ip == "45.1.2.3" && !f.via_app));
        let r = parse_record(&c, &proxy_line_status("Eas", "False", "FIRMA\\meier", "Outlook-iOS-Android/1.0", "40.104.129.13", "", "401")).unwrap();
        assert!(matches!(r, Record::Failed(ref f) if f.via_app));
        // ActiveSync: Benutzer aus der URL
        let r = parse_record(&c, &proxy_line_status("Eas", "False", "", "x", "45.1.2.3", "?Cmd=Sync&User=meier%40firma.de", "401")).unwrap();
        assert!(matches!(r, Record::Failed(ref f) if f.kind == Kind::Mobile && f.user == "meier@firma.de"));
        // Anonyme Vorab-Anfrage (kein Benutzer) oder kein 401 -> ignorieren
        assert!(parse_record(&c, &proxy_line_status("Owa", "False", "", "x", "45.1.2.3", "", "401")).is_none());
        assert!(parse_record(&c, &proxy_line_status("Owa", "False", "FIRMA\\meier", "x", "45.1.2.3", "", "302")).is_none());
    }

    #[test]
    fn ip_variants() {
        assert_eq!(normalize_ip("10.1.2.3:5555").unwrap(), "10.1.2.3");
        assert_eq!(normalize_ip("[fe80::1]:443").unwrap(), "fe80::1");
        assert_eq!(normalize_ip("[::ffff:10.0.0.1]").unwrap(), "10.0.0.1");
        assert!(normalize_ip("evil<script>").is_none());
        assert!(normalize_ip("").is_none());
    }

    #[test]
    fn sanitize_spoofing() {
        assert_eq!(sanitize("adm\u{202E}nimda"), "admnimda");
        assert_eq!(sanitize("a\u{200B}b\x1b[31mc\r\n"), "ab[31mc");
        assert_eq!(sanitize(&"x".repeat(10_000)).chars().count(), MAX_FIELD_CHARS);
    }

    #[test]
    fn short_user_variants() {
        assert_eq!(short_user("FIRMA\\meier"), "meier");
        assert_eq!(short_user("meier@firma.de"), "meier");
        assert!(is_system_user("FIRMA\\HealthMailbox0123abc"));
        assert!(!is_system_user("FIRMA\\meier"));
        assert_eq!(short_user("/o=X/cn=Recipients/cn=meier"), "meier");
        assert_eq!(short_user("/o=X/CN=Recipients/CN=0123456789abcdef0123456789abcdef-"), "0123456789abcdef0123456789abcdef-");
        // Mehrbyte-Zeichen dürfen nicht zu Panics beim Schneiden führen
        assert_eq!(short_user("/cn=ääääääääääääääääääääääääääääääääääää"), "ääääääääääääääääääääääääääääääääääää");
    }

    #[test]
    fn header_without_user_rejected() {
        assert!(Columns::from_fields_line("#Fields: date-time,foo").is_none());
        assert!(Columns::from_fields_line("date-time,client-name,client-ip").is_none());
    }

    #[test]
    fn many_fields_capped() {
        let l = ",".repeat(100_000);
        assert_eq!(split_csv(&l).len(), MAX_FIELDS);
    }

    /// Einfacher Fuzz-Test mit deterministischem Zufall: darf niemals paniken.
    #[test]
    fn fuzz_no_panic() {
        let c = Columns::from_fields_line(HDR).unwrap();
        let alphabet: Vec<char> = ",\"#:/=-.[]0123456789abcdefTZ \u{202E}\u{200B}\u{0}\näöü🙂".chars().collect();
        let mut seed: u64 = 0x1234_5678_9abc_def0;
        for _ in 0..20_000 {
            let len = (seed % 300) as usize;
            let mut s = String::new();
            for _ in 0..len {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                s.push(alphabet[(seed % alphabet.len() as u64) as usize]);
            }
            let _ = parse_line(&c, &s);
            let _ = Columns::from_fields_line(&format!("#Fields:{s}"));
            let _ = short_user(&s);
            let _ = normalize_ip(&s);
        }
    }

    #[test]
    fn ews_lines() {
        let h = "#Fields: DateTime,Protocol,AuthenticatedUser,ClientIpAddress,UserAgent,AnchorMailbox,IsAuthenticated,HttpStatus,UrlQuery";
        let c = Columns::from_fields_line(h).unwrap();
        let z = |ua: &str, anchor: &str, auth: &str, st: &str| {
            format!("2026-12-03T12:00:00.000Z,Ews,FIRMA\\meier,192.168.1.5,{ua},{anchor},{auth},{st},")
        };
        // Office-Nebenzugriff: keine Verbindung
        assert!(parse_record(&c, &z("\"Microsoft Office/16.0 (Windows NT 10.0; Microsoft Outlook 16.0.1; Pro)\"", "Sid~S-1-5-21-1", "true", "200")).is_none());
        assert!(parse_record(&c, &z("AMProbe/Local/ClientAccess", "", "true", "200")).is_none());
        // Exchange Online / andere Gesamtstruktur fragt E-Mail-Infos ab: kein Benutzerzugriff
        assert!(parse_record(&c, &z("ASProxy/CrossForest (EmailDomain; ; 15.21.0688.009; MailTips)", "Smtp~rechnung@firma.de", "true", "200")).is_none());
        // aber Fehlanmeldung über Office-EWS zählt
        assert!(matches!(parse_record(&c, &z("Microsoft Office/16.0", "", "false", "401")), Some(Record::Failed(f)) if f.kind == Kind::Ews));
        // Skript mit fremdem Zielpostfach
        let e = parse_line(&c, &z("curl/8.13.0", "Smtp~Info@Firma.de", "true", "200")).unwrap();
        assert_eq!((e.kind, e.software.as_str(), e.mailbox.as_str()), (Kind::Ews, "curl/8.13.0", "smtp:info@firma.de"));
        assert_eq!(script_client(&e.software), Some("curl"));
        assert_eq!(script_client("Nine/4.9 (Android)"), None);
        // ohne Kennung: wird angezeigt
        assert_eq!(parse_line(&c, &z("", "Sid~S-1-5-21-1", "true", "200")).unwrap().mailbox, "");
        // ungültige Anker werden verworfen
        for a in ["Smtp~", "Smtp~a@b", "Smtp~a@.de", "Smtp~a b@firma.de", "Smtp~ä@firma.de", "Smtp~a@fir\u{202E}ma.de", "MailboxGuid~x@firma.de"] {
            assert_eq!(anchor_smtp(a), None, "{a}");
        }
        assert_eq!(anchor_smtp(&format!("Smtp~{}@firma.de", "a".repeat(250))), None);
        assert_eq!(anchor_smtp("SMTP~o'neil+test@sub.firma.de"), Some("o'neil+test@sub.firma.de".into()));
    }

    #[test]
    fn message_tracking() {
        let h = "#Fields: date-time,client-ip,client-hostname,server-ip,server-hostname,source-context,connector-id,source,event-id,internal-message-id,message-id,network-message-id,recipient-address,recipient-status,total-bytes,recipient-count,related-recipient-address,reference,message-subject,sender-address,return-path,message-info,directionality,tenant-id,original-client-ip,original-server-ip,custom-data";
        let c = Columns::from_fields_line(h).unwrap();
        let z = |conn: &str, src: &str, ev: &str, dir: &str, orig: &str, subj: &str| {
            format!("2026-12-03T13:00:00.000Z,10.10.7.5,Exchange19.firma.local,10.10.7.5,EX19,,{conn},{src},{ev},1,<a@b>,x,a@firma.de;b@firma.de,,1000,2,,,{subj},Scanin@Firma.de,scanin@firma.de,,{dir},,{orig},,")
        };
        let e = match parse_record(&c, &z("EXCHANGE19\\Client Proxy EXCHANGE19", "SMTP", "RECEIVE", "Originating", "10.10.7.113", "Scan von KM_C300")) {
            Some(Record::Smtp(e)) => e,
            r => panic!("{r:?}"),
        };
        assert_eq!((e.ip.as_str(), e.sender.as_str(), e.connector.as_str(), e.recipients, e.subject.as_str(), e.authed), ("10.10.7.113", "scanin@firma.de", "Client Proxy EXCHANGE19", 2, "Scan von KM_C300", true));
        // ohne original-client-ip: client-ip
        assert!(matches!(parse_record(&c, &z("X\\Default", "SMTP", "RECEIVE", "Incoming", "", "")), Some(Record::Smtp(e)) if e.ip == "10.10.7.5" && !e.authed));
        // Outlook-Mail (Postfachdienst -> Transport über "Default <Server>"): keine Geräte-Einlieferung
        assert!(parse_record(&c, &z("EX01\\Default EX01", "SMTP", "RECEIVE", "Originating", "192.168.10.154", "AW: Termin")).is_none());
        // ohne Anmeldung über Default (anonymer Relay): bleibt
        assert!(matches!(parse_record(&c, &z("EX01\\Default EX01", "SMTP", "RECEIVE", "Incoming", "192.168.10.90", "Fax")), Some(Record::Smtp(e)) if !e.authed));
        // eigener Connector mit Konto: bleibt
        assert!(parse_record(&c, &z("EX01\\Scanner 587", "SMTP", "RECEIVE", "Originating", "192.168.10.91", "Scan")).is_some());
        // andere Ereignisse / Quellen / Richtungen: nichts
        for (src, ev, dir) in [("STOREDRIVER", "RECEIVE", "Originating"), ("SMTP", "SEND", "Originating"), ("SMTP", "DELIVER", "Originating"), ("SMTP", "RECEIVE", "Transport")] {
            assert!(parse_record(&c, &z("X\\Default", src, ev, dir, "1.2.3.4", "")).is_none(), "{src} {ev} {dir}");
        }
        // Steuerzeichen im Betreff werden entfernt
        let Some(Record::Smtp(e)) = parse_record(&c, &z("X\\Client Proxy X", "SMTP", "RECEIVE", "Originating", "10.0.0.1", "Hallo\u{202E}Welt")) else { panic!() };
        assert_eq!(e.subject, "HalloWelt");
    }
}
