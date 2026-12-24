//! Another look, chosen in the panel: pictures, a model, one that Claude Code rigged, and colours to go with it.
mod hand;
use egui::{Key, pos2};
use hand::Hand;
use mirror_nikki::panel::desk::Desk;
use mirror_nikki::figure::looks::{Kind, Shown};
use mirror_nikki::figure::motion::Chance;
use std::sync::Arc;

/// A blue figure with yellow in it, on white.
fn picture(w: u32, h: u32) -> image::RgbImage {
    image::RgbImage::from_fn(w, h, |x, y| image::Rgb(match (x * 10 / w, y * 10 / h) {
        (3..=6, 4) => [232, 192, 64],
        (3..=6, 1..) => [74, 168, 216],
        _ => [255, 255, 255],
    }))
}

/// Presses the button in the row of that name.
fn choose(h: &mut Hand, row: &str) {
    for _ in 0..60 {
        if h.seen.iter().any(|s| s.0 == row && s.1.max.y <= 580.0) {
            break;
        }
        let down = egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, -60.0), phase: egui::TouchPhase::Move, modifiers: Default::default() };
        h.give(vec![egui::Event::PointerMoved(pos2(60.0, 300.0)), down]);
    }
    let y = h.place(row).y;
    h.click_at(pos2(360.0, y + 6.0));
}

#[test]
fn pictures_and_colours() {
    let mut h = Hand::new("look");
    let from = h.folder.join("my pictures");
    std::fs::create_dir_all(from.join("inside")).unwrap();
    picture(400, 600).save(from.join("inside/me.png")).unwrap();
    picture(400, 600).save(from.join("inside/talking.jpg")).unwrap();
    picture(600, 400).save(from.join("inside/wide.png")).unwrap();
    std::fs::write(from.join("inside/broken.png"), "no picture").unwrap();
    std::fs::write(from.join("inside/notes.txt"), "").unwrap();

    assert_eq!(h.desk.dress.looks.kind(), Kind::Nikki);
    h.click("Look");
    choose(&mut h, "Speaking");
    assert!(!h.sees("↑ Up"), "nothing but the main picture can be chosen yet");
    choose(&mut h, "Main picture");
    assert!(h.sees("↑ Up"), "{:?}", h.texts());
    let typed = h.seen.iter().find(|s| std::path::Path::new(&s.0).is_absolute()).unwrap().1.center();
    h.click_at(typed);
    h.give(vec![egui::Event::Key { key: Key::A, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::COMMAND }]);
    h.write(from.to_str().unwrap());
    h.key(Key::Enter);
    h.click("inside/");
    h.picture("look-choose");
    assert!(h.sees("me.png") && h.sees("talking.jpg") && !h.sees("notes.txt"), "{:?}", h.texts());
    h.click("broken.png");
    h.wait("That is not a picture that can be read. PNG, JPEG and WebP work.");
    choose(&mut h, "Main picture");
    h.click("me.png"); // it opens where the last one was
    h.until("kept", |h| h.desk.dress.looks.kind() == Kind::Pictures);
    let shown = h.desk.dress.looks.read(400.0, Chance(1)).unwrap();
    assert!(matches!(shown, Shown::Pictures(_)) && (shown.aspect() - 0.5).abs() < 0.03, "the white is gone: {}", shown.aspect());

    choose(&mut h, "Speaking");
    h.click("wide.png");
    h.wait("This picture has another shape than the main one.");
    choose(&mut h, "Speaking");
    h.click("talking.jpg");
    h.until("kept", |h| h.desk.dress.looks.has("talk"));
    for _ in 0..20 {
        h.desk.work();
        std::thread::sleep(std::time::Duration::from_millis(10));
        h.give(vec![]);
    }
    h.picture("look-pictures");

    h.click("Colours");
    h.click("Dark");
    let look = h.desk.look();
    assert!(look.dark && look.panel[2] > look.panel[0] && look.accent[0] > look.accent[2], "blue behind, yellow in front: {look:?}");
    h.picture("look-colours");
    let swatch = h.place("Background") - egui::vec2(70.0, 0.0);
    h.click_at(swatch);
    h.picture("look-picker");
    let before = h.desk.look().panel;
    h.click_at(swatch - egui::vec2(-60.0, 90.0));
    assert_ne!(h.desk.look().panel, before, "a colour picked by hand");
    h.key(Key::Escape);
    h.click("Dark");
    let again = Desk::new(&h.folder, Arc::new(|| ()));
    assert_eq!((again.look().panel, again.dress.looks.kind()), (look.panel, Kind::Pictures));

    // One that breaks later: said, and the panel still works.
    std::fs::write(h.folder.join("look/idle.png"), "gone bad").unwrap();
    assert!(again.dress.looks.read(400.0, Chance(1)).is_err());
    h.click("Back to Nikki");
    h.click("Go back");
    assert_eq!(h.desk.dress.looks.kind(), Kind::Nikki);
    assert!(from.join("inside/me.png").exists());
}

#[cfg(unix)]
const CLAUDE: &str = r#"#!/usr/bin/env python3
import json, os, sys, time
here = os.path.dirname(os.path.abspath(__file__)); say = lambda **e: print(json.dumps(e), flush=True)
json.dump({"args": sys.argv[1:], "input": sys.stdin.read(), "files": sorted(os.path.join(d, f) for d, _, fs in os.walk(".") for f in fs)}, open(here + "/log", "w"))
say(type="assistant", message={"content": [{"type": "tool_use", "id": "1", "name": "mcp__iki__cut_layers_from_illustration", "input": {}}]})
while not os.path.exists(here + "/go"): time.sleep(.02)
if os.path.exists(here + "/model.iki"): os.link(here + "/model.iki", "iki-char/character.iki")
say(type="result", result="The eyes blink.")
"#;

