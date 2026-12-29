//! What stands in the panel: a tab for each module that has a page, and More, where modules are chosen.
use crate::panel::console;
use crate::panel::dress::{Colours, Dress};
use crate::Error;
use crate::modules::{Card, Kind, Module, Store, are_on, can_do, create_program, find, has, scripts, seconds, tick, words};
use crate::modules::faces::{self, Showing};
use crate::modules::program::{CONSOLE_AGAIN, PAGE_AGAIN, Program, Trigger};
use crate::modules::wardrobe::{self, Wardrobe};
use crate::notices::{self, Notices};
use crate::wake::{self, Waker};
use crate::chat::service::Wake;
use crate::chat::talk::{Talk, at_work, write_secret};
use crate::chat::turn::Hand;
use crate::panel::theme::{Look, chevron, color};
use egui::{Color32, Id, Margin, Rect, RichText, ScrollArea, Stroke, Ui, UiBuilder, pos2, vec2};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const MORE: &str = "more";
const WEAR: &str = "Wear "; // and an outfit: what Schedule can start

/// The parts that are not Lua, in the order they stand under More.
fn parts() -> Vec<Card> {
    const FACE: &[[f32; 4]] = &[[12., 3., 12., 7.], [12., 17., 12., 21.], [3., 12., 7., 12.], [17., 12., 21., 12.], [12., 8., 16., 12.], [16., 12., 12., 16.], [12., 16., 8., 12.], [8., 12., 12., 8.]];
    const BUBBLE: &[[f32; 4]] = &[[4., 5., 20., 5.], [20., 5., 20., 16.], [20., 16., 11., 16.], [11., 16., 7., 20.], [7., 20., 7., 16.], [7., 16., 4., 16.], [4., 16., 4., 5.], [8., 9., 16., 9.], [8., 12., 13., 12.]];
    const CLOCK: &[[f32; 4]] = &[[8., 4., 16., 4.], [16., 4., 20., 8.], [20., 8., 20., 16.], [20., 16., 16., 20.], [16., 20., 8., 20.], [8., 20., 4., 16.], [4., 16., 4., 8.], [4., 8., 8., 4.], [12., 8., 12., 12.], [12., 12., 15., 14.]];
    const HORN: &[[f32; 4]] = &[[4., 10., 4., 14.], [4., 10., 8., 10.], [4., 14., 8., 14.], [8., 10., 15., 5.], [8., 14., 15., 19.], [15., 5., 15., 19.], [6., 14., 7., 19.], [7., 19., 10., 19.], [10., 19., 9., 15.], [18., 9., 20., 7.], [18., 12., 21., 12.], [18., 15., 20., 17.]];
    const WAVES: &[[f32; 4]] = &[[4., 10., 4., 14.], [8., 7., 8., 17.], [12., 4., 12., 20.], [16., 7., 16., 17.], [20., 10., 20., 14.]];
    let mut parts = vec![
        Card::part("llm", "LLM", "A language model of your choice, set up in its own tab. With it, you can also change what modules keep in your own words.", None, FACE),
        Card::part("chat", "Chat", "Talk in writing.", Some("llm"), BUBBLE),
        Card::part("history", "History", "Several chats, kept and listed.", Some("chat"), CLOCK),
        Card::part("voice", "Voice", "Speaks the replies aloud. Its service is set up in the LLM tab.", Some("chat"), &[]),
        Card::part("listening", "Listening", "Talk instead of writing. Its service is set up in the LLM tab.", Some("chat"), &[]),
        Card::part(wake::ID, "Wake word", "Talk without pressing anything, by a phrase of your own. The microphone stays open for it.", Some("listening"), WAVES),
    ];
    if notices::HERE {
        parts.push(Card::part(notices::ID, "Notifications", "Calls out what other apps announce, from the apps you choose. It only looks on. Aloud if Voice is on.", None, HORN));
    }
    parts
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct Settings {
    on: BTreeMap<String, String>, // each module that is on, with the mark its files had when it was turned on
    #[serde(flatten)]
    colours: Colours,
    tab: String,
    muted: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    free: Vec<String>, // programs that act without asking
}

#[allow(clippy::large_enum_variant)]
enum Entry {
    Off(Card, Option<String>),
    On(Module),
    Part(Card), // on as well
    Program(Card, Option<Program>), // on; it runs while there is a chat to use it
}

impl Entry {
    fn card(&self) -> &Card {
        match self {
            Entry::Off(card, _) | Entry::Part(card) | Entry::Program(card, _) => card,
            Entry::On(module) => &module.card,
        }
    }

    /// Whether it is a program with a tab of its own; the others have all they need under More.
    fn has_tab(&self) -> bool {
        matches!(self, Entry::Program(card, Some(_)) if !card.icon.is_empty())
    }
}

fn field<'a>(look: &Look, text: &'a mut String, hint: &str) -> egui::TextEdit<'a> {
    egui::TextEdit::singleline(text).hint_text(RichText::new(hint).color(color(look.muted))).desired_width(f32::INFINITY).margin(Margin::symmetric(8, 8))
}

