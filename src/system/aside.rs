//! When a figure that stepped aside comes back: once the pointer has left its place.
use crate::system::place::Area;
use std::time::Duration;

const GONE: Duration = Duration::from_millis(600); // the pointer must stay away this long, so that a short slip does not count
const OFTEN: Duration = Duration::from_millis(600); // between two times of feeling for it
const SELDOM: Duration = Duration::from_millis(1800); // the same while it rests
const FELT: Duration = Duration::from_millis(150); // it is told of within a few milliseconds if it is there

/// What to do next.
#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Next {
    Stay,
    Feel, // be there for the pointer for a moment
    Back,
}

/// Where the system always knows the pointer, it is asked. Wayland tells of it only over one's own windows, and clicks go through this
/// one: so it feels for the pointer now and then, by taking clicks again until it hears of the pointer or a moment has passed.
pub struct Aside {
    left: Option<Duration>, // since when the pointer is elsewhere
    feeling: Option<Duration>, // since when
    next: Duration,
    gap: Duration,
    last: Option<(i32, i32)>,
}

impl Aside {
    pub fn new(now: Duration) -> Self {
        Aside { left: None, feeling: None, next: now + OFTEN, gap: OFTEN, last: None }
    }

    /// Where the pointer is known, if it is.
    pub fn known(&mut self, now: Duration, pointer: Option<(i32, i32)>, at: Area) -> Next {
        let there = pointer.is_none_or(|(x, y)| (at.x..at.x + at.width).contains(&x) && (at.y..at.y + at.height).contains(&y));
        if there {
            self.left = None;
            return Next::Stay;
        }
        if now - *self.left.get_or_insert(now) >= GONE { Next::Back } else { Next::Stay }
    }

    /// Where it is not.
    pub fn unknown(&mut self, now: Duration) -> Next {
        match self.feeling {
            Some(since) if now - since >= FELT => Next::Back,
            None if now >= self.next => {
                self.feeling = Some(now);
                Next::Feel
            }
            _ => Next::Stay,
        }
    }

    /// The pointer was felt there. Whether clicks should go through again.
    pub fn felt(&mut self, now: Duration, pointer: (i32, i32)) -> bool {
        self.gap = if self.last == Some(pointer) { (self.gap * 2).min(SELDOM) } else { OFTEN };
        (self.last, self.next) = (Some(pointer), now + self.gap);
        self.feeling.take().is_some()
    }

    /// How soon it wants to be asked again.
    pub fn wait(&self, now: Duration) -> Duration {
        self.feeling.map_or(self.next, |f| f + FELT).saturating_sub(now)
    }
}
