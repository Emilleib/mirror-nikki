//! A figure made of plain pictures: it breathes and sways a little, and other pictures of it take the main one's place
//! while it blinks, speaks, listens or thinks. Here is also how a file becomes such a picture.
use crate::Error;
use crate::figure::motion::Chance;
use crate::figure::raster::{Canvas, Paint, Pass, Slots, Texture, png_size};
use image::{DynamicImage, ImageDecoder, ImageReader, RgbaImage};
use std::io::Cursor;

/// The main one first; each with its name and what it is for.
pub const PARTS: [(&str, &str, &str); 5] = [
    ("idle", "Main picture", "Shown nearly always. The only one needed."),
    ("talk", "Speaking", "The same picture, mouth open."),
    ("blink", "Blinking", "The same picture, eyes shut."),
    ("listen", "Listening", "While the microphone is on."),
    ("think", "Thinking", "While a reply is on its way."),
];
const LONGEST: u32 = 1600;
const MARGIN: f32 = 0.035; // of the height, on every side: room to sway
const SLIMMEST: f32 = 0.5; // the buttons stand in the window too
const DRAWN: u32 = 12;
const BLINK: f64 = 130.0;

/// What the figure is doing.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Doing {
    pub mouth: f64,
    pub speaking: bool, // also between two words, when the mouth is shut
    pub listening: bool,
    pub thinking: bool,
}

/// Which picture shows now. Those that are not there are passed over.
fn choose(has: impl Fn(&str) -> bool, doing: Doing, shut: bool) -> &'static str {
    [("talk", doing.mouth > 0.15), ("listen", doing.listening), ("think", doing.thinking && !doing.listening), ("blink", shut)]
        .into_iter().find(|(part, now)| *now && has(part)).map_or("idle", |p| p.0)
}

pub struct Pictures {
    all: Vec<(&'static str, Texture)>, // the main one first
    size: (f32, f32), // of the main one, in pixels
    inside: [f32; 4], // left, top, right, bottom of what is drawn in any of them, as shares; what is cut off left out
    level: u32,
    chance: Chance,
    blink: f64, // when the eyes shut next
    lift: f64,
    doing: Doing,
    now: (&'static str, [[f32; 2]; 4]),
    shown: Option<(&'static str, [[f32; 2]; 4])>,
    marks: Vec<u8>,
    slots: Slots,
}

fn level_for(height: f32, tall: f64) -> u32 {
    (height as f64 / tall).log2().floor().clamp(0.0, 4.0) as u32
}

impl Pictures {
    /// `tall` is about how many pixels high it will be, `cut` the share of the height to leave out from below.
    pub fn read(files: Vec<(&'static str, Vec<u8>)>, tall: f64, cut: f64, chance: Chance) -> Result<Self, Error> {
        let (w, h) = png_size(&files.first().ok_or("there is no picture")?.1)?;
        let level = level_for(h as f32, tall);
        let all = files.into_iter().map(|(part, png)| Ok((part, Texture::read(&png, level)?))).collect::<Result<Vec<_>, Error>>()?;
        let boxes = all.iter().filter_map(|t| t.1.drawn(DRAWN));
        let mut inside = boxes.reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]).ok_or("the picture is empty")?;
        inside[3] -= (inside[3] - inside[1]) * cut as f32;
        Ok(Pictures { all, size: (w as f32, h as f32), inside, level, chance, blink: 2000.0, lift: 0.0, doing: Doing::default(), now: ("idle", Default::default()), shown: None, marks: Vec::new(), slots: Slots::default() })
    }

    fn wide(&self) -> f32 {
        (self.inside[2] - self.inside[0]) * self.size.0
    }

    fn high(&self) -> f32 {
        (self.inside[3] - self.inside[1]) * self.size.1
    }

    pub fn aspect(&self) -> f64 {
        (self.wide() / self.high() * (1.0 - 2.0 * MARGIN) + 2.0 * MARGIN).clamp(SLIMMEST, 2.0) as f64
    }

    pub fn outgrown(&self, tall: f64) -> bool {
        level_for(self.size.1, tall) != self.level
    }

    pub fn set(&mut self, doing: Doing) {
        self.doing = doing;
    }

    /// Moves it to `now` (milliseconds); whether that shows by `least` pixels in a window of this size.
    pub fn moved(&mut self, now: f64, (w, h): (usize, usize), least: f32) -> bool {
        if now > self.blink + BLINK {
            self.blink = now + 2200.0 + self.chance.next() * 4000.0;
        }
        let has = |part: &str| self.all.iter().any(|a| a.0 == part);
        let part = choose(has, self.doing, now >= self.blink);
        let voice = if has("talk") { 0.0 } else { self.doing.mouth }; // with no speaking picture, all of it moves with the voice
        self.lift += (voice - self.lift) * 0.2;
        let t = now / 1000.0;
        let turn = ((t * 0.55).sin() * 0.008 + (t * 0.23).sin() * 0.005) as f32;
        let breath = ((t * 1.5).sin() * 0.006 + self.lift * 0.018) as f32;
        let (w, h) = (w as f32, h as f32);
        let fit = (h * (1.0 - 2.0 * MARGIN) / self.high()).min((w - 2.0 * MARGIN * h) / self.wide());
        let (across, up) = (fit * (1.0 - breath * 0.4) * self.size.0, fit * (1.0 + breath) * self.size.1);
        let (sin, cos) = turn.sin_cos();
        let middle = (self.inside[0] + self.inside[2]) / 2.0;
        // It stands on the lower edge, and everything turns about its feet.
        let corners = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]].map(|[u, v]: [f32; 2]| {
            let (x, y) = ((u - middle) * across, (v - self.inside[3]) * up);
            [w / 2.0 + x * cos - y * sin, h + x * sin + y * cos]
        });
        self.now = (part, corners);
        self.shown.is_none_or(|(before, at)| before != part || at.iter().flatten().zip(corners.iter().flatten()).any(|(a, b)| (a - b).abs() >= least))
    }

