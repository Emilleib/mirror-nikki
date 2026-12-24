//! A model the user chose: any service, or program on this computer, that speaks OpenAI's API.
use crate::Error;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader};
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

#[derive(Clone, Default)]
pub struct Service {
    pub url: String,
    pub key: String,
    pub model: String,
}

/// A whole reply: what it said, and the tools it wants, as the API wants them back.
#[derive(Default, Debug)]
pub struct Reply {
    pub text: String,
    pub calls: Vec<Value>,
    pub thoughts: String,
}

/// Host lookups by what is inside this file alone. The C library would otherwise load the system's own plugins for it,
/// which a static program must not.
pub fn plain_lookups() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        unsafe extern "C" {
            fn __nss_configure_lookup(database: *const libc::c_char, order: *const libc::c_char) -> libc::c_int;
        }
        // SAFETY: both are texts that live for ever; called before there is a second thread.
        unsafe { __nss_configure_lookup(c"hosts".as_ptr(), c"files dns".as_ptr()) };
    }
}

static TRUSTED: OnceLock<PathBuf> = OnceLock::new();

/// Where a service with a certificate of its own making has it, as HOST.pem. It is trusted for that host and for no other,
/// and that host is trusted by nothing else.
pub fn trusted_in(folder: PathBuf) {
    let _ = TRUSTED.set(folder);
}

fn split(url: &str) -> Option<(&str, &str, &str)> {
    let (scheme, rest) = url.split_once("://")?;
    let at = rest.find('/').unwrap_or(rest.len());
    Some((scheme, &rest[..at], &rest[at..]))
}

fn host_of(place: &str) -> &str {
    if place.starts_with('[') { place.split_inclusive(']').next().unwrap_or(place) } else { place.split(':').next().unwrap_or(place) }
}

/// This computer or a private network. A name that only starts like one is not nearby.
fn nearby(host: &str) -> bool {
    host == "localhost" || host == "[::1]" || host.strip_suffix(".local").is_some_and(|n| !n.is_empty() && !n.contains('.'))
        || host.parse::<Ipv4Addr>().is_ok_and(|a| a.is_loopback() || a.is_private())
}

/// Scheme, host and port: a key given for one of these must never reach another.
pub fn origin(url: &str) -> &str {
    split(url).map_or("", |(_, _, path)| &url[..url.len() - path.len()])
}

/// The address as it was typed or pasted, made into its base; or what to fix about it.
pub fn base_url(text: &str) -> Result<String, Error> {
    let text = text.trim().split(['?', '#']).next().unwrap_or_default();
    let whole = "The address must be a whole one, such as https://api.example.com/v1";
    let (scheme, place, path) = split(text).ok_or(whole)?;
    if place.contains('@') {
        return Err("Put the key in its own field, not in the address.".into());
    }
    let (scheme, place) = (scheme.to_ascii_lowercase(), place.to_ascii_lowercase());
    let host = host_of(&place);
    if host.is_empty() || !text.is_ascii() || text.contains(char::is_whitespace) {
        return Err(whole.into());
    }
    if scheme != "https" && !(scheme == "http" && nearby(host)) {
        return Err("The address must start with https, unless it is on this computer or your own network.".into());
    }
    let mut path = path.trim_end_matches('/');
    for end in ["/chat/completions", "/audio/speech", "/audio/transcriptions", "/models"] {
        path = path.strip_suffix(end).unwrap_or(path);
    }
    Ok(format!("{scheme}://{place}{path}"))
}

impl Service {
    fn host(&self) -> &str {
        split(&self.url).map_or("", |s| s.1)
    }

