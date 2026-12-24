//! The scripts of Schedule: plain files in one folder. Each is allowed by the user once, by its exact contents, and then runs unasked.
use crate::system::{Group, bound};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// As whose they stand in a job, where programs stand by their own names.
pub const ID: &str = "automations";
const MOST: Duration = Duration::from_secs(15 * 60);
const SIZE: usize = 20_000;

type Fail<T> = Result<T, String>;

pub struct Script {
    pub name: String,
    pub about: String,
    pub allowed: bool,
}

/// What a change was, so that it can be taken back.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct Change {
    name: String,
    now: Option<String>, // the mark of what is there since
    before: Option<String>,
}

pub struct Scripts {
    pub folder: PathBuf,
    kept: PathBuf, // which are allowed: names and marks
}

fn mark(script: &str) -> String {
    Sha256::digest(script).iter().map(|b| format!("{b:02x}")).collect()
}

/// The file name for what the model calls it.
fn fit(name: &str) -> Fail<String> {
    let mut name = name.trim().to_lowercase().replace(' ', "-");
    let fine = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || "-_.".contains(c);
    if name.is_empty() || name.len() > 60 || name.starts_with(['.', '-']) || name.ends_with('.') || !name.chars().all(fine) {
        return Err("the name must be a plain file name of small letters, digits and hyphens".into());
    }
    if !name.contains('.') {
        name += if cfg!(windows) { ".ps1" } else { ".sh" };
    }
    Ok(name)
}

/// The script with a first line that says what runs it, and one that says what it is for.
fn whole(name: &str, about: &str, script: &str) -> String {
    let script = script.replace("\r\n", "\n");
    let (first, rest) = match script.split_once('\n') {
        _ if name.ends_with(".ps1") => ("", script.as_str()),
        Some((first, rest)) if first.starts_with("#!") => (first, rest),
        None if script.starts_with("#!") => (script.as_str(), ""),
        _ if name.ends_with(".py") => ("#!/usr/bin/env python3", script.as_str()),
        _ => ("#!/usr/bin/env bash", script.as_str()),
    };
    let about = about.split_whitespace().collect::<Vec<_>>().join(" ");
    let hashes = first.is_empty() || ["sh", "bash", "zsh", "python", "ruby", "perl"].iter().any(|p| first.contains(p));
    let note = if about.is_empty() || !hashes || rest.trim_start().starts_with(&format!("# {about}")) { String::new() } else { format!("# {about}\n") };
    format!("{first}{}{note}{}\n", if first.is_empty() { "" } else { "\n" }, rest.trim_end())
}

fn about(script: &str) -> String {
    script.lines().skip(usize::from(script.starts_with("#!"))).find(|l| !l.trim().is_empty()).and_then(|l| l.trim().strip_prefix('#')).unwrap_or_default().trim().chars().take(120).collect()
}

/// What starts it: its first line, or on Windows its ending.
fn starter(name: &str, script: &str) -> Vec<String> {
    let words = |line: &str| line.split_whitespace().map(String::from).collect::<Vec<_>>();
    if name.ends_with(".ps1") {
        return words("powershell -NoProfile -ExecutionPolicy Bypass -File");
    }
    if cfg!(windows) {
        return words(if name.ends_with(".py") { "python" } else { "bash" });
    }
    Some(words(script.lines().next().and_then(|l| l.strip_prefix("#!")).unwrap_or_default())).filter(|w| !w.is_empty()).unwrap_or_else(|| words("/bin/sh"))
}

