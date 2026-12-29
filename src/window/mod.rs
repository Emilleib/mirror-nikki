//! Her window, the same on every system: what is drawn there, what a press means, and when. The system's part is in `os`.
mod panel;
#[cfg(target_os = "linux")]
#[path = "x11.rs"]
pub mod os;
#[cfg(target_os = "macos")]
#[path = "mac.rs"]
pub mod os;
#[cfg(windows)]
#[path = "windows.rs"]
pub mod os;

use crate::Wishes;
use crate::window::os::Screen;
use crate::window::panel::Panel;
use mirror_nikki::panel::desk::{Desk, MORE};
use mirror_nikki::figure::looks::{Shown, nikki};
use mirror_nikki::Error;
use mirror_nikki::figure::motion::Chance;
use mirror_nikki::figure::pictures::Doing;
use mirror_nikki::system::aside::{Aside, Next};
use mirror_nikki::system::place::{Area, Spot, left_side, nearest, place, settle};
use mirror_nikki::panel::theme::Look;
use std::path::PathBuf;
use std::time::{Duration, Instant};

const SHARE: f64 = 0.42; // her height, of the screen's
const VISIBLE: f32 = 0.02; // pixels she must have moved to be drawn again
const FAST: f32 = 0.15; // and to be drawn twice in a row; while she only drifts, every other look is enough
const FAINT: f32 = 0.12; // how much of her is left while she steps aside
const FADE: f32 = 0.15; // seconds that takes
const DRAG: i32 = 4; // pixels before a press is a drag

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Who {
    Figure,
    Panel,
}

/// What a system tells of its windows. Places are in its own units, from the window's top left; the last of three is where that is on the screen.
#[derive(Debug)]
pub enum Told {
    Move(Who, (f32, f32), (i32, i32)),
    Leave(Who),
    Button { who: Who, at: (f32, f32), root: (i32, i32), button: egui::PointerButton, down: bool, mods: egui::Modifiers },
    Wheel(egui::MouseWheelUnit, egui::Vec2, egui::Modifiers),
    Mods(egui::Modifiers),
    Key(egui::Key, egui::Modifiers),
    Text(String),
    Copy,
    Cut,
    Paste(String),
    Focus(bool),
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))] // there windows keep what was drawn
    Redraw(Who),
    Screens,
    Talk, // the shortcut for the microphone
    Close(Who),
}

impl Told {
    /// Whether it is the panel's to hear.
    fn for_panel(&self) -> bool {
        match self {
            Told::Move(who, ..) | Told::Leave(who) | Told::Redraw(who) | Told::Button { who, .. } => *who == Who::Panel,
            Told::Screens | Told::Talk | Told::Close(_) => false,
            _ => true,
        }
    }
}

struct Drag {
    from: (i32, i32),
    at: Area,
    moved: bool,
}

/// The label of the button under the pointer: its words and colours, and how it looks.
type Named = ((String, [f32; 3]), (usize, usize, Vec<u32>));

struct Window {
    screen: Screen,
    at: Area,
    density: f64,
    areas: Vec<Area>,
    spot: Option<Spot>,
    file: PathBuf,
    hover: bool,
    pointer: (i32, i32),
    top: bool,
    drag: Option<Drag>,
    aside: Option<Aside>, // clicks go through her
    seen: f32, // how much of her is, from FAINT to 1
    stale: bool, // something besides her has changed
    desk: Desk,
    open: bool, // whether the panel is there
    named: Option<Named>,
    ear: Option<String>, // what the microphone's button says without the pointer there
}

pub fn folder() -> PathBuf {
    std::env::var_os("MIRROR_NIKKI_DATA").filter(|v| !v.is_empty()).map_or_else(mirror_nikki::system::data, PathBuf::from)
}

