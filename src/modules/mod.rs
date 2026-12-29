//! Modules written in Lua. Each has a Lua of its own, with no way to files, programs or the network but what `app` gives.
pub mod faces;
pub mod pings;
pub mod program;
pub mod scripts;
pub mod wardrobe;

use crate::modules::program::Trigger;
use crate::modules::scripts::{Change, Scripts};
use crate::modules::wardrobe::Wardrobe;
use crate::chat::turn::{Done, Undo};
use crate::music::{self, Music};
use crate::Error;
use crate::panel::theme::{Look, chevron, color};
use egui::{Align, Id, Key, Layout, Margin, RichText, Sense, Stroke, TextEdit, Ui, pos2, vec2};
use mlua::{Function, HookTriggers, Lua, LuaOptions, LuaSerdeExt, MultiValue, StdLib, Table, UserData, UserDataMethods, Value, VmState};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const TIME: Duration = Duration::from_secs(1); // for one call into a module; the window waits for it
const MEMORY: usize = 64 << 20;
const FILE: usize = 8 << 20;
const CATCH: &str = r#"local sentence, catch, type, pack, unpack = ..., pcall, type, table.pack, table.unpack
function pcall(...)
  local all = pack(catch(...))
  if not all[1] and type(all[2]) == "userdata" then all[2] = sentence(all[2]) end
  return unpack(all, 1, all.n)
end"#;

const BUILT_IN: [(&str, &str, &str); 6] = [
    ("tasks", include_str!("../../modules/tasks/extra.json"), include_str!("../../modules/tasks/module.lua")),
    ("schedule", include_str!("../../modules/schedule/extra.json"), include_str!("../../modules/schedule/module.lua")),
    (pings::ID, include_str!("../../modules/pings/extra.json"), include_str!("../../modules/pings/module.lua")),
    (wardrobe::ID, include_str!("../../modules/wardrobe/extra.json"), include_str!("../../modules/wardrobe/module.lua")),
    (music::ID, include_str!("../../modules/music/extra.json"), include_str!("../../modules/music/module.lua")),
    (faces::ID, include_str!("../../modules/expressions/extra.json"), include_str!("../../modules/expressions/module.lua")),
];
/// Names that are taken by the app itself.
const PARTS: [&str; 8] = ["llm", "chat", "history", "voice", "listening", crate::notices::ID, crate::wake::ID, "more"];
pub const GUIDE: &str = include_str!("../../modules/README.md");
const TEMPLATE: [(&str, &str); 2] = [("extra.json", include_str!("../../modules/_template/extra.json")), ("module.lua", include_str!("../../modules/_template/module.lua"))];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct About {
    title: String,
    about: String,
    #[serde(default)]
    rules: String,
    #[serde(default)]
    icon: Vec<[f32; 4]>,
    #[serde(default)]
    command: Vec<String>, // it is a program, and no module.lua
    #[serde(default)]
    env: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    asked: bool, // it is given the user's own words with every call
    #[serde(default)]
    settings: Vec<Setting>,
}

/// Something a program wants set by the user; it finds that in its environment.
#[derive(Deserialize, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Setting {
    pub name: String, // of the variable
    pub title: String,
    #[serde(default)]
    pub hint: String,
    #[serde(default)]
    pub kind: Kind,
    #[serde(default)]
    pub options: Vec<String>, // to choose from; the first is the usual one
}

#[derive(Deserialize, Clone, Copy, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    Text,
    Lines,
    Secret,
    Choice,
}

/// What is known of a module before any of it runs.
#[derive(Clone)]
pub struct Card {
    pub id: String,
    pub title: String,
    pub about: String,
    pub rules: String,
    pub icon: Vec<[f32; 4]>, // lines on a field of 24 by 24
    pub needs: Option<&'static str>, // is nothing without this one
    pub own: bool,           // the user's, not one that came with the app
    pub mark: String,        // changes with its files
    source: String,
    pub command: Vec<String>, // of a program; empty for one in Lua
    pub env: Vec<(String, String)>,
    pub folder: PathBuf,
    pub asked: bool,
    pub settings: Vec<Setting>,
}

impl Card {
    /// A part of the app itself that is a choice like the modules.
    pub fn part(id: &str, title: &str, about: &str, needs: Option<&'static str>, icon: &[[f32; 4]]) -> Self {
        let [id, title, about] = [id, title, about].map(String::from);
        Card { id, title, about, rules: String::new(), icon: icon.into(), needs, own: false, mark: String::new(), source: String::new(), command: Vec::new(), env: Vec::new(), folder: PathBuf::new(), asked: false, settings: Vec::new() }
    }

    fn new(id: &str, about: &str, source: String, own: bool) -> Result<Self, Error> {
        let mark = Sha256::new().chain_update(about).chain_update([0]).chain_update(&source).finalize();
        let mark = mark.iter().map(|b| format!("{b:02x}")).collect();
        let a: About = serde_json::from_str(about).map_err(|e| format!("extra.json: {e}"))?;
        if !a.command.is_empty() {
            return Err("extra.json: a module has either a command or a module.lua".into());
        }
        if a.title.trim().is_empty() || a.title.chars().count() > 24 {
            return Err("extra.json: title needs 1 to 24 letters".into());
        }
        Ok(Card { id: id.into(), title: a.title, about: a.about, rules: a.rules, icon: a.icon, needs: None, own, mark, source, command: Vec::new(), env: Vec::new(), folder: PathBuf::new(), asked: false, settings: if own { Vec::new() } else { a.settings } })
    }

    pub fn read(folder: &Path) -> Result<Self, Error> {
        let id = folder.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        if !named_well(id) {
            return Err("its name must be small letters, digits and dashes, 24 at most".into());
        }
        let file = |name: &str| -> Result<String, Error> {
            let path = folder.join(name);
            if std::fs::metadata(&path).map_err(|e| format!("{name}: {e}"))?.len() > FILE as u64 {
                return Err(format!("{name} is too large").into());
            }
            Ok(std::fs::read_to_string(path).map_err(|e| format!("{name}: {e}"))?)
        };
        let about = file("extra.json")?;
        if folder.join("module.lua").exists() {
            return Card::new(id, &about, file("module.lua")?, true);
        }
        let a: About = serde_json::from_str(&about).map_err(|e| format!("extra.json: {e}"))?;
        if a.command.first().is_none_or(|c| c.is_empty()) {
            return Err("it has no module.lua, and extra.json has no command".into());
        }
        if a.title.trim().is_empty() || a.title.chars().count() > 40 {
            return Err("extra.json: title needs 1 to 40 letters".into());
        }
        if let Some(s) = a.settings.iter().find(|s| s.title.is_empty() || !s.name.starts_with(|c: char| c.is_ascii_uppercase()) || !s.name.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')) {
            return Err(format!("extra.json: the setting \"{}\" needs a title, and a name of capitals, digits and _", s.name).into());
        }
        Ok(Card { id: id.into(), title: a.title, about: a.about, rules: a.rules, icon: a.icon, needs: Some("chat"), own: true, mark: fingerprint(folder)?, source: String::new(), command: a.command, env: a.env.into_iter().collect(), folder: folder.canonicalize()?, asked: a.asked, settings: a.settings })
    }

    /// What the user has set for it under that name.
    pub fn set(&self, name: &str) -> &str {
        self.env.iter().rfind(|e| e.0 == name).map_or("", |e| &e.1)
    }

    pub fn is_program(&self) -> bool {
        !self.command.is_empty()
    }
}

