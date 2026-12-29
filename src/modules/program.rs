//! Modules that are programs: MCP servers that talk over stdin and stdout. Each runs beside the app, so a broken one cannot take it
//! down, and nothing here makes the window wait: starting and calling happen on threads.
use crate::chat::mind::search_path;
use crate::Error;
use crate::modules::Card;
use crate::chat::service::Wake;
use crate::chat::turn::{Done, Undo};
use crate::system::{self, Group};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const START: Duration = Duration::from_secs(60); // npx may have to fetch it first
const CALL: Duration = Duration::from_secs(120);
pub const PAGE_AGAIN: Duration = Duration::from_secs(3);
const LOOK_TIME: Duration = Duration::from_secs(3);
const TICK: Duration = Duration::from_millis(50);
const LINE: u64 = 5_000_000;
const RESULT: usize = 12_000;
/// Something a program has to say unasked.
pub enum News {
    Say(String), // aloud, and nothing more
    Remark { text: String, about: String, now: bool }, // said by the assistant, to begin a talk; `about` is for the assistant alone; `now`: they asked for it
    Ask(String), // the assistant is to say something, and this tells what about
}

const LOOK: &str = "look"; // not the model's: its text is put before every message
const PAGE: &str = "page"; // for its tab: a text for the user alone
const CONSOLE: &str = "console"; // for its tab too: lines typed and what came of them
const ENTER: &str = "enter"; // what the user types there
pub const CONSOLE_AGAIN: Duration = Duration::from_millis(500);
const BACK: &str = "take_back"; // nor is this: the user's Undo
const TRIGGERS: &str = "triggers"; // what it can be made to start at a set time
const TRIGGER: &str = "trigger"; // starts one of those; the user has allowed it before

#[derive(Clone)]
struct Tool {
    shown: String, // as the model knows it
    real: String,
    title: String,
    about: String,
    schema: Value,
    reads: bool, // changes nothing
    asks: bool, // it puts it before the user itself, with more to say
    later: bool, // takes long: it goes on in the background
    button: String, // for the user, under More
}

impl Tool {
    fn hidden(&self) -> bool {
        [LOOK, PAGE, CONSOLE, ENTER, BACK, TRIGGERS, TRIGGER].contains(&self.real.as_str())
    }
}

/// Something a program wants from the user while it works. What they give goes back when they say yes.
#[derive(Clone)]
pub struct Wish {
    id: Value,
    pub title: String,
    pub detail: String,
    pub fields: Vec<Field>,
    pub seen: bool,
}

#[derive(Clone)]
pub struct Field {
    name: String,
    pub title: String,
    pub given: Given,
}

#[derive(Clone)]
pub enum Given {
    Tick(bool),
    Text(String),
}

/// Something a program can start at a set time, by the name it goes by.
#[derive(Clone, Debug, PartialEq)]
pub struct Trigger {
    pub module: String,
    pub name: String,
    pub title: String,
}

/// What it says it is at.
pub type Doing = Arc<Mutex<String>>;

/// Lines that were entered somewhere, such as in a shell, by the user or the assistant.
#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Console {
    version: u64,
    pub folder: String, // where it is now
    pub busy: bool, // the last line is still at work
    pub lines: Vec<Entered>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Entered {
    pub own: bool, // by the user
    pub at: String,
    pub folder: String,
    pub command: String,
    pub output: String,
    pub end: String, // only if there is something to say about it
}

#[derive(Default)]
struct Watched {
    last: Option<Arc<Console>>,
    asked: Option<Instant>,
    asking: bool,
}

/// Work in the background, sent from a chat.
#[derive(Clone)]
pub struct Job {
    pub title: String,
    doing: Doing,
    stop: Arc<AtomicBool>,
}

impl Job {
    pub fn doing(&self) -> String {
        self.doing.lock().unwrap().clone()
    }

    pub fn stop(&self) {
        self.stop.store(true, Relaxed);
    }
}

/// How such work ended.
pub struct End {
    pub chat: u64,
    pub program: String,
    pub title: String,
    pub outcome: Outcome,
    pub last: String, // what it said last that it was at
}

struct Waiter {
    tell: Sender<Result<Value, String>>,
    sign: Instant, // of life, the last one
    doing: Option<Doing>,
}

enum State {
    Starting,
    Ready,
    Over(String),
}

/// A program that runs, for whoever calls it; it ends when its `Program` does.
#[derive(Clone)]
pub struct Caller(Arc<Wire>);

