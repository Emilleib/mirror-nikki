//! From parameter values to where every vertex lands, in model units (y up).
use crate::figure::model::{Binding, Channel, Deformer, Grid, Model, Parameter, Transform, Warp, Warp2d};
use std::collections::HashMap;

/// Column-major 2x3: x' = a x + c y + e, y' = b x + d y + f.
pub type Affine = [f64; 6];

pub fn translate(x: f64, y: f64) -> Affine {
    [1.0, 0.0, 0.0, 1.0, x, y]
}

pub fn multiply(a: &Affine, b: &Affine) -> Affine {
    [
        a[0] * b[0] + a[2] * b[1],
        a[1] * b[0] + a[3] * b[1],
        a[0] * b[2] + a[2] * b[3],
        a[1] * b[2] + a[3] * b[3],
        a[0] * b[4] + a[2] * b[5] + a[4],
        a[1] * b[4] + a[3] * b[5] + a[5],
    ]
}

fn apply(m: &Affine, x: f64, y: f64) -> (f64, f64) {
    (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
}

fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

/// The parameters by number, so a frame never looks up a name.
pub struct Params {
    index: HashMap<String, usize>,
    pub min: Vec<f64>,
    pub max: Vec<f64>,
    pub rest: Vec<f64>,
    pub value: Vec<f64>,
    pub over: Option<(usize, f64)>, // one that goes further than its range, and by how much; only what bends follows it
}

impl Params {
    pub fn new(list: &[Parameter]) -> Self {
        let rest: Vec<f64> = list.iter().map(Parameter::rest).collect();
        Params {
            index: list.iter().enumerate().map(|(i, p)| (p.id.clone(), i)).collect(),
            min: list.iter().map(|p| p.min).collect(),
            max: list.iter().map(|p| p.max).collect(),
            value: rest.clone(),
            rest,
            over: None,
        }
    }

    pub fn find(&self, id: &str) -> Option<usize> {
        self.index.get(id).copied()
    }

    /// Clamped to its range; a value that is no number changes nothing.
    pub fn set(&mut self, at: Option<usize>, value: f64) {
        if let Some(i) = at
            && value.is_finite()
        {
            self.value[i] = value.min(self.max[i]).max(self.min[i]);
        }
    }

    fn get(&self, at: Option<usize>) -> f64 {
        at.map_or(0.0, |i| self.value[i])
    }

    fn normalized(&self, at: Option<usize>) -> f64 {
        at.map_or(0.0, |i| {
            let span = self.max[i] - self.min[i];
            if span == 0.0 { 0.0 } else { (self.value[i] - self.min[i]) / span }
        })
    }
}

struct Keys {
    at: Option<usize>,
    values: Vec<f64>,
    offsets: Vec<Vec<f32>>,
}

struct Keys2 {
    x: Option<usize>,
    y: Option<usize>,
    values_x: Vec<f64>,
    values_y: Vec<f64>,
    offsets: Vec<Vec<f32>>,
}

/// What moves the points of a mesh or a grid.
struct Bend {
    keys: Vec<Keys>,
    two: Option<Keys2>,
}

fn add(out: &mut [f32], from: &[f32], share: f64) {
    let share = share as f32;
    if share != 0.0 {
        for (o, v) in out.iter_mut().zip(from) {
            *o += v * share;
        }
    }
}

/// The interval of `values` that holds `v`, and how far along it.
fn between(values: &[f64], v: f64) -> (usize, f64) {
    let last = values.len() - 1;
    if v <= values[0] {
        return (0, 0.0);
    }
    if v >= values[last] {
        return (last - 1, 1.0);
    }
    let i = (1..last).rev().find(|&k| values[k] <= v).unwrap_or(0);
    (i, (v - values[i]) / (values[i + 1] - values[i]))
}

impl Bend {
    fn new(warps: Vec<Warp>, warp2d: Option<Warp2d>, params: &Params) -> Self {
        let keys = warps.into_iter().map(|w| Keys {
            at: params.find(&w.parameter),
            values: w.keyforms.iter().map(|k| k.value).collect(),
            offsets: w.keyforms.into_iter().map(|k| k.offsets).collect(),
        });
        let two = warp2d.map(|w| Keys2 {
            x: params.find(&w.parameter),
            y: params.find(&w.parameter_y),
            values_x: w.values_x,
            values_y: w.values_y,
            offsets: w.keyforms2d.into_iter().map(|k| k.offsets).collect(),
        });
        Bend { keys: keys.collect(), two }
    }

    fn apply(&self, rest: &[f32], params: &Params, out: &mut [f32]) {
        out.copy_from_slice(rest);
        for k in &self.keys {
            if k.values.len() == 1 {
                add(out, &k.offsets[0], 1.0);
                continue;
            }
            let (i, mut t) = between(&k.values, params.get(k.at));
            if let Some((at, by)) = params.over
                && k.at == Some(at)
            {
                t += by / (k.values[i + 1] - k.values[i]);
            }
            add(out, &k.offsets[i], 1.0 - t);
            add(out, &k.offsets[i + 1], t);
        }
        if let Some(k) = &self.two {
            let (ix, tx) = between(&k.values_x, params.get(k.x));
            let (iy, ty) = between(&k.values_y, params.get(k.y));
            let row = k.values_x.len();
            add(out, &k.offsets[iy * row + ix], (1.0 - tx) * (1.0 - ty));
            add(out, &k.offsets[iy * row + ix + 1], tx * (1.0 - ty));
            add(out, &k.offsets[(iy + 1) * row + ix], (1.0 - tx) * ty);
            add(out, &k.offsets[(iy + 1) * row + ix + 1], tx * ty);
        }
    }
}

struct Bound {
    at: Option<usize>,
    channel: Channel,
    from: f64,
    to: f64,
}

struct Placing {
    base: Transform,
    bindings: Vec<Bound>,
}

impl Placing {
    fn new(base: Transform, bindings: Vec<Binding>, params: &Params) -> Self {
        let bindings = bindings.into_iter().map(|b| Bound { at: params.find(&b.parameter), channel: b.channel, from: b.from, to: b.to });
        Placing { base, bindings: bindings.collect() }
    }

    fn now(&self, params: &Params) -> Transform {
        let mut t = self.base;
        for b in &self.bindings {
            let value = lerp(b.from, b.to, params.normalized(b.at));
            match b.channel {
                Channel::TranslateX => t.x += value,
                Channel::TranslateY => t.y += value,
                Channel::Rotate => t.rotation += value,
                Channel::ScaleX => t.scale_x += value,
                Channel::ScaleY => t.scale_y += value,
                Channel::Opacity => t.opacity *= value,
            }
        }
        t
    }
}

fn placed(t: &Transform, width: f64, height: f64) -> Affine {
    let (s, c) = t.rotation.to_radians().sin_cos();
    let (w, h) = (width * t.scale_x, height * t.scale_y);
    [c * w, s * w, -s * h, c * h, t.x, t.y]
}

/// A place in a grid: its cell's corner points and how far along each side.
struct InGrid {
    at: [usize; 4], // indices of x: top left, top right, bottom left, bottom right
    s: f64,
    t: f64,
}

fn find_in(x: f64, y: f64, grid: &Grid) -> InGrid {
    let p = |i: usize| grid.points[i] as f64;
    let stride = grid.cols + 1;
    let col = (0..grid.cols).find(|c| x < p((c + 1) * 2)).unwrap_or(grid.cols - 1);
    let row = (0..grid.rows).find(|r| y > p((r + 1) * stride * 2 + 1)).unwrap_or(grid.rows - 1);
    let (left, right) = (p(col * 2), p((col + 1) * 2));
    let (top, bottom) = (p(row * stride * 2 + 1), p((row + 1) * stride * 2 + 1));
    let first = (row * stride + col) * 2;
    InGrid {
        at: [first, first + 2, first + stride * 2, first + stride * 2 + 2],
        s: ((x - left) / (right - left)).clamp(0.0, 1.0),
        t: ((top - y) / (top - bottom)).clamp(0.0, 1.0),
    }
}

fn sample(points: &[f32], g: &InGrid) -> (f64, f64) {
    let axis = |o: usize| {
        let p = |k: usize| points[g.at[k] + o] as f64;
        lerp(lerp(p(0), p(1), g.s), lerp(p(2), p(3), g.s), g.t)
    };
    (axis(0), axis(1))
}

/// How a grid carries something stiff at `pivot`: it moves and turns with the cell it is in, unstretched.
fn ride(px: f64, py: f64, rest: &Grid, now: &[f32]) -> Affine {
    let g = find_in(px, py, rest);
    let (x, y) = sample(now, &g);
    let [i00, i10, i01, i11] = g.at;
    let q = |i: usize| now[i] as f64;
    let r = |i: usize| rest.points[i] as f64;
    let wide = r(i10) - r(i00);
    let high = r(i00 + 1) - r(i01 + 1);
    let ex = |o: usize| lerp(q(i10 + o) - q(i00 + o), q(i11 + o) - q(i01 + o), g.t) / wide;
    let ey = |o: usize| -lerp(q(i01 + o) - q(i00 + o), q(i11 + o) - q(i10 + o), g.s) / high;
    let (s, c) = (ex(1) - ey(0)).atan2(ex(0) + ey(1)).sin_cos();
    [c, s, -s, c, x - (c * px - s * py), y - (s * px + c * py)]
}

enum Kind {
    Turn { pivot: (f64, f64), placing: Placing },
    Warp { grid: Grid, bend: Bend },
}

struct Joint {
    parent: Option<usize>,
    kind: Kind,
    world: Affine,    // Turn: from model rest to now. Warp: its parent's.
    local: Vec<f32>,  // Warp: the grid in its parent's space
    landed: Vec<f32>, // Warp: the grid in model space
}

/// One drawn piece. `points` are where its vertices are now, in model units.
pub struct Piece {
    pub id: String,
    pub color: [f64; 4],
    pub opacity: f64,
    pub texture: Option<usize>,
    pub uvs: Vec<f32>,
    pub indices: Vec<u16>,
    pub masks: Vec<usize>,
    /// Its place in the texture (x, y, width, height from 0 to 1), and the same as whole texels.
    pub area: [f32; 4],
    pub fence: [i32; 4],
    pub points: Vec<f32>,
    /// Texels in one model unit.
    pub density: f64,
    width: f64,
    height: f64,
    placing: Placing,
    joint: Option<usize>,
    rest: Vec<f32>,
    bend: Bend,
    local: Vec<f32>,
}

/// The whole figure, ready to be posed again and again.
pub struct Body {
    joints: Vec<Joint>, // parents first
    pub pieces: Vec<Piece>,
}

impl Body {
    /// `sizes` are the textures' widths and heights.
    pub fn new(deformers: Vec<Deformer>, parts: Vec<crate::figure::model::Part>, sizes: &[(u32, u32)], params: &Params) -> Self {
        let mut rest: Vec<Option<Deformer>> = deformers.into_iter().map(Some).collect();
        let mut at: HashMap<String, usize> = HashMap::new();
        let mut joints = Vec::new();
        while joints.len() < rest.len() {
            for slot in &mut rest {
                if slot.as_ref().is_none_or(|d| d.parent.as_ref().is_some_and(|p| !at.contains_key(p))) {
                    continue;
                }
                let d = slot.take().unwrap();
                at.insert(d.id.clone(), joints.len());
                let parent = d.parent.as_ref().map(|p| at[p]);
                let warp = d.is_warp();
                let len = d.grid.as_ref().map_or(0, |g| g.points.len());
                let kind = if warp {
                    Kind::Warp { grid: d.grid.unwrap(), bend: Bend::new(d.warps, d.warp2d, params) }
                } else {
                    let pivot = d.pivot.unwrap();
                    Kind::Turn { pivot: (pivot.x, pivot.y), placing: Placing::new(d.transform, d.bindings, params) }
                };
                joints.push(Joint { parent, kind, world: translate(0.0, 0.0), local: vec![0.0; len], landed: vec![0.0; len] });
            }
        }
        let order: HashMap<String, usize> = parts.iter().enumerate().map(|(i, p)| (p.id.clone(), i)).collect();
        let pieces = parts.into_iter().map(|p| {
            let (vertices, uvs, indices) = match p.mesh {
                Some(m) => (m.vertices, m.uvs, m.indices),
                None => {
                    let uv = p.texture.as_ref().map(|t| &t.uv);
                    let (x, y, w, h) = uv.map_or((0.0, 0.0, 0.0, 0.0), |u| (u.x as f32, u.y as f32, u.width as f32, u.height as f32));
                    (vec![-0.5, -0.5, 0.5, -0.5, -0.5, 0.5, 0.5, 0.5], vec![x, y + h, x + w, y + h, x, y, x + w, y], vec![0, 1, 2, 2, 1, 3])
                }
            };
            Piece {
                density: p.texture.as_ref().map_or(0.0, |t| t.uv.width * sizes[t.index].0 as f64 / p.width),
                masks: p.clip.map_or(Vec::new(), |c| c.masks.iter().filter_map(|m| order.get(m).copied()).collect()),
                joint: p.deformer.map(|d| at[&d]),
                placing: Placing::new(p.transform, p.bindings, params),
                bend: Bend::new(p.warps, p.warp2d, params),
                area: p.texture.as_ref().map_or([0.0; 4], |t| [t.uv.x as f32, t.uv.y as f32, t.uv.width as f32, t.uv.height as f32]),
                fence: [0; 4],
                texture: p.texture.map(|t| t.index),
                local: vec![0.0; vertices.len()],
                points: vec![0.0; vertices.len()],
                id: p.id, color: p.color, opacity: 1.0, width: p.width, height: p.height, rest: vertices, uvs, indices,
            }
        });
        Body { pieces: pieces.collect(), joints }
    }

    pub fn from_model(model: Model, sizes: &[(u32, u32)], params: &Params) -> Self {
        Body::new(model.deformers, model.parts, sizes, params)
    }

    /// Puts every piece where these values have it.
    pub fn pose(&mut self, params: &Params) {
        for i in 0..self.joints.len() {
            let (done, rest) = self.joints.split_at_mut(i);
            let joint = &mut rest[0];
            let parent = joint.parent.map(|p| &done[p]);
            match &joint.kind {
                Kind::Turn { pivot: (px, py), placing } => {
                    let local = multiply(&multiply(&translate(*px, *py), &placed(&placing.now(params), 1.0, 1.0)), &translate(-px, -py));
                    joint.world = match parent {
                        None => local,
                        Some(Joint { kind: Kind::Warp { grid, .. }, world, local: now, .. }) => multiply(world, &multiply(&ride(*px, *py, grid, now), &local)),
                        Some(above) => multiply(&above.world, &local),
                    };
                }
                Kind::Warp { grid, bend } => {
                    joint.world = parent.map_or(translate(0.0, 0.0), |p| p.world);
                    bend.apply(&grid.points, params, &mut joint.local);
                    land(&joint.local, &joint.world, &mut joint.landed);
                }
            }
        }
        for piece in &mut self.pieces {
            let t = piece.placing.now(params);
            piece.opacity = t.opacity;
            if piece.opacity * piece.color[3] <= 0.0 && piece.masks.is_empty() {
                continue; // not drawn, and a mask this faint would mark nothing
            }
            let place = placed(&t, piece.width, piece.height);
            piece.bend.apply(&piece.rest, params, &mut piece.local);
            match piece.joint.map(|j| &self.joints[j]) {
                None => land(&piece.local, &place, &mut piece.points),
                Some(Joint { kind: Kind::Warp { grid, .. }, landed, .. }) => {
                    for (from, to) in piece.local.chunks_exact(2).zip(piece.points.chunks_exact_mut(2)) {
                        let (x, y) = apply(&place, from[0] as f64, from[1] as f64);
                        let (x, y) = sample(landed, &find_in(x, y, grid));
                        to.copy_from_slice(&[x as f32, y as f32]);
                    }
                }
                Some(joint) => land(&piece.local, &multiply(&joint.world, &place), &mut piece.points),
            }
        }
    }
}

fn land(from: &[f32], m: &Affine, to: &mut [f32]) {
    for (from, to) in from.chunks_exact(2).zip(to.chunks_exact_mut(2)) {
        let (x, y) = apply(m, from[0] as f64, from[1] as f64);
        to.copy_from_slice(&[x as f32, y as f32]);
    }
}
