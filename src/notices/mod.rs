//! Notifications of other apps: those of the apps the user chose are called out, briefly. No model decides or sees anything,
//! and nothing of them is kept. How a system hands them over is in `device`.
#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod device;
#[cfg(not(target_os = "linux"))]
#[path = "none.rs"]
mod device;

pub use device::HERE;

use crate::chat::ask::{cut, vary};
use crate::chat::service::Wake;
use crate::modules::{Store, tick};
use crate::panel::theme::{Look, color};
use egui::{Key, Margin, RichText, TextEdit, Ui};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::Path;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

pub const ID: &str = "notifications";
const PAUSE: Duration = Duration::from_secs(45); // between two calls about one app; what comes meanwhile is counted
const TWICE: Duration = Duration::from_secs(3); // some desktops pass the same one on again
const SHOWN: Duration = Duration::from_secs(60); // how long the note stands beside the figure

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Notice {
    pub app: String,
    pub title: String,
    pub text: String,
}

/// What a system's reader tells.
pub enum Told {
    Came(Notice),
    Well(String), // and what it sees
    Trouble(String),
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
struct Teller(Sender<Told>, Wake);

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
impl Teller {
    /// Whether anyone still listens.
    fn tell(&self, told: Told) -> bool {
        let heard = self.0.send(told).is_ok();
        (self.1)();
        heard
    }
}

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
struct Chosen {
    name: String,
    words: String,
    text: bool, // whether what it says is read out too, not only the title
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct Kept {
    apps: Vec<Chosen>,
}

/// What came of one app and was not called out yet.
struct Pile {
    app: String,
    last: Option<Instant>,
    waiting: Vec<Notice>, // the first of them, and how many
    count: usize,
}

pub struct Call {
    pub note: String,
    pub said: String,
}

pub struct Notices {
    store: Store,
    kept: Kept,
    _watch: Option<device::Watch>,
    news: Receiver<Told>,
    seen: Vec<String>, // other apps that had something to say, until the app ends
    recent: VecDeque<(Instant, Notice)>,
    piles: Vec<Pile>,
    shown: Option<Instant>,
    sees: String,
    trouble: Option<String>,
    unkept: Option<String>,
    adding: String,
}

/// One line, without a page's marks, and with links only named.
fn plain(text: &str) -> String {
    text.split_whitespace().map(|w| if w.starts_with("http://") || w.starts_with("https://") { "(a link)" } else { w }).collect::<Vec<_>>().join(" ")
}

/// Whether one of the words, apart from each other by commas, begins a word of the text. No words: always.
fn speaks_of(text: &str, words: &str) -> bool {
    let text = text.to_lowercase();
    let words = words.to_lowercase();
    let mut words = words.split([',', '\n']).map(str::trim).filter(|w| !w.is_empty()).peekable();
    words.peek().is_none() || words.any(|w| text.match_indices(w).any(|(at, _)| !text[..at].chars().next_back().is_some_and(char::is_alphanumeric)))
}

fn edit<'a>(look: &Look, text: &'a mut String, hint: &str) -> TextEdit<'a> {
    TextEdit::singleline(text).hint_text(RichText::new(hint).color(color(look.muted))).margin(Margin::symmetric(8, 7))
}

fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

fn call(notice: &Notice, text: bool) -> Call {
    let app = cut(&notice.app, 40);
    let title = cut(&notice.title, 80);
    if title.is_empty() || same(&title, &app) {
        let what = if text && !notice.text.is_empty() { format!("{app}: {}", cut(&notice.text, 200)) } else { format!("Something new from {app}.") };
        return Call { note: app, said: what };
    }
    let said = match text && !notice.text.is_empty() {
        true => format!("{app}, {title}: {}", cut(&notice.text, 200)),
        false => vary(&["{app}: {title}.", "{title}, on {app}.", "From {app}: {title}."]).replacen("{app}", &app, 1).replacen("{title}", &title, 1),
    };
    Call { note: format!("{app}: {title}"), said }
}

impl Notices {
    pub fn new(folder: &Path, wake: Wake) -> Self {
        let (tell, news) = channel();
        let mut one = Self::quiet(folder, news);
        one._watch = Some(device::Watch::start(Teller(tell, wake)));
        one
    }

    fn quiet(folder: &Path, news: Receiver<Told>) -> Self {
        let store = Store::File(folder.join("kept").join(format!("{ID}.json")));
        let (kept, unkept) = match store.read() {
            Ok(kept) => (kept.and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default(), None),
            Err(err) => (Kept::default(), Some(err.to_string())),
        };
        Notices { store, kept, _watch: None, news, seen: Vec::new(), recent: VecDeque::new(), piles: Vec::new(), shown: None, sees: String::new(), trouble: None, unkept, adding: String::new() }
    }