/// Changes with any file of a program's folder but those in data/, which it writes itself. A link must stay inside.
pub fn fingerprint(folder: &Path) -> Result<String, Error> {
    type Known = std::collections::HashMap<PathBuf, (String, String)>;
    static KNOWN: std::sync::LazyLock<std::sync::Mutex<Known>> = std::sync::LazyLock::new(Default::default);
    let root = folder.canonicalize()?;
    let hex = |h: Sha256| h.finalize().iter().map(|b| format!("{b:02x}")).collect::<String>();
    let (mut files, mut dirs, mut size) = (Vec::new(), vec![root.clone()], 0);
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir)? {
            let path = entry?.path();
            if path == root.join("data") || path.ends_with(".DS_Store") { // the second: from a Mac's Finder, by looking
                continue;
            }
            let meta = std::fs::symlink_metadata(&path)?;
            let name = || path.strip_prefix(&root).unwrap_or(&path).display().to_string();
            if meta.is_symlink() {
                let to = path.canonicalize().map_err(|e| format!("{}: {e}", name()))?;
                if !to.starts_with(&root) || to.starts_with(root.join("data")) {
                    return Err(format!("the link {} leads out of the folder", name()).into());
                }
            } else if meta.is_dir() {
                dirs.push(path);
                continue;
            } else if !meta.is_file() {
                return Err(format!("{} is not an ordinary file", name()).into());
            }
            size += meta.len();
            files.push((path, meta));
            if files.len() > 20_000 || size > 300 << 20 {
                return Err("it has more than 20,000 files or 300 MB. Put what it needs elsewhere, and only its start here".into());
            }
        }
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    // Their contents are only read again when something about them is new.
    let mut quick = Sha256::new();
    for (path, m) in &files {
        quick.update(serde_json::to_vec(&(path, crate::system::mark(m)))?);
    }
    let quick = hex(quick);
    if let Some(known) = KNOWN.lock().unwrap().get(&root).filter(|k| k.0 == quick) {
        return Ok(known.1.clone());
    }
    let mut whole = Sha256::new();
    for (path, meta) in &files {
        let mut one = Sha256::new();
        if meta.is_symlink() {
            one.update(std::fs::read_link(path)?.as_os_str().as_encoded_bytes());
        } else {
            let (mut file, mut some) = (std::fs::File::open(path)?, [0; 65536]);
            while let n @ 1.. = std::io::Read::read(&mut file, &mut some)? {
                one.update(&some[..n]);
            }
        }
        whole.update(serde_json::to_vec(&(path.strip_prefix(&root)?, meta.is_symlink(), hex(one)))?);
    }
    let mark = hex(whole);
    KNOWN.lock().unwrap().insert(root, (quick, mark.clone()));
    Ok(mark)
}

/// A folder for an MCP server that is installed already, or that npx or uvx fetches.
pub fn create_program(folder: &Path, title: &str, command: Vec<String>) -> Result<PathBuf, Error> {
    let words: String = title.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let id: String = words.split('-').filter(|w| !w.is_empty()).collect::<Vec<_>>().join("-").chars().take(24).collect();
    if !named_well(&id) || PARTS.contains(&id.as_str()) || BUILT_IN.iter().any(|b| b.0 == id) || title.chars().count() > 40 {
        return Err("Give it a name of its own, 40 letters at most.".into());
    }
    if command.first().is_none_or(|c| c.is_empty()) {
        return Err("Write the command that starts it.".into());
    }
    std::fs::create_dir_all(folder)?;
    std::fs::write(folder.join("README.md"), GUIDE)?;
    let new = folder.join(&id);
    std::fs::create_dir(&new).map_err(|e| format!("{id}: {e}"))?;
    let about = serde_json::json!({"title": title.trim(), "about": format!("Runs: {}", command.join(" ")), "command": command});
    write_whole(&new.join("extra.json"), &serde_json::to_string_pretty(&about)?)?;
    Ok(new)
}

/// The words of a command line; quotes keep blanks, and nothing else has a meaning.
pub fn words(line: &str) -> Result<Vec<String>, Error> {
    let (mut all, mut word, mut within) = (Vec::new(), None::<String>, None);
    for c in line.chars() {
        match within {
            Some(q) if c == q => within = None,
            None if c == '"' || c == '\'' => {
                within = Some(c);
                word.get_or_insert_default();
            }
            None if c.is_whitespace() => all.extend(word.take()),
            _ => word.get_or_insert_default().push(c),
        }
    }
    if within.is_some() {
        return Err("A quote is not closed.".into());
    }
    all.extend(word);
    Ok(all)
}

