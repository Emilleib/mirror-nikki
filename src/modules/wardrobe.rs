//! The wardrobe: whole looks that were kept, each a folder like the one of the look that is on show (`figure/looks.rs`), with its name and
//! colours beside it. To wear one is to copy it over that one; a look that was not kept yet is kept first, so none is lost.
use crate::Error;
use crate::figure::looks::{Looks, MODEL};
use crate::figure::pictures::PARTS;
use crate::modules::write_whole;
use crate::panel::dress::Colours;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};

pub const ID: &str = "wardrobe";
pub const NIKKI: &str = "nikki"; // she comes with the app: no files, and here from the start
const REMOVED: &str = "removed"; // the folder of the last one that was, to be brought back
const MOST: usize = 60;
const LETTERS: usize = 40;
const TALL: usize = 300; // of the small picture

#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(default)]
struct Note {
    name: String,
    mark: String, // of its files
    colours: Option<Colours>,
    was: Vec<String>, // names it had before: jobs may still use them
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    out: bool, // only Nikki: the user does not want her here
}

/// An outfit as the page shows it.
pub struct Outfit {
    pub id: String,
    pub name: String,
    pub worn: bool,
}

pub struct Wardrobe {
    data: PathBuf,
    known: RefCell<(String, String)>, // what the look on show was like when it was last read whole, and its mark then
    changed: Cell<Option<Option<Colours>>>, // another was put on, with these colours; the app has not noticed yet
    pub given: Cell<bool>, // what is on show was named at the start of the app, and is not in its folder
}

fn files() -> impl Iterator<Item = String> {
    PARTS.iter().map(|p| format!("{}.png", p.0)).chain([MODEL.to_string()])
}

fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// A copy that is there whole or not at all.
fn copy(from: &Path, to: &Path) -> Result<(), Error> {
    let new = to.with_extension("tmp");
    std::fs::copy(from, &new)?;
    Ok(std::fs::rename(new, to)?)
}

impl Wardrobe {
    pub fn new(data: &Path) -> Self {
        Wardrobe { data: data.into(), known: RefCell::default(), changed: Cell::default(), given: Cell::new(false) }
    }

    fn at(&self, id: &str) -> PathBuf {
        self.data.join(ID).join(id)
    }

    fn look(&self) -> PathBuf {
        self.data.join("look")
    }

    /// The colours the panel has now.
    fn colours(&self) -> Option<Colours> {
        serde_json::from_slice(&std::fs::read(self.data.join("settings.json")).ok()?).ok()
    }

    /// Changes with any picture or model of the look on show, not with how much of it is hidden. Nothing for Nikki.
    fn mark(&self) -> Result<String, Error> {
        let mut quick = String::new();
        let there: Vec<(String, PathBuf)> = files().map(|f| { let path = self.look().join(&f); (f, path) }).filter(|f| f.1.is_file()).collect();
        for (name, path) in &there {
            quick += &format!("{name} {:?}\n", crate::system::mark(&std::fs::metadata(path)?));
        }
        if self.known.borrow().0 != quick {
            let mut whole = Sha256::new();
            for (name, path) in &there {
                let data = std::fs::read(path)?;
                whole.update(format!("{name} {}\n", data.len()));
                whole.update(data);
            }
            let mark = whole.finalize().iter().map(|b| format!("{b:02x}")).collect();
            *self.known.borrow_mut() = (quick, mark);
        }
        Ok(if there.is_empty() { String::new() } else { self.known.borrow().1.clone() })
    }

    fn note(&self, id: &str) -> Option<Note> {
        let note = std::fs::read(self.at(id).join("outfit.json")).ok().and_then(|raw| serde_json::from_slice::<Note>(&raw).ok());
        if id == NIKKI { Some(Note { name: "Nikki".into(), mark: String::new(), ..note.unwrap_or_default() }) } else { note.filter(|n| !n.name.is_empty() && !n.mark.is_empty()) }
    }

    fn write(&self, id: &str, note: &Note) -> Result<(), Error> {
        write_whole(&self.at(id).join("outfit.json"), &serde_json::to_string_pretty(note)?)
    }

    /// Nikki first if she is wanted, then the others in the order they came.
    fn all(&self) -> Vec<(String, Note)> {
        let mut ids: Vec<u64> = std::fs::read_dir(self.data.join(ID)).into_iter().flatten().flatten().filter_map(|f| f.file_name().to_str()?.parse().ok()).collect();
        ids.sort();
        std::iter::once(NIKKI.to_string()).chain(ids.iter().map(u64::to_string)).filter_map(|id| { let note = self.note(&id).filter(|n| !n.out)?; Some((id, note)) }).collect()
    }

