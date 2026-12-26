//! "Look" and "Colours" under More: which figure stands there, and what the panel looks like beside it.
use crate::figure::looks::{Kind, Looks};
use crate::Error;
use crate::figure::pictures::{PARTS, take_in};
use crate::figure::rig::Rigging;
use crate::chat::service::Wake;
use crate::panel::theme::{Look, THEMES, color, from, hex, look, match_to, number};
use egui::{Align, ColorImage, Label, Layout, Margin, Rect, RichText, ScrollArea, Sense, Stroke, TextEdit, Ui, pos2, vec2};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, Sender, channel};

const LARGEST: u64 = 60_000_000;
const THUMB: f32 = 44.0;

/// The colours of the panel: a ready-made theme by its name, or two of the user's own.
#[derive(Serialize, Deserialize, Default, Clone, PartialEq)]
#[serde(default)]
pub struct Colours {
    pub theme: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub background: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub accent: String,
}

impl Colours {
    fn own(back: u32, accent: u32) -> Self {
        Colours { theme: "own".into(), background: hex(back), accent: hex(accent) }
    }

    pub fn look(&self) -> Look {
        match (number(&self.background), number(&self.accent)) {
            (Some(back), Some(accent)) if self.theme == "own" => from(back, accent),
            _ => look(&self.theme),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Wanted {
    Picture(&'static str),
    Model,
}

/// A list of files to choose one from.
struct Chooser {
    wanted: Wanted,
    folder: PathBuf,
    typed: String,
    folders: Vec<String>,
    files: Vec<String>, // the newest first
    error: String,
}

impl Chooser {
    fn new(wanted: Wanted, folder: PathBuf) -> Self {
        let mut it = Chooser { wanted, folder: PathBuf::new(), typed: String::new(), folders: Vec::new(), files: Vec::new(), error: String::new() };
        it.go(folder);
        it
    }

    fn fits(&self, name: &str) -> bool {
        let name = name.to_lowercase();
        let ends: &[&str] = if self.wanted == Wanted::Model { &[".iki"] } else { &[".png", ".jpg", ".jpeg", ".webp"] };
        ends.iter().any(|e| name.ends_with(e))
    }

    fn go(&mut self, folder: PathBuf) {
        self.error.clear();
        let entries = match std::fs::read_dir(&folder) {
            Ok(entries) => entries,
            Err(err) => return self.error = format!("{}: {err}", folder.display()),
        };
        (self.folders, self.files) = Default::default();
        let mut files = Vec::new();
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Ok(meta) = std::fs::metadata(entry.path()) else { continue };
            if name.starts_with('.') {
                continue;
            } else if meta.is_dir() {
                self.folders.push(name);
            } else if self.fits(&name) {
                files.push((meta.modified().ok(), name));
            }
        }
        self.folders.sort_by_key(|f| f.to_lowercase());
        files.sort_by(|a, b| b.cmp(a));
        self.files = files.into_iter().map(|f| f.1).collect();
        self.typed = folder.display().to_string();
        self.folder = folder;
    }

    /// The file that was chosen, whether it is over without one, and whether it shows another folder now.
    fn show(&mut self, ui: &mut Ui, look: Look) -> (Option<PathBuf>, bool, bool) {
        let (mut chosen, mut over, mut to) = (None, false, None);
        egui::Frame::new().fill(color(look.input)).stroke(Stroke::new(1.0, color(look.accent))).inner_margin(Margin::same(8)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let typed = ui.add(TextEdit::singleline(&mut self.typed).desired_width(f32::INFINITY).margin(Margin::symmetric(8, 7)));
            if typed.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                let given = self.typed.trim();
                let path = given.strip_prefix("~/").map_or_else(|| PathBuf::from(given), |rest| crate::system::home().join(rest));
                if path.is_file() { chosen = Some(path) } else { to = Some(path) }
            }
            if !self.error.is_empty() {
                ui.add(small(&self.error, look.danger));
            }
            ScrollArea::vertical().id_salt("files").max_height(190.0).min_scrolled_height(190.0).auto_shrink([false, true]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.spacing_mut().button_padding = vec2(6.0, 5.0);
                let row = |ui: &mut Ui, text: String| {
                    ui.with_layout(Layout::top_down_justified(Align::Min), |ui| ui.add(egui::Button::new(text).frame_when_inactive(false).truncate())).inner.clicked()
                };
                if let Some(above) = self.folder.parent() && row(ui, "↑ Up".into()) {
                    to = Some(above.into());
                }
                for name in &self.folders {
                    if row(ui, format!("{name}/")) {
                        to = Some(self.folder.join(name));
                    }
                }
                for name in &self.files {
                    if row(ui, name.clone()) {
                        chosen = Some(self.folder.join(name));
                    }
                }
                if self.files.is_empty() {
                    ui.add(small(if self.wanted == Wanted::Model { "No .iki models here." } else { "No pictures here." }, look.muted));
                }
            });
            over = ui.button("Cancel").clicked();
        });
        let went = to.map(|to| self.go(to)).is_some();
        (chosen, over, went)
    }
}