fn named_well(id: &str) -> bool {
    (1..=24).contains(&id.len()) && !id.starts_with('-') && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Every module there is, the app's own first; and what is wrong with the folders that are none.
pub fn find(folder: &Path) -> (Vec<Card>, Vec<(String, String)>) {
    let mut cards: Vec<Card> = BUILT_IN.iter().filter(|b| b.0 != music::ID || music::HERE).map(|(id, about, source)| Card::new(id, about, source.to_string(), false).expect("a module of our own")).collect();
    let mut wrong = Vec::new();
    let mut folders: Vec<PathBuf> = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    folders.sort();
    for path in folders {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let kept_only = || std::fs::read_dir(&path).is_ok_and(|all| all.flatten().all(|e| e.file_name() == "data")); // what a module that is gone has left
        if name.starts_with(['_', '.']) || kept_only() {
            continue;
        }
        match Card::read(&path) {
            Ok(card) if cards.iter().any(|c| c.id == card.id) || PARTS.contains(&card.id.as_str()) => wrong.push((name, "the app has a module of this name already".into())),
            Ok(card) => cards.push(card),
            Err(err) => wrong.push((name, err.to_string())),
        }
    }
    (cards, wrong)
}

/// A new module to start from.
pub fn create(folder: &Path, id: &str) -> Result<PathBuf, Error> {
    if !named_well(id) || PARTS.contains(&id) || BUILT_IN.iter().any(|b| b.0 == id) {
        return Err(format!("{id} cannot be its name: small letters, digits and dashes, 24 at most, and not one the app has").into());
    }
    std::fs::create_dir_all(folder)?;
    std::fs::write(folder.join("README.md"), GUIDE)?;
    let new = folder.join(id);
    std::fs::create_dir(&new).map_err(|e| format!("{}: {e}", new.display()))?;
    for (name, text) in TEMPLATE {
        std::fs::write(new.join(name), text)?;
    }
    Ok(new)
}

/// Where a module keeps its things.
pub enum Store {
    Memory(RefCell<Option<String>>), // to try one out
    File(PathBuf),
}

impl Store {
    pub fn read(&self) -> Result<Option<serde_json::Value>, Error> {
        let path = match self {
            Store::Memory(text) => return Ok(text.borrow().as_ref().map(|t| serde_json::from_str(t)).transpose()?),
            Store::File(path) => path,
        };
        let text = match std::fs::read(path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(format!("{}: {e}", path.display()).into()), // never as if there were nothing
        };
        if let Ok(value) = serde_json::from_slice(&text) {
            return Ok(Some(value));
        }
        let aside = path.with_extension(format!("damaged-{}", since_1970().as_secs()));
        std::fs::rename(path, &aside)?;
        eprintln!("mirror-nikki: {} was damaged and is now {}", path.display(), aside.display());
        Ok(None)
    }

    pub fn write(&self, value: &serde_json::Value) -> Result<(), Error> {
        let text = serde_json::to_string_pretty(value)?;
        if text.len() > FILE {
            return Err("that is too much to keep".into());
        }
        match self {
            Store::Memory(kept) => *kept.borrow_mut() = Some(text),
            Store::File(path) => write_whole(path, &text)?,
        }
        Ok(())
    }
}

/// Writes a file so that it is the old one or the new one, never half of either.
pub fn write_whole(path: &Path, text: &str) -> Result<(), Error> {
    use std::io::Write;
    std::fs::create_dir_all(path.parent().unwrap())?;
    let new = path.with_extension("tmp");
    let mut file = std::fs::File::create(&new)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    Ok(std::fs::rename(new, path)?)
}

fn since_1970() -> Duration {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default() + Duration::from_secs(AHEAD.get())
}

/// Days since 1970 of a date, and back.
fn days_of(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let of_era = y.rem_euclid(400);
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    era * 146097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719468
}

fn date_of(days: i64) -> (i64, i64, i64) {
    let z = days + 719468;
    let of_era = z.rem_euclid(146097);
    let year = (of_era - of_era / 1460 + of_era / 36524 - of_era / 146096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let m = (5 * of_year + 2) / 153;
    let month = if m < 10 { m + 3 } else { m - 9 };
    (year + z.div_euclid(146097) * 400 + (month <= 2) as i64, month, of_year - (153 * m + 2) / 5 + 1)
}

thread_local! {
    static AHEAD: Cell<u64> = const { Cell::new(0) }; // seconds
    static ON: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static READY: RefCell<(Vec<Trigger>, bool)> = const { RefCell::new((Vec::new(), false)) };
}

/// For tests: lets time pass.
pub fn pass(seconds: u64) {
    AHEAD.set(AHEAD.get() + seconds);
}

/// Which modules are on, for the others to know.
pub fn are_on(ids: Vec<String>) {
    ON.set(ids);
}

/// What programs can start at a set time, and whether the assistant has anything that asks before it acts.
pub fn can_do(triggers: Vec<Trigger>, asks: bool) {
    READY.set((triggers, asks));
}

/// Seconds, for telling how long something is ago.
pub fn seconds() -> u64 {
    since_1970().as_secs()
}

fn clock() -> libc::tm {
    crate::system::local_time(since_1970().as_secs() as i64)
}

fn today() -> i64 {
    let local = clock();
    days_of(local.tm_year as i64 + 1900, local.tm_mon as i64 + 1, local.tm_mday as i64)
}

fn read_date(text: &str) -> Option<i64> {
    let parts: Vec<&str> = text.split('-').collect();
    let &[y, m, d] = parts.as_slice() else { return None };
    if (y.len(), m.len(), d.len()) != (4, 2, 2) || !text.bytes().all(|b| b.is_ascii_digit() || b == b'-') {
        return None;
    }
    let (y, m, d) = (y.parse().ok()?, m.parse().ok()?, d.parse().ok()?);
    let days = ((1..=12).contains(&m) && (1..=31).contains(&d)).then(|| days_of(y, m, d))?;
    (date_of(days) == (y, m, d)).then_some(days)
}

const WEEK: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

/// The time and the next two weeks, for a model: they are bad at working out weekdays.
pub fn calendar_text() -> String {
    let (local, first) = (clock(), today());
    let day = |d: i64| {
        let (y, m, n) = date_of(d);
        format!("{} {y:04}-{m:02}-{n:02}", WEEK[(d + 3).rem_euclid(7) as usize])
    };
    let days: Vec<String> = (0..15).map(|i| day(first + i) + ["  (today)", "  (tomorrow)"].get(i as usize).unwrap_or(&"")).collect();
    format!("Now: {} {:02}:{:02}\nCalendar:\n{}", day(first), local.tm_hour, local.tm_min, days.join("\n"))
}

/// The time of day here, for the user.
pub fn time_of_day() -> String {
    let local = clock();
    format!("{:02}:{:02}", local.tm_hour, local.tm_min)
}

/// The time in UTC.
pub fn now() -> String {
    let seconds = since_1970().as_secs() as i64;
    let ((y, m, d), s) = (date_of(seconds.div_euclid(86400)), seconds.rem_euclid(86400));
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", s / 3600, s / 60 % 60, s % 60)
}

thread_local! {
    static PAGES: RefCell<Vec<*mut Ui>> = const { RefCell::new(Vec::new()) }; // the innermost last
}

/// Runs a part of a page, drawn into `ui`.
fn within(ui: &mut Ui, part: impl FnOnce() -> mlua::Result<()>) -> mlua::Result<()> {
    struct Leave;
    impl Drop for Leave {
        fn drop(&mut self) {
            PAGES.with_borrow_mut(|p| p.pop());
        }
    }
    PAGES.with_borrow_mut(|p| p.push(ui));
    let _leave = Leave;
    part()
}

/// The place a page is drawing into now.
fn here<R>(draw: impl FnOnce(&mut Ui) -> R) -> mlua::Result<R> {
    let ui = PAGES.with_borrow(|p| p.last().copied()).ok_or_else(|| wrong("ui works only while the page is drawn"))?;
    // SAFETY: within() put it there from a &mut that it holds until it takes it away again. A part inside this one gets
    // a Ui of its own on top, so nothing reaches this one while `draw` has it.
    Ok(draw(unsafe { &mut *ui }))
}

fn wrong(text: impl std::fmt::Display) -> mlua::Error {
    mlua::Error::RuntimeError(text.to_string())
}

/// A box to tick, or a round mark.
pub fn tick(ui: &mut Ui, on: bool, round: bool, look: &Look) -> egui::Response {
    let (place, given) = ui.allocate_exact_size(vec2(15.0, 19.0), Sense::click());
    let middle = place.center();
    let edge = Stroke::new(1.3, color(if given.hovered() || given.has_focus() { look.text } else { look.muted }));
    let paint = ui.painter();
    let check = |size: f32, tone| {
        let at = |x: f32, y: f32| middle + vec2(x, y) * size;
        paint.line(vec![at(-1.0, 0.0), at(-0.3, 0.75), at(1.0, -0.8)], Stroke::new(1.8, color(tone)));
    };
    match (round, on) {
        (true, false) => drop(paint.circle_stroke(middle, 4.8, edge)),
        (true, true) => check(5.0, look.muted),
        (false, false) => drop(paint.rect(egui::Rect::from_center_size(middle, vec2(13.0, 13.0)), 2.0, color(look.input), edge, egui::StrokeKind::Inside)),
        (false, true) => {
            paint.rect_filled(egui::Rect::from_center_size(middle, vec2(13.0, 13.0)), 2.0, color(look.accent));
            check(3.8, look.on_accent);
        }
    }
    given.on_hover_cursor(egui::CursorIcon::PointingHand)
}

const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

/// A month to choose a day from. `chosen` is the day in the field, if it is one.
fn calendar(ui: &mut Ui, id: Id, chosen: Option<i64>, look: &Look) -> Option<i64> {
    let now = today();
    let (y, m, _) = date_of(chosen.unwrap_or(now));
    let mut month = ui.data(|d| d.get_temp::<i64>(id)).unwrap_or(y * 12 + m - 1); // counted from year 0
    let mut picked = None;
    let cell = vec2(32.0, 28.0);
    ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
    ui.spacing_mut().button_padding = vec2(0.0, 4.0);
    ui.horizontal(|ui| {
        if ui.add_sized(cell, egui::Button::new("<").frame(false)).clicked() {
            month -= 1;
        }
        let name = format!("{} {}", MONTHS[month.rem_euclid(12) as usize], month.div_euclid(12));
        ui.add_sized(vec2(cell.x * 5.0, cell.y), egui::Label::new(name));
        if ui.add_sized(cell, egui::Button::new(">").frame(false)).clicked() {
            month += 1;
        }
    });
    ui.horizontal(|ui| {
        for day in ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"] {
            ui.add_sized(vec2(cell.x, 18.0), egui::Label::new(RichText::new(day).small().color(color(look.muted))));
        }
    });
    let first = days_of(month.div_euclid(12), month.rem_euclid(12) + 1, 1);
    let next = days_of((month + 1).div_euclid(12), (month + 1).rem_euclid(12) + 1, 1);
    let monday = first - (first + 3).rem_euclid(7);
    for week in 0..6 {
        ui.horizontal(|ui| {
            for day in (0..7).map(|d| monday + week * 7 + d) {
                if day < first || day >= next {
                    ui.allocate_exact_size(cell, Sense::hover());
                    continue;
                }
                let on = chosen == Some(day);
                let text = RichText::new((day - first + 1).to_string()).color(color(if on { look.on_accent } else { look.text }));
                let button = egui::Button::new(text).fill(if on { color(look.accent) } else { egui::Color32::TRANSPARENT });
                let button = button.stroke(if day == now { Stroke::new(1.0, color(look.accent)) } else { Stroke::NONE });
                if ui.add_sized(cell, button).clicked() {
                    picked = Some(day);
                }
            }
        });
    }
    ui.data_mut(|d| if picked.is_some() { d.remove::<i64>(id) } else { d.insert_temp(id, month); });
    picked
}

/// What a page draws with.
struct Page {
    module: String,
    look: Rc<Cell<Look>>,
}

fn option<T: mlua::FromLua>(options: &Option<Table>, name: &str) -> mlua::Result<Option<T>> {
    options.as_ref().map_or(Ok(None), |o| o.get(name))
}

impl Page {
    fn toned(&self, text: String, options: &Option<Table>) -> mlua::Result<RichText> {
        let look = self.look.get();
        let mut text = RichText::new(text);
        match option::<String>(options, "tone")?.as_deref() {
            None => {}
            Some("muted") => text = text.color(color(look.muted)),
            Some("danger") => text = text.color(color(look.danger)),
            Some(other) => return Err(wrong(format!("there is no tone {other}; it is muted or danger"))),
        }
        if option(options, "small")?.unwrap_or(false) {
            text = text.small();
        }
        if option(options, "strike")?.unwrap_or(false) {
            text = text.strikethrough();
        }
        Ok(text)
    }
}

impl UserData for Page {
    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_method("title", |_, _, text: String| here(|ui| drop(ui.heading(text))));
        m.add_method("text", |_, page, (text, options): (String, Option<Table>)| {
            let text = page.toned(text, &options)?;
            here(|ui| drop(ui.add(egui::Label::new(text).wrap())))
        });
        m.add_method("space", |_, _, ()| here(|ui| ui.add_space(8.0)));
        m.add_method("button", |_, page, (label, options): (String, Option<Table>)| {
            let look = page.look.get();
            let text = page.toned(label, &options)?;
            let (main, plain) = (option(&options, "main")?.unwrap_or(false), option(&options, "plain")?.unwrap_or(false));
            let help: Option<String> = option(&options, "help")?;
            here(|ui| {
                if plain {
                    ui.spacing_mut().button_padding = vec2(6.0, 0.0);
                }
                let mut button = egui::Button::new(if main { text.color(color(look.on_accent)) } else { text });
                if main {
                    button = button.fill(color(look.accent));
                }
                let mut given = ui.add(if plain { button.frame(false) } else { button });
                if let Some(help) = help {
                    given = given.on_hover_text(help);
                }
                given.clicked()
            })
        });
        m.add_method("tick", |_, page, (on, label, options): (bool, Option<String>, Option<Table>)| {
            let look = page.look.get();
            let (round, help): (Option<bool>, Option<String>) = (option(&options, "round")?, option(&options, "help")?);
            here(|ui| {
                let mut given = tick(ui, on, round.unwrap_or(false), &look);
                if let Some(help) = help {
                    given = given.on_hover_text(help);
                }
                let named = label.is_some_and(|l| ui.add(egui::Label::new(l).sense(Sense::click())).clicked());
                on != (given.clicked() || named)
            })
        });
        m.add_method("copy", |_, _, (label, text): (String, String)| here(|ui| {
            if ui.button(label).clicked() {
                ui.ctx().copy_text(text);
            }
        }));
        m.add_method("line", |_, page, ()| {
            let look = page.look.get();
            here(|ui| {
                let (place, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
                ui.painter().hline(place.x_range(), place.center().y, Stroke::new(1.0, color(look.line)));
            })
        });
        m.add_method("day", |_, page, (key, value, options): (String, Option<String>, Option<Table>)| {
            let look = page.look.get();
            let hint = option::<String>(&options, "hint")?.unwrap_or_default();
            let width = option::<f32>(&options, "width")?.unwrap_or(180.0).max(80.0);
            let id = Id::new((&page.module, key));
            here(|ui| {
                let mut value = value.unwrap_or_default();
                let hint = RichText::new(hint).color(color(look.muted));
                let edit = TextEdit::singleline(&mut value).id(id).hint_text(hint).char_limit(40).margin(Margin { left: 8, right: 30, top: 9, bottom: 9 });
                let given = ui.add(edit.desired_width(width));
                let entered = given.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                let place = egui::Rect::from_min_max(pos2(given.rect.max.x - 30.0, given.rect.min.y), given.rect.max);
                let open = ui.interact(place, id.with("open"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
                let tone = Stroke::new(1.3, color(if open.hovered() { look.text } else { look.muted }));
                let sheet = egui::Rect::from_center_size(place.center(), vec2(13.0, 12.0));
                ui.painter().rect_stroke(sheet, 1.0, tone, egui::StrokeKind::Inside);
                ui.painter().hline(sheet.x_range(), sheet.min.y + 4.0, tone);
                for x in [3.5, 9.5] {
                    ui.painter().vline(sheet.min.x + x, sheet.min.y - 2.0..=sheet.min.y + 1.5, tone);
                }
                let popup = egui::Popup::from_toggle_button_response(&open).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
                if let Some(day) = popup.show(|ui| calendar(ui, id.with("month"), read_date(&value), &look)).and_then(|p| p.inner) {
                    let (y, m, d) = date_of(day);
                    value = format!("{y:04}-{m:02}-{d:02}");
                    egui::Popup::close_all(ui.ctx());
                    ui.memory_mut(|m| m.request_focus(id));
                }
                (value, entered)
            })
        });
        m.add_method("input", |_, page, (key, value, options): (String, Option<String>, Option<Table>)| {
            let (hint, lines, width): (Option<String>, Option<usize>, Option<f32>) = (option(&options, "hint")?, option(&options, "lines")?, option(&options, "width")?);
            let most = option::<usize>(&options, "most")?.unwrap_or(20_000);
            let id = Id::new((&page.module, key));
            here(|ui| {
                let mut value = value.unwrap_or_default();
                let lines = lines.unwrap_or(1).clamp(1, 20);
                let edit = if lines > 1 { TextEdit::multiline(&mut value).desired_rows(lines) } else { TextEdit::singleline(&mut value) };
                let hint = RichText::new(hint.unwrap_or_default()).color(color(page.look.get().muted));
                let edit = edit.id(id).hint_text(hint).char_limit(most).margin(Margin::symmetric(8, 9));
                let given = ui.add(edit.desired_width(width.unwrap_or(f32::INFINITY).max(20.0)));
                let entered = lines == 1 && given.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                (value, entered)
            })
        });
        m.add_method("choice", |_, page, (key, value, options, more): (String, String, Vec<Vec<String>>, Option<Table>)| {
            let wide = option::<f32>(&more, "width")?.unwrap_or(160.0);
            if options.iter().any(|o| o.len() != 2) {
                return Err(wrong("each choice must be {value, name}"));
            }
            here(|ui| {
                let mut value = value;
                let named = options.iter().find(|o| o[0] == value).map_or("Choose…", |o| o[1].as_str()).to_string();
                // It centres itself in a row by this height, not by its own.
                let usual = ui.spacing().interact_size.y;
                ui.spacing_mut().interact_size.y = ui.text_style_height(&egui::TextStyle::Button) + 2.0 * ui.spacing().button_padding.y;
                egui::ComboBox::from_id_salt((&page.module, key)).selected_text(named).width(wide).show_ui(ui, |ui| {
                    for one in &options {
                        ui.selectable_value(&mut value, one[0].clone(), RichText::new(&one[1]).color(color(page.look.get().text)));
                    }
                });
                ui.spacing_mut().interact_size.y = usual;
                value
            })
        });
        m.add_method("focus", |_, page, key: String| here(|ui| ui.memory_mut(|m| m.request_focus(Id::new((&page.module, key))))));
        m.add_method("row", |_, _, (left, right): (Function, Option<Function>)| {
            here(|ui| {
                let Some(right) = right else {
                    return ui.horizontal(|ui| within(ui, || left.call(()))).inner;
                };
                let part = |ui: &mut Ui, f: &Function| within(ui, || f.call(()));
                // The left is drawn first, or Tab would go to the right before it. So how wide the right is comes from
                // the time before.
                let id = ui.next_auto_id().with("right");
                let known = ui.data(|d| d.get_temp::<f32>(id)).unwrap_or(60.0);
                let wide = (ui.available_width() - known - ui.spacing().item_spacing.x).max(20.0);
                ui.horizontal_top(|ui| {
                    let layout = Layout::left_to_right(Align::TOP);
                    ui.allocate_ui_with_layout(egui::vec2(wide, 0.0), layout, |ui| {
                        ui.set_min_width(wide);
                        part(ui, &left)
                    }).inner?;
                    let given = ui.horizontal_top(|ui| part(ui, &right));
                    let now = given.response.rect.width();
                    if (now - known).abs() > 0.5 {
                        ui.data_mut(|d| d.insert_temp(id, now));
                        ui.ctx().request_repaint();
                    }
                    given.inner
                }).inner
            })?
        });
        m.add_method("column", |_, _, part: Function| here(|ui| ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            within(ui, || part.call(()))
        }).inner)?);
        m.add_method("card", |_, page, part: Function| {
            let look = page.look.get();
            here(|ui| {
                let frame = egui::Frame::new().fill(color(look.panel)).stroke(Stroke::new(1.0, color(look.line))).inner_margin(Margin::same(10));
                frame.show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    within(ui, || part.call(()))
                }).inner
            })?
        });
        m.add_method("scroll", |_, page, (key, height, part): (String, f32, Function)| {
            here(|ui| {
                let area = egui::ScrollArea::vertical().id_salt((&page.module, key)).max_height(height.clamp(60.0, 2000.0)).auto_shrink([false, true]);
                area.show(ui, |ui| within(ui, || part.call(()))).inner
            })?
        });
        m.add_method("fold", |_, page, (key, label, part, options): (String, String, Function, Option<Table>)| {
            let open = option(&options, "open")?.unwrap_or(false);
            here(|ui| {
                let header = egui::CollapsingHeader::new(label).id_salt((&page.module, key)).default_open(open).icon(chevron);
                header.show_unindented(ui, |ui| within(ui, || part.call(()))).body_returned.unwrap_or(Ok(()))
            })?
        });
    }
}

