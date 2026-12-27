//! The wardrobe: looks are kept, put on by a click, by the assistant and by Schedule, and none is ever lost.
mod hand;
use hand::Hand;
use mirror_nikki::figure::looks::Kind;
use mirror_nikki::figure::pictures::take_in;
use mirror_nikki::modules::{Module, Store, find, pass};
use mirror_nikki::panel::desk::Desk;
use mirror_nikki::panel::theme::look;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;

fn picture(color: [u8; 3]) -> Vec<u8> {
    let p = image::RgbImage::from_fn(300, 500, |x, y| image::Rgb(if (90..210).contains(&x) && y > 60 { color } else { [255; 3] }));
    let mut png = Vec::new();
    p.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
    take_in(&png, true).unwrap().0
}

fn begin(name: &str, on: Value) -> Hand {
    let mut h = Hand::new(name);
    std::fs::create_dir_all(&h.folder).unwrap();
    std::fs::write(h.folder.join("settings.json"), json!({"on": on, "tab": "wardrobe", "theme": "sky"}).to_string()).unwrap();
    again(&mut h);
    h
}

fn again(h: &mut Hand) {
    h.desk = Desk::new(&h.folder, Arc::new(|| ()));
    h.give(vec![]);
}

fn work(h: &mut Hand) {
    h.desk.work();
    h.give(vec![]);
}

fn theme(h: &Hand) -> String {
    let settings: Value = serde_json::from_slice(&std::fs::read(h.folder.join("settings.json")).unwrap()).unwrap();
    settings["theme"].as_str().unwrap().into()
}

fn write(h: &mut Hand, field: &str, text: &str) {
    h.click(field);
    h.write(text);
}

/// Removes the one in that row, counted from 0.
fn remove(h: &mut Hand, row: usize) {
    h.reach("Remove");
    let at = h.seen.iter().filter(|s| s.0 == "Remove").nth(row).unwrap().1.center();
    h.click_at(at);
    h.click("Yes, remove");
}

/// The module as the assistant has it, on the same files.
fn module(data: &Path) -> Module {
    let card = find(&data.join("modules")).0.into_iter().find(|c| c.id == "wardrobe").unwrap();
    Module::start(card, Store::File(data.join("kept/wardrobe.json")), look("sky")).unwrap()
}

