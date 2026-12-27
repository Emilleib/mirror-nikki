//! What she does by herself: blinking, breathing, looking about, and hair that follows.
use crate::figure::face::Faces;
use crate::figure::model::Rig;
use crate::figure::pose::Params;

const MAX_DT: f64 = 100.0;
const STEP_S: f64 = 1.0 / 60.0;
const BLINK: (f64, f64, f64) = (60.0, 20.0, 100.0); // closing, shut, opening
const BLINK_MS: f64 = BLINK.0 + BLINK.1 + BLINK.2;
const LINGER: f64 = 1200.0; // how long the eyes stay on the viewer after the last word: a pause between sentences is shorter
const CALM: f64 = 0.35; // how much of the turning and nodding is left meanwhile

fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

pub fn smoothstep(x: f64) -> f64 {
    let t = x.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Numbers from 0 to 1, below 1. Small and fast; nothing here needs better.
pub struct Chance(pub u32);

impl Chance {
    pub fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x6d2b79f5);
        let mut t = self.0;
        t = (t ^ t >> 15).wrapping_mul(t | 1);
        t ^= t.wrapping_add((t ^ t >> 7).wrapping_mul(t | 61));
        (t ^ t >> 14) as f64 / 4294967296.0
    }

    fn between(&mut self, a: f64, b: f64) -> f64 {
        lerp(a, b, self.next())
    }

    fn seed(&mut self) -> i32 {
        (self.next() * 4294967296.0) as u32 as i32
    }
}

fn lattice(seed: i32, i: i32) -> f64 {
    let mut h = (i.wrapping_mul(668265261) ^ seed) as u32;
    h = (h ^ h >> 15).wrapping_mul(739982445);
    h = (h ^ h >> 12).wrapping_mul(695872825);
    h ^= h >> 15;
    h as f64 / 2147483648.0 - 1.0
}

fn noise(seed: i32, x: f64) -> f64 {
    let value = |seed: i32, x: f64| {
        let i = x.floor();
        lerp(lattice(seed, i as i32), lattice(seed, i as i32 + 1), smoothstep(x - i))
    };
    (value(seed, x) + 0.5 * value(seed ^ 1540483477, 2.0 * x)) / 1.5
}

struct Spring {
    omega: f64,
    zeta: f64,
    value: f64,
    speed: f64,
}

impl Spring {
    fn new(omega: f64, zeta: f64) -> Self {
        Spring { omega, zeta, value: 0.0, speed: 0.0 }
    }

    fn step(&mut self, target: f64, dt: f64) {
        let slices = (dt / 8.0).ceil();
        let h = dt / slices / 1000.0;
        for _ in 0..slices as u32 {
            let pull = self.omega * self.omega * (target - self.value) - 2.0 * self.zeta * self.omega * self.speed;
            self.speed += pull * h;
            self.value += self.speed * h;
        }
    }
}

struct Arm {
    at: usize,
    rest: f64,
    lo: f64,
    hi: f64,
    seed: i32,
    rate: f64,
}

struct Idle {
    chance: Chance,
    clock: f64,
    next_blink: f64,
    blink_start: Option<f64>,
    second_blink: bool,
    eyes: [Spring; 2],
    gaze: [f64; 2],
    next_gaze: f64,
    facing: f64, // until when the viewer is looked at
    breath_start: f64,
    breath_length: f64,
    head_seeds: [i32; 3],
    head: [Spring; 3],
    arms: Vec<Arm>,
    eye_open: [Option<usize>; 2],
    brows: [Option<usize>; 2],
    breath: Option<usize>,
    eyeball: [Option<usize>; 2],
    angle: [Option<usize>; 3],
    sway: Option<usize>,
}

impl Idle {
    fn new(params: &Params, mut chance: Chance) -> Self {
        // Drawn in the engine's order, so the same seed gives the same motion as there.
        let next_blink = chance.between(1500.0, 6000.0);
        let next_gaze = chance.between(800.0, 3300.0);
        let head_seeds = [chance.seed(), chance.seed(), chance.seed()];
        let breath_length = chance.between(3200.0, 4600.0);
        let arms = [
            ("ParamArmL", 2654435769u32, 0.095, 2.0, 2.0),
            ("ParamArmR", 2246822507, 0.113, 2.0, 2.0),
            ("ParamElbowL", 3266489909, 0.071, 0.0, 6.0),
            ("ParamElbowR", 668265263, 0.083, 0.0, 6.0),
        ];
        let arms = arms.into_iter().filter_map(|(id, seed, rate, below, above)| {
            let at = params.find(id)?;
            let rest = params.rest[at];
            Some(Arm { at, rest, lo: params.min[at].max(rest - below), hi: params.max[at].min(rest + above), seed: head_seeds[0] ^ seed as i32, rate })
        });
        let head = || Spring::new(7.4, 0.72);
        let eye = || Spring::new(16.0, 0.9);
        Idle {
            arms: arms.collect(),
            chance, clock: 0.0, next_blink, blink_start: None, second_blink: false, eyes: [eye(), eye()], gaze: [0.0; 2], next_gaze, facing: 0.0,
            breath_start: 0.0, breath_length, head_seeds, head: [head(), head(), head()],
            eye_open: ["ParamEyeLOpen", "ParamEyeROpen"].map(|p| params.find(p)),
            brows: ["ParamBrowLY", "ParamBrowRY"].map(|p| params.find(p)),
            breath: params.find("ParamBreath"),
            eyeball: ["ParamEyeBallX", "ParamEyeBallY"].map(|p| params.find(p)),
            angle: ["ParamAngleX", "ParamAngleY", "ParamAngleZ"].map(|p| params.find(p)),
            sway: params.find("ParamAmbientSway"),
        }
    }

