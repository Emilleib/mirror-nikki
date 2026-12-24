//! Which screens show an app in full screen. macOS does not say, and goes on reporting the Dock's space as taken there, so this is
//! judged by the windows in view. It tells of a change only when that is over, while the windows show it from the start.
use crate::system::place::Area;

const SLOW: f64 = 250.0; // milliseconds between two looks
const FAST: f64 = 40.0; // while something changes
const SPAN: f64 = 1500.0; // how long that is expected after each sign of it
const CALM: f64 = 160.0;
const LONGEST: f64 = 2500.0; // out of sight

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum View {
    Full, // an app covers it
    Desk, // the Dock is there
    Both, // one slides out as the other comes in
    Neither, // for a moment in a change
}

/// What is in view on a screen, by the outlines of the apps' windows and of the Dock's. One app in full screen can be several
/// windows, so they are judged together.
pub fn view(screen: Area, apps: &[Area], dock: &[Area]) -> View {
    let docked = dock.iter().any(|d| crate::system::place::overlap(*d, screen).is_some());
    match (filled(screen, apps), docked) {
        (true, true) => View::Both,
        (true, false) => View::Full,
        (false, true) => View::Desk,
        (false, false) => View::Neither,
    }
}

/// Whether windows cover it from below the menu bar down to its last pixels.
fn filled(screen: Area, windows: &[Area]) -> bool {
    const COLUMNS: i32 = 40;
    let (first, last) = (screen.y as f64 + 60.0, (screen.y + screen.height) as f64 - 3.0);
    (0..=20).all(|row| {
        let y = first + (last - first) * row as f64 / 20.0;
        let hits = (0..COLUMNS).filter(|c| {
            let x = screen.x as f64 + screen.width as f64 * (*c as f64 + 0.5) / COLUMNS as f64;
            windows.iter().any(|w| x >= w.x as f64 && x < (w.x + w.width) as f64 && y >= w.y as f64 && y < (w.y + w.height) as f64)
        });
        hits.count() as i32 * 20 >= COLUMNS * 19
    })
}

struct Seen {
    screen: Area,
    view: View,
    since: f64,
    settled: Option<View>, // the last that was sure
}

#[derive(Default)]
pub struct Desktops {
    /// The screens in full screen.
    pub full: Vec<Area>,
    /// An app in full screen comes or goes: nobody should see the figure change places meanwhile.
    pub moving: bool,
    began: f64, // to move
    seen: Vec<Seen>,
    until: f64, // looks are fast
    next: f64,
}

impl Desktops {
    /// Whether it is time for a look.
    pub fn due(&self, now: f64) -> bool {
        now >= self.next
    }

    pub fn weigh(&mut self, now: f64, views: &[(Area, View)]) {
        let covers = |v: View| matches!(v, View::Full | View::Both);
        let (mut full, mut calm) = (Vec::new(), true);
        self.seen.retain(|s| views.iter().any(|(screen, _)| *screen == s.screen));
        for &(screen, view) in views {
            let at = self.seen.iter().position(|s| s.screen == screen).unwrap_or_else(|| {
                self.seen.push(Seen { screen, view, since: now, settled: None });
                self.until = now + SPAN;
                self.seen.len() - 1
            });
            let seen = &mut self.seen[at];
            if seen.view != view {
                if (covers(seen.view) || covers(view)) && !self.moving {
                    (self.moving, self.began) = (true, now);
                }
                (seen.view, seen.since) = (view, now);
                self.until = now + SPAN;
            }
            // Both in view: on the way from the one that was there to the other.
            let target = if view == View::Both { seen.settled != Some(View::Full) } else { view == View::Full };
            // Going up needs a moment's proof, going down none: only full screen covers everything.
            let age = now - seen.since;
            let sure = target || age >= if view == View::Neither { 300.0 } else { 80.0 };
            if if sure { target } else { self.full.contains(&screen) } {
                full.push(screen);
            }
            if view == View::Full || view == View::Desk && sure {
                seen.settled = Some(view);
            }
            // Both is mid-change, unless it stays so: the Dock called up over full screen.
            calm &= sure && age >= if view == View::Both { 900.0 } else { CALM };
        }
        calm &= self.full == full; // shown again only after the move, not with it
        self.full = full;
        self.moving &= !calm && now - self.began < LONGEST;
        self.next = now + if now < self.until { FAST } else { SLOW };
    }
}

