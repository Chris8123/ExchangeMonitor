//! Exchange Outlook-Monitor: zeigt live, welche Outlook-, OWA- und Handy-Clients
//! (Benutzer + IP) am lokalen Exchange-Server aktiv sind. Liest ausschließlich die
//! RpcClientAccess- und HttpProxy-Logs (Owa, Eas), ändert nichts am Server, öffnet keine Netzwerkports.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[macro_use]
mod sprache;
mod directory;
mod einstellungen;
mod dns;
#[cfg(windows)]
mod instanz;
mod export;
mod geo;
mod laender;
mod model;
mod parse;
mod raster;
mod tail;
#[cfg(windows)]
mod win;

use egui::{Color32, CornerRadius, Frame, Margin, RichText, Stroke};
use egui_extras::{Column, TableBuilder};
use model::{Alert, Conn, Failures, Model};
use parse::{is_system_user, Kind};
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Instant;
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Window, WindowId};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tail::Tailer;
use sprache::t;

// Farben wie in den anderen Programmen (sigadmin), im Apple-Stil – hell und dunkel.
// Das Erscheinungsbild folgt der Windows-Einstellung (Apps: hell/dunkel); es gibt bewusst keinen eigenen Schalter.
#[derive(Clone, Copy)]
struct Farben {
    akzent: Color32,
    hintergrund: Color32,
    seitenleiste: Color32,
    /// Karten, Kacheln, Eingabefelder
    karte: Color32,
    linie: Color32,
    /// Haupttext
    text: Color32,
    /// Sekundärtext: ≥ 4,5:1 auf allen Flächen (hell 5,1:1 auf der Seitenleiste, dunkel 6,3:1 auf Karten)
    grau: Color32,
    // Signalfarben für Punkte, Rahmen und große Zahlen (≥ 18 pt bzw. fett: 3:1 genügt)
    rot: Color32,
    gruen: Color32,
    orange: Color32,
    // Dieselben Farben als Text: ≥ 4,5:1 auch auf den getönten Zeilen und der Hinweis-Karte
    rot_text: Color32,
    gruen_text: Color32,
    orange_text: Color32,
    /// Zeilenhervorhebung unter dem Mauszeiger
    hover: Color32,
    /// Deckkraft der Zeilentönung (aktiv / kürzlich)
    tint_aktiv: f32,
    tint_kuerzlich: f32,
}

const HELL: Farben = Farben {
    akzent: Color32::from_rgb(0, 122, 255),
    hintergrund: Color32::from_rgb(245, 245, 247),
    seitenleiste: Color32::from_rgb(236, 236, 238),
    karte: Color32::WHITE,
    linie: Color32::from_rgb(222, 222, 226),
    text: Color32::from_rgb(29, 29, 31),
    grau: Color32::from_rgb(99, 99, 102),
    rot: Color32::from_rgb(255, 59, 48),
    gruen: Color32::from_rgb(52, 199, 89),
    orange: Color32::from_rgb(255, 149, 0),
    rot_text: Color32::from_rgb(196, 23, 15),
    gruen_text: Color32::from_rgb(27, 122, 52),
    orange_text: Color32::from_rgb(178, 80, 0),
    hover: Color32::from_rgba_premultiplied(0, 0, 0, 14),
    tint_aktiv: 0.10,
    tint_kuerzlich: 0.08,
};

/// Dunkle Variante nach den Apple-Systemfarben für Dark Mode; Kontraste nachgerechnet:
/// Text 11,7:1, Grau 6,3:1, „aktiv“ 5,1:1, „kürzlich“ 6,6:1, Hinweise 5,7:1
const DUNKEL: Farben = Farben {
    akzent: Color32::from_rgb(10, 132, 255),
    hintergrund: Color32::from_rgb(28, 28, 30),
    seitenleiste: Color32::from_rgb(36, 36, 38),
    karte: Color32::from_rgb(44, 44, 46),
    linie: Color32::from_rgb(64, 64, 68),
    text: Color32::from_rgb(235, 235, 240),
    grau: Color32::from_rgb(174, 174, 178),
    rot: Color32::from_rgb(255, 69, 58),
    gruen: Color32::from_rgb(48, 209, 88),
    orange: Color32::from_rgb(255, 159, 10),
    rot_text: Color32::from_rgb(255, 125, 117),
    gruen_text: Color32::from_rgb(48, 209, 88),
    orange_text: Color32::from_rgb(255, 179, 64),
    hover: Color32::from_rgba_premultiplied(14, 14, 14, 14),
    tint_aktiv: 0.12,
    tint_kuerzlich: 0.08,
};

static IST_DUNKEL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Aktuelle Farben (wird zu Beginn jedes Bildes aus dem Windows-Erscheinungsbild gesetzt).
fn f() -> &'static Farben {
    if IST_DUNKEL.load(std::sync::atomic::Ordering::Relaxed) { &DUNKEL } else { &HELL }
}

const POLL_INTERVAL: Duration = Duration::from_secs(2);
/// Wie lange Verbindungen im Speicher bleiben.
const RETENTION_SECS: i64 = 24 * 3600;
/// Bis hierhin gilt eine Verbindung als "kürzlich" (gelb).
const RECENT_SECS: i64 = 30 * 60;
/// Erlaubte Abweichung in die Zukunft (Uhrzeitdifferenzen).
const MAX_CLOCK_SKEW_SECS: i64 = 300;

#[derive(Clone, Copy, PartialEq)]
enum Ansicht {
    Verbindungen,
    Smtp,
    Fehler,
}

#[derive(Default)]
struct Shared {
    model: Model,
    /// geltende Einstellungen (Schwellen/Ausnahmen werden im Lesethread gebraucht)
    einst: einstellungen::Einstellungen,
    /// Logordner und Nachrichtenverfolgung; bei Änderung (Zähler) liest der Thread neu ein
    pfade: (Vec<PathBuf>, PathBuf),
    pfade_gen: u64,
    /// Reiter „SMTP-Einlieferung“ (Nachrichtenverfolgung) – getrennt von den Verbindungen
    smtp: model::SmtpModel,
    smtp_errors: Vec<String>,
    smtp_files: usize,
    errors: Vec<String>,
    files: usize,
    no_header: usize,
    stats: tail::Stats,
    last_poll: i64,
    /// wird bei jedem Einlesen erhöht – die Oberfläche rechnet ihre Liste nur dann neu
    stand: u64,
    failures: Failures,
    alerts: Vec<Alert>,
    geo: Option<Arc<geo::Geo>>,
    /// Erlaubte Länder (für die Hinweise im Hintergrund-Thread)
    allowed: std::collections::HashSet<String>,
    /// Meldung für das GeoIP-Fenster: (Text, Fehler?, läuft noch?)
    geo_popup: Option<(String, bool, bool)>,
    /// Postfachverzeichnis aus dem AD (Name/Typ/Besitzer je Postfach-GUID)
    directory: Option<Arc<directory::Directory>>,
    /// Stand des Verzeichnisses für Seitenleiste und Einstellungen
    dir_stand: DirStand,
}

#[derive(Clone, Default)]
enum DirStand {
    #[default]
    Laden,
    /// geladen; `fehler`: letzte Erneuerung fehlgeschlagen, es gilt der alte Stand
    Ok { n: usize, zeit: i64, fehler: Option<String> },
    Fehler(String),
}

impl DirStand {
    /// (kurz für die Seitenleiste, ausführlich für Tooltip und Einstellungen)
    fn text(&self) -> (String, String) {
        match self {
            DirStand::Laden => (
                t("AD: wird geladen …", "AD: loading …").into(),
                t("Postfachnamen werden aus dem Active Directory geladen …", "Loading mailbox names from Active Directory …").into(),
            ),
            DirStand::Ok { n, zeit, fehler } => {
                let uhr = local_time(*zeit);
                let uhr_kurz = uhr.rsplit(' ').next().and_then(|u| u.get(..5)).unwrap_or("");
                let mut kurz = tf!("AD: {} Postfächer · {}", "AD: {} mailboxes · {}", tausend(*n as u64), uhr_kurz);
                let mut lang = tf!(
                    "Postfachnamen: {n} Einträge (inkl. Archive) aus dem Active Directory, Stand {uhr}.\nWird stündlich erneuert.",
                    "Mailbox names: {n} entries (incl. archives) from Active Directory, as of {uhr}.\nRefreshed hourly."
                );
                if let Some(e) = fehler {
                    kurz.push_str(t(" (alter Stand)", " (old data)"));
                    lang.push_str(&tf!(
                        "\nPostfachnamen nicht verfügbar: {e}\nEs wird der Stand vom letzten Abruf gezeigt.",
                        "\nMailbox names unavailable: {e}\nShowing the data from the last successful load."
                    ));
                }
                (kurz, lang)
            }
            DirStand::Fehler(e) => (
                t("AD: nicht erreichbar", "AD: unreachable").into(),
                tf!("Postfachnamen nicht verfügbar: {e}", "Mailbox names unavailable: {e}"),
            ),
        }
    }
}

/// Spaltennamen; die deutschen dienen auch als Schlüssel in spalten.txt
const HEADERS_EN: [&str; 13] = [
    "Status", "Type", "User", "IP address", "Computer", "Country", "Last active", "Time", "Client", "Mode", "Protocol", "Requests",
    "Mailboxes",
];
fn kopf(i: usize) -> &'static str {
    if sprache::en() { HEADERS_EN[i] } else { HEADERS[i] }
}
const HEADERS: [&str; 13] = [
    "Status", "Typ", "Benutzer", "IP-Adresse", "Rechner", "Land", "Zuletzt aktiv", "Uhrzeit", "Client", "Modus", "Protokoll", "Anfragen",
    "Postfächer",
];
/// Startbreite je Spalte (Index wie HEADERS).
fn col_spec(i: usize) -> Column {
    match i {
        0 => Column::exact(88.0),
        1 => Column::exact(66.0),
        2 => Column::initial(130.0).at_least(80.0),
        3 => Column::initial(115.0).at_least(80.0),
        4 => Column::initial(115.0).at_least(60.0),
        5 => Column::initial(52.0).at_least(40.0),
        6 => Column::initial(100.0),
        7 => Column::initial(118.0),
        8 => Column::initial(190.0).at_least(100.0),
        9 => Column::initial(66.0),
        10 => Column::initial(76.0),
        11 => Column::initial(70.0),
        _ => Column::initial(200.0).at_least(80.0),
    }
}

/// Ausgeblendete Spalten je Benutzer: %APPDATA%\Exchange-Monitor\spalten.txt (ein Spaltenname je Zeile).
fn spalten_pfad() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("Exchange-Monitor").join("spalten.txt"))
}

fn spalten_laden() -> [bool; HEADERS.len()] {
    let mut hidden = [false; HEADERS.len()];
    let Some(p) = spalten_pfad() else { return hidden };
    let ok = std::fs::symlink_metadata(&p).is_ok_and(|m| m.file_type().is_file() && m.len() <= 4096);
    if let Some(text) = ok.then(|| std::fs::read_to_string(&p).ok()).flatten() {
        for l in text.lines() {
            if let Some(i) = HEADERS.iter().position(|h| *h == l.trim()) {
                hidden[i] = true;
            }
        }
    }
    // Mindestens eine Spalte muss sichtbar bleiben
    if hidden.iter().all(|h| *h) {
        hidden = [false; HEADERS.len()];
    }
    hidden
}

fn spalten_speichern(hidden: &[bool; HEADERS.len()]) {
    let Some(p) = spalten_pfad() else { return };
    let text: String = HEADERS.iter().zip(hidden).filter(|(_, h)| **h).map(|(n, _)| format!("{n}\r\n")).collect();
    let _ = export::speichern_ersetzen(&p, text);
}

/// Kontextmenü der Spaltenköpfe: Spalten ein- und ausblenden. Liefert true bei Änderung.
fn spalten_menu(ui: &mut egui::Ui, hidden: &mut [bool; HEADERS.len()]) -> bool {
    let mut changed = false;
    ui.label(RichText::new(t("Spalten anzeigen", "Show columns")).small().strong().color(f().grau));
    for (i, name) in (0..HEADERS.len()).map(|i| (i, kopf(i))) {
        let mut an = !hidden[i];
        let letzte = an && hidden.iter().filter(|h| !**h).count() == 1;
        if ui.add_enabled(!letzte, egui::Checkbox::new(&mut an, name)).changed() {
            hidden[i] = !an;
            changed = true;
        }
    }
    ui.separator();
    if ui.button(t("Alle Spalten anzeigen", "Show all columns")).clicked() {
        *hidden = [false; HEADERS.len()];
        changed = true;
        ui.close();
    }
    changed
}

/// Spalten, die beim ersten Klick absteigend sortieren (neueste/größte zuerst).
const DESC_FIRST: [usize; 3] = [6, 7, 11];

/// Alles, wovon die Hauptliste abhängt – ändert sich nichts, wird sie nicht neu berechnet
#[derive(PartialEq, Clone)]
struct ListenSchluessel {
    stand: u64,
    /// aktiv/kürzlich hängt von der Uhr ab: spätestens alle 30 s neu einordnen
    takt: i64,
    verzeichnis: usize,
    filter: String,
    sort: (usize, bool),
    typen: [bool; 4],
    hide_system: bool,
    show_old: bool,
    aktiv_min: (u32, u32),
}

struct ListenCache {
    schluessel: ListenSchluessel,
    rows: Arc<Vec<Conn>>,
    /// aktive Benutzer, Outlook, OWA, Handy, EWS
    kacheln: (usize, usize, usize, usize, usize),
}

struct App {
    shared: Arc<Mutex<Shared>>,
    liste: Option<ListenCache>,
    dirs: Vec<PathBuf>,
    active_min: u32,
    mobile_active_min: u32,
    show_outlook: bool,
    show_owa: bool,
    show_mobile: bool,
    show_ews: bool,
    hide_system: bool,
    show_old: bool,
    filter: String,
    /// Sortierspalte (Index in HEADERS) und Richtung
    sort_col: usize,
    sort_desc: bool,
    dns: dns::Resolver,
    /// Benutzer (Kurzname, klein), dessen Detailansicht offen ist
    detail: Option<String>,
    /// Ergebnis des letzten CSV-Exports (Text, Datei)
    export_msg: Option<(String, Option<PathBuf>)>,
    /// Erlaubte Länder (ISO-Codes) und Zustand des Auswahlfensters
    allowed: std::collections::HashSet<String>,
    laender_open: bool,
    /// Hauptansicht oder Reiter „SMTP-Einlieferung“
    ansicht: Ansicht,
    smtp_filter: String,
    /// Ordner der Nachrichtenverfolgung (MSGTRK*.LOG)
    tracking_dir: PathBuf,
    laender_edit: std::collections::HashSet<String>,
    laender_suche: String,
    laender_msg: Option<(String, bool)>,
    /// Ausgeblendete Spalten (Index wie HEADERS)
    hidden_cols: [bool; HEADERS.len()],
    /// gespeicherte Einstellungen und offenes Einstellungsfenster (Bearbeitungsstand)
    einst: einstellungen::Einstellungen,
    einst_edit: Option<EinstEdit>,
    /// Pfade kommen aus der Befehlszeile (im Fenster nicht änderbar)
    pfade_cli: bool,
    /// quittierte Hinweise (Text) – bis zum Neustart ausgeblendet, erscheinen bei Änderung neu
    quittiert: std::collections::HashSet<String>,
    zeige_quittiert: bool,
    /// zuletzt gemeldete Hinweise (None = erste Einleserunde, nicht melden)
    gemeldet: Option<std::collections::HashSet<String>>,
    /// Taskleiste soll blinken (wird vom Fenster-Code abgeholt)
    aufmerksamkeit: bool,
    fehler_filter: String,
}

/// Bearbeitungsstand im Einstellungsfenster (erst „Übernehmen“ ändert etwas).
struct EinstEdit {
    erscheinung: einstellungen::Erscheinung,
    sprache: einstellungen::Sprache,
    logordner: String,
    tracking: String,
    schwellen: einstellungen::Schwellen,
    benutzer: String,
    netze: String,
    melden: bool,
    msg: Option<(String, bool)>,
}