    fn keep(&mut self) {
        let kept = serde_json::to_value(&self.kept).map_err(crate::Error::from).and_then(|v| self.store.write(&v));
        self.unkept = kept.err().map(|err| format!("Your choice could not be kept: {err}"));
    }

    /// Takes what came; whether there is something new to see, and what to call out now. `free`: nothing else is being said or heard.
    pub fn work(&mut self, now: Instant, free: bool) -> (bool, Option<Call>) {
        let mut new = false;
        while let Ok(told) = self.news.try_recv() {
            new = true;
            match told {
                Told::Came(notice) => self.came(notice, now),
                Told::Well(sees) => (self.trouble, self.sees) = (None, sees),
                Told::Trouble(why) => self.trouble = Some(why),
            }
        }
        if !free {
            return (new, None);
        }
        let due = self.piles.iter_mut().find(|p| p.count > 0 && p.last.is_none_or(|l| now.duration_since(l) >= PAUSE));
        let Some(pile) = due else { return (new, None) };
        let Some(chosen) = self.kept.apps.iter().find(|a| same(&a.name, &pile.app)) else {
            (pile.count, pile.waiting) = (0, Vec::new()); // no longer chosen
            return (new, None);
        };
        let call = match pile.waiting.pop() {
            Some(one) if pile.count == 1 => call(&one, chosen.text),
            _ => {
                let what = format!("{} more from {}", pile.count, cut(&chosen.name, 40));
                Call { said: format!("{what}."), note: what }
            }
        };
        (pile.last, pile.count, pile.waiting) = (Some(now), 0, Vec::new());
        self.shown = Some(now);
        (true, Some(call))
    }

    /// Whether the note beside the figure has stood there long enough. Said once.
    pub fn over(&mut self, now: Instant) -> bool {
        self.shown.take_if(|s| now.duration_since(*s) >= SHOWN).is_some()
    }

    fn came(&mut self, notice: Notice, now: Instant) {
        let notice = Notice { app: plain(&notice.app), title: plain(&notice.title), text: plain(&notice.text) };
        if notice.app.is_empty() || notice.title.is_empty() && notice.text.is_empty() {
            return;
        }
        self.recent.retain(|r| now.duration_since(r.0) < TWICE);
        if self.recent.iter().any(|r| r.1 == notice) {
            return;
        }
        self.recent.push_back((now, notice.clone()));
        let Some(chosen) = self.kept.apps.iter().find(|a| same(&a.name, &notice.app)) else {
            self.seen.retain(|s| !same(s, &notice.app));
            self.seen.insert(0, notice.app);
            self.seen.truncate(12);
            return;
        };
        if !speaks_of(&format!("{} {}", notice.title, notice.text), &chosen.words) {
            return;
        }
        let at = self.piles.iter().position(|p| same(&p.app, &notice.app)).unwrap_or_else(|| {
            self.piles.push(Pile { app: notice.app.clone(), last: None, waiting: Vec::new(), count: 0 });
            self.piles.len() - 1
        });
        self.piles[at].count += 1;
        if self.piles[at].waiting.is_empty() {
            self.piles[at].waiting.push(notice);
        }
    }

    fn choose(&mut self, name: &str) {
        let name = plain(name);
        if !name.is_empty() && !self.kept.apps.iter().any(|a| same(&a.name, &name)) {
            self.seen.retain(|s| !same(s, &name));
            self.kept.apps.push(Chosen { name, ..Default::default() });
            self.keep();
        }
    }

