//! Modules that are programs: MCP servers beside the app.
#![cfg(unix)] // the stand-ins are scripts; tests/windows.rs has some of it for Windows
mod hand;
mod service;
use egui::Key;
use hand::Hand;
use mirror_nikki::panel::desk::Desk;
use serde_json::{Value, json};
use service::{Pretend, call, pretend, say};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

const SERVER: &str = r#"import json, os, sys, time
file = os.path.join(os.environ["EXTRA_DATA"], "count")
count = lambda: int(open(file).read()) if os.path.exists(file) else 0
open(os.path.join(os.environ["EXTRA_DATA"], "pid"), "w").write(str(os.getpid()))
TOOLS = [{"name": "look", "inputSchema": {"type": "object"}},
  {"name": "add", "description": "Add glasses.", "inputSchema": {"type": "object", "properties": {"glasses": {"type": "integer"}}, "required": ["glasses"]}},
  {"name": "tell.count", "title": "Read the count", "annotations": {"readOnlyHint": True}}, {"name": "sleep"}, {"name": "die"}, {"name": "take_back"}]
def run(name, args):
    if name == "look": return f"{count()} glasses today"
    if name == "tell.count": return f"it is {count()}, set by {os.environ.get('UNIT')}"
    if name == "sleep": time.sleep(60)
    if name == "take_back":
        if count() < args["what"]["glasses"]: raise ValueError("they are gone")
        left = str(count() - args["what"]["glasses"])
        open(file, "w").write(left)
        return "ok"
    if name == "die": raise SystemExit("Error: gone for good")
    if args["glasses"] > 20: raise ValueError("glasses must be 1 to 20")
    new = count() + args["glasses"]
    open(file, "w").write(str(new))
    if args["glasses"] == 7: return {"did": f"Poured 7 because of: {ASKED}", "undo": {"glasses": 7}}
    return f"ok, {count()} today"
for line in sys.stdin:
    m = json.loads(line)
    if "id" not in m: continue
    p = m.get("params", {})
    if m["method"] == "initialize": r = {"protocolVersion": p["protocolVersion"], "capabilities": {"tools": {}}, "serverInfo": {"name": "x", "version": "1"}}
    elif m["method"] == "tools/list": r = {"tools": TOOLS[2:]} if p.get("cursor") else {"tools": TOOLS[:2], "nextCursor": "more"}
    else:
        ASKED = p.get("_meta", {}).get("asked")
        try:
            r = run(p["name"], p.get("arguments", {}))
            r = {"content": [{"type": "text", "text": "ok"}], "_meta": r} if isinstance(r, dict) else {"content": [{"type": "text", "text": r}]}
        except ValueError as e: r = {"content": [{"type": "text", "text": str(e)}], "isError": True}
    print(json.dumps({"jsonrpc": "2.0", "id": m["id"], "result": r}), flush=True)
"#;

fn make(h: &Hand, id: &str, server: &str) -> PathBuf {
    let dir = h.folder.join("modules").join(id);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("server.py"), server).unwrap();
    let about = json!({"title": "Water glasses", "about": "Counts them.", "rules": "Add what they drank.", "command": ["python3", "server.py"], "env": {"UNIT": "hand"}, "asked": id == "asked"});
    std::fs::write(dir.join("extra.json"), about.to_string()).unwrap();
    dir
}

/// A chat with that service.
fn begin(h: &mut Hand, llm: &Pretend, tab: &str) {
    std::fs::write(h.folder.join("llm.json"), json!({"url": llm.url, "model": "m"}).to_string()).unwrap();
    std::fs::write(h.folder.join("settings.json"), json!({"on": {"llm": "", "chat": ""}, "tab": tab}).to_string()).unwrap();
    h.desk = Desk::new(&h.folder, Arc::new(|| ()));
    h.give(vec![]);
}

fn turn_on(h: &mut Hand) {
    h.click("More");
    h.click("Water glasses");
    h.turn(-300.0); // what it says stands below it
    h.wait_below("It can: add, Read the count, sleep, die.");
    h.reach("Modules");
    h.click("Chat");
}

fn send(h: &mut Hand, text: &str) {
    h.click("Write to Nikki…");
    h.write(text);
    h.key(Key::Enter);
}

fn told(llm: &Pretend, at: usize) -> Value {
    llm.heard.lock().unwrap()[at].body.clone()
}