impl EinstEdit {
    fn aus(e: &einstellungen::Einstellungen, dirs: &[PathBuf], tracking: &std::path::Path) -> Self {
        let zeilen = |v: &[PathBuf]| v.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("\n");
        EinstEdit {
            erscheinung: e.erscheinung,
            sprache: e.sprache,
            logordner: zeilen(dirs),
            tracking: tracking.display().to_string(),
            schwellen: e.schwellen.clone(),
            benutzer: e.ausnahmen.benutzer.join("\n"),
            netze: e.ausnahmen.netze.iter().map(|n| n.text.clone()).collect::<Vec<_>>().join("\n"),
            melden: e.melden,
            msg: None,
        }
    }
}

#[derive(PartialEq)]
enum State {
    Active,
    Recent,
    Idle,
}

/// Erscheinungsbild aus den Einstellungen (System = Windows-Einstellung).
fn erscheinung_anwenden(ctx: &egui::Context, e: einstellungen::Erscheinung) {
    // im Debug-Build hat die Test-Vorgabe EXOUTLOOK_THEME Vorrang (Screenshots ohne Windows)
    #[cfg(debug_assertions)]
    if std::env::var_os("EXOUTLOOK_THEME").is_some() {
        return;
    }
    ctx.set_theme(match e {
        einstellungen::Erscheinung::System => egui::ThemePreference::System,
        einstellungen::Erscheinung::Hell => egui::ThemePreference::Light,
        einstellungen::Erscheinung::Dunkel => egui::ThemePreference::Dark,
    });
}

/// Gestaltung wie sigadmin: Segoe UI, helles Thema, runde Ecken, Akzentblau.
fn stil(ctx: &egui::Context) {
    #[cfg(windows)]
    {
        let mut fonts = egui::FontDefinitions::default();
        let windir = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        if let Ok(b) = std::fs::read(windir.join(r"Fonts\segoeui.ttf")) {
            fonts.font_data.insert("segoe".into(), egui::FontData::from_owned(b).into());
            fonts.families.entry(egui::FontFamily::Proportional).or_default().insert(0, "segoe".into());
        }
        if let Ok(b) = std::fs::read(windir.join(r"Fonts\seguisb.ttf")) {
            // Halbfett für Überschriften/Werte
            fonts.font_data.insert("segoe-sb".into(), egui::FontData::from_owned(b).into());
            fonts.families.insert(egui::FontFamily::Name("fett".into()), vec!["segoe-sb".into(), "segoe".into()]);
        }
        ctx.set_fonts(fonts);
    }
    // Nur im Debug-Build außerhalb von Windows: Schrift für Screenshots vorgeben (Segoe UI fehlt dort)
    #[cfg(all(debug_assertions, not(windows)))]
    if let Ok(p) = std::env::var("EXOUTLOOK_FONT") {
        if let Ok(b) = std::fs::read(p) {
            let mut fonts = egui::FontDefinitions::default();
            fonts.font_data.insert("screenshot".into(), egui::FontData::from_owned(b).into());
            fonts.families.entry(egui::FontFamily::Proportional).or_default().insert(0, "screenshot".into());
            ctx.set_fonts(fonts);
        }
    }
    // System = Windows-Einstellung „Standard-App-Modus“; Änderungen wirken sofort (ThemeChanged)
    ctx.set_theme(egui::ThemePreference::System);
    // meldet das System nichts, bleibt es hell (egui würde sonst dunkel wählen)
    ctx.options_mut(|o| o.fallback_theme = egui::Theme::Light);
    #[cfg(debug_assertions)]
    match std::env::var("EXOUTLOOK_THEME").as_deref() {
        // nur zum Testen/Screenshots ohne Windows
        Ok("dark") => ctx.set_theme(egui::Theme::Dark),
        Ok("light") => ctx.set_theme(egui::Theme::Light),
        _ => {}
    }
    for (theme, c) in [(egui::Theme::Light, &HELL), (egui::Theme::Dark, &DUNKEL)] {
        ctx.style_mut_of(theme, |s| {
            s.spacing.item_spacing = egui::vec2(10.0, 8.0);
            s.spacing.button_padding = egui::vec2(14.0, 6.0);
            s.spacing.interact_size.y = 28.0;
            // Bildlaufleisten mit eigenem Platz statt schwebend über dem Inhalt
            // (sonst verdeckt die waagerechte Leiste bei wenigen Zeilen die letzte Zeile)
            s.spacing.scroll = egui::style::ScrollStyle::solid();
            for (t, g) in [
                (egui::TextStyle::Body, 14.0),
                (egui::TextStyle::Button, 14.0),
                (egui::TextStyle::Monospace, 13.0),
                (egui::TextStyle::Heading, 24.0),
                (egui::TextStyle::Small, 12.0),
            ] {
                if let Some(f) = s.text_styles.get_mut(&t) {
                    f.size = g;
                }
            }
            let dunkel = theme == egui::Theme::Dark;
            // Hover-/Druckflächen leicht heller (dunkel) bzw. dunkler (hell) als die Karte
            let stufe = |n: u8| if dunkel { c.karte.lerp_to_gamma(Color32::WHITE, n as f32 / 100.0) } else { c.karte.lerp_to_gamma(Color32::BLACK, n as f32 / 100.0) };
            let v = &mut s.visuals;
            v.panel_fill = c.hintergrund;
            v.window_fill = c.karte;
            v.window_stroke = Stroke::new(1.0, c.linie);
            v.window_corner_radius = CornerRadius::same(12);
            v.extreme_bg_color = c.karte;
            v.faint_bg_color = if dunkel { stufe(3) } else { Color32::from_rgb(249, 249, 251) };
            v.code_bg_color = stufe(6);
            v.selection.bg_fill = c.akzent.gamma_multiply(if dunkel { 0.45 } else { 0.25 });
            v.selection.stroke = Stroke::new(1.0, c.akzent);
            v.hyperlink_color = c.akzent;
            for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open, &mut v.widgets.noninteractive] {
                w.corner_radius = CornerRadius::same(8);
                w.fg_stroke.color = c.text;
            }
            v.widgets.noninteractive.bg_fill = c.karte;
            v.widgets.noninteractive.weak_bg_fill = c.karte;
            v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, c.linie);
            // Kästchen und Schieberegler-Schiene: auf Seitenleiste und Karte deutlich sichtbar
            v.widgets.inactive.bg_fill = if dunkel { stufe(14) } else { Color32::from_rgb(214, 214, 219) };
            v.widgets.inactive.weak_bg_fill = c.karte;
            v.widgets.inactive.bg_stroke = Stroke::new(1.0, c.linie);
            v.widgets.hovered.bg_fill = stufe(12);
            v.widgets.hovered.weak_bg_fill = stufe(5);
            v.widgets.hovered.bg_stroke = Stroke::new(1.0, stufe(22));
            v.widgets.active.bg_fill = stufe(16);
            v.widgets.active.weak_bg_fill = stufe(10);
            v.widgets.open.weak_bg_fill = stufe(5);
        });
    }
}

/// Weiße Karte mit runden Ecken (wie sigadmin).
fn karte<R>(ui: &mut egui::Ui, margin: i8, inhalt: impl FnOnce(&mut egui::Ui) -> R) -> R {
    Frame::new()
        .fill(f().karte)
        .stroke(Stroke::new(1.0, f().linie))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::same(margin))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            inhalt(ui)
        })
        .inner
}

/// Kachel mit großer Zahl und Beschriftung.
/// `filter`: None = nicht klickbar, Some(gewählt) = klickbar, gewählt = blauer Rahmen.
/// Liefert true, wenn die Kachel angeklickt wurde.
fn kachel(ui: &mut egui::Ui, breite: f32, wert: usize, text: &str, farbe: Color32, filter: Option<bool>, tipp: &str) -> bool {
    let gewaehlt = filter == Some(true);
    let rect = ui
        .allocate_ui(egui::vec2(breite, 64.0), |ui| {
            Frame::new()
                .fill(f().karte)
                .stroke(if gewaehlt { Stroke::new(2.0, f().akzent) } else { Stroke::new(1.0, f().linie) })
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin::same(12))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        dot(ui, farbe, wert > 0);
                        ui.label(RichText::new(wert.to_string()).size(24.0).strong().color(if wert > 0 { farbe } else { f().grau }));
                    });
                    ui.label(RichText::new(text).color(f().grau).small());
                })
                .response
                .rect
        })
        .inner;
    if filter.is_none() {
        return false;
    }
    ui.interact(rect, ui.make_persistent_id(("kachel", text)), egui::Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tipp)
        .clicked()
}

/// Abschnittsüberschrift in der Seitenleiste.
fn abschnitt(ui: &mut egui::Ui, t: &str) {
    ui.add_space(10.0);
    ui.label(RichText::new(t).small().strong().color(f().grau));
}

/// Kopfzeile der Reiter: Titel, Untertitel und Suchfeld rechts.
fn reiter_kopf(ui: &mut egui::Ui, titel: &str, unter: &str, suche: &mut String, hinweis: &str) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.heading(RichText::new(titel).strong());
            ui.label(RichText::new(unter).color(f().grau));
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add(egui::TextEdit::singleline(suche).hint_text(hinweis).desired_width(260.0).margin(Margin::symmetric(10, 6)));
        });
    });
    ui.add_space(14.0);
}

/// Zahnrad-Symbol als Knopf (selbst gezeichnet – nicht jede Schrift hat das Zeichen).
fn zahnrad(ui: &mut egui::Ui) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(24.0, 24.0), egui::Sense::click());
    let farbe = if resp.hovered() { f().akzent } else { f().grau };
    let p = ui.painter();
    let c = rect.center();
    let st = Stroke::new(2.0, farbe);
    // acht Zähne, Ring, Loch
    for i in 0..8 {
        let w = i as f32 * std::f32::consts::FRAC_PI_4;
        let d = egui::vec2(w.cos(), w.sin());
        p.line_segment([c + d * 5.5, c + d * 9.0], Stroke::new(3.0, farbe));
    }
    p.circle_stroke(c, 6.0, st);
    p.circle_stroke(c, 2.2, Stroke::new(1.6, farbe));
    resp
}

/// Kennzahl in der Detailansicht: große Zahl, kurze Beschriftung darunter.
fn kennzahl(ui: &mut egui::Ui, wert: usize, text: &str, farbe: Color32) {
    Frame::new()
        .fill(f().hintergrund)
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(wert.to_string()).size(22.0).color(farbe));
            ui.label(RichText::new(text).small().color(f().grau));
        });
}

/// Zeile mit Text rechts (z. B. Zeit): der rechte Text wird zuerst gesetzt, der linke Inhalt
/// bekommt nur den Rest und wird gekürzt – so überschneidet sich nichts.
fn titelzeile(ui: &mut egui::Ui, rechts: RichText, links: impl FnOnce(&mut egui::Ui)) {
    let h = ui.spacing().interact_size.y;
    ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), h), egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.label(rechts);
        ui.add_space(12.0);
        ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), h), egui::Layout::left_to_right(egui::Align::Center), links);
    });
}

/// Gruppierte Liste (wie macOS): eine Fläche, Einträge durch feine Linien getrennt.
fn liste(ui: &mut egui::Ui, n: usize, mut eintrag: impl FnMut(&mut egui::Ui, usize)) {
    Frame::new()
        .fill(f().hintergrund)
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(12, 4))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            for i in 0..n {
                if i > 0 {
                    let r = ui.available_rect_before_wrap();
                    ui.painter().hline(r.x_range(), r.top(), Stroke::new(1.0, f().linie));
                }
                ui.add_space(8.0);
                // Titel- und Detailzeile eines Eintrags eng zusammen
                ui.scope(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    eintrag(ui, i);
                });
                ui.add_space(8.0);
            }
        });
}

/// Hauptknopf in Akzentfarbe (wie sigadmin).
fn knopf(ui: &mut egui::Ui, text: &str) -> bool {
    ui.add_sized(
        [ui.available_width(), 32.0],
        egui::Button::new(RichText::new(text).color(Color32::WHITE)).fill(f().akzent).stroke(Stroke::NONE),
    )
    .clicked()
}

/// Farbiger Statuspunkt (gezeichnet, unabhängig von Schriftarten).
fn dot(ui: &mut egui::Ui, color: Color32, filled: bool) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
    if filled {
        ui.painter().circle_filled(rect.center(), 5.0, color);
    } else {
        ui.painter().circle_stroke(rect.center(), 4.5, egui::Stroke::new(1.5, color));
    }
}

fn now() -> i64 {
    time::OffsetDateTime::now_utc().unix_timestamp()
}

fn ago(secs: i64) -> String {
    let s = secs.max(0);
    match s {
        // Sekunden würden ständig weiterzählen und irritieren
        0..=59 => t("vor < 1 min", "< 1 min ago").to_string(),
        60..=3599 => tf!("vor {} min", "{} min ago", s / 60),
        _ => tf!("vor {} h {} min", "{} h {} min ago", s / 3600, (s % 3600) / 60),
    }
}

fn local_time(ts: i64) -> String {
    let Ok(utc) = time::OffsetDateTime::from_unix_timestamp(ts) else {
        return String::new();
    };
    // Lokale Zeitzone inkl. Sommerzeit; falls nicht ermittelbar: UTC
    let off = time::UtcOffset::local_offset_at(utc).unwrap_or(time::UtcOffset::UTC);
    let fmt: &[time::format_description::BorrowedFormatItem] = if sprache::en() {
        time::macros::format_description!("[day] [month repr:short] [hour]:[minute]:[second]")
    } else {
        time::macros::format_description!("[day].[month]. [hour]:[minute]:[second]")
    };
    utc.to_offset(off).format(fmt).unwrap_or_default()
}

