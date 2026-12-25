//! Turns sound into numbers that say how it sounds, 12 times a second, and finds a phrase in them that was said three times
//! before. The network is Google's speech_embedding (Apache-2.0). It takes only what is new at each step, not the whole
//! 0.8 seconds it looks at, which makes it cheap enough to run all day.
use std::sync::{Arc, LazyLock, OnceLock};

pub const WIDE: usize = 96; // numbers a step
pub const STEP: usize = 1280; // samples a step: 80 ms
pub const WARM: usize = 11; // steps until the network has heard enough
const FFT: usize = 512;
const HOP: usize = 160;
const BANDS: usize = 32;
const FLOOR: f32 = 10.0; // dB; quieter is as good as nothing

pub type Mark = [f32; WIDE];
/// The phrase said once, as it sounds when the steps begin at each of these times into it: they never fall as they did before.
pub type Take = Vec<Vec<Mark>>;
const SHIFTS: usize = 4;

/// What is built in: the network, and how sound in general looks to it.
struct Known {
    bands: Vec<f32>, // FFT / 2 + 1 of them, BANDS each
    window: Vec<f32>,
    layers: Vec<Layer>,
    middle: Mark,
    even: Vec<f32>, // makes the numbers equally telling
    other: Vec<Mark>, // other sound, evened out
}

static KNOWN: LazyLock<Known> = LazyLock::new(|| {
    let bytes = include_bytes!("../../assets/wake/wake.bin");
    let mut at = 0;
    let mut take = |count: usize| -> Vec<f32> {
        let part = &bytes[at..at + count * 2];
        at += count * 2;
        part.chunks_exact(2).map(|b| half(u16::from_le_bytes([b[0], b[1]]))).collect()
    };
    let bands = take((FFT / 2 + 1) * BANDS);
    let mut wide = BANDS;
    let layers = SHAPE.iter().map(|&(high, across, from, to, pool)| {
        let weights = take(high * across * from * to);
        let add = if pool == Pool::Last { vec![0.0; to] } else { take(to) };
        let layer = Layer { high, across, from, to, pool, wide, weights, add };
        wide /= if matches!(pool, Pool::Both | Pool::Bands) { 2 } else { 1 };
        layer
    }).collect();
    let middle = take(WIDE).try_into().unwrap();
    let even = take(WIDE * WIDE);
    let other = bytes[at..].chunks_exact(WIDE).map(|m| unit(std::array::from_fn(|i| m[i] as i8 as f32))).collect();
    let window = (0..FFT).map(|i| if (56..456).contains(&i) { 0.5 - 0.5 * (std::f32::consts::TAU * (i - 56) as f32 / 400.0).cos() } else { 0.0 }).collect();
    Known { bands, window, layers, middle, even, other }
});

/// A number of 16 bits.
fn half(bits: u16) -> f32 {
    let (sign, power, rest) = (if bits >> 15 == 1 { -1.0 } else { 1.0 }, (bits >> 10 & 31) as i32, (bits & 1023) as f32);
    sign * if power == 0 { rest * 2f32.powi(-24) } else { (1.0 + rest / 1024.0) * 2f32.powi(power - 15) }
}

#[derive(Clone, Copy, PartialEq)]
enum Pool {
    No,
    Bands, // the larger of two bands
    Both, // and of two moments
    Last, // the last layer: nothing is done to what comes out
}

struct Layer {
    high: usize, // moments it looks at
    across: usize, // bands it looks at
    from: usize,
    to: usize,
    pool: Pool, // done afterwards
    wide: usize, // bands that come in
    weights: Vec<f32>, // by moment, band, from, to
    add: Vec<f32>,
}

use Pool::*;
const SHAPE: [(usize, usize, usize, usize, Pool); 20] = [
    (3, 3, 1, 24, No), (1, 3, 24, 24, No), (3, 1, 24, 24, Both),
    (1, 3, 24, 48, No), (3, 1, 48, 48, No), (1, 3, 48, 48, No), (3, 1, 48, 48, Bands),
    (1, 3, 48, 72, No), (3, 1, 72, 72, No), (1, 3, 72, 72, No), (3, 1, 72, 72, Both),
    (1, 3, 72, 96, No), (3, 1, 96, 96, No), (1, 3, 96, 96, No), (3, 1, 96, 96, Bands),
    (1, 3, 96, 96, No), (3, 1, 96, 96, No), (1, 3, 96, 96, No), (3, 1, 96, 96, Both),
    (3, 1, 96, 96, Last),
];

