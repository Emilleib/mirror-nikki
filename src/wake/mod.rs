//! The wake word: a phrase of the user's own choice that presses the microphone. The sound stays on this computer and is
//! not kept; of the three times the phrase is said, only numbers about how it sounded are.
pub mod ear;

use crate::Error;
use crate::chat::service::Wake;
use crate::modules::Store;
use crate::panel::theme::{Look, color};
use crate::sound::Open;
use ear::{Finder, Mark, Phrase, STEP, Take, Unfit, take};
use egui::{RichText, Ui};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

pub const ID: &str = "wake";
const TIMES: usize = 3;
const APART: f32 = 0.8; // two that are farther from each other are not the same phrase
const TAIL: usize = 16_000 / 2; // the phrase is found up to this long after it ended: what was said meanwhile goes on to the service
const AGAIN: Duration = Duration::from_secs(20); // until a microphone that failed is tried again
/// How unusual a sound must be, by how easily it should wake.
const STRICT: [(&str, f32); 3] = [("Rarely", 7.2), ("Normal", 6.6), ("Easily", 6.0)];

#[derive(Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    takes: Vec<Vec<Vec<Vec<f32>>>>, // each at several shifts, some marks, each of 96 numbers
    ease: usize,
}

impl Default for Kept {
    fn default() -> Self {
        Kept { takes: Vec::new(), ease: 1 }
    }
}

impl Kept {
    fn phrase(&self) -> Option<Arc<Phrase>> {
        let one = |t: &Vec<Vec<f32>>| t.iter().map(|m| Mark::try_from(m.as_slice()).ok()).collect::<Option<Vec<Mark>>>().filter(|t| (1..60).contains(&t.len()));
        let takes: Option<Vec<Take>> = self.takes.iter().map(|t| t.iter().map(one).collect()).collect();
        takes.filter(|t| t.len() == TIMES && t.iter().all(|t| !t.is_empty())).map(|t| Arc::new(Phrase::new(&t)))
    }
}

enum Told {
    Speak, // the microphone is open
    Took(Result<(Take, f32), Unfit>),
    Woke(Open),
    Trouble(String),
}

/// A thread at the microphone. It ends when this is dropped.
struct Work {
    end: Arc<AtomicBool>,
    news: Receiver<Told>,
}

impl Drop for Work {
    fn drop(&mut self) {
        self.end.store(true, Relaxed);
    }
}

impl Work {
    fn start(wake: Wake, work: impl FnOnce(&AtomicBool, &dyn Fn(Told)) -> Result<(), Error> + Send + 'static) -> Self {
        let end = Arc::new(AtomicBool::new(false));
        let (tell, news): (Sender<Told>, _) = channel();
        let over = end.clone();
        std::thread::spawn(move || {
            let tell = |told| {
                let _ = tell.send(told);
                wake();
            };
            if let Err(err) = work(&over, &tell) {
                tell(Told::Trouble(err.to_string()));
            }
        });
        Work { end, news }
    }
}

/// Waits for the phrase, and then hands over the microphone as it is.
fn watch(phrase: Arc<Phrase>, strict: f32, end: &AtomicBool, tell: &dyn Fn(Told)) -> Result<(), Error> {
    let mut finder = Finder::new(phrase, strict);
    let mut open = Open::start()?;
    let mut last: Vec<i16> = Vec::new();
    while !end.load(Relaxed) {
        let Some(new) = open.next(Duration::from_millis(200))? else { continue };
        let found = finder.hear(&new);
        last.extend(new);
        last.drain(..last.len().saturating_sub(TAIL));
        if found {
            open.before = last;
            tell(Told::Woke(open));
            break;
        }
    }
    Ok(())
}

/// Hears the phrase once.
fn learn(end: &AtomicBool, tell: &dyn Fn(Told)) -> Result<(), Error> {
    let mut open = Open::start()?;
    let mut sound: Vec<i16> = Vec::new();
    let mut told = false;
    while !end.load(Relaxed) {
        let Some(new) = open.next(Duration::from_millis(200))? else { continue };
        sound.extend(new);
        if !told && sound.len() > 3 * STEP {
            told = true; // the first moment of many a microphone is a click
            sound.clear();
            tell(Told::Speak);
        }
        if told && (over(&sound) || sound.len() > 6 * 16_000) {
            tell(Told::Took(take(&sound)));
            break;
        }
    }
    Ok(())
}

/// Whether something was said, and then nothing for most of a second.
fn over(sound: &[i16]) -> bool {
    let loud: Vec<f32> = sound.chunks_exact(1600).map(|c| (c.iter().map(|s| (*s as f32).powi(2)).sum::<f32>() / 1600.0).sqrt()).collect();
    let least = loud.iter().copied().fold(f32::MAX, f32::min);
    let peak = loud.iter().copied().fold(0.0, f32::max);
    peak > (least * 4.0).max(150.0) && loud.len() > 8 && loud[loud.len() - 8..].iter().all(|l| *l < (peak * 0.1).max(least * 2.5))
}

pub struct Waker {
    store: Store,
    kept: Kept,
    phrase: Option<Arc<Phrase>>,
    wake: Wake,
    watch: Option<Work>,
    learning: Option<Work>,
    speak: bool,
    new: Vec<(Take, f32)>, // the phrase as it is being said anew
    says: Option<(bool, String)>, // and whether it is well
    trouble: Option<(String, Instant)>,
}

impl Waker {
    pub fn new(folder: &Path, wake: Wake) -> Self {
        let store = Store::File(folder.join("kept").join(format!("{ID}.json")));
        let (kept, says) = match store.read() {
            Ok(kept) => (kept.and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default(), None),
            Err(err) => (Kept::default(), Some((false, err.to_string()))),
        };
        Waker { store, phrase: kept.phrase(), kept, wake, watch: None, learning: None, speak: false, new: Vec::new(), says, trouble: None }
    }

