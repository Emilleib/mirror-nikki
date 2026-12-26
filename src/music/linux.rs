//! On Linux players and browsers are on D-Bus, by an agreement named MPRIS.
use super::{Do, Player};
use crate::Error;
use crate::system::bus::{BUS, Message, To, Value, connect, greet, message, request, texts};
use std::collections::HashMap;
use std::io::{BufReader, ErrorKind, Write};
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

pub const HERE: bool = true;
const NAMES: &str = "org.mpris.MediaPlayer2.";
const PATH: &str = "/org/mpris/MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
const PATIENCE: Duration = Duration::from_millis(500); // for all of them together
const MOST: usize = 20;

pub struct Line {
    out: UnixStream,
    bus: BufReader<UnixStream>,
    serial: u32,
    broken: bool, // it stopped within a message
}

impl Line {
    pub fn open() -> Result<Self, Error> {
        let mut out = connect()?;
        out.set_read_timeout(Some(PATIENCE))?;
        out.set_write_timeout(Some(PATIENCE))?;
        let mut bus = BufReader::new(out.try_clone()?);
        greet(&mut out, &mut bus)?;
        Ok(Line { out, bus, serial: 1, broken: false })
    }

    fn call(&mut self, to: To, args: &[&str]) -> Result<u32, Error> {
        self.serial += 1;
        self.out.write_all(&request(self.serial, to, &"s".repeat(args.len()), &texts(args)))?;
        Ok(self.serial)
    }

    /// The answers to these calls, as many as come in time.
    fn answers(&mut self, to: &[u32]) -> Result<HashMap<u32, Message>, Error> {
        let (end, mut all) = (Instant::now() + PATIENCE, HashMap::new());
        while all.len() < to.len() {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                self.broken = true;
                break;
            }
            self.out.set_read_timeout(Some(left))?;
            match message(&mut self.bus) {
                Ok(Some(m)) if matches!(m.kind, 2 | 3) && to.contains(&m.reply_to) => drop(all.insert(m.reply_to, m)),
                Ok(_) => {}
                Err(err) if err.downcast_ref::<std::io::Error>().is_some_and(|e| matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut)) => {
                    self.broken = true;
                    break;
                }
                Err(err) => return Err(err),
            }
        }
        Ok(all)
    }

    /// Whatever a slow player still says would be in the way.
    fn renew(&mut self) -> Result<(), Error> {
        if self.broken {
            *self = Line::open()?;
        }
        Ok(())
    }

    pub fn players(&mut self) -> Result<Vec<Player>, Error> {
        self.renew()?;
        let asked = self.call([BUS, "/org/freedesktop/DBus", BUS, "ListNames"], &[])?;
        let names = self.answers(&[asked])?.remove(&asked).and_then(|m| m.values()).ok_or("D-Bus does not answer")?;
        let Some(Value::List(names)) = names.first() else { return Err("D-Bus does not answer".into()) };
        // playerctld only repeats another one.
        let ids: Vec<String> = names.iter().map(Value::text).filter(|n| n.strip_prefix(NAMES).is_some_and(|n| n != "playerctld")).take(MOST).collect();
        let mut calls = Vec::new();
        for id in &ids {
            let to = [id, PATH, "org.freedesktop.DBus.Properties", "GetAll"];
            calls.push((self.call(to, &[PLAYER])?, self.call(to, &["org.mpris.MediaPlayer2"])?));
        }
        let mut given = self.answers(&calls.iter().flat_map(|c| [c.0, c.1]).collect::<Vec<_>>())?;
        let mut read = |serial| given.remove(&serial).filter(|m| m.kind == 2)?.values()?.into_iter().next();
        Ok(ids.into_iter().zip(calls).filter_map(|(id, (state, about))| {
            let about = read(about);
            Some(player(id, &read(state)?, about.as_ref()))
        }).collect())
    }

    pub fn act(&mut self, id: &str, what: Do) -> Result<(), Error> {
        self.renew()?;
        let member = match what {
            Do::Play => "Play",
            Do::Pause => "Pause",
            Do::Next => "Next",
            Do::Previous => "Previous",
        };
        let asked = self.call([id, PATH, PLAYER, member], &[])?;
        match self.answers(&[asked])?.remove(&asked) {
            Some(m) if m.kind == 2 => Ok(()),
            Some(m) => Err(format!("the player refuses: {}", m.error).into()),
            None => Err("the player does not answer".into()),
        }
    }
}

fn player(id: String, state: &Value, about: Option<&Value>) -> Player {
    let text = |v: Option<&Value>| v.map(Value::text).unwrap_or_default();
    let song = |name: &str| state.among("Metadata").and_then(|m| m.among(name));
    let by = match song("xesam:artist") {
        Some(Value::List(all)) => all.iter().map(Value::text).filter(|t| !t.is_empty()).collect::<Vec<_>>().join(", "),
        one => text(one),
    };
    let playing = text(state.among("PlaybackStatus")) == "Playing";
    let may = |name: &str| state.among(name).is_none_or(|v| *v != Value::Number(0));
    let can = [(Do::Play, "CanPlay"), (Do::Pause, "CanPause"), (Do::Next, "CanGoNext"), (Do::Previous, "CanGoPrevious")];
    let can = can.into_iter().filter(|c| may("CanControl") && may(c.1)).map(|c| c.0).collect();
    let name = Some(text(about.and_then(|a| a.among("Identity")))).filter(|n| !n.trim().is_empty());
    let name = name.unwrap_or_else(|| id[NAMES.len()..].split('.').next().unwrap_or_default().into());
    // Without a title there is at least the file or page it is from.
    let title = Some(text(song("xesam:title"))).filter(|t| !t.trim().is_empty()).unwrap_or_else(|| text(song("xesam:url")).trim_end_matches('/').rsplit('/').next().unwrap_or_default().into());
    Player { id, name, title, by, playing, can }
}
