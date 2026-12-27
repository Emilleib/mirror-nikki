//! The .iki file: what of it is drawn and moved. Loops and hair chains are not read; without them it stands and moves all the same.
use crate::Error;
use serde::Deserialize;
use std::collections::HashMap;


#[derive(Deserialize)]
pub struct Parameter {
    pub id: String,
    pub min: f64,
    pub max: f64,
    pub default: f64,
}

impl Parameter {
    pub fn rest(&self) -> f64 {
        let base = if self.default.is_finite() { self.default } else { 0.0 };
        base.min(self.max).max(self.min)
    }
}

#[derive(Deserialize)]
pub struct Keyform {
    #[serde(default)]
    pub value: f64,
    pub offsets: Vec<f32>,
}

#[derive(Deserialize)]
pub struct Warp {
    pub parameter: String,
    pub keyforms: Vec<Keyform>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Warp2d {
    pub parameter: String,
    pub parameter_y: String,
    pub values_x: Vec<f64>,
    pub values_y: Vec<f64>,
    pub keyforms2d: Vec<Keyform>,
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "camelCase")]
pub enum Channel {
    TranslateX,
    TranslateY,
    Rotate,
    ScaleX,
    ScaleY,
    Opacity,
}

#[derive(Deserialize)]
pub struct Binding {
    pub parameter: String,
    pub channel: Channel,
    pub from: f64,
    pub to: f64,
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "camelCase", default)]
pub struct Transform {
    pub x: f64,
    pub y: f64,
    pub rotation: f64,
    pub scale_x: f64,
    pub scale_y: f64,
    pub opacity: f64,
}

impl Default for Transform {
    fn default() -> Self {
        Transform { x: 0.0, y: 0.0, rotation: 0.0, scale_x: 1.0, scale_y: 1.0, opacity: 1.0 }
    }
}

#[derive(Deserialize)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

#[derive(Deserialize, Clone)]
pub struct Grid {
    pub cols: usize,
    pub rows: usize,
    pub points: Vec<f32>,
}

#[derive(Deserialize)]
pub struct Deformer {
    pub id: String,
    pub parent: Option<String>,
    #[serde(default)]
    pub kind: Option<String>,
    pub pivot: Option<Point>,
    #[serde(default)]
    pub transform: Transform,
    #[serde(default)]
    pub bindings: Vec<Binding>,
    pub grid: Option<Grid>,
    #[serde(default)]
    pub warps: Vec<Warp>,
    pub warp2d: Option<Warp2d>,
}

#[derive(Deserialize)]
pub struct Uv {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Deserialize)]
pub struct TextureUse {
    pub index: usize,
    pub uv: Uv,
}

#[derive(Deserialize)]
pub struct Mesh {
    pub vertices: Vec<f32>,
    pub uvs: Vec<f32>,
    pub indices: Vec<u16>,
}

#[derive(Deserialize)]
pub struct Clip {
    pub masks: Vec<String>,
}

#[derive(Deserialize)]
pub struct Part {
    pub id: String,
    pub color: [f64; 4],
    pub width: f64,
    pub height: f64,
    #[serde(default)]
    pub transform: Transform,
    pub order: f64,
    pub texture: Option<TextureUse>,
    pub deformer: Option<String>,
    pub mesh: Option<Mesh>,
    #[serde(default)]
    pub warps: Vec<Warp>,
    pub warp2d: Option<Warp2d>,
    #[serde(default)]
    pub bindings: Vec<Binding>,
    pub clip: Option<Clip>,
    pub occlusion: Option<serde::de::IgnoredAny>,
}

#[derive(Deserialize)]
pub struct RigInput {
    pub parameter: String,
    pub weight: f64,
    #[serde(default)]
    pub mode: Option<String>,
}

#[derive(Deserialize)]
pub struct RigOutput {
    pub parameter: String,
    pub scale: f64,
}

#[derive(Deserialize)]
pub struct Rig {
    pub input: Option<RigInput>,
    #[serde(default)]
    pub inputs: Vec<RigInput>,
    pub output: RigOutput,
    pub mass: f64,
    pub stiffness: f64,
    pub damping: f64,
}

#[derive(Deserialize)]
pub struct Source<'a> {
    #[serde(borrow)]
    pub source: std::borrow::Cow<'a, str>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Model<'a> {
    #[serde(borrow, default)]
    pub textures: Vec<Source<'a>>,
    pub parameters: Vec<Parameter>,
    pub parts: Vec<Part>,
    #[serde(default)]
    pub deformers: Vec<Deformer>,
    #[serde(default)]
    pub physics: Vec<Rig>,
    #[serde(default)]
    pub expressions: serde_json::Value, // both are for `face.rs`, which takes of them what it can
    #[serde(default)]
    pub motions: serde_json::Value,
}

