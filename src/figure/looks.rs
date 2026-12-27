//! What the figure looks like: a rigged model, pictures, or Nikki, who comes with the app. The files the user chose are copied into
//! a folder of the app, and a model made from pictures lies over them, so they are still there under it.
use crate::Error;
use crate::figure::motion::Chance;
use crate::figure::pictures::{Doing, PARTS, Pictures};
use crate::figure::raster::png_size;
use crate::figure::stage::Figure;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const NIKKI: &str = include_str!("../../assets/nikki.iki");
pub const MODEL: &str = "figure.iki";

/// A figure that can be drawn, of either kind.
pub enum Shown {
    Rig(Box<Figure>),
    Pictures(Box<Pictures>),
}

impl Shown {
    pub fn aspect(&self) -> f64 {
        match self {
            Shown::Rig(f) => f.aspect(),
            Shown::Pictures(p) => p.aspect(),
        }
    }

    pub fn outgrown(&self, tall: f64) -> bool {
        match self {
            Shown::Rig(f) => f.outgrown(tall),
            Shown::Pictures(p) => p.outgrown(tall),
        }
    }

    pub fn set(&mut self, doing: Doing) {
        match self {
            Shown::Rig(f) => (f.mouth, f.motion.speaking) = (doing.mouth, doing.speaking),
            Shown::Pictures(p) => p.set(doing),
        }
    }

    /// Makes this face and begins these gestures, as far as it has them.
    pub fn express(&mut self, (face, strength, gestures): (Option<&str>, f64, Vec<String>)) {
        if let Shown::Rig(f) = self {
            f.motion.faces.wear(face, strength);
            gestures.iter().for_each(|g| f.motion.faces.gesture(g));
        }
    }

    /// The faces and gestures it has.
    pub fn faces(&self) -> [Vec<(String, String)>; 2] {
        if let Shown::Rig(f) = self { f.motion.faces.names() } else { Default::default() }
    }

    /// Moves it to `now` (milliseconds); whether that shows by `least` pixels in a window of this size.
    pub fn moved(&mut self, now: f64, size: (usize, usize), least: f32) -> bool {
        match self {
            Shown::Rig(f) => f.moved(now, size.1, least),
            Shown::Pictures(p) => p.moved(now, size, least),
        }
    }