/// Points down where something is open, and to the right where it can be opened. Whether it was pressed.
fn arrow(ui: &mut Ui, open: bool) -> bool {
    let (_, given) = ui.allocate_exact_size(vec2(24.0, 19.0), egui::Sense::click());
    let given = given.on_hover_cursor(egui::CursorIcon::PointingHand);
    chevron(ui, open as u8 as f32, &given);
    given.clicked()
}

/// Something a program does because its time has come.
struct Begun {
    module: String,
    id: i64,
    title: String,
    end: std::sync::mpsc::Receiver<Result<String, String>>,
}

pub struct Desk {
    looking: String, // what is searched for among the modules
    open: BTreeMap<String, bool>, // the parts of More that were opened or closed
    begun: Vec<Begun>,
    outfits: Vec<Trigger>, // to be put on at a set time
    folder: PathBuf,
    settings: Settings,
    entries: Vec<Entry>,
    wrong: Vec<(String, String)>,
    trouble: Option<String>,
    wake: Wake,
    adding: Option<(String, String, String)>, // a program: name, command, what is wrong with them
    added: bool,
    typing: BTreeMap<String, console::Typing>, // in the consoles of programs
    filling: BTreeMap<String, BTreeMap<String, String>>, // settings of programs, as they stand in the fields
    next: u64, // when modules are asked again whether they want something
    notices: Option<Notices>, // while that part is on
    waker: Option<Waker>, // the same
    woken: bool,
    showing: Showing,
    pub talk: Talk,
    pub dress: Dress,
}

impl Desk {
    pub fn new(folder: &Path, wake: Wake) -> Self {
        let mut trouble = None;
        let kept = Store::File(folder.join("settings.json")).read().unwrap_or_else(|err| {
            trouble = Some(format!("The settings could not be read: {err}"));
            None
        });
        let settings = kept.and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default();
        let _ = std::fs::remove_dir_all(folder.join("kept/running")); // copies of scripts that were cut off
        let mut desk = Desk { looking: String::new(), open: BTreeMap::new(), begun: Vec::new(), outfits: Vec::new(), folder: folder.into(), settings, entries: Vec::new(), wrong: Vec::new(), trouble, wake: wake.clone(), adding: None, added: false, typing: BTreeMap::new(), filling: BTreeMap::new(), next: 0, notices: None, waker: None, woken: false, showing: Showing::default(), talk: Talk::new(folder, wake.clone()), dress: Dress::new(folder, wake) };
        desk.talk.muted = desk.settings.muted;
        desk.search();
        desk.talk.parts(desk.has("listening"), desk.has("voice"));
        desk
    }

    /// Whether she has a microphone and a voice.
    pub fn has_ears(&self) -> bool {
        self.has("listening")
    }

    pub fn has_voice(&self) -> bool {
        self.has("voice")
    }

    pub fn muted(&self) -> bool {
        self.settings.muted
    }

    pub fn mute(&mut self) {
        self.settings.muted = !self.settings.muted;
        self.talk.mute(self.settings.muted);
        self.keep();
    }

    pub fn look(&self) -> Look {
        self.settings.colours.look()
    }

    pub fn modules(&self) -> PathBuf {
        self.folder.join("modules")
    }

    /// Looks for modules again. One whose files are still the same goes on undisturbed.
    pub fn search(&mut self) {
        let waits = self.has(wake::ID);
        if waits != self.waker.is_some() {
            self.waker = waits.then(|| Waker::new(&self.folder, self.wake.clone()));
        }
        let listens = self.has(notices::ID) && notices::HERE;
        if listens != self.notices.is_some() {
            self.notices = listens.then(|| Notices::new(&self.folder, self.wake.clone()));
            self.talk.unheard.take_if(|u| u.0 == notices::ID);
        }
        let (cards, wrong) = find(&self.modules());
        self.wrong = wrong;
        let mut before = std::mem::take(&mut self.entries);
        let (ours, own): (Vec<Card>, Vec<Card>) = cards.into_iter().partition(|c| !c.own);
        for mut card in ours.into_iter().chain(parts()).chain(own) {
            if !card.settings.is_empty() {
                let set = self.set(&card.id);
                card.env.extend(card.settings.iter().filter_map(|s| set.get(&s.name).map(|v| (s.name.clone(), v.clone()))));
            }
            if parts().iter().any(|p| p.id == card.id) {
                self.entries.push(if self.has(&card.id) { Entry::Part(card) } else { Entry::Off(card, None) });
                continue;
            }
            if card.is_program() && self.settings.on.get(&card.id) == Some(&card.mark) {
                let same = before.iter().position(|e| matches!(e, Entry::Program(c, Some(p)) if c.id == card.id && c.mark == card.mark && c.env == card.env && p.trouble().is_none()));
                let running = match same.map(|at| before.swap_remove(at)) {
                    _ if !self.has("chat") => None,
                    Some(Entry::Program(_, running)) => running,
                    _ => Some(Program::start(card.clone(), self.wake.clone())),
                };
                self.entries.push(Entry::Program(card, running));
                continue;
            }
            let same = before.iter().position(|e| matches!(e, Entry::On(m) if m.card.id == card.id && m.card.mark == card.mark && m.card.env == card.env));
            let entry = match (same, self.settings.on.get(&card.id)) {
                (Some(at), _) => before.swap_remove(at),
                (None, None) => Entry::Off(card, None),
                (None, Some(mark)) if card.own && *mark != card.mark => Entry::Off(card, Some("It has changed since you turned it on.".into())),
                (None, Some(_)) => self.start(card),
            };
            self.entries.push(entry);
        }
        let known: Vec<String> = parts().iter().map(|p| p.id.clone()).collect();
        are_on(self.entries.iter().filter(|e| !matches!(e, Entry::Off(..))).map(|e| e.card().id.clone()).filter(|id| !known.contains(id) || self.has(id)).collect());
    }