impl Layer {
    /// `rows`: moments of `wide` bands of `from` numbers. `before` holds the last ones of the step before, `odd` one that waits for a second.
    fn run(&self, rows: &[f32], before: &mut Vec<f32>, odd: &mut Vec<f32>) -> Vec<f32> {
        let row = self.wide * self.from;
        before.extend_from_slice(rows);
        let moments = (before.len() / row).saturating_sub(self.high - 1);
        let mut out = std::mem::take(odd);
        let start = out.len();
        out.reserve(moments * self.wide * self.to);
        let mut sum = vec![0.0f32; self.to];
        for m in 0..moments {
            for band in 0..self.wide {
                sum.copy_from_slice(&self.add);
                for h in 0..self.high {
                    for a in 0..self.across {
                        let Some(b) = (band + a).checked_sub(self.across / 2).filter(|b| *b < self.wide) else { continue };
                        let given = &before[(m + h) * row + b * self.from..][..self.from];
                        let weights = &self.weights[(h * self.across + a) * self.from * self.to..][..self.from * self.to];
                        for (x, weights) in given.iter().zip(weights.chunks_exact(self.to)) {
                            sum.iter_mut().zip(weights).for_each(|(s, w)| *s += x * w);
                        }
                    }
                }
                out.extend_from_slice(&sum);
            }
        }
        let used = before.len() - (self.high - 1) * row;
        before.drain(..used);
        if self.pool != Last {
            out[start..].iter_mut().for_each(|x| *x = if *x < 0.0 { (*x * 0.2).max(-0.4) } else { *x });
        }
        let (pair, both) = match self.pool {
            Bands => (self.to, false),
            Both => (self.to, true),
            _ => return out,
        };
        let larger = |data: &[f32], at: usize| data[at].max(data[at + pair]);
        let mut less = Vec::with_capacity(out.len() / 2);
        for two in out.chunks_exact(2 * pair) {
            less.extend((0..pair).map(|i| larger(two, i)));
        }
        if !both {
            return less;
        }
        let row = self.wide / 2 * self.to;
        // What waits was not halved yet, so that every row is halved once.
        let twos = out.len() / (self.wide * self.to) / 2;
        *odd = out[twos * 2 * self.wide * self.to..].to_vec();
        less.truncate(twos * 2 * row);
        less.chunks_exact(2 * row).flat_map(|two| (0..row).map(|i| two[i].max(two[i + row])).collect::<Vec<_>>()).collect()
    }
}

/// Listens to one stream of sound.
pub struct Ear {
    sound: Vec<f32>, // not yet used up
    before: Vec<Vec<f32>>,
    odd: Vec<Vec<f32>>,
    steps: usize,
}

impl Default for Ear {
    fn default() -> Self {
        let zeros = |l: &Layer| vec![0.0; (l.high - 1) * l.wide * l.from];
        let before: Vec<_> = KNOWN.layers.iter().map(zeros).collect();
        Ear { sound: vec![0.0; FFT - HOP], odd: vec![Vec::new(); before.len()], before, steps: 0 }
    }
}

impl Ear {
    /// How it sounded at every step that is complete.
    pub fn hear(&mut self, sound: &[i16]) -> Vec<Mark> {
        self.sound.extend(sound.iter().map(|s| *s as f32));
        let mut out = Vec::new();
        while self.sound.len() >= FFT - HOP + STEP {
            let mut rows: Vec<f32> = (0..STEP / HOP).flat_map(|i| bands(&self.sound[i * HOP..][..FFT])).collect();
            self.sound.drain(..STEP);
            for ((layer, before), odd) in KNOWN.layers.iter().zip(&mut self.before).zip(&mut self.odd) {
                rows = layer.run(&rows, before, odd);
            }
            self.steps += 1;
            if self.steps > WARM {
                out.extend(<Mark>::try_from(rows.as_slice()).ok());
            }
        }
        out
    }
}

/// How loud each band is.
fn bands(sound: &[f32]) -> [f32; BANDS] {
    let mut re: [f32; FFT] = std::array::from_fn(|i| sound[i] * KNOWN.window[i]);
    let mut im = [0.0f32; FFT];
    fft(&mut re, &mut im);
    let mut sums = [0.0f32; BANDS];
    for (i, weights) in KNOWN.bands.chunks_exact(BANDS).enumerate() {
        let power = re[i] * re[i] + im[i] * im[i];
        sums.iter_mut().zip(weights).for_each(|(s, w)| *s += power * w);
    }
    sums.map(|s| (10.0 * s.max(1e-10).log10()).max(FLOOR) / 10.0 + 2.0)
}

