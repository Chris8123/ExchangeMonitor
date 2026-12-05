//! Gemeinsame Windows-Helfer (nur unter Windows gebaut).

use windows_sys::Win32::Security::{LookupAccountSidW, SID_NAME_USE};
use windows_sys::Win32::System::LibraryLoader::{SetDefaultDllDirectories, LOAD_LIBRARY_SEARCH_SYSTEM32};
use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_ICONINFORMATION};

/// Nullterminierte UTF-16-Zeichenkette für Windows-Funktionen.
pub fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// DLLs nur noch aus System32 laden (Schutz gegen DLL-Planting im Programmordner).
pub fn harden_dll_search() {
    unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32) };
}

fn meldung(text: &str, symbol: u32) {
    let (t, c) = (w(text), w("Exchange-Monitor"));
    unsafe { MessageBoxW(std::ptr::null_mut(), t.as_ptr(), c.as_ptr(), symbol) };
}

/// Hinweis (Info-Symbol)
pub fn message_info(text: &str) {
    meldung(text, MB_ICONINFORMATION);
}

/// Fehler (rotes Symbol)
pub fn message(text: &str) {
    meldung(text, MB_ICONERROR);
}

/// SID -> "DOMÄNE\name" (leer bzw. None, wenn nicht auflösbar). Die SID muss gültig sein.
pub fn sid_name(sid: *mut core::ffi::c_void) -> Option<String> {
    let (mut name, mut dom) = ([0u16; 256], [0u16; 256]);
    let (mut nl, mut dl) = (name.len() as u32, dom.len() as u32);
    let mut use_: SID_NAME_USE = 0;
    let ok = unsafe { LookupAccountSidW(std::ptr::null(), sid, name.as_mut_ptr(), &mut nl, dom.as_mut_ptr(), &mut dl, &mut use_) };
    if ok == 0 {
        return None;
    }
    let n = String::from_utf16_lossy(&name[..(nl as usize).min(name.len())]);
    let d = String::from_utf16_lossy(&dom[..(dl as usize).min(dom.len())]);
    Some(crate::parse::sanitize(&if d.is_empty() { n } else { format!("{d}\\{n}") }))
}
