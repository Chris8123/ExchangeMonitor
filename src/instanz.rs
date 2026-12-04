//! Nur eine Instanz pro Server: benannter Mutex im globalen Namensraum (gilt über alle
//! RDP-Sitzungen). Läuft das Programm schon in derselben Sitzung, wird dessen Fenster nach
//! vorn geholt; läuft es in einer anderen Sitzung, nennt eine Meldung Benutzer und Sitzung.

use windows_sys::Win32::Foundation::{GetLastError, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, HANDLE};
use windows_sys::Win32::Security::{LookupAccountSidW, SID_NAME_USE};
use windows_sys::Win32::System::RemoteDesktop::{ProcessIdToSessionId, WTSEnumerateProcessesW, WTSFreeMemory, WTS_PROCESS_INFOW};
use windows_sys::Win32::System::Threading::{CreateMutexW, GetCurrentProcessId};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetWindowThreadProcessId, IsIconic, SetForegroundWindow, ShowWindow, SW_RESTORE,
};

/// Fester Name; "Global\" = für den ganzen Server. Im globalen Namensraum dürfen nur Konten mit
/// SeCreateGlobalPrivilege (Administratoren, Dienste) Objekte anlegen – ein normaler Benutzer
/// kann den Namen also nicht vorab belegen und den Start blockieren.
const MUTEX: &str = "Global\\Exchange-Monitor-Einzelinstanz-6f1c3a9e";

fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Anderes laufendes Exemplar.
struct Andere {
    pid: u32,
    session: u32,
    user: String,
}

pub enum Ergebnis {
    /// Wir sind die einzige Instanz – weiterstarten (Mutex bleibt bis Prozessende bestehen).
    Erste,
    /// Läuft schon in derselben Sitzung: Fenster wurde nach vorn geholt, still beenden.
    Vorgeholt,
    /// Läuft schon (andere Sitzung oder unbekannt): Meldung zeigen und beenden.
    Laeuft(String),
}

/// Prüft beim Start. Schlägt das Anlegen aus anderen Gründen fehl, startet das Programm trotzdem
/// (lieber zwei Fenster als gar keins).
pub fn pruefen(fenstertitel: &str) -> Ergebnis {
    let name = w(MUTEX);
    let h: HANDLE = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
    let err = unsafe { GetLastError() };
    // Handle wird absichtlich nicht geschlossen: der Mutex lebt so lange wie der Prozess.
    let laeuft = (!h.is_null() && err == ERROR_ALREADY_EXISTS) || (h.is_null() && err == ERROR_ACCESS_DENIED);
    if !laeuft {
        return Ergebnis::Erste;
    }
    let mut session = 0u32;
    unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session) };
    match andere_instanz() {
        Some(a) if a.session == session => {
            if fenster_vorholen(fenstertitel, a.pid) {
                Ergebnis::Vorgeholt
            } else {
                Ergebnis::Laeuft("Der Exchange-Monitor läuft bereits in dieser Sitzung.".into())
            }
        }
        Some(a) => {
            let wer = if a.user.is_empty() { String::new() } else { format!(" (angemeldet: {})", a.user) };
            Ergebnis::Laeuft(format!(
                "Der Exchange-Monitor läuft auf diesem Server bereits in einer anderen Sitzung{wer}, Sitzung {}.\n\n\
                 Er darf nur einmal pro Server gestartet werden. Bitte dort verwenden oder dort schließen.",
                a.session
            ))
        }
        None => Ergebnis::Laeuft("Der Exchange-Monitor läuft auf diesem Server bereits.\n\nEr darf nur einmal pro Server gestartet werden.".into()),
    }
}

/// Sucht einen anderen Prozess mit demselben Programmnamen (über alle Sitzungen).
fn andere_instanz() -> Option<Andere> {
    let exe = std::env::current_exe().ok()?.file_name()?.to_string_lossy().to_lowercase();
    let eigene = unsafe { GetCurrentProcessId() };
    let mut liste: *mut WTS_PROCESS_INFOW = std::ptr::null_mut();
    let mut n = 0u32;
    // WTS_CURRENT_SERVER_HANDLE = 0 (lokaler Server)
    if unsafe { WTSEnumerateProcessesW(std::ptr::null_mut(), 0, 1, &mut liste, &mut n) } == 0 || liste.is_null() {
        return None;
    }
    let mut treffer = None;
    for p in unsafe { std::slice::from_raw_parts(liste, n.min(100_000) as usize) } {
        if p.ProcessId == eigene || p.pProcessName.is_null() {
            continue;
        }
        let name = unsafe { wstr(p.pProcessName, 260) }.to_lowercase();
        if name == exe {
            let user = if p.pUserSid.is_null() { String::new() } else { sid_name(p.pUserSid) };
            treffer = Some(Andere { pid: p.ProcessId, session: p.SessionId, user });
            break;
        }
    }
    unsafe { WTSFreeMemory(liste as *mut _) };
    treffer
}

/// Nullterminierte UTF-16-Zeichenkette mit Längengrenze lesen.
unsafe fn wstr(p: *const u16, max: usize) -> String {
    let mut n = 0;
    while n < max && unsafe { *p.add(n) } != 0 {
        n += 1;
    }
    String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(p, n) })
}

fn sid_name(sid: *mut core::ffi::c_void) -> String {
    let (mut name, mut dom) = ([0u16; 256], [0u16; 256]);
    let (mut nl, mut dl) = (name.len() as u32, dom.len() as u32);
    let mut use_: SID_NAME_USE = 0;
    let ok = unsafe { LookupAccountSidW(std::ptr::null(), sid, name.as_mut_ptr(), &mut nl, dom.as_mut_ptr(), &mut dl, &mut use_) };
    if ok == 0 {
        return String::new();
    }
    let n = String::from_utf16_lossy(&name[..(nl as usize).min(name.len())]);
    let d = String::from_utf16_lossy(&dom[..(dl as usize).min(dom.len())]);
    crate::parse::sanitize(&if d.is_empty() { n } else { format!("{d}\\{n}") })
}

/// Holt das Fenster der anderen Instanz nach vorn – nur wenn es wirklich zu deren Prozess gehört.
fn fenster_vorholen(titel: &str, pid: u32) -> bool {
    let t = w(titel);
    let hwnd = unsafe { FindWindowW(std::ptr::null(), t.as_ptr()) };
    if hwnd.is_null() {
        return false;
    }
    let mut besitzer = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, &mut besitzer) };
    if besitzer != pid {
        return false;
    }
    unsafe {
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        }
        SetForegroundWindow(hwnd);
    }
    true
}
