//! As little of D-Bus as this app needs: over it, programs of a Linux desktop talk with each other.
use crate::Error;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;

pub const BUS: &str = "org.freedesktop.DBus";
const LARGE: usize = 32 << 20; // of a message; they may bring pictures

pub fn connect() -> Result<UnixStream, Error> {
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

/// Says who we are, after which the bus takes calls. The first of them, number 1, is made here, as the bus wants it.
pub fn greet(out: &mut UnixStream, bus: &mut impl Read) -> Result<(), Error> {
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
    Ok(out.write_all(&request(1, [BUS, "/org/freedesktop/DBus", BUS, "Hello"], "", &[]))?)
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

/// What a call is for: who, where, of what kind, and its name.
pub type To<'a> = [&'a str; 4];

/// A call with arguments of these kinds. Nobody is started to take it.
pub fn request(serial: u32, [who, path, interface, member]: To, kinds: &str, body: &[u8]) -> Vec<u8> {
    let mut out = vec![b'l', 1, 2, 1];
    out.extend((body.len() as u32).to_le_bytes());
    out.extend(serial.to_le_bytes());
    out.extend([0; 4]);
    for (what, kind, text) in [(1, b'o', path), (6, b's', who), (2, b's', interface), (3, b's', member)] {
        pad(&mut out, 8);
        out.extend([what, 1, kind, 0]);
        put(&mut out, text);
    }
    if !kinds.is_empty() {
        pad(&mut out, 8);
        out.extend([8, 1, b'g', 0, kinds.len() as u8]);
        out.extend(kinds.as_bytes());
        out.push(0);
    }
    let long = out.len() as u32 - 16;
    out[12..16].copy_from_slice(&long.to_le_bytes());
    pad(&mut out, 8);
    out.extend(body);
    out
}

/// Texts as arguments.
pub fn texts(all: &[&str]) -> Vec<u8> {
    let mut body = Vec::new();
    all.iter().for_each(|t| put(&mut body, t));
    body
}

/// Rules and a zero, as BecomeMonitor wants them.
pub fn rules(all: &[&str]) -> Vec<u8> {
    let mut body = vec![0; 4];
    all.iter().for_each(|r| put(&mut body, r));
    let long = body.len() as u32 - 4;
    body[..4].copy_from_slice(&long.to_le_bytes());
    pad(&mut body, 4);
    body.extend([0; 4]);
    body
}

#[derive(Default)]
pub struct Message {
    pub kind: u8,
    pub reply_to: u32,
    pub error: String,
    pub member: String,
    pub signature: String,
    pub body: Vec<u8>,
}

/// The next message; none if it is of no use here.
pub fn message(bus: &mut impl Read) -> Result<Option<Message>, Error> {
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
pub enum Value {
    Text(String),
    Number(u64),
    List(Vec<Value>), // also a struct, and a pair in a dictionary
    Bytes,
}

impl Message {
    pub fn values(&self) -> Option<Vec<Value>> {
        Reader { raw: &self.body, at: 0 }.values(self.signature.as_bytes(), 0)
    }
}

impl Value {
    pub fn text(&self) -> String {
        if let Value::Text(t) = self { t.clone() } else { String::new() }
    }

    /// What a dictionary has under this name.
    pub fn among(&self, name: &str) -> Option<&Value> {
        let Value::List(pairs) = self else { return None };
        pairs.iter().find_map(|p| match p {
            Value::List(p) if p.first() == Some(&Value::Text(name.into())) => p.get(1),
            _ => None,
        })
    }
}

pub struct Reader<'a> {
    pub raw: &'a [u8],
    pub at: usize,
}

/// How long the first whole type of a signature is.
pub fn one(signature: &[u8]) -> Option<usize> {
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

    pub fn values(&mut self, mut kinds: &[u8], deep: usize) -> Option<Vec<Value>> {
        let mut all = Vec::new();
        while !kinds.is_empty() {
            let (kind, rest) = kinds.split_at(one(kinds)?);
            all.push(self.value(kind, deep)?);
            kinds = rest;
        }
        Some(all)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_and_kinds() {
        assert_eq!(unescape("/tmp/a%20b%2"), "/tmp/a b2");
        assert_eq!(one(b"a{sv}i"), Some(5));
        assert_eq!(one(b"a{s"), None);
    }
}
