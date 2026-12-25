//! On Linux notifications go over D-Bus, where every program of the same user may look on. As little of D-Bus as that takes.
use super::{Notice, Teller, Told};
use crate::Error;
use std::io::{BufReader, Read, Write};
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
const LARGE: usize = 32 << 20; // of a message; they may bring pictures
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

fn connect() -> Result<UnixStream, Error> {
    let given = std::env::var("DBUS_SESSION_BUS_ADDRESS").ok().filter(|a| !a.is_empty());
    let given = given.or_else(|| Some(format!("unix:path={}/bus", std::env::var("XDG_RUNTIME_DIR").ok()?))).ok_or("this desktop has no D-Bus")?;
    let mut last: Error = "its address is of a kind this app does not know".into();
    for part in given.split(';').filter_map(|a| a.strip_prefix("unix:")) {
        for (name, value) in part.split(',').filter_map(|p| p.split_once('=')) {
            let to = match name {
                "path" => UnixStream::connect(unescape(value)),
                "abstract" => {
                    use std::os::linux::net::SocketAddrExt;
                    std::os::unix::net::SocketAddr::from_abstract_name(unescape(value)).and_then(|a| UnixStream::connect_addr(&a))
                }
                _ => continue,
            };
            match to {
                Ok(open) => return Ok(open),
                Err(err) => last = err.into(),
            }
        }
    }
    Err(last)
}

fn unescape(text: &str) -> String {
    let mut parts = text.split('%');
    let mut out = parts.next().unwrap_or_default().as_bytes().to_vec();
    for part in parts {
        match part.get(..2).and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
            Some(byte) => out.extend([&[byte], &part.as_bytes()[2..]].concat()),
            None => out.extend(part.as_bytes()),
        }
    }
    String::from_utf8_lossy(&out).into_owned()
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
    let who: String = rustix::process::getuid().as_raw().to_string().bytes().map(|b| format!("{b:02x}")).collect();
    out.write_all(format!("\0AUTH EXTERNAL {who}\r\n").as_bytes())?;
    let mut answer = Vec::new();
    while !answer.ends_with(b"\r\n") && answer.len() < 512 {
        let mut one = [0];
        bus.read_exact(&mut one)?;
        answer.push(one[0]);
    }
    if !answer.starts_with(b"OK") {
        return Err("D-Bus refuses this app".into());
    }
    out.write_all(b"BEGIN\r\n")?;
    out.write_all(&request(1, "org.freedesktop.DBus", "Hello", None))?;
    out.write_all(&request(2, "org.freedesktop.DBus.Monitoring", "BecomeMonitor", Some(&RULES)))?;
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

fn pad(out: &mut Vec<u8>, to: usize) {
    out.resize(out.len().next_multiple_of(to), 0);
}

fn put(out: &mut Vec<u8>, text: &str) {
    pad(out, 4);
    out.extend((text.len() as u32).to_le_bytes());
    out.extend(text.as_bytes());
    out.push(0);
}

/// A call to the bus itself: without arguments, or with a list of rules and a zero.
fn request(serial: u32, interface: &str, member: &str, rules: Option<&[&str]>) -> Vec<u8> {
    let mut body = Vec::new();
    if let Some(rules) = rules {
        body.extend([0; 4]);
        rules.iter().for_each(|r| put(&mut body, r));
        let long = body.len() as u32 - 4;
        body[..4].copy_from_slice(&long.to_le_bytes());
        pad(&mut body, 4);
        body.extend([0; 4]);
    }
    let mut out = vec![b'l', 1, 0, 1];
    out.extend((body.len() as u32).to_le_bytes());
    out.extend(serial.to_le_bytes());
    out.extend([0; 4]);
    for (what, kind, text) in [(1, b'o', "/org/freedesktop/DBus"), (6, b's', "org.freedesktop.DBus"), (2, b's', interface), (3, b's', member)] {
        pad(&mut out, 8);
        out.extend([what, 1, kind, 0]);
        put(&mut out, text);
    }
    if rules.is_some() {
        pad(&mut out, 8);
        out.extend(b"\x08\x01g\0\x03asu\0");
    }
    let long = out.len() as u32 - 16;
    out[12..16].copy_from_slice(&long.to_le_bytes());
    pad(&mut out, 8);
    out.extend(body);
    out
}

