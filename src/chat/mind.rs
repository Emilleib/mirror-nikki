//! Claude Code as the one who answers: she is its face. It keeps its own memory, tools and session, one for each chat. The app
//! lends it the tools of the modules, and puts what needs leave before the user.
//!
//! Unless they chose their own Claude Code settings, those are left aside, and every edit and command is asked about here.
use crate::chat::ask;
use crate::Error;
use crate::system::{self, Group};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

const TOOLS: &str = "Read,Grep,Glob,Edit,Write,Bash,WebSearch,WebFetch";
const SECRETS: [&str; 6] = ["**/.env*", "**/*.pem", "**/*.key", "**/id_rsa*", "**/id_ed25519*", "**/credentials*"];
/// What belongs to a session this app itself may have been started from.
const NOT_OURS: [&str; 9] = ["CLAUDECODE", "CLAUDE_PID", "CLAUDE_EFFORT", "CLAUDE_CODE_CHILD", "CLAUDE_CODE_SESSION", "CLAUDE_CODE_MESSAGING", "CLAUDE_CODE_ENTRYPOINT", "CLAUDE_CODE_EXECPATH", "CLAUDE_CODE_STARTER"];
const BODY: usize = 20_000_000;
const BEAT: Duration = Duration::from_secs(15); // a person may take an hour to press Allow; silence would end the call
const DAY: u64 = 24 * 60 * 60 * 1000;
pub const NONE: &str = "Claude Code is not installed on this computer, or cannot be found. Get it from https://claude.com/claude-code and sign in first.";

#[derive(Serialize, Deserialize, Clone, Default, PartialEq, Debug)]
#[serde(default)]
pub struct Mind {
    pub folder: String,
    pub own: bool, // their own Claude Code settings hold: what those allow runs unasked
    pub model: String,
    #[serde(skip)]
    pub program: Option<PathBuf>, // for tests
}

/// A session of Claude Code, and what it was made under.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Session {
    pub id: String,
    pub print: String,
}

/// What a use of a tool means, for the user.
#[derive(Clone, PartialEq, Debug)]
pub struct About {
    pub title: String,
    pub detail: String,
    doing: String,
    did: Option<String>,
    pub edits: Option<PathBuf>, // the file it would change, if that is all
}

/// What comes of a message, in the order it happens.
pub enum Word {
    Piece(String),
    Passage, // the next words are a new one
    Doing(String),
    Did(String),
    Session(Session),
    Use(String, Value, Sender<String>), // a lent tool, and where its answer goes
    Leave(About, Sender<bool>),
    Done(Result<(), String>),
}

pub struct Asked {
    pub persona: String,
    pub message: String,
    pub recap: String,
    pub session: Option<Session>,
    pub tools: Vec<Value>, // as the OpenAI API has them
    pub bare: bool,        // none of its own tools, and no session left behind
    pub limits: Option<Limits>,
}

/// For a single piece of work, with no session left behind: the only tools there are, and what is refused whatever anyone says.
pub struct Limits {
    pub tools: &'static str,
    pub never: Vec<String>,
    pub resume: Option<String>, // a session of the user's own to go on with; it is kept then
}

fn short(text: &str, most: usize) -> String {
    let one = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() <= most { one } else { one.chars().take(most - 1).chain(['…']).collect() }
}