pub fn show(wishes: &Wishes) -> Result<(), Error> {
    if wishes.quit {
        return crate::window::os::quit();
    }
    if wishes.talk {
        return crate::window::os::talk();
    }
    let mut screen = Screen::open()?;
    let areas = screen.areas()?;
    let file = folder().join("float.json");
    let spot: Option<Spot> = std::fs::read_to_string(&file).ok().and_then(|s| serde_json::from_str(&s).ok());
    let area = spot.as_ref().map_or_else(|| nearest(&areas, 0, 0), |s| nearest(&areas, s.x, s.y));
    let mut desk = Desk::new(&folder(), screen.wake());
    let density = screen.density(area);
    if let Some(file) = &wishes.figure {
        desk.dress.looks.give(file.into(), wishes.cut);
        read(&desk, area, density)?; // a wrong name is said where it was written
    }
    let mut figure = read_or_nikki(&mut desk, area, density)?;
    let mut stamp = desk.dress.looks.stamp;
    let at = place(spot.as_ref(), figure.aspect(), area, screen.tall(area) * SHARE);
    screen.show(Who::Figure, at, density)?;
    let mut window = Window { screen, at, density, areas, spot, file, hover: false, pointer: (-1, -1), top: true, drag: None, aside: None, seen: 1.0, stale: true, desk, open: false, named: None, ear: None };
    let mut panel: Option<Panel> = None;
    let start = Instant::now();
    let pause = Duration::from_secs_f64(1.0 / wishes.fps);
    let mut next = start;
    let mut drawn = start;
    let mut looked = start; // for the pointer, while she steps aside
    let mut keys = None; // the shortcut as it is registered
    let mut rested = true; // she was not drawn at the last look
    loop {
        while let Some(told) = window.screen.next()? {
            if told.for_panel() {
                if let Some(panel) = &mut panel {
                    panel.hear(told);
                }
                continue;
            }
            if let (Told::Move(Who::Figure, _, at), Some(aside)) = (&told, &mut window.aside) && aside.felt(start.elapsed(), *at) {
                window.screen.through(true, window.at, window.density)?;
            }
            match window.hear(told)? {
                Heard::Aside => {
                    window.aside = Some(Aside::new(start.elapsed()));
                    (window.hover, window.stale) = (false, true);
                    window.screen.through(true, window.at, window.density)?;
                }
                Heard::Tab(tab) => {
                    let tab = tab.unwrap_or_else(|| window.desk.tab().to_string());
                    window.open = !(window.open && window.desk.tab() == tab);
                    window.stale = true;
                    if window.open {
                        turn_to(&mut window, &mut panel, &tab)?;
                    }
                }
                Heard::Nothing => {}
                Heard::Close => return Ok(()),
                Heard::Screens => {
                    window.areas = window.screen.areas()?;
                    window.fit(figure.aspect())?;
                    window.stale = true;
                    if figure.outgrown(window.at.height as f64 * window.density) {
                        let area = window.area();
                        figure = read_or_nikki(&mut window.desk, area, window.density)?;
                    }
                }
                Heard::Moved => window.fit(figure.aspect())?,
            }
            if let Some(panel) = &mut panel {
                let (at, area) = (window.at, window.area());
                panel.follow(&mut window.screen, at, area)?;
            }
        }
        let shortcut = window.desk.talk.shortcut();
        if keys != shortcut {
            window.desk.talk.unfit = window.screen.shortcut(shortcut).err().map(|e| e.to_string());
            keys = shortcut;
        }
        let ear = window.desk.talk.ear_shows().then(|| window.desk.talk.ear());
        window.stale |= ear != std::mem::replace(&mut window.ear, ear.clone());
        let asked = (window.desk.talk.asks(), window.desk.talk.unheard.clone());
        if window.desk.work() {
            window.stale |= window.hover || asked != (window.desk.talk.asks(), window.desk.talk.unheard.clone());
            if let Some(panel) = &mut panel {
                panel.again();
            }
        }
        if window.desk.just_woken() && !window.desk.talk.audible() && !window.open {
            (window.open, window.stale) = (true, true);
            turn_to(&mut window, &mut panel, "chat")?; // where the answer will be
        }
        if let Some(panel) = &mut panel && window.open {
            let before = (window.desk.tabs().count(), window.desk.look().panel);
            window.open = !panel.draw(&mut window.screen, &mut window.desk)?;
            window.stale |= !window.open || before != (window.desk.tabs().count(), window.desk.look().panel);
        }
        if stamp != window.desk.dress.looks.stamp {
            stamp = window.desk.dress.looks.stamp;
            let area = window.area();
            figure = read_or_nikki(&mut window.desk, area, window.density)?;
            window.fit(figure.aspect())?;
            window.stale = true;
            if let Some(panel) = &mut panel {
                let (at, area) = (window.at, window.area());
                panel.follow(&mut window.screen, at, area)?;
                panel.again();
            }
        }
        let talk = &window.desk.talk;
        figure.set(Doing { mouth: talk.mouth() as f64, speaking: talk.is_speaking(), listening: talk.is_listening(), thinking: talk.is_thinking() });
        figure.express(window.desk.face());
        if !window.open && panel.take().is_some() {
            window.screen.hide(Who::Panel)?;
            window.stale = true;
        }
        let now = Instant::now();
        let mut soon = None; // while she steps aside, the pointer cannot wait for the next picture
        if let Some(aside) = &mut window.aside {
            let so_far = start.elapsed();
            let next = if !window.screen.sure() {
                aside.unknown(so_far)
            } else if now - looked >= Duration::from_millis(100) {
                looked = now;
                aside.known(so_far, window.screen.pointer()?, window.at)
            } else {
                Next::Stay
            };
            soon = (!window.screen.sure()).then(|| aside.wait(so_far));
            match next {
                Next::Stay => {}
                Next::Feel => window.screen.through(false, window.at, window.density)?,
                Next::Back => window.come_back()?,
            }
        }
        let busy = window.screen.busy(Who::Figure);
        if now >= next && !busy {
            let (_, w, h) = window.screen.canvas(Who::Figure);
            let (step, to) = ((now - drawn).as_secs_f32() / FADE, if window.aside.is_some() { FAINT } else { 1.0 });
            let seen = window.seen + (to - window.seen).clamp(-step, step);
            window.stale |= seen != window.seen;
            window.seen = seen;
            drawn = now;
            let moved = figure.moved(start.elapsed().as_secs_f64() * 1000.0, (w, h), if rested || wishes.fps < 45.0 { VISIBLE } else { FAST });
            rested = !(moved || window.stale);
            if moved || window.stale {
                window.draw(&mut figure)?;
            }
            next = (next + pause).max(now);
        }
        let wait = if window.screen.busy(Who::Figure) { Duration::from_secs(1) } else { next.saturating_duration_since(Instant::now()) };
        let wait = panel.as_ref().and_then(|p| p.wait(&window.screen)).map_or(wait, |w| w.min(wait));
        window.screen.wait(soon.map_or(wait, |s| wait.min(s)))?;
    }
}