    fn agent(&self, answer: Duration) -> ureq::Agent {
        let mut config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .max_redirects(0) // a key goes only where they said
            .user_agent("mirror-nikki")
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_recv_response(Some(answer))
            .timeout_per_read(Some(Duration::from_secs(180)));
        if nearby(host_of(self.host())) {
            config = config.proxy(None);
        }
        let host = host_of(self.host());
        let own = TRUSTED.get().filter(|_| !host.starts_with('.')).and_then(|dir| std::fs::read(dir.join(format!("{host}.pem"))).ok());
        if let Some(own) = own.and_then(|pem| ureq::tls::Certificate::from_pem(&pem).ok()) {
            config = config.tls_config(ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::new_with_certs(&[own])).build());
        }
        config.build().into()
    }

    fn lost(&self, err: impl std::fmt::Display) -> Error {
        format!("{} is not reachable ({err}).", self.host()).into()
    }

    fn headers<B>(&self, mut ask: ureq::RequestBuilder<B>) -> ureq::RequestBuilder<B> {
        if !self.key.is_empty() {
            ask = ask.header("Authorization", format!("Bearer {}", self.key));
            if self.host() == "api.anthropic.com" { // its model list knows only its own headers
                ask = ask.header("x-api-key", &self.key).header("anthropic-version", "2023-06-01");
            }
        }
        ask
    }

    fn refusal(&self, mut given: ureq::http::Response<ureq::Body>) -> Error {
        let status = given.status().as_u16();
        let body: Value = given.body_mut().read_to_string().ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        let said = [&body["error"]["message"], &body["error"], &body["message"]].into_iter().find_map(Value::as_str).unwrap_or_default();
        let said: String = said.chars().take(300).collect();
        let why = match status {
            401 => "it refused the key".into(),
            402 => "the account has no credit left".into(),
            403 => "it does not allow this key to do that".into(),
            404 => "it does not know this address or model".into(),
            429 => "too many requests, or no credit left".into(),
            300..=399 => "it sends to another address; give that one".into(),
            _ => format!("it answered {status}"),
        };
        format!("{}: {why}{}.", self.host(), if said.is_empty() { said } else { format!(" ({said})") }).into()
    }

    pub fn models(&self) -> Result<Vec<String>, Error> {
        let ask = self.headers(self.agent(Duration::from_secs(20)).get(format!("{}/models", self.url)));
        let mut given = ask.call().map_err(|e| self.lost(e))?;
        if !given.status().is_success() {
            return Err(self.refusal(given));
        }
        let body: Value = given.body_mut().read_to_string().ok().and_then(|t| serde_json::from_str(&t).ok()).ok_or_else(|| format!("{}: that is no list of models.", self.host()))?;
        let mut names: Vec<String> = body["data"].as_array().into_iter().flatten().filter_map(|m| m["id"].as_str()).map(String::from).collect();
        names.sort();
        Ok(names)
    }

    /// One reply of the model. `piece` gets each new bit of text; `stop` ends it at the next one.
    pub fn chat(&self, messages: &[Value], tools: &[Value], stop: &AtomicBool, mut piece: impl FnMut(&str)) -> Result<Reply, Error> {
        let mut body = json!({"model": self.model, "messages": messages, "stream": true});
        if !tools.is_empty() {
            body["tools"] = tools.into();
        }
        let ask = self.headers(self.agent(Duration::from_secs(300)).post(format!("{}/chat/completions", self.url)));
        let given = ask.header("Content-Type", "application/json").send(body.to_string()).map_err(|e| self.lost(e))?;
        if !given.status().is_success() {
            return Err(self.refusal(given));
        }
        let mut reply = Reply::default();
        let mut aloud = Aloud::default();
        let mut calls: Vec<(Option<u64>, Value)> = Vec::new();
        let mut over = false;
        for line in BufReader::new(given.into_body().into_reader()).lines() {
            if stop.load(Ordering::Relaxed) {
                return Err("Stopped.".into());
            }
            let Ok(line) = line else { break };
            let Some(data) = line.strip_prefix("data:").map(str::trim).filter(|d| !d.is_empty() && *d != "[DONE]") else { continue };
            let Ok(event) = serde_json::from_str::<Value>(data) else { continue };
            if let Some(err) = event.get("error").filter(|e| !e.is_null()) {
                let said = err["message"].as_str().or(err.as_str()).unwrap_or("it failed");
                return Err(format!("{}: {}", self.host(), said.chars().take(300).collect::<String>()).into());
            }
            let choice = &event["choices"][0];
            let delta = &choice["delta"];
            if let Some(new) = delta["content"].as_str() {
                aloud.push(new, &mut |new| {
                    reply.text += new;
                    piece(new);
                });
            }
            if let Some(new) = delta["reasoning_content"].as_str() {
                reply.thoughts += new;
            }
            for part in delta["tool_calls"].as_array().into_iter().flatten() {
                collect(&mut calls, part);
            }
            over |= choice["finish_reason"].is_string();
        }
        if !over {
            return Err("The connection to the model dropped mid-reply.".into());
        }
        aloud.end(&mut |new| {
            reply.text += new;
            piece(new);
        });
        reply.calls = calls.into_iter().map(|c| c.1).collect();
        Ok(reply)
    }

    /// A sentence as sound: a wav.
    pub fn speak(&self, text: &str, voice: &str) -> Result<Vec<u8>, Error> {
        let text: String = text.chars().filter(|c| !"*_`#".contains(*c)).collect();
        if text.trim().is_empty() {
            return Ok(crate::sound::wav(&[]));
        }
        let body = json!({"model": self.model, "voice": voice, "input": text.trim(), "response_format": "wav"});
        let ask = self.headers(self.agent(Duration::from_secs(90)).post(format!("{}/audio/speech", self.url)));
        let mut given = ask.header("Content-Type", "application/json").send(body.to_string()).map_err(|e| self.lost(e))?;
        if !given.status().is_success() {
            return Err(self.refusal(given));
        }
        given.body_mut().with_config().limit(50_000_000).read_to_vec().map_err(|e| self.lost(e))
    }

    /// What was said in a wav.
    pub fn hear(&self, wav: &[u8]) -> Result<String, Error> {
        let edge = "mirror-nikki-9f2c61d07a"; // in a model's name or in sound it does not occur
        let mut body = format!("--{edge}\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\n{}\r\n--{edge}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"speech.wav\"\r\nContent-Type: audio/wav\r\n\r\n", self.model).into_bytes();
        body.extend(wav);
        body.extend(format!("\r\n--{edge}--\r\n").bytes());
        let ask = self.headers(self.agent(Duration::from_secs(90)).post(format!("{}/audio/transcriptions", self.url)));
        let mut given = ask.header("Content-Type", format!("multipart/form-data; boundary={edge}")).send(&body).map_err(|e| self.lost(e))?;
        if !given.status().is_success() {
            return Err(self.refusal(given));
        }
        let body: Value = given.body_mut().read_to_string().ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        Ok(body["text"].as_str().ok_or_else(|| format!("{}: that is no transcript.", self.host()))?.trim().to_string())
    }

    /// Whether it answers, and can use tools.
    pub fn test(&self) -> Result<String, Error> {
        let tool = json!({"type": "function", "function": {"name": "ready", "description": "Says that you are ready.",
            "parameters": {"type": "object", "properties": {"word": {"type": "string", "description": "The word yes."}}, "required": ["word"]}}});
        let ask = json!({"role": "user", "content": "Call the tool named ready with the word yes. Do not write anything."});
        let reply = self.chat(&[ask], &[tool], &AtomicBool::new(false), |_| ())?;
        let used = reply.calls.first().is_some_and(|c| c["function"]["name"] == "ready");
        Ok(if used { "It answers and can use tools." } else { "It answers, but did not use the tool it was given. Chat works, but it could not change your tasks." }.into())
    }
}