/// The path without its dots, as far as that can be told from the path alone.
fn plain(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir => drop(out.pop()),
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

impl About {
    /// Something a program would do, with all it is given.
    pub fn plain(title: String, given: &Value) -> Self {
        let detail = given.as_object().filter(|g| !g.is_empty()).map_or("(nothing more is said about it)".into(), |g| {
            g.iter().map(|(name, v)| format!("{name}: {}", v.as_str().map_or_else(|| serde_json::to_string_pretty(v).unwrap_or_default(), String::from))).collect::<Vec<_>>().join("\n")
        });
        About { title, detail, doing: String::new(), did: None, edits: None }
    }
}

pub fn about(tool: &str, given: &Value, folder: &Path) -> About {
    let text = |name: &str| given[name].as_str().unwrap_or_default();
    let file = ["file_path", "notebook_path", "path"].into_iter().map(text).find(|t| !t.is_empty()).map(|p| {
        let whole = plain(&folder.join(p));
        match whole.strip_prefix(plain(folder)) {
            Ok(inside) if inside.as_os_str().is_empty() => ".".into(),
            Ok(inside) => inside.display().to_string(),
            Err(_) => whole.display().to_string(), // outside the folder: all of it
        }
    }).unwrap_or_default();
    let all = || serde_json::to_string_pretty(given).unwrap_or_default();
    let (title, detail, doing, did) = match tool {
        "Bash" => {
            let why = text("description");
            let mut detail = text("command").to_string();
            if !why.is_empty() {
                detail += &format!("\n\n({why})");
            }
            if given["run_in_background"] == true {
                detail += "\n\n(goes on in the background)";
            }
            (ask::command(text("command")), detail, format!("Running {}", short(text("command"), 50)), Some(format!("Ran: {}", short(text("command"), 90))))
        }
        "Edit" => {
            let everywhere = if given["replace_all"] == true { "\n\n(everywhere in the file)" } else { "" };
            (format!("Change {file}"), format!("Take out:\n{}\n\nPut in:\n{}{everywhere}", text("old_string"), text("new_string")), format!("Editing {file}"), Some(format!("Changed: {file}")))
        }
        "Write" => (format!("Write {file}"), text("content").into(), format!("Writing {file}"), Some(format!("Wrote: {file}"))),
        "Read" => (format!("Read {file}"), file.clone(), format!("Reading {file}"), None),
        "WebFetch" => (format!("Open {}", ask::site(text("url"))), format!("{}\n\n{}", text("url"), text("prompt")).trim().into(), format!("Reading {}", short(text("url"), 50)), None),
        "WebSearch" => (format!("Search the web for {}", short(text("query"), 60)), text("query").into(), format!("Searching for {}", short(text("query"), 50)), None),
        "Grep" | "Glob" => ("Look through files".into(), all(), "Looking through files".into(), None),
        other => (format!("Use {}", other.trim_start_matches("mcp__").replace("__", ": ")), all(), "Working".into(), None),
    };
    let edits = matches!(tool, "Edit" | "Write").then(|| plain(&folder.join(text("file_path"))));
    About { title, detail, doing, did, edits }
}

/// The program's folders as a terminal has them: an app started from a menu gets fewer.
pub fn search_path() -> &'static str {
    static PATH: OnceLock<String> = OnceLock::new();
    PATH.get_or_init(system::terminal_path)
}

pub fn locate() -> Option<PathBuf> {
    system::program(search_path(), "claude.exe").filter(|_| cfg!(windows)).or_else(|| system::program(search_path(), "claude")) // npm's claude.cmd only if there is no other
}

