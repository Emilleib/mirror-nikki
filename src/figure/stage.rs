//! The figure as a whole: read from a file, moved by time, drawn at a size.
use crate::Error;
use crate::figure::face::Faces;
use crate::figure::model::{Model, data_url};
use crate::figure::motion::{Chance, Motion};
use crate::figure::pose::{Body, Params};
use crate::figure::raster::{Canvas, Paint, Pass, Texture, png_size, Slots};

const HEADROOM: f64 = 0.06;
const MEASURE: f64 = 1024.0;
const DRAWN: u32 = 16;

/// A box in model units: its centre and size.
#[derive(Clone, Copy, Debug)]
pub struct View {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

pub struct Figure {
    pub params: Params,
    pub motion: Motion,
    pub body: Body,
    textures: Vec<Texture>,
    level: u32,
    pub bounds: View,
    pub mouth: f64,
    mouth_at: Option<usize>,
    marks: Vec<u8>,
    spots: Vec<[f32; 2]>,
    slots: Slots,
    shown: Vec<f32>, // where every point and how strong every piece was in the last frame drawn
}

/// How often the textures can be halved and still have a texel for every pixel.
fn level_for(density: f64, units_per_pixel: f64) -> u32 {
    (density * units_per_pixel).log2().floor().clamp(0.0, 4.0) as u32
}

impl Figure {
    /// `tall` is about how many pixels high she will be; None keeps the textures as they are.
    /// `cut` is the share of her height, from below, to leave out.
    pub fn read(text: &str, tall: Option<f64>, cut: f64, chance: Chance) -> Result<Self, Error> {
        let mut model = Model::read(text)?;
        let pictures = std::mem::take(&mut model.textures).iter().map(|t| data_url(&t.source)).collect::<Result<Vec<_>, _>>()?;
        let sizes = pictures.iter().map(|p| png_size(p)).collect::<Result<Vec<_>, _>>()?;
        let params = Params::new(&model.parameters);
        let mut motion = Motion::new(std::mem::take(&mut model.physics), &params, chance);
        motion.faces = Faces::new(&model.expressions, &model.motions, &params);
        let mut body = Body::from_model(model, &sizes, &params);
        body.pose(&params);
        let mut points = body.pieces.iter().filter(|p| p.opacity > 0.0).flat_map(|p| p.points.chunks_exact(2));
        let first = points.next().ok_or("the model has nothing to draw")?;
        let mut lo = [first[0], first[1]];
        let mut hi = lo;
        for p in points {
            for i in 0..2 {
                lo[i] = lo[i].min(p[i]);
                hi[i] = hi[i].max(p[i]);
            }
        }
        let middle = |i: usize| (lo[i] as f64 + hi[i] as f64) / 2.0;
        let span = |i: usize| (hi[i] as f64 - lo[i] as f64).max(1.0);
        let whole = View { x: middle(0), y: middle(1), width: span(0), height: span(1) };
        let density = body.pieces.iter().map(|p| p.density).fold(0.0, f64::max);
        let level = tall.map_or(0, |tall| level_for(density, whole.height * (1.0 - cut) / tall));
        let textures = pictures.into_iter().map(|p| Texture::read(&p, level)).collect::<Result<Vec<_>, _>>()?;
        for piece in &mut body.pieces {
            let Some(texture) = piece.texture.map(|t| &textures[t]) else { continue };
            piece.fence = texture.fence(piece.area);
            // Triangles with nothing on them are many: the meshes are wider than what is painted on them.
            let corner = |i: u16| [piece.uvs[i as usize * 2], piece.uvs[i as usize * 2 + 1]];
            let shown = piece.indices.chunks_exact(3).filter(|t| !texture.empty([corner(t[0]), corner(t[1]), corner(t[2])], piece.fence));
            piece.indices = shown.flatten().copied().collect();
        }
        let mouth_at = params.find("ParamMouthOpenY");
        let mut figure = Figure { params, motion, body, textures, level, bounds: whole, mouth: 0.0, mouth_at, marks: Vec::new(), spots: Vec::new(), shown: Vec::new(), slots: Slots::default() };
        let drawn = figure.measure(whole).unwrap_or(whole);
        let hidden = drawn.height * cut;
        figure.bounds = View { y: drawn.y + hidden / 2.0, height: drawn.height - hidden, ..drawn };
        figure.marks = Vec::new(); // the measuring ones were larger
        Ok(figure)
    }

    /// Whether textures read for another height would suit this one better.
    pub fn outgrown(&self, tall: f64) -> bool {
        let density = self.body.pieces.iter().map(|p| p.density).fold(0.0, f64::max);
        level_for(density, self.bounds.height / tall) != self.level
    }

