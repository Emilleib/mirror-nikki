//! Players on a D-Bus of the test's own, played by a small Python program.
#![cfg(target_os = "linux")]
mod bus;
mod hand;
use bus::bus;
use hand::Hand;
use mirror_nikki::modules::{Module, Store, find};
use mirror_nikki::panel::desk::Desk;
use mirror_nikki::panel::theme::look;
use serde_json::json;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// One player: its id, its name, whether it plays. "Mute" never answers, "Last" has nothing after its song.
const PLAYER: &str = r#"
import sys, time, dbus, dbus.service
from dbus.mainloop.glib import DBusGMainLoop
from gi.repository import GLib
DBusGMainLoop(set_as_default=True)
id, name, plays = sys.argv[1], sys.argv[2], sys.argv[3] == "yes"
P = "org.mpris.MediaPlayer2.Player"
class It(dbus.service.Object):
    at = 1
    @dbus.service.method("org.freedesktop.DBus.Properties", in_signature="s", out_signature="a{sv}")
    def GetAll(self, which):
        if name == "Mute": time.sleep(60)
        if which != P: return {"Identity": name, "SupportedMimeTypes": dbus.Array(["audio/ogg"], signature="s")}
        song = dbus.Dictionary({"xesam:title": "Song  %d" % self.at, "xesam:artist": dbus.Array(["Ann", "Bob"], signature="s"), "mpris:length": dbus.Int64(5), "xesam:userRating": 0.5}, signature="sv")
        return {"PlaybackStatus": "Playing" if self.plays else "Paused", "Metadata": song, "Volume": 1.0, "CanControl": True, "CanPlay": True, "CanPause": True, "CanGoNext": name != "Last", "CanGoPrevious": False}
    @dbus.service.method(P)
    def Play(self): self.plays = True
    @dbus.service.method(P)
    def Pause(self): self.plays = False
    @dbus.service.method(P)
    def Next(self): self.at += 1
bus = dbus.SessionBus()
named = dbus.service.BusName("org.mpris.MediaPlayer2." + id, bus)
it = It(bus, "/org/mpris/MediaPlayer2"); it.plays = plays
print("here", flush=True)
GLib.MainLoop().run()
"#;

struct Player(Child);

impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn player(id: &str, name: &str, plays: &str) -> Option<Player> {
    let mut child = Command::new("/usr/bin/python3").args(["-c", PLAYER, id, name, plays]).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();
    let player = Player(child);
    (line.trim() == "here").then_some(player)
}