    fn keep(&mut self) {
        self.watch = None; // it begins again, with what is new
        self.phrase = self.kept.phrase();
        let kept = serde_json::to_value(&self.kept).map_err(Error::from).and_then(|v| self.store.write(&v));
        if let Err(err) = kept {
            self.says = Some((false, format!("It could not be kept: {err}")));
        }
    }

    /// Whether there is something new to see, and the microphone once the phrase was said. `free`: nothing is being said or heard.
    pub fn work(&mut self, free: bool) -> (bool, Option<Open>) {
        let mut new = false;
        while let Some(told) = self.learning.as_ref().and_then(|l| l.news.try_recv().ok()) {
            new = true;
            match told {
                Told::Speak => self.speak = true,
                Told::Took(Ok(one)) => self.took(one),
                Told::Took(Err(why)) => {
                    self.stop();
                    self.says = Some((false, match why {
                        Unfit::Quiet => "I heard nothing.",
                        Unfit::Short => "That was very short. A longer phrase works better.",
                        Unfit::Long => "That was long. Two or three words are enough.",
                    }.into()));
                }
                Told::Trouble(why) => {
                    self.stop();
                    self.says = Some((false, why));
                }
                Told::Woke(_) => {}
            }
        }
        if !free || self.learning.is_some() {
            self.watch = None;
        } else if self.watch.is_none() && self.trouble.as_ref().is_none_or(|t| t.1.elapsed() > AGAIN) && let Some(phrase) = self.phrase.clone() {
            let strict = STRICT[self.kept.ease.min(2)].1;
            self.watch = Some(Work::start(self.wake.clone(), move |end, tell| watch(phrase, strict, end, tell)));
        }
        match self.watch.as_ref().map(|w| w.news.try_recv()) {
            Some(Ok(Told::Woke(open))) => {
                (self.watch, self.trouble) = (None, None);
                (true, Some(open))
            }
            Some(Ok(Told::Trouble(why))) => {
                (self.watch, self.trouble) = (None, Some((why, Instant::now())));
                (true, None)
            }
            _ => (new, None),
        }
    }

    fn stop(&mut self) {
        (self.learning, self.speak) = (None, false);
    }

    fn took(&mut self, one: (Take, f32)) {
        self.stop();
        self.new.push(one);
        let takes: Vec<Take> = self.new.iter().map(|n| n.0.clone()).collect();
        if self.new.len() > 1 && Phrase::new(&takes).apart() > APART {
            self.new.pop();
            self.says = Some((false, "That sounded different. Say it the same way again.".into()));
            return;
        }
        self.says = None;
        if self.new.len() == TIMES {
            let short = self.new.iter().map(|n| n.1).sum::<f32>() / (TIMES as f32) < 0.6;
            self.kept.takes = takes.iter().map(|t| t.iter().map(|t| t.iter().map(|m| m.iter().map(|x| (x * 100.0).round() / 100.0).collect()).collect()).collect()).collect();
            self.new.clear();
            self.says = Some((true, if short { "Ready, but a phrase this short is easily missed or mistaken. “Hey” in front of it helps." } else { "Ready. Say it now to try." }.into()));
            self.keep();
        }
    }

    pub fn page(&mut self, ui: &mut Ui, look: Look, name: &str) {
        let small = |text: &str, tone: [f32; 3]| egui::Label::new(RichText::new(text).small().color(color(tone))).wrap();
        let set = !self.kept.takes.is_empty();
        let begun = self.learning.is_some() || !self.new.is_empty();
        if !set || begun {
            ui.label(format!("Say a phrase {TIMES} times, such as “Hey {name}”."));
            ui.add(small("Any language will do. Two or three words work best. Say it as you will later, and where you will.", look.muted));
        } else {
            ui.label("Say your phrase, and then what you want.");
            ui.add(small("It works like the microphone's button.", look.muted));
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if self.learning.is_some() {
                ui.label(RichText::new(if self.speak { "Say it now…" } else { "One moment…" }).color(color(look.text)).strong());
                if ui.button("Cancel").clicked() {
                    self.stop();
                    (self.new, self.says) = (Vec::new(), None);
                }
                return;
            }
            let says = match self.new.len() {
                0 if set => "Say it anew".to_string(),
                at => format!("Record {} of {TIMES}", at + 1),
            };
            if ui.button(says).clicked() {
                self.says = None;
                self.watch = None;
                self.learning = Some(Work::start(self.wake.clone(), learn));
            }
            if begun && ui.button("Cancel").clicked() {
                (self.new, self.says) = (Vec::new(), None);
            } else if set && !begun && ui.button("Forget it").clicked() {
                (self.kept.takes, self.says) = (Vec::new(), None);
                self.keep();
            }
        });
        if let Some((well, says)) = &self.says {
            ui.add(small(says, if *well { look.text } else { look.danger }));
        }
        if let Some((why, _)) = &self.trouble && set {
            ui.add(small(why, look.danger));
        }
        if set && !begun {
            ui.add_space(6.0);
            ui.spacing_mut().interact_size.y = 36.0;
            ui.horizontal(|ui| {
                ui.label("Wakes");
                for (at, (name, _)) in STRICT.iter().enumerate() {
                    if ui.selectable_label(self.kept.ease == at, RichText::new(*name).color(color(look.text))).clicked() && self.kept.ease != at {
                        self.kept.ease = at;
                        self.keep();
                    }
                }
            });
        }
        ui.add_space(6.0);
        ui.add(small("While this is on, the microphone stays open. Until the phrase is heard, the sound stays on this computer and is not kept. Others who say the phrase may wake it too.", look.muted));
    }
}
