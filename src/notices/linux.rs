//! On Linux notifications go over D-Bus, where every program of the same user may look on.
use super::{Notice, Teller, Told};
use crate::Error;
use crate::system::bus::{BUS, Message, Value, connect, greet, message, request, rules};
use std::io::{BufReader, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const HERE: bool = true;
const RULES: [&str; 2] = [
    "type='method_call',interface='org.freedesktop.Notifications',member='Notify'",
    "type='method_call',interface='org.gtk.Notifications',member='AddNotification'",
];
const AGAIN: Duration = Duration::from_secs(10);

/// The open line, to end it from outside, and whether that was done.
#[derive(Default)]
struct Line(Mutex<(Option<UnixStream>, bool)>);

pub struct Watch(Arc<Line>);

impl Watch {
    pub(super) fn start(teller: Teller) -> Self {
        let line = Arc::new(Line::default());
        let mine = line.clone();
        std::thread::spawn(move || {
            let mut troubled = false;
            while !mine.0.lock().unwrap().1 {
                let Err(err) = watch(&teller, &mine) else { return };
                if mine.0.lock().unwrap().1 || !std::mem::replace(&mut troubled, true) && !teller.tell(Told::Trouble(format!("The desktop's notifications cannot be followed: {err}"))) {
                    return;
                }
                std::thread::sleep(AGAIN);
            }
        });
        Watch(line)
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        let mut line = self.0.0.lock().unwrap();
        line.1 = true;
        if let Some(open) = &line.0 {
            let _ = open.shutdown(Shutdown::Both);
        }
    }
}

fn watch(teller: &Teller, line: &Line) -> Result<(), Error> {
    let mut out = connect()?;
    {
        let mut line = line.0.lock().unwrap();
        if line.1 {
            return Ok(());
        }
        line.0 = Some(out.try_clone()?);
    }
    let mut bus = BufReader::new(out.try_clone()?);
    greet(&mut out, &mut bus)?;
    out.write_all(&request(2, [BUS, "/org/freedesktop/DBus", "org.freedesktop.DBus.Monitoring", "BecomeMonitor"], "asu", &rules(&RULES)))?;
    loop {
        let Some(message) = message(&mut bus)? else { continue };
        match message.kind {
            1 => if let Some(notice) = notice(&message) && !teller.tell(Told::Came(notice)) {
                return Ok(());
            },
            2 if message.reply_to == 2 => if !teller.tell(Told::Well("Listening to the notifications of this desktop.".into())) {
                return Ok(());
            },
            3 if message.reply_to != 0 => return Err(format!("D-Bus says {}", message.error).into()),
            _ => {}
        }
    }
}

fn notice(message: &Message) -> Option<Notice> {
    let all = message.values()?;
    let among = |v: &Value, name: &str| v.among(name).map(Value::text);
    match (message.member.as_str(), message.signature.as_str()) {
        ("Notify", "susssasa{sv}i") => {
            let hints = &all[6];
            if among(hints, "value").is_some() || among(hints, "x-canonical-private-synchronous").is_some() {
                return None; // a bar, such as the volume's
            }
            let app = Some(all[0].text()).filter(|a| !a.trim().is_empty()).or_else(|| among(hints, "desktop-entry").map(|id| title_of(&id)))?;
            Some(Notice { app, title: unmark(&all[3].text()), text: unmark(&all[4].text()) })
        }
        ("AddNotification", "ssa{sv}") => Some(Notice { app: title_of(&all[0].text()), title: among(&all[2], "title").unwrap_or_default(), text: among(&all[2], "body").unwrap_or_default() }),
        _ => None,
    }
}

/// The texts may have a few marks as a web page has them.
fn unmark(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find('<') {
        out += &rest[..at];
        let is_mark = rest[at + 1..].starts_with(|c: char| c == '/' || c.is_ascii_alphabetic());
        match rest[at..].find('>').filter(|_| is_mark) {
            Some(end) => rest = &rest[at + end + 1..],
            None => (out, rest) = (out + "<", &rest[at + 1..]),
        }
    }
    out += rest;
    [("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&apos;", "'"), ("&#39;", "'"), ("&amp;", "&")].iter().fold(out, |t, (from, to)| t.replace(from, to))
}

/// What the app with that id is called in the menu.
fn title_of(id: &str) -> String {
    let id = id.trim_end_matches(".desktop");
    let own = std::env::var("XDG_DATA_HOME").ok().filter(|d| !d.is_empty()).map(PathBuf::from).unwrap_or_else(|| crate::system::home().join(".local/share"));
    let dirs = std::env::var("XDG_DATA_DIRS").ok().filter(|d| !d.is_empty()).unwrap_or("/usr/local/share:/usr/share".into());
    let named = (!id.contains('/')).then(|| {
        [own].into_iter().chain(std::env::split_paths(&dirs)).find_map(|dir| {
            let file = std::fs::read_to_string(dir.join("applications").join(format!("{id}.desktop"))).ok()?;
            file.lines().find_map(|l| l.strip_prefix("Name=")).map(|n| n.trim().to_string())
        })
    });
    named.flatten().filter(|n| !n.is_empty()).unwrap_or_else(|| id.rsplit('.').next().unwrap_or(id).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks() {
        assert_eq!(unmark("<b>Tom</b> &amp; Vera: 1 < 2 &lt;3 <a href=\"x\">here</a>"), "Tom & Vera: 1 < 2 <3 here");
    }

    #[test]
    fn broken_messages_do_no_harm() {
        let whole = request(2, [BUS, "/", "org.freedesktop.DBus.Monitoring", "BecomeMonitor"], "asu", &rules(&RULES));
        let read = message(&mut &whole[..]).unwrap().unwrap();
        assert_eq!((read.member.as_str(), read.signature.as_str()), ("BecomeMonitor", "asu"));
        let all = read.values().unwrap();
        assert_eq!(all, [Value::List(RULES.iter().map(|r| Value::Text(r.to_string())).collect()), Value::Number(0)]);
        for at in 0..whole.len() {
            for with in [0, 1, 0x7f, 0xff, b'a', b'('] {
                let mut raw = whole.clone();
                raw[at] = with;
                if let Ok(Some(m)) = message(&mut &raw[..]) {
                    let _ = notice(&m);
                    let _ = m.values();
                }
            }
        }
    }
}