pub struct Tool {
    pub name: String,
    pub about: String,
    pub args: serde_json::Value,
    pub need: Vec<String>,
}

/// Something a module wants at this moment: said to the user, or asked of the assistant.
pub struct Due {
    pub id: i64,
    pub title: String,
    pub say: Option<String>,
    pub tell: Option<String>, // said as it is, not as a reminder
    pub ask: Option<String>,
    pub run: Option<(String, String)>, // what a program has ready, by the program's id and its name there
    pub free: bool, // the user has allowed it to act without asking
}

/// A module that is on.
pub struct Module {
    pub card: Card,
    lua: Lua,
    given: Table,
    page: Option<Function>,
    until: Rc<Cell<Option<Instant>>>,
    writes: Rc<Cell<u64>>,
    look: Rc<Cell<Look>>,
    pub error: Option<String>,
    pub scripts: Option<Rc<Scripts>>,
    pub wardrobe: Option<Rc<Wardrobe>>,
}

impl Module {
    pub fn start(card: Card, store: Store, look: Look) -> Result<Self, Error> {
        let libs = StdLib::TABLE | StdLib::STRING | StdLib::MATH | StdLib::UTF8;
        let lua = Lua::new_with(libs, LuaOptions::default())?;
        lua.set_memory_limit(MEMORY)?;
        let writes = Rc::new(Cell::new(0));
        let until = Rc::new(Cell::new(Some(Instant::now() + TIME)));
        watch(&lua, until.clone(), 10_000)?;
        let globals = lua.globals();
        for name in ["dofile", "loadfile", "load", "collectgarbage"] {
            globals.set(name, Value::Nil)?;
        }
        globals.get::<Table>("string")?.set("dump", Value::Nil)?;
        // What a module catches of the app's errors is their sentence alone, fit to be shown.
        let sentence = lua.create_function(|_, err: Value| Ok(match err {
            Value::Error(err) => plain(&err),
            _ => "error".into(),
        }))?;
        lua.load(CATCH).set_name("=app").call::<()>(sentence)?;
        let id = card.id.clone();
        globals.set("print", lua.create_function(move |lua, what: MultiValue| {
            let words = what.into_iter().map(|v| Ok(lua.coerce_string(v.clone())?.map_or_else(|| format!("{v:?}"), |s| s.to_string_lossy())));
            eprintln!("{id}: {}", words.collect::<mlua::Result<Vec<_>>>()?.join("\t"));
            Ok(())
        })?)?;
        // Files and programs are for the app's own Schedule alone, and only as its scripts.
        let scripts = match &store {
            Store::File(path) if card.id == "schedule" && !card.own => path.ancestors().nth(2).map(|data| Rc::new(Scripts::new(data, card.set("FOLDER")))),
            _ => None,
        };
        let pings = match &store {
            Store::File(path) if card.id == pings::ID && !card.own => path.ancestors().nth(2).map(pings::Pings::new),
            _ => None,
        };
        let wardrobe = match &store {
            Store::File(path) if card.id == wardrobe::ID && !card.own => path.ancestors().nth(2).map(|data| Rc::new(Wardrobe::new(data))),
            _ => None,
        };
        let look = Rc::new(Cell::new(look));
        let store_is_file = matches!(store, Store::File(_));
        let app = app(&lua, store, writes.clone())?;
        if let Some(wardrobe) = &wardrobe {
            app.set("wardrobe", lend_wardrobe(&lua, wardrobe.clone(), look.clone(), until.clone())?)?;
        }
        if card.id == music::ID && !card.own && store_is_file {
            app.set("music", lend_music(&lua, Music::new(), until.clone())?)?;
        }
        if card.id == faces::ID && !card.own && store_is_file {
            app.set("strength", lua.create_function(|_, strength: f64| Ok(faces::set_strength(strength)))?)?;
        }
        if let Some(pings) = pings {
            app.set("pings", lend_pings(&lua, Rc::new(pings))?)?;
        }
        if let Some(scripts) = &scripts {
            app.set("scripts", lend(&lua, scripts.clone())?)?;
        }
        globals.set("app", app)?;

        let given = lua.load(&card.source).set_name(format!("@{}/module.lua", card.id)).eval::<Table>();
        until.set(None);
        let given = given.map_err(|e| plain(&e))?;
        let page = given.get::<Option<Function>>("page").map_err(|_| "page must be a function")?;
        let module = Module { card, lua, given, page, until, writes, look, error: None, scripts, wardrobe };
        for name in ["undo", "due", "ended", "plan"] {
            module.given.get::<Option<Function>>(name).map_err(|_| format!("{name} must be a function"))?;
        }
        module.tools()?;
        Ok(module)
    }