    fn rest(&self, params: &mut Params) {
        self.eye_open.iter().for_each(|&p| params.set(p, 1.0));
        for p in self.eyeball.iter().chain(&self.angle).chain([&self.breath, &self.sway]) {
            params.set(*p, 0.0);
        }
        for p in self.brows.into_iter().flatten().chain(self.arms.iter().map(|a| a.at)) {
            params.set(Some(p), params.rest[p]);
        }
    }

    fn blink(&mut self) -> f64 {
        let Some(start) = self.blink_start else {
            if self.clock >= self.next_blink {
                self.blink_start = Some(self.clock);
            }
            return 1.0;
        };
        let ms = self.clock - start;
        if ms >= BLINK_MS {
            self.blink_start = None;
            self.second_blink = !self.second_blink && self.chance.next() < 0.18;
            self.next_blink = self.clock + if self.second_blink { 70.0 } else { self.chance.between(1500.0, 6000.0) };
            1.0
        } else if ms < BLINK.0 {
            1.0 - smoothstep(ms / BLINK.0)
        } else if ms <= BLINK.0 + BLINK.1 {
            0.0
        } else {
            let t = (ms - BLINK.0 - BLINK.1) / BLINK.2;
            1.0 - (1.0 - t) * (1.0 - t)
        }
    }

    fn step(&mut self, dt: f64, speaking: bool, params: &mut Params) {
        self.clock += dt;
        if speaking {
            self.facing = self.clock + LINGER;
        }
        let facing = self.clock < self.facing;
        let eye = self.blink();
        self.eye_open.iter().for_each(|&p| params.set(p, eye));
        for p in self.brows.into_iter().flatten() {
            params.set(Some(p), params.rest[p] + 0.06 * (eye - 1.0));
        }

        if self.clock - self.breath_start >= self.breath_length {
            self.breath_start += self.breath_length;
            self.breath_length = self.chance.between(3200.0, 4600.0);
        }
        let phase = (self.clock - self.breath_start) / self.breath_length;
        let breath = if phase < 0.4 { smoothstep(phase / 0.4) } else { 1.0 - smoothstep((phase - 0.4) / (0.88 - 0.4)) };
        params.set(self.breath, breath);

        if facing {
            self.gaze = [0.0; 2];
            self.next_gaze = self.next_gaze.max(self.facing);
        } else if self.clock >= self.next_gaze {
            self.gaze = if self.chance.next() < 0.4 { [0.0; 2] } else { [self.chance.between(-0.8, 0.8), self.chance.between(-0.5, 0.5)] };
            self.next_gaze = self.clock + self.chance.between(800.0, 3300.0);
        }
        for i in 0..2 {
            self.eyes[i].step(self.gaze[i], dt);
            params.set(self.eyeball[i], self.eyes[i].value);
        }

        let seconds = self.clock / 1000.0;
        let ease = smoothstep(self.clock / 4000.0);
        let follow = [10.0 * self.gaze[0], 10.0 * self.gaze[1] + breath, 0.0];
        for (i, (reach, rate)) in [(6.0, 0.18), (4.0, 0.15), (4.0, 0.12)].into_iter().enumerate() {
            let reach = if facing && i < 2 { reach * CALM } else { reach }; // tilting the head does not look away
            self.head[i].step(ease * reach * noise(self.head_seeds[i], seconds * rate) + follow[i], dt);
            params.set(self.angle[i], self.head[i].value);
        }

        let turn = std::f64::consts::TAU * self.clock;
        params.set(self.sway, 0.6 * (turn / 2900.0).sin() + 0.4 * (turn / 4300.0).sin());
        for a in &self.arms {
            let there = lerp(a.lo, a.hi, (noise(a.seed, seconds * a.rate) + 1.0) / 2.0);
            params.set(Some(a.at), lerp(a.rest, there, smoothstep(self.clock / 8000.0)));
        }
    }
}

struct Input {
    at: Option<usize>,
    weight: f64,
    lag: bool,
}

struct Swing {
    inputs: Vec<Input>,
    out: Option<usize>,
    scale: f64,
    mass: f64,
    stiffness: f64,
    damping: f64,
    x: f64,
    v: f64,
}

