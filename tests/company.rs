//! A program that has the assistant speak first, and what becomes of such small talk.
#![cfg(unix)] // the stand-in is a script
mod hand;
mod service;
use egui::Key;
use hand::Hand;
use mirror_nikki::panel::desk::Desk;
use serde_json::{Value, json};
use service::{Pretend, call, pretend, say};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::time::Duration;

/// Sends on whatever is put into its file.
const SERVER: &str = r#"import json, os, sys, threading, time
def watch():
    file = os.path.join(os.environ["EXTRA_DATA"], "news")
    while True:
        if os.path.exists(file):
            data = json.load(open(file)); os.remove(file)
            print(json.dumps({"jsonrpc": "2.0", "method": "notifications/message", "params": {"level": "notice", "data": data}}), flush=True)
        time.sleep(0.02)
for line in sys.stdin:
    m = json.loads(line)
    if m["method"] == "notifications/initialized": threading.Thread(target=watch, daemon=True).start()
    if "id" not in m: continue
    if m["method"] == "initialize": r = {"protocolVersion": m["params"]["protocolVersion"], "capabilities": {"tools": {}}, "serverInfo": {"name": "x", "version": "1"}}
    elif m["method"] == "tools/list": r = {"tools": [{"name": "how", "annotations": {"readOnlyHint": True}}]}
    else: r = {"content": [{"type": "text", "text": os.environ.get("OFTEN", "")}]}
    print(json.dumps({"jsonrpc": "2.0", "id": m["id"], "result": r}), flush=True)
"#;

fn begin(answers: Vec<(u16, String)>) -> (Hand, Pretend) {
    begin_with(answers, SERVER, json!({}))
}

fn begin_with(answers: Vec<(u16, String)>, server: &str, more: Value) -> (Hand, Pretend) {
    static ONE: AtomicU32 = AtomicU32::new(0);
    let mut h = Hand::new(&format!("company-{}", ONE.fetch_add(1, Relaxed))); // a folder for each
    let dir = h.folder.join("modules/friend");
    std::fs::create_dir_all(dir.join("data")).unwrap();
    std::fs::write(dir.join("server.py"), server).unwrap();
    let mut about = json!({"title": "Friend", "about": "Speaks first.", "command": ["python3", "server.py"], "settings": [{"name": "OFTEN", "title": "How often", "kind": "choice", "options": ["Sometimes", "Never"]}]});
    about.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    std::fs::write(dir.join("extra.json"), about.to_string()).unwrap();
    let llm = pretend(answers);
    std::fs::write(h.folder.join("llm.json"), json!({"url": llm.url, "model": "m"}).to_string()).unwrap();
    std::fs::write(h.folder.join("settings.json"), json!({"on": {"llm": "", "chat": "", "history": "", "tasks": ""}, "tab": "more"}).to_string()).unwrap();
    h.desk = Desk::new(&h.folder, Arc::new(|| ()));
    h.give(vec![]);
    h.reach("Friend");
    h.turn(-300.0);
    h.click("Friend");
    h.desk.go("chat");
    h.give(vec![]);
    (h, llm)
}

fn news(h: &Hand, data: Value) {
    let file = h.folder.join("modules/friend/data/news");
    std::fs::write(file.with_extension("new"), data.to_string()).unwrap();
    std::fs::rename(file.with_extension("new"), file).unwrap();
}

fn send(h: &mut Hand, text: &str) {
    h.click("Write to Nikki…");
    h.write(text);
    h.key(Key::Enter);
}

fn kept(h: &Hand) -> String {
    std::fs::read_to_string(h.folder.join("chats.json")).unwrap_or_default()
}

fn a_while(h: &mut Hand) {
    for _ in 0..25 {
        std::thread::sleep(Duration::from_millis(20));
        h.desk.work();
    }
    h.give(vec![]);
}

const MAP: &str = "That pond is new, isn't it?";

#[test]
fn small_talk_is_not_kept() {
    let (mut h, llm) = begin(vec![say("[chat] It suits the garden.")]);
    news(&h, json!({"chat": "say", "message": MAP, "about": "They look at a map of a garden."}));
    h.wait(MAP);
    assert!(!h.sees("map of a garden"), "that is not for them");
    h.picture("company");
    send(&mut h, "yes, dug it yesterday");
    h.wait("It suits the garden.");
    let body = llm.heard.lock().unwrap()[0].body.clone();
    let told: Vec<&str> = body["messages"].as_array().unwrap().iter().map(|m| m["content"].as_str().unwrap()).collect();
    assert!(told[3].starts_with("yes, dug it yesterday\n") && told[3].contains("[keep]") && told[1].contains("They look at a map of a garden.") && told[2] == MAP, "{told:?}");
    assert!(!h.sees("[chat]"));
    assert!(!kept(&h).contains("pond") && !kept(&h).contains("dug"), "{}", kept(&h));
    news(&h, json!({"chat": "say", "message": "And another thing."}));
    a_while(&mut h);
    assert!(!h.sees("And another thing."), "they are talking");
    h.desk.go("history");
    h.give(vec![]);
    assert!(h.sees("No chats yet."));
    h.desk.go("chat");
    h.desk.talk.passes = Duration::ZERO;
    a_while(&mut h);
    assert!(h.sees("Nikki is listening.") && !h.sees(MAP), "it is over");
}