    /// Whether it is Nikki who is on show.
    pub fn is_nikki(&self) -> Result<bool, Error> {
        Ok(!self.given.get() && self.mark()?.is_empty())
    }

    /// The one on show, if it is kept as it is.
    fn worn(&self, all: &[(String, Note)]) -> Result<Option<String>, Error> {
        let mark = self.mark()?;
        Ok(all.iter().find(|o| o.1.mark == mark).filter(|_| !self.given.get()).map(|o| o.0.clone()))
    }

    pub fn list(&self) -> Result<Vec<Outfit>, Error> {
        let all = self.all();
        let worn = self.worn(&all)?;
        Ok(all.into_iter().map(|(id, note)| Outfit { worn: worn.as_ref() == Some(&id), id, name: note.name }).collect())
    }

    /// The one meant by a name, whatever its case; by a former name only if none has it now.
    pub fn find(&self, name: &str) -> Result<Outfit, Error> {
        let (all, name) = (self.all(), name.trim());
        let one = all.iter().find(|o| same(&o.1.name, name)).or_else(|| all.iter().find(|o| o.1.was.iter().any(|w| same(w, name))));
        let (id, note) = one.ok_or_else(|| format!("There is no outfit \"{name}\". There is: {}.", all.iter().map(|o| o.1.name.as_str()).collect::<Vec<_>>().join(", ")))?;
        Ok(Outfit { id: id.clone(), name: note.name.clone(), worn: self.worn(&all)?.as_ref() == Some(id) })
    }

    fn named(&self, name: &str, but: Option<&str>) -> Result<String, Error> {
        let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
        if name.is_empty() || name.chars().count() > LETTERS || name.chars().any(char::is_control) {
            return Err(format!("Give it a name, {LETTERS} letters at most.").into());
        }
        if let Some(other) = self.all().iter().find(|o| same(&o.1.name, &name) && Some(o.0.as_str()) != but) {
            return Err(format!("There is one named {} already.", other.1.name).into());
        }
        Ok(name)
    }

    /// Keeps the look on show under this name; instead of the one with this id, if one is given.
    pub fn keep(&self, name: &str, instead: Option<&str>) -> Result<String, Error> {
        if self.given.get() {
            return Err("What is on show was named when the app was started. Choose it under Look first.".into());
        }
        if self.is_nikki()? {
            self.take_in(false)?; // she has a name and needs no files
            return Ok(NIKKI.into());
        }
        let name = self.named(name, instead)?;
        let (mark, all) = (self.mark()?, self.all());
        if let Some(same) = all.iter().find(|o| o.1.mark == mark && Some(o.0.as_str()) != instead) {
            return Err(format!("This look is in the wardrobe already, as {}.", same.1.name).into());
        }
        if instead == Some(NIKKI) || instead.is_none() && all.len() > MOST {
            return Err(if instead.is_some() { "That one stays as it is." } else { "The wardrobe is full. Remove something first." }.into());
        }
        let was = instead.and_then(|id| self.note(id)).map(|n| n.was).unwrap_or_default();
        let next = all.iter().filter_map(|o| o.0.parse::<u64>().ok()).max().unwrap_or(0) + 1;
        let id = instead.map_or(next.to_string(), String::from);
        // Made whole under another name first.
        let new = self.at("new");
        let _ = std::fs::remove_dir_all(&new);
        std::fs::create_dir_all(&new)?;
        let made = || -> Result<(), Error> {
            for file in files().chain(["look.json".into()]).filter(|f| self.look().join(f).is_file()) {
                copy(&self.look().join(&file), &new.join(&file))?;
            }
            small(&new)?;
            self.write("new", &Note { name, mark, colours: self.colours(), was, out: false })?;
            if self.at(&id).exists() {
                std::fs::remove_dir_all(self.at(&id))?;
            }
            Ok(std::fs::rename(&new, self.at(&id))?)
        };
        made().inspect_err(|_| drop(std::fs::remove_dir_all(&new)))?;
        Ok(id)
    }