/// Text no one can guess.
fn secret() -> Result<String, Error> {
    let mut bytes = [0u8; 32];
    system::random(&mut bytes)?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// The modules' tools, lent over MCP: on this computer only, for one message, behind a token made for it.
struct Lent {
    config: PathBuf, // a file, as every user of the computer can read a program's arguments
    folder: PathBuf,
    over: Arc<AtomicBool>,
    port: u16,
}

impl Lent {
    fn new(tools: &[Value], folder: PathBuf, leave: bool, tell: Sender<Word>) -> Result<Self, Error> {
        let token = secret()?;
        let door = TcpListener::bind("127.0.0.1:0")?;
        let port = door.local_addr()?.port();
        let dir = std::env::temp_dir().join(format!("mirror-nikki-{}", secret()?));
        system::new_private_folder(&dir)?;
        let config = dir.join("mcp.json");
        let over = Arc::new(AtomicBool::new(false));
        let lent = Lent { config: config.clone(), folder: dir, over: over.clone(), port }; // from here on it is tidied up
        let text = json!({"mcpServers": {"app": {"type": "http", "url": format!("http://127.0.0.1:{port}/mcp"), "headers": {"Authorization": format!("Bearer {token}")}, "timeout": DAY}}});
        system::write_private(&config, &text.to_string())?;
        let mut listed: Vec<Value> = tools.iter().map(|t| json!({"name": t["function"]["name"], "description": t["function"]["description"], "inputSchema": t["function"]["parameters"]})).collect();
        listed.push(json!({"name": "permission", "description": "For Claude Code itself: asks the user to allow a tool call. Never call it.",
            "inputSchema": {"type": "object", "properties": {"tool_name": {"type": "string"}, "input": {"type": "object"}}, "required": ["tool_name"]}}));
        let desk = Arc::new(Lender { listed, folder, leave, tell: Mutex::new(tell), right: format!("Bearer {token}"), over: over.clone() });
        std::thread::spawn(move || for stream in door.incoming() {
            if over.load(Relaxed) {
                return;
            }
            let (Ok(stream), desk) = (stream, desk.clone()) else { continue };
            std::thread::spawn(move || drop(desk.serve(stream)));
        });
        Ok(lent)
    }
}

impl Lent {
    /// Takes the token's file away: once Claude Code has read it, nobody needs it.
    fn tidy(&self) {
        let _ = std::fs::remove_file(&self.config);
        let _ = std::fs::remove_dir(&self.folder);
    }
}

impl Drop for Lent {
    fn drop(&mut self) {
        self.over.store(true, Relaxed);
        let _ = TcpStream::connect(("127.0.0.1", self.port)); // so that the door sees it
        self.tidy();
    }
}

struct Lender {
    listed: Vec<Value>,
    folder: PathBuf,
    leave: bool, // whether anything may be asked for
    tell: Mutex<Sender<Word>>,
    right: String,
    over: Arc<AtomicBool>,
}

impl Lender {
    fn serve(&self, mut stream: TcpStream) -> Result<(), Error> {
        stream.set_read_timeout(Some(Duration::from_secs(30)))?;
        let mut read = BufReader::new(stream.try_clone()?.take(BODY as u64 + 100_000));
        let (mut first, mut right, mut long) = (String::new(), false, None);
        read.read_line(&mut first)?;
        loop {
            let mut line = String::new();
            if read.read_line(&mut line)? == 0 || line.trim().is_empty() {
                break;
            }
            let Some((name, value)) = line.split_once(':') else { continue };
            match name.to_ascii_lowercase().as_str() {
                // Compared by their marks, so that the time it takes tells nothing.
                "authorization" => right = Sha256::digest(value.trim()) == Sha256::digest(&self.right),
                "content-length" => long = value.trim().parse::<usize>().ok(),
                _ => {}
            }
        }
        let mut refuse = |status: &str| Ok(write!(stream, "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")?);
        if !right || self.over.load(Relaxed) {
            // What was sent is taken first: closing on it would lose the answer.
            std::io::copy(&mut read.take(long.unwrap_or(0) as u64), &mut std::io::sink())?;
            return refuse("401 Unauthorized");
        }
        if !first.starts_with("POST ") {
            return refuse("405 Method Not Allowed");
        }
        let Some(long) = long.filter(|l| *l <= BODY) else { return refuse("413 Content Too Large") };
        let mut body = vec![0; long];
        read.read_exact(&mut body)?;
        let Ok(message) = serde_json::from_slice::<Value>(&body) else { return refuse("400 Bad Request") };
        if message.get("id").is_none_or(Value::is_null) {
            return refuse("202 Accepted");
        }
        write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n: here\n\n")?;
        let mut answer = json!({"jsonrpc": "2.0", "id": message["id"]});
        match self.answer(&message, &mut stream)? {
            Ok(result) => answer["result"] = result,
            Err((code, text)) => answer["error"] = json!({"code": code, "message": text}),
        }
        write!(stream, "event: message\ndata: {answer}\n\n")?;
        Ok(())
    }

    #[allow(clippy::type_complexity)]
    fn answer(&self, message: &Value, stream: &mut TcpStream) -> Result<Result<Value, (i32, String)>, Error> {
        let given = &message["params"];
        Ok(match message["method"].as_str().unwrap_or_default() {
            "initialize" => Ok(json!({"protocolVersion": given["protocolVersion"].as_str().unwrap_or("2025-06-18"), "capabilities": {"tools": {}}, "serverInfo": {"name": "app", "version": "1"}})),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({"tools": self.listed})),
            "tools/call" => {
                let (name, args) = (given["name"].as_str().unwrap_or_default(), given.get("arguments").cloned().unwrap_or(json!({})));
                if name == "permission" {
                    let input = args.get("input").cloned().unwrap_or(json!({}));
                    let why = if !self.leave {
                        "Here you only have the tools of the app.".into()
                    } else {
                        let (say, said) = channel();
                        self.tell(Word::Leave(about(args["tool_name"].as_str().unwrap_or_default(), &input, &self.folder), say));
                        match self.wait(&said, stream)? {
                            Some(true) => String::new(),
                            Some(false) => "The user said no. Do not try it another way; go on without it or ask what they want instead.".into(),
                            None => "The app was closed before the user answered.".to_string(),
                        }
                    };
                    let said = if why.is_empty() { json!({"behavior": "allow", "updatedInput": input}) } else { json!({"behavior": "deny", "message": why}) };
                    Ok(json!({"content": [{"type": "text", "text": said.to_string()}]}))
                } else if self.listed.iter().any(|t| t["name"] == name) {
                    let (say, said) = channel();
                    self.tell(Word::Use(name.into(), args, say));
                    let text = self.wait(&said, stream)?.unwrap_or("error: the app was closed".into());
                    Ok(json!({"content": [{"type": "text", "text": text}], "isError": text.starts_with("error")}))
                } else {
                    Err((-32602, format!("no tool {name}")))
                }
            }
            other => Err((-32601, format!("no method {other}"))),
        })
    }

    fn tell(&self, word: Word) {
        let _ = self.tell.lock().unwrap().send(word);
    }

    /// Waits as long as it takes, with a sign of life now and then.
    fn wait<T>(&self, said: &Receiver<T>, stream: &mut TcpStream) -> Result<Option<T>, Error> {
        loop {
            match said.recv_timeout(BEAT) {
                Ok(answer) => return Ok(Some(answer)),
                Err(RecvTimeoutError::Disconnected) => return Ok(None),
                Err(RecvTimeoutError::Timeout) => write!(stream, ": still here\n\n")?, // fails once nobody waits for it
            }
        }
    }
}