struct Wire {
    id: String,
    title: String,
    asked: bool, // it wants the user's own words with every call
    state: Mutex<State>,
    tools: Mutex<Vec<Tool>>,
    stdin: Mutex<Option<ChildStdin>>,
    waiting: Mutex<HashMap<u64, Waiter>>,
    wishes: Mutex<Vec<Wish>>,
    jobs: Mutex<Vec<Job>>,
    ends: Mutex<Vec<End>>,
    next: AtomicU64,
    group: Mutex<Option<Group>>, // none once it is gone: its number may be another's then
    log: Mutex<String>,
    said: Mutex<String>, // the last it had to say by itself, and when
    page: Mutex<(String, Option<Instant>)>, // what its tab says, and when that was last asked for
    console: Mutex<Watched>,
    triggers: Mutex<Vec<Trigger>>,
    plans: Mutex<Vec<Value>>, // what it wants started later
    timed: AtomicBool, // whether anything can be started later
    news: Mutex<Vec<News>>, // of that, what is worth hearing
    fresh: AtomicBool, // something about it has changed
    wake: Wake,
}

pub struct Program {
    pub card: Card,
    wire: Caller,
}

impl Program {
    pub fn start(card: Card, wake: Wake) -> Self {
        let wire = Caller(Arc::new(Wire {
            id: card.id.clone(), title: card.title.clone(), asked: card.asked, state: Mutex::new(State::Starting), tools: Mutex::default(), stdin: Mutex::default(), waiting: Mutex::default(), wishes: Mutex::default(), jobs: Mutex::default(), ends: Mutex::default(),
            next: AtomicU64::new(1), group: Mutex::default(), log: Mutex::default(), said: Mutex::default(), page: Mutex::default(), console: Mutex::default(), triggers: Mutex::default(), plans: Mutex::default(), timed: AtomicBool::new(false), news: Mutex::default(), fresh: AtomicBool::new(false), wake,
        }));
        let (caller, folder, command, env) = (wire.clone(), card.folder.clone(), card.command.clone(), card.env.clone());
        // This thread stays as long as the program does: the system ends the program with it, however the app goes.
        std::thread::spawn(move || {
            let why = caller.live(&folder, &command, &env).unwrap_or_else(|e| e.to_string());
            caller.end(&why);
        });
        Program { card, wire }
    }

    pub fn caller(&self) -> &Caller {
        &self.wire
    }

    /// Whether something about it has changed since this was last asked.
    pub fn news(&self) -> bool {
        self.wire.0.fresh.swap(false, Relaxed)
    }

    pub fn trouble(&self) -> Option<String> {
        match &*self.wire.0.state.lock().unwrap() {
            State::Over(why) => Some(why.clone()),
            _ => None,
        }
    }

    /// The last it had to say by itself.
    pub fn said(&self) -> String {
        self.wire.0.said.lock().unwrap().clone()
    }

    /// In words, for under its name.
    pub fn standing(&self) -> String {
        if matches!(*self.wire.0.state.lock().unwrap(), State::Starting) {
            return "Starting…".into();
        }
        let names: Vec<String> = self.wire.0.tools.lock().unwrap().iter().filter(|t| !t.hidden()).map(|t| t.title.clone()).collect();
        match names.len() {
            0 => "It offers no tools.".into(),
            n if n > 8 => format!("It can: {}, and {} more.", names[..8].join(", "), n - 8),
            _ => format!("It can: {}.", names.join(", ")),
        }
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        let wire = self.wire.clone();
        wire.end("it is off");
        std::thread::spawn(move || { // first it is asked to go, by the end of its input
            std::thread::sleep(Duration::from_millis(1500));
            wire.kill();
        });
    }
}

/// The program a command means: a file of the folder, or one the terminal would find.
fn find(folder: &Path, name: &str) -> Result<PathBuf, Error> {
    if name.contains('/') {
        let file = folder.join(name);
        return Ok(system::program_at(&file).unwrap_or(file));
    }
    system::program(search_path(), name).ok_or_else(|| format!("{name} is not installed on this computer, or cannot be found").into())
}

impl Caller {
    fn set(&self, state: State) {
        *self.0.state.lock().unwrap() = state;
        self.0.fresh.store(true, Relaxed);
        (self.0.wake)();
    }

    fn over(&self) -> Option<String> {
        match &*self.0.state.lock().unwrap() {
            State::Over(why) => Some(why.clone()),
            _ => None,
        }
    }

    /// It is over, for the first reason given.
    fn end(&self, why: &str) {
        if self.over().is_none() {
            self.set(State::Over(why.into()));
        }
        self.0.waiting.lock().unwrap().clear(); // whoever waits hears that nothing will come
        self.0.wishes.lock().unwrap().clear();
        self.0.stdin.lock().unwrap().take();
    }

    fn kill(&self) {
        if let Some(group) = &*self.0.group.lock().unwrap() {
            group.kill();
        }
    }