/// Shows a tab, in the panel that is there or a new one.
fn turn_to(window: &mut Window, panel: &mut Option<Panel>, tab: &str) -> Result<(), Error> {
    window.desk.go(tab);
    match panel {
        Some(panel) => panel.again(),
        None => {
            window.desk.search();
            let (at, area) = (window.at, window.area());
            *panel = Some(Panel::open(&mut window.screen, at, area)?);
        }
    }
    Ok(())
}

fn read(desk: &Desk, area: Area, density: f64) -> Result<Shown, Error> {
    let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.subsec_nanos();
    let figure = desk.dress.looks.read(area.height as f64 * SHARE * density, Chance(seed));
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: gives what reading took back to the system; nothing else.
    unsafe { libc::malloc_trim(0) };
    figure
}

/// The look that was chosen, or Nikki if it cannot be shown: a broken file must not keep the panel away, where it is changed.
fn read_or_nikki(desk: &mut Desk, area: Area, density: f64) -> Result<Shown, Error> {
    read(desk, area, density).or_else(|err| {
        desk.dress.failed(&err);
        nikki(area.height as f64 * SHARE * density, 0.0, Chance(1))
    }).inspect(|figure| mirror_nikki::modules::faces::can(figure.faces()))
}

enum Heard {
    Nothing,
    Tab(Option<String>), // open this one, or the last
    Moved,
    Aside,
    Screens,
    Close,
}