#[derive(Default)]
struct Message {
    kind: u8,
    reply_to: u32,
    error: String,
    member: String,
    signature: String,
    body: Vec<u8>,
}

/// The next message; none if it is of no use here.
fn message(bus: &mut impl Read) -> Result<Option<Message>, Error> {
    let mut head = [0; 16];
    bus.read_exact(&mut head)?;
    let number = |at: usize| u32::from_le_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]) as usize;
    let (long, fields) = (number(4), number(12));
    if head[0] != b'l' || fields > 1 << 20 || long > 128 << 20 {
        return Err("a message could not be read".into());
    }
    let mut raw = vec![0; fields.next_multiple_of(8)];
    bus.read_exact(&mut raw)?;
    if long > LARGE {
        std::io::copy(&mut bus.take(long as u64), &mut std::io::sink())?;
        return Ok(None);
    }
    let mut message = Message { kind: head[1], body: vec![0; long], ..Default::default() };
    bus.read_exact(&mut message.body)?;
    let mut r = Reader { raw: &raw[..fields], at: 0 };
    while r.at < fields {
        let read = (|| {
            r.align(8)?;
            Some((r.take(1)?[0], r.value(b"v", 0)?))
        })();
        match read {
            Some((3, Value::Text(t))) => message.member = t,
            Some((4, Value::Text(t))) => message.error = t,
            Some((5, Value::Number(n))) => message.reply_to = n as u32,
            Some((8, Value::Text(t))) => message.signature = t,
            Some(_) => {}
            None => return Ok(None),
        }
    }
    Ok(Some(message))
}

#[derive(Debug, PartialEq)]
enum Value {
    Text(String),
    Number(u64),
    List(Vec<Value>), // also a struct, and a pair in a dictionary
    Bytes,
}

struct Reader<'a> {
    raw: &'a [u8],
    at: usize,
}

/// How long the first whole type of a signature is.
fn one(signature: &[u8]) -> Option<usize> {
    match signature.first()? {
        b'a' => Some(1 + one(&signature[1..])?),
        open @ (b'(' | b'{') => {
            let close = if *open == b'(' { b')' } else { b'}' };
            let mut at = 1;
            while *signature.get(at)? != close {
                at += one(&signature[at..])?;
            }
            Some(at + 1)
        }
        _ => Some(1),
    }
}

impl<'a> Reader<'a> {
    fn align(&mut self, to: usize) -> Option<()> {
        self.at = self.at.next_multiple_of(to);
        (self.at <= self.raw.len()).then_some(())
    }

    fn take(&mut self, long: usize) -> Option<&'a [u8]> {
        let part = self.raw.get(self.at..self.at.checked_add(long)?)?;
        self.at += long;
        Some(part)
    }

    fn number(&mut self, long: usize) -> Option<u64> {
        self.align(long)?;
        Some(self.take(long)?.iter().rev().fold(0, |n, b| n << 8 | *b as u64))
    }

    fn text(&mut self, long: usize) -> Option<String> {
        let text = String::from_utf8_lossy(self.take(long)?).into_owned();
        self.take(1)?;
        Some(text)
    }

    /// A value of the one type that is given.
    fn value(&mut self, kind: &[u8], deep: usize) -> Option<Value> {
        if deep > 32 {
            return None;
        }
        Some(match kind.first()? {
            b'y' => Value::Number(self.number(1)?),
            b'n' | b'q' => Value::Number(self.number(2)?),
            b'b' | b'i' | b'u' | b'h' => Value::Number(self.number(4)?),
            b'x' | b't' | b'd' => Value::Number(self.number(8)?),
            b's' | b'o' => {
                let long = self.number(4)? as usize;
                Value::Text(self.text(long)?)
            }
            b'g' => {
                let long = self.number(1)? as usize;
                Value::Text(self.text(long)?)
            }
            b'v' => {
                let long = self.number(1)? as usize;
                let kind = self.text(long)?;
                (one(kind.as_bytes())? == kind.len()).then_some(())?;
                self.value(kind.as_bytes(), deep + 1)?
            }
            b'a' => {
                let long = self.number(4)? as usize;
                let kind = &kind[1..];
                self.align(if matches!(kind.first()?, b'x' | b't' | b'd' | b'(' | b'{') { 8 } else { 1 })?;
                let end = self.at.checked_add(long).filter(|e| *e <= self.raw.len())?;
                if kind == b"y" { // a picture
                    self.at = end;
                    return Some(Value::Bytes);
                }
                let mut all = Vec::new();
                while self.at < end {
                    all.push(self.value(kind, deep + 1)?);
                }
                Value::List(all)
            }
            b'(' | b'{' => {
                self.align(8)?;
                Value::List(self.values(&kind[1..kind.len() - 1], deep + 1)?)
            }
            _ => return None,
        })
    }

    fn values(&mut self, mut kinds: &[u8], deep: usize) -> Option<Vec<Value>> {
        let mut all = Vec::new();
        while !kinds.is_empty() {
            let (kind, rest) = kinds.split_at(one(kinds)?);
            all.push(self.value(kind, deep)?);
            kinds = rest;
        }
        Some(all)
    }
}