    /// Runs it to its end, and says how that came.
    fn live(&self, folder: &Path, command: &[String], env: &[(String, String)]) -> Result<String, Error> {
        let data = folder.join("data");
        std::fs::create_dir_all(&data)?;
        let mut start = crate::system::bound::command(find(folder, &command[0])?);
        start.args(&command[1..]).current_dir(folder).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        start.env("PATH", search_path()).env("EXTRA_DATA", &data).env("APP", std::env::current_exe().unwrap_or_default()).env("APP_PID", std::process::id().to_string()).envs(env.iter().map(|(k, v)| (k, v)));
        let mut child = start.spawn().map_err(|e| format!("it could not be started: {e}"))?;
        *self.0.group.lock().unwrap() = Some(Group::of(&child));
        *self.0.stdin.lock().unwrap() = child.stdin.take();
        let mut stderr = child.stderr.take().unwrap();
        let me = self.clone();
        let logged = std::thread::spawn(move || {
            let mut some = [0; 4096];
            while let Ok(n @ 1..) = stderr.read(&mut some) {
                me.note(&String::from_utf8_lossy(&some[..n]));
            }
        });
        let me = self.clone();
        std::thread::spawn(move || if let Err(why) = me.greet() {
            me.end(&why);
        });
        let mut stdout = BufReader::new(child.stdout.take().unwrap());
        let mut line = Vec::new();
        while self.over().is_none() && (&mut stdout).take(LINE).read_until(b'\n', &mut line)? > 0 {
            if line.len() as u64 == LINE {
                self.end("it wrote without end");
            } else if !line.trim_ascii().is_empty() {
                self.receive(&line);
            }
            line.clear();
        }
        let status = self.reap(&mut child)?;
        for _ in 0..20 { // its last words may still be on their way; something it started may keep the line open for ever
            if logged.is_finished() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let log = self.0.log.lock().unwrap();
        let telling = |l: &&str| l.contains("Error") || l.starts_with("not JSON");
        let last = log.lines().rev().map(str::trim).filter(|l| !l.is_empty()).find(telling).or(log.trim().lines().last()).unwrap_or_default();
        Ok(format!("it stopped ({status}){}{}", if last.is_empty() { "" } else { ": " }, last.chars().take(300).collect::<String>()))
    }

    /// Waits for it to go, and helps after a while.
    fn reap(&self, child: &mut Child) -> Result<String, Error> {
        let begun = Instant::now();
        loop {
            {
                let mut group = self.0.group.lock().unwrap();
                if let Some(status) = child.try_wait()? {
                    *group = None;
                    return Ok(status.code().map_or("killed".into(), |c| c.to_string()));
                }
            }
            if begun.elapsed() > Duration::from_millis(1500) {
                self.kill();
            }
            std::thread::sleep(TICK);
        }
    }

    fn say(&self, text: &str) {
        *self.0.said.lock().unwrap() = format!("{}: {text}", crate::modules::time_of_day());
        self.0.fresh.store(true, Relaxed);
    }

    fn note(&self, text: &str) {
        let mut log = self.0.log.lock().unwrap();
        *log += text;
        let from = log.len().saturating_sub(4000);
        if let Some(from) = (from..log.len()).find(|&i| log.is_char_boundary(i)).filter(|&f| f > 0) {
            log.drain(..from);
        }
    }

    fn greet(&self) -> Result<(), String> {
        let hello = json!({"protocolVersion": "2025-06-18", "capabilities": {"elicitation": {}}, "clientInfo": {"name": "mirror-nikki", "version": env!("CARGO_PKG_VERSION")}});
        self.ask("initialize", hello, START, None, None)?;
        self.send(json!({"method": "notifications/initialized"}))?;
        let (mut tools, mut cursor) = (Vec::<Tool>::new(), Value::Null);
        for _ in 0..50 {
            let page = self.ask("tools/list", if cursor.is_null() { json!({}) } else { json!({"cursor": cursor}) }, START, None, None)?;
            for t in page["tools"].as_array().ok_or("it listed no tools")? {
                let Some(real) = t["name"].as_str().filter(|n| !n.is_empty()) else { continue };
                let fit: String = format!("{}_{real}", self.0.id).chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).take(63).collect();
                let shown = (0..).map(|i| if i == 0 { fit.clone() } else { format!("{}{i}", &fit[..fit.len().min(60)]) }).find(|n| tools.iter().all(|t| t.shown != *n)).unwrap();
                let title = t["title"].as_str().or(t["annotations"]["title"].as_str()).filter(|t| !t.is_empty()).map_or_else(|| real.replace(['_', '-', '.'], " "), String::from);
                let schema = if t["inputSchema"].is_object() { t["inputSchema"].clone() } else { json!({"type": "object", "properties": {}}) };
                tools.push(Tool { shown, real: real.into(), title, about: t["description"].as_str().unwrap_or_default().into(), schema, reads: t["annotations"]["readOnlyHint"] == true, asks: t["_meta"]["asks"] == true, later: t["_meta"]["background"] == true, button: t["_meta"]["button"].as_str().unwrap_or_default().chars().take(40).collect() });
            }
            cursor = page["nextCursor"].clone();
            if cursor.is_null() {
                break;
            }
        }
        *self.0.tools.lock().unwrap() = tools;
        self.list_triggers();
        if self.over().is_none() {
            self.set(State::Ready);
        }
        Ok(())
    }

