//! Liest Logverzeichnisse fortlaufend mit (wie `tail -f`), nur lesend.

use crate::parse::{parse_record, Columns, Event, Failure, Record, SmtpEvent};
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// Beim ersten Öffnen einer Datei nur die letzten Bytes lesen.
const INITIAL_TAIL: u64 = 8 * 1024 * 1024;
/// Höchstens so viele Bytes pro Datei und Durchlauf (GUI bleibt bedienbar).
const MAX_READ_PER_POLL: u64 = 16 * 1024 * 1024;
/// Höchstens so viele Bytes über alle Dateien je Durchlauf. Begrenzt den Speicher beim Start:
/// statt alle Logs auf einmal einzulesen (und alle Ereignisse gleichzeitig im Speicher zu halten),
/// kommen sie in Portionen; der Lesethread holt den Rest ohne Pause nach.
const MAX_READ_PER_ROUND: u64 = 24 * 1024 * 1024;
/// Lesepuffer je Portion (wird wiederverwendet statt je Datei neu angelegt)
const CHUNK: usize = 1024 * 1024;
/// Längere Zeilen werden verworfen (Schutz vor Speicherverbrauch).
pub const MAX_LINE: usize = 64 * 1024;
/// Größe des Bereichs, in dem der Dateikopf ("#Fields:") gesucht wird.
const HEADER_SCAN: u64 = 64 * 1024;
/// Höchstens so viele Dateien je Verzeichnis werden verfolgt (die neuesten).
const MAX_FILES_PER_DIR: usize = 48;

struct FileState {
    offset: u64,
    cols: Option<Columns>,
    partial: Vec<u8>,
    /// true: aktuelle Zeile ist zu lang und wird bis zum nächsten '\n' verworfen
    skipping: bool,
}

pub struct Tailer {
    dirs: Vec<PathBuf>,
    files: HashMap<PathBuf, FileState>,
    max_age: Duration,
    pub stats: Stats,
    buf: Vec<u8>,
}

/// Zähler für die Statuszeile (Diagnose, wenn nichts erkannt wird).
#[derive(Default, Clone, Copy)]
pub struct Stats {
    pub lines: u64,
    pub events: u64,
}

impl Tailer {
    pub fn new(dirs: Vec<PathBuf>, max_age: Duration) -> Self {
        Tailer { dirs, files: HashMap::new(), max_age, stats: Stats::default(), buf: Vec::new() }
    }

    pub fn file_count(&self) -> usize {
        self.files.len()
    }

    /// Dateien, in denen keine passende "#Fields:"-Kopfzeile gefunden wurde.
    pub fn files_without_header(&self) -> usize {
        self.files.values().filter(|f| f.cols.is_none()).count()
    }

    /// Liest neue Zeilen (höchstens MAX_READ_PER_ROUND Bytes). Fehler werden gesammelt, nicht
    /// abgebrochen. Rückgabe: true, wenn noch ungelesene Daten warten.
    pub fn poll(&mut self, out: &mut Vec<Event>, failures: &mut Vec<Failure>, smtp: &mut Vec<SmtpEvent>, errors: &mut Vec<String>) -> bool {
        let mut seen = Vec::new();
        for dir in self.dirs.clone() {
            match recent_logs(&dir, self.max_age) {
                Ok(list) => seen.extend(list),
                Err(e) => errors.push(format!("{}: {}", dir.display(), describe(&e))),
            }
        }
        let seen_set: std::collections::HashSet<&PathBuf> = seen.iter().collect();
        self.files.retain(|p, _| seen_set.contains(p));
        let mut budget = MAX_READ_PER_ROUND;
        let mut mehr = false;
        for path in seen {
            let st = self.files.entry(path.clone()).or_insert_with(|| FileState {
                offset: u64::MAX, // Marker: neu
                cols: None,
                partial: Vec::new(),
                skipping: false,
            });
            match read_new(&path, st, out, failures, smtp, &mut self.stats, &mut budget, &mut self.buf) {
                Ok(m) => mehr |= m,
                Err(e) => errors.push(format!("{}: {}", path.display(), describe(&e))),
            }
        }
        mehr
    }
}

fn describe(e: &std::io::Error) -> String {
    if e.kind() == std::io::ErrorKind::PermissionDenied {
        crate::sprache::t("Zugriff verweigert – Tool als Administrator starten", "Access denied – run the tool as administrator").into()
    } else {
        e.to_string()
    }
}