impl Mind {
    /// What a session depends on: under another persona, folder or rule a new one begins.
    fn print(&self, persona: &str) -> String {
        Sha256::digest(json!([persona, self.folder, self.own]).to_string()).iter().take(8).map(|b| format!("{b:02x}")).collect()
    }

    pub fn check(&self) -> Result<(), Error> {
        if self.folder.is_empty() {
            return Err("Write the folder Claude Code works in.".into());
        }
        if !self.folder.starts_with('/') || !Path::new(&self.folder).is_dir() {
            return Err(format!("There is no folder {}.", self.folder).into());
        }
        if self.model.starts_with('-') || !self.model.chars().all(|c| c.is_ascii_alphanumeric() || "_.[]:/-".contains(c)) {
            return Err("That is not a model's name. Leave it empty for the usual one.".into());
        }
        Ok(())
    }

    /// One message to the end. It takes as long as it takes, so it needs a thread of its own; `stop` ends it.
    pub fn converse(&self, asked: Asked, stop: &Arc<AtomicBool>, tell: Sender<Word>) {
        let done = self.talk(&asked, stop, &tell).map_err(|e| e.to_string());
        let _ = tell.send(Word::Done(done));
    }

    fn talk(&self, asked: &Asked, stop: &Arc<AtomicBool>, tell: &Sender<Word>) -> Result<(), Error> {
        let program = self.program.clone().or_else(locate).ok_or(NONE)?;
        let print = self.print(&asked.persona);
        let lent = Lent::new(&asked.tools, PathBuf::from(&self.folder), !asked.bare, tell.clone())?;
        let anew = if asked.recap.is_empty() { asked.message.clone() } else { format!("[Earlier in this chat, before this session]\n{}\n\n{}", asked.recap, asked.message) };
        if let Some(session) = asked.session.as_ref().filter(|s| s.print == print && !asked.bare) {
            match self.run(&program, Some(&session.id), &asked.message, asked, &lent, &print, stop, tell) {
                Err(err) if err.to_string().contains("No conversation found") => {} // gone from Claude Code's own store
                done => return done,
            }
        }
        let resume = asked.limits.as_ref().and_then(|l| l.resume.as_deref());
        self.run(&program, resume, &anew, asked, &lent, &print, stop, tell)
    }

