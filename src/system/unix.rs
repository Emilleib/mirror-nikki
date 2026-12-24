//! Linux and macOS.
use rustix::process::{Pid, Signal, kill_process_group};
use std::fs::{DirBuilder, File, Metadata, OpenOptions};
use std::io::Read;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::channel;
use std::time::Duration;

/// A program from bound::command(), with all that it starts.
#[derive(Clone)]
pub struct Group(Pid);

impl Group {
    pub fn of(child: &Child) -> Self {
        Group(Pid::from_child(child))
    }

    pub fn kill(&self) {
        let _ = kill_process_group(self.0, Signal::KILL);
    }
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME").unwrap_or("/".into()).into()
}

/// Where the app keeps its things.
pub fn data() -> PathBuf {
    if cfg!(target_os = "macos") {
        return home().join("Library/Application Support/mirror-nikki");
    }
    std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()).map_or_else(|| home().join(".config"), PathBuf::from).join("mirror-nikki")
}

/// The program at that place, if there is one.
pub fn program_at(path: &Path) -> Option<PathBuf> {
    path.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0).then(|| path.into())
}

/// The program's folders as a terminal has them: an app started from a menu gets fewer.
pub fn terminal_path() -> String {
    let shell = std::env::var("SHELL").unwrap_or("/bin/sh".into());
    let (tell, news) = channel();
    std::thread::spawn(move || {
        let out = Command::new(shell).args(["-ilc", r#"printf '\n@@%s@@' "$PATH""#]).stdin(Stdio::null()).stderr(Stdio::null()).output();
        let _ = tell.send(out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default());
    });
    let said = news.recv_timeout(Duration::from_secs(8)).unwrap_or_default();
    let theirs = said.split("@@").nth(1).unwrap_or_default().to_string();
    let ours = std::env::var("PATH").unwrap_or_default();
    let usual = [home().join(".local/bin"), home().join(".claude/local"), "/opt/homebrew/bin".into(), "/usr/local/bin".into()];
    super::joined(std::env::split_paths(&theirs).chain(usual).chain(std::env::split_paths(&ours)))
}

pub fn new_private(path: &Path) -> std::io::Result<File> {
    OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)
}

pub fn new_private_folder(path: &Path) -> std::io::Result<()> {
    DirBuilder::new().mode(0o700).create(path)
}

pub fn random(bytes: &mut [u8]) -> std::io::Result<()> {
    File::open("/dev/urandom")?.read_exact(bytes)
}

pub fn local_time(at: i64) -> libc::tm {
    // SAFETY: both point at values of our own; localtime_r keeps nothing.
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&(at as libc::time_t), &mut tm);
        tm
    }
}

/// What is different once a file was changed.
pub fn mark(m: &Metadata) -> [i64; 6] {
    [m.ino() as i64, m.len() as i64, m.mtime(), m.mtime_nsec(), m.ctime(), m.ctime_nsec()]
}