    fn call<R>(&self, work: impl FnOnce() -> mlua::Result<R>) -> Result<R, Error> {
        self.until.set(Some(Instant::now() + TIME));
        let given = work();
        if self.until.take().is_some_and(|end| Instant::now() > end) {
            watch(&self.lua, self.until.clone(), 10_000)?;
        }
        given.map_err(|e| plain(&e).into())
    }

    pub fn has_page(&self) -> bool {
        self.page.is_some()
    }

    /// Draws its page. What goes wrong stands there instead of the rest of it.
    pub fn page(&mut self, ui: &mut Ui, look: Look) {
        let Some(page) = &self.page else { return };
        self.look.set(look);
        let drawn = self.call(|| {
            let with = self.lua.create_userdata(Page { module: self.card.id.clone(), look: self.look.clone() })?;
            within(ui, || page.call(with))
        });
        self.error = drawn.err().map(|e| e.to_string());
        if let Some(error) = &self.error {
            ui.label(RichText::new(format!("{} stopped here. {error}", self.card.title)).color(color(look.danger)));
        }
    }

    pub fn tools(&self) -> Result<Vec<Tool>, Error> {
        let mut tools = Vec::new();
        for tool in self.given.get::<Option<Vec<Table>>>("tools").map_err(|_| "tools must be a list")?.unwrap_or_default() {
            let name: String = tool.get("name").map_err(|_| "a tool has no name")?;
            if name.is_empty() || name.len() > 40 || !name.bytes().all(|b| b.is_ascii_lowercase() || b == b'_') {
                return Err(format!("the tool name {name:?} must be small letters and underscores").into());
            }
            tool.get::<Function>("run").map_err(|_| format!("the tool {name} has no function run"))?;
            let about = tool.get("about").map_err(|_| format!("the tool {name} has no about"))?;
            let args = tool.get::<Option<Table>>("args")?.map_or(Ok(serde_json::json!({})), |a| self.lua.from_value(Value::Table(a)))?;
            let need = tool.get::<Option<Vec<String>>>("need").map_err(|_| format!("need of the tool {name} must be a list"))?.unwrap_or_default();
            tools.push(Tool { name, about, args, need });
        }
        Ok(tools)
    }