fn fft(re: &mut [f32; FFT], im: &mut [f32; FFT]) {
    static TURNS: LazyLock<Vec<(f32, f32)>> = LazyLock::new(|| (0..FFT / 2).map(|i| (std::f64::consts::TAU * i as f64 / FFT as f64).sin_cos()).map(|(s, c)| (c as f32, -s as f32)).collect());
    for i in 0..FFT {
        let j = i.reverse_bits() >> (usize::BITS - FFT.trailing_zeros());
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut long = 2;
    while long <= FFT {
        for from in (0..FFT).step_by(long) {
            for i in 0..long / 2 {
                let (c, s) = TURNS[i * (FFT / long)];
                let (a, b) = (from + i, from + i + long / 2);
                let (x, y) = (re[b] * c - im[b] * s, re[b] * s + im[b] * c);
                (re[b], im[b]) = (re[a] - x, im[a] - y);
                (re[a], im[a]) = (re[a] + x, im[a] + y);
            }
        }
        long *= 2;
    }
}

fn unit(mut mark: Mark) -> Mark {
    let long = mark.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-6);
    mark.iter_mut().for_each(|x| *x /= long);
    mark
}

/// Evens out the numbers, so that two marks can be compared.
fn evened(mark: &Mark) -> Mark {
    let mut out = [0.0; WIDE];
    for ((x, middle), row) in mark.iter().zip(&KNOWN.middle).zip(KNOWN.even.chunks_exact(WIDE)) {
        out.iter_mut().zip(row).for_each(|(o, e)| *o += (x - middle) * e);
    }
    unit(out)
}

/// How far the end of `sound` is from the phrase: 0 is the same. It may be said up to twice as fast or slowly.
fn far(phrase: &[Mark], sound: &[Mark]) -> f32 {
    const BEND: f32 = 0.05;
    let long = 2 * phrase.len() + 1;
    let Some(from) = sound.len().checked_sub(long) else { return 2.0 };
    let sound = &sound[from..];
    let mut row = vec![f32::MAX; long];
    for (i, want) in phrase.iter().enumerate() {
        let mut next = vec![f32::MAX; long];
        for (j, is) in sound.iter().enumerate() {
            let apart = 1.0 - want.iter().zip(is).map(|(a, b)| a * b).sum::<f32>();
            let mut best = if i == 0 { 0.0 } else { row[j] + BEND };
            if i > 0 && j > 0 {
                best = best.min(row[j - 1]);
            }
            if i > 0 && j > 1 {
                best = best.min(row[j - 2] + BEND);
            }
            next[j] = best + apart;
        }
        row = next;
    }
    row[long - 1] / phrase.len() as f32
}

/// The phrase as it was said each time, ready to be compared.
pub struct Phrase {
    takes: Vec<Take>,
    usual: OnceLock<(f32, f32)>, // how far other sound is from it, and how much that varies
}

impl Phrase {
    pub fn new(takes: &[Take]) -> Self {
        Phrase { takes: takes.iter().map(|t| t.iter().map(|t| t.iter().map(evened).collect()).collect()).collect(), usual: OnceLock::new() }
    }

    /// How many marks far() looks at.
    fn long(&self) -> usize {
        self.takes.iter().flatten().map(|t| 2 * t.len() + 1).max().unwrap_or(1)
    }

    /// How far these evened marks are from the phrase, by the two takes that are nearest.
    fn far(&self, sound: &[Mark]) -> f32 {
        let mut all: Vec<f32> = self.takes.iter().map(|t| from_take(t, sound)).collect();
        all.sort_by(f32::total_cmp);
        all.iter().take(2).sum::<f32>() / all.len().clamp(1, 2) as f32
    }

    /// What is nearer than this is the phrase. `strict`: how unusual it must be. Takes a moment the first time.
    pub fn limit(&self, strict: f32) -> f32 {
        let (mean, varies) = self.usual.get_or_init(|| {
            let all: Vec<f32> = KNOWN.other.windows(self.long()).step_by(2).map(|w| self.far(w)).collect();
            let mean = all.iter().sum::<f32>() / all.len() as f32;
            (mean, (all.iter().map(|x| (x - mean).powi(2)).sum::<f32>() / all.len() as f32).sqrt())
        });
        mean - strict * varies
    }

    /// The farthest that one take is from the others.
    pub fn apart(&self) -> f32 {
        let one = |i: usize| {
            let near = (0..self.takes.len()).filter(|j| *j != i).map(|j| {
                let mut sound = vec![KNOWN.other[0]; self.long()];
                sound.extend(&self.takes[i][0]);
                from_take(&self.takes[j], &sound)
            });
            near.fold(f32::MAX, f32::min)
        };
        (0..self.takes.len()).map(one).fold(0.0, f32::max)
    }
}