/// Calls arrive in pieces, by index; some services give none, or 0 for every call. Fields that are not known are kept: some
/// services want their own back.
fn collect(calls: &mut Vec<(Option<u64>, Value)>, part: &Value) {
    let index = part["index"].as_u64();
    let id = part["id"].as_str().filter(|i| !i.is_empty());
    let at = if index.is_none() && id.is_none() { calls.len().checked_sub(1) } else {
        calls.iter().rposition(|(i, c)| *i == index && id.is_none_or(|id| c["id"] == id))
    };
    let at = at.unwrap_or_else(|| {
        calls.push((index, json!({"type": "function", "function": {"name": "", "arguments": ""}})));
        calls.len() - 1
    });
    let call = &mut calls[at].1;
    for (name, value) in part.as_object().into_iter().flatten().filter(|(n, v)| !["index", "function"].contains(&n.as_str()) && !v.is_null()) {
        if name != "id" || id.is_some() {
            call[name] = value.clone();
        }
    }
    if let Some(name) = part["function"]["name"].as_str().filter(|n| !n.is_empty()) {
        call["function"]["name"] = name.into();
    }
    let more = match &part["function"]["arguments"] {
        Value::String(text) => text.clone(),
        Value::Object(whole) => Value::Object(whole.clone()).to_string(),
        _ => return,
    };
    call["function"]["arguments"] = (call["function"]["arguments"].as_str().unwrap_or_default().to_string() + &more).into();
}