    fn send(&self, mut message: Value) -> Result<(), String> {
        message["jsonrpc"] = "2.0".into();
        let mut stdin = self.0.stdin.lock().unwrap();
        let to = stdin.as_mut().ok_or("it is not running")?;
        writeln!(to, "{message}").and_then(|()| to.flush()).map_err(|e| e.to_string())
    }

    fn ask(&self, method: &str, mut params: Value, most: Duration, stop: Option<&AtomicBool>, doing: Option<&Doing>) -> Result<Value, String> {
        let id = self.0.next.fetch_add(1, Relaxed);
        let (tell, answer) = channel();
        self.0.waiting.lock().unwrap().insert(id, Waiter { tell, sign: Instant::now(), doing: doing.cloned() });
        if doing.is_some() {
            params["_meta"]["progressToken"] = id.into();
        }
        let gone = || self.over().unwrap_or("it stopped".into());
        if self.send(json!({"id": id, "method": method, "params": params})).is_err() {
            // It has just gone; how is known in a moment.
            (0..40).take_while(|_| self.over().is_none()).for_each(|_| std::thread::sleep(TICK));
            return Err(gone());
        }
        loop {
            match answer.recv_timeout(TICK) {
                Ok(answer) => return answer,
                Err(RecvTimeoutError::Disconnected) => return Err(gone()),
                Err(RecvTimeoutError::Timeout) => {}
            }
            let why = if stop.is_some_and(|s| s.load(Relaxed)) { "stopped".into() } else if self.quiet(id) > most { format!("it did not answer within {} seconds", most.as_secs()) } else { continue };
            self.0.waiting.lock().unwrap().remove(&id);
            let _ = self.send(json!({"method": "notifications/cancelled", "params": {"requestId": id, "reason": why}}));
            return Err(why);
        }
    }

    /// How long a call has given no sign of life. While the program waits for the user, that is not its fault.
    fn quiet(&self, id: u64) -> Duration {
        let wished = !self.0.wishes.lock().unwrap().is_empty();
        self.0.waiting.lock().unwrap().get_mut(&id).map_or(Duration::ZERO, |w| {
            if wished {
                w.sign = Instant::now();
            }
            w.sign.elapsed()
        })
    }

    /// What it asks of the user, or none if this app has no way to put it before them.
    fn wish(message: &Value) -> Option<Wish> {
        let given = &message["params"];
        let text = given["message"].as_str().filter(|t| !t.trim().is_empty() && given["url"].is_null())?;
        let (title, detail) = text.split_once('\n').unwrap_or((text, ""));
        let asked = given["requestedSchema"]["properties"].as_object();
        let fields = asked.into_iter().flatten().map(|(name, about)| {
            let given = match about["type"].as_str() {
                Some("boolean") => Given::Tick(about["default"] == true),
                Some("string") if about["enum"].is_null() && about["oneOf"].is_null() => Given::Text(about["default"].as_str().unwrap_or_default().into()),
                _ => return None,
            };
            Some(Field { name: name.clone(), title: about["title"].as_str().or(about["description"].as_str()).unwrap_or(name).into(), given })
        }).collect::<Option<_>>()?;
        Some(Wish { id: message["id"].clone(), title: title.trim().into(), detail: detail.trim().into(), fields, seen: false })
    }