    pub fn knows(&self, name: &str) -> bool {
        self.tools().is_ok_and(|t| t.iter().any(|t| t.name == name))
    }

    /// Its tools as a model is told of them.
    pub fn schemas(&self) -> Vec<serde_json::Value> {
        self.tools().unwrap_or_default().into_iter().map(|t| {
            let args: serde_json::Map<_, _> = t.args.as_object().into_iter().flatten().map(|(name, a)| {
                let about = a.as_str().or(a["about"].as_str()).unwrap_or_default();
                let mut one = serde_json::json!({"type": a["type"].as_str().unwrap_or("string"), "description": about});
                if a["enum"].is_array() {
                    one["enum"] = a["enum"].clone();
                }
                (name.clone(), one)
            }).collect();
            serde_json::json!({"type": "function", "function": {"name": t.name, "description": t.about, "parameters": {"type": "object", "properties": args, "required": t.need}}})
        }).collect()
    }

    /// What it wants a model to know at every message.
    pub fn now(&self) -> Option<String> {
        let look = self.given.get::<Option<Function>>("look").ok()??;
        match self.call(|| look.call::<Option<String>>(())) {
            Ok(text) => text,
            Err(err) => Some(format!("(cannot be read now: {err})")),
        }
    }

    /// Whether it wants something now. `free`: the assistant could begin at once.
    pub fn due(&self, free: bool) -> Result<Option<Due>, Error> {
        let Some(due) = self.given.get::<Option<Function>>("due")? else { return Ok(None) };
        let Some(given) = self.call(|| due.call::<Option<Table>>(free))? else { return Ok(None) };
        let text = |name: &str| given.get::<Option<String>>(name).map_err(|e| Error::from(plain(&e)));
        Ok(Some(Due { id: given.get("id").unwrap_or_default(), title: text("title")?.unwrap_or_else(|| self.card.title.clone()), say: text("say")?, tell: text("tell")?, ask: text("ask")?, run: text("module")?.zip(text("run")?), free: given.get("free").unwrap_or(false) }))
    }

    /// Tells it how something went that it had asked of the assistant.
    pub fn ended(&self, id: i64, title: &str, text: &str, again: bool) -> Result<(), Error> {
        let Some(ended) = self.given.get::<Option<Function>>("ended")? else { return Ok(()) };
        self.call(|| ended.call::<()>((id, self.lua.create_table_from([("title", self.lua.pack(title)?), ("text", self.lua.pack(text)?), ("again", self.lua.pack(again)?)])?)))
    }

    /// Hands it something that a program wants started later. Whether it takes such things.
    pub fn plan(&self, plan: &serde_json::Value) -> Result<bool, Error> {
        let Some(take) = self.given.get::<Option<Function>>("plan")? else { return Ok(false) };
        self.call(|| take.call::<()>(self.lua.to_value_with(plan, no_nulls())?))?;
        Ok(true)
    }

    /// What the user has to allow before this tool may be used so, if anything. An error is one of the tool's own.
    pub fn leave(&self, name: &str, args: &serde_json::Value, asked: &str) -> Result<Option<String>, Error> {
        for tool in self.given.get::<Option<Vec<Table>>>("tools")?.unwrap_or_default() {
            if tool.get::<String>("name")? == name && let Some(leave) = tool.get::<Option<Function>>("leave")? {
                return self.call(|| leave.call((self.lua.to_value_with(args, no_nulls())?, asked)));
            }
        }
        Ok(None)
    }

    /// Takes back what one of its tools did, with what that tool gave for it.
    pub fn undo(&self, what: &serde_json::Value) -> Result<(), Error> {
        let undo = self.given.get::<Option<Function>>("undo")?.ok_or("it cannot undo that any more")?;
        self.call(|| undo.call::<()>(self.lua.to_value_with(what, no_nulls())?))
    }

    /// What the tool says to the model, and what it did, in words for the user, if it did anything.
    pub fn run(&self, name: &str, args: &serde_json::Value) -> Result<Done, Error> {
        self.run_for(name, args, None, None)
    }

    /// `asked`: the user's own words. `seen`: what they were shown and allowed, if they were asked.
    pub fn run_for(&self, name: &str, args: &serde_json::Value, asked: Option<&str>, seen: Option<&str>) -> Result<Done, Error> {
        for tool in self.given.get::<Option<Vec<Table>>>("tools")?.unwrap_or_default() {
            if tool.get::<String>("name")? == name {
                let before = self.writes.get();
                let given = self.call(|| tool.get::<Function>("run")?.call::<(String, Option<String>, Value)>((self.lua.to_value_with(args, no_nulls())?, asked, seen)));
                let title = &self.card.title;
                // Whatever was kept is told, also when the module does not say it.
                let (result, did, undo) = match given {
                    Ok((result, did, undo)) => (result, did.or_else(|| (self.writes.get() != before).then(|| format!("{title}: something was changed"))), undo),
                    Err(err) if self.writes.get() != before => (format!("error after something was changed: {err}"), Some(format!("{title}: something was changed, then it failed: {err}")), Value::Nil),
                    Err(err) => return Err(err),
                };
                let undo = if undo.is_nil() || self.given.get::<Option<Function>>("undo")?.is_none() { None } else { Some(Undo { module: self.card.id.clone(), what: self.lua.from_value(undo)? }) };
                return Ok(Done { shown: None, result, changed: did.is_some(), did, undo });
            }
        }
        Err(format!("{} has no tool {name}", self.card.id).into())
    }
}

/// Ends whatever goes on past its time. From then on every single step fails, so that no pcall can go on after it.
fn watch(lua: &Lua, until: Rc<Cell<Option<Instant>>>, steps: u32) -> mlua::Result<()> {
    lua.set_global_hook(HookTriggers::new().every_nth_instruction(steps), move |lua, _| match until.get() {
        Some(end) if Instant::now() > end => {
            if steps > 1 {
                watch(lua, until.clone(), 1)?;
            }
            Err(wrong("this took more than a second, and was stopped"))
        }
        _ => Ok(VmState::Continue),
    })
}

fn no_nulls() -> mlua::serde::SerializeOptions {
    mlua::serde::SerializeOptions::new().serialize_none_to_null(false).serialize_unit_to_null(false)
}

/// The error without the path of calls that led to it.
fn plain(error: &mlua::Error) -> String {
    let mut error = error;
    while let mlua::Error::CallbackError { cause, .. } = error {
        error = cause;
    }
    let text = error.to_string();
    let text = text.split("\nstack traceback").next().unwrap_or_default();
    text.trim_start_matches("runtime error: ").trim_start_matches("syntax error: ").to_string()
}

/// Whether all these words are in the text, in any order; for searching.
pub fn has(text: &str, words: &str) -> bool {
    let text = text.to_lowercase();
    words.to_lowercase().split_whitespace().all(|w| text.contains(w))
}

/// The time here, as 2026-12-24 15:30.
fn local_now() -> String {
    let (y, m, d) = date_of(today());
    format!("{y:04}-{m:02}-{d:02} {}", time_of_day())
}