#[cfg(test)]
mod tests {
    use super::View::*;
    use super::*;

    const SCREEN: Area = Area { x: 0, y: 0, width: 1512, height: 982 };

    fn w(x: i32, y: i32, width: i32, height: i32) -> Area {
        Area { x, y, width, height }
    }

    #[test]
    fn what_covers_a_screen() {
        let strips = [w(0, 33, 1512, 41), w(0, 74, 1512, 40), w(0, 33, 1512, 117), w(0, 114, 1512, 868)]; // one app, as a real Mac tells it
        for (windows, full, what) in [
            (&[w(0, 0, 1512, 982)][..], true, "whole"), (&[w(0, 37, 1512, 945)], true, "below a notch"),
            (&[w(758, 0, 754, 982), w(0, 0, 750, 982)], true, "split view"), (&strips, true, "in strips"), (&strips[..3], false, "toolbars alone"),
            (&[w(0, 33, 1512, 909)], false, "above a small Dock"), (&[w(0, 600, 1512, 500)], false, "half off the bottom"),
            (&[w(0, 0, 750, 982)], false, "half"), (&[w(1512, 0, 1512, 982)], false, "another screen"), (&[], false, "nothing"),
        ] {
            assert_eq!(filled(SCREEN, windows), full, "{what}");
        }
        assert_eq!(view(SCREEN, &strips, &[w(300, 910, 900, 72)]), Both);
        assert_eq!(view(SCREEN, &strips, &[w(1812, 910, 900, 72)]), Full);
    }

    /// Plays views, each for so many milliseconds; gives when `full` and `moving` changed.
    fn play(script: &[(View, i32)]) -> (Vec<(bool, i32)>, Vec<(bool, i32)>) {
        let (mut d, mut moves, mut hidden) = (Desktops::default(), Vec::new(), Vec::new());
        let mut now = 0;
        for (view, long) in script {
            for _ in 0..long / 10 {
                let before = (!d.full.is_empty(), d.moving);
                if d.due(now as f64) {
                    d.weigh(now as f64, &[(SCREEN, *view)]);
                }
                if before.0 == d.full.is_empty() { moves.push((!before.0, now)) }
                if before.1 != d.moving { hidden.push((d.moving, now)) }
                now += 10;
            }
        }
        (moves, hidden)
    }

    fn turns(all: &[(bool, i32)]) -> Vec<bool> {
        all.iter().map(|m| m.0).collect()
    }

    #[test]
    fn it_moves_once_and_out_of_sight() {
        for (script, up) in [(&[(Desk, 2000), (Both, 400), (Full, 3000)][..], false), (&[(Full, 2000), (Both, 400), (Desk, 3000)], true), (&[(Full, 2000), (Neither, 3000)], true), (&[(Desk, 2000), (Neither, 100), (Full, 3000)], false)] {
            let (moves, hidden) = play(script);
            assert_eq!(turns(&moves), if up { vec![true, false] } else { vec![true] }, "{script:?}");
            assert_eq!(turns(&hidden), [true, false], "{script:?}");
            let moved = moves.last().unwrap().1;
            assert!((2000..2700).contains(&moved) && hidden[0].1 <= moved && moved < hidden[1].1, "{script:?}: {moves:?} {hidden:?}");
        }
    }

    #[test]
    fn a_flicker_moves_nothing() {
        for script in [&[(Full, 2000), (Neither, 150), (Full, 2000)][..], &[(Full, 2000), (Desk, 30), (Full, 2000)], &[(Full, 2000), (Both, 4000)]] {
            let (moves, hidden) = play(script);
            assert_eq!(moves[0], (true, 0));
            assert!(moves.len() == 1 || script[1].0 == Both, "{script:?}: {moves:?}");
            assert!(hidden.len() % 2 == 0, "never hidden for good: {hidden:?}");
        }
        assert_eq!(play(&[(Desk, 1000), (Neither, 200), (Desk, 1000)]), (vec![], vec![]));
    }

    #[test]
    fn it_is_never_away_for_long() {
        let flicker: Vec<_> = (0..100).map(|i| (if i % 2 == 0 { Full } else { Desk }, 60)).collect();
        let (_, hidden) = play(&flicker);
        assert!(hidden.chunks(2).all(|h| h.len() < 2 || h[1].1 - h[0].1 <= 2600), "{hidden:?}");
    }
}
