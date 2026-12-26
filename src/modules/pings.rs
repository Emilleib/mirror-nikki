//! Pings: `mirror-nikki --mcp` is an MCP server that Claude Code or another program starts. What it is told goes into the data folder's
//! `pings/` as files only this account can read, and the app's own module Pings takes them from there. So there is no port, and none is lost
//! while the app is closed.
use crate::Error;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const ID: &str = "pings";
const MOST: usize = 100; // that wait
const LETTERS: usize = 4000;

#[derive(Serialize, Deserialize)]
pub struct Ping {
    pub from: String,
    pub name: String, // what it is about, or nothing
    pub text: String,
    pub failed: bool,
    pub at: String,
}

pub struct Pings {
    data: PathBuf,
}

fn clean(text: &str, most: usize) -> String {
    text.chars().filter(|c| !c.is_control() || *c == '\n').take(most).collect::<String>().trim().into()
}

impl Pings {
    pub fn new(data: &Path) -> Self {
        Pings { data: data.into() }
    }

    /// The names of those that wait, the oldest first.
    fn waiting(&self) -> Vec<String> {
        let files = std::fs::read_dir(self.data.join(ID)).into_iter().flatten().flatten();
        let mut names: Vec<String> = files.filter_map(|f| f.file_name().into_string().ok()).filter(|n| n.ends_with(".json")).collect();
        names.sort();
        names
    }

    pub fn put(&self, ping: &Ping) -> Result<(), Error> {
        let folder = self.data.join(ID);
        if !folder.is_dir() && let Err(err) = crate::system::new_private_folder(&folder) && !folder.is_dir() {
            return Err(err.into());
        }
        if self.waiting().len() >= MOST {
            return Err("too many pings are waiting; the app has to be opened first".into());
        }
        let name = format!("{:020}-{}", SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos(), std::process::id());
        let new = folder.join(format!("{name}.new"));
        crate::system::write_private(&new, &serde_json::to_string(ping)?)?;
        Ok(std::fs::rename(&new, folder.join(format!("{name}.json")))?) // appears whole
    }

    /// The oldest, and its file. One that cannot be read is thrown away.
    pub fn next(&self) -> Option<(String, Ping)> {
        self.waiting().into_iter().find_map(|name| {
            let ping = std::fs::read(self.data.join(ID).join(&name)).ok().and_then(|raw| serde_json::from_slice(&raw).ok());
            if ping.is_none() {
                self.discard(&name);
            }
            Some((name, ping?))
        })
    }

    pub fn discard(&self, name: &str) {
        if self.waiting().iter().any(|n| n == name) {
            let _ = std::fs::remove_file(self.data.join(ID).join(name));
        }
    }

    fn read(&self, file: &str) -> Value {
        std::fs::read(self.data.join(file)).ok().and_then(|raw| serde_json::from_slice(&raw).ok()).unwrap_or_default()
    }

    /// What the figure is called.
    fn who(&self) -> String {
        self.read("llm.json")["name"].as_str().map(|n| clean(n, 40)).filter(|n| !n.is_empty()).unwrap_or("Nikki".into())
    }

    /// What the user expects a ping for, as the module keeps it, and by when.
    fn expected(&self) -> Vec<(String, String)> {
        let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
        self.read("kept/pings.json")["items"].as_array().into_iter().flatten().filter(|i| i["open"] == true).map(|i| (text(&i["title"]), text(&i["by"]))).collect()
    }

    /// What adds it to Claude Code.
    pub fn command(&self) -> String {
        let id: String = self.who().to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
        let id = id.trim_matches('-');
        let quoted = |path: &Path| {
            let path = path.display().to_string();
            if cfg!(windows) { format!("\"{path}\"") } else { format!("'{}'", path.replace('\'', r"'\''")) }
        };
        // Claude Code would not know of another place for the data.
        let place = if self.data == crate::system::data() { String::new() } else { format!(" -e {}", quoted(Path::new(&format!("MIRROR_NIKKI_DATA={}", self.data.display())))) };
        format!("claude mcp add --scope user {}{place} -- {} --mcp", if id.is_empty() { "nikki" } else { id }, quoted(&std::env::current_exe().unwrap_or("mirror-nikki".into())))
    }

