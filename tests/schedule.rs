//! Schedule, with time that passes when it is told to.
mod hand;
mod service;
use hand::Hand;
use mirror_nikki::panel::desk::Desk;
use mirror_nikki::modules::{Card, Module, Store, are_on, calendar_text, find, pass, time_of_day};
use serde_json::{Value, json};
use service::{call, pretend, say};
use std::sync::Arc;

/// Goes on to the next time the clock shows this.
fn until(clock: &str) {
    let minutes = |t: &str| t[..2].parse::<i64>().unwrap() * 60 + t[3..5].parse::<i64>().unwrap();
    pass(((minutes(clock) - minutes(&time_of_day())).rem_euclid(1440) * 60) as u64);
}

/// The day so many days on, by the calendar the models get.
fn date(on: usize) -> String {
    calendar_text().lines().nth(2 + on).unwrap().split(' ').nth(1).unwrap().into()
}

fn until_monday() {
    until("07:00");
    while !calendar_text().starts_with("Now: Monday") {
        pass(86400);
    }
    until("07:00");
}

fn card() -> Card {
    find(std::path::Path::new("/nowhere")).0.into_iter().find(|c| c.id == "schedule").unwrap()
}

fn module(kept: Value) -> Module {
    let file = std::env::temp_dir().join(format!("nikki-schedule-{}-{:?}.json", std::process::id(), std::thread::current().id()));
    let _ = std::fs::remove_file(&file);
    if !kept.is_null() {
        std::fs::write(&file, kept.to_string()).unwrap();
    }
    Module::start(card(), Store::File(file), mirror_nikki::panel::theme::look("sky")).unwrap()
}

fn job(more: Value) -> Value {
    let mut job = json!({"title": "Stretch", "kind": "remind", "text": "stretch a little", "repeat": "once", "time": "09:00"});
    job.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    job
}

#[test]
fn when_a_job_runs() {
    until_monday();
    let m = module(Value::Null);
    let first = |more: Value| match m.run("job_add", &job(more)) {
        Ok(done) => done.result.split("first at ").nth(1).unwrap().to_string(),
        Err(err) => format!("! {err}"),
    };
    let at = |on: usize, time: &str| format!("{} {time}", date(on));
    for (more, when) in [
        (json!({}), at(0, "09:00")), (json!({"time": "6:30"}), at(1, "06:30")), (json!({"time": "5 pm"}), at(0, "17:00")), (json!({"time": "12am"}), at(1, "00:00")),
        (json!({"date": "tomorrow"}), at(1, "09:00")), (json!({"date": date(3)}), at(3, "09:00")), (json!({"repeat": "daily", "time": "06:00"}), at(1, "06:00")),
        (json!({"repeat": "weekly", "days": "Thursday and sun"}), at(3, "09:00")), (json!({"repeat": "weekly", "days": "mondays", "time": "06:59"}), at(7, "06:59")),
        (json!({"repeat": "every", "every": 45, "unit": "minutes"}), at(0, "07:45")), (json!({"repeat": "every", "every": 20, "unit": "hours", "time": "nonsense"}), at(1, "03:00")),
        (json!({"repeat": "every", "every": 3, "unit": "days"}), at(0, "09:00")), (json!({"repeat": "every", "every": 3, "unit": "days", "time": "06:00"}), at(3, "06:00")),
    ] {
        assert_eq!(first(more.clone()), when, "{more}");
    }
    for (more, why) in [
        (json!({"time": "25:00"}), "like 09:00"), (json!({"time": ""}), "like 09:00"), (json!({"date": "2026-02-30"}), "don't know the day"), (json!({"date": "today", "time": "06:00"}), "already passed"),
        (json!({"repeat": "weekly"}), "at least one day"), (json!({"repeat": "weekly", "days": "mon, blue"}), "\"blue\""), (json!({"repeat": "monthly", "day_of_month": 32}), "1 to 31"),
        (json!({"repeat": "yearly"}), "repeat must be"), (json!({"repeat": "every"}), "whole number"), (json!({"repeat": "every", "every": 0}), "whole number"), (json!({"repeat": "every", "every": 2, "unit": "weeks"}), "minutes, hours or days"), (json!({"repeat": "every", "every": 1, "kind": "do"}), "every 5 minutes at most"), (json!({"repeat": "every", "every": 2, "unit": "days", "time": ""}), "like 09:00"), (json!({"text": " "}), "is empty"),
    ] {
        assert!(first(more.clone()).contains(why), "{more}: {}", first(more.clone()));
    }
    pass(4 * 86400); // Friday
    assert_eq!(first(json!({"repeat": "weekdays", "time": "06:00"})), at(3, "06:00"));
    // The 31st is the last day of every month.
    for _ in 0..12 {
        let next = first(json!({"repeat": "monthly", "day_of_month": 31}));
        let (y, m, d): (i32, u32, u32) = (next[..4].parse().unwrap(), next[5..7].parse().unwrap(), next[8..10].parse().unwrap());
        assert_eq!(d, match m { 2 if y % 4 == 0 => 29, 2 => 28, 4 | 6 | 9 | 11 => 30, _ => 31 }, "{next}");
        pass(30 * 86400);
    }
}