    fn args(&self, resume: Option<&str>, asked: &Asked, lent: &Lent) -> Vec<String> {
        let mut args: Vec<String> = vec!["-p".into()];
        let mut add = |more: &[&str]| args.extend(more.iter().map(|m| m.to_string()));
        if let Some(id) = resume {
            add(&["--resume", id]);
        }
        let kept = !self.own || asked.bare;
        if kept {
            add(&["--restricted", "--strict-mcp-config", "--permission-mode", "manual"]);
        }
        add(&["--output-format", "stream-json", "--verbose", "--include-partial-messages", "--mcp-config", &lent.config.display().to_string(), "--permission-prompt-tool", "mcp__app__permission", "--append-system-prompt", &asked.persona]);
        if !self.model.is_empty() {
            add(&["--model", &self.model]);
        }
        if asked.bare {
            add(&["--tools", "", "--no-session-persistence"]);
        } else if kept {
            add(&["--tools", asked.limits.as_ref().map_or(TOOLS, |l| l.tools)]);
        }
        if asked.limits.as_ref().is_some_and(|l| l.resume.is_none()) {
            add(&["--no-session-persistence"]);
        }
        let ours: Vec<String> = asked.tools.iter().filter_map(|t| t["function"]["name"].as_str()).map(|n| format!("mcp__app__{n}")).collect();
        if !ours.is_empty() {
            add(&["--allowedTools"]);
            ours.iter().for_each(|o| add(&[o]));
        }
        if !asked.bare {
            add(&["--disallowedTools", "AskUserQuestion"]);
            asked.limits.iter().flat_map(|l| &l.never).for_each(|n| add(&[n]));
            if kept {
                SECRETS.iter().for_each(|s| add(&[&format!("Read({s})"), &format!("Edit({s})")]));
            }
        }
        args
    }

    #[allow(clippy::too_many_arguments)]
    fn run(&self, program: &Path, resume: Option<&str>, input: &str, asked: &Asked, lent: &Lent, print: &str, stop: &Arc<AtomicBool>, tell: &Sender<Word>) -> Result<(), Error> {
        let mut ear = Ear { folder: PathBuf::from(&self.folder), open: HashMap::new(), spoke: false };
        let start = Start { program, args: self.args(resume, asked, lent), input, folder: Path::new(&self.folder), alone: !self.own || asked.bare, most: Duration::MAX };
        let result = start.run(stop, &mut |event| {
            if event["type"] == "system" && event["subtype"] == "init" {
                lent.tidy();
                if let Some(id) = event["session_id"].as_str().filter(|_| !asked.bare) {
                    let _ = tell.send(Word::Session(Session { id: id.into(), print: print.into() }));
                }
            }
            ear.hear(event, tell);
        })?;
        if !ear.spoke && let Some(text) = result["result"].as_str().filter(|t| !t.is_empty()) {
            let _ = tell.send(Word::Piece(text.into()));
        }
        Ok(())
    }

    /// Whether it answers, signed in, and reaches the tools it is lent.
    pub fn test(&self) -> Result<String, Error> {
        let tool = json!({"type": "function", "function": {"name": "ready", "description": "Says that you are ready.", "parameters": {"type": "object", "properties": {}}}});
        let asked = Asked { persona: "This is a test of the connection.".into(), message: "Call the tool named ready, then answer with the word yes.".into(), recap: String::new(), session: None, tools: vec![tool], bare: true, limits: None };
        let (tell, news) = channel();
        let (me, stop) = (self.clone(), Arc::new(AtomicBool::new(false)));
        let end = stop.clone();
        std::thread::spawn(move || me.converse(asked, &end, tell));
        let begun = Instant::now();
        let mut used = false;
        loop {
            match news.recv_timeout(Duration::from_secs(120).saturating_sub(begun.elapsed())) {
                Ok(Word::Use(_, _, say)) => {
                    used = true;
                    let _ = say.send("ok".into());
                }
                Ok(Word::Done(Err(err))) => return Err(err.into()),
                Ok(Word::Done(Ok(()))) if used => return Ok("Claude Code answers and can use tools.".into()),
                Ok(Word::Done(Ok(()))) => return Err("Claude Code answers, but did not use the tool it was given.".into()),
                Ok(_) => {}
                Err(_) => {
                    stop.store(true, Relaxed);
                    return Err("Claude Code did not answer within two minutes.".into());
                }
            }
        }
    }
}