    pub fn show(&mut self, w: usize, h: usize, pixels: &mut [u32]) {
        if self.shown.is_none() && self.now.1 == [[0.0; 2]; 4] {
            self.moved(0.0, (w, h), 0.0);
        }
        pixels.fill(0);
        let (part, corners) = self.now;
        let texture = self.all.iter().find(|a| a.0 == part).map(|a| &a.1);
        let fence = texture.unwrap().fence([0.0, 0.0, 1.0, 1.0]);
        let mut canvas = Canvas { width: w, height: h, pixels, marks: &mut self.marks, slots: &mut self.slots, narrow: false };
        canvas.triangles(&corners, &[0.0, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0, 1.0], &[0, 1, 2, 0, 2, 3], &Paint { fence, texture, tint: [256; 4], pass: Pass::Plain });
        self.shown = Some(self.now);
    }
}

/// A picture from a file, drawn anew, so that only pixels are kept: none of a camera's or drawing program's notes. With it comes
/// what the user should know about it, if anything.
pub fn take_in(file: &[u8], cut_out: bool) -> Result<(Vec<u8>, String), Error> {
    let mut reader = ImageReader::new(Cursor::new(file)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(1 << 30);
    reader.limits(limits);
    let decoded = reader.into_decoder().and_then(|mut d| {
        let turned = d.orientation()?;
        let mut picture = DynamicImage::from_decoder(d)?;
        picture.apply_orientation(turned);
        Ok(picture)
    });
    let mut picture = decoded.map_err(|_| "That is not a picture that can be read. PNG, JPEG and WebP work.")?;
    if picture.width().max(picture.height()) > LONGEST {
        // Made smaller with its colours multiplied by alpha: what is see-through has a colour too, and it would bleed in.
        let mut whole = picture.into_rgba8();
        whole.pixels_mut().for_each(|p| (0..3).for_each(|i| p[i] = (p[i] as u32 * p[3] as u32 / 255) as u8));
        let mut small = DynamicImage::from(whole).resize(LONGEST, LONGEST, image::imageops::FilterType::CatmullRom).into_rgba8();
        small.pixels_mut().filter(|p| p[3] > 0).for_each(|p| (0..3).for_each(|i| p[i] = (p[i] as u32 * 255 / p[3] as u32).min(255) as u8));
        picture = small.into();
    }
    let mut picture = picture.into_rgba8();
    if picture.width() < 32 || picture.height() < 32 {
        return Err("That picture is too small.".into());
    }
    let mut note = "";
    if [0, picture.width() - 1].iter().all(|&x| picture.get_pixel(x, 0)[3] > 200) {
        if !cut_out {
            note = "This picture has a background, so the figure stands in a box. Tick the choice above and choose it again, or use one without a background.";
        } else if !clear_background(&mut picture) {
            note = "The background is not one plain colour, so it was left. A picture without a background looks best.";
        }
    }
    let mut png = Vec::new();
    picture.write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)?;
    Ok((png, note.into()))
}

const GLARING: f32 = 150.0; // from its weakest to its strongest of red, green and blue
const NEAR: f32 = 26.0; // this close to the background's colour is background
const FAR: f32 = 90.0; // from here on it is wholly the figure's; between, an edge pixel is part of each