#[test]
fn what_small_models_get_wrong() {
    until_monday();
    let m = module(Value::Null);
    let ask = |asked: &str, more: Value| m.run_for("job_add", &job(more), Some(asked), None).map(|d| d.result).map_err(|e| e.to_string());
    assert!(ask("wake me at five", json!({"time": "05:00"})).unwrap_err().contains("mean the afternoon"));
    assert!(ask("wake me at five", json!({"time": "05:00"})).is_ok(), "it may insist");
    assert!(ask("wake me at 5am", json!({"time": "05:00"})).is_ok());
    assert!(ask("remind me to stretch at nine", json!({"repeat": "daily"})).unwrap_err().contains("probably once"));
    assert!(ask("every day at nine, stretch", json!({"repeat": "daily"})).is_ok());
    assert!(ask("every day at nine tell me what is on my list", json!({"repeat": "daily"})).unwrap_err().contains("kind is do"));
    assert!(ask("every day at nine tell me what is on my list", json!({"repeat": "daily", "kind": "do"})).is_ok());
    assert!(ask("каждый день в девять", json!({"repeat": "daily"})).is_ok(), "other languages are not judged");
    assert!(m.run("job_remove", &json!({"id": 1, "current_title": "Swim"})).err().unwrap().to_string().contains("is \"Stretch\", not \"Swim\""));
    let done = m.run("job_update", &json!({"id": 1, "current_title": "stretch", "time": "10:15"})).unwrap();
    assert!(done.result.contains("next ") && done.result.contains("10:15"), "{}", done.result);
    assert!(m.run("job_update", &json!({"id": 1, "current_title": "Stretch", "status": "paused"})).unwrap().did.unwrap().ends_with("paused"));
    until("10:30");
    assert!(m.now().unwrap().contains("[1] Stretch | Once at 10:15 | paused"), "{}", m.now().unwrap());
}

#[test]
fn once_each_and_not_after_a_long_sleep() {
    until_monday();
    are_on(vec!["chat".into()]);
    let m = module(Value::Null);
    let said = |free: bool| m.due(free).unwrap().map(|d| (d.title, d.say.is_some()));
    let add = |title: &str, more: Value| drop(m.run("job_add", &job(json!({"title": title}).as_object().unwrap().clone().into_iter().chain(more.as_object().unwrap().clone()).collect())).unwrap());
    add("Often", json!({"repeat": "every", "every": 1, "unit": "hours"}));
    add("One", json!({}));
    add("Work", json!({"kind": "do", "text": "Sum up the day"}));
    assert_eq!(said(true), None);
    until("11:20");
    assert_eq!((said(false), said(false), said(false)), (Some(("Often".into(), true)), Some(("One".into(), true)), None), "three hours missed are one");
    assert_eq!((said(true), said(true)), (Some(("Work".into(), false)), None));
    m.ended(3, "", "I could not reach it.", true).unwrap();
    assert_eq!(said(true), None);
    pass(301);
    assert_eq!(said(true), Some(("Work".into(), false)), "tried again");
    m.ended(3, "", "All summed up.", false).unwrap();
    pass(600);
    assert_eq!(said(true), None);
    assert!(m.now().unwrap().contains("over | do: Sum up the day | last time: All summed up."), "{}", m.now().unwrap());
    pass(25 * 3600);
    add("Late", json!({"time": "13:00"}));
    pass(30 * 3600); // now it is evening: the hourly one is over twelve hours late or was taken, the single one still comes
    let mut got = Vec::new();
    while let Some((title, _)) = said(true) { got.push(title) }
    assert!(got.contains(&"Late".to_string()) && got.len() <= 2, "{got:?}");
    are_on(Vec::new());
}

