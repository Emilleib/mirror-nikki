//! Expressions: the assistant names a face in square brackets before what it says, `[smile] Good morning.` Here such marks are taken
//! out of the text, and here is which face shows and for how long. Any module can ask for one with `app.face`.
use regex_lite::Regex;
use std::cell::{Cell, RefCell};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

pub const ID: &str = "expressions";
const SHOWN: Duration = Duration::from_millis(4500); // without a voice, or when a module asked for it
const AFTER: Duration = Duration::from_millis(1500); // once the last word is said

thread_local! {
    static CAN: RefCell<[Vec<(String, String)>; 2]> = const { RefCell::new([Vec::new(), Vec::new()]) }; // faces and gestures of the figure on show
    static STRENGTH: Cell<f64> = const { Cell::new(2.0) };
    static ASKED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// What the figure on show can do, each with what it is for.
pub fn can(names: [Vec<(String, String)>; 2]) {
    CAN.set(names);
}

pub fn all() -> [Vec<(String, String)>; 2] {
    CAN.with_borrow(Clone::clone)
}

pub fn set_strength(strength: f64) {
    STRENGTH.set(if strength.is_finite() { strength.clamp(0.0, 3.0) } else { 2.0 });
}

pub fn ask(name: &str) {
    ASKED.with_borrow_mut(|a| if a.len() < 8 { a.push(name.to_lowercase()) });
}

/// Other words for them that models come up with.
const ALIKE: [(&str, &str); 24] = [
    ("happy", "smile"), ("smiling", "smile"), ("smiles", "smile"), ("warm", "smile"), ("pleased", "smile"), ("proud", "smile"), ("excited", "laugh"), ("amused", "laugh"), ("laughing", "laugh"), ("laughs", "laugh"),
    ("joy", "laugh"), ("annoyed", "angry"), ("frown", "angry"), ("sorry", "sad"), ("sympathetic", "sad"), ("disappointed", "sad"), ("shocked", "surprised"), ("surprise", "surprised"),
    ("worried", "nervous"), ("concerned", "nervous"), ("anxious", "nervous"), ("relief", "relieved"), ("nods", "nod"), ("curious", "tilt"),
];

static MARK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[ \t]*\[\s*([A-Za-z]{2,16})(?:[\s,/+&]+([A-Za-z]{2,16}))?\s*\]:?[ \t]*").unwrap());
static BEGUN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[ \t]*\[[A-Za-z\s,/+&]{0,36}$").unwrap());

/// The names that marks can have, for as long as a reply takes; none while Expressions is off or the figure has no faces.
#[derive(Clone, Default)]
pub struct Marks(Vec<String>);

impl Marks {
    pub fn now() -> Self {
        Marks(CAN.with_borrow(|c| c.iter().flatten().map(|n| n.0.clone()).collect()))
    }

    /// One more, for something else than a face.
    pub fn add(&mut self, name: &str) {
        self.0.push(name.into());
    }

    fn known(&self, word: &str) -> Option<String> {
        let word = word.to_lowercase();
        let has = |w: &str| self.0.iter().any(|n| n == w);
        if has(&word) { Some(word) } else { ALIKE.iter().find(|a| a.0 == word && has(a.1)).map(|a| a.1.into()) }
    }

    /// The text without its marks, and what they name. A word in brackets that is no face stays, unless it stands where a mark would.
    pub fn split(&self, text: &str) -> (String, Vec<String>) {
        if self.0.is_empty() {
            return (text.into(), Vec::new());
        }
        let (mut out, mut names, mut from) = (String::new(), Vec::new(), 0);
        for found in MARK.captures_iter(text) {
            let whole = found.get(0).unwrap();
            let known: Vec<String> = [1, 2].iter().filter_map(|i| self.known(found.get(*i)?.as_str())).collect();
            let before = out.len();
            out += &text[from..whole.start()];
            let first = out.trim_end().chars().next_back().is_none_or(|c| ".!?…。！？".contains(c)) || out.ends_with('\n');
            if known.is_empty() && !(first && whole.as_str().chars().all(|c| !c.is_uppercase())) {
                out.truncate(before);
                out += &text[from..whole.end()];
            } else if !out.is_empty() && !out.ends_with(char::is_whitespace) && !text[whole.end()..].starts_with(|c: char| c.is_whitespace() || ".,!?".contains(c)) {
                out.push(' ');
            }
            from = whole.end();
            names.extend(known);
        }
        (out + &text[from..], names)
    }

    /// The same while the text still grows: a mark that is only begun does not show.
    pub fn shown(&self, text: &str) -> String {
        let end = if self.0.is_empty() { None } else { BEGUN.find(text).map(|m| m.start()) };
        self.split(&text[..end.unwrap_or(text.len())]).0
    }
}

/// Which face shows.
#[derive(Default)]
pub struct Showing {
    face: Option<(String, Instant)>, // and until when
}

impl Showing {
    /// `named`: what the reply names by now; an empty name ends the face that shows. The gestures of it, to be made once, are given back, and the face itself if it shows already.
    pub fn work(&mut self, named: Vec<String>, speaking: bool, now: Instant) -> Vec<String> {
        let (mut gestures, asked) = (Vec::new(), ASKED.take());
        for name in asked.into_iter().chain(named) {
            if name.is_empty() {
                self.face = None;
                continue;
            }
            let again = self.face() == Some(&name);
            if CAN.with_borrow(|c| c[0].iter().any(|n| n.0 == name)) {
                self.face = Some((name.clone(), now + SHOWN));
            }
            if again || self.face() != Some(&name) {
                gestures.push(name);
            }
        }
        if let Some((_, until)) = &mut self.face {
            if speaking {
                *until = (*until).max(now + AFTER);
            } else if *until <= now {
                self.face = None;
            }
        }
        gestures
    }

    pub fn face(&self) -> Option<&str> {
        self.face.as_ref().map(|f| f.0.as_str())
    }

    pub fn strength(&self) -> f64 {
        STRENGTH.get()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_go_and_other_brackets_stay() {
        let marks = Marks(["smile", "sad", "nervous", "nod"].map(String::from).into());
        for (text, left, names) in [
            ("[smile] Good morning.", "Good morning.", &["smile"][..]),
            ("Hello. [Sad] I am sorry.", "Hello. I am sorry.", &["sad"]),
            ("Hello.[nod]Yes.", "Hello. Yes.", &["nod"]),
            ("[nod, happy] Of course!", "Of course!", &["nod", "smile"]),
            ("Take care [worried].", "Take care.", &["nervous"]),
            ("[smirk] Well.", "Well.", &[]),
            ("One.\n[smile] Two.", "One.\nTwo.", &["smile"]),
            ("He wrote it [sic] so.", "He wrote it [sic] so.", &[]),
            ("Press [Enter] now, then [1].", "Press [Enter] now, then [1].", &[]),
            ("[smile]: Good.", "Good.", &["smile"]),
            ("[smile]", "", &["smile"]),
        ] {
            let (is, named) = marks.split(text);
            assert_eq!((is.as_str(), named.iter().map(String::as_str).collect::<Vec<_>>()), (left, names.to_vec()), "{text}");
        }
        for (text, shown) in [("[smi", ""), ("Hello. [s", "Hello."), ("a [1", "a [1"), ("[smile] Good", "Good")] {
            assert_eq!(marks.shown(text), shown);
        }
        assert_eq!(Marks::default().split("[smile] Hi").0, "[smile] Hi");
    }

    #[test]
    fn a_face_stays_while_it_speaks() {
        can([vec![("smile".into(), "".into())], vec![("nod".into(), "".into())]]);
        let (mut it, start) = (Showing::default(), Instant::now());
        let after = |s: f32| start + Duration::from_secs_f32(s);
        assert_eq!(it.work(vec!["smile".into(), "nod".into()], true, start), ["nod"]);
        it.work(vec![], true, after(20.0));
        assert_eq!(it.face(), Some("smile"));
        it.work(vec![], false, after(21.0));
        assert_eq!(it.face(), Some("smile"));
        it.work(vec![], false, after(22.0));
        assert_eq!(it.face(), None);
        ask("Smile");
        it.work(vec![], false, after(30.0));
        assert_eq!(it.face(), Some("smile"));
        it.work(vec!["".into()], false, after(30.1));
        assert_eq!(it.face(), None);
        can(Default::default());
    }
}