    fn receive(&self, line: &[u8]) {
        let Ok(message) = serde_json::from_slice::<Value>(line) else {
            return self.note(&format!("\nnot JSON on stdout: {}\n", String::from_utf8_lossy(line).chars().take(200).collect::<String>()));
        };
        if message["method"].is_string() { // it asks something; only whether the app is here has an answer
            let given = &message["params"];
            match message["method"].as_str().unwrap_or_default() {
                "elicitation/create" if !message["id"].is_null() => {
                    match Self::wish(&message) {
                        Some(wish) => self.0.wishes.lock().unwrap().push(wish),
                        None => drop(self.send(json!({"id": message["id"], "result": {"action": "cancel"}}))),
                    }
                    self.0.fresh.store(true, Relaxed);
                    return (self.0.wake)();
                }
                "notifications/cancelled" => {
                    self.0.wishes.lock().unwrap().retain(|w| w.id != given["requestId"]);
                    self.0.fresh.store(true, Relaxed);
                    return (self.0.wake)();
                }
                "notifications/message" => {
                    let known = ["info", "notice", "warning", "error", "critical", "alert", "emergency"];
                    if let Some(text) = given["data"].as_str().or(given["data"]["message"].as_str()).filter(|_| given["level"].as_str().is_some_and(|l| known.contains(&l))) {
                        let plain = |text: &str, most: usize| -> String { text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(most).collect() };
                        let (chat, about) = (&given["data"]["chat"], given["data"]["about"].as_str().unwrap_or_default());
                        let new = match chat.as_str() {
                            Some("say") => News::Remark { text: plain(text, 600), about: plain(about, 1000), now: given["data"]["now"] == true },
                            Some("ask") => News::Ask(plain(text, 2000)),
                            _ => News::Say(plain(text, 300)),
                        };
                        if !matches!(new, News::Ask(_)) {
                            self.say(&plain(text, 300));
                        }
                        if given["level"] != "info" {
                            self.0.news.lock().unwrap().push(new);
                        }
                    }
                    return (self.0.wake)();
                }
                "notifications/progress" => {
                    let id = given["progressToken"].as_u64().unwrap_or(0);
                    if let Some(waiter) = self.0.waiting.lock().unwrap().get_mut(&id) {
                        waiter.sign = Instant::now();
                        if let (Some(doing), Some(text)) = (&waiter.doing, given["message"].as_str()) {
                            *doing.lock().unwrap() = text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(160).collect();
                            self.0.fresh.store(true, Relaxed);
                        }
                    }
                    return (self.0.wake)();
                }
                _ => {}
            }
            if !message["id"].is_null() {
                let answer = if message["method"] == "ping" { json!({"id": message["id"], "result": {}}) } else { json!({"id": message["id"], "error": {"code": -32601, "message": "not offered here"}}) };
                let _ = self.send(answer);
            }
            return;
        }
        let Some(waiter) = message["id"].as_u64().and_then(|id| self.0.waiting.lock().unwrap().remove(&id)) else { return };
        let _ = waiter.tell.send(if message["error"].is_object() { Err(message["error"]["message"].as_str().unwrap_or("error").into()) } else { Ok(message["result"].clone()) });
    }

    fn call(&self, real: &str, args: &Value, most: Duration, stop: Option<&AtomicBool>) -> Result<String, String> {
        self.call_with(real, args, None, false, most, stop, None).map(|(text, _)| text)
    }

    /// Its text, and what it says beside that.
    fn call_with(&self, real: &str, args: &Value, asked: Option<&str>, alone: bool, most: Duration, stop: Option<&AtomicBool>, doing: Option<&Doing>) -> Result<(String, Value), String> {
        let mut params = json!({"name": real, "arguments": args, "_meta": {"schedule": self.0.timed.load(Relaxed)}});
        if let Some(asked) = asked {
            params["_meta"]["asked"] = asked.into();
        }
        if alone {
            params["_meta"]["alone"] = true.into();
        }
        let given = self.ask("tools/call", params, most, stop, doing)?;
        let parts = given["content"].as_array().into_iter().flatten().map(|c| if c["type"] == "text" { c["text"].as_str().unwrap_or_default().into() } else { format!("({})", c["type"].as_str().unwrap_or("something")) });
        let text: String = parts.collect::<Vec<_>>().join("\n").chars().take(RESULT).collect();
        if given["isError"] == true { Err(if text.is_empty() { "it failed".into() } else { text }) } else { Ok((text, given["_meta"].clone())) }
    }

    /// What it wants from the user now, the first one first.
    pub fn wishes(&self) -> Vec<Wish> {
        self.0.wishes.lock().unwrap().clone()
    }

    /// Keeps what they have put into the first wish so far.
    pub fn keep_wish(&self, wish: Wish) {
        if let Some(first) = self.0.wishes.lock().unwrap().iter_mut().find(|w| w.id == wish.id) {
            *first = wish;
        }
    }

    pub fn grant(&self, wish: &Wish, yes: bool) {
        self.0.wishes.lock().unwrap().retain(|w| w.id != wish.id);
        let content: serde_json::Map<String, Value> = wish.fields.iter().map(|f| (f.name.clone(), match &f.given {
            Given::Tick(on) => (*on).into(),
            Given::Text(text) => text.clone().into(),
        })).collect();
        let _ = self.send(json!({"id": wish.id, "result": if yes { json!({"action": "accept", "content": content}) } else { json!({"action": "decline"}) }}));
    }