impl Swing {
    /// Where the spring is pulled, and the part of it that only counts while it is behind.
    fn target(&self, params: &Params) -> (f64, f64) {
        let (mut target, mut lag) = (0.0, 0.0);
        for input in &self.inputs {
            let Some(i) = input.at else { continue };
            let rest = params.rest[i];
            let reach = (params.max[i] - rest).abs().max((rest - params.min[i]).abs());
            let share = if reach == 0.0 { 0.0 } else { ((params.value[i] - rest) / reach).clamp(-1.0, 1.0) * input.weight };
            target += share;
            if input.lag {
                lag += share;
            }
        }
        (target, lag)
    }
}

/// Moves the parameters of a figure that is left to itself.
pub struct Motion {
    idle: Idle,
    swings: Vec<Swing>,
    before: Option<f64>,
    carried: f64,
    pub speaking: bool, // looks at the viewer
    pub faces: Faces,
}

impl Motion {
    pub fn new(rigs: Vec<Rig>, params: &Params, chance: Chance) -> Self {
        let swings = rigs.into_iter().map(|r| {
            let inputs = if r.inputs.is_empty() { r.input.into_iter().collect() } else { r.inputs };
            Swing {
                inputs: inputs.into_iter().map(|i| Input { at: params.find(&i.parameter), weight: i.weight, lag: i.mode.as_deref() == Some("lag") }).collect(),
                out: params.find(&r.output.parameter),
                scale: r.output.scale, mass: r.mass, stiffness: r.stiffness, damping: r.damping, x: 0.0, v: 0.0,
            }
        });
        Motion { idle: Idle::new(params, chance), swings: swings.collect(), before: None, carried: 0.0, speaking: false, faces: Faces::default() }
    }

    /// Brings `params` to the time `now`, in milliseconds. The first call puts her at rest.
    pub fn update(&mut self, now: f64, params: &mut Params) {
        let first = self.before.is_none();
        let dt = (now - self.before.unwrap_or(now)).clamp(0.0, MAX_DT);
        self.before = Some(now);
        self.faces.clear(params);
        if first {
            self.idle.rest(params);
        } else {
            self.idle.step(dt, self.speaking, params);
            self.faces.step(dt, self.speaking, params);
        }

        self.carried += dt / 1000.0;
        let mut steps = 0;
        while self.carried >= STEP_S && steps < 6 {
            self.carried -= STEP_S;
            steps += 1;
        }
        // All are read before any is written: one's output may be another's input.
        let targets: Vec<(f64, f64)> = self.swings.iter().map(|s| s.target(params)).collect();
        for (s, (target, lag)) in self.swings.iter_mut().zip(targets) {
            if first {
                s.x = target;
            }
            for _ in 0..steps {
                s.v += (s.stiffness * (target - s.x) - s.damping * s.v) / s.mass * STEP_S;
                s.x += s.v * STEP_S;
            }
            if !s.x.is_finite() || !s.v.is_finite() {
                (s.x, s.v) = (target, 0.0);
            }
            if let Some(i) = s.out {
                params.set(Some(i), params.rest[i] + (s.x + s.v * self.carried - lag) * s.scale);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::figure::stage::Figure;

    /// The furthest the eyes and the turn of the head go within some seconds, the first one left out.
    fn furthest(figure: &mut Figure, from: &mut f64, seconds: f64) -> [f64; 2] {
        let at = [["ParamEyeBallX", "ParamEyeBallY"], ["ParamAngleX", "ParamAngleY"]].map(|two| two.map(|p| figure.params.find(p).unwrap()));
        let (start, mut most) = (*from, [0.0f64; 2]);
        while *from < start + seconds * 1000.0 {
            *from += 1000.0 / 60.0;
            figure.advance(*from);
            if *from > start + 1000.0 {
                for i in 0..2 {
                    most[i] = at[i].iter().fold(most[i], |m, &p| m.max(figure.params.value[p].abs()));
                }
            }
        }
        most
    }

    #[test]
    fn looks_at_whoever_is_spoken_to() {
        for seed in 1..6 {
            let mut figure = Figure::read(include_str!("../../assets/nikki.iki"), Some(100.0), 0.0, Chance(seed)).unwrap();
            let mut now = 0.0;
            let [eyes, head] = furthest(&mut figure, &mut now, 30.0);
            assert!(eyes > 0.4 && head > 5.0, "looks about when silent: {eyes} {head}");
            figure.motion.speaking = true;
            let [eyes, head] = furthest(&mut figure, &mut now, 30.0);
            assert!(eyes < 0.05 && head < 4.0, "looks away while speaking: {eyes} {head}");
            figure.motion.speaking = false;
            let [eyes, _] = furthest(&mut figure, &mut now, 30.0);
            assert!(eyes > 0.4, "stares after speaking: {eyes}");
        }
    }
}