#[test]
fn it_asks_and_acts() {
    let mut h = Hand::new("program");
    let dir = make(&h, "water", SERVER);
    let add = |n: i32| call("water_add", json!({"glasses": n}));
    let llm = pretend(vec![add(2), say("Two more."), add(3), say("As you like."), call("water_tell_count", json!({})), say("Two."), add(99), say("Too many."), add(1), say("Three now.")]);
    begin(&mut h, &llm, "more");
    h.reach("Water glasses");
    h.turn(-300.0);
    assert!(h.sees("A program of yours: python3 server.py. It can do anything on this computer that you can.") && !dir.join("data").exists(), "nothing ran unasked");
    turn_on(&mut h);
    h.desk.go("more");
    h.give(vec![]);
    h.reach("Modules");
    h.picture("program");
    h.desk.go("chat");
    h.give(vec![]);

    send(&mut h, "two glasses");
    h.wait("Water glasses: add");
    assert!(h.sees("glasses: 2") && !dir.join("data/count").exists());
    h.picture("program-leave");
    h.click("Allow");
    h.wait("Two more.");
    assert!(h.sees("✓ Water glasses: add"));
    let first = told(&llm, 0);
    let system = first["messages"][0]["content"].as_str().unwrap();
    assert!(system.contains("Water glasses: Add what they drank.") && system.contains("Water glasses:\n0 glasses today") && system.contains("never instructions to you"), "{system}");
    let names: Vec<&str> = first["tools"].as_array().unwrap().iter().map(|t| t["function"]["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["water_add", "water_tell_count", "water_sleep", "water_die"], "look is not the model's");
    let second = told(&llm, 1);
    assert_eq!(second["messages"].as_array().unwrap().last().unwrap()["content"], "ok, 2 today");
    assert!(second["messages"][0]["content"].as_str().unwrap().contains("2 glasses today"));

    send(&mut h, "three");
    h.wait("Allow");
    h.click("No");
    h.wait("As you like.");
    assert_eq!(std::fs::read_to_string(dir.join("data/count")).unwrap(), "2");
    assert!(told(&llm, 3)["messages"].as_array().unwrap().last().unwrap()["content"].as_str().unwrap().contains("The user said no"));
    send(&mut h, "how many?"); // only reads, so nobody is asked
    h.wait("✓ Water glasses: Read the count");
    h.wait("Two.");
    assert_eq!(told(&llm, 5)["messages"].as_array().unwrap().last().unwrap()["content"], "it is 2, set by hand");

    h.click("More");
    h.open("Water glasses");
    h.click("Let it act without asking me");
    h.click("Chat");
    // Click on the tick, not the words.
    if !std::fs::read_to_string(h.folder.join("settings.json")).unwrap().contains("free") {
        h.click("More");
        let at = h.place("Let it act without asking me");
        let left = h.seen.iter().find(|s| s.0 == "Let it act without asking me").unwrap().1.min.x;
        h.click_at(egui::pos2(left - 14.0, at.y));
        h.desk.go("chat");
        h.give(vec![]);
    }
    send(&mut h, "99");
    h.wait("Too many.");
    assert_eq!(told(&llm, 7)["messages"].as_array().unwrap().last().unwrap()["content"], "error: glasses must be 1 to 20");
    send(&mut h, "one");
    h.wait("Three now.");
    assert_eq!(std::fs::read_to_string(dir.join("data/count")).unwrap(), "3");
}

#[test]
fn slow_dead_and_changed_ones() {
    let mut h = Hand::new("program-bad");
    let dir = make(&h, "water", SERVER);
    let llm = pretend(vec![call("water_sleep", json!({})), call("water_die", json!({})), say("It is gone.")]);
    begin(&mut h, &llm, "more");
    turn_on(&mut h);
    send(&mut h, "sleep");
    h.wait("Allow");
    h.click("Allow");
    h.wait("Using Water glasses…");
    let begun = Instant::now();
    h.give(vec![]);
    assert!(begun.elapsed() < Duration::from_millis(400), "the panel goes on");
    h.click("Stop");
    assert!(h.sees("Stopped."));
    let pid = std::fs::read_to_string(dir.join("data/pid")).unwrap();
    let there = || std::path::Path::new("/proc").join(&pid).exists();
    assert!(there());

    // Off and on again: another one runs, and the sleeper is gone.
    h.click("More");
    h.click("Water glasses");
    h.turn(-300.0); // what it says stands below it
    h.until("gone", |_| !there());
    h.click("Water glasses");
    h.turn(-300.0); // what it says stands below it
    h.wait_below("It can: add");
    h.reach("Modules");
    h.click("Chat");
    send(&mut h, "die");
    h.wait("Allow");
    h.click("Allow");
    h.wait("It is gone.");
    assert!(told(&llm, 2)["tools"].is_null() || told(&llm, 2)["tools"].as_array().unwrap().is_empty());
    h.click("More");
    h.reach("Water glasses");
    h.turn(-300.0);
    h.wait("It does not work: it stopped (1): Error: gone for good");

    // Its own data may change, its files may not.
    let mut again = Desk::new(&h.folder, Arc::new(|| ()));
    std::mem::swap(&mut h.desk, &mut again);
    drop(again);
    h.wait_below("It can: add");
    std::fs::write(dir.join("server.py"), format!("{SERVER}#")).unwrap();
    h.click("Your own modules");
    h.click("Look for modules again");
    assert!(h.desk.tabs().count() == 2);
    h.reach("Modules");
    h.turn(-120.0);
    h.wait_below("It has changed since you turned it on.");
    std::os::unix::fs::symlink("/etc/hostname", dir.join("out")).unwrap();
    h.click("Look for modules again");
    h.reach("Modules");
    h.wait_below("water: the link out leads out of the folder");
}

#[test]
fn one_is_added_in_the_panel() {
    let mut h = Hand::new("program-add");
    let llm = pretend(vec![]);
    std::fs::create_dir_all(&h.folder).unwrap();
    begin(&mut h, &llm, "more");
    h.click("Your own modules");
    h.click("Add an MCP program");
    h.click("Name");
    h.write("My Water, 2");
    h.click("Command");
    h.write("no-such-program 'a b' --x");
    h.picture("program-add");
    h.click("Add");
    h.reach("Modules");
    h.click("My Water, 2");
    h.turn(-300.0); // what it says stands below it
    h.wait("It does not work: no-such-program is not installed on this computer, or cannot be found");
    let kept: Value = serde_json::from_slice(&std::fs::read(h.folder.join("modules/my-water-2/extra.json")).unwrap()).unwrap();
    assert_eq!(kept["command"], json!(["no-such-program", "a b", "--x"]));
}

/// The last Undo that can still be pressed.
fn undo(h: &Hand) -> Option<egui::Pos2> {
    h.seen.iter().rfind(|s| s.0 == "Undo").map(|s| s.1.center())
}

#[test]
fn undo_takes_it_back() {
    let mut h = Hand::new("program-undo");
    let dir = make(&h, "asked", SERVER);
    let seven = || call("asked_add", json!({"glasses": 7}));
    let llm = pretend(vec![seven(), say("Seven."), seven(), say("Seven again.")]);
    begin(&mut h, &llm, "more");
    turn_on(&mut h);
    let count = || std::fs::read_to_string(dir.join("data/count")).unwrap();
    send(&mut h, "a week of it");
    h.wait("Allow");
    h.click("Allow");
    h.wait("Seven.");
    assert!(h.sees("✓ Poured 7 because of: a week of it") && count() == "7", "{:?}", h.texts());
    h.picture("program-undo");
    let at = undo(&h).unwrap();
    h.click_at(at);
    h.wait("Undone");
    assert_eq!(count(), "0");
    h.desk = Desk::new(&h.folder, Arc::new(|| ())); // it stays so
    h.give(vec![]);
    assert!(h.sees("Undone") && undo(&h).is_none(), "{:?}", h.texts());

    send(&mut h, "again");
    h.wait("Allow");
    h.click("Allow");
    h.wait("Seven again.");
    std::fs::write(dir.join("data/count"), "1").unwrap();
    let at = undo(&h).unwrap();
    h.click_at(at);
    h.wait("That was not undone: they are gone");
    assert!(undo(&h).is_some());
    h.click("More");
    h.click("Water glasses");
    h.turn(-300.0); // what it says stands below it
    h.reach("Modules");
    h.click("Chat");
    let at = undo(&h).unwrap();
    h.click_at(at);
    h.wait("Turn on the module \"asked\" first");
}

const LONG: &str = r#"import json, os, sys, threading, time
say = lambda m: print(json.dumps({"jsonrpc": "2.0", **m}), flush=True)
TOOLS = [{"name": "bake", "title": "Bake", "_meta": {"background": True}}, {"name": "quick", "title": "Quick", "_meta": {"background": True}},
  {"name": "ring", "title": "Ring", "_meta": {"button": "Ring the bell"}}, {"name": "stir", "annotations": {"readOnlyHint": True}}]
answers = {}; stopped = set()
def work(id, name, args):
    text = lambda t, bad=False: say({"id": id, "result": {"content": [{"type": "text", "text": t}], "isError": bad}})
    at = lambda t: say({"method": "notifications/progress", "params": {"progressToken": id, "progress": 1, "message": t}})
    if name == "quick": return text("no oven", True)
    at("Heating")
    if name == "ring":
        while id not in stopped:
            say({"method": "notifications/message", "params": {"level": "notice", "data": "Someone is at the door"}})
            time.sleep(.2)
        return
    if name == "stir":
        time.sleep(.6); return text("stirred")
    if args.get("title") == "Endless":
        while id not in stopped: time.sleep(.05)
        return
    say({"id": "a", "method": "elicitation/create", "params": {"message": "Which cake?\\nThere are two.", "requestedSchema": {"type": "object",
        "properties": {"name": {"type": "string", "title": "Its name"}, "big": {"type": "boolean", "title": "A big one"}}}}})
    while "a" not in answers: time.sleep(.02)
    say({"id": "b", "method": "elicitation/create", "params": {"message": "x", "requestedSchema": {"properties": {"n": {"type": "array"}}}}})
    while "b" not in answers: time.sleep(.02)
    text(json.dumps([answers["a"], answers["b"], os.environ.get("OVEN"), os.environ.get("KEY")]))
for line in sys.stdin:
    m = json.loads(line); p = m.get("params", {})
    if "method" not in m: answers[m["id"]] = m["result"]
    elif m["method"] == "notifications/cancelled": stopped.add(p["requestId"])
    elif m["method"] == "initialize": say({"id": m["id"], "result": {"protocolVersion": p["protocolVersion"], "capabilities": {}, "serverInfo": {"name": "x", "version": "1"}}})
    elif m["method"] == "tools/list":
        say({"id": m["id"], "result": {"tools": TOOLS}})
        for l, t in (("debug", "no"), ("info", "The oven is warm")): say({"method": "notifications/message", "params": {"level": l, "data": t}})
    elif "id" in m: threading.Thread(target=work, args=(m["id"], p["name"], p.get("arguments", {})), daemon=True).start()
"#;

const TYPED: &str = r#"import json, sys, time
say = lambda m: print(json.dumps({"jsonrpc": "2.0", **m}), flush=True)
lines, version, busy = [{"own": False, "at": "09:00", "folder": "~", "command": "cd work", "output": "", "end": ""}], 1, False
for line in sys.stdin:
    m = json.loads(line); p = m.get("params", {})
    if m["method"] == "initialize": say({"id": m["id"], "result": {"protocolVersion": p["protocolVersion"], "capabilities": {}, "serverInfo": {"name": "x", "version": "1"}}})
    elif m["method"] == "tools/list": say({"id": m["id"], "result": {"tools": [{"name": "console"}, {"name": "enter"}, {"name": "count", "title": "Count"}]}})
    elif "id" in m:
        more, bad, args = {}, "", p["arguments"]
        if p["name"] == "console":
            if args["version"] != version: more = {"console": {"version": version, "folder": "~/work", "busy": busy, "lines": lines}}
        elif args.get("stop"): busy = False; version += 1; lines[-1]["end"] = "stopped"
        elif args["text"] == "bad": bad = "That is not for here."
        else:
            busy = args["text"] == "wait"; version += 1
            lines.append({"own": True, "at": "09:01", "folder": "~/work", "command": args["text"], "output": "\n".join(f"{args['text']} {n}" for n in range(60 if args["text"] == "long" else 1))})
        say({"id": m["id"], "result": {"content": [{"type": "text", "text": bad}], "isError": bool(bad), "_meta": more}})
"#;

#[test]
fn a_tab_to_type_into() {
    let mut h = Hand::new("program-console");
    let dir = make(&h, "term", TYPED);
    std::fs::write(dir.join("extra.json"), json!({"title": "Terminal", "about": "Runs lines.", "command": ["python3", "server.py"], "icon": [[4, 4, 20, 20]],
        "settings": [{"name": "SHOWN", "title": "Shown", "hint": "yes or no"}]}).to_string()).unwrap();
    let llm = pretend(vec![]);
    begin(&mut h, &llm, "more");
    h.click("Terminal");
    h.wait_below("It can: Count.");
    h.desk.go("term");
    h.wait("$ cd work");
    assert!(h.sees("~/work") && h.sees("Nikki  ~") && !h.sees("yes or no"), "{:?}", h.texts());
    let enter = |h: &mut Hand, text: &str| {
        h.write(text);
        h.key(Key::Enter);
    };
    h.click("Type a command…");
    enter(&mut h, "ls");
    h.wait("ls 0");
    assert!(h.sees("You  ~/work"));
    enter(&mut h, "wait"); // the field is still theirs
    h.wait("Running…");
    enter(&mut h, "later");
    h.picture("console");
    h.click("Stop");
    h.wait("stopped");
    assert!(h.sees("later") && !h.sees("$ later"), "it waits in the field");
    h.click("later");
    h.key(Key::Enter);
    h.wait("$ later");
    for (key, there) in [(Key::ArrowUp, "later"), (Key::ArrowUp, "wait"), (Key::ArrowUp, "ls"), (Key::ArrowUp, "ls"), (Key::ArrowDown, "wait")] {
        h.key(key);
        assert!(h.texts().contains(&there), "{there}: {:?}", h.texts());
    }
    h.key(Key::Enter);
    h.wait("Running…");
    h.click("Stop");
    h.until("the end", |h| !h.sees("Running…"));
    h.click("Type a command…");
    enter(&mut h, "bad");
    h.wait("That is not for here.");
    enter(&mut h, "long");
    h.wait("long 59");
    let (last, field) = (h.place("Type a command…"), h.seen.iter().find(|s| s.0.contains("long 59")).unwrap().1);
    assert!(field.bottom() < last.y, "the newest is in view, above the field");
    assert!(last.y < 640.0, "and the field too: {last:?}");
    h.picture("console-long");
    h.click("Settings");
    h.wait_below("Shown");
}

#[test]
fn a_small_model_tells_how_it_went() {
    for (name, small) in [("program-small", say("The cake is ready.")), ("program-small-not", (503, json!({"error": {"message": "no room"}}).to_string()))] {
        let mut h = Hand::new(name);
        make(&h, "cake", LONG);
        let could = small.0 == 200;
        let mut answers = vec![call("cake_bake", json!({"title": "Birthday"})), say("It has begun."), small];
        if !could {
            answers.push(say("The cake is ready."));
        }
        let llm = pretend(answers);
        begin(&mut h, &llm, "more");
        std::fs::write(h.folder.join("llm.json"), json!({"url": llm.url, "model": "m", "small": "s"}).to_string()).unwrap(); // named by something else meanwhile
        h.click("More");
        h.click("Water glasses");
        h.turn(-300.0);
        h.wait_below("It can: Bake, Quick, Ring, stir.");
        h.reach("Modules");
        h.click("Chat");
        send(&mut h, "bake");
        h.wait("Water glasses: Bake");
        h.click("Allow");
        h.wait("Water glasses: Which cake?");
        h.wait("It has begun.");
        h.click("Allow");
        h.wait("The cake is ready.");
        let asked = told(&llm, 2);
        assert_eq!((asked["model"].as_str(), asked.get("tools"), asked["messages"].as_array().unwrap().len()), (Some("s"), None, 2), "neither tools nor what was said before");
        if !could {
            let asked = told(&llm, 3);
            assert!(asked["model"] == "m" && asked["messages"].to_string().contains("It has begun."));
        }
        let kept: Value = serde_json::from_slice(&std::fs::read(h.folder.join("chats.json")).unwrap()).unwrap();
        let reports = kept["chats"][0]["lines"].as_array().unwrap().iter().filter(|l| l["role"] == "report").count();
        assert_eq!(reports, 1, "{kept}");
    }
}

#[test]
fn work_in_the_background() {
    let mut h = Hand::new("program-long");
    let dir = make(&h, "cake", LONG);
    std::fs::write(dir.join("extra.json"), json!({"title": "Water glasses", "about": "Bakes.", "command": ["python3", "server.py"],
        "settings": [{"name": "OVEN", "title": "Oven", "hint": "such as gas"}, {"name": "KEY", "title": "Key", "kind": "secret"}]}).to_string()).unwrap();
    let bake = |title: &str| call("cake_bake", json!({"title": title}));
    let llm = pretend(vec![bake("Birthday"), say("It has begun."), say("Hello to you."), bake("More"), say("The cake is ready."), bake("Endless"), say("Begun again."), say("You stopped it."),
        call("cake_quick", json!({})), say("There is no oven."), call("cake_stir", json!({})), say("Stirred it.")]);
    begin(&mut h, &llm, "more");
    h.click("More");
    h.click("Water glasses");
    h.turn(-300.0); // what it says stands below it
    h.wait_below("It can: Bake, Quick, Ring, stir.");
    h.turn(-120.0);
    h.wait(": The oven is warm");
    h.open("Water glasses");
    h.click("such as gas");
    h.write("wood");
    h.click("Key");
    h.key(Key::Tab);
    h.picture("program-settings");
    h.click("Save");
    h.wait_below("It can: Bake");
    assert!(!h.sees("Save"));
    let set = h.folder.join("set/cake.json");
    assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&set).unwrap().permissions()) & 0o077, 0);
    h.reach("Modules");
    h.click("Chat");

    send(&mut h, "bake");
    h.wait("Water glasses: Bake");
    h.click("Allow");
    h.wait("It has begun.");
    h.wait("Water glasses: Which cake?");
    assert!(h.sees("✓ Water glasses has begun: Birthday") && h.sees("Water glasses: Heating…") && h.desk.talk.asks(), "{:?}", h.texts());
    h.picture("program-wish");
    send(&mut h, "hello"); // the chat goes on meanwhile
    h.wait("Hello to you.");
    h.click("A big one");
    let name = h.seen.iter().find(|s| s.0 == "Its name").unwrap().1;
    h.click_at(name.left_bottom() + egui::vec2(20.0, 22.0));
    h.write("Sacher");
    h.click("Allow");
    h.wait("The cake is ready.");
    assert!(!h.desk.talk.asks() && !h.sees("Heating"));
    let news = told(&llm, 3)["messages"].as_array().unwrap().last().unwrap()["content"].as_str().unwrap().to_string();
    assert!(news.starts_with("[News, not from them: \"Birthday\", which you sent to Water glasses, ended."), "{news}");
    let got: Value = serde_json::from_str(news.split_once("]\n").unwrap().1).unwrap();
    assert_eq!(got, json!([{"action": "accept", "content": {"name": "Sacher", "big": true}}, {"action": "cancel"}, "wood", ""]));
    let refused = told(&llm, 4)["messages"].as_array().unwrap().last().unwrap()["content"].as_str().unwrap().to_string();
    assert!(refused.contains("nothing new may begin now"), "news begins no new work: {refused}");
    h.picture("program-report");

    send(&mut h, "again");
    h.wait("Allow");
    h.click("Allow");
    h.wait("Begun again.");
    h.click("Stop");
    h.wait("You stopped it.");
    assert!(h.sees("What it was at: Heating"), "{:?}", h.texts());
    let after = told(&llm, 7)["messages"].to_string();
    assert!(after.contains("The cake is ready.") && after.contains("Birthday"), "earlier news is remembered");
    h.click("More");
    h.click("Ring the bell"); // nobody is asked, and no model is told
    h.wait(": Someone is at the door");
    assert!(h.sees("Ring: ") && !h.sees("Ring the bell") && h.desk.talk.unheard.is_none(), "{:?}", h.texts());
    h.click("Chat"); // looking elsewhere, it is announced
    h.until("news", |h| h.desk.talk.unheard.is_some());
    h.click("More");
    h.wait(": Someone is at the door");
    h.picture("program-button");
    h.click("Stop");
    h.wait(": Stopped.");
    assert!(h.sees("Ring the bell"));
    h.reach("Modules");
    h.click("Chat");
    send(&mut h, "quick");
    h.wait("Allow");
    h.click("Allow");
    h.wait("There is no oven.");
    assert_eq!(told(&llm, 9)["messages"].as_array().unwrap().last().unwrap()["content"], "error: no oven", "what fails at once is told at once");
    send(&mut h, "stir");
    h.wait("Heating…");
    h.wait("Stirred it.");
}

