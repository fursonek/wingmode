//! Where Wingmode keeps its files.

use std::path::PathBuf;

/// Per-user data: `%LOCALAPPDATA%\Wingmode` on Windows, `$XDG_DATA_HOME/wingmode` or
/// `~/.local/share/wingmode` elsewhere. `WINGMODE_DATA_DIR` overrides it.
pub fn data_dir() -> Option<PathBuf> {
    if let Some(d) = std::env::var_os("WINGMODE_DATA_DIR") {
        return Some(PathBuf::from(d));
    }
    if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("Wingmode"))
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
            .map(|d| d.join("wingmode"))
    }
}

/// The flight log database.
pub fn flight_log() -> Option<PathBuf> {
    data_dir().map(|d| d.join("flightlog.db"))
}