const PIN: &[[f32; 4]] = &[[9., 4., 15., 4.], [15., 4., 14., 10.], [14., 10., 17., 13.], [17., 13., 7., 13.], [7., 13., 10., 10.], [10., 10., 9., 4.], [12., 13., 12., 20.]];
const MIC: &[[f32; 4]] = &[[10., 4., 14., 4.], [14., 4., 14., 13.], [14., 13., 10., 13.], [10., 13., 10., 4.], [7., 11., 7., 14.], [7., 14., 9., 16.], [9., 16., 15., 16.], [15., 16., 17., 14.], [17., 14., 17., 11.], [12., 16., 12., 20.], [9., 20., 15., 20.]];
const SPEAKER: &[[f32; 4]] = &[[4., 10., 7., 10.], [7., 10., 12., 5.], [12., 5., 12., 19.], [12., 19., 7., 14.], [7., 14., 4., 14.], [4., 14., 4., 10.], [15., 9., 16., 12.], [16., 12., 15., 15.], [18., 7., 20., 12.], [20., 12., 18., 17.]];
const SILENT: &[[f32; 4]] = &[[4., 10., 7., 10.], [7., 10., 12., 5.], [12., 5., 12., 19.], [12., 19., 7., 14.], [7., 14., 4., 14.], [4., 14., 4., 10.], [15., 9., 21., 15.], [21., 9., 15., 15.]];
const CROSS: &[[f32; 4]] = &[[7., 7., 17., 17.], [17., 7., 7., 17.]];
const DOTS: &[[f32; 4]] = &[[4.8, 12., 5.2, 12.], [11.8, 12., 12.2, 12.], [18.8, 12., 19.2, 12.]];
const PAGE: &[[f32; 4]] = &[[6., 4., 18., 4.], [18., 4., 18., 20.], [18., 20., 6., 20.], [6., 20., 6., 4.], [9., 9., 15., 9.], [9., 13., 15., 13.]];

/// The buttons beside her, from above.
#[derive(Clone, PartialEq)]
enum Button {
    Tab(String),
    Mic,
    Mute,
    Pin,
    Close,
}

impl Window {
    fn area(&self) -> Area {
        nearest(&self.areas, self.at.x + self.at.width / 2, self.at.y + self.at.height / 2)
    }

    /// Puts her where her spot says, at the size the screen there asks for.
    fn fit(&mut self, aspect: f64) -> Result<(), Error> {
        let area = self.spot.as_ref().map_or_else(|| nearest(&self.areas, 0, 0), |s| nearest(&self.areas, s.x + self.at.width / 2, s.y + self.at.height / 2));
        let at = place(self.spot.as_ref(), aspect, area, self.screen.tall(area) * SHARE);
        let density = self.screen.density(area);
        if (at, density) == (self.at, self.density) {
            return Ok(());
        }
        self.stale |= (at.width, at.height, density) != (self.at.width, self.at.height, self.density);
        (self.at, self.density) = (at, density);
        self.screen.move_to(Who::Figure, at, density)
    }

    /// Ends stepping aside.
    fn come_back(&mut self) -> Result<(), Error> {
        self.aside = None;
        self.stale = true;
        self.screen.through(false, self.at, self.density)
    }

    /// The buttons beside her head, on the side with room: how large, and where from the left.
    fn buttons(&self) -> (i32, i32) {
        let size = (self.at.height / 14).clamp(22, 64);
        (size, if left_side(self.at, self.area()) { 4 } else { self.at.width - size - 4 })
    }

