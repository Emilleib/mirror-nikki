//! Faces it can make and small gestures, as the model's file has them. They lie over what it does by itself.
use crate::figure::motion::smoothstep;
use crate::figure::pose::Params;
use serde::Deserialize;
use serde_json::Value;

const EASE: f64 = 130.0; // milliseconds in which most of the way to another face is gone
const BRIEF: f64 = 2200.0; // shut eyes and a dropped jaw go back after this; the rest of the face stays
/// What the head does with a face.
const WITH: [(&str, &str); 3] = [("sad", "droop"), ("surprised", "flinch"), ("laugh", "bounce")];

#[derive(Deserialize)]
struct Expression {
    id: String,
    #[serde(default)]
    description: String,
    parameters: Vec<Change>,
}

#[derive(Deserialize)]
struct Change {
    parameter: String,
    value: f64,
    #[serde(default)]
    blend: Blend,
}

#[derive(Deserialize, Default, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum Blend {
    #[default]
    Add,
    Multiply,
    Overwrite,
}

#[derive(Deserialize)]
struct Clip {
    #[serde(default)]
    description: String,
    curves: Vec<Curve>,
}

#[derive(Deserialize)]
struct Curve {
    parameter: String,
    keys: Vec<[f64; 2]>, // seconds, value
}

#[derive(Clone, Copy, PartialEq)]
enum Of {
    Lids, // brief
    Jaw,  // brief, and the voice's while it speaks
    Lips, // may go further than the model says: on a small mouth nobody would see it
    Gaze, // whoever is spoken to is looked at
    Rest,
}

struct Part {
    at: usize,
    of: Of,
    value: f64,
    blend: Blend,
}

struct Face {
    name: String,
    about: String,
    parts: Vec<Part>,
    weight: f64,
}

struct Gesture {
    name: String,
    about: String,
    curves: Vec<(usize, Vec<[f64; 2]>)>,
    long: f64, // milliseconds
}

#[derive(Default)]
pub struct Faces {
    faces: Vec<Face>,
    gestures: Vec<Gesture>,
    touched: Vec<usize>,
    want: Option<usize>,
    strength: f64,
    wanted: f64, // the strength it goes to
    worn: f64, // for how long
    brief: f64,
    voice: f64, // 1 while it speaks
    doing: Option<(usize, f64)>, // a gesture, and how far it is
    jaw: f64,
}

fn at(keys: &[[f64; 2]], t: f64) -> f64 {
    let next = keys.iter().position(|k| k[0] > t).unwrap_or(keys.len());
    match (next.checked_sub(1).map(|i| keys[i]), keys.get(next)) {
        (Some(a), Some(b)) => a[1] + (b[1] - a[1]) * smoothstep((t - a[0]) / (b[0] - a[0])),
        (Some(a), None) => a[1],
        (None, b) => b.map_or(0.0, |b| b[1]),
    }
}

impl Faces {
    /// What of it cannot be read or moves nothing is left out: the figure stands without it all the same.
    pub fn new(expressions: &Value, motions: &Value, params: &Params) -> Self {
        let faces = expressions.as_array().into_iter().flatten().filter_map(|e| Expression::deserialize(e).ok()).map(|e| Face {
            parts: e.parameters.iter().filter(|c| c.value.is_finite()).filter_map(|c| Some(Part {
                at: params.find(&c.parameter)?,
                of: match c.parameter.as_str() {
                    "ParamEyeLOpen" | "ParamEyeROpen" | "ParamEyeLSmile" | "ParamEyeRSmile" => Of::Lids,
                    "ParamMouthOpenY" => Of::Jaw,
                    "ParamMouthForm" => Of::Lips,
                    "ParamEyeBallX" | "ParamEyeBallY" => Of::Gaze,
                    _ => Of::Rest,
                },
                value: c.value, blend: c.blend,
            })).collect(),
            name: e.id.to_lowercase(), about: e.description, weight: 0.0,
        }).filter(|f| !f.parts.is_empty()).collect::<Vec<_>>();
        let clip = |v: &Value| Clip::deserialize(v.get(0).unwrap_or(v)).ok();
        let gestures = motions.as_object().into_iter().flatten().filter_map(|(name, v)| {
            let clip = clip(v)?;
            let curves: Vec<_> = clip.curves.into_iter().filter(|c| !c.keys.is_empty() && c.keys.is_sorted_by(|a, b| a[0] < b[0])).filter_map(|c| Some((params.find(&c.parameter)?, c.keys))).collect();
            let long = curves.iter().map(|c| c.1[c.1.len() - 1][0]).fold(0.0, f64::max) * 1000.0;
            (long > 0.0).then(|| Gesture { name: name.to_lowercase(), about: clip.description, curves, long })
        }).collect::<Vec<_>>();
        let mut touched: Vec<usize> = faces.iter().flat_map(|f| f.parts.iter().map(|p| p.at)).chain(gestures.iter().flat_map(|g| g.curves.iter().map(|c| c.0))).collect();
        touched.sort();
        touched.dedup();
        Faces { faces, gestures, touched, strength: 1.0, wanted: 1.0, ..Default::default() }
    }