/// What Schedule does with its scripts.
fn lend(lua: &Lua, scripts: Rc<Scripts>) -> mlua::Result<Table> {
    let lent = lua.create_table()?;
    let s = scripts.clone();
    lent.set("folder", lua.create_function(move |_, ()| Ok(s.folder.display().to_string()))?)?;
    let s = scripts.clone();
    lent.set("list", lua.create_function(move |lua, ()| s.list().into_iter().map(|one| {
        let given = lua.create_table()?;
        given.set("name", one.name)?;
        given.set("about", one.about)?;
        given.set("allowed", one.allowed)?;
        Ok(given)
    }).collect::<mlua::Result<Vec<_>>>())?)?;
    let s = scripts.clone();
    lent.set("read", lua.create_function(move |_, name: String| s.read(&name).map_err(wrong))?)?;
    let s = scripts.clone();
    lent.set("draft", lua.create_function(move |_, (name, about, text): (String, String, String)| s.draft(&name, &about, &text).map_err(wrong))?)?;
    let changed = |lua: &Lua, (name, change): (String, Change)| Ok((name, lua.to_value(&change)?));
    let s = scripts.clone();
    lent.set("save", lua.create_function(move |lua, (name, about, text): (String, String, String)| changed(lua, s.save(&name, &about, &text).map_err(wrong)?))?)?;
    let s = scripts.clone();
    lent.set("remove", lua.create_function(move |lua, name: String| changed(lua, s.remove(&name).map_err(wrong)?))?)?;
    let s = scripts.clone();
    lent.set("take_back", lua.create_function(move |lua, what: Value| s.take_back(&lua.from_value(what)?).map_err(wrong))?)?;
    let s = scripts.clone();
    lent.set("allow", lua.create_function(move |_, (name, text): (String, String)| s.allow(&name, Some(&text)).map_err(wrong))?)?;
    lent.set("open", lua.create_function(move |_, ()| scripts.open().map_err(wrong))?)?;
    Ok(lent)
}

/// What Wardrobe does with the looks. Copying and drawing them does not count as the module's own time.
fn lend_wardrobe(lua: &Lua, wardrobe: Rc<Wardrobe>, look: Rc<Cell<Look>>, until: Rc<Cell<Option<Instant>>>) -> mlua::Result<Table> {
    let lent = lua.create_table()?;
    let outfit = |lua: &Lua, it: wardrobe::Outfit| {
        let given = lua.create_table_from([("id", it.id), ("name", it.name)])?;
        given.set("worn", it.worn)?;
        Ok::<_, mlua::Error>(given)
    };
    let patient = move || until.set(until.get().map(|_| Instant::now() + TIME));
    let (w, more) = (wardrobe.clone(), patient.clone());
    lent.set("list", lua.create_function(move |lua, ()| {
        let all = w.list().map_err(wrong);
        more();
        all?.into_iter().map(|it| outfit(lua, it)).collect::<mlua::Result<Vec<_>>>()
    })?)?;
    let w = wardrobe.clone();
    lent.set("find", lua.create_function(move |lua, name: String| outfit(lua, w.find(&name).map_err(wrong)?))?)?;
    let (w, more) = (wardrobe.clone(), patient.clone());
    lent.set("keep", lua.create_function(move |_, (name, instead): (String, Option<String>)| {
        let kept = w.keep(&name, instead.as_deref()).map_err(wrong);
        more();
        kept
    })?)?;
    let (w, more) = (wardrobe.clone(), patient.clone());
    lent.set("wear", lua.create_function(move |_, id: String| {
        let worn = w.wear(&id).map_err(wrong);
        more();
        worn
    })?)?;
    let w = wardrobe.clone();
    lent.set("rename", lua.create_function(move |_, (id, name): (String, String)| w.rename(&id, &name).map_err(wrong))?)?;
    let w = wardrobe.clone();
    lent.set("remove", lua.create_function(move |_, id: String| w.remove(&id).map_err(wrong))?)?;
    let w = wardrobe.clone();
    lent.set("bring_back", lua.create_function(move |_, id: String| w.bring_back(&id).map_err(wrong))?)?;
    let w = wardrobe.clone();
    lent.set("is_nikki", lua.create_function(move |_, ()| w.is_nikki().map_err(wrong))?)?;
    lent.set("tile", lua.create_function(move |_, (id, name, worn): (String, String, bool)| {
        let file = wardrobe.picture(&id);
        let given = here(|ui| tile(ui, &file, &name, worn, &look.get()));
        patient();
        given
    })?)?;
    Ok(lent)
}

/// An outfit with its name under it. Whether it was pressed.
fn tile(ui: &mut Ui, file: &Path, name: &str, worn: bool, look: &Look) -> bool {
    let (place, given) = ui.allocate_exact_size(vec2(120.0, 176.0), Sense::click());
    let given = given.on_hover_cursor(egui::CursorIcon::PointingHand);
    given.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, true, worn, name));
    if !ui.is_rect_visible(place) {
        return false;
    }
    let edge = if worn { Stroke::new(2.0, color(look.accent)) } else { Stroke::new(1.0, color(if given.hovered() || given.has_focus() { look.text } else { look.line })) };
    ui.painter().rect(place, 0.0, color(look.input), edge, egui::StrokeKind::Inside);
    let mark = std::fs::metadata(file).map(|m| crate::system::mark(&m).iter().fold(0usize, |all, n| all.wrapping_mul(31).wrapping_add(*n as usize))).unwrap_or(0);
    let inside = egui::Rect::from_min_max(place.min + vec2(6.0, 6.0), place.max - vec2(6.0, 28.0));
    crate::panel::dress::picture(ui, Id::new(("outfit", file)), mark, inside, || std::sync::Arc::new(image::open(file).map_or_else(|_| egui::ColorImage::filled([1, 1], egui::Color32::TRANSPARENT), |p| {
        let p = p.into_rgba8();
        egui::ColorImage::from_rgba_unmultiplied([p.width() as usize, p.height() as usize], &p)
    })));
    let text = RichText::new(name).small().color(color(if worn { look.text } else { look.muted }));
    ui.put(egui::Rect::from_min_max(pos2(place.min.x + 4.0, place.max.y - 24.0), place.max - vec2(4.0, 4.0)), egui::Label::new(text).truncate().selectable(false));
    given.clicked()
}

/// The players of this computer. A page that shows them is drawn again and again, for they change by themselves.
fn lend_music(lua: &Lua, music: Music, until: Rc<Cell<Option<Instant>>>) -> mlua::Result<Table> {
    let lent = lua.create_table()?;
    let music = Rc::new(music);
    let patient = move || until.set(until.get().map(|_| Instant::now() + TIME));
    let (m, more) = (music.clone(), patient.clone());
    lent.set("players", lua.create_function(move |lua, wait: bool| {
        if !wait {
            here(|ui| ui.ctx().request_repaint_after(Duration::from_millis(500)))?;
        }
        let all = m.players(Duration::from_millis(if wait { 700 } else { 0 })).map_err(wrong);
        more();
        all?.into_iter().map(|p| {
            let given = lua.create_table_from([("id", p.id), ("name", p.name), ("title", p.title), ("by", p.by)])?;
            given.set("playing", p.playing)?;
            given.set("can", lua.create_table_from(music::Do::ALL.iter().map(|d| (d.0, p.can.contains(&d.1))))?)?;
            Ok(given)
        }).collect::<mlua::Result<Vec<_>>>()
    })?)?;
    lent.set("act", lua.create_function(move |_, (id, what): (String, String)| {
        let what = music::Do::named(&what).ok_or_else(|| wrong("there is no such button"))?;
        let done = music.act(&id, what, Duration::from_millis(900)).map_err(wrong);
        patient();
        done
    })?)?;
    Ok(lent)
}

