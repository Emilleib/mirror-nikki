//! Windows knows the players itself: the same ones that its volume panel shows.
use super::{Do, Player, name_of};
use crate::Error;
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session, GlobalSystemMediaTransportControlsSessionManager as Manager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
};
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};

pub const HERE: bool = true;

pub struct Line(Manager);

impl Line {
    pub fn open() -> Result<Self, Error> {
        // SAFETY: on the thread that uses it all. A second time does nothing, and it stays for as long as the thread.
        let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
        let manager = Manager::RequestAsync().and_then(|m| m.join()).map_err(|e| format!("Windows does not show its players ({}).", e.code()))?;
        Ok(Line(manager))
    }

    /// Each with its id; a program may have several.
    fn sessions(&self) -> Result<Vec<(String, Session)>, Error> {
        let mut all: Vec<(String, Session)> = Vec::new();
        let given = self.0.GetSessions()?;
        for at in 0..given.Size()? {
            let session = given.GetAt(at)?;
            let id = session.SourceAppUserModelId()?.to_string_lossy();
            let same = all.iter().filter(|o| o.0.split('\n').next() == Some(&id)).count();
            all.push((if same == 0 { id } else { format!("{id}\n{same}") }, session));
        }
        Ok(all)
    }

    pub fn players(&mut self) -> Result<Vec<Player>, Error> {
        // One that closes in this moment is left out.
        Ok(self.sessions()?.into_iter().filter_map(|(id, session)| player(id, &session).ok()).collect())
    }

    pub fn act(&mut self, id: &str, what: Do) -> Result<(), Error> {
        let (_, it) = self.sessions()?.into_iter().find(|s| s.0 == id).ok_or("that player is not there any more")?;
        let done = match what {
            Do::Play => it.TryPlayAsync()?,
            Do::Pause => it.TryPauseAsync()?,
            Do::Next => it.TrySkipNextAsync()?,
            Do::Previous => it.TrySkipPreviousAsync()?,
        };
        if done.join()? { Ok(()) } else { Err("the player refuses".into()) }
    }
}

fn player(id: String, session: &Session) -> windows::core::Result<Player> {
    let state = session.GetPlaybackInfo()?;
    let may = state.Controls()?;
    let can = [(Do::Play, may.IsPlayEnabled()?), (Do::Pause, may.IsPauseEnabled()?), (Do::Next, may.IsNextEnabled()?), (Do::Previous, may.IsPreviousEnabled()?)];
    let song = session.TryGetMediaPropertiesAsync()?.join()?;
    Ok(Player {
        name: name_of(id.split('\n').next().unwrap_or_default()),
        title: song.Title()?.to_string_lossy(),
        by: song.Artist()?.to_string_lossy(),
        playing: state.PlaybackStatus()? == Status::Playing,
        can: can.into_iter().filter(|c| c.1).map(|c| c.0).collect(),
        id,
    })
}
