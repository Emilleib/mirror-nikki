//! Her voice and her ears. What a system does for sound is in `device`.
#[cfg(target_os = "macos")]
#[path = "mac.rs"]
mod device;
#[cfg(target_os = "linux")]
#[path = "pulse.rs"]
mod device;
#[cfg(windows)]
#[path = "windows.rs"]
mod device;

use crate::Error;
use crate::chat::service::Wake;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const RATE: u32 = 16_000; // of what is recorded
const LONGEST: Duration = Duration::from_secs(55);
const SILENCE: Duration = Duration::from_millis(1600);
const LOUD: f32 = 0.015;
const AHEAD: u32 = 80; // milliseconds of sound the server holds, so that her mouth keeps time and a stop is a stop
const LOOK: Duration = Duration::from_millis(25);

/// Sound as it is played: 16 bits a sample.
#[derive(Debug, PartialEq)]
pub struct Clip {
    pub channels: u8,
    pub rate: u32,
    pub samples: Vec<i16>,
}

impl Clip {
    /// Reads a wav. Services that stream one leave its lengths unknown, so they are not trusted.
    pub fn read(bytes: &[u8]) -> Result<Self, Error> {
        let wrong = "that is no wav this app can play";
        if bytes.len() < 12 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
            return Err(wrong.into());
        }
        let number = |at: usize, long: usize| bytes[at..at + long].iter().rev().fold(0u32, |n, b| n << 8 | *b as u32);
        let (mut at, mut kind) = (12, None);
        while at + 8 <= bytes.len() {
            let (name, long, from) = (&bytes[at..at + 4], number(at + 4, 4) as usize, at + 8);
            let to = from.saturating_add(long).min(bytes.len());
            if name == b"fmt " && to - from >= 16 {
                let tag = number(from, 2);
                let tag = if tag == 0xfffe && to - from >= 26 { number(from + 24, 2) } else { tag };
                kind = Some((tag, number(from + 2, 2), number(from + 4, 4), number(from + 14, 2)));
            } else if name == b"data" {
                let (tag, channels, rate, bits) = kind.ok_or(wrong)?;
                if !(1..=2).contains(&channels) || !(4000..=192_000).contains(&rate) {
                    return Err(wrong.into());
                }
                let data = &bytes[from..to];
                let whole = |x: f32| (x.clamp(-1.0, 1.0) * 32767.0) as i16;
                let samples: Vec<i16> = match (tag, bits) {
                    (1, 16) => data.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect(),
                    (1, 24) => data.chunks_exact(3).map(|b| i16::from_le_bytes([b[1], b[2]])).collect(),
                    (1, 32) => data.chunks_exact(4).map(|b| i16::from_le_bytes([b[2], b[3]])).collect(),
                    (3, 32) => data.chunks_exact(4).map(|b| whole(f32::from_le_bytes([b[0], b[1], b[2], b[3]]))).collect(),
                    _ => return Err(wrong.into()),
                };
                return Ok(Clip { channels: channels as u8, rate, samples });
            }
            at = to + (long & 1);
        }
        Err(wrong.into())
    }

    fn length(&self) -> Duration {
        Duration::from_secs_f64(self.samples.len() as f64 / self.channels as f64 / self.rate as f64)
    }
}

/// What was recorded, as a wav.
pub fn wav(samples: &[i16]) -> Vec<u8> {
    let long = samples.len() as u32 * 2;
    let mut out = Vec::with_capacity(44 + long as usize);
    out.extend(b"RIFF");
    out.extend((36 + long).to_le_bytes());
    out.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    out.extend(RATE.to_le_bytes());
    out.extend((RATE * 2).to_le_bytes());
    out.extend(b"\x02\0\x10\0data");
    out.extend(long.to_le_bytes());
    samples.iter().for_each(|s| out.extend(s.to_le_bytes()));
    out
}

/// How loud: 0 to 1.
fn level(samples: &[i16]) -> f32 {
    let sum: f32 = samples.iter().map(|s| (*s as f32 / 32768.0).powi(2)).sum();
    (sum / samples.len().max(1) as f32).sqrt()
}

/// Makes sound of a sentence.
pub type Voice = Box<dyn Fn(&str) -> Result<Vec<u8>, Error> + Send>;

#[derive(Default)]
struct State {
    batch: AtomicU64, // a stop moves it on: whatever belongs to an earlier one is dropped
    waiting: AtomicU64, // sentences not yet said
    mouth: AtomicU32,
    trouble: Mutex<Option<String>>,
}

/// Says sentences one after the other. The next one is made while one is said.
pub struct Speaker {
    state: Arc<State>,
    text: Sender<(u64, String)>,
}