#[test]
fn kept_and_worn() {
    let mut h = begin("wardrobe", json!({"wardrobe": ""}));
    assert!(h.sees("Nikki") && h.sees("To add one") && !h.sees("Keep"), "{:?}", h.texts());

    // A look of one's own, kept with its colours.
    h.desk.dress.looks.save_picture("idle", &picture([200, 40, 60])).unwrap();
    h.desk.dress.looks.save_picture("talk", &picture([200, 40, 90])).unwrap();
    work(&mut h);
    assert!(h.sees("This look is not in the wardrobe yet."));
    write(&mut h, "Name, such as Pajamas", "Red dress");
    h.click("Keep");
    assert!(!h.sees("not in the wardrobe yet") && h.sees("Red dress"), "{:?}", h.texts());
    h.desk.dress.looks.cut(0.2).unwrap(); // later on: the same for every outfit
    work(&mut h);
    assert!(!h.sees("not in the wardrobe yet"), "hiding more of it does not make it another look");

    // Nikki, in other colours. What is on show goes back as it was.
    h.click("Nikki");
    work(&mut h);
    assert_eq!((h.desk.dress.looks.kind(), h.desk.dress.looks.hidden()), (Kind::Nikki, 0.2));
    h.desk.dress.looks.cut(0.3).unwrap();
    h.desk.go("more");
    h.give(vec![]);
    h.click("Colours");
    h.click("Dusk");
    work(&mut h);
    assert_eq!(theme(&h), "dusk");
    h.desk.go("wardrobe");
    h.give(vec![]);
    h.click("Red dress");
    work(&mut h);
    assert_eq!((h.desk.dress.looks.kind(), h.desk.dress.looks.hidden(), theme(&h).as_str()), (Kind::Pictures, 0.3, "sky"));
    assert!(h.desk.dress.looks.has("talk"));
    h.click("Nikki");
    work(&mut h);
    assert_eq!(theme(&h), "dusk");

    // One that nobody kept is not lost.
    h.desk.dress.looks.save_model(include_str!("../assets/nikki.iki")).unwrap();
    work(&mut h);
    h.picture("wardrobe-unsaved");
    h.click("Red dress");
    work(&mut h);
    assert!(h.sees("What was on show is now in the wardrobe as Unsaved look."), "{:?}", h.texts());
    h.picture("wardrobe");
    h.click("Unsaved look");
    work(&mut h);
    assert_eq!((h.desk.dress.looks.kind(), h.desk.dress.looks.has("idle")), (Kind::Model, false), "nothing of the last one stays");
    assert_eq!(h.desk.dress.looks.hidden(), 0.3, "a new look and an old outfit are hidden just as much");
    // Outfits of an earlier version have a value of their own: it counts no more.
    std::fs::write(h.folder.join("wardrobe/1/look.json"), r#"{"cut":0.6}"#).unwrap();

    // Its name, and one that is taken.
    h.click("Rename or remove");
    let field = h.seen.iter().rfind(|s| s.0 == "Unsaved look").unwrap().1.center(); // not the outfit itself
    h.click_at(field);
    h.key(egui::Key::End);
    h.write(" 2");
    h.click("Rename");
    assert!(h.sees("Unsaved look 2"), "{:?}", h.texts());
    h.picture("wardrobe-edit");
    let m = module(&h.folder);
    let call = |outfit: &str| m.run("wardrobe_wear", &json!({"outfit": outfit}));
    assert!(m.now().unwrap().contains("On show now: Unsaved look 2\nOutfits: Nikki, Red dress, Unsaved look 2"), "{:?}", m.now());
    assert!(call("Blue dress").err().unwrap().to_string().contains("There is: Nikki, Red dress, Unsaved look 2."));
    assert!(!call("unsaved look").unwrap().changed, "its former name still finds it");
    let done = call("red DRESS").unwrap();
    assert_eq!(std::fs::read_to_string(h.folder.join("look/look.json")).unwrap(), r#"{"cut":0.3}"#);
    assert_eq!(done.did.as_deref(), Some("Changed into Red dress"));
    assert!(h.folder.join("look/idle.png").is_file());
    m.undo(&done.undo.unwrap().what).unwrap();
    assert!(h.folder.join("look/figure.iki").is_file() && !h.folder.join("look/idle.png").exists());

    // Out of the wardrobe, but still on show.
    remove(&mut h, 2);
    again(&mut h);
    assert!(h.sees("not in the wardrobe yet") && !h.sees("Unsaved look 2"), "{:?}", h.texts());
    assert_eq!(h.desk.dress.looks.kind(), Kind::Model);

    // The same name again takes the place of the old one.
    write(&mut h, "Name, such as Pajamas", "red dress");
    h.click("Replace Red dress");
    assert!(!h.sees("not in the wardrobe yet") && h.sees("red dress") && !h.sees("Red dress"), "{:?}", h.texts());
}

#[test]
fn nikki_can_go_and_what_was_removed_comes_back() {
    let mut h = begin("wardrobe-remove", json!({"wardrobe": ""}));
    h.desk.dress.looks.save_picture("idle", &picture([200, 40, 60])).unwrap();
    work(&mut h);
    write(&mut h, "Name, such as Pajamas", "Mine");
    h.click("Keep");
    h.click("Nikki");
    work(&mut h);
    let names = |h: &Hand| module(&h.folder).now().unwrap();

    // Nikki is on show and goes: she stays there, and the other one is untouched.
    h.click("Rename or remove");
    h.picture("wardrobe-rows");
    remove(&mut h, 0);
    assert!(h.sees("Nikki was removed.") && names(&h).ends_with("Outfits: Mine"), "{:?} {}", h.texts(), names(&h));
    assert!(h.folder.join("wardrobe/1/idle.png").is_file() && h.sees("Nikki is not in the wardrobe."));
    h.picture("wardrobe-gone");
    h.click("Undo");
    assert!(names(&h).ends_with("Outfits: Nikki, Mine"));
    remove(&mut h, 0);
    h.click("Mine");
    work(&mut h);
    assert_eq!(h.desk.dress.looks.kind(), Kind::Pictures);
    again(&mut h);
    assert!(names(&h).ends_with("On show now: Mine\nOutfits: Mine"), "and nothing was kept for her: {}", names(&h));

    // Without her, the last one can go too, and come back with all it had.
    h.desk.dress.looks.reset().unwrap();
    work(&mut h);
    remove(&mut h, 0);
    assert!(names(&h).ends_with("Outfits: ") && h.sees("Mine was removed."), "{:?}", h.texts());
    h.click("Undo");
    h.click("Mine");
    work(&mut h);
    assert_eq!(h.desk.dress.looks.kind(), Kind::Pictures);
    h.desk.dress.looks.reset().unwrap();
    work(&mut h);
    h.click("Put back");
    assert!(names(&h).ends_with("On show now: Nikki\nOutfits: Nikki, Mine"), "{}", names(&h));
}

#[test]
fn at_a_set_time() {
    let mut h = begin("wardrobe-time", json!({"wardrobe": "", "schedule": ""}));
    h.desk.dress.looks.save_picture("idle", &picture([30, 60, 200])).unwrap();
    work(&mut h);
    write(&mut h, "Name, such as Pajamas", "Pajamas");
    h.click("Keep");
    h.click("Nikki");
    work(&mut h);
    assert_eq!(h.desk.dress.looks.kind(), Kind::Nikki);
    pass(6);
    work(&mut h);
    work(&mut h);

    // Chosen on Schedule's page, without any model.
    h.desk.go("schedule");
    h.give(vec![]);
    h.click("Remind me");
    h.click("Run");
    h.click("Choose…");
    h.picture("wardrobe-choose");
    assert!(h.sees("Wear Nikki") && h.sees("Wear Pajamas"), "{:?}", h.texts());
    h.click("Wear Pajamas");
    h.picture("wardrobe-schedule");
    let time = { let c = mirror_nikki::modules::time_of_day(); let m = c[..2].parse::<u32>().unwrap() * 60 + c[3..].parse::<u32>().unwrap() + 2; format!("{:02}:{:02}", m / 60 % 24, m % 60) };
    let field = h.seen.iter().find(|s| s.0.len() == 5 && s.0.as_bytes()[2] == b':').map(|s| s.0.clone()).unwrap_or_else(|| panic!("{:?}", h.texts()));
    h.click(&field);
    h.give(vec![egui::Event::Key { key: egui::Key::A, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::COMMAND }]);
    h.write(&time);
    h.click("Add");
    // It has another name by then.
    h.desk.go("wardrobe");
    h.give(vec![]);
    h.click("Rename or remove");
    let field = h.seen.iter().rfind(|s| s.0 == "Pajamas").unwrap().1.center();
    h.click_at(field);
    h.key(egui::Key::End);
    h.write(" with stars");
    h.click("Rename");
    pass(180);
    for _ in 0..4 {
        work(&mut h);
    }
    assert_eq!(h.desk.dress.looks.kind(), Kind::Pictures, "{}", std::fs::read_to_string(h.folder.join("kept/schedule.json")).unwrap());
    h.desk.go("schedule");
    h.give(vec![]);
    h.picture("wardrobe-ran");
}

/// What small models do instead of a job that changes clothes: only a reminder of it, or changing at once.
#[test]
fn a_time_is_not_now() {
    let mut h = begin("wardrobe-meant", json!({"wardrobe": "", "schedule": ""}));
    h.desk.dress.looks.save_picture("idle", &picture([30, 60, 200])).unwrap();
    work(&mut h);
    write(&mut h, "Name, such as Pajamas", "Lab Coat");
    h.click("Keep");
    h.click("Nikki");
    work(&mut h);
    pass(6);
    work(&mut h);
    work(&mut h);
    let card = find(&h.folder.join("modules")).0.into_iter().find(|c| c.id == "schedule").unwrap();
    let schedule = Module::start(card, Store::File(h.folder.join("kept/other.json")), look("sky")).unwrap();
    let job = |kind: &str, text: &str| json!({"title": "Morning", "kind": kind, "text": text, "repeat": "once", "time": "07:15"});
    let add = |args: &Value, asked: &str| schedule.run_for("job_add", args, Some(asked), None);
    let asked = "Lab coat tomorrow morning at 7:15, change into it";
    let wrong = add(&job("remind", "Time for the lab coat"), asked).err().unwrap().to_string();
    assert!(wrong.contains("kind is run, with the text Wear Lab Coat"), "{wrong}");
    assert!(add(&job("remind", "Put on the lab coat"), "Lab coat um 7:15 für dich, bitte").is_err(), "in any language");
    let right = job("run", "Wear Lab Coat");
    assert_eq!(schedule.leave("job_add", &right, asked).unwrap(), None, "clothes need no leave");
    assert!(add(&right, asked).unwrap().changed);
    assert!(add(&job("remind", "Wear your lab coat"), "Remind me to wear my lab coat in the morning at 7:15").unwrap().changed, "a reminder is what they want");
    assert!(add(&job("remind", "Wash the lab coat"), "In the morning at 7:15 I must wash it").unwrap().changed, "it is about something else");

    let wardrobe = module(&h.folder);
    let wear = |asked: &str| wardrobe.run_for("wardrobe_wear", &json!({"outfit": "Lab Coat"}), Some(asked), None);
    assert!(wear("Put on the lab coat at 21:00").err().unwrap().to_string().contains("they named a time"));
    assert_eq!(wardrobe.now().unwrap().lines().next(), Some("On show now: Nikki"));
    assert!(wear("Put on the lab coat").unwrap().changed);
}

/// How long it takes with a real model, where MODEL names one.
#[test]
fn quickly() {
    let Ok(file) = std::env::var("MODEL") else { return };
    let mut h = begin("wardrobe-quick", json!({"wardrobe": ""}));
    let begun = std::time::Instant::now();
    h.give(vec![]);
    println!("page: {:?}", begun.elapsed());
    h.desk.dress.looks.save_model(&std::fs::read_to_string(file).unwrap()).unwrap();
    work(&mut h);
    write(&mut h, "Name, such as Pajamas", "Rose");
    let begun = std::time::Instant::now();
    h.click("Keep");
    println!("keep: {:?}", begun.elapsed());
    for outfit in ["Nikki", "Rose"] {
        let begun = std::time::Instant::now();
        module(&h.folder).run("wardrobe_wear", &json!({"outfit": outfit})).unwrap();
        println!("wear {outfit}: {:?}", begun.elapsed());
    }
    again(&mut h);
    h.picture("wardrobe-real");
}

/// Clothes at a set time with a real model, where LIVE names one of an Ollama on this computer; SAY has what is said, by lines.
#[test]
#[ignore]
fn live() {
    let (model, said) = (std::env::var("LIVE").unwrap(), std::env::var("SAY").unwrap());
    for words in said.lines() {
        let mut h = begin("wardrobe-live", json!({"wardrobe": "", "schedule": "", "tasks": "", "llm": "", "chat": ""}));
        std::fs::write(h.folder.join("llm.json"), json!({"url": "http://localhost:11434/v1", "model": model}).to_string()).unwrap();
        for (name, colour) in [("Lab Coat", [200, 200, 220]), ("Pajama", [220, 150, 160])] {
            h.desk.dress.looks.save_picture("idle", &picture(colour)).unwrap();
            work(&mut h);
            write(&mut h, "Name, such as Pajamas", name);
            h.click("Keep");
        }
        h.click("Nikki");
        work(&mut h);
        h.desk = Desk::new(&h.folder, Arc::new(|| ()));
        h.desk.go("chat");
        pass(6);
        work(&mut h);
        work(&mut h);
        h.click("Write to Nikki…");
        h.write(words);
        h.click("Send");
        let begun = std::time::Instant::now();
        while !h.desk.talk.free() && begun.elapsed().as_secs() < 60 {
            work(&mut h);
            if h.desk.talk.asks() && h.sees("Allow") {
                println!("  asked");
                h.click("Allow");
            }
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        println!("SAID {words}");
        let kept: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(h.folder.join("kept/schedule.json")).unwrap_or("{}".into())).unwrap();
        for job in kept["jobs"].as_array().into_iter().flatten() {
            println!("  JOB {} | {} | {} {}", job["kind"], job["text"], job["plan"]["repeat"], job["next"]);
        }
        let chats: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(h.folder.join("chats.json")).unwrap()).unwrap();
        for l in chats["chats"][0]["lines"].as_array().unwrap().iter().skip(1) {
            println!("  {}: {}", l["role"].as_str().unwrap(), l["text"].as_str().unwrap().replace('\n', " / "));
        }
    }
}