    pub fn jobs(&self) -> Vec<Job> {
        self.0.jobs.lock().unwrap().clone()
    }

    /// What it wants heard, once.
    pub fn news(&self) -> Vec<News> {
        std::mem::take(&mut self.0.news.lock().unwrap())
    }

    /// What the user can press, and the tool behind it.
    pub fn buttons(&self) -> Vec<(String, String)> {
        self.0.tools.lock().unwrap().iter().filter(|t| !t.button.is_empty()).map(|t| (t.button.clone(), t.shown.clone())).collect()
    }

    /// The user pressed one: that is leave enough, and no chat is told how it ends.
    pub fn press(&self, shown: &str) {
        let Some(tool) = self.tool(shown) else { return };
        let job = Job { title: tool.title.clone(), doing: Arc::default(), stop: Arc::default() };
        self.0.jobs.lock().unwrap().push(job.clone());
        self.0.said.lock().unwrap().clear();
        let me = self.clone();
        std::thread::spawn(move || {
            let outcome = me.work(&tool, &json!({}), "", false, &job.stop, &job.doing);
            me.0.jobs.lock().unwrap().retain(|j| !Arc::ptr_eq(&j.stop, &job.stop));
            match outcome {
                Ok(done) => me.say(&done.result),
                Err(_) if job.stop.load(Relaxed) => me.say("Stopped."),
                Err(why) => me.say(&why),
            }
            (me.0.wake)();
        });
    }

    pub fn ends(&self) -> Vec<End> {
        std::mem::take(&mut self.0.ends.lock().unwrap())
    }

    fn has_hidden(&self, real: &str) -> bool {
        self.0.tools.lock().unwrap().iter().any(|t| t.real == real)
    }

    /// Asks what it can start at a set time.
    fn list_triggers(&self) {
        if !self.has_hidden(TRIGGERS) || !self.has_hidden(TRIGGER) {
            return;
        }
        let Ok(text) = self.call(TRIGGERS, &json!({}), LOOK_TIME, None) else { return };
        let given: Vec<Value> = serde_json::from_str(&text).unwrap_or_default();
        *self.0.triggers.lock().unwrap() = given.iter().filter_map(|t| {
            let name = t["name"].as_str().filter(|n| !n.is_empty())?;
            Some(Trigger { module: self.0.id.clone(), name: name.into(), title: t["title"].as_str().unwrap_or(name).chars().take(120).collect() })
        }).take(200).collect();
    }

    /// Notes what a result wants started later: `{title, at, trigger}`.
    fn plan(&self, more: &Value) {
        if more["schedule"]["trigger"].is_string() {
            let mut plan = more["schedule"].clone();
            plan["module"] = self.0.id.clone().into();
            self.0.plans.lock().unwrap().push(plan);
        }
    }

    pub fn triggers(&self) -> Vec<Trigger> {
        self.0.triggers.lock().unwrap().clone()
    }

    pub fn plans(&self) -> Vec<Value> {
        std::mem::take(&mut self.0.plans.lock().unwrap())
    }

    /// Whether Schedule is on.
    pub fn set_timed(&self, on: bool) {
        self.0.timed.store(on, Relaxed);
    }

    /// Starts something at its time. No model has a part in it. None: it is not ready, or has nothing of that name.
    pub fn trigger(&self, name: &str) -> Option<Receiver<Result<String, String>>> {
        let known = self.triggers().into_iter().find(|t| t.name == name).filter(|_| self.over().is_none())?;
        let job = Job { title: known.title, doing: Arc::default(), stop: Arc::default() };
        self.0.jobs.lock().unwrap().push(job.clone());
        let (tell, end) = channel();
        let (me, args) = (self.clone(), json!({"name": name}));
        std::thread::spawn(move || {
            let given = me.call_with(TRIGGER, &args, None, true, CALL, Some(&job.stop), Some(&job.doing));
            me.0.jobs.lock().unwrap().retain(|j| !Arc::ptr_eq(&j.stop, &job.stop));
            me.list_triggers();
            let _ = tell.send(given.map(|(text, more)| {
                me.plan(&more);
                text
            }));
            (me.0.wake)();
        });
        Some(end)
    }

    pub fn title(&self) -> &str {
        &self.0.title
    }

    /// Whether it says itself what is so, before every message.
    pub fn looks(&self) -> bool {
        self.over().is_none() && self.0.tools.lock().unwrap().iter().any(|t| t.real == LOOK)
    }

    pub fn is_long(&self, shown: &str) -> bool {
        self.tool(shown).is_some_and(|t| t.later)
    }