/// Neueste *.log-Dateien im Verzeichnis, die jünger als max_age sind.
/// Symbolische Links/Junctions werden ignoriert.
fn recent_logs(dir: &Path, max_age: Duration) -> std::io::Result<Vec<PathBuf>> {
    let now = SystemTime::now();
    let mut v = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let Ok(entry) = entry else { continue };
        let path = entry.path();
        let Ok(md) = std::fs::symlink_metadata(&path) else { continue };
        if !md.file_type().is_file() {
            continue;
        }
        let is_log = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("log"));
        if !is_log {
            continue;
        }
        // Nachrichtenverfolgung: nur die Transport-Dateien "MSGTRK2026…", nicht MSGTRKMD/MS/MA
        // (Zustellung/Übermittlung im Postfachdienst – dort gibt es keine SMTP-Einlieferung)
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if name.get(..6).is_some_and(|p| p.eq_ignore_ascii_case("MSGTRK")) && !name[6..].starts_with(|c: char| c.is_ascii_digit()) {
            continue;
        }
        let Ok(mtime) = md.modified() else { continue };
        if now.duration_since(mtime).unwrap_or_default() <= max_age {
            v.push((mtime, path));
        }
    }
    v.sort_by(|a, b| b.0.cmp(&a.0));
    v.truncate(MAX_FILES_PER_DIR);
    Ok(v.into_iter().map(|(_, p)| p).collect())
}

fn read_header(f: &mut File) -> std::io::Result<Option<Columns>> {
    f.seek(SeekFrom::Start(0))?;
    let mut buf = Vec::new();
    f.take(HEADER_SCAN).read_to_end(&mut buf)?;
    let text = String::from_utf8_lossy(&buf);
    // Exchange schreibt die Logs mit UTF-8-BOM
    Ok(text
        .trim_start_matches('\u{FEFF}')
        .lines()
        // MapiHttp-Logs beginnen mit einer Kopfzeile ohne '#', erst danach folgt "#Fields:"
        .take(50)
        .find_map(|l| Columns::from_fields_line(l.trim_end_matches('\r'))))
}

/// Rückgabe: true, wenn in dieser Datei noch ungelesene Daten liegen.
#[allow(clippy::too_many_arguments)]
fn read_new(
    path: &Path,
    st: &mut FileState,
    out: &mut Vec<Event>,
    failures: &mut Vec<Failure>,
    smtp: &mut Vec<SmtpEvent>,
    stats: &mut Stats,
    budget: &mut u64,
    buf: &mut Vec<u8>,
) -> std::io::Result<bool> {
    // Rust öffnet unter Windows mit FILE_SHARE_READ|WRITE|DELETE,
    // Exchange kann also ungestört weiter in die Datei schreiben.
    let mut f = File::open(path)?;
    let len = f.metadata()?.len();

    if st.offset == u64::MAX || len < st.offset {
        // neue Datei oder Datei wurde gekürzt/ersetzt
        st.cols = read_header(&mut f)?;
        st.partial.clear();
        if len > INITIAL_TAIL && st.offset == u64::MAX {
            st.offset = len - INITIAL_TAIL;
            st.skipping = true; // angeschnittene erste Zeile verwerfen
        } else {
            st.offset = 0;
            st.skipping = false;
        }
    }
    if len == st.offset {
        return Ok(false);
    }
    let want = (len - st.offset).min(MAX_READ_PER_POLL).min(*budget);
    if want == 0 {
        return Ok(true);
    }
    f.seek(SeekFrom::Start(st.offset))?;
    let mut f = f.take(want);
    loop {
        // in Portionen lesen und verarbeiten – der Puffer bleibt klein und wird wiederverwendet
        buf.clear();
        let n = (&mut f).take(CHUNK as u64).read_to_end(buf)?;
        if n == 0 {
            break;
        }
        st.offset += n as u64;
        *budget -= n as u64;
        zeilen(st, buf, out, failures, smtp, stats);
    }
    if buf.capacity() > 2 * CHUNK {
        *buf = Vec::new();
    }
    Ok(st.offset < len)
}

/// Zerlegt gelesene Bytes in Zeilen; angefangene Zeilen bleiben in `st.partial`.
fn zeilen(st: &mut FileState, buf: &[u8], out: &mut Vec<Event>, failures: &mut Vec<Failure>, smtp: &mut Vec<SmtpEvent>, stats: &mut Stats) {
    let mut start = 0;
    for (i, &b) in buf.iter().enumerate() {
        if b != b'\n' {
            continue;
        }
        let chunk = &buf[start..i];
        start = i + 1;
        if st.skipping {
            st.skipping = false;
            st.partial.clear();
            continue;
        }
        if st.partial.len() + chunk.len() > MAX_LINE {
            st.partial.clear();
            continue;
        }
        st.partial.extend_from_slice(chunk);
        stats.lines += 1;
        if handle_line(st, out, failures, smtp) {
            stats.events += 1;
        }
        st.partial.clear();
    }
    let rest = &buf[start..];
    if !st.skipping {
        if st.partial.len() + rest.len() > MAX_LINE {
            st.partial.clear();
            st.skipping = true;
        } else {
            st.partial.extend_from_slice(rest);
        }
    }
}