    /// Puts it on. What was on show goes back with its colours as they are now, or is kept if it was not yet: its id, and its name if so.
    pub fn wear(&self, id: &str) -> Result<(Option<String>, Option<String>), Error> {
        let Some(note) = self.note(id) else { return Err("That outfit is not there any more.".into()) };
        let all = self.all();
        let (before, kept) = match self.worn(&all)? {
            Some(now) if now == id => return Ok((Some(now), None)),
            Some(now) => {
                let mut old = self.note(&now).unwrap_or_default();
                old.colours = self.colours();
                if self.look().join("look.json").is_file() && now != NIKKI {
                    copy(&self.look().join("look.json"), &self.at(&now).join("look.json"))?;
                }
                self.write(&now, &old)?;
                (Some(now), None)
            }
            None if self.given.get() => (None, None), // it is a file of the user's
            None if self.is_nikki()? => (Some(NIKKI.into()), None), // not wanted here, and never lost
            None => {
                let name = (1..).map(|n| if n == 1 { "Unsaved look".to_string() } else { format!("Unsaved look {n}") }).find(|n| !all.iter().any(|o| same(&o.1.name, n))).unwrap();
                (Some(self.keep(&name, None)?), Some(name))
            }
        };
        let look = self.look();
        std::fs::create_dir_all(&look)?;
        for file in files().chain(["look.json".into()]) {
            let from = self.at(id).join(&file);
            if id != NIKKI && from.is_file() {
                copy(&from, &look.join(&file))?;
            } else if look.join(&file).exists() {
                std::fs::remove_file(look.join(&file))?;
            }
        }
        self.changed.set(Some(note.colours));
        Ok((before, kept))
    }

    pub fn rename(&self, id: &str, name: &str) -> Result<(), Error> {
        let mut note = self.note(id).filter(|_| id != NIKKI).ok_or("That one keeps its name.")?;
        let name = self.named(name, Some(id))?;
        let old = std::mem::replace(&mut note.name, name);
        note.was.retain(|w| !same(w, &old) && !same(w, &note.name));
        note.was.push(old);
        self.write(id, &note)
    }

    fn take_in(&self, out: bool) -> Result<(), Error> {
        self.write(NIKKI, &Note { out, ..self.note(NIKKI).unwrap_or_default() })
    }

    /// Only out of the wardrobe: if it is on show, it stays there. The last one can be brought back.
    pub fn remove(&self, id: &str) -> Result<(), Error> {
        self.note(id).filter(|n| !n.out).ok_or("That outfit is not there any more.")?;
        if id == NIKKI {
            return self.take_in(true);
        }
        if self.at(REMOVED).exists() {
            std::fs::remove_dir_all(self.at(REMOVED))?;
        }
        Ok(std::fs::rename(self.at(id), self.at(REMOVED))?)
    }

    /// Takes back the last removal, of the one that had this id.
    pub fn bring_back(&self, id: &str) -> Result<(), Error> {
        if id == NIKKI {
            return self.take_in(false);
        }
        if id.parse::<u64>().is_err() || self.at(id).exists() || !self.at(REMOVED).exists() {
            return Err("It cannot be brought back any more.".into());
        }
        Ok(std::fs::rename(self.at(REMOVED), self.at(id))?)
    }

    /// Its small picture. Nikki's is made when it is first wanted.
    pub fn picture(&self, id: &str) -> PathBuf {
        let file = self.at(id).join("small.png");
        if id == NIKKI && !file.is_file() && let Err(err) = small(&self.at(id)) {
            eprintln!("wardrobe: {err}");
        }
        file
    }

    /// Once after another was put on: with these colours, if it has any.
    pub fn just_changed(&self) -> Option<Option<Colours>> {
        self.changed.take()
    }
}

/// Draws the look in this folder in small, beside it. An error if it cannot be drawn.
fn small(folder: &Path) -> Result<(), Error> {
    let (w, h, pixels) = Looks::new(folder.into()).sample(TALL)?;
    let bytes: Vec<u8> = pixels.iter().flat_map(|p| {
        let a = p >> 24;
        let whole = |c: u32| (c * 255).checked_div(a).unwrap_or(0).min(255) as u8; // they come multiplied by alpha
        [whole(p >> 16 & 255), whole(p >> 8 & 255), whole(p & 255), a as u8]
    }).collect();
    std::fs::create_dir_all(folder)?;
    Ok(image::RgbaImage::from_raw(w as u32, h as u32, bytes).ok_or("no picture")?.save_with_format(folder.join("small.png"), image::ImageFormat::Png)?)
}