    /// Every tab, More, the pin and the cross; the tabs that find no room beside her are in the panel all the same.
    fn row(&self) -> Vec<Button> {
        let (size, _) = self.buttons();
        let room = ((self.at.height - 4) / (size + 4) - 3 - self.desk.has_ears() as i32 - self.desk.has_voice() as i32).max(0) as usize;
        let tabs = self.desk.tabs().take(room).map(|c| Button::Tab(c.id.clone())).chain([Button::Tab(MORE.into())]);
        let mic = self.desk.has_ears().then_some(Button::Mic).into_iter();
        let mute = self.desk.has_voice().then_some(Button::Mute);
        mic.chain(mute).chain(tabs).chain([Button::Pin, Button::Close]).collect()
    }

    /// Presses the microphone. Whether the chat should open, as the answer will be there.
    fn mic(&mut self) -> bool {
        self.desk.talk.mic();
        self.stale = true;
        !self.desk.talk.audible() && !self.open
    }

    fn button_at(&self, (x, y): (i32, i32)) -> Option<usize> {
        let (size, left) = self.buttons();
        let row = (y - 4).div_euclid(size + 4);
        ((left..left + size).contains(&x) && (0..self.row().len() as i32).contains(&row) && (y - 4).rem_euclid(size + 4) < size).then_some(row as usize)
    }

    fn hear(&mut self, told: Told) -> Result<Heard, Error> {
        let looks = (self.hover, self.hover.then(|| self.button_at(self.pointer)), self.top, self.drag.is_some());
        let heard = self.take(told)?;
        self.stale |= looks != (self.hover, self.hover.then(|| self.button_at(self.pointer)), self.top, self.drag.is_some());
        Ok(heard)
    }

    fn take(&mut self, told: Told) -> Result<Heard, Error> {
        let spot = |(x, y): (f32, f32)| (x as i32, y as i32);
        match told {
            Told::Redraw(_) => self.stale = true,
            Told::Leave(_) | Told::Move(..) | Told::Button { .. } if self.aside.is_some() => {} // on its way before clicks went through
            Told::Button { button: egui::PointerButton::Secondary, down: false, .. } if self.drag.is_none() => return Ok(Heard::Aside),
            Told::Leave(_) => self.hover = false,
            Told::Move(_, at, root) => {
                self.hover = true;
                self.pointer = spot(at);
                if let Some(drag) = &mut self.drag {
                    let (dx, dy) = (root.0 - drag.from.0, root.1 - drag.from.1);
                    if drag.moved || dx * dx + dy * dy >= DRAG * DRAG {
                        drag.moved = true;
                        self.spot = Some(Spot { x: drag.at.x + dx, y: drag.at.y + dy, ..Spot::default() });
                        return Ok(Heard::Moved);
                    }
                }
            }
            Told::Button { at, root, button: egui::PointerButton::Primary, down: true, .. } => {
                self.pointer = spot(at);
                match self.button_at(self.pointer).map(|at| self.row().swap_remove(at)) {
                    Some(Button::Tab(tab)) => return Ok(Heard::Tab(Some(tab))),
                    Some(Button::Mic) => {
                        if self.mic() {
                            return Ok(Heard::Tab(Some("chat".into())));
                        }
                    }
                    Some(Button::Mute) => {
                        self.desk.mute();
                        self.stale = true;
                    }
                    Some(Button::Pin) => {
                        self.top = !self.top;
                        self.screen.pin(self.top)?;
                    },
                    Some(Button::Close) => return Ok(Heard::Close),
                    None => self.drag = Some(Drag { from: root, at: self.at, moved: false }),
                }
            }
            Told::Button { button: egui::PointerButton::Primary, down: false, .. } => {
                let drag = self.drag.take();
                if drag.as_ref().is_some_and(|d| !d.moved) {
                    return Ok(Heard::Tab(None)); // a click on her
                }
                if drag.is_some() {
                    let spot = settle(self.at, self.area());
                    if let Err(err) = self.keep(&spot) {
                        eprintln!("mirror-nikki: the place is not remembered: {err}");
                    }
                    self.spot = Some(spot);
                }
            }
            Told::Screens => return Ok(Heard::Screens),
            Told::Talk => if self.desk.has_ears() && self.mic() {
                return Ok(Heard::Tab(Some("chat".into())));
            },
            Told::Close(Who::Figure) => return Ok(Heard::Close),
            Told::Close(Who::Panel) => self.open = false,
            _ => {}
        }
        Ok(Heard::Nothing)
    }

