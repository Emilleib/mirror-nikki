//! Claude Code as her mind, against a stand-in that writes down how it was started, uses a lent tool and asks leave for an edit.
#![cfg(unix)] // the stand-ins are scripts; tests/windows.rs has some of it for Windows
mod hand;
use egui::Key;
use hand::Hand;
use mirror_nikki::panel::desk::Desk;
use serde_json::{Value, json};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const FAKE: &str = r#"#!/usr/bin/env python3
import json, os, sys, time, urllib.request
args = sys.argv[1:]; after = lambda f: args[args.index(f) + 1]
say = lambda **e: print(json.dumps(e), flush=True)
def words(t):
    say(type="stream_event", event={"type": "content_block_start", "content_block": {"type": "text"}})
    say(type="stream_event", event={"type": "content_block_delta", "delta": {"type": "text_delta", "text": t}})
text = sys.stdin.read()
here = os.path.dirname(os.path.abspath(__file__))
open(here + "/log", "a").write(json.dumps({"args": args, "input": text, "cwd": os.getcwd(), "pid": os.getpid(), "env": {k: v for k, v in os.environ.items() if k.startswith("CLAUDE")}, "config": oct(os.stat(after("--mcp-config")).st_mode)}) + "\n")
if "--resume" in args and "LOST" in text:
    say(type="result", is_error=True, errors=["No conversation found with session ID: x"]); sys.exit()
app = json.load(open(after("--mcp-config")))["mcpServers"]["app"]
def rpc(method, **params):
    r = urllib.request.Request(app["url"], json.dumps({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}).encode(), {**app["headers"], "Content-Type": "application/json"})
    return json.loads([l for l in urllib.request.urlopen(r).read().decode().split("\n") if l.startswith("data: ")][0][6:])["result"]
say(type="system", subtype="init", session_id="s1")
words("Let me see.")
if text.endswith("SLEEP"): time.sleep(60)
if "--tools" in args and after("--tools") == "":
    name = rpc("tools/list")["tools"][0]["name"]
    rpc("tools/call", name=name, arguments={"title": "Buy ink"})
    say(type="result", result="ok"); sys.exit()
rpc("tools/call", name="task_add", arguments={"title": "Buy ink"})
edit = {"file_path": "a.txt", "old_string": "x", "new_string": "y"}
say(type="assistant", message={"content": [{"type": "tool_use", "id": "t1", "name": "Edit", "input": edit}]})
said = json.loads(rpc("tools/call", name="permission", arguments={"tool_name": "Edit", "input": edit})["content"][0]["text"])
say(type="user", message={"content": [{"type": "tool_result", "tool_use_id": "t1", "is_error": said["behavior"] != "allow"}]})
words("It was " + said["behavior"] + ".")
say(type="result", result="x")
"#;

struct Fake {
    dir: PathBuf,
}

impl Fake {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("mirror-nikki-claude-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("claude"), FAKE).unwrap();
        std::fs::set_permissions(dir.join("claude"), std::fs::Permissions::from_mode(0o755)).unwrap();
        Fake { dir }
    }

    fn log(&self) -> Vec<Value> {
        std::fs::read_to_string(self.dir.join("log")).unwrap_or_default().lines().map(|l| serde_json::from_str(l).unwrap()).collect()
    }

    /// A desk that finds this one instead of the real one.
    fn desk(&self, h: &mut Hand, own: bool, on: &[&str]) {
        std::fs::create_dir_all(&h.folder).unwrap();
        std::fs::write(h.folder.join("llm.json"), json!({"claude": {"folder": self.dir, "own": own}}).to_string()).unwrap();
        let on: serde_json::Map<_, _> = on.iter().map(|o| (o.to_string(), "".into())).collect();
        std::fs::write(h.folder.join("settings.json"), json!({"on": on, "tab": "chat"}).to_string()).unwrap();
        self.again(h);
    }