    fn can_take_back(&self) -> bool {
        self.0.tools.lock().unwrap().iter().any(|t| t.real == BACK)
    }

    pub fn take_back(&self, what: Value) -> Receiver<Result<(), String>> {
        let (tell, end) = channel();
        let me = self.clone();
        std::thread::spawn(move || {
            let _ = tell.send(me.call(BACK, &json!({"what": what}), CALL, None).map(drop));
            (me.0.wake)();
        });
        end
    }

    /// What it wants a model to know now; may take a few seconds.
    pub fn now(&self) -> Option<String> {
        self.list_triggers();
        let text = self.looks().then(|| self.call(LOOK, &json!({}), LOOK_TIME, None).unwrap_or("(not known just now)".into()))?;
        (!text.is_empty()).then(|| format!("{}:\n{text}", self.0.title))
    }

    /// What it has to say in its tab. While that is open, this is asked again and again.
    pub fn page(&self) -> String {
        let mut page = self.0.page.lock().unwrap();
        if self.has_hidden(PAGE) && page.1.is_none_or(|at| at.elapsed() >= PAGE_AGAIN) {
            page.1 = Some(Instant::now());
            let me = self.clone();
            std::thread::spawn(move || {
                let Ok(text) = me.call(PAGE, &json!({}), LOOK_TIME, None) else { return };
                if std::mem::replace(&mut me.0.page.lock().unwrap().0, text.clone()) != text {
                    me.0.fresh.store(true, Relaxed);
                    (me.0.wake)();
                }
            });
        }
        page.0.clone()
    }

    pub fn has_console(&self) -> bool {
        self.has_hidden(CONSOLE) && self.has_hidden(ENTER)
    }

    /// What was entered so far. While its tab is open, this is asked again and again; only what is new is sent.
    pub fn console(&self) -> Option<Arc<Console>> {
        let mut now = self.0.console.lock().unwrap();
        if !now.asking && self.over().is_none() && now.asked.is_none_or(|at| at.elapsed() >= CONSOLE_AGAIN) {
            (now.asking, now.asked) = (true, Some(Instant::now()));
            let (me, version) = (self.clone(), now.last.as_ref().map_or(0, |c| c.version));
            std::thread::spawn(move || {
                let given = me.call_with(CONSOLE, &json!({"version": version}), None, false, LOOK_TIME, None, None);
                let new = given.ok().and_then(|(_, more)| serde_json::from_value::<Console>(more["console"].clone()).ok());
                let mut now = me.0.console.lock().unwrap();
                now.asking = false;
                if let Some(new) = new {
                    now.last = Some(Arc::new(new));
                    me.0.fresh.store(true, Relaxed);
                    (me.0.wake)();
                }
            });
        }
        now.last.clone()
    }

    /// Hands over what the user typed there, or without that their wish to stop what is at work.
    pub fn enter(&self, line: Option<String>) {
        let (me, args) = (self.clone(), line.map_or(json!({"stop": true}), |l| json!({"text": l})));
        self.0.said.lock().unwrap().clear();
        std::thread::spawn(move || {
            if let Err(why) = me.call(ENTER, &args, CALL, None) {
                me.say(&why);
            }
            me.0.console.lock().unwrap().asked = None;
            (me.0.wake)();
        });
    }

    pub fn schemas(&self) -> Vec<Value> {
        if self.over().is_some() {
            return Vec::new();
        }
        self.0.tools.lock().unwrap().iter().filter(|t| !t.hidden()).map(|t| json!({"type": "function", "function": {"name": t.shown, "description": t.about, "parameters": t.schema}})).collect()
    }

    fn tool(&self, shown: &str) -> Option<Tool> {
        self.0.tools.lock().unwrap().iter().find(|t| t.shown == shown && !t.hidden()).cloned()
    }

    pub fn knows(&self, shown: &str) -> bool {
        self.tool(shown).is_some()
    }

    /// What it is about to do, for whoever is asked; none if it only reads, or asks itself.
    pub fn deed(&self, shown: &str) -> Option<String> {
        self.tool(shown).filter(|t| !t.reads && !t.asks).map(|t| format!("{}: {}", self.0.title, t.title))
    }

    /// Uses a tool, on a thread of its own, once `leave` says yes.
    pub fn run(&self, shown: &str, order: Order) -> Receiver<Outcome> {
        let (tell, outcome) = channel();
        let (me, tool, shown) = (self.clone(), self.tool(shown), shown.to_string());
        std::thread::spawn(move || {
            let done = match tool {
                None => Err(format!("there is no tool named {shown}")),
                Some(_) if order.leave.as_ref().is_some_and(|l| l.recv() != Ok(true)) => Err("The user said no. Do not try it another way; go on without it or ask what they want instead.".into()),
                Some(tool) if tool.later => me.begin(tool, order),
                Some(tool) => me.work(&tool, &order.args, &order.asked, order.alone, &order.stop, &order.doing),
            };
            let _ = tell.send(done);
            (me.0.wake)();
        });
        outcome
    }