    fn tools(&self) -> Value {
        let who = self.who();
        json!([
            {"name": "expected", "title": "See what is expected", "description": format!("The names under which the user has told {who} to expect a ping, and by when."), "inputSchema": {"type": "object", "properties": {}}, "annotations": {"readOnlyHint": true}},
            {"name": "ping", "title": format!("Ping {who}"), "description": format!("Tell the user, through {who}, that something is done or did not work out. Only when they asked for it, once for each piece of work, and after it is really finished and checked."),
             "inputSchema": {"type": "object", "required": ["message"], "properties": {
                "message": {"type": "string", "description": "What was done, or what is wrong, in one or two short plain sentences. It is read aloud: no paths, no markdown, no secrets."},
                "name": {"type": "string", "description": "The name from `expected` that this is about, exactly as it stands there. Leave out if none fits."},
                "failed": {"type": "boolean", "description": "true if the work is not done: it did not work out, or you need them."}}},
             "annotations": {"readOnlyHint": false, "destructiveHint": false, "openWorldHint": false}}
        ])
    }

    fn call(&self, tool: &str, args: &Value, from: &str) -> Result<String, Error> {
        let who = self.who();
        if self.read("settings.json")["on"].get(ID).is_none() {
            return Err(format!("nothing was sent: Pings is off in {who}'s app. The user can turn it on there, under More").into());
        }
        let expected = self.expected();
        let names = || expected.iter().map(|(title, by)| if by.is_empty() { title.clone() } else { format!("{title} (by {by})") }).collect::<Vec<_>>().join("\n");
        match tool {
            "expected" if expected.is_empty() => Ok("Nothing in particular. You can still ping, without a name.".into()),
            "expected" => Ok(names()),
            "ping" => {
                let text = clean(args["message"].as_str().unwrap_or_default(), LETTERS);
                if text.is_empty() {
                    return Err("message is empty".into());
                }
                let given = clean(args["name"].as_str().unwrap_or_default(), 100);
                let same = |a: &str| a.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
                let name = match expected.iter().find(|e| same(&e.0) == same(&given)) {
                    _ if given.is_empty() => String::new(),
                    Some(e) => e.0.clone(),
                    None if expected.is_empty() => given,
                    None => return Err(format!("nothing was sent: \"{given}\" is not expected. Use one of these names exactly, or leave name out if none fits:\n{}", names()).into()),
                };
                let failed = args["failed"] == true;
                self.put(&Ping { from: from.into(), name, text, failed, at: super::local_now() })?;
                Ok(format!("ok, {who} gets it in a few seconds, or when the app is next open"))
            }
            _ => Err(format!("there is no tool {tool}").into()),
        }
    }

    /// Serves over stdin and stdout until the other side ends it.
    pub fn serve(&self) -> Result<(), Error> {
        let mut from = "Another program".to_string();
        for line in std::io::stdin().lock().lines() {
            let Ok(asked) = serde_json::from_str::<Value>(&line?) else { continue };
            let (id, given) = (&asked["id"], &asked["params"]);
            if id.is_null() {
                continue;
            }
            let mut answer = json!({"jsonrpc": "2.0", "id": id});
            match asked["method"].as_str().unwrap_or_default() {
                "initialize" => {
                    from = match clean(given["clientInfo"]["name"].as_str().unwrap_or_default(), 30).as_str() {
                        "" => from,
                        "claude-code" => "Claude Code".into(),
                        name => name.into(),
                    };
                    let who = self.who();
                    let version = given["protocolVersion"].as_str().filter(|v| ["2024-11-05", "2025-03-26", "2025-06-18"].contains(v)).unwrap_or("2025-06-18");
                    answer["result"] = json!({"protocolVersion": version, "capabilities": {"tools": {}}, "serverInfo": {"name": "mirror-nikki", "version": env!("CARGO_PKG_VERSION")},
                        "instructions": format!("{who} is the assistant on this user's desktop. When they ask you to ping, tell or notify {who} once something is done, do the work and check it first. Then see with `expected` whether it is awaited under a name, and call `ping` once. If it cannot be finished, ping with failed. Never ping without having been asked to.")});
                }
                "ping" => answer["result"] = json!({}),
                "tools/list" => answer["result"] = json!({"tools": self.tools()}),
                "tools/call" => {
                    let done = self.call(given["name"].as_str().unwrap_or_default(), &given["arguments"], &from);
                    let (wrong, text) = match done { Ok(text) => (false, text), Err(why) => (true, why.to_string()) };
                    answer["result"] = json!({"content": [{"type": "text", "text": text}], "isError": wrong});
                }
                _ => answer["error"] = json!({"code": -32601, "message": "not offered here"}),
            }
            let mut out = std::io::stdout().lock();
            writeln!(out, "{answer}")?;
            out.flush()?;
        }
        Ok(())
    }
}