impl App {
    fn new(dirs: Vec<PathBuf>, tracking_dir: PathBuf, einst: einstellungen::Einstellungen, pfade_cli: bool, ctx: egui::Context) -> Self {
        let shared = Arc::new(Mutex::new(Shared::default()));
        {
            let mut s = shared.lock().unwrap_or_else(|p| p.into_inner());
            s.einst = einst.clone();
            s.pfade = (dirs.clone(), tracking_dir.clone());
        }
        let allowed = geo::load_allowed_any();
        shared.lock().unwrap_or_else(|p| p.into_inner()).allowed = allowed.clone();
        // GeoIP-Datenbank prüfen und bei Bedarf herunterladen (eigener Thread, GUI bleibt bedienbar)
        let sh = shared.clone();
        let c2 = ctx.clone();
        std::thread::spawn(move || {
            let out = geo::ensure(now(), |reason| {
                sh.lock().unwrap_or_else(|p| p.into_inner()).geo_popup = Some((tf!("{reason}\n\nNeue Datenbank wird von DB-IP.com heruntergeladen …", "{reason}\n\nDownloading a new database from DB-IP.com …"), false, true));
                c2.request_repaint();
            });
            let mut s = sh.lock().unwrap_or_else(|p| p.into_inner());
            s.geo = out.geo.map(Arc::new);
            if let Some(m) = out.message {
                s.geo_popup = Some((m, out.error, false));
            }
            c2.request_repaint();
        });
        // Postfachverzeichnis aus dem AD laden und stündlich erneuern (nur lesen, nur im Speicher)
        let sh = shared.clone();
        let c3 = ctx.clone();
        std::thread::spawn(move || loop {
            let t0 = now();
            let geladen = directory::load();
            {
                let mut s = sh.lock().unwrap_or_else(|p| p.into_inner());
                s.dir_stand = match (geladen, &s.dir_stand) {
                    (Ok(d), _) => {
                        let n = d.by_guid.len();
                        s.directory = Some(Arc::new(d));
                        DirStand::Ok { n, zeit: t0, fehler: None }
                    }
                    // Bei einem Fehler das alte Verzeichnis behalten
                    (Err(e), DirStand::Ok { n, zeit, .. }) => DirStand::Ok { n: *n, zeit: *zeit, fehler: Some(e) },
                    (Err(e), _) => DirStand::Fehler(e),
                };
            }
            c3.request_repaint();
            std::thread::sleep(Duration::from_secs(directory::REFRESH_SECS));
        });
        let sh = shared.clone();
        let d = dirs.clone();
        let td = tracking_dir.clone();
        std::thread::spawn(move || {
            let mut tailer = Tailer::new(d, Duration::from_secs(RETENTION_SECS as u64));
            // eigene Leseinstanz, damit Fehler dieses Ordners nur im Reiter erscheinen
            let mut tracking = Tailer::new(vec![td], Duration::from_secs(RETENTION_SECS as u64));
            let mut stand = 0u64;
            loop {
                // Pfade im Einstellungsfenster geändert: alles neu einlesen
                {
                    let mut s = sh.lock().unwrap_or_else(|p| p.into_inner());
                    if s.pfade_gen != stand {
                        stand = s.pfade_gen;
                        tailer = Tailer::new(s.pfade.0.clone(), Duration::from_secs(RETENTION_SECS as u64));
                        tracking = Tailer::new(vec![s.pfade.1.clone()], Duration::from_secs(RETENTION_SECS as u64));
                        s.model = Model::default();
                        s.failures = Default::default();
                        s.smtp = Default::default();
                        s.alerts.clear();
                    }
                }
                let (mut events, mut fails, mut errors) = (Vec::new(), Vec::new(), Vec::new());
                let mut smtp = Vec::new();
                let mut mehr = tailer.poll(&mut events, &mut fails, &mut smtp, &mut errors);
                let mut smtp_errors = Vec::new();
                mehr |= tracking.poll(&mut Vec::new(), &mut Vec::new(), &mut smtp, &mut smtp_errors);
                {
                    // Bei einer "vergifteten" Sperre (Panic im GUI-Thread) einfach weiterarbeiten
                    let mut s = sh.lock().unwrap_or_else(|p| p.into_inner());
                    let n = now();
                    let vorher = (s.model.conns.len(), s.failures.log.len(), s.smtp.senders.len());
                    let neue_daten = !events.is_empty() || !fails.is_empty() || !smtp.is_empty();
                    // Pentest-Fix: Einträge mit Zeitstempel in der Zukunft (Uhrfehler oder
                    // manipulierte Logs) würden sonst dauerhaft als "aktiv" angezeigt.
                    for e in events.into_iter().filter(|e| e.ts <= n + MAX_CLOCK_SKEW_SECS) {
                        s.model.add(e);
                    }
                    s.model.prune(n, RETENTION_SECS);
                    for e in smtp.into_iter().filter(|e| e.ts <= n + MAX_CLOCK_SKEW_SECS) {
                        s.smtp.add(e);
                    }
                    s.smtp.prune(n, RETENTION_SECS);
                    s.smtp_errors = smtp_errors;
                    s.smtp_files = tracking.file_count();
                    for f in fails.iter().filter(|f| f.ts <= n + MAX_CLOCK_SKEW_SECS) {
                        let aus = s.einst.ausnahmen.ip(&f.ip);
                        s.failures.add_gefiltert(f, aus);
                    }
                    s.failures.prune(n);
                    s.model.apply_outlook_info();
                    if let Some(g) = s.geo.clone() {
                        s.model.fill_countries(&g);
                    }
                    let alerts = model::alerts(&s.model, &s.failures, n, s.geo.as_deref(), &s.allowed, &s.einst.schwellen, &s.einst.ausnahmen);
                    // Liste in der Oberfläche nur neu berechnen, wenn sich wirklich etwas geändert hat
                    if neue_daten || alerts != s.alerts || vorher != (s.model.conns.len(), s.failures.log.len(), s.smtp.senders.len()) {
                        s.stand += 1;
                    }
                    s.alerts = alerts;
                    s.errors = errors;
                    s.files = tailer.file_count();
                    s.no_header = tailer.files_without_header();
                    s.stats = tailer.stats;
                    s.last_poll = n;
                }
                ctx.request_repaint();
                // Beim Start (oder nach großen Schüben) liegt noch mehr an: sofort weiterlesen
                if !mehr {
                    std::thread::sleep(POLL_INTERVAL);
                }
            }
        });
        App {
            shared,
            liste: None,
            dirs,
            active_min: 5,
            mobile_active_min: 30,
            show_outlook: true,
            show_owa: true,
            show_mobile: true,
            show_ews: true,
            hide_system: true,
            show_old: false,
            filter: String::new(),
            sort_col: 6,
            sort_desc: true,
            dns: dns::Resolver::new(),
            detail: None,
            export_msg: None,
            allowed,
            laender_open: false,
            ansicht: Ansicht::Verbindungen,
            smtp_filter: String::new(),
            tracking_dir,
            laender_edit: Default::default(),
            laender_suche: String::new(),
            laender_msg: None,
            hidden_cols: spalten_laden(),
            einst,
            einst_edit: None,
            pfade_cli,
            quittiert: Default::default(),
            zeige_quittiert: false,
            gemeldet: None,
            aufmerksamkeit: false,
            fehler_filter: String::new(),
        }
    }

    fn active_secs(&self, kind: Kind) -> i64 {
        // Handys halten Anfragen (Ping) lange offen; im Log erscheinen sie erst am Ende
        let min = if kind == Kind::Mobile { self.mobile_active_min } else { self.active_min };
        i64::from(min) * 60
    }

    fn state(&self, c: &Conn, now: i64) -> State {
        let age = now - c.last_seen;
        let active = self.active_secs(c.kind);
        if age <= active {
            State::Active
        } else if age <= RECENT_SECS.max(active * 2) {
            State::Recent
        } else {
            State::Idle
        }
    }
}

/// Postfächer einer Verbindung mit Anzeigename, Typ und ob es das eigene ist.
/// Ohne Verzeichnis ist unbekannt, welches das eigene ist (`eigen` = None).
fn postfaecher<'a>(c: &'a Conn, dir: Option<&directory::Directory>) -> Vec<(&'a model::MbAccess, String, &'static str, Option<bool>)> {
    let mut v: Vec<_> = c
        .mailboxes
        .iter()
        .map(|m| match dir.and_then(|d| d.get(&m.guid)) {
            Some(i) => (m, i.label(), i.typ_text(), Some(i.owned_by(&c.user_full))),
            // EWS-Zielpostfach nicht im AD: Adresse zeigen (fremd, wenn das AD geladen ist)
            None if m.guid.starts_with("smtp:") => (m, m.guid[5..].to_string(), "", dir.map(|_| false)),
            // nicht im eigenen AD (z. B. andere Gesamtstruktur): als fremd zeigen, GUID gekürzt
            None if dir.is_some() => (m, tf!("unbekannt ({}…)", "unknown ({}…)", &m.guid[..8]), "", Some(false)),
            None => (m, m.guid.clone(), "", None),
        })
        .collect();
    v.sort_by(|a, b| b.0.last_seen.cmp(&a.0.last_seen));
    v
}

/// Text für die Spalte „Postfächer“: nur die fremden, das eigene wird nicht genannt.
fn postfach_text(c: &Conn, dir: Option<&directory::Directory>) -> String {
    if c.mailboxes.is_empty() {
        return String::new();
    }
    let liste = postfaecher(c, dir);
    if dir.is_none() {
        let n = liste.len();
        return if n == 1 { t("1 Postfach", "1 mailbox").into() } else { tf!("{n} Postfächer", "{n} mailboxes") };
    }
    let fremd: Vec<&str> = liste.iter().filter(|p| p.3 == Some(false)).map(|p| p.1.as_str()).collect();
    if fremd.is_empty() { t("nur eigenes", "own only").into() } else { fremd.join(", ") }
}

/// Tooltip mit allen Postfächern einer Verbindung.
fn postfach_tipp(c: &Conn, dir: Option<&directory::Directory>, now: i64) -> String {
    let mut tip = String::from(if c.kind == Kind::Ews {
        t("Zielpostfächer (EWS):", "Target mailboxes (EWS):")
    } else {
        t("Geöffnete Postfächer (Outlook):", "Opened mailboxes (Outlook):")
    });
    for (m, name, typ, eigen) in postfaecher(c, dir) {
        let art = match (eigen, typ) {
            (Some(true), _) => t("eigenes", "own").to_string(),
            (_, "") => String::new(),
            (_, t) => t.to_lowercase(),
        };
        let art = if art.is_empty() { String::new() } else { format!(" ({art})") };
        let anfr = if m.hits == 1 { t("1 Anfrage", "1 request").to_string() } else { tf!("{} Anfragen", "{} requests", m.hits) };
        tip.push_str(&format!("\n{name}{art} – {}, {anfr}", ago(now - m.last_seen)));
    }
    if dir.is_none() {
        tip.push_str(t(
            "\n\nNamen fehlen: Active Directory nicht erreichbar (siehe Seitenleiste)",
            "\n\nNames missing: Active Directory unreachable (see sidebar)",
        ));
    }
    tip
}

/// 76266 -> "76.266"
fn tausend(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(if sprache::en() { ',' } else { '.' });
        }
        out.push(c);
    }
    out
}

fn state_label(st: &State) -> &'static str {
    match st {
        State::Active => t("aktiv", "active"),
        State::Recent => t("kürzlich", "recent"),
        State::Idle => t("inaktiv", "idle"),
    }
}

impl App {
    /// Rechnername (vollständig) für eine IP, falls intern und bereits aufgelöst.
    /// Reiter „SMTP-Einlieferung“: Geräte und Programme, die per SMTP als interne Absender Mails
    /// einliefern (Nachrichtenverfolgung, letzte 24 h). Bewusst getrennt von den Verbindungen.
    /// Reiter „Fehlanmeldungen“: alle Fehlversuche der letzten 24 h je Benutzer, IP und Typ.
    fn fehler_view(&mut self, ui: &mut egui::Ui, now: i64) {
        let (mut rows, geo) = {
            let s = self.shared.lock().unwrap_or_else(|p| p.into_inner());
            let rows: Vec<model::FailRow> = s.failures.log.values().cloned().collect();
            (rows, s.geo.clone())
        };
        let such = self.fehler_filter.to_lowercase();
        if !such.is_empty() {
            rows.retain(|r| r.user.contains(&such) || r.ip.contains(&such) || self.host(&r.ip).to_lowercase().contains(&such));
        }
        rows.sort_by(|a, b| b.last.cmp(&a.last));
        let summe: u64 = rows.iter().map(|r| r.count).sum();

        let unter = tf!(
            "Fehlgeschlagene Anmeldungen je Benutzer und IP · letzte 24 h · {} Versuche",
            "Failed sign-ins per user and IP · last 24 h · {} attempts",
            tausend(summe)
        );
        reiter_kopf(ui, t("Fehlanmeldungen", "Failed sign-ins"), &unter, &mut self.fehler_filter, t("Suchen: Benutzer, IP, Rechner", "Search: user, IP, computer"));
        let aus = self.einst.ausnahmen.clone();
        let fehler_benutzer = self.einst.schwellen.fehler_benutzer as u64;
        karte(ui, 12, |ui| {
            if rows.is_empty() {
                ui.add_space(8.0);
                ui.vertical_centered(|ui| ui.label(RichText::new(t("Keine Fehlanmeldungen in den letzten 24 Stunden.", "No failed sign-ins in the last 24 hours.")).color(f().grau)));
                ui.add_space(8.0);
                return;
            }
            egui::ScrollArea::horizontal().id_salt("fehler_h").show(ui, |ui| {
                let max_h = (ui.available_height() - 50.0).max(120.0);
                TableBuilder::new(ui)
                    .id_salt("fehler_tabelle")
                    .striped(true)
                    // Platz für den Erklärtext darunter lassen
                    .max_scroll_height(max_h)
                    .resizable(true)
                    .auto_shrink([false, true])
                    .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
                    .column(Column::initial(150.0))
                    .column(Column::initial(120.0))
                    .column(Column::initial(110.0))
                    .column(Column::initial(110.0))
                    .column(Column::initial(70.0))
                    .column(Column::initial(70.0))
                    .column(Column::initial(110.0))
                    .column(Column::initial(100.0))
                    .column(Column::remainder().at_least(120.0))
                    .header(28.0, |mut h| {
                        let kopf = if sprache::en() {
                            ["User", "IP address", "Computer", "Country", "Type", "Attempts", "First", "Last", "Note"]
                        } else {
                            ["Benutzer", "IP-Adresse", "Rechner", "Land", "Typ", "Versuche", "Erstmals", "Zuletzt", "Anmerkung"]
                        };
                        for k in kopf {
                            h.col(|ui| {
                                ui.label(RichText::new(k).color(f().grau));
                            });
                        }
                    })
                    .body(|body| {
                        body.rows(28.0, rows.len(), |mut row| {
                            let r = &rows[row.index()];
                            let host = self.host(&r.ip);
                            let intern = r.ip.parse::<std::net::IpAddr>().is_ok_and(|a| dns::is_internal(&a));
                            let land = geo.as_deref().and_then(|g| g.country(&r.ip));
                            let fremd = !r.via_app && land.as_ref().is_some_and(|c| !self.allowed.contains(&c.code));
                            let land = match land {
                                Some(c) => c.name().to_string(),
                                None if intern => t("intern", "internal").into(),
                                None => "–".into(),
                            };
                            let ausnahme = aus.benutzer(&r.user) || aus.ip(&r.ip);
                            let anm = if ausnahme {
                                t("Ausnahme", "Exception")
                            } else if r.via_app {
                                t("Outlook-App (Microsoft-Cloud)", "Outlook app (Microsoft cloud)")
                            } else {
                                ""
                            };
                            let zellen = [
                                r.user.clone(),
                                r.ip.clone(),
                                if host.is_empty() { "–".into() } else { dns::short(&host).to_string() },
                                land,
                                r.kind.label().to_string(),
                                tausend(r.count),
                                local_time(r.first),
                                ago(now - r.last),
                                if anm.is_empty() { "–".into() } else { anm.to_string() },
                            ];
                            for (i, z) in zellen.into_iter().enumerate() {
                                let (_, resp) = row.col(|ui| {
                                    let mut t = RichText::new(&z);
                                    if i == 0 {
                                        t = t.strong();
                                    }
                                    if (i == 3 && fremd) || (i == 5 && r.count >= fehler_benutzer) {
                                        t = t.color(f().rot_text);
                                    }
                                    if i == 8 && ausnahme {
                                        t = t.color(f().grau);
                                    }
                                    ui.add(egui::Label::new(t).truncate().selectable(false));
                                });
                                match i {
                                    2 if !host.is_empty() => {
                                        resp.on_hover_text(&host);
                                    }
                                    7 => {
                                        resp.on_hover_text(local_time(r.last));
                                    }
                                    _ => {}
                                }
                            }
                        });
                    });
            });
        });
        ui.add_space(8.0);
        ui.label(RichText::new(t(
            "Fehlversuche von ausgenommenen Benutzern/IPs erscheinen hier, erzeugen aber keine Hinweise. Rot: Land nicht erlaubt bzw. Versuche ab der Hinweis-Schwelle.",
            "Failed attempts from excepted users/IPs are listed here but raise no alerts. Red: country not allowed or attempts at or above the alert threshold.",
        )).size(10.5).color(f().grau));
    }