fn notice(message: &Message) -> Option<Notice> {
    let all = Reader { raw: &message.body, at: 0 }.values(message.signature.as_bytes(), 0)?;
    let text = |v: &Value| if let Value::Text(t) = v { t.clone() } else { String::new() };
    let among = |v: &Value, name: &str| -> Option<String> {
        let Value::List(pairs) = v else { return None };
        pairs.iter().find_map(|p| match p {
            Value::List(p) if p.first() == Some(&Value::Text(name.into())) => p.get(1).map(text),
            _ => None,
        })
    };
    match (message.member.as_str(), message.signature.as_str()) {
        ("Notify", "susssasa{sv}i") => {
            let hints = &all[6];
            if among(hints, "value").is_some() || among(hints, "x-canonical-private-synchronous").is_some() {
                return None; // a bar, such as the volume's
            }
            let app = Some(text(&all[0])).filter(|a| !a.trim().is_empty()).or_else(|| among(hints, "desktop-entry").map(|id| title_of(&id)))?;
            Some(Notice { app, title: unmark(&text(&all[3])), text: unmark(&text(&all[4])) })
        }
        ("AddNotification", "ssa{sv}") => Some(Notice { app: title_of(&text(&all[0])), title: among(&all[2], "title").unwrap_or_default(), text: among(&all[2], "body").unwrap_or_default() }),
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
    fn marks_and_addresses() {
        assert_eq!(unmark("<b>Tom</b> &amp; Vera: 1 < 2 &lt;3 <a href=\"x\">here</a>"), "Tom & Vera: 1 < 2 <3 here");
        assert_eq!(unescape("/tmp/a%20b%2"), "/tmp/a b2");
        assert_eq!(one(b"a{sv}i"), Some(5));
        assert_eq!(one(b"a{s"), None);
    }

    #[test]
    fn broken_messages_do_no_harm() {
        let whole = request(2, "org.freedesktop.DBus.Monitoring", "BecomeMonitor", Some(&RULES));
        let read = message(&mut &whole[..]).unwrap().unwrap();
        assert_eq!((read.member.as_str(), read.signature.as_str()), ("BecomeMonitor", "asu"));
        let all = Reader { raw: &read.body, at: 0 }.values(b"asu", 0).unwrap();
        assert_eq!(all, [Value::List(RULES.iter().map(|r| Value::Text(r.to_string())).collect()), Value::Number(0)]);
        for at in 0..whole.len() {
            for with in [0, 1, 0x7f, 0xff, b'a', b'('] {
                let mut raw = whole.clone();
                raw[at] = with;
                if let Ok(Some(m)) = message(&mut &raw[..]) {
                    let _ = notice(&m);
                    let _ = Reader { raw: &m.body, at: 0 }.values(m.signature.as_bytes(), 0);
                }
            }
        }
    }
}
