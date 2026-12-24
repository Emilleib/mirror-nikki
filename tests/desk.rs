//! Modules in the panel: the tasks, and one of the user's own.
mod hand;
use egui::{Key, pos2};
use hand::Hand;
use serde_json::json;
use mirror_nikki::panel::desk::Desk;
use std::sync::Arc;

fn kept(hand: &Hand) -> serde_json::Value {
    serde_json::from_str(&std::fs::read_to_string(hand.folder.join("kept/tasks.json")).unwrap()).unwrap()
}

#[test]
fn tasks_by_hand() {
    let mut h = Hand::new("tasks");
    assert!(h.sees("With nothing on, there is only the figure") && !h.folder.join("settings.json").exists());
    h.picture("more-first");
    h.click("Tasks");
    let tab = h.seen.iter().find(|s| s.0 == "Tasks").unwrap().1.center();
    h.click_at(tab);
    assert!(h.sees("Nothing yet."), "{:?}", h.texts());

    h.click("New task…");
    h.write("Позвонить бабушке");
    h.key(Key::Enter);
    h.write("Buy lamp oil"); // the keyboard went back to the field
    h.key(Key::Tab); // to the day, not to the button beside it
    h.write("someday");
    h.click("Add");
    assert!(h.sees("I don't know the day \"someday\""), "{:?}", h.texts());
    for _ in 0..7 {
        h.key(Key::Backspace);
    }
    h.write("tomorrow");
    h.key(Key::Enter);
    let tasks = kept(&h);
    assert_eq!(tasks["tasks"].as_array().unwrap().len(), 2, "{tasks}");
    assert_eq!((&tasks["tasks"][0]["title"], &tasks["tasks"][0]["due"]), (&"Позвонить бабушке".into(), &"".into()));
    assert!(h.sees("tomorrow") && h.sees("Buy lamp oil"));
    h.picture("tasks");

    h.click("Edit"); // of the first in the list, the one with a day
    h.picture("tasks-edit");
    // A day from the calendar, and back again.
    let day = h.place(&h.due());
    h.click_at(pos2(14.0 + 10.0 + 180.0 - 15.0, day.y));
    assert!(h.sees("Su"), "{:?}", h.texts());
    h.picture("tasks-calendar");
    h.click("15");
    assert!(h.due().ends_with("-15") && !h.sees("Su"), "{:?}", h.texts());
    h.click("Buy lamp oil");
    h.key(Key::End);
    h.write(", two litres");
    h.key(Key::Enter);
    assert!(h.sees("Buy lamp oil, two litres"), "{:?}", h.texts());

    let left = h.place("Buy lamp oil, two litres");
    let row = h.seen.iter().find(|s| s.0 == "Buy lamp oil, two litres").unwrap().1;
    h.click_at(pos2(row.min.x - 14.0, left.y));
    assert_eq!(kept(&h)["tasks"][1]["status"], "done");
    assert!(h.sees("Done (1)"));
    h.click("×"); // the panel's own cross is first, and does nothing here
    let cross = h.seen.iter().rfind(|s| s.0 == "×").unwrap().1.center();
    h.click_at(cross);
    assert!(h.sees("Removed: Позвонить бабушке"), "{:?}", h.texts());
    h.click("Undo");
    assert!(h.sees("Позвонить бабушке") && !h.sees("Removed"));

    // Another start finds everything as it was.
    h.desk = Desk::new(&h.folder, Arc::new(|| ()));
    h.give(vec![]);
    assert!(h.sees("Позвонить бабушке") && h.sees("Done (1)"));
    h.click("More");
    h.click("Colours");
    h.click("Night sky");
    h.picture("more-night");
    h.reach("Modules"); // back up to them
    let all = h.seen.iter().rfind(|s| s.0 == "Tasks").unwrap().1.center(); // the tick, not the tab
    h.click_at(all);
    assert_eq!(h.desk.tabs().count(), 0);
    assert!(h.folder.join("kept/tasks.json").exists());
}

#[test]
fn a_module_of_the_users() {
    let mut h = Hand::new("own");
    let folder = mirror_nikki::modules::create(&h.desk.modules(), "water").unwrap();
    assert!(mirror_nikki::modules::create(&h.desk.modules(), "water").is_err() && mirror_nikki::modules::create(&h.desk.modules(), "../x").is_err());
    h.click("Your own modules");
    h.click("Look for modules again");
    h.click("Water");
    h.click("Water");
    h.click("One more");
    h.click("One more");
    assert!(h.sees("2 glasses today"), "{:?}", h.texts());

    // Changed files: off until the user says so again.
    let code = std::fs::read_to_string(folder.join("module.lua")).unwrap();
    std::fs::write(folder.join("module.lua"), code.replace("glasses today", "cups today")).unwrap();
    h.desk.search();
    h.give(vec![]);
    assert!(h.sees("It has changed since you turned it on.") && h.desk.tabs().count() == 0);
    h.click("Water");
    h.click("Water");
    assert!(h.sees("2 cups today"), "{:?}", h.texts());

    // A page that fails says so and leaves the rest alone.
    std::fs::write(folder.join("module.lua"), "return { page = function(ui) ui:title('Before') local x = nil + 1 end }").unwrap();
    h.desk.search();
    h.give(vec![]);
    h.click("Water");
    h.click("Water");
    assert!(h.sees("Before") && h.sees("Water stopped here.") && h.sees("module.lua:1:"), "{:?}", h.texts());
    std::fs::write(folder.join("module.lua"), "this is no Lua").unwrap();
    h.desk.search();
    h.give(vec![]);
    h.click("Water");
    assert!(h.sees("It does not start"), "{:?}", h.texts());
}