    /// Einstellungen: Erscheinungsbild, Ordner, Hinweis-Schwellen, Ausnahmen, Meldung – und eine
    /// Übersicht der aktuell geltenden Werte. Erst „Übernehmen“ ändert und speichert.
    fn einstellungen_window(&mut self, ctx: &egui::Context) {
        let Some(mut ed) = self.einst_edit.take() else { return };
        let mut offen = !ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let mut fenster_offen = true;
        let mut uebernehmen = false;
        let (geo_lang, dir_lang, files) = {
            let s = self.shared.lock().unwrap_or_else(|p| p.into_inner());
            (geo::status_line(s.geo.as_deref(), now()), s.dir_stand.text().1, s.files)
        };
        egui::Window::new(RichText::new(t("Einstellungen", "Settings")).size(18.0).strong())
            .id(egui::Id::unique("einstellungen"))
            .open(&mut fenster_offen)
            .collapsible(false)
            .resizable(false)
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .frame(Frame::window(&ctx.global_style()).inner_margin(Margin::same(18)))
            // feste Größe passend zum Bildschirm: Knöpfe unten immer sichtbar, Inhalt scrollt
            .fixed_size([620.0, (ctx.content_rect().height() - 140.0).clamp(300.0, 760.0)])
            .show(ctx, |ui| {
                egui::Panel::bottom("einst_knoepfe").frame(Frame::new().inner_margin(Margin { top: 10, ..Default::default() })).show(ui, |ui| {
                    if let Some((m, fehler)) = &ed.msg {
                        ui.label(RichText::new(m).color(if *fehler { f().rot_text } else { f().gruen_text }));
                    }
                    ui.horizontal(|ui| {
                        // Hauptknopf in Akzentfarbe, aber nicht über die ganze Breite (sonst fehlt „Abbrechen“)
                        let haupt = egui::Button::new(RichText::new(t("Übernehmen und speichern", "Apply and save")).color(Color32::WHITE)).fill(f().akzent).stroke(Stroke::NONE);
                        if ui.add_sized([220.0, 32.0], haupt).clicked() {
                            uebernehmen = true;
                        }
                        if ui.add_sized([110.0, 32.0], egui::Button::new(t("Abbrechen", "Cancel"))).clicked() {
                            offen = false;
                        }
                    });
                });
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    abschnitt(ui, t("ERSCHEINUNGSBILD", "APPEARANCE"));
                    ui.horizontal(|ui| {
                        use einstellungen::Erscheinung::*;
                        for (w, text) in [(System, t("Wie Windows", "Like Windows")), (Hell, t("Hell", "Light")), (Dunkel, t("Dunkel", "Dark"))] {
                            ui.radio_value(&mut ed.erscheinung, w, text);
                        }
                    });

                    abschnitt(ui, t("SPRACHE", "LANGUAGE"));
                    ui.horizontal(|ui| {
                        use einstellungen::Sprache::*;
                        for (w, text) in [(System, t("Wie Windows", "Like Windows")), (Deutsch, "Deutsch"), (Englisch, "English")] {
                            ui.radio_value(&mut ed.sprache, w, text);
                        }
                    });

                    abschnitt(ui, t("LOGORDNER (EINER JE ZEILE)", "LOG FOLDERS (ONE PER LINE)"));
                    ui.add_enabled_ui(!self.pfade_cli, |ui| {
                        ui.add(egui::TextEdit::multiline(&mut ed.logordner).desired_rows(4).desired_width(f32::INFINITY).font(egui::TextStyle::Monospace));
                        ui.label(RichText::new(t("Nachrichtenverfolgung (Reiter SMTP-Einlieferung)", "Message tracking (SMTP submission tab)")).size(12.0).color(f().grau));
                        ui.add(egui::TextEdit::singleline(&mut ed.tracking).desired_width(f32::INFINITY).font(egui::TextStyle::Monospace));
                        if ui.button(t("Standardordner von Exchange einsetzen", "Use Exchange default folders")).clicked() {
                            ed.logordner = default_dirs().iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("\n");
                            ed.tracking = default_tracking_dir().display().to_string();
                        }
                    });
                    if self.pfade_cli {
                        ui.label(RichText::new(t(
                            "Die Ordner sind per Befehlszeile (--log-dir/--tracking-dir) festgelegt und hier nicht änderbar.",
                            "The folders are set on the command line (--log-dir/--tracking-dir) and cannot be changed here.",
                        )).size(12.0).color(f().orange_text));
                    } else {
                        // Status je Ordner: vorhanden oder nicht
                        for l in ed.logordner.lines().chain(std::iter::once(ed.tracking.as_str())).map(str::trim).filter(|l| !l.is_empty()) {
                            let da = std::path::Path::new(l).is_dir();
                            let (zeichen, farbe) = if da { (t("vorhanden", "found"), f().gruen_text) } else { (t("nicht gefunden", "not found"), f().rot_text) };
                            ui.add(egui::Label::new(RichText::new(format!("{zeichen}:  {l}")).size(11.0).color(farbe)).truncate());
                        }
                    }

                    abschnitt(ui, t("HINWEISE AB (JE 60 MINUTEN)", "ALERT THRESHOLDS (PER 60 MINUTES)"));
                    egui::Grid::new("schwellen").num_columns(2).spacing([16.0, 6.0]).show(ui, |ui| {
                        let zahl = |ui: &mut egui::Ui, text: &str, wert: &mut usize| {
                            ui.label(text);
                            ui.add(egui::DragValue::new(wert).range(einstellungen::SCHWELLE_MIN..=einstellungen::SCHWELLE_MAX));
                            ui.end_row();
                        };
                        zahl(ui, t("Fehlanmeldungen je Benutzer", "Failed sign-ins per user"), &mut ed.schwellen.fehler_benutzer);
                        zahl(ui, t("Fehlanmeldungen je IP", "Failed sign-ins per IP"), &mut ed.schwellen.fehler_ip);
                        zahl(ui, t("verschiedene IPs je Benutzer", "Different IPs per user"), &mut ed.schwellen.ips_je_benutzer);
                        zahl(ui, t("Konten je IP mit Outlook-App-Kennung", "Accounts per IP with Outlook app ID"), &mut ed.schwellen.spray_konten);
                    });
                    if ui.small_button(t("Voreinstellung", "Defaults")).clicked() {
                        ed.schwellen = einstellungen::Schwellen::default();
                    }

                    abschnitt(ui, t("AUSNAHMEN (KEINE HINWEISE)", "EXCEPTIONS (NO ALERTS)"));
                    ui.columns(2, |c| {
                        c[0].label(RichText::new(t("Benutzer, einer je Zeile", "Users, one per line")).size(12.0).color(f().grau));
                        c[0].add(egui::TextEdit::multiline(&mut ed.benutzer).desired_rows(4).hint_text(t("z. B. svc-scan", "e.g. svc-scan")).desired_width(f32::INFINITY));
                        c[1].label(RichText::new(t("IPs oder Netze, eins je Zeile", "IPs or networks, one per line")).size(12.0).color(f().grau));
                        c[1].add(egui::TextEdit::multiline(&mut ed.netze).desired_rows(4).hint_text(t("z. B. 203.0.113.10\n192.168.50.0/24", "e.g. 203.0.113.10\n192.168.50.0/24")).desired_width(f32::INFINITY));
                    });

                    abschnitt(ui, t("MELDUNG", "NOTIFICATION"));
                    ui.checkbox(
                        &mut ed.melden,
                        t("Taskleiste blinkt bei neuem Hinweis (wenn das Fenster im Hintergrund ist)", "Flash the taskbar on a new alert (when the window is in the background)"),
                    );

                    abschnitt(ui, t("AKTUELLER STAND", "CURRENT STATUS"));
                    egui::Grid::new("stand").num_columns(2).spacing([16.0, 4.0]).show(ui, |ui| {
                        let zeile = |ui: &mut egui::Ui, k: &str, v: String| {
                            ui.label(RichText::new(k).color(f().grau));
                            ui.add(egui::Label::new(v).wrap());
                            ui.end_row();
                        };
                        zeile(ui, "Version", env!("CARGO_PKG_VERSION").to_string());
                        zeile(ui, t("Einstellungen", "Settings"), einstellungen::Einstellungen::pfad().display().to_string());
                        zeile(ui, t("Programm", "Program"), std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default());
                        let cli = if self.pfade_cli { t(" (Befehlszeile)", " (command line)") } else { "" };
                        zeile(ui, t("Gelesene Logordner", "Log folders read"), tf!("{} Ordner, {} Dateien{cli}", "{} folders, {} files{cli}", self.dirs.len(), files));
                        zeile(ui, t("Nachrichtenverfolgung", "Message tracking"), self.tracking_dir.display().to_string());
                        zeile(ui, "Active Directory", dir_lang.replace('\n', " "));
                        zeile(ui, "GeoIP", geo_lang.clone());
                        let mut l: Vec<&String> = self.allowed.iter().collect();
                        l.sort();
                        zeile(ui, t("Erlaubte Länder", "Allowed countries"), l.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", "));
                        let aus: Vec<&str> = (0..HEADERS.len()).filter(|i| self.hidden_cols[*i]).map(kopf).collect();
                        zeile(ui, t("Ausgeblendete Spalten", "Hidden columns"), if aus.is_empty() { t("keine", "none").into() } else { aus.join(", ") });
                    });
                });
            });
        offen &= fenster_offen;
        if uebernehmen {
            match self.einstellungen_uebernehmen(ctx, &ed) {
                Ok(()) => offen = false,
                Err(m) => ed.msg = Some((m, true)),
            }
        }
        if offen {
            self.einst_edit = Some(ed);
        }
    }

    /// Prüft die Eingaben, speichert und wendet sie sofort an.
    fn einstellungen_uebernehmen(&mut self, ctx: &egui::Context, ed: &EinstEdit) -> Result<(), String> {
        let (dirs, falsch) = einstellungen::pfade_aus(&ed.logordner);
        if !falsch.is_empty() {
            return Err(tf!("Ungültiger Ordner (vollständiger Pfad nötig): {}", "Invalid folder (full path required): {}", falsch.join(", ")));
        }
        let tracking = match ed.tracking.trim() {
            "" => default_tracking_dir(),
            t => einstellungen::pfad_ok(t).ok_or_else(|| tf!("Ungültiger Ordner der Nachrichtenverfolgung: {}", "Invalid message tracking folder: {}", parse::sanitize(t)))?,
        };
        let (netze, falsch) = einstellungen::Ausnahmen::netze_aus(&ed.netze);
        if !falsch.is_empty() {
            return Err(tf!("Ungültige IP bzw. Netz: {}", "Invalid IP or network: {}", falsch.join(", ")));
        }
        let dirs = if dirs.is_empty() { default_dirs() } else { dirs };
        let neu = einstellungen::Einstellungen {
            erscheinung: ed.erscheinung,
            sprache: ed.sprache,
            // Standardordner nicht festschreiben – sie folgen dann dem Exchange-Installationspfad
            log_dirs: if self.pfade_cli || dirs == default_dirs() { self.einst.log_dirs.clone() } else { dirs.clone() },
            tracking_dir: if self.pfade_cli {
                self.einst.tracking_dir.clone()
            } else if tracking == default_tracking_dir() {
                None
            } else {
                Some(tracking.clone())
            },
            schwellen: ed.schwellen.clone(),
            ausnahmen: einstellungen::Ausnahmen { benutzer: einstellungen::Ausnahmen::benutzer_aus(&ed.benutzer), netze },
            melden: ed.melden,
        };
        neu.speichern().map_err(|e| tf!("Speichern fehlgeschlagen ({}): {e}", "Saving failed ({}): {e}", einstellungen::Einstellungen::pfad().display()))?;
        erscheinung_anwenden(ctx, neu.erscheinung);
        neu.sprache.anwenden();
        let mut s = self.shared.lock().unwrap_or_else(|p| p.into_inner());
        s.einst = neu.clone();
        if !self.pfade_cli && (dirs != self.dirs || tracking != self.tracking_dir) {
            self.dirs = dirs.clone();
            self.tracking_dir = tracking.clone();
            s.pfade = (dirs, tracking);
            s.pfade_gen += 1;
        }
        drop(s);
        self.einst = neu;
        Ok(())
    }

    fn smtp_view(&mut self, ui: &mut egui::Ui, now: i64, dir: Option<&directory::Directory>) {
        let (mut rows, errors, files, geo) = {
            let s = self.shared.lock().unwrap_or_else(|p| p.into_inner());
            let rows: Vec<model::SmtpSender> = s.smtp.senders.values().cloned().collect();
            (rows, s.smtp_errors.clone(), s.smtp_files, s.geo.clone())
        };
        // Ohne Anmeldung nur, wenn aus dem eigenen Netz UND mit eigener Absenderdomäne
        // (anonymer Relay für Kopierer) – sonst wäre das normale Internet-Post bzw. ein interner Spamfilter.
        let eigene = dir.map(|d| d.domains()).unwrap_or_default();
        let intern = |ip: &str| ip.parse::<std::net::IpAddr>().is_ok_and(|a| dns::is_internal(&a));
        rows.retain(|r| r.authed || (intern(&r.ip) && r.sender.rsplit_once('@').is_some_and(|(_, d)| eigene.contains(d))));
        let such = self.smtp_filter.to_lowercase();
        if !such.is_empty() {
            rows.retain(|r| {
                r.ip.contains(&such) || r.sender.contains(&such) || r.connector.to_lowercase().contains(&such) || self.host(&r.ip).to_lowercase().contains(&such)
            });
        }
        rows.sort_by(|a, b| b.last_seen.cmp(&a.last_seen));

        let unter = t(
            "Geräte und Programme, die per SMTP als interne Absender Mails einliefern · letzte 24 h",
            "Devices and programs submitting mail via SMTP as internal senders · last 24 h",
        );
        reiter_kopf(ui, t("SMTP-Einlieferung", "SMTP submission"), unter, &mut self.smtp_filter, t("Suchen: IP, Absender, Rechner", "Search: IP, sender, computer"));
        karte(ui, 12, |ui| {
            if rows.is_empty() {
                ui.add_space(8.0);
                ui.vertical_centered(|ui| {
                    let text = if let Some(e) = errors.first() {
                        tf!("Nachrichtenverfolgung nicht lesbar:\n{e}", "Message tracking not readable:\n{e}")
                    } else if files == 0 {
                        tf!("Keine Nachrichtenverfolgung gefunden in\n{}", "No message tracking found in\n{}", self.tracking_dir.display())
                    } else {
                        t("Keine SMTP-Einlieferungen in den letzten 24 Stunden.", "No SMTP submissions in the last 24 hours.").to_string()
                    };
                    ui.label(RichText::new(text).color(f().grau));
                });
                ui.add_space(8.0);
                return;
            }
            let fett = [false, false, false, true, false, false, false, false, false, false];
            egui::ScrollArea::horizontal().id_salt("smtp_h").show(ui, |ui| {
                let max_h = (ui.available_height() - 50.0).max(120.0);
            TableBuilder::new(ui)
                .id_salt("smtp_tabelle")
                .striped(true)
                    // Platz für den Erklärtext darunter lassen
                    .max_scroll_height(max_h)
                .resizable(true)
                .auto_shrink([false, true])
                .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
                .column(Column::initial(105.0))
                .column(Column::initial(100.0))
                .column(Column::initial(70.0))
                .column(Column::initial(185.0))
                .column(Column::initial(100.0))
                .column(Column::initial(140.0))
                .column(Column::initial(50.0))
                .column(Column::initial(75.0))
                .column(Column::initial(90.0))
                .column(Column::remainder().at_least(80.0))
                .header(28.0, |mut h| {
                    let kopf = if sprache::en() {
                        ["IP address", "Computer", "Country", "Sender", "Sign-in", "Connector", "Mails", "Recipients", "Last", "Last subject"]
                    } else {
                        ["IP-Adresse", "Rechner", "Land", "Absender", "Anmeldung", "Connector", "Mails", "Empfänger", "Zuletzt", "Letzter Betreff"]
                    };
                    for t in kopf {
                        h.col(|ui| {
                            ui.label(RichText::new(t).color(f().grau));
                        });
                    }
                })
                .body(|body| {
                    body.rows(28.0, rows.len(), |mut row| {
                        let r = &rows[row.index()];
                        let host = self.host(&r.ip);
                        let land = match geo.as_deref().and_then(|g| g.country(&r.ip)) {
                            Some(c) => c.name().to_string(),
                            None if intern(&r.ip) => t("intern", "internal").into(),
                            None => t("extern", "external").into(),
                        };
                        // Einlieferung als interner Absender von außerhalb des eigenen Netzes: hervorheben
                        let extern_ = !intern(&r.ip);
                        let zellen = [
                            r.ip.clone(),
                            if host.is_empty() { "–".into() } else { dns::short(&host).to_string() },
                            land,
                            r.sender.clone(),
                            if r.authed { t("mit Konto", "with account").into() } else { t("ohne (Relay)", "none (relay)").into() },
                            r.connector.clone(),
                            r.mails.to_string(),
                            r.recipients.to_string(),
                            ago(now - r.last_seen),
                            if r.last_subject.is_empty() { "–".into() } else { r.last_subject.clone() },
                        ];
                        for (i, z) in zellen.into_iter().enumerate() {
                            let (_, resp) = row.col(|ui| {
                                let mut t = RichText::new(&z);
                                if fett[i] {
                                    t = t.strong();
                                }
                                if (i == 0 || i == 2) && extern_ {
                                    t = t.color(f().orange_text);
                                }
                                ui.add(egui::Label::new(t).truncate().selectable(false));
                            });
                            match i {
                                0 if extern_ => {
                                    resp.on_hover_text(t("Einlieferung als interner Absender von einer IP außerhalb des eigenen Netzes", "Submitted as an internal sender from an IP outside your own network"));
                                }
                                1 if !host.is_empty() => {
                                    resp.on_hover_text(&host);
                                }
                                4 => {
                                    resp.on_hover_text(if r.authed {
                                        t(
                                            "Angemeldet bzw. als interner Absender eingeliefert (Nachrichtenverfolgung: Originating)",
                                            "Authenticated or submitted as an internal sender (message tracking: Originating)",
                                        )
                                    } else {
                                        t(
                                            "Ohne Anmeldung aus dem eigenen Netz, mit eigener Absenderdomäne – typisch anonymer Relay-Connector",
                                            "No sign-in, from your own network, with your own sender domain – typical anonymous relay connector",
                                        )
                                    });
                                }
                                8 => {
                                    resp.on_hover_text(tf!("erstmals {} · zuletzt {}", "first {} · last {}", local_time(r.first_seen), local_time(r.last_seen)));
                                }
                                9 if !r.last_subject.is_empty() => {
                                    resp.on_hover_text(&r.last_subject);
                                }
                                _ => {}
                            }
                        }
                    });
                });
            });
        });
        ui.add_space(8.0);
        let mut info = if files == 1 {
            t("Quelle: Nachrichtenverfolgung (1 Datei)", "Source: message tracking (1 file)").to_string()
        } else {
            tf!("Quelle: Nachrichtenverfolgung ({files} Dateien)", "Source: message tracking ({files} files)")
        };
        if dir.is_none() {
            info.push_str(t(
                " · ohne AD: Einlieferungen ohne Anmeldung (anonymer Relay) werden nicht gezeigt",
                " · without AD: submissions without sign-in (anonymous relay) are not shown",
            ));
        }
        ui.add(egui::Label::new(RichText::new(info).size(10.5).color(f().grau)).truncate())
            .on_hover_text(tf!(
                "{}\n\nNur Mails, die per SMTP eingeliefert wurden – Internet-Post und Mails aus Outlook erscheinen hier nicht.",
                "{}\n\nOnly mail submitted via SMTP – internet mail and mail sent from Outlook do not appear here.",
                self.tracking_dir.display()
            ));
    }

    /// Suche anwenden und nach der gewählten Spalte sortieren. Der Sortierschlüssel wird je Zeile
    /// einmal berechnet (vorher bei jedem Vergleich: Rechnername, Postfachtext …).
    fn suchen_und_sortieren(&self, rows: Vec<Conn>, now: i64, dir: Option<&directory::Directory>) -> Vec<Conn> {
        #[derive(PartialEq, Eq, PartialOrd, Ord)]
        enum Key {
            Zahl(i64),
            Ip(Option<std::net::IpAddr>),
            Text(String),
        }
        let f = self.filter.to_lowercase();
        let low = |t: &str| Key::Text(t.to_lowercase());
        let mut keyed: Vec<(Key, Conn)> = rows
            .into_iter()
            .filter(|c| {
                f.is_empty()
                    || c.user_full.to_lowercase().contains(&f)
                    || c.user.to_lowercase().contains(&f)
                    || c.ip.contains(&f)
                    || self.host(&c.ip).to_lowercase().contains(&f)
                    // auch nach Postfach suchen: wer greift auf „Beratungsstelle“ zu?
                    || postfaecher(c, dir).iter().any(|p| p.1.to_lowercase().contains(&f))
            })
            .map(|c| {
                let k = match self.sort_col {
                    0 => Key::Zahl(match self.state(&c, now) {
                        State::Active => 0,
                        State::Recent => 1,
                        State::Idle => 2,
                    }),
                    1 => Key::Text(c.kind.label().to_string()),
                    2 => low(&c.user),
                    3 => Key::Ip(c.ip.parse().ok()),
                    4 => low(&self.host(&c.ip)),
                    5 => Key::Text(land_text(&c)),
                    6 | 7 => Key::Zahl(c.last_seen),
                    8 => low(&c.software),
                    9 => low(&c.mode),
                    10 => low(&c.protocol),
                    11 => Key::Zahl(c.hits as i64),
                    _ => low(&postfach_text(&c, dir)),
                };
                (k, c)
            })
            .collect();
        keyed.sort_by(|(ka, a), (kb, b)| {
            let o = ka.cmp(kb);
            let o = if self.sort_desc { o.reverse() } else { o };
            // Bei Gleichstand: zuletzt aktive zuerst
            o.then(b.last_seen.cmp(&a.last_seen))
        });
        keyed.into_iter().map(|(_, c)| c).collect()
    }

    fn host(&self, ip: &str) -> String {
        self.dns.name(ip).unwrap_or_default()
    }

    /// Exportiert die aktuell angezeigten Zeilen als CSV in den Dokumente-Ordner.
    fn export(&mut self, rows: &[Conn], alerts: &[Alert], now: i64) {
        let header = if sprache::en() {
            [
                "Status", "Type", "User", "User (full)", "IP address", "Computer", "Country", "Last active",
                "First seen", "Client", "Version", "Mode", "Protocol", "Requests", "Alert", "Mailboxes",
            ]
        } else {
            [
                "Status", "Typ", "Benutzer", "Benutzer (vollständig)", "IP-Adresse", "Rechner", "Land", "Zuletzt aktiv",
                "Erstmals gesehen", "Client", "Version", "Modus", "Protokoll", "Anfragen", "Hinweis", "Postfächer",
            ]
        };
        let dir = self.shared.lock().unwrap_or_else(|p| p.into_inner()).directory.clone();
        let data: Vec<Vec<String>> = rows
            .iter()
            .map(|c| {
                let hint: Vec<&str> = alerts
                    .iter()
                    .filter(|a| a.user.as_deref() == Some(c.user.to_lowercase().as_str()))
                    .map(|a| a.text.as_str())
                    .collect();
                vec![
                    state_label(&self.state(c, now)).into(),
                    c.kind.label().into(),
                    c.user.clone(),
                    c.user_full.clone(),
                    c.ip.clone(),
                    self.host(&c.ip),
                    c.country.as_ref().map(|cc| format!("{} {}", cc.code, cc.name())).unwrap_or_else(|| land_text(c)),
                    local_time(c.last_seen),
                    local_time(c.first_seen),
                    c.software.clone(),
                    c.version.clone(),
                    c.mode.clone(),
                    c.protocol.clone(),
                    c.hits.to_string(),
                    hint.join(" | "),
                    postfaecher(c, dir.as_deref())
                        .iter()
                        .map(|(_, n, t, e)| match (e, *t) {
                            (Some(true), _) => tf!("{n} (eigenes)", "{n} (own)"),
                            (_, "") => n.clone(),
                            (_, t) => format!("{n} ({t})"),
                        })
                        .collect::<Vec<_>>()
                        .join(" | "),
                ]
            })
            .collect();
        let stamp = time::OffsetDateTime::from_unix_timestamp(now)
            .ok()
            .and_then(|u| {
                let off = time::UtcOffset::local_offset_at(u).unwrap_or(time::UtcOffset::UTC);
                u.to_offset(off)
                    .format(time::macros::format_description!("[year]-[month]-[day]_[hour]-[minute]-[second]"))
                    .ok()
            })
            .unwrap_or_else(|| now.to_string());
        let path = export::target_dir().join(tf!("Exchange-Verbindungen_{stamp}.csv", "Exchange-Connections_{stamp}.csv"));
        self.export_msg = Some(match export::write_new(&path, &export::to_csv(&header, &data)) {
            Ok(()) => (tf!("{} Zeilen exportiert: {}", "{} rows exported: {}", data.len(), path.display()), Some(path)),
            Err(e) => (tf!("Export fehlgeschlagen: {e}", "Export failed: {e}"), None),
        });
    }

    /// Detailansicht eines Benutzers (alle Typen, IPs und Geräte der letzten 24 h).
    fn detail_window(&mut self, ctx: &egui::Context, now: i64) {
        let Some(user) = self.detail.clone() else { return };
        let (mut conns, fails, alerts, dir) = {
            let s = self.shared.lock().unwrap_or_else(|p| p.into_inner());
            let conns: Vec<Conn> = s.model.conns.values().filter(|c| c.user.to_lowercase() == user).cloned().collect();
            let alerts: Vec<String> =
                s.alerts.iter().filter(|a| a.user.as_deref() == Some(user.as_str())).map(|a| a.text.clone()).collect();
            (conns, s.failures.user_count(&user), alerts, s.directory.clone())
        };
        // Postfächer über alle Verbindungen des Benutzers zusammenfassen
        let mut pf: Vec<(String, &'static str, String, Option<bool>, i64, u64, String)> = Vec::new();
        for c in &conns {
            for (m, name, typ, eigen) in postfaecher(c, dir.as_deref()) {
                let mail = dir.as_deref().and_then(|d| d.get(&m.guid)).map(|i| i.mail.clone()).unwrap_or_default();
                match pf.iter_mut().find(|p| p.0 == name && p.2 == mail) {
                    Some(p) => {
                        p.4 = p.4.max(m.last_seen);
                        p.5 = p.5.saturating_add(m.hits);
                        if !p.6.split(", ").any(|x| x == c.ip) {
                            p.6.push_str(&format!(", {}", c.ip));
                        }
                    }
                    None => pf.push((name, typ, mail, eigen, m.last_seen, m.hits, c.ip.clone())),
                }
            }
        }
        // eigenes zuerst, dann zuletzt genutzte
        pf.sort_by(|a, b| (b.3 == Some(true)).cmp(&(a.3 == Some(true))).then(b.4.cmp(&a.4)));
        conns.sort_by(|a, b| b.last_seen.cmp(&a.last_seen));
        let user_full = conns.first().map(|c| c.user_full.clone()).unwrap_or_default();
        // Anzeigename aus dem eigenen Postfach (AD), sonst der Kurzname
        let anzeige = pf.iter().find(|p| p.3 == Some(true)).map(|p| p.0.clone()).unwrap_or_else(|| user.clone());
        let fremd = pf.iter().filter(|p| p.3 == Some(false)).count();
        let mut zu = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        egui::Window::new("Details")
            .id(egui::Id::unique("detail_fenster"))
            .title_bar(false)
            .resizable(false)
            .collapsible(false)
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .frame(Frame::window(&ctx.global_style()).inner_margin(Margin::same(20)))
            .show(ctx, |ui| {
                ui.set_width(720.0);
                // ---------- Kopf: wer ----------
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(RichText::new(&anzeige).size(20.0).strong());
                        ui.label(RichText::new(&user_full).color(f().grau));
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                        if ui.button(t("Schließen", "Close")).on_hover_text("Esc").clicked() {
                            zu = true;
                        }
                    });
                });
                ui.add_space(12.0);
                // ---------- Kennzahlen ----------
                ui.columns(3, |c| {
                    kennzahl(&mut c[0], conns.len(), if conns.len() == 1 { t("Verbindung (24 h)", "connection (24 h)") } else { t("Verbindungen (24 h)", "connections (24 h)") }, f().akzent);
                    kennzahl(&mut c[1], fremd, if fremd == 1 { t("fremdes Postfach", "other mailbox") } else { t("fremde Postfächer", "other mailboxes") }, f().akzent);
                    kennzahl(&mut c[2], fails, t("Fehlanmeldungen (60 min)", "failed sign-ins (60 min)"), if fails > 0 { f().rot_text } else { f().grau });
                });
                // ---------- Hinweise (nur wenn vorhanden) ----------
                if !alerts.is_empty() {
                    ui.add_space(10.0);
                    Frame::new()
                        .fill(f().rot.gamma_multiply(0.10))
                        .stroke(Stroke::new(1.0, f().rot.gamma_multiply(0.5)))
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(Margin::same(12))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            for a in &alerts {
                                ui.add(egui::Label::new(RichText::new(a).color(f().rot_text)).wrap());
                            }
                        });
                }
                let hoehe = (ctx.content_rect().height() - 320.0).max(160.0);
                egui::ScrollArea::vertical().max_height(hoehe).min_scrolled_height(hoehe).auto_shrink([false, true]).show(ui, |ui| {
                    // ---------- Verbindungen: eine Zeile je Gerät ----------
                    abschnitt(ui, t("VERBINDUNGEN", "CONNECTIONS"));
                    liste(ui, conns.len(), |ui, i| {
                        let c = &conns[i];
                        let st = self.state(c, now);
                        let (farbe, text_farbe) = match st {
                            State::Active => (f().gruen, f().gruen_text),
                            State::Recent => (f().orange, f().orange_text),
                            State::Idle => (f().grau, f().grau),
                        };
                        let client = if c.kind == Kind::Owa { browser_name(&c.software) } else { c.software.clone() };
                        let mut titel = format!("{} · {}", c.kind.label(), client);
                        if !c.version.is_empty() && c.kind != Kind::Owa {
                            titel.push_str(&format!(" {}", c.version));
                        }
                        if !c.mode.is_empty() {
                            titel.push_str(&format!(" ({})", c.mode));
                        }
                        let host = self.host(&c.ip);
                        let land = c.country.as_ref().map(|cc| cc.name().to_string()).unwrap_or_else(|| land_text(c));
                        let fremdes_land = !model::via_microsoft_cloud(c) && c.country.as_ref().is_some_and(|cc| !self.allowed.contains(&cc.code));
                        titelzeile(ui, RichText::new(ago(now - c.last_seen)).color(text_farbe), |ui| {
                            dot(ui, farbe, st != State::Idle);
                            // gekürzter Text zeigt beim Überfahren selbst den vollen Titel
                            ui.add(egui::Label::new(RichText::new(titel).strong()).truncate());
                        });
                        ui.horizontal_wrapped(|ui| {
                            ui.add_space(20.0);
                            ui.spacing_mut().item_spacing.x = 4.0;
                            let grau = |t: String| RichText::new(t).color(f().grau);
                            ui.label(grau(c.ip.clone()));
                            if !host.is_empty() {
                                ui.label(grau(format!("· {}", dns::short(&host)))).on_hover_text(&host);
                            }
                            ui.label(if fremdes_land { RichText::new(format!("· {land}")).color(f().rot_text).strong() } else { grau(format!("· {land}")) });
                            ui.label(grau(tf!("· seit {}", "· since {}", local_time(c.first_seen))));
                            ui.label(grau(format!("· {} {}", c.hits, if c.hits == 1 { t("Anfrage", "request") } else { t("Anfragen", "requests") })));
                        });
                    });
                    // ---------- Postfächer ----------
                    if !pf.is_empty() {
                        abschnitt(ui, t("GEÖFFNETE POSTFÄCHER (OUTLOOK, EWS)", "OPENED MAILBOXES (OUTLOOK, EWS)"));
                        liste(ui, pf.len(), |ui, i| {
                            let (name, typ, mail, eigen, last, hits, ips) = &pf[i];
                            let eigen = *eigen == Some(true);
                            let art = if eigen { t("eigenes Postfach", "own mailbox") } else if typ.is_empty() { t("fremd", "other") } else { typ };
                            titelzeile(ui, RichText::new(art).color(if eigen { f().grau } else { f().akzent }), |ui| {
                                ui.add(egui::Label::new(RichText::new(name).strong()).truncate());
                            });
                            let mut zeile = Vec::new();
                            if !mail.is_empty() {
                                zeile.push(mail.clone());
                            }
                            zeile.push(tf!("zuletzt {}", "last {}", ago(now - last)));
                            zeile.push(format!("{hits} {}", if *hits == 1 { t("Anfrage", "request") } else { t("Anfragen", "requests") }));
                            zeile.push(tf!("von {ips}", "from {ips}"));
                            ui.add(egui::Label::new(RichText::new(zeile.join(" · ")).color(f().grau)).wrap());
                        });
                        if dir.is_none() {
                            ui.add_space(4.0);
                            ui.label(RichText::new(t("Ohne Verbindung zum Active Directory sind nur die Postfach-GUIDs bekannt.", "Without a connection to Active Directory only the mailbox GUIDs are known.")).color(f().grau));
                        }
                    }
                });
            });
        if zu {
            self.detail = None;
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui) {
        IST_DUNKEL.store(ui.ctx().theme() == egui::Theme::Dark, std::sync::atomic::Ordering::Relaxed);
        let now = now();
        let (neu, errors, files, last_poll, stats, no_header, alerts, geo_status, dir, dir_status) = {
            let s = self.shared.lock().unwrap_or_else(|p| p.into_inner());
            let dir = s.directory.clone();
            let schluessel = ListenSchluessel {
                stand: s.stand,
                takt: now / 30,
                verzeichnis: dir.as_ref().map_or(0, |d| Arc::as_ptr(d) as usize),
                filter: self.filter.clone(),
                sort: (self.sort_col, self.sort_desc),
                typen: [self.show_outlook, self.show_owa, self.show_mobile, self.show_ews],
                hide_system: self.hide_system,
                show_old: self.show_old,
                aktiv_min: (self.active_min, self.mobile_active_min),
            };
            let neu = self.liste.as_ref().is_none_or(|l| l.schluessel != schluessel);
            // Kachelzahlen unabhängig vom Typ-Filter und der Suche, damit man jederzeit wechseln kann
            let mut kacheln = (std::collections::HashSet::new(), 0usize, 0usize, 0usize, 0usize);
            for c in s.model.conns.values().filter(|c| neu && self.state(c, now) == State::Active && !(self.hide_system && is_system(c))) {
                kacheln.0.insert(c.user.to_lowercase());
                match c.kind {
                    Kind::Outlook => kacheln.1 += 1,
                    Kind::Owa => kacheln.2 += 1,
                    Kind::Mobile => kacheln.3 += 1,
                    Kind::Ews => kacheln.4 += 1,
                }
            }
            // Unter der Sperre nur die billigen Filter und die Kopie – Suche und Sortierung danach,
            // damit der Lesethread nicht auf die Oberfläche warten muss
            let rows: Vec<Conn> = s
                .model
                .conns
                .values()
                .filter(|_| neu)
                .filter(|c| match c.kind {
                    Kind::Outlook => self.show_outlook,
                    Kind::Owa => self.show_owa,
                    Kind::Mobile => self.show_mobile,
                    Kind::Ews => self.show_ews,
                })
                .filter(|c| !self.hide_system || !is_system(c))
                .filter(|c| self.show_old || now - c.last_seen <= RECENT_SECS.max(self.active_secs(c.kind) * 2))
                .cloned()
                .collect();
            let geo_status = (geo::status_kurz(s.geo.as_deref()), geo::status_line(s.geo.as_deref(), now));
            let kacheln = (kacheln.0.len(), kacheln.1, kacheln.2, kacheln.3, kacheln.4);
            let neu = neu.then_some((schluessel, rows, kacheln));
            (neu, s.errors.clone(), s.files, s.last_poll, s.stats, s.no_header, s.alerts.clone(), geo_status, dir, s.dir_stand.text())
        };
        // Suche und Sortierung nur, wenn sich Daten oder Ansicht geändert haben (sonst aus dem Zwischenspeicher)
        if let Some((schluessel, rows, kacheln)) = neu {
            let rows = Arc::new(self.suchen_und_sortieren(rows, now, dir.as_deref()));
            self.liste = Some(ListenCache { schluessel, rows, kacheln });
        }
        let Some(liste) = &self.liste else { return };
        let rows = liste.rows.clone();
        // Personen über alle Zugriffsarten (Kurzname) und Verbindungen je Typ
        let (active_users, n_outlook, n_owa, n_mobile, n_ews) = liste.kacheln;

        let flagged: std::collections::HashSet<&str> = alerts.iter().filter_map(|a| a.user.as_deref()).collect();
        let red = f().rot_text;
        let green = f().gruen;
        let amber = f().orange;
        let grey = f().grau;

        // ---------- Seitenleiste: Filter, Export, Ersteller ----------
        egui::Panel::left("nav")
            .exact_size(250.0)
            .resizable(false)
            .frame(Frame::new().fill(f().seitenleiste).inner_margin(Margin::symmetric(16, 20)))
            .show(ui, |ui| {
                ui.set_max_width(250.0 - 32.0);
                // Fußbereich (Status, Version) bekommt einen eigenen Platz unten – so überdeckt er
                // bei kleinem Fenster nie die Knöpfe; der obere Teil scrollt dann.
                egui::Panel::bottom("nav_fuss").frame(Frame::new().inner_margin(Margin { top: 10, ..Default::default() })).show(ui, |ui| {
                    // Zusatzansicht bewusst unauffällig als kleiner Link – aber immer sichtbar
                    for (ziel, link, tipp) in [
                        (Ansicht::Verbindungen, t("« Verbindungen", "« Connections"), t("Zurück zur Hauptansicht", "Back to the main view")),
                        (
                            Ansicht::Fehler,
                            t("Fehlanmeldungen »", "Failed sign-ins »"),
                            t("Alle fehlgeschlagenen Anmeldungen der letzten 24 h je Benutzer und IP", "All failed sign-ins of the last 24 h per user and IP"),
                        ),
                        (
                            Ansicht::Smtp,
                            t("SMTP-Einlieferung »", "SMTP submission »"),
                            t("Geräte und Programme, die per SMTP Mails einliefern (z. B. Kopierer)", "Devices and programs submitting mail via SMTP (e.g. copiers)"),
                        ),
                    ] {
                        if ziel != self.ansicht && ui.link(RichText::new(link).size(12.0)).on_hover_text(tipp).clicked() {
                            self.ansicht = ziel;
                        }
                    }
                    ui.add_space(6.0);
                    // je eine kurze Zeile, Einzelheiten beim Überfahren
                    let zeile = |ui: &mut egui::Ui, (kurz, lang): &(String, String)| {
                        ui.add(egui::Label::new(RichText::new(kurz).size(11.0).color(f().grau)).truncate()).on_hover_text(lang);
                    };
                    if !dir_status.0.is_empty() {
                        zeile(ui, &dir_status);
                    }
                    zeile(ui, &geo_status);
                    ui.add_space(4.0);
                    // Urheberangabe wie in sigadmin: eine Zeile, klein
                    ui.label(RichText::new(format!("v{} · Christian Strunk", env!("CARGO_PKG_VERSION"))).size(11.0).color(f().grau));
                });
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    // etwas engere Zeilenabstände als im Hauptbereich (Bildlauf nur noch bei sehr kleinen Fenstern)
                    ui.spacing_mut().item_spacing.y = 6.0;
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Exchange-Monitor").size(22.0).strong());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if zahnrad(ui).on_hover_text(t("Einstellungen", "Settings")).clicked() {
                                self.einst_edit = Some(EinstEdit::aus(&self.einst, &self.dirs, &self.tracking_dir));
                            }
                        });
                    });
                    ui.label(RichText::new(t("Verbindungen live", "Live connections")).color(f().grau));
                    ui.add_space(8.0);

                    // Filter und Export gelten nur für die Verbindungen
                    if self.ansicht == Ansicht::Verbindungen {
                        abschnitt(ui, t("ANZEIGEN", "SHOW"));
                        // zweispaltig, damit die Leiste auch bei normaler Bildschirmhöhe ohne Scrollen passt
                        egui::Grid::new("typen").num_columns(2).spacing([24.0, 6.0]).show(ui, |ui| {
                            ui.checkbox(&mut self.show_outlook, "Outlook");
                            ui.checkbox(&mut self.show_owa, "OWA");
                            ui.end_row();
                            ui.checkbox(&mut self.show_mobile, t("Handy", "Mobile"));
                            ui.checkbox(&mut self.show_ews, "EWS").on_hover_text(t(
                                "Exchange Web Services: Mac-Outlook, Apple Mail, Programme, Skripte.\nNebenzugriffe von Office unter Windows werden nicht als eigene Zeile gezeigt.",
                                "Exchange Web Services: Outlook for Mac, Apple Mail, programs, scripts.\nBackground access by Office on Windows is not shown as a separate row.",
                            ));
                            ui.end_row();
                        });

                        abschnitt(ui, t("AKTIV, WENN ZULETZT VOR", "ACTIVE IF LAST SEEN WITHIN"));
                        ui.spacing_mut().slider_width = 120.0;
                        ui.label("Outlook / OWA");
                        ui.add(egui::Slider::new(&mut self.active_min, 1..=30).suffix(" min"));
                        ui.label(t("Handy", "Mobile"));
                        ui.add(egui::Slider::new(&mut self.mobile_active_min, 5..=120).suffix(" min"));

                        abschnitt(ui, t("OPTIONEN", "OPTIONS"));
                        ui.checkbox(&mut self.hide_system, t("Systemzugriffe ausblenden", "Hide system access")).on_hover_text(t(
                            "Exchange-Überwachung (HealthMailbox), Systemkonten, Zugriffe vom Server selbst und Outlook-Einträge anderer Programme",
                            "Exchange monitoring (HealthMailbox), system accounts, access from the server itself and Outlook entries of other programs",
                        ));
                        ui.checkbox(&mut self.show_old, t("Ältere anzeigen (bis 24 h)", "Show older (up to 24 h)"));
                        if ui
                            .button(tf!("Erlaubte Länder ({}) …", "Allowed countries ({}) …", self.allowed.len()))
                            .on_hover_text(t("Anmeldungen aus anderen Ländern erzeugen einen Hinweis", "Sign-ins from other countries raise an alert"))
                            .clicked()
                        {
                            self.laender_edit = self.allowed.clone();
                            self.laender_suche.clear();
                            self.laender_msg = None;
                            self.laender_open = true;
                        }

                        ui.add_space(14.0);
                        if knopf(ui, t("CSV exportieren", "Export CSV")) {
                            self.export(&rows, &alerts, now);
                        }
                        if let Some((msg, path)) = self.export_msg.clone() {
                            ui.label(RichText::new(msg).small().color(f().grau));
                            ui.horizontal(|ui| {
                                if let Some(p) = path {
                                    if ui.small_button(t("Ordner öffnen", "Open folder")).clicked() {
                                        open_in_explorer(&p);
                                    }
                                }
                                if ui.small_button(t("Ausblenden", "Dismiss")).clicked() {
                                    self.export_msg = None;
                                }
                            });
                        }
                    }

                });
            });

        // ---------- Statuszeile ----------
        egui::Panel::bottom("bottom")
            .frame(Frame::new().fill(f().hintergrund).inner_margin(Margin::symmetric(24, 6)))
            .show(ui, |ui| {
                // Eine kurze Zeile; Pfade und Hinweise beim Überfahren
                let dirs: Vec<String> = self.dirs.iter().map(|d| d.display().to_string()).collect();
                let mut text = tf!(
                    "{} Logordner  ·  {} Dateien  ·  {} Zeilen gelesen, {} erkannt",
                    "{} log folders  ·  {} files  ·  {} lines read, {} recognized",
                    dirs.len(),
                    tausend(files as u64),
                    tausend(stats.lines as u64),
                    tausend(stats.events as u64),
                );
                if no_header > 0 {
                    text.push_str(&tf!("  ·  {no_header} ohne Kopfzeile", "  ·  {no_header} without header"));
                }
                let tipp = tf!(
                    "Gelesene Logordner:\n{}\n\nLogs werden von Exchange verzögert geschrieben.\nSoftware/Version sind Angaben des Clients.",
                    "Log folders read:\n{}\n\nExchange writes its logs with a delay.\nSoftware/version are reported by the client.",
                    dirs.join("\n")
                );
                ui.add(egui::Label::new(RichText::new(text).size(10.5).color(f().grau)).truncate()).on_hover_text(tipp);
            });

        // ---------- Hauptbereich ----------
        egui::CentralPanel::default_margins().frame(Frame::new().fill(f().hintergrund).inner_margin(Margin::same(24))).show(ui, |ui| {
            if self.ansicht == Ansicht::Smtp {
                self.smtp_view(ui, now, dir.as_deref());
                return;
            }
            if self.ansicht == Ansicht::Fehler {
                self.fehler_view(ui, now);
                return;
            }
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.heading(RichText::new(t("Verbindungen", "Connections")).strong());
                    ui.label(
                        RichText::new(tf!(
                            "Live aus den Exchange-Logs  ·  letzte Prüfung {}",
                            "Live from the Exchange logs  ·  last check {}",
                            if last_poll > 0 { local_time(last_poll) } else { "–".into() }
                        ))
                        .color(f().grau),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let such_id = ui.make_persistent_id("suche");
                    if ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::F)) {
                        ui.memory_mut(|m| m.request_focus(such_id));
                    }
                    ui.add(
                        egui::TextEdit::singleline(&mut self.filter)
                            .id(such_id)
                            .hint_text(t("Suchen: Benutzer, IP, Rechner oder Postfach (Strg+F)", "Search: user, IP, computer or mailbox (Ctrl+F)"))
                            .desired_width(260.0)
                            .margin(Margin::symmetric(10, 6)),
                    );
                });
            });
            ui.add_space(10.0);

            // Kacheln
            // 6 Kacheln in einer Reihe; bei schmalem Fenster 2×3 bzw. 3×2 statt abgeschnitten
            let breit = ui.available_width();
            let je_reihe = [6.0, 3.0, 2.0].into_iter().find(|n| (breit - (n - 1.0) * 10.0) / n >= 165.0).unwrap_or(2.0);
            let w = ((breit - (je_reihe - 1.0) * 10.0) / je_reihe).floor();
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(10.0, 10.0);
                // Klick auf eine Typ-Kachel filtert nach diesem Typ, erneuter Klick zeigt wieder alle
                let aktuell = [self.show_outlook, self.show_owa, self.show_mobile, self.show_ews];
                let alle = aktuell.iter().all(|x| *x);
                let mut neu = None;
                if kachel(ui, w, active_users, t("aktive Benutzer", "active users"), f().gruen, Some(false), t("Klicken: alle Typen anzeigen", "Click: show all types")) && !alle {
                    neu = Some([true; 4]);
                }
                for (i, (n, text)) in [
                    (n_outlook, t("Outlook aktiv", "Outlook active")),
                    (n_owa, t("OWA aktiv", "OWA active")),
                    (n_mobile, t("Handy aktiv", "Mobile active")),
                    (n_ews, t("EWS aktiv", "EWS active")),
                ].into_iter().enumerate() {
                    // nur dieser Typ gewählt?
                    let mut einzeln = [false; 4];
                    einzeln[i] = true;
                    let nur = aktuell == einzeln;
                    let tipp = if nur { t("Klicken: wieder alle anzeigen", "Click: show all again") } else { t("Klicken: nur diesen Typ anzeigen", "Click: show only this type") };
                    if kachel(ui, w, n, text, f().akzent, Some(nur), tipp) {
                        neu = Some(if nur { [true; 4] } else { einzeln });
                    }
                }
                let offen = alerts.iter().filter(|a| !self.quittiert.contains(&a.text)).count();
                kachel(ui, w, offen, t("Hinweise", "Alerts"), f().rot, None, "");
                if let Some([o, ow, m, e]) = neu {
                    (self.show_outlook, self.show_owa, self.show_mobile, self.show_ews) = (o, ow, m, e);
                }
            });
            ui.add_space(10.0);

            for e in &errors {
                Frame::new()
                    .fill(f().rot.gamma_multiply(0.12))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new(tf!("Fehler: {e}", "Error: {e}")).color(f().rot_text));
                    });
                ui.add_space(6.0);
            }

            // Neue Hinweise melden (Taskleiste blinkt) – nicht in der ersten Einleserunde
            if last_poll > 0 {
                let jetzt: std::collections::HashSet<String> = alerts.iter().map(|a| a.text.clone()).collect();
                if let Some(alt) = &self.gemeldet {
                    if self.einst.melden && jetzt.iter().any(|t| !alt.contains(t) && !self.quittiert.contains(t)) {
                        self.aufmerksamkeit = true;
                    }
                }
                self.gemeldet = Some(jetzt);
            }
            // quittierte ausblenden (erscheinen wieder, wenn sich der Text ändert, z. B. mehr Fehlversuche)
            let n_quitt = alerts.iter().filter(|a| self.quittiert.contains(&a.text)).count();
            let alerts: Vec<model::Alert> = alerts.iter().filter(|a| self.zeige_quittiert || !self.quittiert.contains(&a.text)).cloned().collect();
            if n_quitt > 0 && alerts.is_empty() {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(tf!("{n_quitt} quittierte Hinweise", "{n_quitt} acknowledged alerts")).size(12.0).color(f().grau));
                    if ui.link(RichText::new(t("einblenden", "show")).size(12.0)).clicked() {
                        self.zeige_quittiert = true;
                    }
                });
                ui.add_space(6.0);
            }
            if !alerts.is_empty() {
                Frame::new()
                    .fill(f().rot.gamma_multiply(0.08))
                    .stroke(Stroke::new(1.0, f().rot.gamma_multiply(0.35)))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(Margin::symmetric(14, 10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        egui::CollapsingHeader::new(RichText::new(tf!("Hinweise ({})", "Alerts ({})", alerts.len())).color(f().rot_text).strong())
                            .id_salt("alerts")
                            .default_open(true)
                            .show(ui, |ui| {
                                // volle Kartenbreite (sonst schrumpft die Liste auf ihren Inhalt)
                                egui::ScrollArea::vertical().max_height(90.0).auto_shrink([false, true]).show(ui, |ui| {
                                    for a in alerts.iter().take(50) {
                                        let q = self.quittiert.contains(&a.text);
                                        ui.horizontal(|ui| {
                                            let knopf = if q { t("wieder zeigen", "show again") } else { t("quittieren", "acknowledge") };
                                            let tipp = if q {
                                                t("Hinweis wieder normal anzeigen", "Show this alert normally again")
                                            } else {
                                                t("Bis zum Neustart ausblenden – erscheint wieder, wenn er sich ändert", "Hide until restart – reappears if it changes")
                                            };
                                            if ui.add(egui::Button::new(RichText::new(knopf).size(11.0)).small()).on_hover_text(tipp).clicked() {
                                                if q {
                                                    self.quittiert.remove(&a.text);
                                                } else {
                                                    self.quittiert.insert(a.text.clone());
                                                }
                                            }
                                            let farbe = if q { f().grau } else { f().rot_text };
                                            let r = ui.add(egui::Label::new(RichText::new(&a.text).color(farbe)).sense(egui::Sense::click()));
                                            if let Some(u) = &a.user {
                                                if r.on_hover_text(t("Doppelklick: Details", "Double-click: details")).double_clicked() {
                                                    self.detail = Some(u.clone());
                                                }
                                            }
                                        });
                                    }
                                    if n_quitt > 0 {
                                        let text = if self.zeige_quittiert {
                                            t("quittierte ausblenden", "hide acknowledged").to_string()
                                        } else {
                                            tf!("{n_quitt} quittierte einblenden", "show {n_quitt} acknowledged")
                                        };
                                        if ui.link(RichText::new(text).size(11.0)).clicked() {
                                            self.zeige_quittiert = !self.zeige_quittiert;
                                        }
                                    }
                                });
                            });
                    });
                ui.add_space(10.0);
            }

            if rows.is_empty() {
                karte(ui, 24, |ui| {
                    ui.vertical_centered(|ui| ui.label(RichText::new(t("Keine Verbindungen im gewählten Zeitraum.", "No connections in the selected period.")).color(f().grau)));
                });
                return;
            }
            let active_bg = f().gruen.gamma_multiply(f().tint_aktiv);
            let recent_bg = f().orange.gamma_multiply(f().tint_kuerzlich);
            karte(ui, 8, |ui| {
            // Nur Scrollleiste/Mausrad – Ziehen würde Klick und Doppelklick der Zeilen abfangen
            egui::ScrollArea::horizontal()
                .id_salt("tabelle_h")
                .scroll_source(egui::containers::scroll_area::ScrollSource { drag: egui::containers::scroll_area::DragScroll::Never, ..Default::default() })
                .show(ui, |ui| {
            let visible: Vec<usize> = (0..HEADERS.len()).filter(|i| !self.hidden_cols[*i]).collect();
            let mut tb = TableBuilder::new(ui)
                // feste ID: das Spaltenmenü bleibt beim Umschalten offen; ändert sich die Spaltenzahl,
                // setzt egui_extras die gespeicherten Breiten selbst zurück
                .id_salt("tabelle")
                .sense(egui::Sense::click())
                // Streifen zeichnen wir selbst (eine Fläche je Zeile), sonst überdecken sie die Statustönung
                .striped(false)
                .resizable(true)
                .cell_layout(egui::Layout::left_to_right(egui::Align::Center));
            for (n, &i) in visible.iter().enumerate() {
                tb = tb.column(if n + 1 == visible.len() { Column::remainder().at_least(70.0) } else { col_spec(i) });
            }
            let mut spalten_geaendert = false;
            tb
                .header(30.0, |mut h| {
                    for &i in &visible {
                        let name = kopf(i);
                        h.col(|ui| {
                            let active = self.sort_col == i;
                            let resp = ui.add(
                                egui::Button::selectable(active, RichText::new(name).strong().color(if active { f().akzent } else { f().grau })).frame(false),
                            );
                            if active {
                                // Sortierpfeil zeichnen (unabhängig von Schriftarten)
                                let (r, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
                                let c = r.center();
                                let (tip, base) = if self.sort_desc { (4.0, -4.0) } else { (-4.0, 4.0) };
                                ui.painter().add(egui::Shape::convex_polygon(
                                    vec![egui::pos2(c.x - 4.0, c.y + base), egui::pos2(c.x + 4.0, c.y + base), egui::pos2(c.x, c.y + tip)],
                                    f().akzent,
                                    egui::Stroke::NONE,
                                ));
                            }
                            let resp = resp.on_hover_text(t("Klicken zum Sortieren · Rechtsklick: Spalten auswählen", "Click to sort · right-click: choose columns"));
                            // Menü bleibt offen, bis man daneben klickt (mehrere Spalten nacheinander)
                            egui::Popup::context_menu(&resp)
                                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                                .show(|ui| {
                                    if spalten_menu(ui, &mut self.hidden_cols) {
                                        spalten_geaendert = true;
                                    }
                                });
                            if resp.clicked() {
                                if active {
                                    self.sort_desc = !self.sort_desc;
                                } else {
                                    self.sort_col = i;
                                    self.sort_desc = DESC_FIRST.contains(&i);
                                }
                            }
                        });
                    }
                })
                .body(|mut body| {
                    let sicht = body.ui_mut().clip_rect();
                    let streifen = body.ui_mut().visuals().faint_bg_color;
                    body.rows(28.0, rows.len(), |mut row| {
                        let c = &rows[row.index()];
                        let st = self.state(c, now);
                        let ungerade = row.index() % 2 == 1;
                        let (bg, color, label) = match st {
                            State::Active => (Some(active_bg), green, t("aktiv", "active")),
                            State::Recent => (Some(recent_bg), amber, t("kürzlich", "recent")),
                            State::Idle => (ungerade.then_some(streifen), grey, t("inaktiv", "idle")),
                        };
                        // Punkt in Signalfarbe, Beschriftung in der dunkleren Textvariante (Kontrast)
                        let text_color = match st {
                            State::Active => f().gruen_text,
                            State::Recent => f().orange_text,
                            State::Idle => f().grau,
                        };
                        let strong = st == State::Active;
                        let host = self.host(&c.ip);
                        let is_flagged = flagged.contains(c.user.to_lowercase().as_str());
                        let cloud = model::via_microsoft_cloud(c);
                        let foreign = !cloud && c.country.as_ref().is_some_and(|cc| !self.allowed.contains(&cc.code));
                        let cells: [String; 12] = [
                            c.kind.label().to_string(),
                            c.user.clone(),
                            c.ip.clone(),
                            dns::short(&host).to_string(),
                            land_text(c),
                            ago(now - c.last_seen),
                            local_time(c.last_seen),
                            if c.version.is_empty() { c.software.clone() } else { format!("{} {}", c.software, c.version) },
                            c.mode.clone(),
                            c.protocol.clone(),
                            c.hits.to_string(),
                            postfach_text(c, dir.as_deref()),
                        ];
                        // Tönung hinter dem Text: in der ersten Zelle einen Platzhalter anlegen und nach der
                        // Zeile mit einer einzigen Fläche über die ganze Zeile füllen (keine Kästchen/Überlappung)
                        let mut flaeche: Option<(egui::Painter, egui::layers::ShapeIdx)> = None;
                        // Hover-Hervorhebung ebenfalls in der Zeilenfläche (egui_extras würde je Zelle zeichnen)
                        row.set_hovered(false);
                        let mut paint = |ui: &mut egui::Ui| {
                            if flaeche.is_none() {
                                flaeche = Some((ui.painter().clone(), ui.painter().add(egui::Shape::Noop)));
                            }
                        };
                        for &col in &visible {
                            if col == 0 {
                                row.col(|ui| {
                                    paint(ui);
                                    dot(ui, color, st != State::Idle);
                                    ui.add(egui::Label::new(RichText::new(label).color(text_color).strong()).selectable(false));
                                });
                                continue;
                            }
                            // i: Index in `cells` (Spalte col = i + 1)
                            let i = col - 1;
                            let leer = cells[i].is_empty();
                            let text = if leer { "–".to_string() } else if i == 7 && c.kind == Kind::Owa { browser_name(&cells[i]) } else { cells[i].clone() };
                            let (_, resp) = row.col(|ui| {
                                paint(ui);
                                let mut t = RichText::new(text);
                                if leer {
                                    t = t.color(f().grau);
                                }
                                if (i == 1 && is_flagged) || (i == 4 && foreign) {
                                    t = t.color(red).strong();
                                } else if strong {
                                    t = t.strong();
                                } else if st == State::Idle {
                                    t = t.color(grey);
                                }
                                // nicht markierbar, damit Klick/Doppelklick bei der Zeile ankommt
                                ui.add(egui::Label::new(t).truncate().selectable(false));
                            });
                            if i == 1 {
                                let hints: Vec<&str> = alerts
                                    .iter()
                                    .filter(|a| a.user.as_deref() == Some(c.user.to_lowercase().as_str()))
                                    .map(|a| a.text.as_str())
                                    .collect();
                                let mut tip = tf!("{}\nerstmals gesehen: {}", "{}\nfirst seen: {}", c.user_full, local_time(c.first_seen));
                                for h in hints {
                                    tip.push_str(&tf!("\nHinweis: {h}", "\nAlert: {h}"));
                                }
                                resp.on_hover_text(tip + t("\nDoppelklick: Details", "\nDouble-click: details"));
                            } else if i == 3 && !host.is_empty() {
                                resp.on_hover_text(&host);
                            } else if i == 11 && !c.mailboxes.is_empty() {
                                resp.on_hover_text(postfach_tipp(c, dir.as_deref(), now));
                            } else if i == 7 && !cells[i].is_empty() {
                                // vollständige Angabe des Clients (User-Agent) beim Überfahren
                                resp.on_hover_text(&cells[i]);
                            } else if i == 4 {
                                if let Some(cc) = &c.country {
                                    let note = if cloud {
                                        t(" – Microsoft-Cloud (Outlook-App), nicht der Standort des Benutzers", " – Microsoft cloud (Outlook app), not the user's location")
                                    } else if foreign {
                                        t(" – nicht in der Liste erlaubter Länder", " – not in the list of allowed countries")
                                    } else {
                                        ""
                                    };
                                    resp.on_hover_text(format!("{} ({}){note}", cc.name(), cc.code));
                                }
                            }
                        }
                        let r = row.response().rect;
                        let ueber = row.response().ctx.pointer_hover_pos().is_some_and(|pos| r.intersect(sicht).contains(pos));
                        let bg = if ueber { Some(bg.map_or(f().hover, |c| c.gamma_multiply(1.8))) } else { bg };
                        if let (Some(bg), Some((p, idx))) = (bg, flaeche) {
                            // auf den sichtbaren Tabellenbereich begrenzt (Scrollen, halb sichtbare Zeilen)
                            let clip = r.intersect(sicht);
                            let mut p = p;
                            p.set_clip_rect(clip);
                            p.set(idx, egui::Shape::rect_filled(r, 0.0, bg));
                        }
                        if row.response().double_clicked() {
                            self.detail = Some(c.user.to_lowercase());
                        }
                    });
                });
            if spalten_geaendert {
                spalten_speichern(&self.hidden_cols);
            }
            });
            });
        });
        self.detail_window(ui.ctx(), now);
        self.geo_window(ui.ctx());
        self.laender_window(ui.ctx());
        self.einstellungen_window(ui.ctx());
    }

    /// Auswahl der Länder, aus denen Anmeldungen als normal gelten.
    fn laender_window(&mut self, ctx: &egui::Context) {
        if !self.laender_open {
            return;
        }
        let mut open = true;
        let mut speichern = false;
        egui::Window::new(t("Erlaubte Länder", "Allowed countries"))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_size([420.0, 560.0])
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .show(ctx, |ui| {
                ui.label(RichText::new(t("Anmeldungen aus nicht angehakten Ländern erzeugen einen Hinweis.", "Sign-ins from unchecked countries raise an alert.")).color(f().grau));
                ui.add(
                    egui::TextEdit::singleline(&mut self.laender_suche)
                        .hint_text(t("Land oder Code suchen", "Search country or code"))
                        .desired_width(f32::INFINITY),
                );
                ui.horizontal(|ui| {
                    if ui.small_button("DACH + Benelux").clicked() {
                        self.laender_edit = geo::default_allowed();
                    }
                    if ui.small_button(t("Keine", "None")).clicked() {
                        self.laender_edit.clear();
                    }
                    ui.label(RichText::new(tf!("{} ausgewählt", "{} selected", self.laender_edit.len())).color(f().grau).small());
                });
                ui.separator();
                let q = self.laender_suche.to_lowercase();
                egui::ScrollArea::vertical().max_height(330.0).auto_shrink([false, false]).show(ui, |ui| {
                    // Angehakte zuerst, dann alphabetisch
                    // Name in der Oberflächensprache; gesucht wird in beiden
                    let mut liste: Vec<(&str, &str)> = laender::LAENDER
                        .iter()
                        .filter(|(c, de, en)| q.is_empty() || de.to_lowercase().contains(&q) || en.to_lowercase().contains(&q) || c.to_lowercase() == q)
                        .map(|(c, ..)| (*c, laender::name(c)))
                        .collect();
                    if sprache::en() {
                        liste.sort_by_key(|(_, n)| n.to_lowercase());
                    }
                    liste.sort_by_key(|(c, _)| !self.allowed.contains(*c)); // Reihenfolge springt beim Anhaken nicht
                    for (code, name) in liste {
                        let mut an = self.laender_edit.contains(code);
                        if ui.checkbox(&mut an, format!("{code}   {name}")).changed() {
                            if an {
                                self.laender_edit.insert(code.to_string());
                            } else {
                                self.laender_edit.remove(code);
                            }
                        }
                    }
                });
                ui.separator();
                if let Some((m, err)) = &self.laender_msg {
                    ui.label(RichText::new(m).color(if *err { f().rot } else { f().grau }).small());
                }
                if knopf(ui, t("Übernehmen und speichern", "Apply and save")) {
                    speichern = true;
                }
            });
        if speichern {
            let path = geo::allowed_path();
            match geo::save_allowed(&path, &self.laender_edit) {
                Ok(()) => {
                    self.allowed = self.laender_edit.clone();
                    self.shared.lock().unwrap_or_else(|p| p.into_inner()).allowed = self.allowed.clone();
                    self.laender_open = false;
                }
                Err(e) => {
                    self.laender_msg = Some((tf!("Speichern fehlgeschlagen ({}): {e}", "Saving failed ({}): {e}", path.display()), true));
                }
            }
        }
        if !open {
            self.laender_open = false;
        }
    }

    /// Fenster mit dem Ergebnis der GeoIP-Prüfung beim Start.
    fn geo_window(&mut self, ctx: &egui::Context) {
        let popup = self.shared.lock().unwrap_or_else(|p| p.into_inner()).geo_popup.clone();
        let Some((msg, error, busy)) = popup else { return };
        let mut close = false;
        egui::Window::new(t("GeoIP-Datenbank", "GeoIP database"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .default_width(560.0)
            .show(ctx, |ui| {
                if busy {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.strong(t("Bitte warten …", "Please wait …"));
                    });
                }
                let col = if error { f().rot_text } else { ui.visuals().text_color() };
                ui.label(RichText::new(&msg).color(col));
                ui.add_space(6.0);
                ui.label(RichText::new(geo::ATTRIBUTION).small());
                if !busy {
                    ui.add_space(6.0);
                    if ui.button("   OK   ").clicked() {
                        close = true;
                    }
                }
            });
        if close {
            self.shared.lock().unwrap_or_else(|p| p.into_inner()).geo_popup = None;
        }
    }
}

