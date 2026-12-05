//! CSV-Export der aktuellen Ansicht (Excel-kompatibel: UTF-8 mit BOM, Semikolon).

use std::io::Write;
use std::path::{Path, PathBuf};

/// Eine Zelle: in Anführungszeichen, und gegen Formel-Injection geschützt
/// (Inhalte wie "=HYPERLINK(...)" aus dem User-Agent würden Excel sonst ausführen).
pub fn cell(s: &str) -> String {
    let mut v = s.to_string();
    if v.starts_with(['=', '+', '-', '@', '\t', '\r', '|', '%']) {
        v.insert(0, '\'');
    }
    format!("\"{}\"", v.replace('"', "\"\""))
}

pub fn to_csv(header: &[&str], rows: &[Vec<String>]) -> String {
    let mut out = String::from("\u{FEFF}");
    let line = |cells: Vec<String>| cells.join(";") + "\r\n";
    out.push_str(&line(header.iter().map(|h| cell(h)).collect()));
    for r in rows {
        out.push_str(&line(r.iter().map(|c| cell(c)).collect()));
    }
    out
}

/// Schreibt die Datei neu; eine vorhandene Datei wird nie überschrieben
/// (create_new verhindert auch das Umlenken über vorab angelegte Links).
pub fn write_new(path: &Path, content: impl AsRef<[u8]>) -> std::io::Result<()> {
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(path)?;
    f.write_all(content.as_ref())
}

/// Einstellungsdatei ersetzen, ohne dass bei einem Abbruch eine halbe Datei übrig bleibt:
/// Ordner anlegen, in eine neue Temp-Datei schreiben, dann umbenennen.
pub fn speichern_ersetzen(path: &Path, content: impl AsRef<[u8]>) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("txt.tmp");
    let _ = std::fs::remove_file(&tmp);
    write_new(&tmp, content)?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// Zielordner: Dokumente des angemeldeten Benutzers, sonst Benutzerprofil, sonst Temp.
pub fn target_dir() -> PathBuf {
    let profile = std::env::var_os("USERPROFILE").map(PathBuf::from);
    if let Some(p) = &profile {
        let docs = p.join("Documents");
        if docs.is_dir() {
            return docs;
        }
        if p.is_dir() {
            return p.clone();
        }
    }
    std::env::temp_dir()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formula_injection_is_neutralised() {
        assert_eq!(cell("=HYPERLINK(\"http://x\")"), "\"'=HYPERLINK(\"\"http://x\"\")\"");
        assert_eq!(cell("+cmd|' /C calc'!A0"), "\"'+cmd|' /C calc'!A0\"");
        assert_eq!(cell("@SUM(1)"), "\"'@SUM(1)\"");
        assert_eq!(cell("192.168.1.1"), "\"192.168.1.1\"");
        assert_eq!(cell("a;b\r\nc"), "\"a;b\r\nc\"");
    }

    #[test]
    fn never_overwrites() {
        let p = std::env::temp_dir().join(format!("exoutlook-csv-{}.csv", std::process::id()));
        let _ = std::fs::remove_file(&p);
        write_new(&p, "a").unwrap();
        assert!(write_new(&p, "b").is_err());
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "a");
        let _ = std::fs::remove_file(&p);
    }
}
