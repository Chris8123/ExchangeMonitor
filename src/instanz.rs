//! Nur eine Instanz pro Server: benannter Mutex im globalen Namensraum (gilt über alle
//! RDP-Sitzungen). Läuft das Programm schon in derselben Sitzung, wird dessen Fenster nach
//! vorn geholt; läuft es in einer anderen Sitzung, nennt eine Meldung Benutzer und Sitzung.

use windows_sys::Win32::Foundation::{GetLastError, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, HANDLE};
use windows_sys::Win32::System::RemoteDesktop::{ProcessIdToSessionId, WTSEnumerateProcessesW, WTSFreeMemory, WTS_PROCESS_INFOW};
use windows_sys::Win32::System::Threading::{CreateMutexW, GetCurrentProcessId};
use crate::win::w;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GetWindowThreadProcessId, IsIconic, SetForegroundWindow, ShowWindow, SW_RESTORE,
};

/// Fester Name; "Global\" = für den ganzen Server. Im globalen Namensraum dürfen nur Konten mit
/// SeCreateGlobalPrivilege (Administratoren, Dienste) Objekte anlegen – ein normaler Benutzer
/// kann den Namen also nicht vorab belegen und den Start blockieren.
const MUTEX: &str = "Global\\Exchange-Monitor-Einzelinstanz-6f1c3a9e";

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
                Ergebnis::Laeuft(crate::sprache::t("Der Exchange-Monitor läuft bereits in dieser Sitzung.", "Exchange Monitor is already running in this session.").into())
            }
        }
        Some(a) => {
            let wer = if a.user.is_empty() { String::new() } else { tf!(" (angemeldet: {})", " (signed in: {})", a.user) };
            Ergebnis::Laeuft(tf!(
                "Der Exchange-Monitor läuft auf diesem Server bereits in einer anderen Sitzung{wer}, Sitzung {}.\n\n\
                 Er darf nur einmal pro Server gestartet werden. Bitte dort verwenden oder dort schließen.",
                "Exchange Monitor is already running on this server in another session{wer}, session {}.\n\n\
                 It may only run once per server. Please use it there or close it there.",
                a.session
            ))
        }
        None => Ergebnis::Laeuft(
            crate::sprache::t(
                "Der Exchange-Monitor läuft auf diesem Server bereits.\n\nEr darf nur einmal pro Server gestartet werden.",
                "Exchange Monitor is already running on this server.\n\nIt may only run once per server.",
            )
            .into(),
        ),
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
            let user = if p.pUserSid.is_null() { String::new() } else { crate::win::sid_name(p.pUserSid).unwrap_or_default() };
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

/// Holt das Fenster der anderen Instanz nach vorn – nur wenn es wirklich zu deren Prozess gehört.
fn fenster_vorholen(titel: &str, pid: u32) -> bool {
    let t = w(titel);
    // Pentest-Fix: Der Titel „Exchange-Monitor“ kann auch ein fremdes Fenster tragen (z. B. ein
    // Explorer-Fenster des gleichnamigen Ordners). Darum alle Fenster mit diesem Titel prüfen und
    // nur das nehmen, das zum Prozess der anderen Instanz gehört (max. 64 Versuche).
    let mut hwnd = std::ptr::null_mut();
    for _ in 0..64 {
        hwnd = unsafe { FindWindowExW(std::ptr::null_mut(), hwnd, std::ptr::null(), t.as_ptr()) };
        if hwnd.is_null() {
            return false;
        }
        let mut besitzer = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, &mut besitzer) };
        if besitzer == pid {
            break;
        }
    }
    let mut besitzer = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, &mut besitzer) };
    if hwnd.is_null() || besitzer != pid {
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