/// Lesbarer Browser aus dem User-Agent für OWA, z. B. "Edge 131 · Windows".
/// Unbekannte Kennungen werden unverändert angezeigt.
fn browser_name(ua: &str) -> String {
    let ver = |key: &str| {
        ua.find(key).map(|p| ua[p + key.len()..].chars().take_while(|c| c.is_ascii_digit()).collect::<String>())
    };
    let browser = if let Some(v) = ver("Edg/") {
        format!("Edge {v}")
    } else if let Some(v) = ver("OPR/") {
        format!("Opera {v}")
    } else if let Some(v) = ver("Firefox/") {
        format!("Firefox {v}")
    } else if let Some(v) = ver("Chrome/") {
        format!("Chrome {v}")
    } else if ua.contains("Safari/") {
        ver("Version/").map(|v| format!("Safari {v}")).unwrap_or_else(|| "Safari".into())
    } else {
        return ua.to_string();
    };
    let browser = browser.trim_end().to_string();
    let os = if ua.contains("iPhone") {
        "iPhone"
    } else if ua.contains("iPad") {
        "iPad"
    } else if ua.contains("Android") {
        "Android"
    } else if ua.contains("Windows") {
        "Windows"
    } else if ua.contains("Mac OS X") {
        "macOS"
    } else if ua.contains("Linux") {
        "Linux"
    } else {
        ""
    };
    if os.is_empty() { browser } else { format!("{browser} · {os}") }
}

