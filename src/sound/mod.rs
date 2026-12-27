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
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering::{Relaxed, SeqCst}};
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
    faces: Mutex<Vec<String>>, // that go with what is said by now
}

/// A word that is made ready at once, but waits to be said: a "Yes?" for whoever says the wake word and then pauses. The microphone
/// is open meanwhile, so whoever records decides, and leaves out what is recorded while it is said.
#[derive(Default)]
pub struct Gate(AtomicU8);

const HELD: u8 = 0;
const GO: u8 = 1; // may be said
const SAID: u8 = 2; // is being said
const OVER: u8 = 3;
const NO: u8 = 4;

impl Gate {
    fn turn(&self, from: u8, to: u8) -> bool {
        self.0.compare_exchange(from, to, SeqCst, SeqCst).is_ok()
    }

    /// They talk already: it stays unsaid. False if it is too late for that.
    fn unsaid(&self) -> bool {
        self.turn(HELD, NO) || self.turn(GO, NO) || self.is(NO)
    }

    fn is(&self, state: u8) -> bool {
        self.0.load(SeqCst) == state
    }

    /// Not, or no longer.
    pub fn shut(&self) {
        self.0.store(NO, SeqCst);
    }
}

struct Order {
    batch: u64,
    text: String,
    gate: Option<Arc<Gate>>,
    faces: Vec<String>,
}

/// Says sentences one after the other. The next one is made while one is said.
pub struct Speaker {
    state: Arc<State>,
    text: Sender<Order>,
}

