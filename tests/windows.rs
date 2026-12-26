//! What is different on Windows, with tests/tools/stand_in.rs for the programs. APP must name the app, which stands between: see bound.rs.
#![cfg(windows)]
mod hand;
mod service;
use egui::Key;
use hand::Hand;
use mirror_nikki::panel::desk::Desk;
use mirror_nikki::system::{self, Group};
use mirror_nikki::{system::bound, chat::mind};
use serde_json::{Value, json};
use service::{call, pretend, say};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

fn stand_in(dir: &Path, name: &str) -> PathBuf {
    let from = std::env::current_exe().unwrap().ancestors().nth(2).unwrap().join("examples/stand_in.exe");
    std::fs::create_dir_all(dir).unwrap();
    std::fs::copy(from, dir.join(name)).unwrap();
    dir.join(name)
}

fn scratch(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("mirror nikki ü {name}-{}", std::process::id()))
}

fn long(file: &Path) -> u64 {
    file.metadata().map_or(0, |m| m.len())
}

fn until(what: impl Fn() -> bool) -> bool {
    (0..200).any(|_| what() || { std::thread::sleep(Duration::from_millis(50)); false })
}

/// Whether nothing beats there any more.
fn still(file: &Path) -> bool {
    until(|| { let before = long(file); std::thread::sleep(Duration::from_millis(300)); before == long(file) })
}

#[test]
fn nothing_is_left_behind() {
    let dir = scratch("bound");
    let exe = stand_in(&dir, "some.exe");
    let beat = dir.join("one");
    let mut child = bound::command(&exe).arg("parent").arg(&beat).spawn().unwrap();
    assert!(until(|| long(&beat) > 3), "it does not run");
    Group::of(&child).kill();
    child.wait().unwrap();
    assert!(still(&beat), "what it started lives on");

    let beat = dir.join("two"); // the one that asked is killed
    let mut child = std::process::Command::new(&exe).arg("starter").arg(&beat).spawn().unwrap();
    assert!(until(|| long(&beat) > 3), "it does not run");
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(still(&beat), "it outlives the app");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn claude_code_gets_its_words_whole() {
    let dir = scratch("claude");
    let exe = stand_in(&dir, "claude.exe");
    let path = std::env::join_paths([dir.clone()]).unwrap().into_string().unwrap();
    std::fs::write(dir.join("other.cmd"), "").unwrap();
    assert_eq!((system::program(&path, "claude"), system::program(&path, "other"), system::program(&path, "nothing")), (Some(exe.clone()), Some(dir.join("other.cmd")), None));
    let args = ["-p", "two\nlines and \"quotes\" \\", "", "Read(**/.env*)", "ü %PATH% ^ & |"].map(String::from);
    let start = |program: &Path| mind::Start { program, args: args.clone().into(), input: "hello", folder: &dir, alone: true, most: Duration::from_secs(30) }.run(&Arc::default(), &mut |_| ());
    let end = start(&exe).unwrap();
    let got: Value = serde_json::from_str(end["result"].as_str().unwrap()).unwrap();
    assert_eq!(got, json!({"args": args, "input": "hello"}));
    assert!(start(&dir.join("other.cmd")).unwrap_err().to_string().contains("installed with npm"));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_program_as_a_module() {
    let mut h = Hand::new("program");
    let dir = h.folder.join("modules").join("water");
    stand_in(&dir, "water.exe");
    std::fs::write(dir.join("extra.json"), json!({"title": "Water glasses", "about": "Counts them.", "command": ["./water"]}).to_string()).unwrap(); // as on other systems, without .exe
    let llm = pretend(vec![call("water_add", json!({"glasses": 2})), say("Two more.")]);
    std::fs::write(h.folder.join("llm.json"), json!({"url": llm.url, "model": "m"}).to_string()).unwrap();
    std::fs::write(h.folder.join("settings.json"), json!({"on": {"llm": "", "chat": ""}, "tab": "more"}).to_string()).unwrap();
    h.desk = Desk::new(&h.folder, Arc::new(|| ()));
    h.give(vec![]);
    h.click("Water glasses");
    h.wait_below("It can: add.");
    h.reach("Modules");
    h.click("Chat");
    h.click("Write to Nikki…");
    h.write("two glasses");
    h.key(Key::Enter);
    h.wait("Water glasses: add");
    h.click("Allow");
    h.wait("Two more.");
    assert_eq!(std::fs::read_to_string(dir.join("data/count")).unwrap(), "2");
}

/// Wine has no players to show, and says so; Windows without one gives an empty list. Either comes soon and harms nothing.
#[test]
fn players() {
    let music = mirror_nikki::music::Music::new();
    let begun = std::time::Instant::now();
    let given = music.players(std::time::Duration::from_secs(10));
    println!("{given:?} after {:?}", begun.elapsed());
    assert!(begun.elapsed().as_secs() < 9);
    assert!(music.act("Nobody.exe", mirror_nikki::music::Do::Pause, std::time::Duration::from_secs(9)).is_err());
}