#[cfg(test)]
mod tests_ui {
    use super::browser_name;

    #[test]
    fn tausender() {
        assert_eq!(super::tausend(0), "0");
        assert_eq!(super::tausend(999), "999");
        assert_eq!(super::tausend(76266), "76.266");
        assert_eq!(super::tausend(1234567), "1.234.567");
    }

    #[test]
    fn browser_names() {
        let edge = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36 Edg/131.0";
        assert_eq!(browser_name(edge), "Edge 131 · Windows");
        let chrome = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36";
        assert_eq!(browser_name(chrome), "Chrome 131 · Windows");
        let safari = "Mozilla/5.0 (Macintosh; Intel Mac OS X 14_5) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.5 Safari/605.1.15";
        assert_eq!(browser_name(safari), "Safari 17 · macOS");
        assert_eq!(browser_name("Firefox/128.0 (X11; Linux)"), "Firefox 128 · Linux");
        assert_eq!(browser_name("python-requests/2.31"), "python-requests/2.31");
        assert_eq!(browser_name("Edg/"), "Edge");
    }
}

/// Anzeige für die Spalte „Land“.
fn land_text(c: &Conn) -> String {
    match &c.country {
        Some(cc) => cc.code.clone(),
        None => match c.ip.parse::<std::net::IpAddr>() {
            Ok(ip) if dns::is_internal(&ip) => t("intern", "internal").into(),
            Ok(ip) if ip.is_loopback() => t("lokal", "local").into(),
            _ => String::new(),
        },
    }
}