    pub fn page(&mut self, ui: &mut Ui, look: Look) {
        let small = |text: &str, tone: [f32; 3]| egui::Label::new(RichText::new(text).small().color(color(tone))).wrap();
        for wrong in [&self.trouble, &self.unkept].into_iter().flatten() {
            ui.add(small(wrong, look.danger));
        }
        if self.trouble.is_none() {
            ui.add(small(&self.sees, look.muted));
        }
        ui.add_space(6.0);
        if self.kept.apps.is_empty() {
            ui.add(small("Nothing is called out yet. Tick an app below once it has sent something, or write its name.", look.muted));
        }
        let (mut gone, mut changed) = (None, false);
        for (at, app) in self.kept.apps.iter_mut().enumerate() {
            ui.push_id(at, |ui| {
                ui.horizontal(|ui| {
                    if tick(ui, true, false, &look).clicked() {
                        gone = Some(at);
                    }
                    ui.label(&app.name);
                });
                ui.indent("of it", |ui| {
                    changed |= ui.add(edit(&look, &mut app.words, "Only with these words: urgent, ABC-").desired_width(f32::INFINITY)).changed();
                    ui.horizontal(|ui| {
                        if tick(ui, app.text, false, &look).clicked() {
                            (app.text, changed) = (!app.text, true);
                        }
                        ui.add(small("Say the text too, not only the title", look.text));
                    });
                });
                ui.add_space(6.0);
            });
        }
        if changed {
            self.keep();
        }
        if let Some(at) = gone {
            let app = self.kept.apps.remove(at);
            self.piles.retain(|p| !same(&p.app, &app.name));
            self.seen.insert(0, app.name);
            self.keep();
            ui.ctx().request_repaint();
        }
        let mut new = None;
        if !self.seen.is_empty() {
            ui.add_space(4.0);
            ui.add(small("Also sent something:", look.muted));
        }
        for app in &self.seen {
            ui.horizontal(|ui| {
                let ticked = tick(ui, false, false, &look).clicked();
                if ui.add(egui::Label::new(RichText::new(app).color(color(look.muted))).sense(egui::Sense::click())).clicked() || ticked {
                    new = Some(app.clone());
                }
            });
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let wide = ui.available_width() - 64.0;
            let field = ui.add(edit(&look, &mut self.adding, "An app's name…").desired_width(wide));
            if ui.button("Add").clicked() || field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                new = Some(std::mem::take(&mut self.adding));
            }
        });
        if let Some(name) = new {
            self.choose(&name);
            ui.ctx().request_repaint();
        }
        ui.add_space(4.0);
        ui.add(small("The assistant does not see any of this, and none of it is kept. What is said aloud goes to the voice service.", look.muted));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notice(app: &str, title: &str, text: &str) -> Told {
        Told::Came(Notice { app: app.into(), title: title.into(), text: text.into() })
    }

    #[test]
    fn words() {
        assert!(speaks_of("anything", "") && speaks_of("anything", " , "));
        assert!(speaks_of("ABC-12 was moved", "urgent, abc-") && speaks_of("Is Ann there?", "ann"));
        assert!(!speaks_of("The planning", "ann") && !speaks_of("Lunch", "urgent, abc-"));
        assert!(speaks_of("Это СРОЧНО", "срочно"));
        assert_eq!(plain("See\n https://example.com/x  now"), "See (a link) now");
    }

    #[test]
    fn what_is_called_out_and_when() {
        let folder = std::env::temp_dir().join(format!("mirror-nikki-notices-{}", std::process::id()));
        let (tell, news) = channel();
        let mut n = Notices::quiet(&folder, news);
        n.kept.apps = vec![Chosen { name: "Teams".into(), ..Default::default() }, Chosen { name: "Mail".into(), words: "urgent".into(), text: true }];
        let begun = Instant::now();
        let at = |s| begun + Duration::from_secs(s);
        let said = |n: &mut Notices, s, free| n.work(at(s), free).1.map(|c| c.said);

        tell.send(notice("Music", "A song", "")).unwrap();
        tell.send(notice("Mail", "Vera", "Lunch?")).unwrap();
        assert_eq!(said(&mut n, 0, true), None);
        assert_eq!(n.seen, ["Music"]);

        tell.send(notice("Mail", "Vera", "Urgent: the keys")).unwrap();
        assert_eq!(said(&mut n, 1, false), None, "not over something else");
        assert_eq!(said(&mut n, 2, true).unwrap(), "Mail, Vera: Urgent: the keys");

        for _ in 0..2 {
            tell.send(notice("teams", "Anna", "Are you coming?")).unwrap(); // passed on twice
        }
        let first = said(&mut n, 3, true).unwrap();
        assert!(first.contains("Anna") && first.contains("teams") && !first.contains("coming"), "{first}");
        for text in ["One", "Two", "Three"] {
            tell.send(notice("Teams", "Anna", text)).unwrap();
        }
        assert_eq!(said(&mut n, 10, true), None);
        assert_eq!(said(&mut n, 49, true).unwrap(), "3 more from Teams.");
        assert_eq!(said(&mut n, 200, true), None);
        assert!(n.over(at(200)) && !n.over(at(400)));

        tell.send(notice("Teams", "Anna", "Four")).unwrap();
        n.kept.apps.clear(); // chosen no more before it was said
        assert_eq!(said(&mut n, 300, true), None);
        assert!(!folder.exists(), "nothing of it is kept");
    }
}
