//! Draws what egui asks for on the processor: flat and textured triangles with smooth colours.
use egui::epaint::{ClippedPrimitive, ImageData, Primitive, Vertex};
use egui::{ColorImage, TextureId, TexturesDelta};
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Default)]
pub struct Painter {
    images: HashMap<TextureId, Arc<ColorImage>>,
}

const FINE: f32 = 256.0; // parts of a pixel

impl Painter {
    pub fn take(&mut self, delta: &TexturesDelta) {
        for (id, new) in &delta.set {
            let ImageData::Color(patch) = &new.image;
            let Some([left, top]) = new.pos else {
                self.images.insert(*id, patch.clone());
                continue;
            };
            let Some(image) = self.images.get_mut(id) else { continue };
            let image = Arc::make_mut(image);
            let (wide, across) = (image.size[0], patch.size[0]);
            for (y, row) in patch.pixels.chunks_exact(across).enumerate() {
                let at = (top + y) * wide + left;
                image.pixels[at..at + across].copy_from_slice(row);
            }
        }
        for id in &delta.free {
            self.images.remove(id);
        }
    }

    /// Over whatever the pixels held: ARGB, colours multiplied by alpha.
    pub fn draw(&self, shapes: &[ClippedPrimitive], scale: f32, width: usize, height: usize, pixels: &mut [u32]) {
        for ClippedPrimitive { clip_rect: c, primitive } in shapes {
            let Primitive::Mesh(mesh) = primitive else { continue };
            let Some(image) = self.images.get(&mesh.texture_id) else { continue };
            let edge = |v: f32, most: usize| (v * scale).round().clamp(0.0, most as f32) as i64;
            let clip = [edge(c.min.x, width), edge(c.max.x, width), edge(c.min.y, height), edge(c.max.y, height)];
            for t in mesh.indices.chunks_exact(3) {
                triangle(t.iter().map(|&i| mesh.vertices[i as usize]).collect::<Vec<_>>().try_into().unwrap(), image, scale, clip, width, pixels);
            }
        }
    }
}

/// A few words on a small plate, for beside her buttons: width, height and pixels.
pub fn label(text: &str, look: &crate::panel::theme::Look, scale: f32) -> (usize, usize, Vec<u32>) {
    use crate::panel::theme::{color, fonts};
    let ctx = egui::Context::default();
    ctx.set_fonts(fonts());
    let mut size = egui::Vec2::ZERO;
    let mut input = egui::RawInput::default();
    input.viewports.entry(input.viewport_id).or_default().native_pixels_per_point = Some(scale);
    let out = ctx.run_ui(input, |ui| {
        let words = ui.painter().layout_no_wrap(text.into(), egui::FontId::monospace(12.0), color(look.text));
        size = (words.size() + egui::vec2(16.0, 8.0)).ceil();
        let plate = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
        ui.painter().rect(plate, 4.0, color(look.panel), egui::Stroke::new(1.0, color(look.line)), egui::StrokeKind::Inside);
        ui.painter().galley(egui::pos2(8.0, 4.0), words, color(look.text));
    });
    let mut painter = Painter::default();
    painter.take(&out.textures_delta);
    let (w, h) = ((size.x * scale).ceil() as usize, (size.y * scale).ceil() as usize);
    let mut pixels = vec![0; w * h];
    painter.draw(&ctx.tessellate(out.shapes, scale), scale, w, h, &mut pixels);
    (w, h, pixels)
}