/// Passes on what is meant to be read: some models put their thinking first, between <think> and </think>.
#[derive(Default)]
struct Aloud {
    held: String,
    passing: bool,
}

impl Aloud {
    fn push(&mut self, text: &str, emit: &mut dyn FnMut(&str)) {
        if self.passing {
            return emit(text);
        }
        self.held += text;
        let mut body = self.held.trim_start();
        if body.starts_with("<think>") {
            let Some((_, rest)) = body.split_once("</think>") else { return };
            body = rest.trim_start();
            if body.is_empty() {
                return;
            }
        } else if "<think>".starts_with(body) {
            return;
        }
        emit(body);
        self.passing = true;
    }

    fn end(&self, emit: &mut dyn FnMut(&str)) {
        let body = self.held.trim_start();
        if !self.passing && !body.is_empty() && !body.starts_with("<think>") {
            emit(body);
        }
    }
}

/// Tells the window that there is news from another thread.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        for (text, base) in [
            (" https://API.example.com/v1/ ", Some("https://api.example.com/v1")),
            ("https://api.example.com/v1/chat/completions?x=1", Some("https://api.example.com/v1")),
            ("http://localhost:11434/v1", Some("http://localhost:11434/v1")),
            ("http://192.168.1.4:80", Some("http://192.168.1.4:80")),
            ("http://[::1]:8080/v1", Some("http://[::1]:8080/v1")),
            ("http://pc.local/v1", Some("http://pc.local/v1")),
            ("http://example.com/v1", None), ("http://localhost.example.com/v1", None), ("http://10.0.0.1.example.com", None),
            ("http://8.8.8.8/v1", None), ("https://me:key@example.com", None), ("example.com/v1", None), ("ftp://localhost", None), ("https://", None), ("", None),
        ] {
            assert_eq!(base_url(text).ok().as_deref(), base, "{text}");
        }
        assert_eq!(origin("https://api.example.com:8443/v1"), "https://api.example.com:8443");
        assert_ne!(origin("https://api.example.com/v1"), origin("https://api.example.com.evil.org/v1"));
    }

    #[test]
    fn thinking_is_not_said() {
        let say = |parts: &[&str]| {
            let (mut out, mut aloud) = (String::new(), Aloud::default());
            for p in parts {
                aloud.push(p, &mut |t| out += t);
            }
            aloud.end(&mut |t| out += t);
            out
        };
        assert_eq!(say(&["<thi", "nk>hm</th", "ink>\n\nHel", "lo"]), "Hello");
        assert_eq!(say(&["<", "3 you"]), "<3 you");
        assert_eq!(say(&["<th"]), "<th");
        assert_eq!(say(&["<think>only"]), "");
    }

    #[test]
    fn calls_in_pieces() {
        let made = |parts: Value| {
            let mut calls = Vec::new();
            parts.as_array().unwrap().iter().for_each(|p| collect(&mut calls, p));
            calls.iter().map(|c| format!("{}{}", c.1["function"]["name"].as_str().unwrap(), c.1["function"]["arguments"].as_str().unwrap())).collect::<Vec<_>>()
        };
        assert_eq!(made(json!([{"index": 0, "id": "a", "function": {"name": "x", "arguments": "{\"a\""}}, {"index": 0, "function": {"arguments": ":1}"}}, {"index": 1, "id": "b", "function": {"name": "y", "arguments": "{}"}}])), ["x{\"a\":1}", "y{}"]);
        assert_eq!(made(json!([{"index": 0, "id": "a", "function": {"name": "x", "arguments": "{}"}}, {"index": 0, "id": "b", "function": {"name": "y", "arguments": "{}"}}])), ["x{}", "y{}"]);
        assert_eq!(made(json!([{"id": "a", "function": {"name": "x", "arguments": ""}}, {"function": {"arguments": "{}"}}])), ["x{}"]);
    }
}