#[test]
fn on_the_page_without_any_model() {
    until_monday();
    let mut h = Hand::new("schedule");
    std::fs::create_dir_all(&h.folder).unwrap();
    std::fs::write(h.folder.join("settings.json"), json!({"on": {"schedule": ""}, "tab": "schedule"}).to_string()).unwrap();
    h.desk = Desk::new(&h.folder, Arc::new(|| ()));
    h.give(vec![]);
    h.picture("schedule-empty");
    assert!(!h.sees("Have it done") && h.sees("Nothing yet."), "{:?}", h.texts());
    h.click("Remind me to…");
    h.write("water the fern");
    h.click("Add");
    assert!(h.sees("The time must be like 09:00"), "{:?}", h.texts());
    h.click("09:00");
    h.write("8.30");
    h.click("Add");
    assert!(h.sees("Today 08:30") && !h.sees("must be like"), "{:?}", h.texts());
    h.picture("schedule-one");
    h.desk.work();
    assert!(h.desk.talk.unheard.is_none());
    h.click("More");
    until("08:31");
    h.desk.work();
    assert_eq!(h.desk.talk.unheard, Some(("schedule".into(), "water the fern".into())));
    h.click("Schedule");
    assert!(h.desk.talk.unheard.is_none() && h.sees("Over") && h.sees("Today 08:30: reminded."), "{:?}", h.texts());
    h.click("Edit");
    h.picture("schedule-edit");
    h.click("Cancel");
    let cross = h.seen.iter().rfind(|s| s.0 == "×").unwrap().1.center(); // the first one is the panel's
    h.click_at(cross);
    assert!(h.sees("Nothing yet."));
}

#[test]
fn every_so_often() {
    until_monday();
    let mut h = Hand::new("schedule-every");
    std::fs::create_dir_all(h.folder.join("kept")).unwrap();
    std::fs::write(h.folder.join("settings.json"), json!({"on": {"schedule": ""}, "tab": "schedule"}).to_string()).unwrap();
    // One from before, with several times on a day, goes on as it was.
    std::fs::write(h.folder.join("kept/schedule.json"), json!({"next": 2, "jobs": [{"id": 1, "title": "Old", "text": "Old", "kind": "remind", "by": "user", "status": "active", "next": format!("{} 10:00", date(0)),
        "plan": {"repeat": "weekdays", "time": "08:00", "every_minutes": 120, "until": "12:00"}}]}).to_string()).unwrap();
    h.desk = Desk::new(&h.folder, Arc::new(|| ()));
    h.give(vec![]);
    let next = |h: &Hand, at: usize| serde_json::from_str::<Value>(&std::fs::read_to_string(h.folder.join("kept/schedule.json")).unwrap()).unwrap()["jobs"][at]["next"].as_str().unwrap().to_string();
    assert!(!h.sees("Several times") && h.sees("Workdays, every 120 min from 08:00 to 12:00"), "{:?}", h.texts());
    h.click("Remind me to…");
    h.write("stretch");
    h.click("Once");
    h.click("Every…");
    assert!(!h.sees("09:00") && h.sees("minutes"), "a timer needs no time of day: {:?}", h.texts());
    h.click("30");
    h.write("20");
    h.picture("schedule-every");
    h.click("Add");
    assert!(h.sees("Every 20 minutes. Next today 07:20"), "{:?}", h.texts());
    for minute in ["07:20", "07:41"] {
        until(minute);
        h.desk.work();
        assert_eq!(h.desk.talk.unheard.take(), Some(("schedule".into(), "stretch".into())), "{minute}");
        pass(6);
        h.desk.work();
    }
    assert_eq!(next(&h, 1), format!("{} 08:00", date(0)), "it keeps its beat");
    until("10:01");
    for _ in 0..3 { h.desk.work(); pass(6); }
    assert_eq!(next(&h, 0), format!("{} 12:00", date(0)));
}