/// Öffnet den Explorer mit markierter Datei (absoluter Pfad zu explorer.exe, kein PATH).
fn open_in_explorer(path: &std::path::Path) {
    #[cfg(windows)]
    {
        let root = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        let mut arg = std::ffi::OsString::from("/select,");
        arg.push(path.as_os_str());
        let _ = std::process::Command::new(root.join("explorer.exe")).arg(arg).spawn();
    }
    #[cfg(not(windows))]
    let _ = path;
}

fn default_dirs() -> Vec<PathBuf> {
    let base = std::env::var_os("ExchangeInstallPath")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Program Files\Microsoft\Exchange Server\V15"));
    let log = base.join("Logging");
    // Exchange 2013+: "RPC Client Access"; ältere Angaben/Varianten: "RpcClientAccess"
    let rca = ["RPC Client Access", "RpcClientAccess"]
        .iter()
        .map(|n| log.join(n))
        .find(|p| p.is_dir())
        .unwrap_or_else(|| log.join("RPC Client Access"));
    vec![
        // Outlook (MAPI über HTTP): die echte Client-IP steht nur im Frontend-Log HttpProxy\Mapi
        log.join("HttpProxy").join("Mapi"),
        // Outlook-Modus (Cached/Online) und Version: MapiHttp-Log des Postfachdienstes
        log.join("MapiHttp").join("Mailbox"),
        rca,
        log.join("HttpProxy").join("Owa"),
        log.join("HttpProxy").join("Eas"),
        // EWS: Mac-Outlook, Apple Mail, Programme, Skripte (Office-Nebenzugriffe werden ausgefiltert)
        log.join("HttpProxy").join("Ews"),
    ]
}

