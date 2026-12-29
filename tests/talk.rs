//! LLM, Chat and Chat history against a pretend service that says what it is told to and writes down what it was asked.
mod hand;
mod service;
use egui::Key;
use hand::Hand;
use mirror_nikki::panel::desk::Desk;
use serde_json::{Value, json};
use service::{call, pretend, say, event, Pretend};
use std::sync::Arc;

#[test]
fn her_voice_and_ears_are_set_up_apart() {
    let mut h = Hand::new("parts");
    let llm = pretend(vec![call("ready", json!({"word": "yes"})), (200, json!({"text": ""}).to_string())]);
    let voice = pretend(vec![(200, "no sound at all".into())]);
    set(&mut h, &llm.url, &["llm", "chat", "voice", "listening"]);
    std::fs::write(h.folder.join("llm.key"), "sk-first").unwrap();
    h.desk = Desk::new(&h.folder, Arc::new(|| ()));
    h.give(vec![]);
    assert!(h.desk.has_ears() && h.desk.has_voice() && h.desk.tabs().count() == 2, "they are buttons, not tabs");
    h.click("LLM");
    h.click("Save and test");
    assert!(h.sees("Voice: write the model's name."), "{:?}", h.texts());
    h.click("the same as above"); // the voice's
    h.write(&voice.url);
    for (field, text) in [("such as tts-1", "loud"), ("such as alloy", "vera"), ("such as whisper-1", "keen")] {
        h.click(field);
        h.write(text);
    }
    h.click("none for a service on this computer");
    h.write("sk-second");
    h.picture("llm-parts");
    h.click("Save and test");
    h.wait("Voice: that is no wav this app can play");
    assert!(h.sees("LLM: It answers and can use tools.") && h.sees("Listening: It accepts recordings."), "{:?}", h.texts());
    h.picture("llm-parts-done");
    let keys = |p: &Pretend| p.heard.lock().unwrap().iter().map(|a| format!("{} {}", a.path, a.key)).collect::<Vec<_>>();
    assert_eq!(keys(&llm), ["/v1/chat/completions Bearer sk-first", "/v1/audio/transcriptions Bearer sk-first"]);
    assert_eq!(keys(&voice), ["/v1/audio/speech Bearer sk-second"]);
    assert_eq!(voice.heard.lock().unwrap()[0].body, json!({"model": "loud", "voice": "vera", "input": "Hello.", "response_format": "wav"}));
    h.click("More");
    let tick = h.seen.iter().rfind(|s| s.0 == "Chat").unwrap().1.center();
    h.click_at(tick);
    assert!(!h.desk.has_ears() && !h.desk.has_voice());
}

/// Set up as if it had been done in the tab.
fn set(h: &mut Hand, url: &str, on: &[&str]) {
    std::fs::create_dir_all(&h.folder).unwrap();
    std::fs::write(h.folder.join("llm.json"), json!({"url": url, "model": "pretend"}).to_string()).unwrap();
    let on: serde_json::Map<_, _> = on.iter().map(|o| (o.to_string(), "".into())).collect();
    std::fs::write(h.folder.join("settings.json"), json!({"on": on, "tab": "chat"}).to_string()).unwrap();
    h.desk = Desk::new(&h.folder, Arc::new(|| ()));
    h.give(vec![]);
}

fn send(h: &mut Hand, text: &str) {
    h.click("Write to Nikki…");
    h.write(text);
    h.key(Key::Enter);
}