/// Takes a plain background out, from the edges inwards, so the same colour inside the figure stays. A glaring one, such as a
/// green screen, goes everywhere: it also shows between strands of hair. False, and nothing changed, if the upper corners
/// are not one colour; the lower ones a portrait often fills itself.
fn clear_background(picture: &mut RgbaImage) -> bool {
    let (w, h) = (picture.width() as usize, picture.height() as usize);
    let rgb = |data: &[u8], i: usize| [data[i * 4] as f32, data[i * 4 + 1] as f32, data[i * 4 + 2] as f32];
    let data: &mut [u8] = picture;
    let corners = [rgb(data, 0), rgb(data, w - 1)];
    let back: [f32; 3] = std::array::from_fn(|c| (corners[0][c] + corners[1][c]) / 2.0);
    let off = |p: [f32; 3]| (0..3).map(|c| (p[c] - back[c]).abs()).fold(0.0, f32::max);
    if corners.iter().any(|p| off(*p) > NEAR) {
        return false;
    }
    let mut gone = vec![0u8; w * h];
    let mut queue: Vec<usize> = (0..w).flat_map(|x| [x, (h - 1) * w + x]).chain((0..h).flat_map(|y| [y * w, y * w + w - 1])).collect();
    if back.iter().copied().fold(0.0, f32::max) - back.iter().copied().fold(255.0, f32::min) > GLARING {
        queue.extend(0..w * h);
    }
    let beside = |i: usize| {
        let (x, y) = (i % w, i / w);
        [(x > 0).then(|| i - 1), (x + 1 < w).then(|| i + 1), (y > 0).then(|| i - w), (y + 1 < h).then(|| i + w)].into_iter().flatten()
    };
    let mut cleared = Vec::new();
    while let Some(i) = queue.pop() {
        if gone[i] == 0 && off(rgb(data, i)) <= NEAR {
            gone[i] = 1;
            cleared.push(i);
            queue.extend(beside(i));
        }
    }
    // Two pixels deep along the edge, its colour and the background's are mixed: the background's share goes.
    let mut rim: Vec<usize> = cleared.iter().flat_map(|&i| beside(i)).filter(|&i| gone[i] == 0).collect();
    for _ in 0..2 {
        let mut deeper = Vec::new();
        for i in rim {
            let share = ((off(rgb(data, i)) - NEAR * 0.5) / (FAR - NEAR * 0.5)).clamp(0.0, 1.0);
            if gone[i] != 0 || share >= 1.0 {
                continue;
            }
            gone[i] = 2;
            for c in 0..3 {
                data[i * 4 + c] = ((data[i * 4 + c] as f32 - (1.0 - share) * back[c]) / share.max(0.05)).clamp(0.0, 255.0) as u8;
            }
            data[i * 4 + 3] = (data[i * 4 + 3] as f32 * share).round() as u8;
            deeper.extend(beside(i).filter(|&j| gone[j] == 0));
        }
        rim = deeper;
    }
    cleared.into_iter().for_each(|i| data[i * 4 + 3] = 0);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A red block with a hole of the background's colour in it.
    fn block(back: [u8; 4]) -> Vec<u8> {
        let picture = RgbaImage::from_fn(200, 300, |x, y| image::Rgba(if (60..140).contains(&x) && y >= 50 && !((90..110).contains(&x) && (100..120).contains(&y)) { [200, 30, 40, 255] } else { back }));
        let mut png = Vec::new();
        picture.write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        png
    }

    #[test]
    fn a_plain_background_goes_and_the_same_colour_inside_stays() {
        let alpha = |back, cut| {
            let (png, note) = take_in(&block(back), cut).unwrap();
            let p = image::load_from_memory(&png).unwrap().into_rgba8();
            ([(5, 5), (100, 110), (70, 200)].map(|(x, y)| p.get_pixel(x, y)[3]), note)
        };
        assert_eq!(alpha([250, 250, 250, 255], true), ([0, 255, 255], String::new()));
        assert_eq!(alpha([0, 250, 0, 255], true).0, [0, 0, 255], "a green screen goes everywhere");
        assert!(alpha([250, 250, 250, 255], false).1.contains("has a background"));
        assert_eq!(alpha([0; 4], true), ([0, 0, 255], String::new()));
        assert!(take_in(b"no picture", true).is_err());
    }

    #[test]
    fn it_stands_on_the_edge_and_other_pictures_take_their_turn() {
        let (png, _) = take_in(&block([0; 4]), true).unwrap();
        let mut it = Pictures::read(vec![("idle", png.clone()), ("talk", png)], 250.0, 0.0, Chance(1)).unwrap();
        let (w, h) = ((400.0 * it.aspect()) as usize, 400);
        assert!(it.moved(0.0, (w, h), 0.02));
        let mut pixels = vec![0; w * h];
        it.show(w, h, &mut pixels);
        let filled = |x: usize, y: usize| pixels[y * w + x] >> 24 == 255;
        assert!(filled(w / 2, h - 1) && filled(w / 2, 30) && !filled(w / 2, 5) && !filled(3, 200));
        assert!(!it.moved(0.0, (w, h), 0.02) && it.moved(500.0, (w, h), 0.02));
        let has = |p: &str| p != "listen";
        let doing = |mouth, listening, thinking| Doing { mouth, listening, thinking, ..Default::default() };
        assert_eq!([choose(has, doing(0.5, false, true), true), choose(has, doing(0.0, true, true), false), choose(has, doing(0.0, false, true), true), choose(|p| p == "idle", doing(1.0, true, true), true)], ["talk", "idle", "think", "idle"]);
    }
}