impl<'a> Model<'a> {
    /// Reads and checks the model: every name leads somewhere and every list has the length its use needs,
    /// so drawing never has to ask.
    pub fn read(text: &'a str) -> Result<Self, Error> {
        let mut model: Model = serde_json::from_str(text)?;
        model.parts.sort_by(|a, b| a.order.total_cmp(&b.order));
        let deformers: HashMap<&str, &Deformer> = model.deformers.iter().map(|d| (d.id.as_str(), d)).collect();
        let keyed = |warps: &[Warp], warp2d: &Option<Warp2d>, len: usize, who: &str| -> Result<(), Error> {
            let fits = |k: &Keyform| k.offsets.len() == len;
            if warps.iter().any(|w| w.keyforms.is_empty() || !w.keyforms.iter().all(fits)) {
                return Err(format!("{who}: a warp does not fit it").into());
            }
            if let Some(w) = warp2d {
                let (x, y) = (w.values_x.len(), w.values_y.len());
                if x < 2 || y < 2 || w.keyforms2d.len() != x * y || !w.keyforms2d.iter().all(fits) {
                    return Err(format!("{who}: a two-way warp does not fit it").into());
                }
            }
            Ok(())
        };
        for d in &model.deformers {
            let mut above = d.parent.as_deref();
            for depth in 0.. {
                let Some(id) = above else { break };
                let parent = deformers.get(id).ok_or_else(|| format!("{}: there is no deformer {id}", d.id))?;
                if depth > model.deformers.len() {
                    return Err(format!("{}: its parents go in a circle", d.id).into());
                }
                above = parent.parent.as_deref();
            }
            if d.is_warp() {
                let grid = d.grid.as_ref().ok_or_else(|| format!("{}: it has no grid", d.id))?;
                let len = (grid.cols + 1) * (grid.rows + 1) * 2;
                if grid.cols == 0 || grid.rows == 0 || grid.points.len() != len {
                    return Err(format!("{}: its grid has the wrong size", d.id).into());
                }
                if d.parent.as_ref().is_some_and(|p| deformers[p.as_str()].is_warp()) {
                    return Err(format!("{}: a warp cannot hang from a warp", d.id).into());
                }
                keyed(&d.warps, &d.warp2d, len, &d.id)?;
            } else if d.pivot.is_none() {
                return Err(format!("{}: it has no pivot", d.id).into());
            }
        }
        for p in &model.parts {
            if p.occlusion.is_some() {
                return Err(format!("{}: occlusion is not supported yet", p.id).into());
            }
            if p.deformer.as_ref().is_some_and(|d| !deformers.contains_key(d.as_str())) {
                return Err(format!("{}: its deformer is missing", p.id).into());
            }
            if p.texture.as_ref().is_some_and(|t| t.index >= model.textures.len()) {
                return Err(format!("{}: its texture is missing", p.id).into());
            }
            if let Some(m) = &p.mesh {
                let points = m.vertices.len() / 2;
                if m.uvs.len() != m.vertices.len() || m.indices.len() % 3 != 0 || m.indices.iter().any(|&i| i as usize >= points) {
                    return Err(format!("{}: its mesh is broken", p.id).into());
                }
                keyed(&p.warps, &p.warp2d, m.vertices.len(), &p.id)?;
            }
        }
        if model.physics.iter().any(|r| r.input.is_none() && r.inputs.is_empty()) {
            return Err("a physics rig has no input".into());
        }
        Ok(model)
    }
}

impl Deformer {
    pub fn is_warp(&self) -> bool {
        self.kind.as_deref() == Some("warp")
    }
}

/// The bytes of a base64 data: URL.
pub fn data_url(source: &str) -> Result<Vec<u8>, Error> {
    let (head, body) = source.split_once(',').ok_or("a texture is not inside the file")?;
    if !head.starts_with("data:image/png") || !head.ends_with(";base64") {
        return Err("only PNG textures inside the file are supported yet".into());
    }
    let mut out = Vec::with_capacity(body.len() / 4 * 3);
    let (mut bits, mut have) = (0u32, 0);
    for c in body.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            _ => return Err("a texture is damaged".into()),
        };
        bits = bits << 6 | v as u32;
        have += 6;
        if have >= 8 {
            have -= 8;
            out.push((bits >> have) as u8);
        }
    }
    Ok(out)
}