    /// What the user has set for a program.
    fn set(&self, id: &str) -> BTreeMap<String, String> {
        std::fs::read(self.set_file(id)).ok().and_then(|raw| serde_json::from_slice(&raw).ok()).unwrap_or_default()
    }

    fn set_file(&self, id: &str) -> PathBuf {
        self.folder.join("set").join(format!("{id}.json"))
    }

    fn set_all(&mut self, id: &str, set: &BTreeMap<String, String>) {
        let kept = write_secret(&self.set_file(id), &serde_json::json!(set).to_string());
        self.trouble = kept.err().map(|err| format!("That could not be kept: {err}"));
        self.search(); // it starts anew with them
    }

    fn start(&self, card: Card) -> Entry {
        let store = Store::File(self.folder.join("kept").join(format!("{}.json", card.id)));
        match Module::start(card.clone(), store, self.look()) {
            Ok(module) => Entry::On(module),
            Err(err) => Entry::Off(card, Some(format!("It does not start: {err}"))),
        }
    }

    /// Whether a part is on, and all it needs.
    fn has(&self, id: &str) -> bool {
        self.settings.on.contains_key(id) && parts().iter().find(|p| p.id == id).and_then(|p| p.needs).is_none_or(|n| self.has(n))
    }

    fn running<'a>(entries: &'a [Entry], free: &[String]) -> Vec<Hand<'a>> {
        entries.iter().filter_map(|e| match e {
            Entry::On(m) => Some(Hand::Lua(m)),
            Entry::Program(card, Some(it)) => Some(Hand::Program { it, free: free.contains(&card.id) }),
            _ => None,
        }).collect()
    }

    /// Goes on with what arrived from elsewhere; whether there is something new to see.
    pub fn work(&mut self) -> bool {
        self.changed() | self.jobs() | self.calls() | self.woke() | self.talk.work(&Self::running(&self.entries, &self.settings.free)) | self.dress.work() | self.entries.iter().fold(false, |new, e| matches!(e, Entry::Program(_, Some(p)) if p.news()) || new)
    }

    fn wardrobe(&self) -> Option<&Wardrobe> {
        self.entries.iter().find_map(|e| if let Entry::On(m) = e { m.wardrobe.as_deref() } else { None })
    }

    /// The face to make now, how strong, and the gestures to begin.
    pub fn face(&mut self) -> (Option<&str>, f64, Vec<String>) {
        let speaking = self.talk.is_speaking();
        let gestures = self.showing.work(self.talk.named(), speaking, std::time::Instant::now());
        if !self.entries.iter().any(|e| matches!(e, Entry::On(m) if m.card.id == faces::ID && !m.card.own)) {
            self.showing = Showing::default();
            return (None, 1.0, Vec::new());
        }
        (self.showing.face(), self.showing.strength(), gestures)
    }

    /// Shows what was put on in the wardrobe.
    fn changed(&mut self) -> bool {
        let given = self.dress.looks.kind() == crate::figure::looks::Kind::Given;
        let Some(wardrobe) = self.wardrobe() else { return false };
        wardrobe.given.set(given);
        let Some(colours) = wardrobe.just_changed() else { return false };
        self.dress.looks.again();
        if let Some(colours) = colours {
            self.settings.colours = colours;
            self.keep();
        }
        true
    }

    /// Waits for the wake word.
    fn woke(&mut self) -> bool {
        let Some(waker) = &mut self.waker else { return false };
        let (new, open) = waker.work(self.talk.rests());
        if open.is_some() {
            self.talk.listen(open);
            self.woken = true;
        }
        new
    }

    /// Whether the wake word has just begun to listen. Said once.
    pub fn just_woken(&mut self) -> bool {
        std::mem::take(&mut self.woken)
    }

    /// Calls out what other apps announced.
    fn calls(&mut self) -> bool {
        let Some(notices) = &mut self.notices else { return false };
        let now = std::time::Instant::now();
        let over = notices.over(now) && self.talk.unheard.take_if(|u| u.0 == notices::ID).is_some();
        let (new, call) = notices.work(now, self.talk.quiet());
        if let Some(call) = call {
            self.talk.call_out(notices::ID, &call.note, call.said);
        }
        new || over
    }

    /// Lets modules do what they want done at this time.
    fn jobs(&mut self) -> bool {
        let mut news = false;
        for (module, id, report, again) in std::mem::take(&mut self.talk.errands) {
            for e in &self.entries {
                if let Entry::On(m) = e && m.card.id == module && let Err(err) = m.ended(id, "", &report, again) {
                    eprintln!("{module}: {err}");
                }
            }
            news = true;
        }
        let programs = || self.entries.iter().filter_map(|e| if let Entry::Program(_, Some(p)) = e { Some(p.caller()) } else { None });
        let timed = self.entries.iter().any(|e| matches!(e, Entry::On(m) if m.card.id == "schedule"));
        programs().for_each(|p| p.set_timed(timed));
        can_do(programs().flat_map(|p| p.triggers()).chain(self.outfits.iter().cloned()).collect(), self.has("chat") && (programs().next().is_some() || self.talk.is_claude()));
        for plan in programs().flat_map(|p| p.plans()) {
            for e in &self.entries {
                if let Entry::On(m) = e && let Err(err) = m.plan(&plan) {
                    eprintln!("{}: {err}", m.card.id);
                    self.talk.tell_news(&m.card.id, "Not scheduled");
                    self.talk.say_news("scheduling that", Err(&err.to_string()));
                }
            }
            news = true;
        }
        for at in (0..self.begun.len()).rev() {
            let end = match self.begun[at].end.try_recv() {
                Err(std::sync::mpsc::TryRecvError::Empty) => continue,
                end => end.unwrap_or(Err("the module stopped".into())),
            };
            let b = self.begun.swap_remove(at);
            if end.as_ref().map_or(true, |text| !text.trim().is_empty()) {
                self.talk.tell_news(&b.module, &b.title);
                self.talk.say_news(&b.title, end.as_deref().map_err(String::as_str));
            }
            let text = end.unwrap_or_else(|why| format!("It did not work: {why}"));
            for e in &self.entries {
                if let Entry::On(m) = e && m.card.id == b.module && let Err(err) = m.ended(b.id, &b.title, if text.trim().is_empty() { "done." } else { &text }, false) {
                    eprintln!("{}: {err}", b.module);
                }
            }
            news = true;
        }
        let now = seconds();
        if now < self.next {
            return news;
        }
        self.next = now + 5;
        self.outfits = self.wardrobe().filter(|_| timed).and_then(|w| w.list().ok()).into_iter().flatten().map(|o| {
            let name = format!("{WEAR}{}", o.name);
            Trigger { module: wardrobe::ID.into(), title: name.clone(), name }
        }).collect();
        let can = self.has("chat");
        for e in &self.entries {
            let Entry::On(m) = e else { continue };
            let due = match m.due(can && self.talk.free()) {
                Ok(Some(due)) => due,
                Ok(None) => continue,
                Err(err) => {
                    eprintln!("{}: {err}", m.card.id);
                    continue;
                }
            };
            news = true;
            self.next = now; // there may be more
            if let Some(text) = &due.say {
                self.talk.remind(&m.card.id, &due.title, text);
            } else if let Some(text) = due.tell {
                self.talk.announce(&m.card.id, &due.title, text);
            } else if let Some((program, name)) = due.run {
                let script = || self.entries.iter().find_map(|e| if let Entry::On(m) = e { m.scripts.as_ref() } else { None }).filter(|_| program == scripts::ID).map(|s| s.run(&name));
                let outfit = || {
                    let name = name.strip_prefix(WEAR).filter(|_| program == wardrobe::ID)?;
                    let (tell, end) = std::sync::mpsc::channel();
                    let worn = self.wardrobe()?.find(name).and_then(|o| self.wardrobe().unwrap().wear(&o.id));
                    let _ = tell.send(worn.map(|_| String::new()).map_err(|e| e.to_string())); // seen, so not said
                    Some(end)
                };
                match script().or_else(outfit).or_else(|| programs().find(|p| p.triggers().iter().any(|t| t.module == program && t.name == name)).and_then(|p| p.trigger(&name))) {
                    Some(end) => self.begun.push(Begun { module: m.card.id.clone(), id: due.id, title: due.title, end }),
                    None => self.talk.errands.push((m.card.id.clone(), due.id, format!("\"{name}\" is not there, or its module is off."), true)),
                }
            } else if let Some(text) = due.ask {
                if can && self.talk.free() {
                    self.talk.errand(&m.card.id, due.id, &due.title, text, due.free, &Self::running(&self.entries, &self.settings.free));
                } else {
                    self.talk.errands.push((m.card.id.clone(), due.id, "The assistant was not free.".into(), true));
                }
            }
        }
        news
    }

    fn keep(&mut self) {
        let kept = serde_json::to_value(&self.settings).map_err(Error::from).and_then(|v| Store::File(self.folder.join("settings.json")).write(&v));
        self.trouble = kept.err().map(|err| format!("The settings could not be kept: {err}"));
    }

    fn turn(&mut self, at: usize) {
        let card = self.entries[at].card();
        let id = card.id.clone();
        let on = !matches!(self.entries[at], Entry::Off(..));
        if on {
            self.settings.on.remove(&id);
            self.settings.free.retain(|f| *f != id);
        } else {
            self.settings.on.insert(id.clone(), card.mark.clone());
        }
        self.keep();
        self.entries.retain(|e| self.settings.on.contains_key(&e.card().id)); // what was turned off ends here
        self.search();
        if !self.has("llm") || !self.has("chat") {
            self.talk.hush();
        }
        self.talk.parts(self.has("listening"), self.has("voice"));
        if id == "llm" && !on && !self.talk.ready() {
            self.go("llm");
        }
    }

    /// The tabs before More: name, title and icon.
    pub fn tabs(&self) -> impl Iterator<Item = &Card> {
        let mut tabs: Vec<&Card> = self.entries.iter().filter_map(|e| match e {
            Entry::On(m) if m.has_page() => Some(&m.card),
            Entry::Part(card) if !card.icon.is_empty() => Some(card),
            Entry::Program(card, _) if e.has_tab() => Some(card),
            _ => None,
        }).collect();
        tabs.sort_by_key(|c| ["chat", "history", "", "llm"].iter().position(|p| *p == c.id).unwrap_or(2));
        tabs.into_iter()
    }

    pub fn tab(&self) -> &str {
        self.tabs().map(|c| c.id.as_str()).find(|id| *id == self.settings.tab).unwrap_or(MORE)
    }

    pub fn go(&mut self, tab: &str) {
        if self.settings.tab != tab {
            self.settings.tab = tab.into();
            self.keep();
        }
    }

    /// Draws everything; whether the panel should go away.
    pub fn show(&mut self, ui: &mut Ui) -> bool {
        let look = self.look();
        let whole = ui.max_rect();
        let line = Stroke::new(1.0, color(look.line));
        ui.painter().rect(whole, 0.0, color(look.panel), line, egui::StrokeKind::Inside);
        let head = Rect::from_min_size(whole.min, vec2(whole.width(), 44.0));
        ui.painter().hline(head.x_range(), head.max.y - 0.5, line);
        let close = ui.scope_builder(UiBuilder::new().max_rect(head), |ui| self.head(ui, head, look)).inner;
        let body = Rect::from_min_max(pos2(whole.min.x + 1.0, head.max.y), whole.max - vec2(1.0, 1.0));
        let tab = self.tab().to_string();
        if tab == "chat" {
            let history = self.has("history");
            ui.scope_builder(UiBuilder::new().max_rect(body), |ui| self.talk.chat(ui, look, &Self::running(&self.entries, &self.settings.free), history));
        } else {
            ui.scope_builder(UiBuilder::new().max_rect(body), |ui| {
                ScrollArea::vertical().id_salt(&tab).auto_shrink(false).show(ui, |ui| {
                    egui::Frame::new().inner_margin(Margin::same(14)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        if let Some(trouble) = &self.trouble {
                            ui.label(RichText::new(trouble).color(color(look.danger)));
                        }
                        self.page(ui, &tab, look);
                    });
                });
            });
        }
        if let Some(to) = self.talk.to.take() {
            self.go(to);
            ui.ctx().request_repaint();
        }
        close
    }

    fn page(&mut self, ui: &mut Ui, tab: &str, look: Look) {
        match tab {
            "llm" => return self.talk.setup(ui, look),
            "history" => return self.talk.history(ui, look),
            _ => {}
        }
        self.talk.unheard.take_if(|u| u.0 == tab);
        if tab == wake::ID && let Some(waker) = &mut self.waker {
            return waker.page(ui, look, self.talk.name());
        }
        if tab == notices::ID && let Some(notices) = &mut self.notices {
            return notices.page(ui, look);
        }
        if let Some(Entry::Program(card, Some(program))) = self.entries.iter().find(|e| e.card().id == tab) {
            let small = |text: &str, tone: [f32; 3]| egui::Label::new(RichText::new(text).small().color(color(tone))).wrap();
            if let Some(why) = program.trouble() {
                ui.add(small(&format!("It does not work: {why}"), look.danger));
            }
            let (says, said) = (program.caller().page(), program.said());
            if !says.is_empty() {
                ui.add(egui::Label::new(&says).wrap());
                ui.add_space(4.0);
            }
            if !said.is_empty() {
                ui.add(small(&said, look.muted));
            }
            let has_console = program.caller().has_console();
            if !has_console || !program.caller().jobs().is_empty() || !program.caller().buttons().is_empty() {
                ui.horizontal_wrapped(|ui| buttons(ui, look, program));
                ui.add_space(6.0);
            }
            if has_console && let Some(now) = program.caller().console() {
                // The rest of the panel, but for a line that opens the settings.
                let rest = ui.clip_rect().height() - 28.0 - ui.min_rect().height() - if card.settings.is_empty() { 0.0 } else { 34.0 };
                let act = ui.scope(|ui| console::show(ui, look, self.talk.name(), &now, self.typing.entry(card.id.clone()).or_default(), rest)).inner;
                match act {
                    Some(console::Act::Enter(line)) => program.caller().enter(Some(line)),
                    Some(console::Act::Stop) => program.caller().enter(None),
                    None => {}
                }
            }
            let id = card.id.clone();
            let set = if has_console && !card.settings.is_empty() {
                egui::CollapsingHeader::new("Settings").id_salt((&id, "settings")).show(ui, |ui| fields(ui, look, card, &mut self.filling)).body_returned.flatten()
            } else {
                fields(ui, look, card, &mut self.filling)
            };
            if has_console {
                ui.ctx().request_repaint_after(CONSOLE_AGAIN);
            }
            ui.ctx().request_repaint_after(PAGE_AGAIN);
            if let Some(set) = set {
                self.set_all(&id, &set);
            }
            return;
        }
        let Some(Entry::On(module)) = self.entries.iter_mut().find(|e| e.card().id == tab) else { return self.more(ui, look) };
        module.page(ui, look);
        if !module.schemas().is_empty() && self.has("llm") {
            self.talk.ask(ui, look, tab, &Self::running(&self.entries, &self.settings.free));
        }
    }

    /// The tabs side by side, as many as there is room for; an arrow leads to the others. More and the cross are always at the right.
    fn head(&mut self, ui: &mut Ui, head: Rect, look: Look) -> bool {
        const ASIDE: f32 = 30.0; // of the arrow, and of the cross
        let now = self.tab().to_string();
        let font = egui::TextStyle::Button.resolve(ui.style());
        let wide = |title: &str| ui.painter().layout_no_wrap(title.into(), font.clone(), Color32::WHITE).size().x.min(150.0) + 24.0;
        let tabs: Vec<(String, String, f32)> = self.tabs().map(|c| (c.id.clone(), c.title.clone(), wide(&c.title))).collect();
        let more = wide("More");
        let room = head.width() - more - ASIDE - 4.0;
        let shown = fitting(&tabs.iter().map(|t| t.2).collect::<Vec<_>>(), tabs.iter().position(|t| t.0 == now), room, ASIDE);
        ui.spacing_mut().button_padding.x = 2.0;
        let mut to = None;
        let mut one = |ui: &mut Ui, left: f32, id: &str, title: &str, wide: f32| {
            let place = Rect::from_min_size(pos2(left, head.min.y), vec2(wide, head.height()));
            let on = id == now;
            let text = RichText::new(title).color(color(if on || ui.rect_contains_pointer(place) { look.text } else { look.muted }));
            if ui.put(place, egui::Button::new(text).frame(false).truncate()).clicked() {
                to = Some(id.to_string());
            }
            if on {
                ui.painter().hline(place.x_range().shrink(6.0), head.max.y - 1.0, Stroke::new(2.0, color(look.accent)));
            }
        };
        let mut left = head.min.x + 2.0;
        for (id, title, wide) in shown.iter().map(|at| &tabs[*at]) {
            one(ui, left, id, title, *wide);
            left += wide;
        }
        let right = head.max.x - ASIDE - 2.0;
        let arrow_at = left;
        one(ui, right - more, MORE, "More", more);
        if shown.len() < tabs.len() {
            let place = Rect::from_min_size(pos2(arrow_at, head.min.y), vec2(ASIDE, head.height()));
            let arrow = ui.interact(place, Id::new("other tabs"), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            chevron(ui, 1.0, &arrow);
            arrow.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Other tabs"));
            egui::Popup::menu(&arrow).align(egui::RectAlign::BOTTOM_END).width(170.0).show(|ui| {
                ui.set_width(170.0);
                ScrollArea::vertical().max_height(400.0).show(ui, |ui| {
                    ui.spacing_mut().button_padding.x = 10.0;
                    for (_, (id, title, _)) in tabs.iter().enumerate().filter(|(at, _)| !shown.contains(at)) {
                        if ui.add(egui::Button::selectable(false, RichText::new(title).color(color(look.text))).min_size(vec2(ui.available_width(), 30.0))).clicked() {
                            to = Some(id.clone());
                            ui.close();
                        }
                    }
                });
            });
        }
        if let Some(to) = to {
            self.go(&to);
            ui.ctx().request_repaint();
        }
        let place = Rect::from_min_max(pos2(right, head.min.y), head.max - vec2(2.0, 2.0));
        ui.put(place, egui::Button::new(RichText::new("×").color(color(look.muted))).frame(false)).on_hover_text("Close").clicked()
    }

    /// The heading of a part of More, which opens and closes it. Whether it is open.
    fn part(&mut self, ui: &mut Ui, look: &Look, title: &str, at_first: bool) -> bool {
        let open = self.open.entry(title.into()).or_insert(at_first);
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let name = ui.add(egui::Label::new(RichText::new(title).heading()).selectable(false).sense(egui::Sense::click())).on_hover_cursor(egui::CursorIcon::PointingHand);
            if name.clicked() | ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| arrow(ui, *open)).inner {
                *open = !*open;
                ui.ctx().request_repaint();
            }
        });
        if !*open {
            let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), egui::Sense::hover());
            ui.painter().hline(line.x_range(), line.center().y, Stroke::new(1.0, color(look.line)));
        }
        *open
    }

    fn more(&mut self, ui: &mut Ui, look: Look) {
        let small = |text: &str, tone: [f32; 3]| egui::Label::new(RichText::new(text).small().color(color(tone))).wrap();
        self.talk.unheard.take_if(|u| u.0 == MORE); // it stands here
        if self.part(ui, &look, "Modules", true) {
            if self.settings.on.is_empty() {
                ui.add(small("With nothing on, there is only the figure. Turn on what you want.", look.muted));
            }
            ui.add(field(&look, &mut self.looking, "Search…"));
            self.list(ui, look);
        }
        if self.part(ui, &look, "Look", false) {
            self.dress.show(ui, look, self.talk.claude_model());
        }
        if self.part(ui, &look, "Colours", false) && self.dress.colours(ui, &mut self.settings.colours) {
            self.keep();
        }
        if !self.part(ui, &look, "Your own modules", false) {
            return;
        }
        ui.add(small(&format!("They go into {}. To begin one: mirror-nikki --new NAME", self.modules().display()), look.muted));
        ui.horizontal(|ui| {
            if ui.button("Look for modules again").clicked() {
                self.search();
            }
            if ui.button("Add an MCP program").clicked() {
                self.added = false;
                self.adding = match self.adding { Some(_) => None, None => Some(Default::default()) };
            }
        });
        if self.added {
            ui.add(small("Added. Turn it on above, under Modules.", look.text));
        }
        let Some((name, command, wrong)) = &mut self.adding else { return };
        ui.add(small("The command that starts it, as its own guide gives it, such as: npx -y some-mcp-server", look.muted));
        ui.add(field(&look, name, "Name"));
        ui.add(field(&look, command, "Command"));
        if !wrong.is_empty() {
            ui.add(small(wrong, look.danger));
        }
        if ui.button("Add").clicked() {
            match words(command).and_then(|c| create_program(&self.folder.join("modules"), name, c)) {
                Ok(_) => {
                    (self.adding, self.added) = (None, true);
                    self.search();
                }
                Err(err) => *wrong = err.to_string(),
            }
        }
    }

    /// The modules, a line or two for each; what more there is to one comes when it is opened.
    fn list(&mut self, ui: &mut Ui, look: Look) {
        let (mut turned, mut freed, mut saved) = (None, None, None);
        let (mut opened, mut found) = (None, false);
        let small = |text: &str, tone: [f32; 3]| egui::Label::new(RichText::new(text).small().color(color(tone))).wrap();
        for (at, entry) in self.entries.iter().enumerate() {
            let card = entry.card();
            if !has(&format!("{} {}", card.title, card.about), &self.looking) {
                continue;
            }
            found = true;
            let lacks = card.needs.filter(|n| !self.has(n)).and_then(|n| parts().into_iter().find(|p| p.id == n));
            let open = self.open.get(&card.id).copied().unwrap_or(false);
            let mut row = |ui: &mut Ui| {
                if tick(ui, !matches!(entry, Entry::Off(..)), false, &look).clicked() {
                    turned = Some(at);
                }
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 3.0;
                    ui.horizontal(|ui| {
                        if ui.add(egui::Label::new(&card.title).sense(egui::Sense::click())).clicked() {
                            turned = Some(at);
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| if arrow(ui, open) {
                            opened = Some(card.id.clone());
                        });
                    });
                    let about = RichText::new(&card.about).small().color(color(look.muted));
                    let about = egui::Label::new(about).selectable(false).sense(egui::Sense::click());
                    if ui.add(if open { about.wrap() } else { about.truncate() }).clicked() {
                        opened = Some(card.id.clone());
                    }
                    if let Some(lacks) = &lacks {
                        ui.add(small(&format!("Needs {}.", lacks.title), look.muted));
                    }
                    let open = open || card.own && matches!(entry, Entry::Off(..)); // to be read before it is turned on
                    if open && card.is_program() {
                        ui.add(small(&format!("A program of yours: {}. It can do anything on this computer that you can.", card.command.join(" ")), look.muted));
                    } else if open && card.own {
                        ui.add(small("Yours. It can keep notes of its own, draw its page and give the assistant tools for it, and nothing else.", look.muted));
                    }
                    if let Entry::Program(_, running) = entry {
                        match running.as_ref().map(|p| p.trouble().ok_or_else(|| p.standing())) {
                            Some(Ok(why)) => drop(ui.add(small(&format!("It does not work: {why}"), look.danger))),
                            Some(Err(standing)) => drop(ui.add(small(&standing, look.text))),
                            None => {}
                        }
                        if let Some(said) = running.as_ref().map(Program::said).filter(|s| !s.is_empty()) {
                            ui.add(small(&said, look.text));
                        }
                        if let Some(running) = running.as_ref().filter(|_| !entry.has_tab()) {
                            buttons(ui, look, running);
                        }
                    }
                    if open && matches!(entry, Entry::Program(..)) {
                        ui.horizontal(|ui| {
                            let free = self.settings.free.contains(&card.id);
                            if tick(ui, free, false, &look).clicked() {
                                freed = Some(card.id.clone());
                            }
                            ui.add(small("Let it act without asking me", look.text));
                        });
                    }
                    if open && !card.settings.is_empty() && !matches!(entry, Entry::Off(..)) && !entry.has_tab() {
                        saved = fields(ui, look, card, &mut self.filling).map(|set| (card.id.clone(), set)).or(saved.take());
                    }
                    if let Entry::Off(_, Some(why)) = entry {
                        ui.add(small(why, look.danger));
                    }
                });
            };
            ui.add_enabled_ui(lacks.is_none(), |ui| ui.horizontal_top(|ui| row(ui)));
        }
        if !found {
            ui.add(small("No module has those words.", look.muted));
        }
        if let Some(id) = opened {
            let open = self.open.entry(id).or_default();
            *open = !*open;
            ui.ctx().request_repaint();
        }
        if let Some(at) = turned {
            self.turn(at);
        }
        if let Some((id, set)) = saved {
            self.set_all(&id, &set);
        }
        if let Some(id) = freed {
            let free = &mut self.settings.free;
            match free.iter().position(|f| *f == id) {
                Some(at) => drop(free.remove(at)),
                None => free.push(id),
            }
            self.keep();
        }
        for (name, why) in &self.wrong {
            ui.add(small(&format!("{name}: {why}"), look.danger));
        }
    }
}