    fn keep(&self, spot: &Spot) -> Result<(), Error> {
        std::fs::create_dir_all(self.file.parent().unwrap())?;
        let new = self.file.with_extension("tmp");
        std::fs::write(&new, serde_json::to_string(spot)?)?;
        Ok(std::fs::rename(new, &self.file)?)
    }

    fn draw(&mut self, figure: &mut Shown) -> Result<(), Error> {
        let (pixels, w, h) = self.screen.canvas(Who::Figure);
        figure.show(w, h, pixels);
        if self.seen < 1.0 {
            let part = (self.seen * 256.0) as u32;
            for pixel in pixels.iter_mut().filter(|p| **p != 0) { // two of the four bytes at a time
                *pixel = ((*pixel & 0xff00ff) * part >> 8 & 0xff00ff) | ((*pixel >> 8 & 0xff00ff) * part & 0xff00ff00);
            }
        }
        if self.aside.is_none() && (self.hover || self.ear.is_some() || (self.desk.talk.asks() || self.desk.talk.unheard.is_some()) && !self.open) && self.drag.as_ref().is_none_or(|d| !d.moved) {
            let (size, left) = self.buttons();
            let px = |v: i32| (v as f64 * self.density).round() as i32;
            let under = if self.hover { self.button_at(self.pointer) } else { None };
            // She waits for leave: the chat's button says so until it is open.
            let asks = (self.desk.talk.asks() && !(self.open && self.desk.tab() == "chat")).then(|| self.row().iter().position(|b| *b == Button::Tab("chat".into()))).flatten();
            let unheard = self.desk.talk.unheard.as_ref().filter(|_| asks.is_none()).and_then(|u| {
                let at = |tab: &str| self.row().iter().position(|b| *b == Button::Tab(tab.into()));
                at(&u.0).or_else(|| at(MORE))
            });
            let ear = self.ear.is_some().then(|| self.row().iter().position(|b| *b == Button::Mic)).flatten();
            let under = under.or(ear).or(asks).or(unheard);
            let look = self.desk.look();
            for (i, what) in self.row().iter().enumerate() {
                let (icon, on) = match what {
                    Button::Mic => (MIC, self.desk.talk.is_listening()),
                    Button::Mute => (if self.desk.muted() { SILENT } else { SPEAKER }, self.desk.muted()),
                    Button::Pin => (PIN, self.top),
                    Button::Close => (CROSS, false),
                    Button::Tab(id) => {
                        let card = self.desk.tabs().find(|c| c.id == *id);
                        let icon = card.map_or(DOTS, |c| if c.icon.is_empty() { PAGE } else { &c.icon });
                        (icon, self.open && self.desk.tab() == id)
                    }
                };
                button(self.screen.canvas(Who::Figure).0, w, (px(left), px(4 + i as i32 * (size + 4))), px(size), icon, on, under == Some(i), &look);
            }
            if let Some(at) = under {
                let words = match &self.row()[at] {
                    Button::Mic => self.desk.talk.ear(),
                    Button::Mute => if self.desk.muted() { "Unmute" } else { "Mute" }.to_string(),
                    Button::Pin => if self.top { "Stays on top" } else { "Stay on top" }.to_string(),
                    Button::Close => "Close".to_string(),
                    Button::Tab(_) if asks == Some(at) => "A question. Press to see".to_string(),
                    Button::Tab(_) if unheard == Some(at) => self.desk.talk.unheard.as_ref().map(|u| u.1.clone()).unwrap_or_default(),
                    Button::Tab(id) => self.desk.tabs().find(|c| c.id == *id).map_or("More", |c| &c.title).to_string(),
                };
                let key = (words, look.panel);
                if self.named.as_ref().is_none_or(|n| n.0 != key) {
                    let made = mirror_nikki::panel::paint::label(&key.0, &look, (size as f32 / 30.0).max(1.0) * self.density as f32);
                    self.named = Some((key, made));
                }
                let (_, (wide, high, plate)) = self.named.as_ref().unwrap();
                let x = if left > 4 { px(left - 5) - *wide as i32 } else { px(left + size + 5) };
                let y = px(4 + at as i32 * (size + 4)) + (px(size) - *high as i32) / 2;
                let pixels = self.screen.canvas(Who::Figure).0;
                for (row, line) in plate.chunks_exact(*wide).enumerate() {
                    for (col, &new) in line.iter().enumerate() {
                        let (px, py) = (x + col as i32, y + row as i32);
                        if new >> 24 > 0 && (0..w as i32).contains(&px) && (0..h as i32).contains(&py) {
                            let old = &mut pixels[py as usize * w + px as usize];
                            let left = 255 - (new >> 24);
                            *old = (0..4).fold(0, |all, i| all | (((new >> (i * 8) & 255) + (*old >> (i * 8) & 255) * left / 255).min(255)) << (i * 8));
                        }
                    }
                }
            }
        }
        self.screen.send(Who::Figure)?;
        self.stale = false;
        Ok(())
    }
}

