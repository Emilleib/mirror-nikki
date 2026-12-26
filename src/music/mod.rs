//! The players on this computer: what they play, and the few buttons that all of them have. How a system reaches them is in
//! `device`. That is done on a thread of its own, so that a player that does not answer holds up nobody.
#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod device;
#[cfg(windows)]
#[path = "windows.rs"]
mod device;
#[cfg(not(any(target_os = "linux", windows)))]
#[path = "none.rs"]
mod device;

pub use device::HERE;

use crate::Error;
use crate::chat::ask::cut;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

pub const ID: &str = "music";
const FRESH: Duration = Duration::from_millis(800);


#[derive(Clone, Debug, Default, PartialEq)]
pub struct Player {
    pub id: String,
    pub name: String,
    pub title: String,
    pub by: String,
    pub playing: bool,
    pub can: Vec<Do>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Do {
    Play,
    Pause,
    Next,
    Previous,
}

impl Do {
    pub const ALL: [(&'static str, Do); 4] = [("play", Do::Play), ("pause", Do::Pause), ("next", Do::Next), ("previous", Do::Previous)];

    pub fn named(name: &str) -> Option<Do> {
        Self::ALL.iter().find(|d| d.0 == name).map(|d| d.1)
    }
}

enum Ask {
    Look,
    Do(String, Do, Sender<Result<(), String>>),
}

#[derive(Default)]
struct Seen {
    players: Vec<Player>,
    trouble: Option<String>,
    at: Option<Instant>,
    asked: bool,
}

/// The thread ends when this is dropped.
pub struct Music {
    ask: Sender<Ask>,
    seen: Arc<(Mutex<Seen>, Condvar)>,
}

impl Default for Music {
    fn default() -> Self {
        Self::new()
    }
}

impl Music {
    pub fn new() -> Self {
        let (ask, asked) = channel();
        let seen = Arc::new((Mutex::new(Seen::default()), Condvar::new()));
        let mine = seen.clone();
        std::thread::spawn(move || work(asked, &mine));
        Music { ask, seen }
    }

    /// The players, the one that is meant if none is named first. What was seen last, unless something newer comes within that time.
    pub fn players(&self, patience: Duration) -> Result<Vec<Player>, Error> {
        let old = |s: &Seen| s.at.is_none_or(|at| at.elapsed() > FRESH);
        let mut seen = self.seen.0.lock().unwrap();
        if old(&seen) {
            if !std::mem::replace(&mut seen.asked, true) {
                self.ask.send(Ask::Look)?;
            }
            seen = self.seen.1.wait_timeout_while(seen, patience, |s| old(s)).unwrap().0;
        }
        match &seen.trouble {
            Some(trouble) => Err(trouble.clone().into()),
            None => Ok(seen.players.clone()),
        }
    }

    pub fn act(&self, id: &str, what: Do, patience: Duration) -> Result<(), Error> {
        let (done, answer) = channel();
        self.ask.send(Ask::Do(id.into(), what, done))?;
        Ok(answer.recv_timeout(patience).map_err(|_| "the player does not answer")??)
    }
}

fn work(asked: Receiver<Ask>, seen: &(Mutex<Seen>, Condvar)) {
    let mut line: Option<device::Line> = None;
    let mut last = String::new(); // the one that played last
    while let Ok(ask) = asked.recv() {
        let mut with = |act: &mut dyn FnMut(&mut device::Line) -> Result<(), Error>| -> Result<(), String> {
            let done = (|| {
                if line.is_none() {
                    line = Some(device::Line::open()?);
                }
                act(line.as_mut().unwrap())
            })();
            if done.is_err() {
                line = None; // begin anew next time
            }
            done.map_err(|e: Error| e.to_string())
        };
        if let Ask::Do(id, what, answer) = ask {
            let done = with(&mut |line| line.act(&id, what));
            if done.is_ok() {
                last = id;
            }
            seen.0.lock().unwrap().at = None; // it is another picture now
            let _ = answer.send(done);
            continue;
        }
        let mut players = Vec::new();
        let done = with(&mut |line| line.players().map(|all| players = all));
        for p in &mut players {
            for text in [&mut p.name, &mut p.title, &mut p.by] {
                *text = cut(&text.split_whitespace().collect::<Vec<_>>().join(" "), 120);
            }
        }
        players.retain(|p| p.playing || !p.title.is_empty());
        if let Some(p) = players.iter().find(|p| p.playing && p.id == last).or(players.iter().find(|p| p.playing)) {
            last = p.id.clone();
        }
        players.sort_by_key(|p| (!p.playing, p.id != last));
        *seen.0.lock().unwrap() = Seen { players, trouble: done.err(), at: Some(Instant::now()), asked: false };
        seen.1.notify_all();
    }
}

/// What Windows calls a player is the id of its program: Spotify.exe, SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify, MSEdge.
#[cfg(any(windows, test))]
fn name_of(id: &str) -> String {
    let (package, app) = id.split_once('!').unwrap_or(("", id));
    let app = if app.eq_ignore_ascii_case("app") { package.split('_').next().unwrap_or_default().rsplit('.').next().unwrap_or_default() } else { app };
    let app = app.rsplit(['\\', '/']).next().unwrap_or_default();
    let app = app.strip_suffix(".exe").or(app.strip_suffix(".EXE")).unwrap_or(app);
    let known = [("308046B0AF4A39CB", "Firefox"), ("msedge", "Edge"), ("chrome", "Chrome"), ("Microsoft.ZuneMusic", "Media Player"), ("ZuneMusic", "Media Player"), ("vlc", "VLC")];
    if let Some(k) = known.iter().find(|k| app.eq_ignore_ascii_case(k.0)) {
        return k.1.into();
    }
    let mut letters = app.chars();
    letters.next().map_or("A player".into(), |first| first.to_uppercase().chain(letters).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        for (id, name) in [("Spotify.exe", "Spotify"), ("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify", "Spotify"), ("Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic", "Media Player"),
            ("308046B0AF4A39CB", "Firefox"), ("MSEdge", "Edge"), ("chrome.exe", "Chrome"), ("Some.Player_1a2b!App", "Player"), (r"C:\Tools\foobar2000.exe", "Foobar2000"), ("", "A player")] {
            assert_eq!(name_of(id), name, "{id}");
        }
    }
}