/// What a program is at, or what can be pressed there.
fn buttons(ui: &mut Ui, look: Look, program: &Program) {
    if program.trouble().is_some() {
        return;
    }
    let (caller, jobs) = (program.caller(), program.caller().jobs());
    jobs.iter().for_each(|job| at_work(ui, look, &job.title, job));
    for (name, tool) in if jobs.is_empty() { caller.buttons() } else { Vec::new() } {
        if ui.button(name).clicked() {
            caller.press(&tool);
        }
    }
}

/// The settings of a program; all of them, once they want them kept. Where there is only something to choose, that is at once.
fn fields(ui: &mut Ui, look: Look, card: &Card, filling: &mut BTreeMap<String, BTreeMap<String, String>>) -> Option<BTreeMap<String, String>> {
    let now: BTreeMap<String, String> = card.settings.iter().map(|s| (s.name.clone(), card.env.iter().rfind(|e| e.0 == s.name).map(|e| e.1.clone()).unwrap_or_default())).collect();
    let filling = filling.entry(card.id.clone()).or_insert_with(|| now.clone());
    for s in &card.settings {
        ui.add(egui::Label::new(RichText::new(&s.title).small().color(color(look.text))).wrap());
        let text = filling.entry(s.name.clone()).or_default();
        if s.kind == Kind::Choice {
            let chosen = s.options.iter().find(|o| *o == text).or(s.options.first()).cloned().unwrap_or_default();
            egui::ComboBox::from_id_salt((&card.id, &s.name)).selected_text(&chosen).width(ui.available_width()).show_ui(ui, |ui| {
                for o in &s.options {
                    if ui.selectable_label(*o == chosen, RichText::new(o).color(color(look.text))).clicked() && *o != chosen {
                        *text = o.clone();
                    }
                }
            });
            continue;
        }
        let edit = if s.kind == Kind::Lines { egui::TextEdit::multiline(text).desired_rows(2) } else { egui::TextEdit::singleline(text).password(s.kind == Kind::Secret) };
        ui.add(edit.hint_text(RichText::new(&s.hint).color(color(look.muted))).desired_width(f32::INFINITY).margin(Margin::symmetric(8, 7)));
    }
    let at_once = card.settings.iter().all(|s| s.kind == Kind::Choice);
    (*filling != now && (at_once || ui.button("Save").clicked())).then(|| filling.clone())
}