#[test]
fn setting_up_and_the_key() {
    let mut h = Hand::new("setup");
    let list = json!({"data": [{"id": "small"}, {"id": "large"}]}).to_string();
    let here = pretend(vec![(200, list), call("ready", json!({"word": "yes"}))]);
    h.click("Chat"); // needs LLM first
    assert_eq!(h.desk.tabs().count(), 0);
    h.click("LLM");
    assert!(h.sees("With every message, this service gets the chat"), "it goes to its tab: {:?}", h.texts());
    h.picture("llm-empty");
    h.click("https://…/v1");
    h.write("http://example.com/v1");
    h.click("Find models");
    assert!(h.sees("must start with https"), "{:?}", h.texts());
    h.click("http://example.com/v1");
    h.key(Key::End);
    for _ in 0..40 {
        h.key(Key::Backspace);
    }
    h.write(&here.url);
    h.click("none for a service on this computer");
    h.write("sk-pretend");
    h.click("Find models");
    h.wait("Found 2.");
    h.picture("llm-models");
    h.click("small");
    h.click("Save and test");
    h.wait("It answers and can use tools.");
    h.picture("llm-done");
    {
        let heard = here.heard.lock().unwrap();
        assert_eq!((heard[0].path.as_str(), heard[1].path.as_str()), ("/v1/models", "/v1/chat/completions"));
        assert!(heard.iter().all(|a| a.key == "Bearer sk-pretend") && heard[1].body["model"] == "small");
    }
    let file = h.folder.join("llm.key");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "sk-pretend");
    #[cfg(unix)]
    assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&file).unwrap().permissions()) & 0o777, 0o600);
    assert!(!std::fs::read_to_string(h.folder.join("llm.json")).unwrap().contains("sk-pretend") && !h.sees("sk-pretend"));

    // Another service never gets the key of the first.
    let other = pretend(vec![(200, "{\"data\": []}".into())]);
    h.click(&here.url);
    h.key(Key::End);
    for _ in 0..60 {
        h.key(Key::Backspace);
    }
    h.write(&other.url);
    h.click("Find models");
    h.wait("The service names no models.");
    assert_eq!(other.heard.lock().unwrap()[0].key, "");

    h.click("More");
    h.click("Chat");
    h.click("History");
    assert_eq!(h.desk.tabs().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["chat", "history", "llm"]);
    let tick = h.seen.iter().rfind(|s| s.0 == "LLM").unwrap().1.center();
    h.click_at(tick); // and with it goes what needs it
    assert_eq!(h.desk.tabs().count(), 0);
}

#[test]
fn a_promise_that_is_not_kept() {
    let mut h = Hand::new("talk-promise");
    let it = pretend(vec![say("I will remind you at five."), say("OK"), say("Hello.")]);
    set(&mut h, &it.url, &["tasks", "llm", "chat"]);
    send(&mut h, "Remind me at five");
    h.wait("Nothing was changed or scheduled, whatever the reply says. Ask again if it should be.");
    assert!(h.sees("I will remind you at five.") && !h.sees("OK"), "{:?}", h.texts());
    send(&mut h, "Hi");
    h.wait("Hello.");
    assert_eq!(h.texts().iter().filter(|t| t.contains("Nothing was changed")).count(), 1);
}