#[cfg(unix)] // its stand-ins are scripts
#[test]
fn rigging() {
    use std::os::unix::fs::PermissionsExt;
    let mut h = Hand::new("rig");
    let bin = h.folder.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let npm = "#!/bin/sh\necho \"$@\" >> \"$(dirname \"$0\")/npm.log\"\nmkdir -p node_modules/@ikijs/mcp/dist && echo > node_modules/@ikijs/mcp/dist/cli.js\n";
    for (name, text) in [("claude", CLAUDE), ("npm", npm), ("node", "#!/bin/sh\n"), ("chromium", "#!/bin/sh\n")] {
        std::fs::write(bin.join(name), text).unwrap();
        std::fs::set_permissions(bin.join(name), std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    h.desk.dress.path = Some(format!("{}:/usr/bin:/bin", bin.display()));
    let (png, _) = mirror_nikki::figure::pictures::take_in(&{ let mut b = Vec::new(); picture(400, 600).write_to(&mut std::io::Cursor::new(&mut b), image::ImageFormat::Png).unwrap(); b }, true).unwrap();
    h.desk.dress.looks.save_picture("idle", &png).unwrap();
    h.desk.dress.looks.cut(0.1).unwrap();

    // Stopped half way: nothing has changed.
    h.click("Look");
    h.click("Rig this picture");
    assert!(h.sees("uses your Claude plan") && !bin.join("log").exists());
    h.picture("look-rig");
    h.click("Start");
    h.wait("Rigging: Cutting it into layers…");
    h.click("Stop");
    h.wait("Stopped. Nothing was changed.");
    assert_eq!(h.desk.dress.looks.kind(), Kind::Pictures);
    let log: serde_json::Value = serde_json::from_slice(&std::fs::read(bin.join("log")).unwrap()).unwrap();
    let args: Vec<&str> = log["args"].as_array().unwrap().iter().map(|a| a.as_str().unwrap()).collect();
    let after = |flag: &str| args[args.iter().position(|a| *a == flag).unwrap() + 1];
    assert_eq!((after("--tools"), after("--allowedTools"), args.contains(&"--restricted")), ("Read,Write,Edit,Glob,Grep", "mcp__iki", true));
    let files = log["files"].to_string();
    assert!(["./iki-char/picture.png", "./skill/SKILL.md", "./skill/assets/mouth_keyed.png"].iter().all(|f| files.contains(f)), "{files}");

    // A picture it finds unfit, then one that works. The tools are fetched once.
    std::fs::write(bin.join("go"), "").unwrap();
    h.click("Rig this picture");
    h.click("Start");
    h.wait("No model was made. The eyes blink.");
    std::fs::copy("assets/nikki.iki", bin.join("model.iki")).unwrap();
    h.click("Rig this picture");
    h.click("Start");
    h.wait("This is the moving one.");
    assert_eq!((h.desk.dress.looks.kind(), h.desk.dress.looks.hidden()), (Kind::Model, 0.1));
    assert!(matches!(h.desk.dress.looks.read(400.0, Chance(1)), Ok(Shown::Rig(_))));
    assert_eq!(std::fs::read_to_string(bin.join("npm.log")).unwrap().lines().count(), 1);
    h.click("Back to the pictures");
    assert_eq!(h.desk.dress.looks.kind(), Kind::Pictures);
}

/// What the rigging tools really wrote for a picture, where RIGGED names it.
#[test]
fn rigged_for_real() {
    let Ok(file) = std::env::var("RIGGED") else { return };
    let mut h = Hand::new("rigged");
    h.desk.dress.looks.save_model(&std::fs::read_to_string(file).unwrap(), false).unwrap();
    let mut shown = h.desk.dress.looks.read(640.0, Chance(3)).unwrap();
    let (w, t) = (420, 640);
    h.pixels = vec![0; w * t];
    for i in 0..60 {
        shown.set(mirror_nikki::figure::pictures::Doing { mouth: 0.8, ..Default::default() });
        shown.moved(i as f64 * 33.0, (w, t), 0.02);
    }
    shown.show(w, t, &mut h.pixels);
    h.picture("rigged");
}

/// The real tools and the real Claude Code, up to the first look at the picture, where LIVE_RIG names a model.
#[test]
fn rigging_begins() {
    let Ok(model) = std::env::var("LIVE_RIG") else { return };
    let dir = std::env::temp_dir().join(format!("mirror-nikki-live-rig-{}", std::process::id()));
    let rigging = mirror_nikki::figure::rig::Rigging { folder: dir.clone(), picture: std::env::var("PICTURE").unwrap().into(), model, path: None };
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let begun = std::time::Instant::now();
    let done = rigging.run(&stop, &|step| {
        println!("{:.0} s: {step}", begun.elapsed().as_secs_f32());
        if step.starts_with("Cutting") || step.starts_with("Noting") || begun.elapsed().as_secs() > 75 {
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    });
    println!("{:?}", done.map_err(|e| e.to_string()));
    let _ = std::fs::remove_dir_all(dir);
}