/// Which tabs fit into the room, in their order. The one that is open always does; if not all fit, there is room for the arrow.
fn fitting(wide: &[f32], open: Option<usize>, room: f32, arrow: f32) -> Vec<usize> {
    if wide.iter().sum::<f32>() <= room {
        return (0..wide.len()).collect();
    }
    let mut left = room - arrow - open.map_or(0.0, |at| wide[at]);
    let mut full = false;
    (0..wide.len()).filter(|at| {
        if Some(*at) == open {
            return true;
        }
        full |= wide[*at] > left; // none after the first that does not fit, so that the order stays
        if !full {
            left -= wide[*at];
        }
        !full
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::fitting;

    #[test]
    fn tabs_that_fit() {
        let wide = [60.0, 80.0, 70.0, 90.0, 50.0];
        assert_eq!(fitting(&wide, None, 350.0, 30.0), [0, 1, 2, 3, 4]);
        assert_eq!(fitting(&wide, None, 300.0, 30.0), [0, 1, 2]);
        assert_eq!(fitting(&wide, Some(4), 300.0, 30.0), [0, 1, 2, 4]);
        assert_eq!(fitting(&wide, Some(3), 300.0, 30.0), [0, 1, 3]);
        assert!(fitting(&[], None, 300.0, 30.0).is_empty());
    }
}
