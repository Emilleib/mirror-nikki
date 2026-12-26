//! The panel without a window: typed into, clicked, and looked at.
#![allow(dead_code)]
use egui::{Event, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, pos2, vec2};
use mirror_nikki::panel::desk::Desk;
use mirror_nikki::panel::paint::Painter;
use std::path::PathBuf;
use std::sync::Arc;

pub struct Hand {
    pub ctx: egui::Context,
    pub desk: Desk,
    pub painter: Painter,
    pub folder: PathBuf,
    pub time: f64,
    pub seen: Vec<(String, Rect)>,
    pub pixels: Vec<u32>,
}

const SIZE: (usize, usize) = (420, 640);

impl Hand {
    pub fn new(name: &str) -> Self {
        let folder = std::env::temp_dir().join(format!("mirror-nikki-desk-{name}-{}", std::process::id()));
        let desk = Desk::new(&folder, Arc::new(|| ()));
        let mut hand = Hand { ctx: { let c = egui::Context::default(); c.set_fonts(mirror_nikki::panel::theme::fonts()); c }, desk, painter: Painter::default(), folder, time: 0.0, seen: Vec::new(), pixels: Vec::new() };
        hand.give(vec![]);
        hand
    }

    pub fn give(&mut self, events: Vec<Event>) {
        for events in [events, vec![], vec![]] {
            self.time += 0.05;
            self.ctx.options_mut(|o| o.max_passes = 1.try_into().unwrap());
            self.ctx.all_styles_mut(|s| *s = self.desk.look().style());
            let size = vec2(SIZE.0 as f32, SIZE.1 as f32);
            let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)), time: Some(self.time), focused: true, events, ..Default::default() };
            let out = self.ctx.run_ui(input, |ui| { self.desk.show(ui); });
            self.painter.take(&out.textures_delta);
            self.seen.clear();
            for s in &out.shapes {
                let from = self.seen.len();
                collect(&s.shape, &mut self.seen);
                let mut at = 0;
                self.seen.retain(|t| { at += 1; at <= from || s.clip_rect.contains(t.1.center()) || s.clip_rect.intersect(t.1).height() > 40.0 }); // what is scrolled away is not seen
            }
            self.pixels = vec![0; SIZE.0 * SIZE.1];
            self.painter.draw(&self.ctx.tessellate(out.shapes, 1.0), 1.0, SIZE.0, SIZE.1, &mut self.pixels);
        }
    }

    pub fn place(&self, text: &str) -> Pos2 {
        self.seen.iter().find(|s| s.0 == text).unwrap_or_else(|| panic!("no {text:?} in {:?}", self.texts())).1.center()
    }

    pub fn click(&mut self, text: &str) {
        self.reach(text);
        self.click_at(self.place(text));
    }

    /// Turns the wheel until that is in sight.
    pub fn reach(&mut self, text: &str) {
        let at = |h: &Self| h.seen.iter().find(|s| s.0 == text && s.1.max.y < SIZE.1 as f32 - 24.0).map(|s| s.1);
        for step in 0..120 { // further down, then further up
            if at(self).is_some() {
                break;
            }
            self.turn(if step < 40 { -60.0 } else { 60.0 });
        }
        // The page glides on for a while: a click has to wait until it stands.
        for _ in 0..20 {
            let before = at(self);
            self.give(vec![]);
            if at(self) == before {
                break;
            }
        }
    }

    /// Turns the wheel: below 0 is down.
    pub fn turn(&mut self, by: f32) {
        let wheel = Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, by), phase: egui::TouchPhase::Move, modifiers: Modifiers::NONE };
        self.give(vec![Event::PointerMoved(pos2(60.0, 300.0)), wheel]);
    }

    /// Opens or closes what there is to a module under More.
    pub fn open(&mut self, title: &str) {
        self.reach(title);
        let row = self.seen.iter().rfind(|s| s.0 == title).unwrap().1; // not the tab of that name
        self.click_at(pos2(SIZE.0 as f32 - 36.0, row.center().y));
    }

    pub fn click_at(&mut self, pos: Pos2) {
        let button = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        self.give(vec![Event::PointerMoved(pos)]);
        self.give(vec![button(true)]);
        self.give(vec![button(false)]);
    }

    pub fn write(&mut self, text: &str) {
        self.give(vec![Event::Text(text.into())]);
    }

    pub fn key(&mut self, key: Key) {
        self.give(vec![Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
    }

    /// Waits for something to be so.
    pub fn until(&mut self, what: &str, so: impl Fn(&Self) -> bool) {
        for _ in 0..600 {
            self.desk.work();
            self.give(vec![]);
            if so(self) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("never {what}: {:?}", self.texts());
    }

    /// Lets time pass until what is asked for is seen.
    pub fn wait(&mut self, text: &str) {
        for _ in 0..400 {
            self.desk.work();
            self.give(vec![]);
            if self.sees(text) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("{text:?} never came: {:?}", self.texts());
    }

    /// The same for what stands further down: turns the wheel until it is in sight.
    pub fn wait_below(&mut self, text: &str) {
        for _ in 0..100 {
            self.desk.work();
            self.turn(-60.0);
            if self.sees(text) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
        panic!("{text:?} never came: {:?}", self.texts());
    }

    pub fn texts(&self) -> Vec<&str> {
        self.seen.iter().map(|s| s.0.as_str()).collect()
    }

    /// The date in a field.
    pub fn due(&self) -> String {
        self.seen.iter().map(|s| &s.0).find(|t| t.len() == 10 && t.as_bytes()[4] == b'-').expect("a date").clone()
    }

    pub fn sees(&self, text: &str) -> bool {
        self.seen.iter().any(|s| s.0.contains(text))
    }

    /// Kept as raw pixels where PICTURES says.
    pub fn picture(&self, name: &str) {
        if let Ok(folder) = std::env::var("PICTURES") {
            let bytes: Vec<u8> = self.pixels.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8, (p >> 24) as u8]).collect();
            std::fs::write(format!("{folder}/{name}.rgba"), bytes).unwrap();
        }
    }
}

impl Drop for Hand {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

fn collect(shape: &egui::Shape, seen: &mut Vec<(String, Rect)>) {
    match shape {
        egui::Shape::Vec(all) => all.iter().for_each(|s| collect(s, seen)),
        egui::Shape::Text(t) => seen.push((t.galley.text().to_string(), t.visual_bounding_rect())),
        _ => {}
    }
}

