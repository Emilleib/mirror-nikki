//! Expressions: its page, and the marks in a reply.
mod hand;
mod service;
use hand::Hand;
use mirror_nikki::figure::{looks::nikki, motion::Chance};
use mirror_nikki::modules::faces;
use mirror_nikki::panel::desk::Desk;
use serde_json::{Value, json};
use service::{event, pretend};
use std::sync::Arc;
use std::time::Instant;

fn desk(name: &str, url: &str, model: &str, on: Value, character: Option<&str>) -> Hand {
    let mut h = Hand::new(name);
    let mut llm = json!({"url": url, "model": model});
    if let Some(c) = character {
        llm["character"] = c.into();
    }
    std::fs::create_dir_all(&h.folder).unwrap();
    std::fs::write(h.folder.join("llm.json"), llm.to_string()).unwrap();
    std::fs::write(h.folder.join("settings.json"), json!({"on": on, "tab": "expressions"}).to_string()).unwrap();
    h.desk = Desk::new(&h.folder, Arc::new(|| ()));
    h.give(vec![]);
    h
}

fn on_show() {
    faces::can(nikki(100.0, 0.0, Chance(1)).unwrap().faces());
}

#[test]
fn the_page() {
    faces::can(Default::default());
    let mut h = desk("faces", "", "", json!({"expressions": "", "tasks": ""}), None);
    assert!(h.sees("This look has no faces to make."), "{:?}", h.texts());
    on_show();
    h.give(vec![]);
    h.picture("faces-page");
    assert_eq!(h.desk.face(), (None, 2.0, vec![]));
    h.click("Smile");
    assert_eq!(h.desk.face(), (Some("smile"), 2.0, vec![]));
    h.click("Smile");
    assert_eq!(h.desk.face(), (Some("smile"), 2.0, vec!["smile".into()]), "anew");
    h.click("Nod");
    assert_eq!(h.desk.face(), (Some("smile"), 2.0, vec!["nod".into()]));
    h.click("Normal");
    h.click("Strong");
    assert_eq!(h.desk.face().1, 3.0);
    assert!(std::fs::read_to_string(h.folder.join("kept/expressions.json")).unwrap().contains('3'));
    h.click("More"); // and off
    h.open("Expressions");
    let tick = h.seen.iter().rfind(|s| s.0 == "Expressions").unwrap().1.center();
    h.click_at(tick);
    faces::ask("smile");
    assert_eq!(h.desk.face().0, None);
}

#[test]
fn marks_in_a_reply() {
    on_show();
    let reply = |text: &str| (200, text.chars().collect::<Vec<_>>().chunks(4).map(|c| event(json!({"content": c.iter().collect::<String>()}), None)).collect::<String>() + &event(json!({}), Some("stop")) + "data: [DONE]\n\n");
    let it = pretend(vec![reply("[smile] Good morning to you. [nod] Tea is ready."), reply("[relieved] Fine.")]);
    let mut h = desk("marks", &it.url, "small", json!({"expressions": "", "llm": "", "chat": ""}), None);
    h.desk.go("chat");
    h.give(vec![]);
    h.click("Write to Nikki…");
    h.write("hello");
    h.key(egui::Key::Enter);
    h.wait("Good morning to you. Tea is ready.");
    h.until("over", |h| h.sees("Send"));
    assert_eq!(h.desk.face(), (Some("smile"), 2.0, vec!["nod".into()]));
    let kept = std::fs::read_to_string(h.folder.join("chats.json")).unwrap();
    assert!(!kept.contains("[smile]") && !h.texts().iter().any(|t| t.contains('[')));
    let system = it.heard.lock().unwrap()[0].body["messages"][0]["content"].as_str().unwrap().to_string();
    assert!(system.contains("[smile] Smiling and pleased") && !system.contains("[angry]"), "only what the figure has");

    // Pictures have no faces: nothing is said of them, and nothing is taken out.
    faces::can(Default::default());
    h.click("Write to Nikki…");
    h.write("and now?");
    h.key(egui::Key::Enter);
    h.wait("[relieved] Fine.");
    assert!(!it.heard.lock().unwrap()[1].body["messages"][0]["content"].as_str().unwrap().contains("square brackets"));
}

/// With a real model, where LIVE names one of an Ollama on this computer: what two characters make of the same words.
#[test]
#[ignore]
fn live() {
    let model = std::env::var("LIVE").unwrap();
    faces::can([["smile", "laugh", "angry", "sad", "surprised", "nervous", "relieved"].map(|n| (n.into(), {
        let known = faces_of_nikki().into_iter().find(|f| f.0 == n).map(|f| f.1);
        known.unwrap_or(if n == "sad" { "Sad or disappointed, downcast. For sorrow, regret, apology or sympathy.".into() } else { "Angry or annoyed, frowning. For irritation, frustration, indignation or scolding.".into() })
    })).into(), nikki(100.0, 0.0, Chance(1)).unwrap().faces()[1].clone()]);
    let who = std::env::var("WHO").unwrap();
    let mut h = desk(&format!("faces-live-{}", who.len()), "http://localhost:11434/v1", &model, json!({"expressions": "", "tasks": "", "llm": "", "chat": ""}), Some(&who));
    h.desk.go("chat");
    h.give(vec![]);
    let mut count = 0;
    for words in ["good morning", "what is 17 times 6?", "I got the job!!", "add buy milk to my tasks", "my cat died yesterday", "what does a capacitor do?", "I just deleted the whole production database", "it is fine, there was a backup", "you are useless", "do you like tea?"] {
        h.click("Write to Nikki…");
        h.write(words);
        h.key(egui::Key::Enter);
        let (begun, mut made) = (Instant::now(), Vec::new());
        while !h.sees("Send") && begun.elapsed().as_secs() < 60 {
            h.desk.work();
            h.give(vec![]);
            let (face, _, gestures) = h.desk.face();
            made.extend(face.map(String::from).into_iter().chain(gestures).filter(|f| !made.contains(f)).collect::<Vec<_>>());
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        let chats: Value = serde_json::from_str(&std::fs::read_to_string(h.folder.join("chats.json")).unwrap()).unwrap();
        let lines = chats["chats"][0]["lines"].as_array().unwrap();
        println!("{words}\n   {made:?}");
        for l in &lines[count..] { if l["role"] != "user" { println!("   {}: {}", l["role"].as_str().unwrap(), l["text"].as_str().unwrap()); } }
        count = lines.len();
    }
}

fn faces_of_nikki() -> Vec<(String, String)> {
    nikki(100.0, 0.0, Chance(1)).unwrap().faces()[0].clone()
}