/// Where pictures are: the desktop's own folder for them, whatever its language calls it.
fn first_folder() -> PathBuf {
    let config = std::env::var_os("XDG_CONFIG_HOME").map_or_else(|| crate::system::home().join(".config"), PathBuf::from);
    let dirs = std::fs::read_to_string(config.join("user-dirs.dirs")).unwrap_or_default();
    let named = dirs.lines().find_map(|l| l.strip_prefix("XDG_PICTURES_DIR=")).map(|v| PathBuf::from(v.trim_matches('"').replace("$HOME", &crate::system::home().display().to_string())));
    [named, Some(crate::system::home().join("Pictures")), Some(crate::system::home().join("Downloads")), Some(crate::system::home())].into_iter().flatten().find(|d| d.is_dir()).unwrap_or("/".into())
}

fn small(text: &str, tone: [f32; 3]) -> Label {
    Label::new(RichText::new(text).small().color(color(tone))).wrap()
}

enum News {
    Picture(&'static str, Result<(Vec<u8>, String), String>),
    Model(Result<String, String>),
    Thumbs(u64, Vec<(&'static str, Arc<ColorImage>)>),
    Step(String),
    Rigged(u64, Result<(Option<String>, String), String>),
}

pub struct Dress {
    pub looks: Looks,
    folder: PathBuf,
    wake: Wake,
    tell: Sender<News>,
    news: Receiver<News>,
    chooser: Option<Chooser>,
    last: Option<PathBuf>, // the folder something was chosen from
    leave: bool, // not to take plain backgrounds out
    busy: bool,
    said: Option<(bool, String)>,
    thumbs: (Option<u64>, Vec<(&'static str, Arc<ColorImage>)>),
    sure: Option<&'static str>, // what waits for a second word
    opened: bool, // something has opened that should be brought into view
    rigging: Option<(Arc<AtomicBool>, String)>,
    told: String, // how the last rigging ended
    pub path: Option<String>, // for tests: where the programs for rigging are
    cut: Option<f64>, // while it is being dragged
    unsaved: bool,
}

impl Dress {
    pub fn new(folder: &Path, wake: Wake) -> Self {
        let (tell, news) = channel();
        Dress { looks: Looks::new(folder.join("look")), folder: folder.into(), wake, tell, news, chooser: None, last: None, leave: false, busy: false, said: None, thumbs: (None, Vec::new()), sure: None, opened: false, rigging: None, told: String::new(), path: None, cut: None, unsaved: false }
    }

    fn start(&self, job: impl FnOnce() -> News + Send + 'static) {
        let (tell, wake) = (self.tell.clone(), self.wake.clone());
        std::thread::spawn(move || {
            let _ = tell.send(job());
            wake();
        });
    }

    /// Says how it went.
    fn tell(&mut self, done: Result<String, Error>) {
        self.said = match done {
            Ok(text) if text.is_empty() => None,
            Ok(text) => Some((true, text)),
            Err(err) => Some((false, err.to_string())),
        };
    }

    /// For when the look that was chosen cannot be drawn.
    pub fn failed(&mut self, err: &Error) {
        self.said = Some((false, format!("This look cannot be shown, so Nikki stands in: {err}")));
    }

    /// Goes on with what arrived; whether there is something new to see.
    pub fn work(&mut self) -> bool {
        let mut new = false;
        while let Ok(news) = self.news.try_recv() {
            new = true;
            match news {
                News::Picture(part, done) => {
                    self.busy = false;
                    let done = done.map_err(Error::from).and_then(|(png, note)| Ok([self.looks.save_picture(part, &png)?, note].join(" ").trim().to_string()));
                    self.tell(done);
                }
                News::Model(done) => {
                    self.busy = false;
                    let done = done.map_err(Error::from).and_then(|text| self.looks.save_model(&text, false)).map(|()| String::new());
                    self.tell(done);
                }
                News::Thumbs(stamp, all) => self.thumbs = (Some(stamp), all),
                News::Step(step) => {
                    if let Some(rigging) = &mut self.rigging {
                        rigging.1 = step;
                    }
                }
                News::Rigged(stamp, done) => {
                    self.rigging = None;
                    self.told = match done {
                        Err(why) if why == "Stopped." => "Stopped. Nothing was changed.".into(),
                        Err(why) => format!("That did not work: {why}"),
                        Ok((None, report)) => format!("No model was made. {report}"),
                        Ok((Some(_), _)) if stamp != self.looks.stamp => "The look was changed meanwhile, so it was left as it is. The model is in the folder rigging/work/iki-char of the app's data.".into(),
                        Ok((Some(text), report)) => match self.looks.save_model(&text, true) {
                            Ok(()) => format!("This is the moving one. If you like the pictures better, go back to them. {report}"),
                            Err(err) => err.to_string(),
                        },
                    };
                }
            }
        }
        new
    }

    fn chosen(&mut self, wanted: Wanted, file: PathBuf) {
        self.last = file.parent().map(PathBuf::from);
        self.busy = true;
        self.said = None;
        let cut = !self.leave;
        self.start(move || {
            let read = || -> Result<Vec<u8>, Error> {
                if std::fs::metadata(&file)?.len() > LARGEST {
                    return Err("That file is too large.".into());
                }
                Ok(std::fs::read(&file)?)
            };
            match wanted {
                Wanted::Picture(part) => News::Picture(part, read().and_then(|data| take_in(&data, cut)).map_err(|e| e.to_string())),
                Wanted::Model => News::Model(read().and_then(|data| Ok(String::from_utf8(data)?)).map_err(|_| "That is not an .iki model.".into())),
            }
        });
    }

    fn rig(&mut self, model: &str) {
        let stop = Arc::new(AtomicBool::new(false));
        self.rigging = Some((stop.clone(), "Starting…".into()));
        self.told.clear();
        let rigging = Rigging { folder: self.folder.join("rigging"), picture: self.looks.picture("idle"), model: model.into(), path: self.path.clone() };
        let (stamp, tell, wake) = (self.looks.stamp, self.tell.clone(), self.wake.clone());
        self.start(move || News::Rigged(stamp, rigging.run(&stop, &|step| {
            let _ = tell.send(News::Step(step.into()));
            wake();
        }).map_err(|e| e.to_string())));
    }

    /// `model` is the one Claude Code is set to, if any.
    pub fn show(&mut self, ui: &mut Ui, look: Look, model: &str) {
        let kind = self.looks.kind();
        ui.add(small(match kind {
            Kind::Nikki => "This is Nikki, who comes with the app. Choose a main picture, or a rigged model, for another look.",
            Kind::Pictures => "Made of your pictures.",
            Kind::Model => "A rigged model.",
            Kind::Given => "The file named when the app was started, for this time only. What you choose here stays.",
        }, look.muted));
        if self.thumbs.0 != Some(self.looks.stamp) && self.looks.has("idle") {
            self.thumbs.0 = Some(self.looks.stamp); // asked for once
            let (stamp, files) = (self.looks.stamp, PARTS.iter().filter(|p| self.looks.has(p.0)).map(|p| (p.0, self.looks.picture(p.0))).collect::<Vec<_>>());
            self.start(move || News::Thumbs(stamp, files.into_iter().filter_map(|(part, file)| Some((part, Arc::new(thumb(&file)?)))).collect()));
        }
        for (part, name, about) in PARTS {
            self.row(ui, look, part, name, about, kind);
        }
        ui.horizontal(|ui| {
            if crate::modules::tick(ui, !self.leave, false, &look).clicked() {
                self.leave = !self.leave;
            }
            ui.add(small("Take a plain background out of new pictures", look.text));
        });
        let choosing = self.chooser.as_ref().is_some_and(|c| c.wanted == Wanted::Model);
        ui.horizontal_wrapped(|ui| {
            if ui.button("Rigged model…").clicked() {
                self.open(Wanted::Model);
            }
            if kind == Kind::Model && self.looks.has("idle") && ui.button("Back to the pictures").clicked() {
                let done = self.looks.drop_model().map(|()| String::new());
                self.tell(done);
            }
            if kind != Kind::Nikki && ui.button("Back to Nikki").clicked() {
                (self.sure, self.opened) = (Some("reset"), true);
            }
        });
        if choosing {
            self.choose(ui, look);
        }
        if self.sure == Some("reset") {
            self.ask(ui, look, "Go back to Nikki? Your pictures and model are taken out of the app; the files you chose them from stay.", "Go back", |me| {
                let done = me.looks.reset().map(|()| String::new());
                me.tell(done);
            });
        }
        if self.busy {
            ui.add(small("One moment…", look.muted));
        }
        if let Some((fine, text)) = &self.said {
            ui.add(small(text, if *fine { look.text } else { look.danger }));
        }
        if matches!(kind, Kind::Pictures | Kind::Model) {
            let mut share = self.cut.unwrap_or(self.looks.hidden() * 100.0);
            let given = ui.horizontal(|ui| {
                ui.label("Hide from below");
                ui.add(egui::Slider::new(&mut share, 0.0..=60.0).suffix("%").fixed_decimals(0))
            }).inner;
            if given.changed() {
                self.cut = Some(share);
            }
            if !given.dragged() && !given.has_focus() | given.changed() && let Some(share) = self.cut.take() {
                let done = self.looks.cut(share.round() / 100.0).map(|()| String::new());
                self.tell(done);
            }
        }
        self.rig_part(ui, look, kind, model);
    }

    fn rig_part(&mut self, ui: &mut Ui, look: Look, kind: Kind, model: &str) {
        if let Some((stop, step)) = &self.rigging {
            ui.horizontal(|ui| {
                if ui.button("Stop").clicked() {
                    stop.store(true, Relaxed);
                }
                ui.label(RichText::new(format!("Rigging: {step}")).color(color(look.muted)));
            });
        } else if self.looks.has("idle") && kind != Kind::Given {
            if ui.button(if kind == Kind::Model { "Rig the picture again" } else { "Rig this picture" }).clicked() {
                (self.sure, self.opened) = (Some("rig"), true);
            }
            if self.sure == Some("rig") {
                let model = model.to_string();
                self.ask(ui, look, "Claude Code makes the main picture move. It works by itself, often for half an hour, and uses your Claude plan; leave the app open meanwhile. It needs Node.js and a browser like Chrome. The first time, it also downloads Iki's rigging tools from npm, about 55 MB. The picture goes to Anthropic. It works in a folder of its own and can run no commands. Your pictures stay, so you can go back.", "Start", move |me| me.rig(&model));
            }
        }
        if !self.told.is_empty() {
            ui.add(small(&self.told, look.text));
        }
    }

    fn row(&mut self, ui: &mut Ui, look: Look, part: &'static str, name: &str, about: &str, kind: Kind) {
        let own = kind == Kind::Pictures && self.looks.has(part);
        ui.horizontal_top(|ui| {
            let (place, _) = ui.allocate_exact_size(vec2(THUMB, THUMB), Sense::hover());
            ui.painter().rect(place, 0.0, color(look.input), Stroke::new(1.0, color(look.line)), egui::StrokeKind::Inside);
            if let (true, Some(image)) = (own, self.thumbs.1.iter().find(|t| t.0 == part).map(|t| &t.1)) {
                // Kept with the panel's own memory: another panel needs its own.
                let id = egui::Id::new(("thumb", part));
                picture(ui, id, Arc::as_ptr(image) as usize, place.shrink(2.0), || image.clone());
            }
            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                if ui.add_enabled(!self.busy && (part == "idle" || kind == Kind::Pictures), egui::Button::new("Choose…")).clicked() {
                    self.open(Wanted::Picture(part));
                }
                if own && part != "idle" && ui.button("×").on_hover_text("Remove").clicked() {
                    let done = self.looks.remove_picture(part).map(|()| String::new());
                    self.tell(done);
                }
                ui.with_layout(Layout::top_down(Align::Min), |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.label(name);
                    ui.add(small(about, look.muted));
                });
            });
        });
        if self.chooser.as_ref().is_some_and(|c| c.wanted == Wanted::Picture(part)) {
            self.choose(ui, look);
        }
    }

    fn open(&mut self, wanted: Wanted) {
        self.said = None;
        self.opened = true;
        self.chooser = Some(Chooser::new(wanted, self.last.clone().unwrap_or_else(first_folder)));
    }

    fn choose(&mut self, ui: &mut Ui, look: Look) {
        let Some(mut chooser) = self.chooser.take() else { return };
        let top = ui.cursor().min;
        let given = chooser.show(ui, look);
        self.reveal(ui, top);
        match given {
            (Some(file), ..) => self.chosen(chooser.wanted, file),
            (None, true, _) => {}
            (.., went) => {
                self.opened |= went; // it may be longer than the last one
                self.chooser = Some(chooser);
            }
        }
    }

    /// Scrolls to what has just opened, from `top` to where the page is now.
    fn reveal(&mut self, ui: &mut Ui, top: egui::Pos2) {
        if std::mem::take(&mut self.opened) {
            ui.scroll_to_rect(Rect::from_min_max(top, pos2(ui.max_rect().max.x, ui.cursor().min.y)), None);
            ui.ctx().request_repaint();
        }
    }

    fn ask(&mut self, ui: &mut Ui, look: Look, words: &str, yes: &str, act: impl FnOnce(&mut Self)) {
        let top = ui.cursor().min;
        egui::Frame::new().fill(color(look.input)).stroke(Stroke::new(1.0, color(look.accent))).inner_margin(Margin::same(10)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(small(words, look.text));
            ui.horizontal(|ui| {
                if ui.add(egui::Button::new(RichText::new(yes).color(color(look.on_accent))).fill(color(look.accent))).clicked() {
                    self.sure = None;
                    act(self);
                }
                if ui.button("No").clicked() {
                    self.sure = None;
                }
            });
        });
        self.reveal(ui, top);
    }

    /// Whether they are to be kept now.
    pub fn colours(&mut self, ui: &mut Ui, colours: &mut Colours) -> bool {
        let before = colours.clone();
        let look = colours.look();
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(10.0, 10.0);
            for (at, (name, title, back, accent)) in THEMES.into_iter().enumerate() {
                let its = from(back, accent);
                let given = ui.add(egui::Button::new(RichText::new(title).color(color(its.text))).fill(color(its.panel)).stroke(Stroke::new(2.0, color(its.accent))));
                if colours.theme == name || at == 0 && colours.theme != "own" && THEMES.iter().all(|t| t.0 != colours.theme) {
                    ui.painter().rect_stroke(given.rect.expand(2.0), 0.0, Stroke::new(2.0, color(look.text)), egui::StrokeKind::Outside);
                }
                if given.clicked() {
                    *colours = Colours { theme: name.into(), ..Default::default() };
                }
            }
        });
        let bytes = |c: [f32; 3]| c.map(|v| v.round() as u8);
        let (mut back, mut accent) = (bytes(look.panel), bytes(look.accent));
        ui.horizontal(|ui| {
            ui.spacing_mut().interact_size = vec2(44.0, 26.0);
            ui.label("Your own:");
            let edged = |ui: &Ui, given: egui::Response| {
                ui.painter().rect_stroke(given.rect, 0.0, Stroke::new(1.0, color(look.muted)), egui::StrokeKind::Outside); // one is as the panel
                given.changed()
            };
            let given = ui.color_edit_button_srgb(&mut back);
            let one = edged(ui, given);
            ui.label("Background");
            let given = ui.color_edit_button_srgb(&mut accent);
            let other = edged(ui, given);
            ui.label("Accent");
            if one || other {
                let whole = |[r, g, b]: [u8; 3]| (r as u32) << 16 | (g as u32) << 8 | b as u32;
                *colours = Colours::own(whole(back), whole(accent));
            }
        });
        ui.horizontal(|ui| {
            ui.label("Match the figure:");
            for (title, dark) in [("Light", false), ("Dark", true)] {
                if ui.button(title).clicked() {
                    match self.looks.sample(128) {
                        Ok((.., pixels)) => {
                            let (back, accent) = match_to(&pixels, dark);
                            *colours = Colours::own(back, accent);
                        }
                        Err(err) => self.tell(Err(err)),
                    }
                }
            }
        });
        if *colours != before {
            self.unsaved = true;
            ui.ctx().request_repaint(); // what is above was drawn in the old ones
        }
        !ui.input(|i| i.pointer.any_down()) && std::mem::take(&mut self.unsaved)
    }
}

impl Drop for Dress {
    fn drop(&mut self) {
        if let Some((stop, _)) = &self.rigging {
            stop.store(true, Relaxed);
        }
    }
}

/// Draws a picture as large as fits. It is made only if the one drawn under that id last had another mark.
pub fn picture(ui: &Ui, id: egui::Id, mark: usize, place: Rect, make: impl FnOnce() -> Arc<ColorImage>) {
    let kept = ui.data(|d| d.get_temp::<(usize, egui::TextureHandle)>(id)).filter(|k| k.0 == mark);
    let (_, texture) = kept.unwrap_or_else(|| {
        let new = (mark, ui.ctx().load_texture("picture", make(), Default::default()));
        ui.data_mut(|d| d.insert_temp(id, new.clone()));
        new
    });
    let size = texture.size_vec2();
    let fit = Rect::from_center_size(place.center(), size * (place.size() / size).min_elem());
    ui.painter().image(texture.id(), fit, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), egui::Color32::WHITE);
}

fn thumb(file: &Path) -> Option<ColorImage> {
    let small = image::open(file).ok()?.thumbnail(88, 88).into_rgba8();
    Some(ColorImage::from_rgba_unmultiplied([small.width() as usize, small.height() as usize], &small))
}
