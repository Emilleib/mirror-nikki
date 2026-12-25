//! Keys that work in every app. Where a system gives them to an app, `window/` registers them; elsewhere the desktop runs `--talk`.
use std::fmt;

/// Whether the app can register them itself. A Wayland desktop lets none do so by the way this app takes there.
pub const OWN: bool = !cfg!(target_os = "linux");

/// Until another is chosen: M for the microphone. With the space bar, macOS changes the keyboard's language.
pub const USUAL: Shortcut = Shortcut { ctrl: true, alt: true, shift: false, command: false, key: 'M' };

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shortcut {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub command: bool, // the key with Windows' sign there
    pub key: char, // A to Z, 0 to 9 or a space
}

const NAMES: [&str; 4] = if cfg!(target_os = "macos") { ["Control", "Option", "Shift", "Command"] } else { ["Ctrl", "Alt", "Shift", "Win"] };

impl Shortcut {
    /// What was pressed, if it can be one: two keys to hold, so that it takes nothing from other apps by accident.
    pub fn pressed(key: egui::Key, mods: egui::Modifiers) -> Result<Self, String> {
        let name = if key == egui::Key::Space { " " } else { key.name() };
        let mut letters = name.chars();
        let key = letters.next().filter(|c| letters.next().is_none() && (c.is_ascii_uppercase() || c.is_ascii_digit() || *c == ' '));
        let it = Shortcut { ctrl: mods.ctrl, alt: mods.alt, shift: mods.shift, command: mods.mac_cmd, key: key.unwrap_or('?') };
        let held = [it.ctrl, it.alt, it.shift, it.command].into_iter().filter(|h| *h).count();
        if key.is_none() || held < 2 || !(it.ctrl || it.command) {
            return Err(format!("Hold {} and {} together with a letter, a digit or the space bar.", NAMES[0], NAMES[1]));
        }
        Ok(it)
    }

    pub fn read(text: &str) -> Option<Self> {
        let mut parts: Vec<&str> = text.split('+').collect();
        let key = match parts.pop()? {
            "Space" => ' ',
            one if one.len() == 1 => one.chars().next()?,
            _ => return None,
        };
        let mut has = |name: &str| parts.iter().position(|p| *p == name).map(|at| parts.remove(at)).is_some();
        let it = Shortcut { ctrl: has("Ctrl"), alt: has("Alt"), shift: has("Shift"), command: has("Command"), key };
        (parts.is_empty() && (key.is_ascii_uppercase() || key.is_ascii_digit() || key == ' ')).then_some(it)
    }

    fn with(&self, names: [&str; 4]) -> String {
        let held = [self.ctrl, self.alt, self.shift, self.command].into_iter().zip(names).filter(|h| h.0).map(|h| h.1.to_string());
        held.chain([if self.key == ' ' { "Space".into() } else { self.key.to_string() }]).collect::<Vec<_>>().join("+")
    }

    /// As it is kept, the same on every system.
    pub fn kept(&self) -> String {
        self.with(["Ctrl", "Alt", "Shift", "Command"])
    }

    /// The number macOS has for the key, by where it is on a keyboard.
    pub fn place(&self) -> u32 {
        const PLACES: [(char, u32); 37] = [('A', 0), ('S', 1), ('D', 2), ('F', 3), ('H', 4), ('G', 5), ('Z', 6), ('X', 7), ('C', 8), ('V', 9), ('B', 11), ('Q', 12), ('W', 13), ('E', 14), ('R', 15), ('Y', 16), ('T', 17), ('1', 18), ('2', 19), ('3', 20), ('4', 21), ('6', 22), ('5', 23), ('9', 25), ('7', 26), ('8', 28), ('0', 29), ('O', 31), ('U', 32), ('I', 34), ('P', 35), ('L', 37), ('J', 38), ('K', 40), ('N', 45), ('M', 46), (' ', 49)];
        PLACES.iter().find(|p| p.0 == self.key).map_or(49, |p| p.1)
    }
}

/// As the user reads it.
impl fmt::Display for Shortcut {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.with(NAMES))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Key, Modifiers};

    #[test]
    fn shortcuts() {
        let both = Modifiers { ctrl: true, alt: true, ..Default::default() };
        let space = Shortcut::pressed(Key::Space, both).unwrap();
        assert_eq!((space.kept().as_str(), space.place()), ("Ctrl+Alt+Space", 49));
        for key in ('A'..='Z').chain('0'..='9') {
            let one = Shortcut::pressed(Key::from_name(&key.to_string()).unwrap(), both).unwrap();
            assert_eq!(Shortcut::read(&one.kept()), Some(one));
            assert!(one.place() != 49, "{key} has a place");
        }
        assert_eq!(Shortcut::read(&USUAL.kept()), Some(USUAL));
        assert!(Shortcut::pressed(Key::K, Modifiers::CTRL).is_err() && Shortcut::pressed(Key::K, Modifiers { alt: true, shift: true, ..Default::default() }).is_err());
        assert!(Shortcut::pressed(Key::Enter, both).is_err());
        for bad in ["", "Ctrl", "Ctrl+", "Ctrl+Alt+k", "Ctrl+Meta+K", "Ctrl+Ctrl+K"] {
            assert_eq!(Shortcut::read(bad), None, "{bad}");
        }
    }
}
