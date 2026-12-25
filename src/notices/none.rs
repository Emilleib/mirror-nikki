//! macOS and Windows let no ordinary app see the notifications of others; HACKING.md says why no way around that is taken.
use super::Teller;

pub const HERE: bool = false;

pub struct Watch;

impl Watch {
    pub(super) fn start(_: Teller) -> Self {
        Watch
    }
}