    fn work(&self, tool: &Tool, args: &Value, asked: &str, alone: bool, stop: &AtomicBool, doing: &Doing) -> Outcome {
        let given = self.call_with(&tool.real, args, self.0.asked.then_some(asked), alone, CALL, Some(stop), Some(doing));
        self.list_triggers();
        let (text, more) = given?;
        self.plan(&more);
        let did = more["did"].as_str().filter(|d| !d.is_empty()).map_or_else(|| format!("{}: {}", self.0.title, tool.title), |d| d.chars().take(400).collect());
        let undo = (!more["undo"].is_null() && self.can_take_back()).then(|| Undo { module: self.0.id.clone(), what: more["undo"].clone() });
        let shown = more["shown"].as_str().filter(|s| !s.trim().is_empty()).map(|s| s.chars().take(8000).collect());
        Ok(Done { shown, result: if text.is_empty() { "ok".into() } else { text }, did: Some(did), changed: !tool.reads, undo })
    }

    /// Lets something long begin. What fails at once is told at once; anything later comes with `ends`.
    fn begin(&self, tool: Tool, order: Order) -> Outcome {
        let title: String = order.args["title"].as_str().filter(|t| !t.trim().is_empty()).unwrap_or(&tool.title).chars().take(120).collect();
        let job = Job { title: title.clone(), doing: Arc::default(), stop: Arc::default() };
        self.0.jobs.lock().unwrap().push(job.clone());
        let (did, reads) = (format!("{} has begun: {title}", self.0.title), tool.reads);
        let (tell, early) = channel();
        let waited = Arc::new(Mutex::new(true));
        let (me, still) = (self.clone(), waited.clone());
        std::thread::spawn(move || {
            let outcome = me.work(&tool, &order.args, &order.asked, order.alone, &job.stop, &job.doing);
            me.0.jobs.lock().unwrap().retain(|j| !Arc::ptr_eq(&j.stop, &job.stop));
            let still = still.lock().unwrap();
            if *still {
                let _ = tell.send(outcome);
            } else {
                me.0.ends.lock().unwrap().push(End { chat: order.chat, program: me.0.title.clone(), title: job.title.clone(), outcome, last: job.doing() });
                me.0.fresh.store(true, Relaxed);
                (me.0.wake)();
            }
        });
        let first = early.recv_timeout(Duration::from_millis(700));
        let mut waited = waited.lock().unwrap();
        *waited = false;
        if let Ok(outcome) = first.or_else(|_| early.try_recv()) {
            return outcome;
        }
        Ok(Done { shown: None, result: "ok: it has begun, and goes on in the background. They can see how it goes, and you will be told when it is over. It is not done yet, so do not say that it is.".into(), did: Some(did), changed: !reads, undo: None })
    }
}

/// How a tool is to be used.
pub struct Order {
    pub args: Value,
    pub asked: String, // the user's own words
    pub leave: Option<Receiver<bool>>,
    pub stop: Arc<AtomicBool>,
    pub doing: Doing,
    pub chat: u64,
    pub alone: bool, // a scheduled job's: the user is not there, and has allowed it before
}

pub type Outcome = Result<Done, String>;

/// Tries one out in a terminal.
pub fn check(card: Card, tool: Option<&str>, args: Option<&str>) -> Result<(), Error> {
    let program = Program::start(card, Arc::new(|| ()));
    while matches!(*program.wire.0.state.lock().unwrap(), State::Starting) {
        std::thread::sleep(TICK);
    }
    if let Some(why) = program.trouble() {
        return Err(why.into());
    }
    let tools = program.wire.0.tools.lock().unwrap().clone();
    for t in &tools {
        println!("Tool {}{}: {}", t.real, if t.reads { " (only reads)" } else { "" }, if t.real == LOOK { "its text is given to the assistant with every message" } else if t.real == BACK { "the app calls it when the user presses Undo" } else if t.about.is_empty() { "NO DESCRIPTION: the assistant will not know when to use it" } else { &t.about });
    }
    if let Some(now) = program.wire.now() {
        println!("The assistant is told: {now}");
    }
    if let Some(tool) = tool {
        println!("{tool} says: {}", program.wire.call(tool, &serde_json::from_str(args.unwrap_or("{}"))?, CALL, None)?);
    }
    Ok(())
}