impl Speaker {
    pub fn new(voice: Voice, wake: Wake) -> Self {
        let state = Arc::new(State::default());
        let (text, texts) = channel::<(u64, String)>();
        let (made, clips) = sync_channel::<(u64, Result<Clip, String>)>(0);
        let mine = state.clone();
        std::thread::spawn(move || for (batch, text) in texts {
            if batch == mine.batch.load(Relaxed) {
                let clip = voice(&text).and_then(|w| Clip::read(&w)).map_err(|e| e.to_string());
                if made.send((batch, clip)).is_err() {
                    return;
                }
            }
        });
        let mine = state.clone();
        std::thread::spawn(move || for (batch, clip) in clips {
            if batch != mine.batch.load(Relaxed) {
                continue;
            }
            let said = clip.map_err(Error::from).and_then(|clip| play(clip, |mouth| {
                mine.mouth.store(mouth.to_bits(), Relaxed);
                batch == mine.batch.load(Relaxed)
            }));
            mine.mouth.store(0, Relaxed);
            if batch != mine.batch.load(Relaxed) {
                continue;
            }
            match said {
                Ok(()) => drop(mine.waiting.fetch_sub(1, Relaxed)),
                Err(err) => { // told once, not after every sentence
                    mine.batch.fetch_add(1, Relaxed);
                    mine.waiting.store(0, Relaxed);
                    *mine.trouble.lock().unwrap() = Some(err.to_string());
                }
            }
            wake();
        });
        Speaker { state, text }
    }

    pub fn say(&self, text: String) {
        self.state.waiting.fetch_add(1, Relaxed);
        let _ = self.text.send((self.state.batch.load(Relaxed), text));
    }

    pub fn stop(&self) {
        self.state.batch.fetch_add(1, Relaxed);
        self.state.waiting.store(0, Relaxed);
    }

    pub fn busy(&self) -> bool {
        self.state.waiting.load(Relaxed) > 0
    }

    /// How far her mouth is open: 0 to 1.
    pub fn mouth(&self) -> f32 {
        f32::from_bits(self.state.mouth.load(Relaxed))
    }

    pub fn trouble(&self) -> Option<String> {
        self.state.trouble.lock().unwrap().take()
    }
}

impl Drop for Speaker {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Plays to the end, or until `go_on` says no. It is told all the while how loud it is.
pub fn play(clip: Clip, mut go_on: impl FnMut(f32) -> bool) -> Result<(), Error> {
    if clip.samples.is_empty() {
        return Ok(());
    }
    let frame = clip.channels as usize;
    let long = clip.length();
    let clip = Arc::new(clip);
    let mut playing = device::play(clip.clone())?;
    let begun = Instant::now();
    loop {
        if let Some(end) = playing.over() {
            return end;
        }
        if begun.elapsed() > long + Duration::from_secs(5) {
            return Err("The sound of this computer does not play.".into());
        }
        let at = begun.elapsed().saturating_sub(Duration::from_millis(AHEAD as u64)).as_secs_f64() * clip.rate as f64;
        let from = (at as usize * frame).min(clip.samples.len());
        let to = (from + clip.rate as usize / 40 * frame).min(clip.samples.len());
        if !go_on((level(&clip.samples[from..to]) * 6.0).min(1.0)) {
            return Ok(());
        }
        std::thread::sleep(LOOK);
    }
}

/// The microphone, open.
pub struct Open {
    pub before: Vec<i16>, // what was said just before, for whoever takes it over
    _recording: device::Recording,
    news: Receiver<Vec<i16>>,
    begun: Instant,
    works: bool,
}

impl Open {
    pub fn start() -> Result<Self, Error> {
        let (tell, news) = channel();
        Ok(Open { before: Vec::new(), _recording: device::record(tell)?, news, begun: Instant::now(), works: false })
    }