#[test]
fn players() {
    let mut h = Hand::new("music");
    let Some(bus) = bus(&h.folder) else { return eprintln!("no dbus-daemon here") };
    // SAFETY: the only test in this program, and before any thread of it reads the environment.
    unsafe { std::env::set_var("DBUS_SESSION_BUS_ADDRESS", &bus.1) };
    std::fs::write(h.folder.join("settings.json"), json!({"on": {"music": ""}, "tab": "music"}).to_string()).unwrap();
    h.desk = Desk::new(&h.folder, Arc::new(|| ()));
    h.give(vec![]);
    assert!(h.sees("Nothing is playing. Start something in a player or a browser, and it shows up here."), "{:?}", h.texts());
    let card = find(&h.folder.join("modules")).0.into_iter().find(|c| c.id == "music").unwrap();
    let m = Module::start(card, Store::File(h.folder.join("kept/music.json")), look("sky")).unwrap();
    let call = |args| m.run("music_control", &args);
    assert_eq!(m.now().as_deref(), Some("No player is open."));
    assert!(call(json!({"action": "play"})).err().unwrap().to_string().contains("no player is open"));

    let Some(_tunes) = player("tunes", "Tunes", "yes") else { return eprintln!("no Python with dbus and gi here") };
    let web = player("browser.instance_1_2", "Web", "no").unwrap();
    h.wait("Song 1");
    assert!(h.sees("Ann, Bob · Tunes") && h.sees("Pause") && h.sees("Next") && !h.sees("Previous"), "{:?}", h.texts());
    h.wait("Ann, Bob · Web");
    h.picture("music");
    h.click("Next"); // of the first, which is the one that plays
    h.wait("Song 2");
    h.click("Pause");
    h.until("both paused", |h| h.seen.iter().filter(|s| s.0 == "Play").count() == 2);

    // By the assistant. Without a name it is the one that played last.
    let fresh = || { std::thread::sleep(Duration::from_millis(900)); m.now().unwrap() };
    assert_eq!(call(json!({"action": "play", "player": "tunes"})).unwrap().did.as_deref(), Some("Playing: Tunes"));
    assert_eq!(fresh(), "Tunes, playing: \"Song 2\" by \"Ann, Bob\"\nWeb, paused: \"Song 1\" by \"Ann, Bob\"");
    assert!(!call(json!({"action": "play"})).unwrap().changed);
    call(json!({"action": "play", "player": "Web"})).unwrap();
    assert_eq!(call(json!({"action": "pause"})).unwrap().did.as_deref(), Some("Paused: Web and Tunes"));
    let now = fresh();
    assert!(!now.contains("playing"), "{now}");
    assert!(!call(json!({"action": "pause"})).unwrap().changed);
    assert_eq!(call(json!({"action": "play"})).unwrap().did.as_deref(), Some("Playing: Tunes"));
    assert!(call(json!({"action": "previous"})).err().unwrap().to_string().contains("does not offer previous"));
    assert!(call(json!({"action": "play", "player": "Vinyl"})).err().unwrap().to_string().contains("There is: Tunes, Web"));
    assert!(call(json!({"action": "louder"})).is_err());

    // One that never answers holds up neither the others nor the page.
    let _mute = player("mute", "Mute", "yes").unwrap();
    drop(web);
    assert_eq!(fresh(), "Tunes, playing: \"Song 2\" by \"Ann, Bob\"");
    let begun = Instant::now();
    h.give(vec![]);
    assert!(begun.elapsed() < Duration::from_millis(400), "{:?}", begun.elapsed());
    assert_eq!(call(json!({"action": "next"})).unwrap().did.as_deref(), Some("Skipped: Tunes"));

    // Without the bus there is an error, and nothing else.
    drop(bus);
    h.until("an error", |h| h.texts().iter().any(|t| t.contains("Connection refused") || t.contains("No such file")));
    assert!(!h.texts().iter().any(|t| t.contains("traceback") || t.contains("runtime error")), "{:?}", h.texts());
    h.picture("music-gone");
    assert!(call(json!({"action": "next"})).is_err());
}

/// What is open on this computer. It only looks, and tells no titles.
#[test]
#[ignore]
fn real() {
    let all = mirror_nikki::music::Music::new().players(Duration::from_secs(3)).unwrap();
    all.iter().for_each(|p| println!("{} playing={} title={} by={} can={:?}", p.name, p.playing, !p.title.is_empty(), !p.by.is_empty(), p.can));
}

/// With a real model, where LIVE names one of an Ollama on this computer, and a stand-in for the player.
#[test]
#[ignore]
fn live() {
    let model = std::env::var("LIVE").unwrap();
    let mut h = Hand::new("music-live");
    let bus = bus(&h.folder).unwrap();
    // SAFETY: run alone, and before any thread of it reads the environment.
    unsafe { std::env::set_var("DBUS_SESSION_BUS_ADDRESS", &bus.1) };
    let _tunes = player("tunes", "Tunes", "yes").unwrap();
    std::fs::write(h.folder.join("llm.json"), json!({"url": "http://localhost:11434/v1", "model": model}).to_string()).unwrap();
    std::fs::write(h.folder.join("settings.json"), json!({"on": {"music": "", "llm": "", "chat": ""}, "tab": "chat"}).to_string()).unwrap();
    h.desk = Desk::new(&h.folder, Arc::new(|| ()));
    h.give(vec![]);
    for words in ["quiet please, the baby sleeps", "she is awake, you can go on", "how was your day?"] {
        h.click("Write to Nikki…");
        h.write(words);
        h.key(egui::Key::Enter);
        let begun = Instant::now();
        while !h.sees("Send") && begun.elapsed().as_secs() < 60 {
            h.desk.work();
            h.give(vec![]);
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    let chats: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(h.folder.join("chats.json")).unwrap()).unwrap();
    for l in chats["chats"][0]["lines"].as_array().unwrap() {
        println!("LINE {}: {}", l["role"].as_str().unwrap(), l["text"].as_str().unwrap());
    }
}