fn triangle(mut v: [Vertex; 3], image: &ColorImage, scale: f32, [left, right, top, bottom]: [i64; 4], width: usize, pixels: &mut [u32]) {
    let fine = |v: &Vertex| ((v.pos.x * scale * FINE).round() as i64, (v.pos.y * scale * FINE).round() as i64);
    let mut p = [fine(&v[0]), fine(&v[1]), fine(&v[2])];
    let area = |a: (i64, i64), b: (i64, i64), c: (i64, i64)| (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
    let mut whole = area(p[0], p[1], p[2]);
    if whole == 0 {
        return;
    }
    if whole < 0 {
        v.swap(1, 2);
        p.swap(1, 2);
        whole = -whole;
    }
    let one = FINE as i64;
    let low = |a: i64, b: i64, c: i64| a.min(b).min(c).div_euclid(one);
    let high = |a: i64, b: i64, c: i64| a.max(b).max(c).div_euclid(one) + 1;
    let (x0, x1) = (low(p[0].0, p[1].0, p[2].0).max(left), high(p[0].0, p[1].0, p[2].0).min(right));
    let (y0, y1) = (low(p[0].1, p[1].1, p[2].1).max(top), high(p[0].1, p[1].1, p[2].1).min(bottom));
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    // For the edge across from each corner: its value at the first pixel, and its steps. A pixel on a shared edge
    // belongs to one triangle only, or see-through shapes would show their seams.
    let first = (x0 * one + one / 2, y0 * one + one / 2);
    let edges: [(i64, i64, i64); 3] = std::array::from_fn(|i| {
        let (a, b) = (p[(i + 1) % 3], p[(i + 2) % 3]);
        let (dx, dy) = (-(b.1 - a.1), b.0 - a.0);
        let mine = b.1 < a.1 || (b.1 == a.1 && b.0 > a.0);
        (area(a, b, first) - !mine as i64, dx * one, dy * one)
    });
    let part = |c: egui::Color32| c.to_array().map(|v| v as f32);
    let colors = v.map(|v| part(v.color));
    let flat = v.iter().all(|o| o.uv == v[0].uv && o.color == v[0].color).then(|| tinted(sample(image, v[0].uv.x, v[0].uv.y), colors[0]));
    if flat.is_some_and(|c| c[3] < 0.5 && c[0] + c[1] + c[2] < 0.5) {
        return;
    }
    let share = 1.0 / whole as f32;
    for y in y0..y1 {
        let down = y - y0;
        let row = &mut pixels[y as usize * width + x0 as usize..y as usize * width + x1 as usize];
        let mut e = edges.map(|(at, _, dy)| at + dy * down);
        for pixel in row {
            if e[0] >= 0 && e[1] >= 0 && e[2] >= 0 {
                let color = flat.unwrap_or_else(|| {
                    let (b, c) = (e[1] as f32 * share, e[2] as f32 * share);
                    let a = 1.0 - b - c;
                    let mixed = |f: &dyn Fn(usize) -> f32| f(0) * a + f(1) * b + f(2) * c;
                    let color = std::array::from_fn(|i| mixed(&|k| colors[k][i]));
                    tinted(sample(image, mixed(&|k| v[k].uv.x), mixed(&|k| v[k].uv.y)), color)
                });
                *pixel = over(*pixel, color);
            }
            for (e, edge) in e.iter_mut().zip(&edges) {
                *e += edge.1;
            }
        }
    }
}

fn tinted(texel: [f32; 4], color: [f32; 4]) -> [f32; 4] {
    std::array::from_fn(|i| texel[i] * color[i] / 255.0)
}

fn over(old: u32, [r, g, b, a]: [f32; 4]) -> u32 {
    let left = 1.0 - a / 255.0;
    let part = |new: f32, shift: u32| ((new + (old >> shift & 255) as f32 * left + 0.5).clamp(0.0, 255.0) as u32) << shift;
    part(b, 0) | part(g, 8) | part(r, 16) | part(a, 24)
}

fn sample(image: &ColorImage, u: f32, v: f32) -> [f32; 4] {
    let [w, h] = image.size;
    let (x, y) = ((u * w as f32 - 0.5).clamp(0.0, w as f32 - 1.0), (v * h as f32 - 0.5).clamp(0.0, h as f32 - 1.0));
    let (x0, y0) = (x as usize, y as usize);
    let (fx, fy) = (x - x0 as f32, y - y0 as f32);
    let at = |x: usize, y: usize| image.pixels[y.min(h - 1) * w + x.min(w - 1)].to_array().map(|v| v as f32);
    if fx < 0.004 && fy < 0.004 {
        return at(x0, y0);
    }
    let (a, b, c, d) = (at(x0, y0), at(x0 + 1, y0), at(x0, y0 + 1), at(x0 + 1, y0 + 1));
    std::array::from_fn(|i| (a[i] * (1.0 - fx) + b[i] * fx) * (1.0 - fy) + (c[i] * (1.0 - fx) + d[i] * fx) * fy)
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Color32, Rect, pos2};

    #[test]
    fn a_see_through_square_has_no_seam_and_right_edges() {
        let mut painter = Painter::default();
        painter.images.insert(TextureId::default(), Arc::new(ColorImage::filled([1, 1], Color32::WHITE)));
        let mut mesh = egui::Mesh::default();
        mesh.add_colored_rect(Rect::from_min_max(pos2(2.0, 3.0), pos2(9.0, 8.0)), Color32::from_rgba_premultiplied(64, 0, 0, 128));
        let shape = ClippedPrimitive { clip_rect: Rect::from_min_max(pos2(0.0, 0.0), pos2(8.0, 20.0)), primitive: Primitive::Mesh(mesh) };
        let mut pixels = vec![0u32; 12 * 12];
        painter.draw(&[shape], 1.0, 12, 12, &mut pixels);
        for y in 0..12 {
            for x in 0..12 {
                let inside = (2..8).contains(&x) && (3..8).contains(&y);
                assert_eq!(pixels[y * 12 + x], if inside { 0x80400000 } else { 0 }, "{x},{y}");
            }
        }
    }
}