#[allow(clippy::too_many_arguments)]
fn button(pixels: &mut [u32], width: usize, (left, top): (i32, i32), size: i32, icon: &[[f32; 4]], on: bool, under: bool, look: &Look) {
    let s = size as f32;
    let scale = s * 0.68 / 24.0;
    for y in 0..size {
        for x in 0..size {
            let Some(pixel) = pixels.get_mut((top + y) as usize * width + (left + x) as usize) else { continue };
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            // Distance inside a square with round corners.
            let corner = |v: f32| (v - s / 2.0).abs() - (s / 2.0 - 4.0);
            let (cx, cy) = (corner(px), corner(py));
            let inside = 4.0 - cx.max(0.0).hypot(cy.max(0.0)) - cx.max(cy).min(0.0);
            let (ix, iy) = ((px - s * 0.16) / scale, (py - s * 0.16) / scale);
            let away = icon.iter().map(|&[ax, ay, bx, by]| {
                let (dx, dy) = (bx - ax, by - ay);
                let t = (((ix - ax) * dx + (iy - ay) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
                (ix - ax - t * dx).hypot(iy - ay - t * dy)
            });
            let ink = ((0.9 - away.fold(f32::MAX, f32::min)) * scale + 0.5).clamp(0.0, 1.0);
            let edge = (1.5 - inside).clamp(0.0, 1.0);
            let alpha = (inside + 0.5).clamp(0.0, 1.0);
            let part = |i: usize| {
                let back = if on { look.accent[i] } else { look.panel[i] };
                let text = if on { look.on_accent[i] } else { look.text[i] };
                let framed = back + (if under { look.text[i] } else { look.line[i] } - back) * edge;
                framed + (text - framed) * ink
            };
            let old = |shift: u32| (*pixel >> shift & 0xff) as f32 * (1.0 - alpha);
            let byte = |v: f32, shift: u32| ((v + old(shift)).round().min(255.0) as u32) << shift;
            *pixel = byte(part(2) * alpha, 0) | byte(part(1) * alpha, 8) | byte(part(0) * alpha, 16) | byte(255.0 * alpha, 24);
        }
    }
}