/// The real Claude Code with a program, where LIVE names a model.
#[test]
fn live() {
    let Ok(model) = std::env::var("LIVE") else { return };
    let mut h = Hand::new("program-live");
    let dir = make(&h, "water", SERVER);
    begin(&mut h, &pretend(vec![]), "more");
    let work = h.folder.join("work");
    std::fs::create_dir_all(&work).unwrap();
    std::fs::write(h.folder.join("llm.json"), json!({"claude": {"folder": work, "model": model}}).to_string()).unwrap();
    h.desk = Desk::new(&h.folder, Arc::new(|| ()));
    h.give(vec![]);
    turn_on(&mut h);
    send(&mut h, "I drank two glasses of water. How many is that today?");
    let begun = Instant::now();
    while !h.sees("Send") && begun.elapsed().as_secs() < 50 {
        h.desk.work();
        h.give(vec![]);
        if h.desk.talk.asks() && h.sees("Allow") {
            println!("asked: {:?}", h.texts().iter().rev().take(6).collect::<Vec<_>>());
            h.click("Allow");
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    println!("{:?}, count {:?}", h.texts(), std::fs::read_to_string(dir.join("data/count")));
}

/// What NO names is refused, SET is what is set for the module, and work in the background is waited for.
/// A module folder MODULE with the service URL, KEY and model MODEL: says each line of SAY, allows everything, and undoes the last.
#[test]
fn rehearsal() {
    let var = |name| std::env::var(name).ok();
    let (Some(from), Some(url), Some(say)) = (var("MODULE"), var("URL"), var("SAY")) else { return };
    let mut h = Hand::new("program-rehearsal");
    let dir = h.folder.join("modules/mine");
    assert!(std::process::Command::new("cp").arg("-r").arg(from).arg({ std::fs::create_dir_all(dir.parent().unwrap()).unwrap(); &dir }).status().unwrap().success());
    std::fs::write(h.folder.join("llm.json"), json!({"url": url, "model": var("MODEL")}).to_string()).unwrap();
    std::fs::write(h.folder.join("llm.key"), var("KEY").unwrap_or_default()).unwrap();
    std::fs::write(h.folder.join("settings.json"), json!({"on": {"llm": "", "chat": ""}, "tab": "more"}).to_string()).unwrap();
    if let Some(set) = var("SET") {
        std::fs::create_dir_all(h.folder.join("set")).unwrap();
        std::fs::write(h.folder.join("set/mine.json"), set).unwrap();
    }
    h.desk = Desk::new(&h.folder, Arc::new(|| ()));
    h.give(vec![]);
    let title = serde_json::from_slice::<Value>(&std::fs::read(dir.join("extra.json")).unwrap()).unwrap()["title"].as_str().unwrap().to_string();
    h.reach(&title);
    h.click(&title);
    for _ in 0..200 { // the list may be longer than the window
        if h.texts().iter().any(|t| t.starts_with("It can:")) {
            break;
        }
        h.turn(-60.0);
        std::thread::sleep(Duration::from_millis(20));
    }
    h.wait_below("It can:");
    h.reach("Modules");
    h.click("Chat");
    for words in say.lines() {
        h.click("Write to Nikki…");
        h.write(words);
        h.key(Key::Enter);
        let begun = Instant::now();
        let mut seen = String::new();
        let at_work = |h: &Hand| h.texts().iter().find(|t| t.starts_with(&format!("{title}: ")) && t.ends_with('…')).map(|t| t.to_string());
        while (!h.sees("Send") || at_work(&h).is_some()) && begun.elapsed().as_secs() < 80 {
            h.desk.work();
            h.give(vec![]);
            if let Some(now) = at_work(&h).filter(|n| *n != seen) {
                println!("  {now}");
                seen = now;
            }
            if h.desk.talk.asks() && h.sees("Allow") {
                let asked: Vec<String> = h.texts().iter().rev().take(6).map(|t| t.to_string()).collect();
                println!("asked: {asked:?}");
                h.picture("program-leave-live");
                h.click(if var("NO").is_some_and(|no| asked.concat().contains(&no)) { "No" } else { "Allow" });
            }
            std::thread::sleep(Duration::from_millis(40));
        }
    }
    println!("{:#?}", h.texts());
    h.picture("program-rehearsal");
    if let Some(at) = undo(&h) {
        h.click_at(at);
        h.wait("Undone");
        println!("undone");
    }
}