/// Exchange-interne Zugriffe (Überwachung, Systemkonten, Server selbst, Nicht-Outlook-RCA).
fn is_system(c: &Conn) -> bool {
    is_system_user(&c.user_full)
        || c.ip.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
        || (c.kind == Kind::Outlook && !c.software.to_lowercase().contains("outlook"))
}

/// Standardordner der Nachrichtenverfolgung (Transportdienst).
fn default_tracking_dir() -> PathBuf {
    std::env::var_os("ExchangeInstallPath")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Program Files\Microsoft\Exchange Server\V15"))
        .join("TransportRoles")
        .join("Logs")
        .join("MessageTracking")
}

/// Pfade aus der Befehlszeile (leer bzw. None = nicht angegeben).
fn parse_args() -> Result<(Vec<PathBuf>, Option<PathBuf>), String> {
    let mut dirs = Vec::new();
    let mut tracking = None;
    let mut args = std::env::args_os().skip(1);
    while let Some(a) = args.next() {
        match a.to_str() {
            Some("--log-dir") => match args.next() {
                Some(p) => dirs.push(PathBuf::from(p)),
                None => return Err(t("--log-dir benötigt einen Pfad", "--log-dir needs a path").into()),
            },
            Some("--tracking-dir") => match args.next() {
                Some(p) => tracking = Some(PathBuf::from(p)),
                None => return Err(t("--tracking-dir benötigt einen Pfad", "--tracking-dir needs a path").into()),
            },
            _ => {
                return Err(tf!(
                    "Unbekannter Parameter: {}\n\nAufruf: exoutlook.exe [--log-dir <Pfad>]... [--tracking-dir <Pfad>]\nStandard: %ExchangeInstallPath%\\Logging\\HttpProxy\\Mapi, MapiHttp\\Mailbox, RPC Client Access, HttpProxy\\Owa, HttpProxy\\Eas",
                    "Unknown parameter: {}\n\nUsage: exoutlook.exe [--log-dir <path>]... [--tracking-dir <path>]\nDefault: %ExchangeInstallPath%\\Logging\\HttpProxy\\Mapi, MapiHttp\\Mailbox, RPC Client Access, HttpProxy\\Owa, HttpProxy\\Eas",
                    a.to_string_lossy()
                ))
            }
        }
    }
    Ok((dirs, tracking))
}

fn fail(msg: &str) {
    #[cfg(windows)]
    win::message(msg);
    eprintln!("{msg}");
}

/// Fenster + Ereignisschleife; gezeichnet wird per Software (siehe raster.rs).
struct Runner {
    app: App,
    ctx: egui::Context,
    window: Option<Rc<Window>>,
    state: Option<egui_winit::State>,
    surface: Option<softbuffer::Surface<Rc<Window>, Rc<Window>>>,
    raster: raster::Raster,
    next_repaint: Option<Instant>,
    /// Fenster minimiert oder ganz verdeckt: Oberfläche läuft weiter (Hinweise, Taskleiste),
    /// gezeichnet wird aber nicht
    verdeckt: bool,
    error: Option<String>,
}

impl Runner {
    fn init(&mut self, el: &ActiveEventLoop) -> Result<(), String> {
        let icon = winit::window::Icon::from_rgba(include_bytes!("../res/icon64.rgba").to_vec(), 64, 64).ok();
        let attrs = Window::default_attributes()
            .with_title(FENSTERTITEL)
            .with_inner_size(winit::dpi::LogicalSize::new(1440.0, 820.0))
            .with_min_inner_size(winit::dpi::LogicalSize::new(1000.0, 560.0))
            .with_window_icon(icon);
        let window = Rc::new(el.create_window(attrs).map_err(|e| e.to_string())?);
        let context = softbuffer::Context::new(window.clone()).map_err(|e| e.to_string())?;
        let surface = softbuffer::Surface::new(&context, window.clone()).map_err(|e| e.to_string())?;
        let state = egui_winit::State::new(
            self.ctx.clone(),
            egui::ViewportId::ROOT,
            &window,
            Some(window.scale_factor() as f32),
            window.theme(),
            Some(4096),
        );
        self.window = Some(window);
        self.surface = Some(surface);
        self.state = Some(state);
        Ok(())
    }

    fn paint(&mut self) {
        let (Some(window), Some(state), Some(surface)) = (&self.window, &mut self.state, &mut self.surface) else {
            return;
        };
        let raw = state.take_egui_input(window);
        let app = &mut self.app;
        let mut out = self.ctx.run_ui(raw, |ui| app.ui(ui));
        // neuer Hinweis: Taskleisten-Symbol blinkt (nur wenn das Fenster nicht vorn ist)
        if std::mem::take(&mut app.aufmerksamkeit) && !window.has_focus() {
            window.request_user_attention(Some(winit::window::UserAttentionType::Informational));
        }
        state.handle_platform_output(window, out.platform_output);
        for (id, deltas) in &out.textures_delta.set {
            for delta in deltas {
                self.raster.set_texture(*id, delta);
            }
        }
        let size = window.inner_size();
        if self.verdeckt {
            // nichts zu sehen – Zeichnen sparen
        } else if let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) {
            let prims = self.ctx.tessellate(out.shapes, out.pixels_per_point);
            if surface.resize(w, h).is_ok() {
                if let Ok(mut buf) = surface.buffer_mut() {
                    let clear = self.ctx.style_of(self.ctx.theme()).visuals.panel_fill;
                    self.raster.render(&prims, out.pixels_per_point, &mut buf, w.get() as usize, h.get() as usize, clear);
                    let _ = buf.present();
                }
            }
        }
        for id in &out.textures_delta.free {
            self.raster.free_texture(id);
        }
        out.textures_delta.clear();
        // Nächstes Bild nur, wenn egui eines braucht (Animation, Tooltip …); neue Daten wecken die
        // Schleife über den Proxy (siehe main). Kein fester Sekundentakt mehr.
        self.next_repaint = out
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .and_then(|v| Instant::now().checked_add(v.repaint_delay));
    }

    fn neu_zeichnen_bis(&mut self, t: Instant) {
        self.next_repaint = Some(self.next_repaint.map_or(t, |n| n.min(t)));
    }
}

impl ApplicationHandler<Duration> for Runner {
    /// egui möchte (aus irgendeinem Thread) ein neues Bild in `delay`
    fn user_event(&mut self, _el: &ActiveEventLoop, delay: Duration) {
        if let Some(t) = Instant::now().checked_add(delay) {
            self.neu_zeichnen_bis(t);
        }
    }

    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.window.is_none() {
            if let Err(e) = self.init(el) {
                self.error = Some(e);
                el.exit();
            }
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let (Some(window), Some(state)) = (&self.window, &mut self.state) else { return };
        match event {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::RedrawRequested => self.paint(),
            WindowEvent::Occluded(v) => {
                self.verdeckt = v;
                if !v {
                    window.request_redraw();
                }
            }
            _ => {
                let resp = state.on_window_event(window, &event);
                if resp.repaint || matches!(event, WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. }) {
                    window.request_redraw();
                }
            }
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        if let (Some(t), Some(window)) = (self.next_repaint, &self.window) {
            if Instant::now() >= t {
                self.next_repaint = None;
                window.request_redraw();
            } else {
                el.set_control_flow(ControlFlow::WaitUntil(t));
                return;
            }
        }
        // schlafen, bis ein Ereignis oder neue Daten kommen
        el.set_control_flow(ControlFlow::Wait);
    }
}

/// Fenstertitel; auch zum Wiederfinden des Fensters beim zweiten Start
const FENSTERTITEL: &str = "Exchange-Monitor";

fn main() {
    #[cfg(windows)]
    win::harden_dll_search();
    let einst = einstellungen::Einstellungen::laden();
    einst.sprache.anwenden();

    // Nur einmal pro Server (über alle RDP-Sitzungen)
    #[cfg(windows)]
    match instanz::pruefen(FENSTERTITEL) {
        instanz::Ergebnis::Erste => {}
        instanz::Ergebnis::Vorgeholt => return,
        instanz::Ergebnis::Laeuft(text) => {
            win::message_info(&text);
            return;
        }
    }

    let (cli_dirs, cli_tracking) = match parse_args() {
        Ok(d) => d,
        Err(e) => {
            fail(&e);
            std::process::exit(2);
        }
    };

    let event_loop = match EventLoop::<Duration>::with_user_event().build() {
        Ok(el) => el,
        Err(e) => {
            fail(&tf!("Fenster konnte nicht erstellt werden:\n{e}", "Could not create the window:\n{e}"));
            std::process::exit(1);
        }
    };
    // Pfade: Befehlszeile vor gespeicherten Einstellungen vor Exchange-Standard
    let pfade_cli = !cli_dirs.is_empty() || cli_tracking.is_some();
    let dirs = if !cli_dirs.is_empty() {
        cli_dirs
    } else if !einst.log_dirs.is_empty() {
        einst.log_dirs.clone()
    } else {
        default_dirs()
    };
    let tracking_dir = cli_tracking.or_else(|| einst.tracking_dir.clone()).unwrap_or_else(default_tracking_dir);
    let ctx = egui::Context::default();
    // Neuzeichnen aus anderen Threads (neue Logdaten, AD, GeoIP) weckt die Ereignisschleife
    let proxy = std::sync::Mutex::new(event_loop.create_proxy());
    ctx.set_request_repaint_callback(move |info| {
        let _ = proxy.lock().unwrap_or_else(|p| p.into_inner()).send_event(info.delay);
    });
    stil(&ctx);
    erscheinung_anwenden(&ctx, einst.erscheinung);
    let mut runner = Runner {
        app: App::new(dirs, tracking_dir, einst, pfade_cli, ctx.clone()),
        ctx,
        window: None,
        state: None,
        surface: None,
        raster: raster::Raster::default(),
        next_repaint: None,
        verdeckt: false,
        error: None,
    };
    let res = event_loop.run_app(&mut runner);
    if let Some(e) = runner.error.or(res.err().map(|e| e.to_string())) {
        fail(&tf!("Fenster konnte nicht erstellt werden:\n{e}", "Could not create the window:\n{e}"));
        std::process::exit(1);
    }
}
