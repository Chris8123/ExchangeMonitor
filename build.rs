//! 1. Bettet Icon, Versionsinfo und Manifest in die Windows-exe ein
//!    (embed-resource: unter MSVC rc.exe, unter MinGW windres, auch beim Cross-Kompilieren).
//! 2. Bettet die GeoIP-Datenbank ein, damit die exe portabel ohne weitere Dateien läuft.
//!    Quelle: Umgebungsvariable EXOUTLOOK_GEOIP (Pfad zur .mmdb) oder geoip/dbip-country-lite.mmdb.
//!    Fehlt beides, wird nichts eingebettet; das Programm lädt die Datenbank dann beim Start
//!    in den Arbeitsspeicher.

use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=res");
    println!("cargo:rerun-if-changed=geoip");
    println!("cargo:rerun-if-env-changed=EXOUTLOOK_GEOIP");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("res/app.rc", embed_resource::NONE)
            .manifest_required()
            .expect("Ressourcen (Icon/Manifest) konnten nicht eingebettet werden");
    }

    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("geoip.mmdb");
    let quelle = std::env::var_os("EXOUTLOOK_GEOIP")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("geoip").join("dbip-country-lite.mmdb"));
    match std::fs::read(&quelle) {
        Ok(daten) if daten.len() <= 256 * 1024 * 1024 => {
            println!("cargo:rerun-if-changed={}", quelle.display());
            std::fs::write(&out, daten).expect("GeoIP-Datenbank konnte nicht kopiert werden");
        }
        _ => {
            println!("cargo:warning=Keine GeoIP-Datenbank eingebettet ({} fehlt)", quelle.display());
            std::fs::write(&out, []).expect("OUT_DIR nicht beschreibbar");
        }
    }
}
