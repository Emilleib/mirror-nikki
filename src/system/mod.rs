//! What each system has in a way of its own, apart from windows and sound.
pub mod aside;
pub mod bound;
#[cfg(target_os = "linux")]
pub mod bus;
pub mod desktops;
pub mod place;
pub mod shortcut;

#[cfg(unix)]
#[path = "unix.rs"]
mod here;
#[cfg(windows)]
#[path = "windows.rs"]
mod here;

pub use here::*;

use std::path::{Path, PathBuf};

/// A program of that name in one of the folders of a search path.
pub fn program(path: &str, name: &str) -> Option<PathBuf> {
    std::env::split_paths(path).find_map(|dir| program_at(&dir.join(name)))
}

/// Folders as a search path, each once, without those that depend on where one is.
fn joined(dirs: impl Iterator<Item = PathBuf>) -> String {
    let mut all: Vec<PathBuf> = Vec::new();
    for dir in dirs {
        if dir.is_absolute() && !all.contains(&dir) && std::env::join_paths([&dir]).is_ok() {
            all.push(dir);
        }
    }
    std::env::join_paths(all).unwrap_or_default().to_string_lossy().into_owned()
}

/// Writes a new file that only this account can read.
pub fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    let mut file = new_private(path)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()
}