/// What Pings takes from other programs.
fn lend_pings(lua: &Lua, pings: Rc<pings::Pings>) -> mlua::Result<Table> {
    let lent = lua.create_table()?;
    let p = pings.clone();
    lent.set("next", lua.create_function(move |lua, ()| p.next().map(|(file, ping)| {
        let given = lua.create_table_from([("file", file), ("from", ping.from), ("name", ping.name), ("text", ping.text), ("at", ping.at)])?;
        given.set("failed", ping.failed)?;
        Ok::<_, mlua::Error>(given)
    }).transpose())?)?;
    let p = pings.clone();
    lent.set("drop", lua.create_function(move |_, file: String| { p.discard(&file); Ok(()) })?)?;
    lent.set("command", lua.create_function(move |_, ()| Ok(pings.command()))?)?;
    Ok(lent)
}

fn app(lua: &Lua, store: Store, writes: Rc<Cell<u64>>) -> mlua::Result<Table> {
    let app = lua.create_table()?;
    let store = Rc::new(store);
    let kept = store.clone();
    app.set("read", lua.create_function(move |lua, ()| match kept.read().map_err(wrong)? {
        Some(value) => lua.to_value_with(&value, no_nulls()),
        None => Ok(Value::Nil),
    })?)?;
    app.set("write", lua.create_function(move |lua, value: Table| {
        let value = lua.from_value(Value::Table(value))?;
        let kept = store.write(&value);
        writes.set(writes.get() + u64::from(kept.is_ok()));
        kept.map_err(wrong)
    })?)?;
    app.set("now", lua.create_function(|_, ()| Ok(now()))?)?;
    app.set("date", lua.create_function(|_, from_today: Option<i64>| {
        let days = today() + from_today.unwrap_or(0).clamp(-400_000, 400_000);
        let (y, m, d) = date_of(days);
        Ok((format!("{y:04}-{m:02}-{d:02}"), (days + 3).rem_euclid(7) + 1)) // Monday is 1
    })?)?;
    app.set("clock", lua.create_function(|_, ()| Ok(local_now()))?)?;
    app.set("on", lua.create_function(|_, id: String| Ok(ON.with_borrow(|on| on.contains(&id))))?)?;
    app.set("face", lua.create_function(|_, name: String| Ok(faces::ask(&name)))?)?;
    app.set("faces", lua.create_function(|lua, ()| {
        let [faces, gestures] = faces::all().map(|some| some.into_iter().map(|(name, about)| lua.create_table_from([("name", name), ("about", about)])).collect::<mlua::Result<Vec<_>>>());
        Ok((faces?, gestures?))
    })?)?;
    app.set("asks", lua.create_function(|_, ()| Ok(READY.with_borrow(|r| r.1)))?)?;
    app.set("triggers", lua.create_function(|lua, ()| READY.with_borrow(|r| r.0.iter().map(|t| lua.create_table_from([("module", t.module.as_str()), ("name", &t.name), ("title", &t.title)])).collect::<mlua::Result<Vec<_>>>()))?)?;
    app.set("has", lua.create_function(|_, (text, words): (String, String)| Ok(has(&text, &words)))?)?;
    app.set("days", lua.create_function(|_, date: String| Ok(read_date(&date).map(|d| d - today())))?)?;
    Ok(app)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_kept_is_always_told() {
        // A module that forgets to say what it did, and one that fails after it.
        let silent = |after: &str| {
            let code = format!("return {{ tools = {{ {{ name = 'go', about = 'x', run = function() app.write({{ a = 1 }}) {after} end }} }} }}");
            let card = Card { source: code, ..Card::part("x", "Water", "x", None, &[]) };
            Module::start(card, Store::Memory(RefCell::default()), crate::panel::theme::look("sky")).unwrap().run("go", &serde_json::json!({})).map(|d| (d.result, d.did)).unwrap()
        };
        assert_eq!(silent("return 'ok'"), ("ok".into(), Some("Water: something was changed".into())));
        let (told, did) = silent("error('too bad', 0)");
        assert!(told.contains("too bad") && did.unwrap().contains("then it failed: too bad"));
    }

    fn module(source: &str) -> Result<Module, Error> {
        let card = Card::new("trial", r#"{"title": "Trial", "about": "-"}"#, source.into(), true)?;
        Module::start(card, Store::Memory(RefCell::default()), crate::panel::theme::look("sky"))
    }

    #[test]
    fn a_tool_can_be_undone() {
        let tool = "tools = { { name = 'go', about = '-', run = function() app.write({ n = 5 }) return 'ok', 'Set to 5', { was = { 2, 'é' } } end } }";
        let can = module(&format!("return {{ {tool}, undo = function(what) app.write({{ n = what.was[1] }}) if what.was[2] ~= 'é' then error('lost') end end, look = function() return tostring(app.read().n) end }}")).unwrap();
        let done = can.run("go", &serde_json::json!({})).unwrap();
        assert_eq!((can.now().unwrap().contains('5'), &done.undo.as_ref().unwrap().module[..]), (true, "trial"));
        can.undo(&done.undo.unwrap().what).unwrap();
        assert!(can.now().unwrap().contains('2'));
        assert!(module(&format!("return {{ {tool} }}")).unwrap().run("go", &serde_json::json!({})).unwrap().undo.is_none(), "no undo, no button");
    }

    fn says(source: &str) -> String {
        module(&format!("return {{ tools = {{ {{ name = 'go', about = '-', run = function(args) {source} end }} }} }}"))
            .and_then(|m| m.run("go", &serde_json::json!({"n": 2, "none": null}))).map(|r| r.result).unwrap_or_else(|e| format!("error: {e}"))
    }

    #[test]
    fn dates() {
        for (text, days) in [("1970-01-01", Some(0)), ("2000-02-29", Some(11016)), ("2026-12-24", Some(20811)), ("2026-02-29", None), ("2026-13-01", None), ("26-1-1", None), ("+026-01-01", None)] {
            assert_eq!(read_date(text), days, "{text}");
        }
        assert!((-800_000..800_000).all(|d| { let (y, m, day) = date_of(d); days_of(y, m, day) == d }));
    }

    #[test]
    fn a_module_reaches_nothing_else() {
        for name in ["io", "os", "require", "package", "debug", "load", "loadfile", "dofile", "collectgarbage", "string.dump"] {
            assert_eq!(says(&format!("return tostring({name})")), "nil", "{name}");
        }
        assert_eq!(says("return tostring(args.none) .. args.n"), "nil2");
    }

    #[test]
    fn a_module_that_hangs_or_eats_memory_is_stopped() {
        assert!(says("while true do end").contains("more than a second"));
        assert!(says("coroutine = nil; while true do pcall(function() while true do end end) end").contains("more than a second"));
        assert!(says("local t = {} for i = 1, 1e9 do t[i] = ('x'):rep(1e6) .. i end").contains("memory"));
        assert!(says("return ('x'):rep(1e10)").contains("error"));
    }

    #[test]
    fn it_keeps_things_and_errors_name_the_line() {
        assert_eq!(says("app.write({ list = { 1, 2 }, name = 'a' }) local r = app.read() return r.name .. #r.list"), "a2");
        assert_eq!(says("error('no such task', 0)"), "error: no such task");
        assert!(says("\n local x = nil + 1").contains("trial/module.lua:2:"));
        assert!(module("return 5").is_err());
        assert!(module("return { tools = { { name = 'Bad Name' } } }").is_err());
    }

    #[test]
    fn a_damaged_file_is_set_aside_not_lost() {
        let folder = std::env::temp_dir().join(format!("mirror-nikki-test-{}", std::process::id()));
        let store = Store::File(folder.join("a.json"));
        assert!(store.read().unwrap().is_none());
        store.write(&serde_json::json!({"a": 1})).unwrap();
        assert_eq!(store.read().unwrap().unwrap()["a"], 1);
        std::fs::write(folder.join("a.json"), "{oops").unwrap();
        assert!(store.read().unwrap().is_none());
        let names: Vec<_> = std::fs::read_dir(&folder).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        assert!(names.len() == 1 && names[0].starts_with("a.damaged-"), "{names:?}");
        std::fs::remove_dir_all(folder).unwrap();
    }
}