    /// What it hears next, if that comes within this time.
    pub fn next(&mut self, wait: Duration) -> Result<Option<Vec<i16>>, Error> {
        match self.news.recv_timeout(wait) {
            Ok(new) => {
                self.works = true;
                Ok(Some(new))
            }
            Err(RecvTimeoutError::Timeout) if !self.works && self.begun.elapsed() > Duration::from_secs(4) => Err("The microphone gives no sound.".into()),
            Err(RecvTimeoutError::Timeout) => Ok(None),
            Err(RecvTimeoutError::Disconnected) => Err("The microphone went away.".into()),
        }
    }
}

/// Records until `end` is set or they fall silent. None if nothing was said. A microphone that is `open` already came by the
/// wake word: then nobody presses the button again, so it does not wait long for the first word.
pub fn record(open: Option<Open>, end: &AtomicBool) -> Result<Option<Vec<i16>>, Error> {
    // The last sound of the phrase is not yet a question.
    let (patience, deaf) = if open.is_some() { (Duration::from_secs(6), Duration::from_millis(250)) } else { (LONGEST, Duration::ZERO) };
    let mut open = open.map_or_else(Open::start, Ok)?;
    let mut samples = std::mem::take(&mut open.before);
    let begun = Instant::now();
    let (mut heard, mut quiet) = (false, Instant::now());
    while !end.load(Relaxed) && begun.elapsed() < if heard { LONGEST } else { patience } && !(heard && quiet.elapsed() > SILENCE) {
        if let Some(new) = open.next(Duration::from_millis(100))? {
            if level(&new) > LOUD && begun.elapsed() >= deaf {
                heard = true;
                quiet = Instant::now();
            }
            samples.extend(new);
        }
    }
    Ok(heard.then_some(samples))
}

/// Cuts streamed text into sentences, so that she speaks before the reply is finished.
#[derive(Default)]
pub struct Sentences {
    held: String,
}

impl Sentences {
    pub fn push(&mut self, text: &str) -> Vec<String> {
        self.held += text;
        let mut out = Vec::new();
        let mut start = 0;
        let mut letters = self.held.char_indices().peekable();
        while let Some((at, c)) = letters.next() {
            let stop = ".!?…。！？".contains(c);
            if !stop && c != '\n' {
                continue;
            }
            let mut line = c == '\n';
            let mut end = at + c.len_utf8();
            while let Some((_, c)) = letters.next_if(|(_, c)| stop && ".!?…\"'”’»)*_".contains(*c)) {
                end += c.len_utf8();
            }
            let mut space = line || "。！？".contains(c);
            while let Some((_, c)) = letters.next_if(|(_, c)| c.is_whitespace()) {
                (line, space) = (line || c == '\n', true);
                end += c.len_utf8();
            }
            let sentence = self.held[start..end].trim();
            // "Yes. " alone waits for the next one.
            if !space || sentence.is_empty() || (!line && (sentence.chars().count() < 12 || shortened(sentence))) {
                continue;
            }
            out.push(sentence.to_string());
            start = end;
        }
        self.held.drain(..start);
        out
    }

    pub fn end(&mut self) -> Option<String> {
        let rest = std::mem::take(&mut self.held).trim().to_string();
        (!rest.is_empty()).then_some(rest)
    }
}

/// Whether the point at the end belongs to a word such as "Dr." or "e.g."
fn shortened(sentence: &str) -> bool {
    let Some(word) = sentence.strip_suffix('.').and_then(|s| s.rsplit(|c: char| c.is_whitespace() || c == '(').next()) else { return false };
    ["Mr", "Mrs", "Ms", "Dr", "St", "vs", "etc", "approx", "No", "e.g", "i.e"].contains(&word) || (word.chars().count() == 1 && word.chars().all(char::is_alphabetic))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wav_there_and_back() {
        let sound = [0, 100, -100, i16::MAX, i16::MIN];
        let mut bytes = wav(&sound);
        let clip = Clip { channels: 1, rate: RATE, samples: sound.into() };
        assert_eq!(Clip::read(&bytes).unwrap(), clip);
        bytes[40..44].copy_from_slice(&u32::MAX.to_le_bytes()); // a streamed one
        assert_eq!(Clip::read(&bytes).unwrap(), clip);
        for long in 0..bytes.len() {
            let _ = Clip::read(&bytes[..long]);
        }
        assert!(Clip::read(b"ID3 an mp3, not a wav").is_err());
    }

    #[test]
    fn sentences() {
        let all = |parts: &[&str]| {
            let mut s = Sentences::default();
            let mut out: Vec<String> = parts.iter().flat_map(|p| s.push(p)).collect();
            out.extend(s.end());
            out
        };
        assert_eq!(all(&["Yes. I have put ", "it on the list. It is due at 3.", "30 today! Any", "thing else?"]), ["Yes. I have put it on the list.", "It is due at 3.30 today!", "Anything else?"]);
        assert_eq!(all(&["Ask Dr. Weiss about the lamp, e.g. tomorrow.\nFine"]), ["Ask Dr. Weiss about the lamp, e.g. tomorrow.", "Fine"]);
        assert_eq!(all(&["Она сказала: «Готово!» Потом ушла домой."]), ["Она сказала: «Готово!»", "Потом ушла домой."]);
        assert!(all(&["", "\n\n"]).is_empty());
    }
}
