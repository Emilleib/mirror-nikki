//! Notifications of other apps, over a D-Bus of the test's own.
#![cfg(target_os = "linux")]
mod hand;
mod service;
use hand::Hand;
use mirror_nikki::panel::desk::Desk;
use serde_json::json;
use service::pretend;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

/// Ends with the test.
struct Bus(Child, String);

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn bus(folder: &std::path::Path) -> Option<Bus> {
    std::fs::create_dir_all(folder).unwrap();
    let conf = folder.join("bus.conf"); // without folders of services, so that it starts nothing
    std::fs::write(&conf, format!(r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig><type>session</type><listen>unix:path={}/bus</listen><auth>EXTERNAL</auth><policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>"#, folder.display())).unwrap();
    let mut child = Command::new("dbus-daemon").arg("--nofork").arg("--print-address").arg(format!("--config-file={}", conf.display())).stdout(Stdio::piped()).spawn().ok()?;
    let mut address = String::new();
    BufReader::new(child.stdout.take().unwrap()).read_line(&mut address).unwrap();
    Some(Bus(child, address.trim().into()))
}

impl Bus {
    fn call(&self, to: &str, path: &str, method: &str, args: &[&str]) {
        // Nobody is there to take it, so it fails; it went over the bus all the same.
        let _ = Command::new("gdbus").args(["call", "--session", "--timeout", "2", "--dest", to, "--object-path", path, "--method", method]).args(args)
            .env("DBUS_SESSION_BUS_ADDRESS", &self.1).stdout(Stdio::null()).stderr(Stdio::null()).status().unwrap();
    }

    fn notify(&self, app: &str, title: &str, text: &str, hints: &str) {
        self.call("org.freedesktop.Notifications", "/org/freedesktop/Notifications", "org.freedesktop.Notifications.Notify", &[app, "uint32 0", "", title, text, "@as []", &format!("@a{{sv}} {hints}"), "int32 5000"]);
    }
}

#[test]
fn what_other_apps_announce() {
    let mut h = Hand::new("notices");
    let Some(bus) = bus(&h.folder) else { return eprintln!("no dbus-daemon here") };
    if Command::new("gdbus").arg("help").output().is_err() {
        return eprintln!("no gdbus here");
    }
    // SAFETY: the only test in this program, and before any thread of it reads the environment.
    unsafe { std::env::set_var("DBUS_SESSION_BUS_ADDRESS", &bus.1) };
    let voice = pretend(vec![(200, "no sound".into()), (200, "no sound".into())]);
    std::fs::write(h.folder.join("llm.json"), json!({"url": voice.url, "model": "pretend", "voice": {"model": "loud", "voice": "vera"}}).to_string()).unwrap();
    std::fs::write(h.folder.join("settings.json"), json!({"on": {"llm": "", "chat": "", "voice": ""}, "tab": "more"}).to_string()).unwrap();
    h.desk = Desk::new(&h.folder, Arc::new(|| ()));
    h.give(vec![]);
    h.click("Notifications");
    let tab = h.seen.iter().find(|s| s.0 == "Notifications").unwrap().1.center();
    h.click_at(tab);
    assert!(h.sees("Nothing is called out yet"), "{:?}", h.texts());

    // Until the app is on the bus nothing arrives, so it is told again.
    for _ in 0..40 {
        bus.notify("Chess", "Vera", "Your <b>move</b>", "{}");
        h.desk.work();
        h.give(vec![]);
        if h.sees("Chess") {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    bus.notify("Sound", "Volume", "", "{'value': <int32 40>}");
    bus.call("org.gtk.Notifications", "/org/gtk/Notifications", "org.gtk.Notifications.AddNotification", &["org.example.Post", "one", "{'title': <'Tom'>, 'body': <'Hello'>, 'priority': <'high'>}"]);
    h.wait("Post");
    assert!(!h.sees("Sound") && h.desk.talk.unheard.is_none() && voice.heard.lock().unwrap().is_empty());
    h.click("Chess");
    h.click("Only with these words: urgent, ABC-");
    h.write("move, check");
    h.picture("notices");
    let kept: serde_json::Value = serde_json::from_slice(&std::fs::read(h.folder.join("kept/notifications.json")).unwrap()).unwrap();
    assert_eq!(kept, json!({"apps": [{"name": "Chess", "words": "move, check", "text": false}]}));

    h.click("More"); // the tab itself needs no note
    std::thread::sleep(Duration::from_secs(3)); // the same words sooner would be the same notification
    bus.notify("Chess", "Vera", "Good game!", "{'image-data': <(1, 1, 3, false, 8, 3, [byte 1, 2, 3])>}");
    bus.notify("Chess", "Vera", "Your <b>move</b>", "{'image-data': <(1, 1, 3, false, 8, 3, [byte 1, 2, 3])>}");
    h.until("called out", |h| h.desk.talk.unheard.is_some());
    assert_eq!(h.desk.talk.unheard, Some(("notifications".into(), "Chess: Vera".into())));
    h.until("said", |_| !voice.heard.lock().unwrap().is_empty());
    let said = voice.heard.lock().unwrap()[0].body["input"].as_str().unwrap().to_string();
    assert!(said.contains("Chess") && said.contains("Vera") && !said.contains("move"), "{said}");

    h.reach("Notifications");
    let row = h.seen.iter().rfind(|s| s.0 == "Notifications").unwrap().1.center();
    h.click_at(row); // off
    assert!(h.desk.talk.unheard.is_none() && !h.desk.tabs().any(|c| c.id == "notifications"));
}