#[test]
fn long_lists_are_searched_and_folded() {
    let mut h = Hand::new("long");
    std::fs::create_dir_all(h.folder.join("kept")).unwrap();
    let task = |i: usize| serde_json::json!({"id": i, "title": if i == 23 { "Позвонить бабушке".into() } else { format!("Lamp {i}") }, "note": "", "due": "", "status": if i < 30 { "open" } else { "done" }, "by": "user", "created": "2026-12-01T08:00:00Z", "updated": "2026-12-01T08:00:00Z"});
    std::fs::write(h.folder.join("kept/tasks.json"), serde_json::json!({"next": 91, "tasks": (1..=90).map(task).collect::<Vec<_>>()}).to_string()).unwrap();
    std::fs::write(h.folder.join("settings.json"), r#"{"on": {"tasks": ""}, "tab": "tasks"}"#).unwrap();
    h.desk = Desk::new(&h.folder, Arc::new(|| ()));
    h.give(vec![]);
    assert!(h.sees("Lamp 1") && h.sees("New task…") && !h.sees("Lamp 22"), "the list scrolls, and the field to add one stays in sight: {:?}", h.texts());
    h.picture("tasks-many");
    h.click("Search…");
    h.write("БАБУШК");
    assert!(h.sees("Позвонить бабушке") && !h.sees("Lamp 1"), "{:?}", h.texts());
    h.click("Done (61)");
    assert!(h.sees("Nothing here has those words."));

    h.click("More");
    assert!(h.sees("Night sky") as u8 + h.sees("Look for modules again") as u8 == 0);
    h.picture("more-folded");
    h.click("Search…");
    h.write("remind");
    assert!(h.sees("Schedule") && !h.sees("History"), "{:?}", h.texts());
    h.write(" nothing");
    assert!(h.sees("No module has those words."));
    for _ in 0..15 { h.key(Key::Backspace); }
    h.open("Schedule");
    h.picture("more-open");
    h.click("Modules");
    assert!(!h.sees("History") && h.sees("Colours"));
    h.click("Colours");
    assert!(h.sees("Night sky"));
}

#[test]
fn more_tabs_than_there_is_room_for() {
    let mut h = Hand::new("desk-tabs");
    let mut on = json!({"tasks": "", "schedule": "", "llm": "", "chat": "", "history": ""});
    for name in ["Recipes", "Plants", "Weather"] {
        let dir = h.folder.join("modules").join(name.to_lowercase());
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("extra.json"), json!({"title": name, "about": "A page."}).to_string()).unwrap();
        std::fs::write(dir.join("module.lua"), format!("return {{ page = function(ui) ui:text('This is {name}') end }}")).unwrap();
    }
    for card in mirror_nikki::modules::find(&h.folder.join("modules")).0.into_iter().filter(|c| c.own) {
        on[&card.id] = card.mark.into();
    }
    std::fs::write(h.folder.join("settings.json"), json!({"on": on, "tab": "tasks"}).to_string()).unwrap();
    h.desk = Desk::new(&h.folder, Arc::new(|| ()));
    h.give(vec![]);
    h.picture("tabs");
    assert!(h.sees("Chat") && h.sees("Tasks") && h.sees("More") && !h.sees("Weather"), "{:?}", h.texts());
    let arrow = |h: &Hand| {
        let top = |s: &&(String, egui::Rect)| s.1.center().y < 44.0 && s.0 != "More" && s.0 != "×";
        egui::pos2(h.seen.iter().filter(top).map(|s| s.1.max.x).fold(0.0, f32::max) + 27.0, 22.0)
    };
    h.click_at(arrow(&h));
    h.give(vec![]);
    h.picture("tabs-open");
    h.click("Weather");
    h.give(vec![]);
    assert!(h.sees("This is Weather") && h.sees("Weather") && h.sees("More") && !h.sees("Plants"), "{:?}", h.texts());
    h.picture("tabs-other");
    h.click("More");
    assert!(h.sees("Modules"));
}