    /// Names with what each is for: the faces, then the gestures.
    pub fn names(&self) -> [Vec<(String, String)>; 2] {
        [self.faces.iter().map(|f| (f.name.clone(), f.about.clone())).collect(), self.gestures.iter().map(|g| (g.name.clone(), g.about.clone())).collect()]
    }

    /// Makes this face from now on, or none. `strength`: 1 is as the model has it, 2 twice as much. Eyes shut whole or not at all.
    pub fn wear(&mut self, name: Option<&str>, strength: f64) {
        self.wanted = strength;
        let want = name.and_then(|n| self.faces.iter().position(|f| f.name == n));
        if want != self.want {
            (self.want, self.worn) = (want, 0.0);
            self.nod_along();
        }
    }

    fn nod_along(&mut self) {
        if let Some(w) = self.want.and_then(|i| WITH.iter().find(|w| w.0 == self.faces[i].name)) {
            self.gesture(w.1);
        }
    }

    /// Begins a gesture. The name of the face it makes already makes that anew.
    pub fn gesture(&mut self, name: &str) {
        if self.want.is_some_and(|i| self.faces[i].name == name) {
            self.worn = 0.0;
            self.nod_along();
        }
        if let Some(i) = self.gestures.iter().position(|g| g.name == name) {
            self.doing = Some((i, 0.0));
        }
    }

    /// Before anything else moves: nothing is left of the last time.
    pub fn clear(&self, params: &mut Params) {
        self.touched.iter().for_each(|&p| params.set(Some(p), params.rest[p]));
        params.over = None;
    }

    pub fn step(&mut self, dt: f64, speaking: bool, params: &mut Params) {
        let near = 1.0 - (-dt / EASE).exp();
        self.worn += dt;
        self.strength += (self.wanted - self.strength) * near;
        self.brief += (f64::from(self.worn < BRIEF) - self.brief) * near;
        self.voice += (f64::from(speaking) - self.voice) * near;
        self.jaw = 0.0;
        for (i, f) in self.faces.iter_mut().enumerate() {
            let to = f64::from(self.want == Some(i));
            f.weight += (to - f.weight) * near;
            if f.weight < 0.001 {
                f.weight = 0.0;
                continue;
            }
            for p in &f.parts {
                let w = f.weight * match p.of {
                    Of::Lids => self.brief,
                    Of::Jaw => {
                        self.jaw += p.value * f.weight * self.brief * (1.0 - self.voice);
                        continue;
                    }
                    Of::Gaze => 1.0 - self.voice,
                    Of::Lips | Of::Rest => self.strength,
                };
                let now = params.value[p.at];
                if p.of == Of::Lips {
                    // Two faces may meet here, one going and one coming.
                    let far = now + params.over.map_or(0.0, |o| o.1) + p.value * w;
                    params.set(Some(p.at), far);
                    params.over = Some((p.at, far - params.value[p.at]));
                    continue;
                }
                params.set(Some(p.at), match p.blend {
                    Blend::Add => now + p.value * w,
                    Blend::Multiply => now * (1.0 + (p.value - 1.0) * w),
                    Blend::Overwrite => now + (p.value - now) * w,
                });
            }
        }
        if let Some((i, t)) = &mut self.doing {
            *t += dt;
            let g = &self.gestures[*i];
            for (p, keys) in &g.curves {
                params.set(Some(*p), params.value[*p] + at(keys, *t / 1000.0) * self.strength.min(1.0));
            }
            if *t >= g.long {
                self.doing = None;
            }
        }
    }