fn from_take(take: &Take, sound: &[Mark]) -> f32 {
    take.iter().map(|t| far(t, sound)).fold(f32::MAX, f32::min)
}

/// Waits for the phrase in a stream.
pub struct Finder {
    ear: Ear,
    marks: Vec<Mark>,
    phrase: Arc<Phrase>,
    pub limit: f32,
    pub nearest: f32, // of what was heard last
    best: Option<(f32, u32)>, // since it came nearer than the limit, and how many steps ago that was
}

impl Finder {
    pub fn new(phrase: Arc<Phrase>, strict: f32) -> Self {
        // As if it had been quiet before, so that it knows the phrase from the first moment on.
        let mut ear = Ear::default();
        ear.hear(&[0; WARM * STEP]);
        Finder { ear, marks: vec![[0.0; WIDE]; phrase.long()], limit: phrase.limit(strict), phrase, nearest: 2.0, best: None }
    }

    /// Whether the phrase ended in this. It is known before its last sound, so this waits until nothing comes nearer.
    pub fn hear(&mut self, sound: &[i16]) -> bool {
        self.nearest = 2.0;
        let mut found = false;
        for mark in self.ear.hear(sound) {
            self.marks.remove(0);
            self.marks.push(evened(&mark));
            let far = self.phrase.far(&self.marks);
            self.nearest = self.nearest.min(far);
            match &mut self.best {
                None if far < self.limit => self.best = Some((far, 0)),
                Some((best, steps)) if far < *best && *steps < 5 => (*best, *steps) = (far, *steps + 1),
                Some(_) => (self.best, found) = (None, true),
                None => {}
            }
        }
        found
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Unfit {
    Quiet,
    Short,
    Long,
}

/// The marks of what was said in a recording, and how many seconds it took.
pub fn take(sound: &[i16]) -> Result<(Take, f32), Unfit> {
    const BIT: usize = 160;
    let loud: Vec<f32> = sound.chunks_exact(BIT).map(|c| (c.iter().map(|s| (*s as f32).powi(2)).sum::<f32>() / BIT as f32).sqrt()).collect();
    let mut sorted = loud.clone();
    sorted.sort_by(f32::total_cmp);
    let (Some(noise), Some(peak)) = (sorted.get(sorted.len() / 10), sorted.last()) else { return Err(Unfit::Quiet) };
    if *peak < 150.0 || *peak < noise * 4.0 {
        return Err(Unfit::Quiet);
    }
    let least = (peak * 0.06).max(noise * 2.5);
    // Pieces with less than 0.3 s between them belong together; the one with the most sound is the phrase, and not a click before it.
    let mut pieces: Vec<(usize, usize, f32)> = Vec::new();
    for (at, l) in loud.iter().enumerate().filter(|l| *l.1 > least) {
        match pieces.last_mut() {
            Some(p) if at - p.1 < 30 => (p.1, p.2) = (at, p.2 + l),
            _ => pieces.push((at, at, *l)),
        }
    }
    let (from, to, _) = pieces.into_iter().max_by(|a, b| a.2.total_cmp(&b.2)).ok_or(Unfit::Quiet)?;
    let seconds = (to + 1 - from) as f32 * 0.01;
    if seconds < 0.3 {
        return Err(Unfit::Short);
    }
    if seconds > 2.5 {
        return Err(Unfit::Long);
    }
    // The room before and after it, made up as loud as it is there: the network looks at 0.8 s at once.
    const ROOM: usize = 16 * STEP;
    let mut dice = 1u32;
    let mut room = |_| {
        dice = dice.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        ((dice >> 16) as f32 / 32768.0 - 1.0) * 1.7 * noise.clamp(3.0, 300.0)
    };
    let (start, end) = (from.saturating_sub(10) * BIT, ((to + 11) * BIT).min(sound.len()));
    let mut whole: Vec<i16> = (0..ROOM).map(|i| room(i) as i16).collect();
    whole.extend(&sound[start..end]);
    whole.extend((0..ROOM).map(|i| room(i) as i16));
    let place = |at: usize| (ROOM + at * BIT - start) as f32 / 16_000.0;
    let (begins, ends) = (place(from), place(to + 1));
    let shifted = |shift: usize| {
        let marks = Ear::default().hear(&whole[shift..]).into_iter().enumerate();
        let middle = |i: usize| (i + WARM) as f32 * 0.08 - 0.31 + shift as f32 / 16_000.0;
        marks.filter(|(i, _)| (begins - 0.04..=ends + 0.12).contains(&middle(*i))).map(|m| m.1).collect()
    };
    Ok(((0..SHIFTS).map(|i| shifted(i * STEP / SHIFTS)).collect(), seconds))
}