#[test]
fn a_talk_that_changes_the_tasks() {
    let mut h = Hand::new("talk");
    let it = pretend(vec![
        call("task_add", json!({"title": "Buy lamp oil", "due": ""})), say("It is on the list."),
        say("I have marked it as done."), call("task_update", json!({"id": 1, "current_title": "Buy milk", "status": "done"})),
        call("task_update", json!({"id": 1, "current_title": "buy lamp  oil", "status": "done"})), say("OK"),
        (401, json!({"error": {"message": "bad key"}}).to_string()), (302, String::new()), (200, event(json!({"content": "Half a"}), None)),
        (200, event(json!({"content": "la "}), None) + "…"), say("Fresh."),
    ]);
    set(&mut h, &it.url, &["tasks", "llm", "chat", "history"]);
    assert!(h.sees("Nikki is listening."), "{:?}", h.texts());
    send(&mut h, "Put lamp oil on my list");
    h.wait("It is on the list.");
    assert!(h.sees("✓ Added: Buy lamp oil"), "{:?}", h.texts());
    // A claim without a tool is questioned in silence, and the wrong name changes nothing.
    send(&mut h, "I bought it");
    h.wait("✓ Finished: Buy lamp oil");
    h.wait("Send");
    assert!(!h.sees("OK") && !h.sees("Automatic check"), "{:?}", h.texts());
    h.picture("chat");
    {
        let heard = it.heard.lock().unwrap();
        let first = heard[0].body["messages"][0]["content"].as_str().unwrap();
        assert!(first.contains("You are Nikki") && first.contains("Tasks:\n(none)") && first.contains("(today)"), "{first}");
        let names: Vec<_> = heard[0].body["tools"].as_array().unwrap().iter().map(|t| t["function"]["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["task_add", "task_update"]);
        let back = heard[1].body["messages"].as_array().unwrap();
        assert!(back[0]["content"].as_str().unwrap().contains("[1] open: Buy lamp oil"));
        assert_eq!((&back[2]["tool_calls"][0]["id"], &back[3]["tool_call_id"]), (&json!("c1"), &json!("c1")));
        assert!(back[3]["content"].as_str().unwrap().starts_with("ok, task 1 added"));
        let wrong = heard[4].body["messages"].as_array().unwrap().last().unwrap()["content"].as_str().unwrap();
        assert!(wrong.contains("nothing changed: id 1 is \"Buy lamp oil\""), "{wrong}");
    }
    for (words, seen) in [("one", "it refused the key (bad key)"), ("two", "it sends to another address"), ("three", "dropped mid-reply")] {
        send(&mut h, words);
        h.wait(seen);
        h.wait("Send");
    }
    assert!(h.sees("Half a"));
    send(&mut h, "Sing");
    h.wait("la la");
    h.click("Stop");
    assert!(h.sees("Stopped.") && h.sees("la la") && h.sees("Send"));

    h.click("New chat");
    send(&mut h, "Hello again");
    h.wait("Fresh.");
    assert_eq!(it.heard.lock().unwrap().last().unwrap().body["messages"].as_array().unwrap().len(), 2, "nothing of the old chat");
    h.click("History");
    h.picture("history");
    h.click("Put lamp oil on my list");
    assert!(h.sees("Stopped.") && !h.sees("Fresh."), "{:?}", h.texts());
    h.desk = Desk::new(&h.folder, Arc::new(|| ()));
    h.give(vec![]);
    assert!(h.sees("Stopped."), "kept for another start");
    h.click("History");
    let cross = h.seen.iter().filter(|s| s.0 == "×").nth(1).unwrap().1.center();
    h.click_at(cross);
    assert!(h.sees("Delete?") && h.sees("Hello again"));
    h.click("Delete?");
    assert!(!h.sees("Hello again") && h.sees("Put lamp oil on my list"), "{:?}", h.texts());
}

#[test]
fn asking_in_the_tasks() {
    let mut h = Hand::new("ask");
    let it = pretend(vec![call("task_add", json!({"title": "Call the piano tuner", "due": "2030-01-04"})), say("Done, and I also fed the cat."), say("All sorted!")]);
    set(&mut h, &it.url, &["tasks", "llm"]);
    h.click("Tasks");
    let ask = |h: &mut Hand, words: &str| {
        h.click("Or tell Nikki what to change…");
        h.write(words);
        h.key(Key::Enter);
    };
    ask(&mut h, "the piano tuner, 4 January 2030");
    h.wait("Added: Call the piano tuner");
    h.wait("Or tell Nikki what to change…");
    assert!(!h.sees("fed the cat"), "what she did, not what she says: {:?}", h.texts());
    h.picture("ask");
    ask(&mut h, "tidy up");
    h.wait("Nothing was changed.");
    assert!(h.sees("All sorted!"));
}

/// With a real model, where LIVE names one of an Ollama on this computer; and a real service over https, without a key.
#[test]
fn live() {
    let Ok(model) = std::env::var("LIVE") else { return };
    mirror_nikki::chat::service::plain_lookups();
    let far = mirror_nikki::chat::service::Service { url: "https://openrouter.ai/api/v1".into(), ..Default::default() };
    println!("over https: {} models", far.models().unwrap().len());
    let mut h = Hand::new("live");
    set(&mut h, "http://localhost:11434/v1", &["tasks", "llm", "chat"]);
    let file = h.folder.join("llm.json");
    std::fs::write(&file, json!({"url": "http://localhost:11434/v1", "model": model}).to_string()).unwrap();
    h.desk = Desk::new(&h.folder, Arc::new(|| ()));
    h.give(vec![]);
    for words in ["Hi! Who are you?", "I have to return the library books on Monday, and buy lamp oil.", "I bought the oil. Remind me about the books on Monday at nine, please."] {
        send(&mut h, words);
        let begun = std::time::Instant::now();
        while !h.sees("Send") && begun.elapsed().as_secs() < 80 {
            h.desk.work();
            h.give(vec![]);
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        println!("--- {:.1} s", begun.elapsed().as_secs_f64());
    }
    let chats: Value = serde_json::from_str(&std::fs::read_to_string(h.folder.join("chats.json")).unwrap()).unwrap();
    for l in chats["chats"][0]["lines"].as_array().unwrap() {
        println!("{}: {}", l["role"].as_str().unwrap(), l["text"].as_str().unwrap());
    }
    println!("{}", std::fs::read_to_string(h.folder.join("kept/tasks.json")).unwrap_or_default());
    h.picture("live");
}

/// What was to be said, as the voice heard it.
fn aloud(h: &mut Hand, voice: &Pretend, many: usize) -> Vec<String> {
    for _ in 0..200 {
        h.desk.work();
        if voice.heard.lock().unwrap().len() >= many {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    voice.heard.lock().unwrap().iter().map(|a| a.body["input"].as_str().unwrap().to_string()).collect()
}

fn with_a_voice(name: &str, llm: &Pretend, small: &str) -> (Hand, Pretend) {
    let mut h = Hand::new(name);
    let voice = pretend((0..9).map(|_| (200, "no sound".into())).collect());
    set(&mut h, &llm.url, &["llm", "chat", "voice", "tasks"]);
    std::fs::write(h.folder.join("llm.json"), json!({"url": llm.url, "model": "large", "small": small, "voice": {"url": voice.url, "model": "v", "voice": "vera"}}).to_string()).unwrap();
    h.desk = Desk::new(&h.folder, Arc::new(|| ()));
    h.give(vec![]);
    (h, voice)
}

#[test]
fn a_small_model_leads_up_to_a_reminder() {
    let llm = pretend(vec![say("\"The fern has been very patient\""), say("It is 17:00: water it!"), (503, "{}".into())]);
    let (mut h, voice) = with_a_voice("lead", &llm, "small");
    h.desk.talk.remind("tasks", "Fern", "Water the fern");
    assert!(h.desk.talk.unheard.is_some(), "seen at once");
    assert_eq!(aloud(&mut h, &voice, 2).join(" "), "The fern has been very patient. Water the fern");
    assert_eq!(llm.heard.lock().unwrap()[0].body["model"], "small");
    for n in [3, 4] { // words that do not fit, and none at all
        h.desk.talk.remind("tasks", "Fern", "Water the fern");
        assert!(aloud(&mut h, &voice, n).last().unwrap().ends_with(": Water the fern"));
    }
    let llm = pretend(vec![]);
    let (mut h, voice) = with_a_voice("lead-none", &llm, "");
    h.desk.talk.remind("tasks", "Fern", "Water the fern");
    assert!(aloud(&mut h, &voice, 1)[0].ends_with(": Water the fern"));
}

#[test]
fn the_two_models_never_work_at_once() {
    // While the large one thinks, the small one is not asked.
    let slow = || (200, event(json!({"content": "Well"}), None) + "…");
    let llm = pretend(vec![slow()]);
    let (mut h, voice) = with_a_voice("lead-busy", &llm, "small");
    send(&mut h, "think hard");
    h.desk.talk.remind("tasks", "Fern", "Water the fern");
    assert!(aloud(&mut h, &voice, 1)[0].ends_with(": Water the fern"));
    assert!(llm.heard.lock().unwrap().iter().all(|a| a.body["model"] == "large"));
    // While the small one looks for words, they begin to talk: it is let go, and the reminder said without it.
    let llm = pretend(vec![slow(), say("Hello.")]);
    let (mut h, voice) = with_a_voice("lead-cut", &llm, "small");
    h.desk.talk.remind("tasks", "Fern", "Water the fern");
    for _ in 0..100 {
        if !llm.heard.lock().unwrap().is_empty() { break }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    send(&mut h, "hello");
    assert!(aloud(&mut h, &voice, 1)[0].ends_with(": Water the fern"));
    h.wait("Hello.");
    let models: Vec<_> = llm.heard.lock().unwrap().iter().map(|a| a.body["model"].as_str().unwrap().to_string()).collect();
    assert_eq!(models, ["small", "large"], "the pretend service takes the second only once the first was let go");
}

#[test]
fn a_shortcut_for_the_microphone() {
    let mut h = Hand::new("shortcut");
    set(&mut h, "http://localhost:9/v1", &["llm", "chat", "listening"]);
    h.click("LLM");
    h.reach("such as whisper-1");
    if cfg!(target_os = "linux") { // the desktop has it there
        h.reach("Copy");
        assert!(h.sees("--talk") && h.sees("such as Ctrl+Alt+M"), "{:?}", h.texts());
        h.picture("shortcut");
        return;
    }
    assert_eq!(h.desk.talk.shortcut().unwrap().kept(), "Ctrl+Alt+M"); // without choosing any
    h.click("Ctrl+Alt+M");
    let press = |h: &mut Hand, key, modifiers| h.give(vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }]);
    press(&mut h, Key::K, egui::Modifiers::CTRL);
    (0..10).for_each(|_| h.give(vec![])); // it scrolls there
    assert!(h.sees("together with a letter") && h.desk.talk.shortcut().is_none(), "{:?}", h.texts());
    press(&mut h, Key::Space, egui::Modifiers { ctrl: true, alt: true, ..Default::default() });
    assert_eq!(h.desk.talk.shortcut().unwrap().kept(), "Ctrl+Alt+Space");
    h.picture("shortcut");
    let kept = |h: &Hand| serde_json::from_slice::<Value>(&std::fs::read(h.folder.join("llm.json")).unwrap()).unwrap()["shortcut"].clone();
    assert_eq!(kept(&h), "Ctrl+Alt+Space");
    h.desk = Desk::new(&h.folder, Arc::new(|| ()));
    h.give(vec![]);
    assert!(h.desk.talk.shortcut().is_some());
    h.reach("Remove");
    h.click("Remove");
    assert!(h.desk.talk.shortcut().is_none() && kept(&h) == "");
    h.desk = Desk::new(&h.folder, Arc::new(|| ()));
    h.give(vec![]);
    assert!(h.desk.talk.shortcut().is_none(), "removed is removed");
}