#[test]
fn it_is_kept_once_it_is_more() {
    let (mut h, llm) = begin(vec![say("[keep] Dig it 60 centimetres deep, for the fish.")]);
    news(&h, json!({"chat": "say", "message": MAP}));
    h.wait(MAP);
    send(&mut h, "how deep should a pond be?");
    h.wait("Dig it 60 centimetres deep, for the fish.");
    assert!(!h.sees("[keep]") && kept(&h).contains(MAP) && kept(&h).contains("60 centimetres") && !kept(&h).contains("[keep]"), "{}", kept(&h));
    h.desk.talk.passes = Duration::ZERO;
    a_while(&mut h);
    assert!(h.sees(MAP), "it stays");
    h.desk.go("history");
    h.give(vec![]);
    assert!(h.sees("how deep should a pond be?"));
    drop(llm);

    let (mut h, _llm) = begin(vec![call("task_add", json!({"title": "Buy pond foil"})), say("It is on your list.")]);
    news(&h, json!({"chat": "say", "message": MAP}));
    h.wait(MAP);
    send(&mut h, "add pond foil to my list");
    h.wait("It is on your list.");
    assert!(kept(&h).contains(MAP) && kept(&h).contains("pond foil"), "something was done: {}", kept(&h));

    let (mut h, _llm) = begin(vec![]);
    news(&h, json!({"chat": "say", "message": MAP}));
    h.wait(MAP);
    assert!(!kept(&h).contains(MAP));
    h.click("Keep");
    assert!(kept(&h).contains(MAP) && !h.sees("Keep"));
}

#[test]
fn she_finds_her_own_words_and_the_old_chat_comes_back() {
    let (mut h, llm) = begin(vec![say("Of course."), say("There you are.")]);
    send(&mut h, "remember the lamp oil");
    h.wait("Of course.");
    h.desk.talk.passes = Duration::from_secs(60);
    news(&h, json!({"chat": "ask", "message": "They are back after an hour."}));
    a_while(&mut h);
    assert_eq!(llm.heard.lock().unwrap().len(), 1, "they spoke just now");
    h.desk = Desk::new(&h.folder, Arc::new(|| ())); // as if that were long ago
    h.give(vec![]);
    std::thread::sleep(Duration::from_millis(400));
    a_while(&mut h);
    news(&h, json!({"chat": "ask", "message": "They are back after an hour."}));
    h.wait("There you are.");
    assert!(!h.sees("They are back after an hour.") && !h.sees("lamp oil"));
    assert!(kept(&h).contains("lamp oil") && !kept(&h).contains("There you are."));
    let now: Value = serde_json::from_str(&kept(&h)).unwrap();
    assert!(now["now"].is_u64(), "after a restart the old chat is there: {now}");
    h.desk.talk.passes = Duration::ZERO;
    a_while(&mut h);
    assert!(h.sees("remember the lamp oil") && !h.sees("There you are."));

    h.desk.talk.muted = true;
    news(&h, json!({"chat": "say", "message": MAP}));
    a_while(&mut h);
    assert!(!h.sees(MAP), "muted");
}

#[test]
fn one_of_several_is_chosen() {
    let (mut h, _llm) = begin(vec![]);
    h.desk.go("more");
    h.give(vec![]);
    h.open("Friend");
    h.reach("How often");
    h.turn(-300.0);
    h.click("Sometimes");
    h.click("Never");
    let set: Value = serde_json::from_str(&std::fs::read_to_string(h.folder.join("set/friend.json")).unwrap()).unwrap();
    assert_eq!(set, json!({"OFTEN": "Never"}));
}

