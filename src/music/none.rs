//! macOS lets no ordinary app see or steer the players of others.
use super::{Do, Player};
use crate::Error;

pub const HERE: bool = false;

pub struct Line;

impl Line {
    pub fn open() -> Result<Self, Error> {
        Err("players cannot be reached on this system".into())
    }

    pub fn players(&mut self) -> Result<Vec<Player>, Error> {
        Ok(Vec::new())
    }

    pub fn act(&mut self, _: &str, _: Do) -> Result<(), Error> {
        Ok(())
    }
}