    /// How far the mouth is open, if the voice opens it so far.
    pub fn mouth(&self, voice: f64) -> f64 {
        voice.max(self.jaw)
    }
}

#[cfg(test)]
mod tests {
    use crate::figure::motion::Chance;
    use crate::figure::stage::Figure;

    fn go(figure: &mut Figure, now: &mut f64, ms: f64) {
        let end = *now + ms;
        while *now < end {
            *now += 1000.0 / 60.0;
            figure.moved(*now, 600, 0.02);
        }
    }

    #[test]
    fn faces_come_and_go() {
        let read = || Figure::read(include_str!("../../assets/nikki.iki"), Some(100.0), 0.0, Chance(3)).unwrap();
        let (mut figure, mut other) = (read(), read());
        let [faces, gestures] = figure.motion.faces.names();
        assert_eq!(faces.iter().map(|f| f.0.as_str()).collect::<Vec<_>>(), ["smile", "laugh", "surprised", "nervous", "relieved"]);
        assert!(gestures.iter().any(|g| g.0 == "nod") && faces.iter().all(|f| !f.1.is_empty()));
        let at = |f: &Figure, p: &str| f.params.value[f.params.find(p).unwrap()];
        let (mut now, mut then) = (0.0, 0.0);
        go(&mut figure, &mut now, 300.0);
        figure.motion.faces.wear(Some("laugh"), 2.0);
        go(&mut figure, &mut now, 1000.0);
        assert!(at(&figure, "ParamEyeLOpen") < 0.01 && at(&figure, "ParamMouthOpenY") > 0.7 && at(&figure, "ParamEyeLSmile") > 0.95);
        assert!((figure.params.over.unwrap().1 - 1.0).abs() < 0.02, "the smile is twice what the model has");
        go(&mut figure, &mut now, 3000.0); // the eyes open again, the smile stays
        assert!(at(&figure, "ParamEyeLSmile") < 0.02 && at(&figure, "ParamMouthOpenY") < 0.02 && at(&figure, "ParamMouthForm") == 1.0);

        // The voice has the mouth to itself, and whoever is spoken to is looked at.
        figure.motion.faces.wear(Some("surprised"), 2.0);
        (figure.motion.speaking, figure.mouth) = (true, 0.1);
        go(&mut figure, &mut now, 1200.0);
        assert!((at(&figure, "ParamMouthOpenY") - 0.1).abs() < 0.01);
        figure.motion.faces.wear(Some("nervous"), 3.0);
        go(&mut figure, &mut now, 1500.0);
        assert!(at(&figure, "ParamEyeBallX").abs() < 0.05);

        // Nothing is left of it, and what it does by itself went on as if there had been none.
        (figure.motion.speaking, figure.mouth) = (false, 0.0);
        figure.motion.faces.wear(None, 1.0);
        figure.motion.faces.gesture("nod");
        go(&mut figure, &mut now, 200.0);
        assert!(at(&figure, "ParamAngleY") < -5.0, "it nods");
        go(&mut figure, &mut now, 6000.0);
        assert!(figure.params.over.is_none());
        other.motion.faces.wear(Some("nobody"), 1.0);
        while then < now - 1.0 {
            go(&mut other, &mut then, 1.0);
        }
        for p in ["ParamMouthForm", "ParamMouthOpenY", "ParamEyeLSmile"] {
            assert_eq!(at(&figure, p), at(&other, p), "{p}");
        }
    }

    #[test]
    fn broken_ones_are_left_out() {
        let params = crate::figure::pose::Params::new(&[]);
        let bad = serde_json::json!([{"id": 5}, {"id": "x", "parameters": [{"parameter": "ParamNone", "value": 1}]}, 7]);
        let moves = serde_json::json!({"Nod": [], "Bow": [{"curves": [{"parameter": "ParamNone", "keys": [[0, 1]]}]}], "Hop": 3});
        assert_eq!(super::Faces::new(&bad, &moves, &params).names(), [vec![], vec![]]);
        assert_eq!(super::Faces::new(&serde_json::Value::Null, &serde_json::json!("x"), &params).names(), [vec![], vec![]]);
    }
}