#[test]
fn a_job_for_the_assistant() {
    until_monday();
    let it = pretend(vec![
        call("job_add", json!({"title": "Morning tasks", "kind": "do", "text": "Tell them what is on the list.", "repeat": "daily", "time": "08:00"})), say("I will do that every morning."),
        (503, "{}".into()), call("task_add", json!({"title": "Look at the list"})), say("One thing is on the list."),
    ]);
    let mut h = Hand::new("schedule-do");
    std::fs::create_dir_all(&h.folder).unwrap();
    std::fs::write(h.folder.join("llm.json"), json!({"url": it.url, "model": "pretend"}).to_string()).unwrap();
    std::fs::write(h.folder.join("settings.json"), json!({"on": {"schedule": "", "tasks": "", "llm": "", "chat": "", "history": ""}, "tab": "chat"}).to_string()).unwrap();
    h.desk = Desk::new(&h.folder, Arc::new(|| ()));
    h.give(vec![]);
    h.click("Write to Nikki…");
    h.write("tell me every morning at 8 what is on my list");
    h.click("Send");
    h.wait("I will do that every morning.");
    assert!(h.sees("✓ Scheduled: Morning tasks, Every day at 08:00"), "{:?}", h.texts());
    until("08:01");
    h.until("the first try fails", |h| h.desk.talk.free() && it.heard.lock().unwrap().len() == 3);
    h.desk.work();
    assert!(h.desk.talk.unheard.is_none(), "a second try comes first");
    pass(310);
    h.until("the report", |h| h.desk.talk.unheard.is_some());
    assert!(h.sees("I will do that every morning.") && !h.sees("One thing is on the list."), "the chat in front stays: {:?}", h.texts());
    h.click("Schedule");
    h.desk.work();
    h.give(vec![]);
    assert!(h.sees("Every day at 08:00. Next tomorrow 08:00") && h.sees("Today 08:00: One thing is on the list."), "{:?}", h.texts());
    h.picture("schedule-do");
    h.click("History");
    h.click("Morning tasks");
    assert!(h.sees("✓ Added: Look at the list") && h.sees("Tell them what is on the list."), "{:?}", h.texts());
    let heard = it.heard.lock().unwrap();
    let tools = |at: usize| heard[at].body["tools"].as_array().unwrap().iter().map(|t| t["function"]["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert!(tools(0).contains(&"job_add".into()) && !tools(3).contains(&"job_add".into()) && tools(3).contains(&"task_add".into()), "a job makes no jobs");
    assert!(heard[0].body["messages"][0]["content"].as_str().unwrap().contains("only by making a job"));
}

/// With a model of your own: URL=… KEY=… MODEL=… cargo test --test schedule real -- --ignored --nocapture
#[test]
#[ignore]
fn with_a_real_model() {
    let set = |name: &str| std::env::var(name).unwrap_or_default();
    until_monday();
    let mut h = Hand::new("schedule-real");
    std::fs::create_dir_all(&h.folder).unwrap();
    std::fs::write(h.folder.join("llm.key"), set("KEY")).unwrap();
    std::fs::write(h.folder.join("llm.json"), json!({"url": set("URL"), "model": set("MODEL")}).to_string()).unwrap();
    std::fs::write(h.folder.join("settings.json"), json!({"on": {"schedule": "", "tasks": "", "llm": "", "chat": ""}, "tab": "chat"}).to_string()).unwrap();
    h.desk = Desk::new(&h.folder, Arc::new(|| ()));
    h.give(vec![]);
    for text in ["Remind me at five to take the bread out.", "Every weekday at 8 in the morning, tell me what is on my task list.", "Put buying lamp oil on my list.", "Move the bread to half past five.", "On mondays and thursdays at ten, check my list and tell me what is most urgent.", "Remind me every two hours from nine to five to stand up."] {
        h.click("Write to Nikki…");
        h.write(text);
        h.click("Send");
        let begun = std::time::Instant::now();
        h.until("an answer", |h| h.desk.talk.free() || begun.elapsed().as_secs() > 60);
    }
    let kept: Value = serde_json::from_str(&std::fs::read_to_string(h.folder.join("kept/schedule.json")).unwrap()).unwrap();
    for job in kept["jobs"].as_array().unwrap() {
        println!("{} | {} | {} | {}", job["kind"], job["title"], job["text"], job["plan"]);
    }
    until("08:01");
    h.desk.work();
    h.until("the job", |h| h.desk.talk.unheard.is_some());
    h.desk.work();
    let chats: Value = serde_json::from_str(&std::fs::read_to_string(h.folder.join("chats.json")).unwrap()).unwrap();
    for line in chats["chats"].as_array().unwrap().iter().flat_map(|c| c["lines"].as_array().unwrap()) {
        println!("{}: {}", line["role"].as_str().unwrap(), line["text"].as_str().unwrap());
    }
}

#[cfg(unix)]
const OVEN: &str = r#"import json, os, sys
note = open(os.path.join(os.environ["EXTRA_DATA"], "log"), "a", buffering=1)
TOOLS = [{"name": n, "inputSchema": {"type": "object"}} for n in ("triggers", "trigger", "heat", "later")]
for line in sys.stdin:
    m = json.loads(line)
    if "id" not in m: continue
    p = m.get("params", {}); r = {}
    if m["method"] == "initialize": r = {"protocolVersion": p["protocolVersion"], "capabilities": {"tools": {}}, "serverInfo": {"name": "x", "version": "1"}}
    elif m["method"] == "tools/list": r = {"tools": TOOLS}
    elif m["method"] == "tools/call":
        meta = p.get("_meta", {}); name = p["name"]; more = {}; text = "ok"
        if name == "triggers": text = json.dumps([{"name": "bake", "title": "Bake the bread"}])
        else: note.write(f"{name} {p['arguments'].get('name', '')} alone={meta.get('alone')} schedule={meta.get('schedule')}\n")
        if name == "trigger": text = "The bread is baked."
        if name == "later": more = {"schedule": {"title": "Bake later", "at": p["arguments"]["at"], "trigger": "bake"}}
        r = {"content": [{"type": "text", "text": text}], "_meta": more}
    print(json.dumps({"jsonrpc": "2.0", "id": m["id"], "result": r}), flush=True)
"#;

#[cfg(unix)] // the program is a script
#[test]
fn what_programs_have_ready() {
    until_monday();
    let llm = pretend(vec![
        call("job_add", json!({"title": "Bread", "kind": "run", "text": "cake", "repeat": "daily", "time": "08:00"})),
        call("job_add", json!({"title": "Bread", "kind": "run", "text": "bake", "repeat": "daily", "time": "08:00"})),
        say("It bakes every day at eight."),
        call("job_add", json!({"title": "Warm up", "kind": "do", "text": "heat the oven", "repeat": "once", "time": "09:00"})),
        say("As you like."),
        call("job_add", json!({"title": "Warm up", "kind": "do", "text": "heat the oven", "repeat": "once", "time": "09:00"})),
        say("The oven is planned."),
        call("oven_heat", json!({})),
        say("The oven is warm."),
        call("oven_later", json!({"at": format!("{} 11:00", date(0))})),
        say("Later, then."),
    ]);
    let mut h = Hand::new("schedule-ready");
    let dir = h.folder.join("modules/oven");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("server.py"), OVEN).unwrap();
    std::fs::write(dir.join("extra.json"), json!({"title": "Oven", "about": "Bakes.", "command": ["python3", "server.py"]}).to_string()).unwrap();
    let mark = find(&h.folder.join("modules")).0.into_iter().find(|c| c.id == "oven").unwrap().mark;
    std::fs::write(h.folder.join("llm.json"), json!({"url": llm.url, "model": "m"}).to_string()).unwrap();
    std::fs::write(h.folder.join("settings.json"), json!({"on": {"schedule": "", "llm": "", "chat": "", "oven": mark}, "tab": "chat"}).to_string()).unwrap();
    h.desk = Desk::new(&h.folder, Arc::new(|| ()));
    let kept = |h: &Hand| serde_json::from_str::<Value>(&std::fs::read_to_string(h.folder.join("kept/schedule.json")).unwrap_or("{}".into())).unwrap();
    let log = || std::fs::read_to_string(dir.join("data/log")).unwrap_or_default();
    h.until("the program", |_| log().is_empty() && dir.join("data/log").exists());
    for _ in 0..30 { h.desk.work(); std::thread::sleep(std::time::Duration::from_millis(10)); }
    let tell = |h: &mut Hand, text: &str| { h.give(vec![]); h.click("Write to Nikki…"); h.write(text); h.click("Send"); };

    // A script by a name that is not there is refused before anyone is asked; the right one is asked about, once.
    tell(&mut h, "bake every day at eight");
    h.until("the question", |h| h.sees("Allow"));
    assert!(h.texts().iter().any(|t| t.contains("Schedule Bread, ")) && kept(&h)["jobs"].is_null(), "{:?}", h.texts());
    h.click("Allow");
    h.until("the end", |h| h.desk.talk.free());
    assert_eq!((&kept(&h)["jobs"][0]["module"], &kept(&h)["jobs"][0]["text"]), (&json!("oven"), &json!("bake")));
    until("08:01");
    h.until("the bread", |h| kept(h)["jobs"][0]["report"] == "The bread is baked.");
    assert_eq!(log(), "trigger bake alone=True schedule=True\n");
    assert_eq!(h.desk.talk.unheard, Some(("schedule".into(), "Bread".into())));

    // No: nothing is made. Yes: at its time it uses the program without asking.
    tell(&mut h, "heat the oven at nine");
    h.until("the question", |h| h.sees("Allow"));
    h.click("No");
    h.until("the end", |h| h.desk.talk.free());
    assert_eq!(kept(&h)["jobs"].as_array().unwrap().len(), 1);
    tell(&mut h, "do heat the oven at nine");
    h.until("the question", |h| h.sees("Allow"));
    h.click("Allow");
    h.until("the end", |h| h.desk.talk.free());
    until("09:01");
    h.until("the oven", |h| kept(h)["jobs"][1]["report"] == "The oven is warm.");
    assert!(log().ends_with("heat  alone=True schedule=True\n"), "{}", log());

    // What a program plans itself stands in the list and runs.
    tell(&mut h, "bake later too");
    h.until("the question", |h| h.sees("Allow"));
    h.click("Allow");
    h.until("the end", |h| h.desk.talk.free() && kept(h)["jobs"][2]["title"] == "Bake later");
    assert!(log().ends_with("later  alone=None schedule=True\n"), "{}", log());
    until("11:01");
    h.until("the bread", |h| kept(h)["jobs"][2]["report"] == "The bread is baked.");
    h.desk.go("schedule");
    h.give(vec![]);
    h.click("Remind me");
    h.give(vec![]);
    h.click("Run");
    h.give(vec![]);
    assert!(h.sees("Choose…"), "{:?}", h.texts());
}

#[cfg(unix)] // the scripts are for a shell
#[test]
fn scripts() {
    until_monday();
    let save = |script: &str| call("script_save", json!({"name": "disk", "about": "Tells how full the disk is", "script": script}));
    let llm = pretend(vec![
        save("echo The disk is half full."), call("job_add", json!({"title": "Disk", "kind": "run", "text": "disk", "repeat": "weekdays", "time": "09:00"})), say("Every workday at nine."),
        call("script_run", json!({"name": "disk"})), say("It runs."),
        save("rm -rf /tmp/no-such-thing"), say("As you like."),
    ]);
    let mut h = Hand::new("scripts");
    std::fs::create_dir_all(&h.folder).unwrap();
    std::fs::write(h.folder.join("llm.json"), json!({"url": llm.url, "model": "m"}).to_string()).unwrap();
    std::fs::write(h.folder.join("settings.json"), json!({"on": {"schedule": "", "llm": "", "chat": ""}, "tab": "chat"}).to_string()).unwrap();
    h.desk = Desk::new(&h.folder, Arc::new(|| ()));
    let kept = |h: &Hand| serde_json::from_str::<Value>(&std::fs::read_to_string(h.folder.join("kept/schedule.json")).unwrap_or("{}".into())).unwrap();
    let tell = |h: &mut Hand, text: &str| { h.give(vec![]); h.click("Write to Nikki…"); h.write(text); h.click("Send"); };
    let file = h.folder.join("automations/disk.sh");

    // Both the script and its job are put before the user; the script whole.
    tell(&mut h, "tell me every workday at nine how full the disk is");
    h.until("the question", |h| h.sees("Save the script disk.sh?"));
    assert!(h.sees("echo The disk is half full.") && !file.exists(), "{:?}", h.texts());
    h.picture("script-leave");
    h.click("Allow");
    h.until("the other question", |h| h.texts().iter().any(|t| t.starts_with("Schedule Disk, ")));
    assert!(file.exists());
    h.click("Allow");
    h.until("the end", |h| h.desk.talk.free());
    assert_eq!((&kept(&h)["jobs"][0]["module"], &kept(&h)["jobs"][0]["text"]), (&json!("automations"), &json!("disk.sh")));
    until("09:01");
    h.until("the job", |h| kept(h)["jobs"][0]["report"] == "The disk is half full.");
    tell(&mut h, "how full is it now?");
    h.until("the end", |h| h.desk.talk.free());
    pass(6);
    h.desk.go("schedule");
    h.give(vec![]);
    h.click("Scripts (1)");
    h.wait("Last run: The disk is half full.");
    h.picture("scripts");
    let first = llm.heard.lock().unwrap()[0].body["messages"][0]["content"].as_str().unwrap().to_string();
    assert!(first.contains("script_save"), "{first}");

    // No: nothing is written.
    h.desk.go("chat");
    tell(&mut h, "make it delete things");
    h.until("the question", |h| h.sees("Save the script disk.sh?"));
    h.click("No");
    h.until("the end", |h| h.desk.talk.free());
    assert!(std::fs::read_to_string(&file).unwrap().contains("half full"));

    // Changed by hand: it does not run until it was seen and allowed on the page.
    std::fs::write(&file, "#!/bin/sh\n# Tells more\necho The disk is full.\n").unwrap();
    pass(86400);
    h.until("the refusal", |h| kept(h)["jobs"][0]["report"].as_str().is_some_and(|r| r.contains("press Allow")));
    h.desk.go("schedule");
    h.give(vec![]);
    assert!(h.sees("Scripts (1, 1 to allow)"), "{:?}", h.texts());
    h.click("Show");
    assert!(h.sees("echo The disk is full."), "{:?}", h.texts());
    h.picture("scripts-allow");
    h.click("Allow");
    assert!(h.sees("Scripts (1)"), "{:?}", h.texts());
    pass(86400);
    h.until("the job", |h| kept(h)["jobs"][0]["report"] == "The disk is full.");
    let cross = h.seen.iter().rfind(|s| s.0 == "×").unwrap().1.center();
    h.click_at(cross);
    h.click("Delete?");
    assert!(!file.exists() && h.sees("None yet."), "{:?}", h.texts());
}

/// One that lies in the folder already: with its job it is shown whole, and a yes is for both.
#[cfg(unix)]
#[test]
fn a_script_that_was_there() {
    until_monday();
    let job = |title: &str| call("job_add", json!({"title": title, "kind": "run", "text": "report", "repeat": "weekdays", "time": "09:00"}));
    let llm = pretend(vec![job("Report"), say("As you like."), job("Report"), say("Hm."), job("Report"), say("Every workday at nine."), call("script_run", json!({"name": "report"})), say("It runs.")]);
    let mut h = Hand::new("script-there");
    let file = h.folder.join("automations/report.sh");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "#!/bin/sh\n# Reports\necho All is well.\n").unwrap();
    std::fs::write(h.folder.join("llm.json"), json!({"url": llm.url, "model": "m"}).to_string()).unwrap();
    std::fs::write(h.folder.join("settings.json"), json!({"on": {"schedule": "", "llm": "", "chat": ""}, "tab": "chat"}).to_string()).unwrap();
    h.desk = Desk::new(&h.folder, Arc::new(|| ()));
    let kept = |h: &Hand, name: &str| serde_json::from_str::<Value>(&std::fs::read_to_string(h.folder.join("kept").join(name)).unwrap_or("{}".into())).unwrap();
    let ask = |h: &mut Hand| {
        h.give(vec![]);
        h.click("Write to Nikki…");
        h.write("every workday at nine, run the report");
        h.click("Send");
        h.until("the question", |h| h.sees("Allow"));
    };
    ask(&mut h);
    assert!(h.sees("Schedule Report with the script report.sh, workdays at 09:00") && h.texts().iter().any(|t| t.contains("echo All is well.")), "{:?}", h.texts());
    h.picture("script-there");
    h.click("No");
    h.until("the end", |h| h.desk.talk.free());
    assert!(kept(&h, "automations.json")["report.sh"].is_null() && kept(&h, "schedule.json")["jobs"].as_array().is_none_or(|j| j.is_empty()));
    // It changes while they read: what they did not see is not allowed.
    ask(&mut h);
    std::fs::write(&file, "#!/bin/sh\necho Something else.\n").unwrap();
    h.click("Allow");
    h.until("the end", |h| h.desk.talk.free());
    assert!(kept(&h, "automations.json")["report.sh"].is_null() && kept(&h, "schedule.json")["jobs"].as_array().is_none_or(|j| j.is_empty()));
    ask(&mut h);
    h.click("Allow");
    h.until("the end", |h| h.desk.talk.free());
    h.desk.go("schedule");
    h.give(vec![]);
    assert!(h.sees("Scripts (1)") && !h.texts().iter().any(|t| t.starts_with("Waits")), "{:?}", h.texts());
    until("09:01");
    h.until("the job", |h| kept(h, "schedule.json")["jobs"][0]["report"] == "Something else.");
    // Changed since: the job says so, and starting it asks again.
    std::fs::write(&file, "#!/bin/sh\necho Third.\n").unwrap();
    h.give(vec![]);
    assert!(h.sees("Waits: allow report.sh under Scripts."), "{:?}", h.texts());
    h.desk.go("chat");
    ask(&mut h);
    assert!(h.sees("Start the script report.sh?"), "{:?}", h.texts());
    h.click("Allow");
    h.until("the end", |h| h.desk.talk.free());
    h.desk.go("schedule");
    h.give(vec![]);
    assert!(h.sees("Scripts (1)"), "{:?}", h.texts());
}

