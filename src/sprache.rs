//! Oberflächensprache: Deutsch oder Englisch. Voreinstellung folgt der Windows-Anzeigesprache
//! (Deutsch bei deutschem Windows, sonst Englisch); in den Einstellungen umschaltbar.

use std::sync::atomic::{AtomicBool, Ordering};

static EN: AtomicBool = AtomicBool::new(false);

pub fn en() -> bool {
    EN.load(Ordering::Relaxed)
}

pub fn setzen(englisch: bool) {
    EN.store(englisch, Ordering::Relaxed);
}

/// Text in der gewählten Sprache.
pub fn t(de: &'static str, en: &'static str) -> &'static str {
    if self::en() { en } else { de }
}

/// Ist die Anzeigesprache des angemeldeten Benutzers Deutsch?
pub fn system_deutsch() -> bool {
    #[cfg(windows)]
    {
        // Primärsprache steckt in den unteren 10 Bit der LANGID; 0x07 = Deutsch
        let id = unsafe { windows_sys::Win32::Globalization::GetUserDefaultUILanguage() };
        id & 0x3ff == 0x07
    }
    #[cfg(not(windows))]
    {
        std::env::var("LANG").map(|l| l.starts_with("de")).unwrap_or(false)
    }
}

/// `format!` in der gewählten Sprache: `tf!("Deutsch {x}", "English {x}")`.
#[macro_export]
macro_rules! tf {
    ($de:literal, $en:literal $(, $a:expr)* $(,)?) => {
        if $crate::sprache::en() { format!($en $(, $a)*) } else { format!($de $(, $a)*) }
    };
}
