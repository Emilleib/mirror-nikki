//! Windows. What lies in the account's own folders is closed to other accounts there, so files need nothing for that.
use std::fs::{File, Metadata, OpenOptions};
use std::os::windows::fs::MetadataExt;
use std::os::windows::io::{AsHandle, AsRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::Arc;
use windows_sys::Win32::Security::Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom};
use windows_sys::Win32::System::Threading::TerminateProcess;

/// A program from bound::command(), with all that it starts: this app in between takes them along, see with_me().
#[derive(Clone)]
pub struct Group(Option<Arc<OwnedHandle>>);

impl Group {
    pub fn of(child: &Child) -> Self {
        Group(child.as_handle().try_clone_to_owned().ok().map(Arc::new))
    }

    pub fn kill(&self) {
        if let Some(handle) = &self.0 {
            // SAFETY: the handle is this process's, whatever its number was given to since.
            unsafe { TerminateProcess(handle.as_raw_handle(), 1) };
        }
    }
}

fn set(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from)
}

pub fn home() -> PathBuf {
    set("USERPROFILE").unwrap_or("C:\\".into())
}

/// Where the app keeps its things.
pub fn data() -> PathBuf {
    set("APPDATA").unwrap_or_else(|| home().join("AppData\\Roaming")).join("mirror-nikki")
}

/// The program at that place, if there is one, whatever its name ends in.
pub fn program_at(path: &Path) -> Option<PathBuf> {
    const ENDS: [&str; 4] = ["exe", "com", "cmd", "bat"];
    if path.extension().is_some_and(|e| ENDS.iter().any(|w| e.eq_ignore_ascii_case(w))) {
        return path.is_file().then(|| path.into());
    }
    ENDS.iter().map(|end| {
        let mut name = path.as_os_str().to_os_string();
        name.push(".");
        name.push(end);
        PathBuf::from(name)
    }).find(|f| f.is_file())
}

/// The program's folders. Those of installers that did not set the path are added.
pub fn terminal_path() -> String {
    let ours = std::env::var("PATH").unwrap_or_default();
    let usual = [Some(home().join(".local\\bin")), set("APPDATA").map(|d| d.join("npm")), set("ProgramFiles").map(|d| d.join("nodejs"))];
    super::joined(std::env::split_paths(&ours).chain(usual.into_iter().flatten()))
}

pub fn new_private(path: &Path) -> std::io::Result<File> {
    OpenOptions::new().write(true).create_new(true).open(path)
}

pub fn new_private_folder(path: &Path) -> std::io::Result<()> {
    std::fs::create_dir(path)
}

pub fn random(bytes: &mut [u8]) -> std::io::Result<()> {
    // SAFETY: writes that many bytes there.
    match unsafe { BCryptGenRandom(std::ptr::null_mut(), bytes.as_mut_ptr(), bytes.len() as u32, BCRYPT_USE_SYSTEM_PREFERRED_RNG) } {
        0 => Ok(()),
        code => Err(std::io::Error::other(format!("there is no random number ({code:x})"))),
    }
}

pub fn local_time(at: i64) -> libc::tm {
    // SAFETY: both point at values of our own; nothing is kept.
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_s(&mut tm, &(at as libc::time_t));
        tm
    }
}

/// What is different once a file was changed.
pub fn mark(m: &Metadata) -> [i64; 6] {
    [0, m.len() as i64, m.last_write_time() as i64, 0, m.creation_time() as i64, m.file_attributes() as i64]
}