fn handle_line(st: &mut FileState, out: &mut Vec<Event>, failures: &mut Vec<Failure>, smtp: &mut Vec<SmtpEvent>) -> bool {
    let line = String::from_utf8_lossy(&st.partial);
    let line = line.trim_end_matches('\r').trim_start_matches('\u{FEFF}');
    if line.starts_with("#Fields:") {
        st.cols = Columns::from_fields_line(line);
        return false;
    }
    if let Some(cols) = &st.cols {
        match parse_record(cols, line) {
            Some(Record::Access(e)) => {
                out.push(e);
                return true;
            }
            Some(Record::Failed(f)) => failures.push(f),
            Some(Record::Smtp(e)) => {
                smtp.push(e);
                return true;
            }
            None => {}
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    const HDR: &str = "#Software: Microsoft Exchange Server\r\n#Log-type: RCA Logs\r\n#Fields: date-time,client-name,client-software,client-mode,client-ip,protocol\r\n";

    fn tmpdir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("exoutlook-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn follows_appends_and_partial_lines() {
        let d = tmpdir("append");
        let p = d.join("RCA_1.LOG");
        let mut f = File::create(&p).unwrap();
        write!(f, "{HDR}2026-11-29T16:00:00Z,/cn=a,OUTLOOK.EXE,Cached,10.0.0.1,MapiHttp\r\n2026-11-29T16:00:01Z,/cn=b,OUT").unwrap();
        f.flush().unwrap();
        let mut t = Tailer::new(vec![d.clone()], Duration::from_secs(3600));
        let (mut ev, mut er) = (vec![], vec![]);
        t.poll(&mut ev, &mut Vec::new(), &mut Vec::new(), &mut er);
        assert!(er.is_empty(), "{er:?}");
        assert_eq!(ev.len(), 1);
        write!(f, "LOOK.EXE,Cached,10.0.0.2,MapiHttp\r\n").unwrap();
        f.flush().unwrap();
        ev.clear();
        t.poll(&mut ev, &mut Vec::new(), &mut Vec::new(), &mut er);
        assert_eq!(ev.len(), 1);
        assert_eq!(ev[0].ip, "10.0.0.2");
        assert_eq!(ev[0].software, "Outlook");
        // überlange Zeile wird verworfen, die nächste normale wieder gelesen
        write!(f, "{}\r\n2026-11-29T16:00:02Z,/cn=c,OUTLOOK.EXE,Cached,10.0.0.3,MapiHttp\r\n", "A".repeat(MAX_LINE * 3)).unwrap();
        f.flush().unwrap();
        ev.clear();
        t.poll(&mut ev, &mut Vec::new(), &mut Vec::new(), &mut er);
        assert_eq!(ev.len(), 1);
        assert_eq!(ev[0].ip, "10.0.0.3");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn utf8_bom_header() {
        let d = tmpdir("bom");
        // Großes Log, damit nur das Ende gelesen und der Kopf separat gesucht wird
        let mut body = String::from("\u{FEFF}");
        body.push_str(HDR);
        body.push_str(&"2026-11-29T16:00:00Z,/cn=a,OUTLOOK.EXE,Cached,10.0.0.1,X\n".repeat(200_000));
        std::fs::write(d.join("a.log"), &body).unwrap();
        std::fs::write(d.join("b.log"), format!("\u{FEFF}{HDR}2026-11-29T16:00:00Z,/cn=b,OUTLOOK.EXE,Cached,10.0.0.2,X\n")).unwrap();
        let mut t = Tailer::new(vec![d.clone()], Duration::from_secs(3600));
        let (mut ev, mut er) = (vec![], vec![]);
        t.poll(&mut ev, &mut Vec::new(), &mut Vec::new(), &mut er);
        assert!(ev.iter().any(|e| e.ip == "10.0.0.2"));
        assert!(ev.iter().any(|e| e.ip == "10.0.0.1"));
        assert_eq!(t.files_without_header(), 0);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn header_line_before_fields() {
        let d = tmpdir("mapihdr");
        std::fs::write(
            d.join("MapiHttp.log"),
            "DateTime,client-name,client-ip\r\n#Software: Microsoft Exchange Server\r\n#Fields: date-time,client-name,client-software,client-mode,client-ip,protocol\r\n2026-11-29T16:00:00Z,/cn=a,OUTLOOK.EXE,Cached,10.0.0.7,X\r\n",
        )
        .unwrap();
        let mut t = Tailer::new(vec![d.clone()], Duration::from_secs(3600));
        let (mut ev, mut er) = (vec![], vec![]);
        t.poll(&mut ev, &mut Vec::new(), &mut Vec::new(), &mut er);
        assert_eq!(ev.len(), 1);
        assert_eq!(ev[0].ip, "10.0.0.7");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn truncated_file_is_reread() {
        let d = tmpdir("trunc");
        let p = d.join("a.log");
        std::fs::write(&p, format!("{HDR}2026-11-29T16:00:00Z,/cn=a,OUTLOOK.EXE,Cached,10.0.0.1,X\n2026-11-29T16:00:00Z,/cn=a,OUTLOOK.EXE,Cached,10.0.0.1,X\n")).unwrap();
        let mut t = Tailer::new(vec![d.clone()], Duration::from_secs(3600));
        let (mut ev, mut er) = (vec![], vec![]);
        t.poll(&mut ev, &mut Vec::new(), &mut Vec::new(), &mut er);
        assert_eq!(ev.len(), 2);
        std::fs::write(&p, format!("{HDR}2026-11-29T16:00:00Z,/cn=z,OUTLOOK.EXE,Cached,10.0.0.9,X\n")).unwrap();
        ev.clear();
        t.poll(&mut ev, &mut Vec::new(), &mut Vec::new(), &mut er);
        assert_eq!(ev.len(), 1);
        assert_eq!(ev[0].ip, "10.0.0.9");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn grosse_logs_in_portionen() {
        // 4 Dateien à ~7 MB: mehr als eine Leserunde erlaubt -> mehrere Runden, keine Zeile fehlt
        let d = tmpdir("portion");
        let zeile = "2026-11-29T16:00:00Z,/cn=a,OUTLOOK.EXE,Cached,10.0.0.1,X\n";
        let n = 7 * 1024 * 1024 / zeile.len();
        for k in 0..4 {
            std::fs::write(d.join(format!("{k}.log")), format!("{HDR}{}", zeile.repeat(n))).unwrap();
        }
        let mut t = Tailer::new(vec![d.clone()], Duration::from_secs(3600));
        let (mut ev, mut er) = (vec![], vec![]);
        let mut runden = 0;
        while t.poll(&mut ev, &mut Vec::new(), &mut Vec::new(), &mut er) {
            runden += 1;
            assert!(runden < 10);
        }
        assert_eq!(runden, 1);
        assert_eq!(ev.len(), 4 * n);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn missing_dir_reports_error() {
        let mut t = Tailer::new(vec![PathBuf::from("/nonexistent/xyz")], Duration::from_secs(60));
        let (mut ev, mut er) = (vec![], vec![]);
        t.poll(&mut ev, &mut Vec::new(), &mut Vec::new(), &mut er);
        assert_eq!(er.len(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_ignored() {
        let d = tmpdir("sym");
        let target = d.join("secret.txt");
        std::fs::write(&target, format!("{HDR}2026-11-29T16:00:00Z,/cn=a,OUTLOOK.EXE,Cached,10.0.0.1,X\n")).unwrap();
        std::os::unix::fs::symlink(&target, d.join("link.log")).unwrap();
        let mut t = Tailer::new(vec![d.clone()], Duration::from_secs(3600));
        let (mut ev, mut er) = (vec![], vec![]);
        t.poll(&mut ev, &mut Vec::new(), &mut Vec::new(), &mut er);
        assert_eq!(t.file_count(), 0);
        assert!(ev.is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn only_transport_message_tracking_files() {
        let d = std::env::temp_dir().join(format!("exo_msgtrk_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        for n in ["MSGTRK2026120314-1.LOG", "MSGTRKMD2026120314-1.LOG", "MSGTRKMS2026120314-1.LOG", "MSGTRKMA2026120314-1.LOG", "andere.log"] {
            std::fs::write(d.join(n), "x\n").unwrap();
        }
        let mut names: Vec<String> = recent_logs(&d, Duration::from_secs(3600))
            .unwrap()
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names, vec!["MSGTRK2026120314-1.LOG", "andere.log"]);
        let _ = std::fs::remove_dir_all(&d);
    }
}