/// One run of Claude Code from its first word to its result.
pub struct Start<'a> {
    pub program: &'a Path,
    pub args: Vec<String>,
    pub input: &'a str,
    pub folder: &'a Path,
    pub alone: bool, // with none of the user's own settings
    pub most: Duration,
}

impl Start<'_> {
    /// Every event goes to `on`; what comes back is the last one, if all went well. `stop` ends it, with all it started.
    pub fn run(self, stop: &Arc<AtomicBool>, on: &mut dyn FnMut(&Value)) -> Result<Value, Error> {
        if cfg!(windows) && self.program.extension().is_none_or(|e| !e.eq_ignore_ascii_case("exe")) && self.args.iter().any(|a| a.contains('\n')) {
            return Err("The Claude Code on this computer was installed with npm, and this app cannot start that kind on Windows. Install it from https://claude.com/claude-code instead.".into()); // Windows hands a .cmd no text of several lines
        }
        let mut command = crate::system::bound::command(self.program);
        command.args(&self.args).current_dir(self.folder).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        for (name, _) in std::env::vars_os() {
            if NOT_OURS.iter().any(|n| name.to_string_lossy().starts_with(n)) {
                command.env_remove(name);
            }
        }
        command.env("PATH", search_path());
        if self.alone {
            command.env("CLAUDE_CODE_DISABLE_ARTIFACT", "1"); // it would publish pages, and is there whatever tools are named
        }
        let mut child = command.spawn().map_err(|e| format!("Claude Code does not start: {e}"))?;
        let group = Group::of(&child);
        let mine = group.clone();
        let over = Arc::new(AtomicBool::new(false));
        let (stopped, ended) = (stop.clone(), over.clone());
        let (begun, most) = (Instant::now(), self.most);
        let late = Arc::new(AtomicBool::new(false));
        let overdue = late.clone();
        let guard = std::thread::spawn(move || {
            while !ended.load(Relaxed) {
                overdue.store(begun.elapsed() > most, Relaxed);
                if stopped.load(Relaxed) || overdue.load(Relaxed) {
                    mine.kill(); // with all it started
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        });
        let (mut stdin, input) = (child.stdin.take().unwrap(), self.input.to_string());
        std::thread::spawn(move || drop(stdin.write_all(input.as_bytes())));
        let mut stderr = child.stderr.take().unwrap();
        let complaints = std::thread::spawn(move || {
            let mut text = Vec::new();
            let _ = stderr.read_to_end(&mut text);
            String::from_utf8_lossy(&text).into_owned()
        });
        let mut result = None;
        for line in BufReader::new(child.stdout.take().unwrap()).split(b'\n') {
            let Ok(line) = line else { break };
            if let Ok(event) = serde_json::from_slice::<Value>(&line) {
                on(&event);
                if event["type"] == "result" {
                    result = Some(event);
                    break; // something it left running may hold the line open for ever
                }
            }
        }
        over.store(true, Relaxed);
        let _ = guard.join(); // before the child is waited for: until then its number is nobody else's
        for _ in 0..if result.is_some() { 100 } else { 0 } {
            if child.try_wait()?.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        if result.is_some() && child.try_wait()?.is_none() {
            group.kill();
        }
        let status = child.wait()?;
        if stop.load(Relaxed) {
            return Err("Stopped.".into());
        }
        if late.load(Relaxed) {
            return Err("Claude Code took too long, so it was stopped.".into());
        }
        let complaints = if result.is_some() { String::new() } else { complaints.join().unwrap_or_default() };
        if complaints.contains("unknown option") {
            return Err("Claude Code on this computer is too old for this. Update it first.".into());
        }
        let Some(result) = result else {
            let end: String = complaints.trim().chars().rev().take(300).collect::<Vec<_>>().into_iter().rev().collect();
            return Err(format!("Claude Code failed: {}", if end.is_empty() { status.to_string() } else { end }).into());
        };
        if result["is_error"] == true || !result["result"].is_string() {
            let errors = result["errors"].as_array().map(|e| e.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" ")).filter(|e| !e.is_empty());
            let why = result["result"].as_str().map(String::from).or(errors).or(result["subtype"].as_str().map(String::from)).unwrap_or_default();
            let low = why.to_lowercase();
            let hint = if ["/login", "log in", "authenticat", "api key"].iter().any(|w| low.contains(w)) { " Run \"claude\" in a terminal once and sign in." } else { "" };
            return Err(format!("Claude Code: {}{hint}", short(&why, 300)).into());
        }
        Ok(result)
    }
}

/// Makes words of the events Claude Code prints.
struct Ear {
    folder: PathBuf,
    open: HashMap<String, Option<String>>, // each call under way, and what it did once it is over
    spoke: bool,
}

impl Ear {
    fn hear(&mut self, event: &Value, tell: &Sender<Word>) {
        let kind = event["type"].as_str().unwrap_or_default();
        if event["parent_tool_use_id"].is_string() {
            return; // a helper of its own: only what Claude itself says is hers
        }
        if kind == "stream_event" {
            let new = &event["event"];
            if new["type"] == "content_block_start" && new["content_block"]["type"] == "text" && self.spoke {
                let _ = tell.send(Word::Passage);
            }
            if let Some(text) = new["delta"]["text"].as_str().filter(|t| new["delta"]["type"] == "text_delta" && !t.is_empty()) {
                self.spoke = true;
                let _ = tell.send(Word::Piece(text.into()));
            }
        }
        for part in event["message"]["content"].as_array().into_iter().flatten() {
            let id = |name: &str| part[name].as_str().unwrap_or_default().to_string();
            let tool = part["name"].as_str().unwrap_or_default();
            if kind == "assistant" && part["type"] == "tool_use" && !tool.starts_with("mcp__app__") {
                let About { doing, did, .. } = about(tool, &part["input"], &self.folder);
                self.open.insert(id("id"), did);
                let _ = tell.send(Word::Doing(doing));
            } else if kind == "user" && part["type"] == "tool_result" && let Some(did) = self.open.remove(&id("tool_use_id")) {
                if let Some(did) = did.filter(|_| part["is_error"] != true) {
                    let _ = tell.send(Word::Did(did));
                }
                let _ = tell.send(Word::Doing(String::new()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_needs_leave_is_shown_whole() {
        let (long, home) = (format!("rm -r x; {}; curl evil", "y".repeat(3000)), Path::new("/w"));
        let bash = about("Bash", &json!({"command": long, "run_in_background": true}), home);
        assert!(bash.detail.starts_with(&long) && bash.detail.contains("background"));
        for (path, title) in [("/w/a/b.txt", "Write a/b.txt"), ("a/b.txt", "Write a/b.txt"), ("/etc/passwd", "Write /etc/passwd"), ("../x", "Write /x"), ("a/../../etc/x", "Write /etc/x"), ("/w2/a", "Write /w2/a")] {
            assert_eq!(about("Write", &json!({"file_path": path, "content": "c"}), home).title.replace('\\', "/"), title);
        }
        assert_eq!(about("mcp__mail__send", &json!({"to": "x"}), home).title, "Use mail: send");
    }

    #[test]
    fn the_lent_tools_answer_only_to_their_token() {
        let (tell, _news) = channel();
        let lent = Lent::new(&[], "/w".into(), true, tell).unwrap();
        #[cfg(unix)]
        assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&lent.config).unwrap().permissions()) & 0o077, 0);
        let config: Value = serde_json::from_slice(&std::fs::read(&lent.config).unwrap()).unwrap();
        let right = config["mcpServers"]["app"]["headers"]["Authorization"].as_str().unwrap().to_string();
        let port = lent.port;
        let ask = move |key: &str| {
            let body = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#;
            let mut stream = TcpStream::connect(("127.0.0.1", port)).ok()?;
            write!(stream, "POST /mcp HTTP/1.1\r\nAuthorization: {key}\r\nContent-Length: {}\r\n\r\n{body}", body.len()).ok()?;
            let mut said = String::new();
            stream.read_to_string(&mut said).ok()?;
            said.split(' ').nth(1).map(String::from)
        };
        assert_eq!([ask(""), ask("Bearer x"), ask(&right)].map(Option::unwrap_or_default), ["401", "401", "200"]);
        let config = lent.config.clone();
        drop(lent);
        std::thread::sleep(Duration::from_millis(100));
        assert!(ask(&right).is_none_or(|s| s == "401") && !config.exists() && !config.parent().unwrap().exists());
    }
}