/// Appears whole, or not at all, and only this account can read it.
fn put(path: &Path, text: &str, runs: bool) -> Fail<()> {
    let new = path.with_file_name(format!(".{}.new", path.file_name().unwrap_or_default().to_string_lossy()));
    let _ = std::fs::remove_file(&new);
    let write = || {
        crate::system::write_private(&new, text)?;
        #[cfg(unix)]
        if runs {
            std::fs::set_permissions(&new, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
        }
        std::fs::rename(&new, path)
    };
    let _ = runs;
    write().map_err(|e| format!("{}: {e}", path.display()))
}

impl Scripts {
    /// `data`: the app's folder. `given`: another place for them, if the user wants one.
    pub fn new(data: &Path, given: &str) -> Self {
        let home = crate::system::home();
        let given = given.trim();
        let other = given.strip_prefix("~/").map_or_else(|| PathBuf::from(given), |rest| home.join(rest));
        let fine = other.is_absolute() && !home.starts_with(&other); // never all that is theirs
        Scripts { folder: if fine { other } else { data.join("automations") }, kept: data.join("kept/automations.json") }
    }

    fn allowed(&self) -> BTreeMap<String, String> {
        std::fs::read(&self.kept).ok().and_then(|raw| serde_json::from_slice(&raw).ok()).unwrap_or_default()
    }

    /// From now on it may run as it is in `script`, or not at all.
    pub fn allow(&self, name: &str, script: Option<&str>) -> Fail<()> {
        let mut allowed = self.allowed();
        match script {
            Some(script) => drop(allowed.insert(name.into(), mark(script))),
            None => drop(allowed.remove(name)),
        }
        std::fs::create_dir_all(self.kept.parent().unwrap()).map_err(|e| e.to_string())?;
        put(&self.kept, &serde_json::to_string_pretty(&allowed).unwrap_or_default(), false)
    }

    fn names(&self) -> Vec<String> {
        let notes = [".md", ".txt", ".log", "~"];
        let mut names: Vec<_> = std::fs::read_dir(&self.folder).into_iter().flatten().flatten()
            .filter(|f| f.file_type().is_ok_and(|t| t.is_file())).map(|f| f.file_name().to_string_lossy().into_owned())
            .filter(|n| !n.starts_with('.') && !notes.iter().any(|e| n.to_lowercase().ends_with(e))).collect();
        names.sort();
        names.truncate(100);
        names
    }

    pub fn list(&self) -> Vec<Script> {
        let allowed = self.allowed();
        self.names().into_iter().map(|name| {
            let script = self.read(&name).map(|s| s.1).unwrap_or_default();
            Script { about: about(&script), allowed: allowed.get(&name).is_some_and(|m| *m == mark(&script)), name }
        }).collect()
    }

    /// Its whole name, and its text.
    pub fn read(&self, wanted: &str) -> Fail<(String, String)> {
        let (names, wanted) = (self.names(), wanted.trim());
        let name = names.iter().find(|n| *n == wanted).or_else(|| names.iter().find(|n| n.rsplit_once('.').is_some_and(|(stem, _)| stem == wanted)))
            .ok_or_else(|| if names.is_empty() { "there is no script yet".to_string() } else { format!("there is no script named \"{wanted}\". There is: {}", names.join(", ")) })?;
        let path = self.folder.join(name);
        let raw = std::fs::metadata(&path).and_then(|m| if m.len() > SIZE as u64 * 2 { Err(std::io::Error::other("it is too long")) } else { std::fs::read(&path) }).map_err(|e| format!("{name} cannot be read: {e}"))?;
        Ok((name.clone(), String::from_utf8(raw).map_err(|_| format!("{name} is not a text"))?))
    }

    /// The name and text that save() would write.
    pub fn draft(&self, name: &str, about: &str, script: &str) -> Fail<(String, String)> {
        if script.trim().is_empty() {
            return Err("the script is empty".into());
        }
        let name = fit(name)?;
        let script = whole(&name, about, script);
        if script.len() > SIZE {
            return Err(format!("the script is too long: at most {SIZE} letters"));
        }
        if self.folder.join(&name).symlink_metadata().is_ok_and(|m| !m.is_file()) {
            return Err(format!("{name} is something else already. Take another name"));
        }
        Ok((name, script))
    }

    /// Only for what the user has just seen and allowed.
    pub fn save(&self, name: &str, about: &str, script: &str) -> Fail<(String, Change)> {
        let (name, script) = self.draft(name, about, script)?;
        let path = self.folder.join(&name);
        let before = std::fs::read_to_string(&path).ok();
        std::fs::create_dir_all(&self.folder).map_err(|e| format!("the folder {} cannot be made: {e}", self.folder.display()))?;
        put(&path, &script, true)?;
        self.allow(&name, Some(&script))?;
        Ok((name.clone(), Change { name, now: Some(mark(&script)), before }))
    }

    pub fn remove(&self, name: &str) -> Fail<(String, Change)> {
        let (name, script) = self.read(name)?;
        std::fs::remove_file(self.folder.join(&name)).map_err(|e| e.to_string())?;
        self.allow(&name, None)?;
        Ok((name.clone(), Change { name, now: None, before: Some(script) }))
    }

    pub fn take_back(&self, what: &Change) -> Fail<()> {
        if what.name.contains(['/', '\\']) || what.name.starts_with('.') {
            return Err("there is nothing to take back".into());
        }
        let path = self.folder.join(&what.name);
        if std::fs::read_to_string(&path).ok().map(|s| mark(&s)) != what.now {
            return Err(format!("{} has changed since", what.name));
        }
        match &what.before {
            Some(before) => put(&path, before, true)?,
            None => std::fs::remove_file(&path).map_err(|e| e.to_string())?,
        }
        self.allow(&what.name, None) // whether that one was allowed is not known any more
    }

    /// Runs one that is allowed. What it printed comes, or what went wrong.
    pub fn run(&self, name: &str) -> Receiver<Fail<String>> {
        let (tell, end) = channel();
        let (kept, folder) = (self.kept.clone(), self.folder.clone());
        match self.read(name) {
            Ok((name, script)) if self.allowed().get(&name).is_some_and(|m| *m == mark(&script)) => drop(std::thread::spawn(move || tell.send(run(&name, &script, &folder, &kept)))),
            Ok((name, _)) => drop(tell.send(Err(format!("{name} is new or has changed. Look at it in Schedule, under Scripts, and press Allow")))),
            Err(why) => drop(tell.send(Err(why))),
        }
        end
    }

    /// Shows the folder in the system's file manager.
    pub fn open(&self) -> Fail<()> {
        std::fs::create_dir_all(&self.folder).map_err(|e| e.to_string())?;
        let with = if cfg!(windows) { "explorer" } else if cfg!(target_os = "macos") { "/usr/bin/open" } else { "xdg-open" };
        let mut child = Command::new(with).arg(&self.folder).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(|e| format!("{with}: {e}"))?;
        std::thread::spawn(move || child.wait());
        Ok(())
    }
}

fn run(name: &str, script: &str, folder: &Path, kept: &Path) -> Fail<String> {
    // What was allowed is what runs, whatever happens to the file meanwhile.
    static COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let copies = kept.with_file_name("running");
    std::fs::create_dir_all(&copies).map_err(|e| e.to_string())?;
    let copy = copies.join(format!("{}-{}-{name}", std::process::id(), COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    put(&copy, script, true)?;
    let words = starter(name, script);
    let start = bound::command(&words[0]).args(&words[1..]).arg(&copy).current_dir(folder).env("PATH", crate::chat::mind::search_path())
        .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
    let gone = || drop(std::fs::remove_file(&copy));
    let mut child = start.map_err(|e| {
        gone();
        format!("{name} does not start: {e}")
    })?;
    let group = Group::of(&child);
    let gather = |mut from: Box<dyn Read + Send>| {
        let kept: Arc<Mutex<Vec<u8>>> = Arc::default();
        let into = kept.clone();
        std::thread::spawn(move || {
            let mut some = [0; 4096];
            while let Ok(n @ 1..) = from.read(&mut some) {
                let mut kept = into.lock().unwrap();
                kept.extend(&some[..n]);
                let over = kept.len().saturating_sub(8000);
                kept.drain(..over);
            }
        });
        kept
    };
    let (out, err) = (gather(Box::new(child.stdout.take().unwrap())), gather(Box::new(child.stderr.take().unwrap())));
    let begun = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if begun.elapsed() < MOST => std::thread::sleep(Duration::from_millis(30)),
            _ => {
                group.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    std::thread::sleep(Duration::from_millis(60)); // its last words
    gone();
    let said = |from: &Mutex<Vec<u8>>| String::from_utf8_lossy(&from.lock().unwrap()).trim().to_string();
    let (out, err) = (said(&out), said(&err));
    let end = |text: &str| text.chars().rev().take(1500).collect::<Vec<_>>().into_iter().rev().collect::<String>();
    match status {
        Some(status) if status.success() => Ok(end(&out)),
        Some(status) => Err(format!("{name} ended with {}{}", status.code().map_or("a signal".into(), |c| format!("error {c}")), if err.is_empty() && out.is_empty() { String::new() } else { format!(": {}", end(if err.is_empty() { &out } else { &err })) })),
        None => Err(format!("{name} took longer than {} minutes, so it was stopped", MOST.as_secs() / 60)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    fn made(name: &str) -> (PathBuf, Scripts) {
        let data = std::env::temp_dir().join(format!("mirror-nikki-scripts-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        (data.clone(), Scripts::new(&data, ""))
    }

    #[test]
    fn names_first_lines_and_places() {
        let end = if cfg!(windows) { "backup-photos.ps1" } else { "backup-photos.sh" };
        assert_eq!(fit(" Backup Photos ").unwrap(), end);
        assert_eq!(fit("report.py").unwrap(), "report.py");
        for bad in ["", "../x", "a/b", "a\\b", ".hidden", "-rf", "ü.sh", "a."] {
            assert!(fit(bad).is_err(), "{bad}");
        }
        assert_eq!(whole("a.sh", "Says hello", "echo hello\n\n"), "#!/usr/bin/env bash\n# Says hello\necho hello\n");
        assert_eq!(whole("a.py", "Says hello", "#!/usr/bin/python3\nprint(1)"), "#!/usr/bin/python3\n# Says hello\nprint(1)\n");
        assert_eq!(whole("a.ps1", "Says hello", "echo hello"), "# Says hello\necho hello\n");
        let once = whole("a.sh", "Says hello", "echo hello");
        assert_eq!(whole("a.sh", "Says hello", &once), once);
        assert_eq!(about(&once), "Says hello");
        let home = crate::system::home();
        let at = |given: &str| Scripts::new(Path::new("/data"), given).folder;
        assert_eq!((at("~/Auto"), at(""), at("~/"), at("scripts")), (home.join("Auto"), "/data/automations".into(), "/data/automations".into(), "/data/automations".into()));
        assert_eq!(at(&home.to_string_lossy()), PathBuf::from("/data/automations"));
    }

    #[cfg(unix)]
    #[test]
    fn only_what_was_allowed_runs() {
        use std::os::unix::fs::PermissionsExt;
        let (data, s) = made("run");
        let run = |name: &str| s.run(name).recv().unwrap();
        let (name, first) = s.save("Say hello", "Says hello", "echo hello; echo $0 | grep -c running; pwd").unwrap();
        assert_eq!(name, "say-hello.sh");
        let path = s.folder.join(&name);
        assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o700);
        assert_eq!(run("say-hello").unwrap(), format!("hello\n1\n{}", s.folder.canonicalize().unwrap().display()));
        // Changed by hand: not before it was seen, and what was seen is what counts.
        let text = s.read(&name).unwrap().1;
        std::fs::write(&path, format!("{text}echo more\n")).unwrap();
        assert!(!s.list()[0].allowed && run(&name).unwrap_err().contains("press Allow"));
        s.allow(&name, Some(&text)).unwrap();
        assert!(run(&name).is_err());
        s.allow(&name, Some(&s.read(&name).unwrap().1)).unwrap();
        assert!(run(&name).unwrap().ends_with("more"));
        assert!(s.take_back(&first).unwrap_err().contains("changed since"));
        let (_, change) = s.save(&name, "Says bye", "echo bye").unwrap();
        s.take_back(&change).unwrap();
        assert!(s.read(&name).unwrap().1.ends_with("echo more\n") && !s.list()[0].allowed);
        let (_, change) = s.remove(&name).unwrap();
        assert!(!path.exists() && s.run(&name).recv().unwrap().is_err());
        s.take_back(&change).unwrap();
        assert!(path.exists());
        assert!(s.take_back(&Change { name: "../x".into(), now: None, before: Some("x".into()) }).is_err() && !data.join("x").exists());

        s.save("sum.py", "Adds", "print(1 + 2)").unwrap();
        assert_eq!(run("sum.py").unwrap(), "3");
        s.save("bad.sh", "Fails", "echo no such tape >&2; exit 3").unwrap();
        assert_eq!(run("bad").unwrap_err(), "bad.sh ended with error 3: no such tape");
        s.save("odd.sh", "Odd", "#!/no/such/program\nx").unwrap();
        assert!(run("odd").is_err());
        std::os::unix::fs::symlink("/etc/passwd", s.folder.join("link.sh")).unwrap();
        assert!(s.list().iter().all(|s| s.name != "link.sh") && s.save("link.sh", "x", "x").is_err());
        assert_eq!(std::fs::read_dir(data.join("kept/running")).unwrap().count(), 0);
        std::fs::remove_dir_all(data).unwrap();
    }
}