impl Speaker {
    pub fn new(voice: Voice, wake: Wake) -> Self {
        let state = Arc::new(State::default());
        let (text, texts) = channel::<Order>();
        let (made, clips) = sync_channel::<(Order, Option<Result<Clip, String>>)>(0);
        let mine = state.clone();
        std::thread::spawn(move || for order in texts {
            if order.batch == mine.batch.load(Relaxed) {
                // One without words is only a face.
                let clip = (!order.text.is_empty()).then(|| voice(&order.text).and_then(|w| Clip::read(&w)).map_err(|e| e.to_string()));
                if made.send((order, clip)).is_err() {
                    return;
                }
            }
        });
        let mine = state.clone();
        std::thread::spawn(move || for (Order { batch, gate, faces, .. }, clip) in clips {
            while gate.as_ref().is_some_and(|g| g.is(HELD)) && batch == mine.batch.load(Relaxed) {
                std::thread::sleep(LOOK);
            }
            if batch != mine.batch.load(Relaxed) {
                continue;
            }
            if !faces.is_empty() {
                mine.faces.lock().unwrap().extend(faces);
                wake();
            }
            let Some(clip) = clip else {
                mine.waiting.fetch_sub(1, Relaxed);
                wake();
                continue;
            };
            if clip.is_ok() && gate.as_ref().is_some_and(|g| !g.turn(GO, SAID)) {
                mine.waiting.fetch_sub(1, Relaxed);
                wake();
                continue;
            }
            let said = clip.map_err(Error::from).and_then(|clip| play(clip, |mouth| {
                mine.mouth.store(mouth.to_bits(), Relaxed);
                batch == mine.batch.load(Relaxed) && gate.as_ref().is_none_or(|g| g.is(SAID))
            }));
            mine.mouth.store(0, Relaxed);
            if let Some(gate) = gate {
                gate.turn(SAID, OVER);
            }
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

    pub fn say(&self, text: String, faces: Vec<String>) {
        self.order(text, None, faces);
    }

    /// Makes it ready, and says it once the gate opens, if it does.
    pub fn hold(&self, text: String) -> Arc<Gate> {
        let gate = Arc::new(Gate::default());
        self.order(text, Some(gate.clone()), Vec::new());
        gate
    }

    fn order(&self, text: String, gate: Option<Arc<Gate>>, faces: Vec<String>) {
        self.state.waiting.fetch_add(1, Relaxed);
        let _ = self.text.send(Order { batch: self.state.batch.load(Relaxed), text, gate, faces });
    }

    pub fn stop(&self) {
        self.state.batch.fetch_add(1, Relaxed);
        self.state.waiting.store(0, Relaxed);
        self.state.faces.lock().unwrap().clear();
    }

    pub fn busy(&self) -> bool {
        self.state.waiting.load(Relaxed) > 0
    }

    /// How far her mouth is open: 0 to 1.
    pub fn mouth(&self) -> f32 {
        f32::from_bits(self.state.mouth.load(Relaxed))
    }

    /// The faces that go with the sentence it has come to. Told once.
    pub fn faces(&self) -> Vec<String> {
        std::mem::take(&mut self.state.faces.lock().unwrap())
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

const PAUSE: Duration = Duration::from_secs(1); // after the wake word, until she asks for the question
const ECHO: Duration = Duration::from_millis(250); // her voice is still in the room, and in the wires

/// Records until `end` is set or they fall silent. None if nothing was said. A microphone that is `open` already came by the
/// wake word: then nobody presses the button again, so it does not wait long for the first word. `hail` is said if they pause.
pub fn record(open: Option<Open>, hail: Option<Arc<Gate>>, end: &AtomicBool) -> Result<Option<Vec<i16>>, Error> {
    let woken = open.is_some();
    let mut open = open.map_or_else(Open::start, Ok)?;
    let before = std::mem::take(&mut open.before);
    let given = gather(|wait| open.next(wait), before, woken, hail.as_deref(), end);
    if let Some(hail) = hail {
        hail.shut();
    }
    given
}

fn gather(mut next: impl FnMut(Duration) -> Result<Option<Vec<i16>>, Error>, mut samples: Vec<i16>, woken: bool, hail: Option<&Gate>, end: &AtomicBool) -> Result<Option<Vec<i16>>, Error> {
    // The last sound of the phrase is not yet a question.
    let (patience, mut deaf) = if woken { (Duration::from_secs(6), Duration::from_millis(250)) } else { (LONGEST, Duration::ZERO) };
    let (mut begun, mut hailed) = (Instant::now(), false);
    let (mut heard, mut quiet) = (false, Instant::now());
    while !end.load(Relaxed) && begun.elapsed() < if heard { LONGEST } else { patience } && !(heard && quiet.elapsed() > SILENCE) {
        let new = next(Duration::from_millis(100))?;
        if let Some(hail) = hail.filter(|_| !hailed) {
            if hail.is(SAID) || hail.is(OVER) { // none of that is theirs; what counts begins after it
                samples.clear();
                (begun, quiet, heard, deaf) = (Instant::now(), Instant::now(), false, ECHO);
                hailed = hail.is(OVER);
                continue;
            }
            if begun.elapsed() > PAUSE && !heard {
                hail.turn(HELD, GO);
            }
        }
        let Some(new) = new else { continue };
        if begun.elapsed() < deaf && hailed {
            continue;
        }
        if level(&new) > LOUD && begun.elapsed() >= deaf {
            if !heard && !hailed && hail.is_some_and(|h| !h.unsaid()) {
                continue; // she has begun this very moment
            }
            heard = true;
            quiet = Instant::now();
        }
        samples.extend(new);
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

    /// A microphone that hears: `loud(seconds, gate)` says how loud, a number that marks who it is.
    fn hears(hail: Option<&Gate>, loud: impl Fn(f32, Option<&Gate>) -> i16) -> (Option<Vec<i16>>, f32) {
        let begun = Instant::now();
        let next = |_| {
            std::thread::sleep(Duration::from_millis(30));
            Ok(Some(vec![loud(begun.elapsed().as_secs_f32(), hail); 480]))
        };
        let given = gather(next, vec![7; 100], true, hail, &AtomicBool::new(false)).unwrap();
        (given, begun.elapsed().as_secs_f32())
    }

    const THEY: i16 = 3000;
    const SHE: i16 = 5000;

    /// The one who speaks, without sound: says it for `long` once it may.
    fn speaks(gate: &Gate, ready: f32, long: f32) -> Option<f32> {
        let begun = Instant::now();
        std::thread::sleep(Duration::from_secs_f32(ready));
        while gate.is(HELD) {
            std::thread::sleep(Duration::from_millis(5));
        }
        let at = begun.elapsed().as_secs_f32();
        gate.turn(GO, SAID).then(|| {
            std::thread::sleep(Duration::from_secs_f32(long));
            gate.turn(SAID, OVER);
            at
        })
    }

    #[test]
    fn a_word_only_for_who_pauses() {
        std::thread::scope(|s| {
            s.spawn(|| { // in one breath: nothing is said, and nothing is lost
                let gate = Gate::default();
                let (heard, said) = std::thread::scope(|s| { let she = s.spawn(|| speaks(&gate, 0.1, 0.4)); (hears(Some(&gate), |t, _| if t < 2.0 { THEY } else { 0 }), she.join().unwrap()) });
                let sound = heard.0.unwrap();
                assert!(said.is_none() && sound[..100] == [7; 100] && sound.iter().filter(|x| **x == THEY).count() > 26_000);
            });
            s.spawn(|| { // a pause: she speaks after a second, and of her voice and its echo nothing is kept
                let gate = Gate::default();
                let over = Mutex::new(None::<Instant>);
                let loud = |_: f32, g: Option<&Gate>| {
                    let since = if g.unwrap().is(OVER) { over.lock().unwrap().get_or_insert_with(Instant::now).elapsed().as_secs_f32() } else { -1.0 };
                    if g.unwrap().is(SAID) || (0.0..0.15).contains(&since) { SHE } else if (3.0..4.0).contains(&since) { THEY } else { 0 }
                };
                let (heard, said) = std::thread::scope(|s| { let she = s.spawn(|| speaks(&gate, 0.1, 0.5)); (hears(Some(&gate), loud), she.join().unwrap()) });
                let sound = heard.0.unwrap();
                assert!((0.95..1.3).contains(&said.unwrap()), "{said:?}");
                assert!(!sound.contains(&SHE) && !sound.contains(&7) && sound.iter().filter(|x| **x == THEY).count() > 13_000);
            });
            s.spawn(|| { // her voice was slow to come, and they went on meanwhile
                let gate = Gate::default();
                let (heard, said) = std::thread::scope(|s| { let she = s.spawn(|| speaks(&gate, 1.8, 0.4)); (hears(Some(&gate), |t, _| if (1.4..2.4).contains(&t) { THEY } else { 0 }), she.join().unwrap()) });
                assert!(said.is_none() && heard.0.is_some());
            });
            s.spawn(|| { // asked, and nothing comes: it gives up by itself
                let gate = Gate::default();
                let (heard, _) = std::thread::scope(|s| { let she = s.spawn(|| speaks(&gate, 0.1, 0.4)); (hears(Some(&gate), |_, _| 0), she.join().unwrap()) });
                assert!(heard.0.is_none() && (7.0..8.2).contains(&heard.1), "{}", heard.1);
            });
            s.spawn(|| assert!((5.9..6.4).contains(&hears(None, |_, _| 0).1))); // without a voice, as before
        });
    }

    #[test]
    fn a_word_that_stays_unsaid() {
        let speaker = Speaker::new(Box::new(|_| Ok(wav(&[0; 1600]))), Arc::new(|| ()));
        let gate = speaker.hold("Yes?".into());
        std::thread::sleep(Duration::from_millis(150));
        assert!(speaker.busy() && gate.unsaid());
        std::thread::sleep(Duration::from_millis(150));
        assert!(!speaker.busy() && speaker.trouble().is_none());
        let gate = speaker.hold("Yes?".into());
        speaker.stop();
        std::thread::sleep(Duration::from_millis(150));
        assert!(!speaker.busy() && gate.is(HELD));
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