    /// The box around what is really drawn, transparent margins left out.
    fn measure(&mut self, frame: View) -> Option<View> {
        let size = |units: f64| (MEASURE * units / frame.width.max(frame.height)).ceil().max(1.0) as usize;
        let (w, h) = (size(frame.width), size(frame.height));
        let mut pixels = vec![0u32; w * h];
        self.draw(frame, w, h, &mut pixels);
        let drawn = |x: usize, y: usize| pixels[y * w + x] >> 24 > DRAWN;
        let left = (0..w).find(|&x| (0..h).any(|y| drawn(x, y)))?;
        let right = (0..w).rev().find(|&x| (0..h).any(|y| drawn(x, y)))? + 1;
        let top = (0..h).find(|&y| (0..w).any(|x| drawn(x, y)))?;
        let bottom = (0..h).rev().find(|&y| (0..w).any(|x| drawn(x, y)))? + 1;
        let fit = (w as f64 / frame.width).min(h as f64 / frame.height);
        let x = |px: usize| (frame.x + (px as f64 - w as f64 / 2.0) / fit).clamp(frame.x - frame.width / 2.0, frame.x + frame.width / 2.0);
        let y = |py: usize| (frame.y + (h as f64 / 2.0 - py as f64) / fit).clamp(frame.y - frame.height / 2.0, frame.y + frame.height / 2.0);
        Some(View { x: (x(left) + x(right)) / 2.0, y: (y(top) + y(bottom)) / 2.0, width: x(right) - x(left), height: y(top) - y(bottom) })
    }

    /// Width over height of a window that fits her exactly.
    pub fn aspect(&self) -> f64 {
        self.bounds.width / (self.bounds.height * (1.0 + HEADROOM))
    }

    /// All of her, standing on the lower edge of a window of this size.
    pub fn view(&self, w: usize, h: usize) -> View {
        let b = self.bounds;
        let height = (b.height * (1.0 + HEADROOM)).max(b.width * h as f64 / w as f64);
        View { x: b.x, y: b.y - b.height / 2.0 + height / 2.0, width: height * w as f64 / h as f64, height }
    }

    /// Moves her to `now` (milliseconds). Whether that shows: whether anything is `least` pixels or more from where
    /// it was last drawn in a window this high. Posing costs a fiftieth of drawing.
    pub fn moved(&mut self, now: f64, h: usize, least: f32) -> bool {
        self.motion.update(now, &mut self.params);
        self.params.set(self.mouth_at, self.motion.faces.mouth(self.mouth));
        self.body.pose(&self.params);
        let far = least * (self.bounds.height * (1.0 + HEADROOM)) as f32 / h as f32;
        let mut shown = self.shown.iter();
        self.body.pieces.iter().any(|p| {
            let Some(&opacity) = shown.next() else { return true };
            if (opacity - p.opacity as f32).abs() > 1.0 / 32.0 || (opacity > 0.0) != (p.opacity > 0.0) {
                return true;
            }
            let before = shown.by_ref().take(p.points.len());
            let most = p.points.iter().zip(before).fold(0.0, |m: f32, (a, b)| m.max((a - b).abs()));
            p.opacity > 0.0 && most >= far
        })
    }

    /// Draws her as she stands, over whatever the pixels held.
    pub fn show(&mut self, w: usize, h: usize, pixels: &mut [u32]) {
        self.shown.clear();
        for p in &self.body.pieces {
            self.shown.push(p.opacity as f32);
            self.shown.extend(&p.points);
        }
        self.draw(self.view(w, h), w, h, pixels);
    }

    pub fn advance(&mut self, now: f64) {
        self.motion.update(now, &mut self.params);
    }

    pub fn draw(&mut self, view: View, w: usize, h: usize, pixels: &mut [u32]) {
        pixels.fill(0);
        self.marks.resize(w * h, 0);
        let mut canvas = Canvas { width: w, height: h, pixels, marks: &mut self.marks, slots: &mut self.slots, narrow: false };
        let fit = (w as f64 / view.width).min(h as f64 / view.height) as f32;
        let (left, top) = (w as f32 / 2.0 - view.x as f32 * fit, h as f32 / 2.0 + view.y as f32 * fit);
        let mut put = |at: usize, pass: Pass, canvas: &mut Canvas| {
            let piece = &self.body.pieces[at];
            let alpha = piece.color[3] * piece.opacity;
            if alpha <= 0.0 {
                return;
            }
            let part = |c: f64| (c * alpha * 256.0).round().clamp(0.0, 256.0) as u32;
            let [r, g, b, _] = piece.color;
            self.spots.clear();
            self.spots.extend(piece.points.chunks_exact(2).map(|p| [left + p[0] * fit, top - p[1] * fit]));
            let texture = piece.texture.map(|t| &self.textures[t]);
            canvas.triangles(&self.spots, &piece.uvs, &piece.indices, &Paint { fence: piece.fence, texture, tint: [part(b), part(g), part(r), part(1.0)], pass });
        };
        for (at, piece) in self.body.pieces.iter().enumerate().rev() {
            if piece.masks.is_empty() {
                put(at, Pass::Plain, &mut canvas);
            } else if piece.opacity > 0.0 {
                canvas.marks.fill(0);
                piece.masks.iter().for_each(|&m| put(m, Pass::Mark, &mut canvas));
                put(at, Pass::Inside, &mut canvas);
            }
        }
    }
}