    pub fn show(&mut self, w: usize, h: usize, pixels: &mut [u32]) {
        match self {
            Shown::Rig(f) => f.show(w, h, pixels),
            Shown::Pictures(p) => p.show(w, h, pixels),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Nikki,
    Pictures,
    Model,
    Given, // a file named when the app was started
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct Kept {
    cut: f64, // the share of the height, from below, that is not shown: one for every look, whatever is put on
}

pub struct Looks {
    pub folder: PathBuf,
    given: Option<(PathBuf, f64)>,
    kept: Kept,
    pub stamp: u64, // another one with every change
}

impl Looks {
    pub fn new(folder: PathBuf) -> Self {
        let kept = std::fs::read(folder.join("look.json")).ok().and_then(|t| serde_json::from_slice::<Kept>(&t).ok()).unwrap_or_default();
        Looks { folder, given: None, kept: Kept { cut: kept.cut.clamp(0.0, 0.8) }, stamp: 0 }
    }

    /// Shows this file until another look is chosen.
    pub fn give(&mut self, file: PathBuf, cut: f64) {
        self.given = Some((file, cut));
        self.stamp += 1;
    }

    pub fn has(&self, part: &str) -> bool {
        self.picture(part).is_file()
    }

    pub fn picture(&self, part: &str) -> PathBuf {
        self.folder.join(format!("{part}.png"))
    }

    pub fn kind(&self) -> Kind {
        if self.given.is_some() {
            Kind::Given
        } else if self.folder.join(MODEL).is_file() {
            Kind::Model
        } else if self.has("idle") {
            Kind::Pictures
        } else {
            Kind::Nikki
        }
    }

    pub fn read(&self, tall: f64, chance: Chance) -> Result<Shown, Error> {
        let model = |file: &Path, cut: f64| -> Result<Shown, Error> {
            let text = std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
            Ok(Shown::Rig(Box::new(Figure::read(&text, Some(tall), cut, Chance(chance.0)).map_err(|e| format!("{}: {e}", file.display()))?)))
        };
        match (self.kind(), &self.given) {
            (Kind::Given, Some((file, cut))) => model(file, *cut),
            (Kind::Model, _) => model(&self.folder.join(MODEL), self.kept.cut),
            (Kind::Pictures, _) => {
                let files = PARTS.iter().filter(|p| self.has(p.0)).map(|p| Ok((p.0, std::fs::read(self.picture(p.0))?))).collect::<Result<_, Error>>()?;
                Ok(Shown::Pictures(Box::new(Pictures::read(files, tall, self.kept.cut, chance)?)))
            }
            _ => nikki(tall, self.kept.cut, chance),
        }
    }

    /// Reads anew what is in the folder, after something else has changed it.
    pub fn again(&mut self) {
        *self = Looks { stamp: self.stamp + 1, ..Looks::new(std::mem::take(&mut self.folder)) };
    }

    /// The figure in small: its width, its height and its pixels.
    pub fn sample(&self, h: usize) -> Result<(usize, usize, Vec<u32>), Error> {
        let mut shown = self.read(h as f64, Chance(1))?;
        let w = (h as f64 * shown.aspect()).ceil() as usize;
        let mut pixels = vec![0; w * h];
        shown.moved(0.0, (w, h), 0.0);
        shown.show(w, h, &mut pixels);
        Ok((w, h, pixels))
    }

    fn write(&mut self, name: &str, data: &[u8]) -> Result<(), Error> {
        std::fs::create_dir_all(&self.folder)?;
        let new = self.folder.join(format!("{name}.tmp"));
        std::fs::write(&new, data)?;
        std::fs::rename(new, self.folder.join(name))?;
        self.given = None;
        self.stamp += 1;
        Ok(())
    }

    fn drop(&mut self, name: &str) -> Result<(), Error> {
        self.stamp += 1;
        match std::fs::remove_file(self.folder.join(name)) {
            Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(err.into()),
            _ => Ok(()),
        }
    }

    /// Keeps a picture; says so if others had to go for it.
    pub fn save_picture(&mut self, part: &str, png: &[u8]) -> Result<String, Error> {
        let shape = |png: &[u8]| -> Result<f64, Error> { png_size(png).map(|(w, h)| w as f64 / h as f64) };
        let new = shape(png)?;
        let fits = |file: PathBuf| std::fs::read(file).map_err(Error::from).and_then(|p| shape(&p)).is_ok_and(|s| (s - new).abs() < 0.02);
        if part != "idle" {
            if !self.has("idle") {
                return Err("Choose a main picture first.".into());
            }
            if !fits(self.picture("idle")) {
                return Err("This picture has another shape than the main one. All of them must be framed the same, or the figure would jump.".into());
            }
            self.write(&format!("{part}.png"), png)?;
            self.drop(MODEL)?;
            return Ok(String::new());
        }
        let others: Vec<&str> = PARTS[1..].iter().map(|p| p.0).filter(|p| self.has(p) && !fits(self.picture(p))).collect();
        self.write("idle.png", png)?;
        self.drop(MODEL)?;
        for part in &others {
            self.drop(&format!("{part}.png"))?;
        }
        Ok(if others.is_empty() { "" } else { "The other pictures had another shape than this one, so they were taken out." }.into())
    }

    pub fn remove_picture(&mut self, part: &str) -> Result<(), Error> {
        self.drop(&format!("{part}.png"))
    }

    /// Keeps a model that can be drawn.
    pub fn save_model(&mut self, text: &str) -> Result<(), Error> {
        Figure::read(text, Some(64.0), 0.0, Chance(1)).map_err(|e| format!("That model cannot be shown: {e}"))?;
        self.write(MODEL, text.as_bytes())
    }

    /// Back to the pictures under the model.
    pub fn drop_model(&mut self) -> Result<(), Error> {
        self.drop(MODEL)
    }

    /// Back to Nikki.
    pub fn reset(&mut self) -> Result<(), Error> {
        self.given = None;
        self.drop(MODEL)?;
        PARTS.iter().try_for_each(|p| self.drop(&format!("{}.png", p.0)))
    }

    pub fn hidden(&self) -> f64 {
        self.kept.cut
    }

    pub fn cut(&mut self, share: f64) -> Result<(), Error> {
        if share != self.kept.cut {
            self.kept.cut = share;
            let given = self.given.take();
            let text = serde_json::to_vec(&self.kept)?;
            self.write("look.json", &text)?;
            self.given = given;
        }
        Ok(())
    }
}

pub fn nikki(tall: f64, cut: f64, chance: Chance) -> Result<Shown, Error> {
    Ok(Shown::Rig(Box::new(Figure::read(NIKKI, Some(tall), cut, chance)?)))
}