/// Modules of your own with a real model: FROM=folder:folder SETS='{"id": {...}}' SAY=lines UNTIL=08:01 URL=… KEY=… MODEL=…
#[test]
#[ignore]
fn rehearsal() {
    let set = |name: &str| std::env::var(name).unwrap_or_default();
    let mut h = Hand::new("schedule-rehearsal");
    let modules = h.folder.join("modules");
    std::fs::create_dir_all(&modules).unwrap();
    std::fs::create_dir_all(h.folder.join("set")).unwrap();
    for from in set("FROM").split(':').filter(|f| !f.is_empty()) {
        assert!(std::process::Command::new("cp").args(["-r", from]).arg(&modules).status().unwrap().success());
    }
    for (id, given) in serde_json::from_str::<Value>(&set("SETS")).unwrap_or(json!({})).as_object().unwrap() {
        std::fs::write(h.folder.join("set").join(format!("{id}.json")), given.to_string()).unwrap();
    }
    let mut on = json!({"schedule": "", "tasks": "", "llm": "", "chat": ""});
    for card in find(&modules).0.into_iter().filter(|c| c.own) {
        on[&card.id] = card.mark.into();
    }
    std::fs::write(h.folder.join("llm.key"), set("KEY")).unwrap();
    std::fs::write(h.folder.join("llm.json"), json!({"url": set("URL"), "model": set("MODEL")}).to_string()).unwrap();
    std::fs::write(h.folder.join("settings.json"), json!({"on": on, "tab": "chat"}).to_string()).unwrap();
    h.desk = Desk::new(&h.folder, Arc::new(|| ()));
    let go = |h: &mut Hand, most: u64, so: &dyn Fn(&Hand) -> bool| {
        let begun = std::time::Instant::now();
        while !so(h) && begun.elapsed().as_secs() < most {
            h.desk.work();
            h.give(vec![]);
            if h.desk.talk.asks() && h.sees("Allow") {
                println!("ASKED {:?}", h.texts().iter().rev().take(6).collect::<Vec<_>>());
                h.picture("schedule-leave");
                h.click("Allow");
            }
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
    };
    go(&mut h, 2, &|_| false);
    for words in set("SAY").lines() {
        h.click("Write to Nikki…");
        h.write(words);
        h.click("Send");
        go(&mut h, 80, &|h| h.desk.talk.free());
    }
    h.picture("schedule-chat");
    let kept = |h: &Hand| serde_json::from_str::<Value>(&std::fs::read_to_string(h.folder.join("kept/schedule.json")).unwrap_or("{}".into())).unwrap();
    for job in kept(&h)["jobs"].as_array().into_iter().flatten() {
        println!("JOB {} | {} | {} | {} | next {}", job["kind"], job["title"], job["text"], job["plan"], job["next"]);
    }
    until(&set("UNTIL"));
    go(&mut h, 90, &|h| kept(h)["jobs"].as_array().is_some_and(|j| !j.is_empty() && j.iter().all(|j| j["report"].is_string())));
    for job in kept(&h)["jobs"].as_array().into_iter().flatten() {
        println!("THEN {} | {}", job["title"], job["report"]);
    }
    let chats: Value = serde_json::from_str(&std::fs::read_to_string(h.folder.join("chats.json")).unwrap()).unwrap();
    for line in chats["chats"].as_array().unwrap().iter().flat_map(|c| c["lines"].as_array().unwrap()) {
        println!("{}: {}", line["role"].as_str().unwrap(), line["text"].as_str().unwrap().replace('\n', " / "));
    }
    h.desk.go("schedule");
    h.give(vec![]);
    h.picture("schedule-list");
}

#[test]
fn days_are_pressed() {
    until_monday();
    let mut h = Hand::new("schedule-days");
    std::fs::create_dir_all(&h.folder).unwrap();
    std::fs::write(h.folder.join("settings.json"), json!({"on": {"schedule": ""}, "tab": "schedule"}).to_string()).unwrap();
    h.desk = Desk::new(&h.folder, Arc::new(|| ()));
    h.give(vec![]);
    let kept = |h: &Hand| serde_json::from_str::<Value>(&std::fs::read_to_string(h.folder.join("kept/schedule.json")).unwrap_or("{}".into())).unwrap();
    h.click("Remind me to…");
    h.write("water the plants");
    h.click("09:00");
    h.write("08:00");
    h.click("Once");
    h.give(vec![]);
    h.click("Chosen days");
    h.give(vec![]);
    for day in ["Tu", "Fr", "Sa"] {
        h.click(day);
    }
    h.picture("schedule-days");
    h.click("Add");
    assert_eq!(kept(&h)["jobs"][0]["plan"]["days"], "monday, wednesday, thursday, saturday");
    // None chosen is said, and nothing changes.
    h.click("Edit");
    h.give(vec![]);
    for day in ["Mo", "We", "Th", "Sa"] {
        h.click(day);
    }
    h.click("Save");
    assert!(h.sees("Choose at least one day.") && kept(&h)["jobs"][0]["plan"]["days"] == "monday, wednesday, thursday, saturday", "{:?}", h.texts());
    h.click("Su");
    h.click("Save");
    assert_eq!(kept(&h)["jobs"][0]["plan"]["days"], "sunday");
    assert!(kept(&h)["jobs"][0]["plan"]["chose"].is_null());
}