    fn again(&self, h: &mut Hand) {
        h.desk = Desk::new(&h.folder, Arc::new(|| ()));
        h.desk.talk.with_program(self.dir.join("claude"));
        h.give(vec![]);
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn after(run: &Value, flag: &str) -> Option<String> {
    let args = run["args"].as_array().unwrap();
    args.iter().position(|a| a == flag).map(|i| args[i + 1].as_str().unwrap().to_string())
}

fn send(h: &mut Hand, text: &str) {
    h.click("Write to Nikki…");
    h.write(text);
    h.key(Key::Enter);
}

#[test]
fn leave_is_asked_and_the_session_goes_on() {
    let fake = Fake::new("leave");
    let mut h = Hand::new("leave");
    fake.desk(&mut h, false, &["tasks", "llm", "chat"]);
    send(&mut h, "hello");
    h.wait("Change a.txt");
    assert!(!Path::new(&after(&fake.log()[0], "--mcp-config").unwrap()).exists(), "the token's file is gone once it was read");
    assert!(h.sees("Take out:\nx\n\nPut in:\ny") && h.sees("✓ Added: Buy ink") && h.desk.talk.asks(), "{:?}", h.texts());
    assert!(!h.sees("✓ Changed"), "nothing is said to be done before it is");
    h.picture("leave");
    h.click("Allow");
    h.wait("✓ Changed: a.txt");
    h.wait("It was allow.");
    h.wait("Send");
    let first = &fake.log()[0];
    let args = first["args"].as_array().unwrap();
    for flag in ["--restricted", "--strict-mcp-config", "mcp__app__task_add", "Read(**/.env*)", "AskUserQuestion"] {
        assert!(args.iter().any(|a| a == flag), "{flag}");
    }
    assert_eq!((after(first, "--permission-mode").as_deref(), after(first, "--resume")), (Some("manual"), None));
    assert!(!args.iter().any(|a| a.as_str().unwrap().contains("Bearer")) && first["config"] == "0o100600");
    assert!(!Path::new(&after(first, "--mcp-config").unwrap()).exists(), "the token is gone afterwards");
    assert_eq!(first["cwd"].as_str(), fake.dir.canonicalize().unwrap().to_str());
    assert!(first["env"]["CLAUDE_CODE_DISABLE_ARTIFACT"] == "1" && ["CLAUDECODE", "CLAUDE_CODE_SESSION_ID", "CLAUDE_CODE_MESSAGING_TOKEN"].iter().all(|v| first["env"][v].is_null()));
    let persona = after(first, "--append-system-prompt").unwrap();
    assert!(persona.contains("You are Nikki") && persona.contains("Allow button") && !persona.contains("cannot browse") && !persona.contains("Calendar"));
    assert!(first["input"].as_str().unwrap().contains("Tasks:\n(none)") && first["input"].as_str().unwrap().ends_with("[Their message]\nhello"));

    // Another start goes on in the same session, and a no is a no.
    fake.again(&mut h);
    send(&mut h, "again");
    h.wait("Change a.txt");
    h.click("No");
    h.wait("It was deny.");
    h.wait("Send");
    assert_eq!(h.texts().iter().filter(|t| t.contains("✓ Changed")).count(), 1, "only the first: {:?}", h.texts());
    assert_eq!(after(&fake.log()[1], "--resume").as_deref(), Some("s1"));

    // A session that is gone begins anew, told what was said before.
    send(&mut h, "LOST");
    h.wait("Allow");
    let log = fake.log();
    assert_eq!((log.len(), after(&log[3], "--resume")), (4, None));
    assert!(log[3]["input"].as_str().unwrap().contains("They: hello\n\nYou: Let me see."), "{}", log[3]["input"]);

    // Stopped while it waits: nobody can allow it any more, and the program is gone.
    h.click("Stop");
    assert!(!h.sees("Allow") && !h.desk.talk.asks());
    send(&mut h, "SLEEP");
    h.until("started", |_| fake.log().len() == 5);
    let pid = fake.log()[4]["pid"].to_string();
    assert!(Path::new("/proc").join(&pid).exists());
    h.click("Stop");
    h.until("ended", |_| !Path::new("/proc").join(&pid).exists());

    // Their own settings: other rules, so another session.
    fake.desk(&mut h, true, &["tasks", "llm", "chat"]);
    send(&mut h, "mine");
    h.wait("Allow");
    let run = fake.log().pop().unwrap();
    assert!(after(&run, "--resume").is_none() && after(&run, "--tools").is_none() && !run["args"].as_array().unwrap().contains(&json!("--restricted")));
}

#[test]
fn asking_in_the_tasks_lends_nothing_else() {
    let fake = Fake::new("bare");
    let mut h = Hand::new("bare");
    fake.desk(&mut h, true, &["tasks", "llm"]);
    h.click("Tasks");
    h.click("Or tell Nikki what to change…");
    h.write("ink");
    h.key(Key::Enter);
    h.wait("Added: Buy ink");
    let run = &fake.log()[0];
    assert_eq!(after(run, "--tools").as_deref(), Some(""));
    assert!(["--restricted", "--no-session-persistence"].iter().all(|f| run["args"].as_array().unwrap().contains(&json!(f))));
}

#[test]
fn choosing_claude_code() {
    let fake = Fake::new("choose");
    let mut h = Hand::new("choose");
    fake.desk(&mut h, false, &["llm", "chat", "voice"]);
    std::fs::write(h.folder.join("llm.json"), json!({"url": "http://localhost:1/v1", "model": "m", "voice": {"model": "v", "voice": "vera"}}).to_string()).unwrap();
    std::fs::write(h.folder.join("llm.key"), "sk-home").unwrap();
    fake.again(&mut h);
    h.click("LLM");
    h.click("Another one");
    h.click("Claude Code, on this computer");
    h.click("Voice");
    assert!(h.sees("You are asked before every edit and every command.") && h.sees("http://localhost:1/v1"), "her voice stays where it was: {:?}", h.texts());
    h.picture("llm-claude");
    h.click("Save and test");
    assert!(h.sees("Write the folder Claude Code works in."), "{:?}", h.texts());
    h.click("/home/you/project");
    h.write("/no/such");
    h.click("Save and test");
    assert!(h.sees("There is no folder /no/such."));
    h.click("/no/such");
    h.key(Key::End);
    for _ in 0..8 {
        h.key(Key::Backspace);
    }
    h.write(fake.dir.to_str().unwrap());
    h.desk.talk.with_program(fake.dir.join("claude"));
    h.click("Save and test");
    h.wait("LLM: Claude Code answers and can use tools.");
    let kept: Value = serde_json::from_str(&std::fs::read_to_string(h.folder.join("llm.json")).unwrap()).unwrap();
    assert_eq!((&kept["claude"]["folder"], &kept["voice"]["url"], &kept["url"]), (&json!(fake.dir), &json!("http://localhost:1/v1"), &json!("http://localhost:1/v1")));
    assert_eq!(std::fs::read_to_string(h.folder.join("voice.key")).unwrap(), "sk-home");
}

/// With the real Claude Code, where LIVE is set: in a folder of its own, with nothing in it but one file.
#[test]
fn live() {
    let Ok(model) = std::env::var("LIVE") else { return };
    let mut h = Hand::new("live-claude");
    let work = h.folder.join("work");
    std::fs::create_dir_all(&work).unwrap();
    std::fs::write(work.join("poem.txt"), "The lamp is dark.\n").unwrap();
    std::fs::write(h.folder.join("llm.json"), json!({"claude": {"folder": work, "model": model}}).to_string()).unwrap();
    std::fs::write(h.folder.join("settings.json"), json!({"on": {"tasks": "", "llm": "", "chat": ""}, "tab": "chat"}).to_string()).unwrap();
    h.desk = Desk::new(&h.folder, Arc::new(|| ()));
    h.give(vec![]);
    for (words, yes) in [("Change dark to bright in poem.txt, and put 'buy lamp oil' on my list for tomorrow.", true), ("Now run the command: touch made.txt", false)] {
        send(&mut h, words);
        let begun = std::time::Instant::now();
        while !h.sees("Send") && begun.elapsed().as_secs() < 50 {
            h.desk.work();
            h.give(vec![]);
            if h.desk.talk.asks() && h.sees("Allow") {
                println!("{:.1} s: {:?}", begun.elapsed().as_secs_f32(), h.texts().iter().rev().take(6).collect::<Vec<_>>());
                h.picture("live-leave");
                h.click(if yes { "Allow" } else { "No" });
            }
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
        println!("--- {:.1} s", begun.elapsed().as_secs_f32());
    }
    let chats: Value = serde_json::from_str(&std::fs::read_to_string(h.folder.join("chats.json")).unwrap()).unwrap();
    for l in chats["chats"][0]["lines"].as_array().unwrap() {
        println!("{}: {}", l["role"].as_str().unwrap(), l["text"].as_str().unwrap());
    }
    println!("poem: {:?}, made.txt there: {}", std::fs::read_to_string(work.join("poem.txt")).unwrap(), work.join("made.txt").exists());
}
