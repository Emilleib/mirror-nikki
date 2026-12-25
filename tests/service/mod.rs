//! A pretend LLM service that says what it is told to and writes down what it was asked.
#![allow(dead_code)]
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

pub struct Heard {
    pub path: String,
    pub key: String,
    pub body: Value,
    pub raw: Vec<u8>,
}

#[derive(Clone)]
pub struct Pretend {
    pub url: String,
    pub heard: Arc<Mutex<Vec<Heard>>>,
}

/// Each answer in turn: a status and its body. A body that ends in "…" is never finished.
pub fn pretend(answers: Vec<(u16, String)>) -> Pretend {
    let door = TcpListener::bind("127.0.0.1:0").unwrap();
    let it = Pretend { url: format!("http://{}/v1", door.local_addr().unwrap()), heard: Arc::default() };
    let heard = it.heard.clone();
    std::thread::spawn(move || {
        for (status, body) in answers {
            let (stream, _) = door.accept().unwrap();
            let mut read = BufReader::new(stream.try_clone().unwrap());
            let (mut first, mut key, mut long) = (String::new(), String::new(), 0);
            read.read_line(&mut first).unwrap();
            loop {
                let mut line = String::new();
                read.read_line(&mut line).unwrap();
                match line.trim().split_once(": ") {
                    Some((n, v)) if n.eq_ignore_ascii_case("authorization") => key = v.into(),
                    Some((n, v)) if n.eq_ignore_ascii_case("content-length") => long = v.parse().unwrap(),
                    Some(_) => {}
                    None => break,
                }
            }
            let mut asked = vec![0; long];
            read.read_exact(&mut asked).unwrap();
            heard.lock().unwrap().push(Heard { path: first.split(' ').nth(1).unwrap().into(), key, body: serde_json::from_slice(&asked).unwrap_or_default(), raw: asked });
            let mut stream = stream;
            let _ = write!(stream, "HTTP/1.1 {status} x\r\nConnection: close\r\nLocation: http://127.0.0.1:1/\r\n\r\n");
            match body.strip_suffix('…') {
                None => drop(stream.write_all(body.as_bytes())),
                Some(body) => while stream.write_all(body.as_bytes()).is_ok() {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                },
            }
        }
    });
    it
}

pub fn event(delta: Value, end: Option<&str>) -> String {
    format!("data: {}\n\n", json!({"choices": [{"index": 0, "delta": delta, "finish_reason": end}]}))
}

pub fn say(text: &str) -> (u16, String) {
    let half = text.char_indices().nth(text.chars().count() / 2).unwrap().0;
    (200, event(json!({"content": &text[..half]}), None) + &event(json!({"content": &text[half..]}), None) + &event(json!({}), Some("stop")) + "data: [DONE]\n\n")
}

pub fn call(name: &str, args: Value) -> (u16, String) {
    let args = args.to_string();
    (200, event(json!({"tool_calls": [{"index": 0, "id": "c1", "function": {"name": name, "arguments": &args[..1]}}]}), None)
        + &event(json!({"tool_calls": [{"index": 0, "function": {"arguments": &args[1..]}}]}), None) + &event(json!({}), Some("tool_calls")))
}