#[test]
fn with_an_icon_it_has_a_tab() {
    let server = SERVER.replace(r#"[{"name": "how", "annotations": {"readOnlyHint": True}}]"#, r#"[{"name": "page"}, {"name": "wave", "_meta": {"button": "Wave"}}]"#)
        .replace(r#"os.environ.get("OFTEN", "")"#, r#""Waved." if m["params"]["name"] == "wave" else "Next word: " + (os.environ.get("OFTEN") or "soon")"#);
    let (mut h, _llm) = begin_with(vec![], &server, json!({"icon": [[4, 4, 20, 20]]}));
    assert!(h.desk.tabs().any(|c| c.id == "friend"));
    h.desk.go("more");
    h.give(vec![]);
    h.open("Friend");
    assert!(!h.sees("How often") && !h.sees("Wave"), "all of that is in the tab");
    h.desk.go("friend");
    h.wait("Next word: soon");
    h.click("Wave");
    h.wait("Waved.");
    h.click("Sometimes");
    h.click("Never");
    h.wait("Next word: Never");
    h.picture("company-tab");
    h.desk.go("more");
    h.give(vec![]);
    h.reach("Friend");
    std::fs::remove_file(h.folder.join("modules/friend/server.py")).unwrap();
    std::fs::remove_file(h.folder.join("modules/friend/extra.json")).unwrap();
    h.desk.search();
    h.give(vec![]);
    assert!(h.desk.tabs().all(|c| c.id != "friend") && !h.texts().iter().any(|t| t.contains("extra.json")), "gone without a complaint");
}

/// Whether a real model tells small talk from more: LIVE=MODEL WHO='a character' cargo test --test company live -- --ignored --nocapture
#[test]
#[ignore]
fn live() {
    let (mut h, _llm) = begin(vec![]);
    let who = std::env::var("WHO").unwrap_or("You are dry and kind.".into());
    std::fs::write(h.folder.join("llm.json"), json!({"url": "http://127.0.0.1:11434/v1", "model": std::env::var("LIVE").unwrap(), "character": who}).to_string()).unwrap();
    let mut wrong = 0;
    for (text, more) in [
        ("haha yeah, they are weird creatures", false), ("good morning to you too", false), ("just got some coffee", false), ("do you like the sea?", false), ("nah, just browsing around", false), ("I hated that film", false),
        ("how do I boil an egg so that the yolk stays soft?", true), ("remind me to call Mira tomorrow at five", true), ("help me word a short apology to my neighbour about the noise", true), ("why does ice float on water?", true), ("put lamp oil on my list", true), ("which is better for a balcony, basil or mint? I have to decide today", true),
    ] {
        std::fs::remove_file(h.folder.join("chats.json")).ok();
        h.desk = Desk::new(&h.folder, Arc::new(|| ()));
        h.desk.go("chat");
        h.give(vec![]);
        h.wait("listening");
        a_while(&mut h);
        news(&h, json!({"chat": "say", "message": "Three hearts seem like a heavy burden to carry.", "about": "They read about the octopus."}));
        h.wait("Three hearts");
        send(&mut h, text);
        for _ in 0..3000 {
            h.desk.work();
            if h.desk.talk.free() { break }
            std::thread::sleep(Duration::from_millis(20));
        }
        h.give(vec![]);
        let keeps = kept(&h).contains("Three hearts");
        wrong += (keeps != more) as u32;
        println!("{} {} {text:?} -> {:?}", if keeps == more { "ok   " } else { "WRONG" }, if keeps { "kept  " } else { "passes" }, h.texts().iter().skip(6).filter(|t| t.len() > 12 && !t.contains("Three hearts") && **t != text && !t.starts_with("Write to")).collect::<Vec<_>>());
    }
    println!("{wrong} wrong");
}

/// How a real model welcomes them back: as live(), with GREET='the message' as often as there are lines in it.
#[test]
#[ignore]
fn live_welcome() {
    let (mut h, _llm) = begin(vec![]);
    let who = std::env::var("WHO").unwrap_or("You are dry and kind.".into());
    std::fs::write(h.folder.join("llm.json"), json!({"url": "http://127.0.0.1:11434/v1", "model": std::env::var("LIVE").unwrap(), "character": who}).to_string()).unwrap();
    for line in std::env::var("GREET").unwrap().lines() {
        h.desk = Desk::new(&h.folder, Arc::new(|| ()));
        h.desk.go("chat");
        h.give(vec![]);
        std::thread::sleep(Duration::from_millis(800)); // the program before is gone, and the new one is there
        a_while(&mut h);
        news(&h, json!({"chat": "ask", "message": line}));
        a_while(&mut h);
        println!("taken: {}, begun: {}", !h.folder.join("modules/friend/data/news").exists(), !h.desk.talk.free());
        for _ in 0..3000 {
            h.desk.work();
            if h.desk.talk.free() { break }
            std::thread::sleep(Duration::from_millis(20));
        }
        h.give(vec![]);
        println!("SAYS {:?}", h.texts()[6..].iter().filter(|t| t.len() > 4 && !t.starts_with("Write to")).collect::<Vec<_>>());
    }
}

/// A picture of a real program's tab: REAL=FOLDER, with its extra.json and the program in it, ID its name.
#[test]
#[ignore]
fn live_tab() {
    let (mut h, _llm) = begin(vec![]);
    let (from, id) = (std::env::var("REAL").unwrap(), std::env::var("ID").unwrap());
    let to = h.folder.join("modules").join(&id);
    std::fs::create_dir_all(&to).unwrap();
    for name in ["extra.json", &id] {
        std::fs::copy(std::path::Path::new(&from).join(name), to.join(name)).unwrap();
    }
    let title = serde_json::from_slice::<Value>(&std::fs::read(to.join("extra.json")).unwrap()).unwrap()["title"].as_str().unwrap().to_string();
    h.desk.go("more");
    h.desk.search();
    h.give(vec![]);
    h.reach(&title);
    h.turn(-300.0);
    h.click(&title);
    h.desk.go(&id);
    for _ in 0..200 {
        h.desk.work();
        h.give(vec![]);
        std::thread::sleep(Duration::from_millis(20));
    }
    h.picture("live-tab");
}
