//! Draws textured triangles into premultiplied ARGB pixels, the kind an X11 window takes as they are.
//! What is in front is drawn first, so that nothing is spent on what it hides.
use crate::Error;

/// A picture, premultiplied, shrunk by 2^`level` when it was read.
pub struct Texture {
    pub width: usize,
    height: usize,
    /// Texels across and down that the uv range 0..1 stands for; a shrunk picture may have a part of one more.
    across: f32,
    down: f32,
    texels: Vec<u32>,
}

fn part(pixel: u32, shift: u32) -> u32 {
    pixel >> shift & 0xff
}

impl Texture {
    /// The whole texels inside a part of the uv range, as a fence for `Paint`. A shrunk texel on the border also
    /// holds something of the neighbour, so it stays out.
    pub fn fence(&self, [x, y, w, h]: [f32; 4]) -> [i32; 4] {
        let side = |from: f32, size: f32, all: f32, last: usize| {
            let first = ((from * all - 0.01).ceil().max(0.0) as i32).min(last as i32 - 1);
            (first, (((from + size) * all + 0.01).floor() as i32 - 1).clamp(first + 1, last as i32))
        };
        let (left, right) = side(x, w, self.across, self.width - 1);
        let (top, bottom) = side(y, h, self.down, self.height - 1);
        [left, right, top, bottom]
    }

    /// Left, top, right and bottom of what is more than `least` of 255 solid, as shares of the picture.
    pub fn drawn(&self, least: u32) -> Option<[f32; 4]> {
        let solid = |x: usize, y: usize| self.texels[y * self.width + x] >> 24 >= least;
        let (mut left, mut right, mut top, mut bottom) = (self.width, 0, self.height, 0);
        for y in 0..self.height {
            let Some(first) = (0..self.width).find(|&x| solid(x, y)) else { continue };
            let last = (0..self.width).rfind(|&x| solid(x, y)).unwrap();
            (left, right, top, bottom) = (left.min(first), right.max(last + 1), top.min(y), y + 1);
        }
        (right > 0).then(|| [left as f32 / self.across, top as f32 / self.down, (right as f32 / self.across).min(1.0), (bottom as f32 / self.down).min(1.0)])
    }

    /// Whether nothing at all shows in the box around these uv corners.
    pub fn empty(&self, corners: [[f32; 2]; 3], fence: [i32; 4]) -> bool {
        let range = |i: usize, all: f32, lo: i32, hi: i32| {
            let at = corners.map(|c| c[i] * all);
            let (from, to) = (at.iter().copied().fold(f32::MAX, f32::min), at.iter().copied().fold(f32::MIN, f32::max));
            (from.floor() as i32 - 1).clamp(lo, hi) as usize..=(to.ceil() as i32 + 1).clamp(lo, hi) as usize
        };
        let across = range(0, self.across, fence[0], fence[1]);
        range(1, self.down, fence[2], fence[3]).all(|y| self.texels[y * self.width..][across.clone()].iter().all(|&t| t == 0))
    }

    /// Reads a PNG row by row, so the full picture is never in memory.
    pub fn read(png: &[u8], level: u32) -> Result<Self, Error> {
        let mut decoder = png::Decoder::new(std::io::Cursor::new(png));
        decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
        let mut reader = decoder.read_info()?;
        let info = reader.info();
        if info.interlaced {
            return Err("interlaced textures are not supported".into());
        }
        let (full_w, full_h) = (info.width as usize, info.height as usize);
        let channels = reader.output_color_type().0.samples();
        let cell = 1usize << level;
        // At least two each way: sampling takes neighbours.
        let (width, height) = (full_w.div_ceil(cell).max(2), full_h.div_ceil(cell).max(2));
        let mut texels = vec![0u32; width * height];
        let mut sums = vec![[0u32; 5]; width];
        for y in 0..full_h {
            let row = reader.next_row()?.ok_or("a texture ends too early")?;
            for (x, p) in row.data().chunks_exact(channels).enumerate() {
                let [r, g, b, a] = match *p {
                    [v] => [v, v, v, 255],
                    [v, a] => [v, v, v, a],
                    [r, g, b] => [r, g, b, 255],
                    [r, g, b, a] => [r, g, b, a],
                    _ => unreachable!(),
                };
                let sum = &mut sums[x / cell];
                for (s, c) in sum.iter_mut().zip([b, g, r]) {
                    *s += c as u32 * a as u32;
                }
                sum[3] += a as u32 * 255;
                sum[4] += 255;
            }
            if y % cell == cell - 1 || y == full_h - 1 {
                for (to, sum) in texels[y / cell * width..].iter_mut().zip(&mut sums) {
                    if sum[4] > 0 {
                        *to = (0..4).fold(0, |p, i| p | (sum[i] + sum[4] / 2) / sum[4] << (i * 8));
                    }
                    *sum = [0; 5];
                }
            }
        }
        if full_w.div_ceil(cell) < 2 || full_h.div_ceil(cell) < 2 {
            return Err("a texture is too small".into());
        }
        Ok(Texture { width, height, across: full_w as f32 / cell as f32, down: full_h as f32 / cell as f32, texels })
    }
}

pub fn png_size(png: &[u8]) -> Result<(u32, u32), Error> {
    let reader = png::Decoder::new(std::io::Cursor::new(png)).read_info()?;
    Ok(reader.info().size())
}

/// What drawing does with the marks a mask leaves.
#[derive(Clone, Copy, PartialEq)]
pub enum Pass {
    Plain,
    Mark,
    Inside,
}

pub struct Canvas<'a> {
    pub width: usize,
    pub height: usize,
    pub pixels: &'a mut [u32],
    pub marks: &'a mut Vec<u8>,
    pub slots: &'a mut Slots,
    /// One pixel at a time even where the processor can do eight; for tests.
    pub narrow: bool,
}

/// Which texel each pixel of the piece being drawn wants. Triangles are only a few pixels wide, so reading texels for
/// each by itself would leave most of every eight unused; this way they are read a whole row at a time.
#[derive(Default)]
#[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))]
pub struct Slots {
    across: Vec<i32>, // -1 where nothing is wanted
    down: Vec<i32>,
    rows: Vec<(usize, usize)>, // from the first to past the last in use
}

impl Slots {
    #[cfg(target_arch = "x86_64")]
    fn fit(&mut self, width: usize, height: usize) {
        let size = width * height + 8; // eight at once may reach past the end
        if self.across.len() != size || self.rows.len() != height {
            self.across = vec![-1; size];
            self.down = vec![0; size];
            self.rows = vec![(usize::MAX, 0); height];
        }
    }
}

pub struct Paint<'a> {
    /// The texels it may use: first and last across, first and last down.
    pub fence: [i32; 4],
    pub texture: Option<&'a Texture>,
    /// Blue, green, red, alpha, already multiplied by the alpha; 256 is all of it.
    pub tint: [u32; 4],
    pub pass: Pass,
}

/// The colour between four texels: a pair above and the pair below, each with its left one in the low half.
#[cfg(target_arch = "x86_64")]
#[inline(always)]
fn blend(above: u64, below: u64, across: u32, down: u32) -> u32 {
    use std::arch::x86_64::*;
    // SAFETY: SSE2 is part of every x86-64 processor.
    unsafe {
        let wide = |p: u64| _mm_unpacklo_epi8(_mm_cvtsi64_si128(p as i64), _mm_setzero_si128());
        let mix = |a, b, t: u32| {
            let sum = _mm_add_epi16(_mm_mullo_epi16(a, _mm_set1_epi16(256 - t as i16)), _mm_mullo_epi16(b, _mm_set1_epi16(t as i16)));
            _mm_srli_epi16::<8>(_mm_add_epi16(sum, _mm_set1_epi16(128)))
        };
        let pair = mix(wide(above), wide(below), down);
        let one = mix(pair, _mm_unpackhi_epi64(pair, pair), across);
        _mm_cvtsi128_si32(_mm_packus_epi16(one, one)) as u32
    }
}

#[cfg(not(target_arch = "x86_64"))]
#[inline(always)]
fn blend(above: u64, below: u64, across: u32, down: u32) -> u32 {
    let mix = |a: u32, b: u32, t: u32| {
        let low = (a & 0xff00ff) * (256 - t) + (b & 0xff00ff) * t + 0x800080;
        let high = (a >> 8 & 0xff00ff) * (256 - t) + (b >> 8 & 0xff00ff) * t + 0x800080;
        low >> 8 & 0xff00ff | high & 0xff00ff00
    };
    mix(mix(above as u32, below as u32, down), mix((above >> 32) as u32, (below >> 32) as u32, down), across)
}

/// Puts a colour beneath what a pixel already shows. The parts cannot add up to more than the alpha left allows.
#[inline(always)]
fn beneath(top: u32, color: u32) -> u32 {
    let a = top >> 24;
    let left = 256 - a - (a >> 7);
    let low = (color & 0xff00ff) * left >> 8 & 0xff00ff;
    let high = (color >> 8 & 0xff00ff) * left & 0xff00ff00;
    top + (low | high)
}

impl Canvas<'_> {
    /// `points` are in pixels from the top left, `uvs` from 0 to 1 from the top left.
    pub fn triangles(&mut self, points: &[[f32; 2]], uvs: &[f32], indices: &[u16], paint: &Paint) {
        if let Some(t) = paint.texture {
            let [left, right, top, bottom] = paint.fence;
            assert!(0 <= left && left < right && right < t.width as i32 && 0 <= top && top < bottom && bottom < t.height as i32);
            assert_eq!(t.texels.len(), t.width * t.height);
        }
        #[cfg(target_arch = "x86_64")]
        if !self.narrow && paint.texture.is_some() && is_x86_feature_detected!("avx2") {
            self.slots.fit(self.width, self.height);
            // SAFETY: the processor has AVX2.
            return unsafe {
                match paint.pass {
                    Pass::Plain => self.each_wide::<0>(points, uvs, indices, paint),
                    Pass::Mark => self.each_wide::<1>(points, uvs, indices, paint),
                    Pass::Inside => self.each_wide::<2>(points, uvs, indices, paint),
                }
            };
        }
        match paint.pass {
            Pass::Plain => self.each::<0, false>(points, uvs, indices, paint),
            Pass::Mark => self.each::<1, false>(points, uvs, indices, paint),
            Pass::Inside => self.each::<2, false>(points, uvs, indices, paint),
        }
    }

    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2")]
    fn each_wide<const PASS: u8>(&mut self, points: &[[f32; 2]], uvs: &[f32], indices: &[u16], paint: &Paint) {
        self.each::<PASS, true>(points, uvs, indices, paint);
        self.read_slots::<PASS>(paint);
    }

    #[inline(always)]
    fn each<const PASS: u8, const WIDE: bool>(&mut self, points: &[[f32; 2]], uvs: &[f32], indices: &[u16], paint: &Paint) {
        let (across, down) = paint.texture.map_or((1.0, 1.0), |t| (t.across, t.down));
        // Backwards: a mesh may fold over itself, and there its later triangles are the ones in front.
        for t in indices.rchunks_exact(3) {
            let corner = |i: u16| {
                let i = i as usize;
                ([points[i][0], points[i][1]], [uvs[i * 2] * across, uvs[i * 2 + 1] * down])
            };
            let mut c = [corner(t[0]), corner(t[1]), corner(t[2])];
            for (i, j) in [(0, 1), (1, 2), (0, 1)] {
                if c[i].0[1] > c[j].0[1] {
                    c.swap(i, j);
                }
            }
            self.triangle::<PASS, WIDE>(c, paint);
        }
    }

    /// Fills the pixels whose centre is inside, so triangles that share a side neither overlap nor leave a gap.
    /// `corners` are from the top down.
    #[inline(always)]
    fn triangle<const PASS: u8, const WIDE: bool>(&mut self, [a, b, c]: [([f32; 2], [f32; 2]); 3], paint: &Paint) {
        let top = first_centre(a.0[1], self.height);
        let bottom = first_centre(c.0[1], self.height);
        if top >= bottom {
            return;
        }
        let (bx, by) = (b.0[0] - a.0[0], b.0[1] - a.0[1]);
        let (cx, cy) = (c.0[0] - a.0[0], c.0[1] - a.0[1]);
        let area = bx * cy - cx * by;
        if area.abs() < 1e-6 {
            return;
        }
        // How the texel changes with each pixel to the right and down.
        let share = 1.0 / area;
        let slope = |i: usize| {
            let (ub, uc) = (b.1[i] - a.1[i], c.1[i] - a.1[i]);
            ((ub * cy - uc * by) * share, (uc * bx - ub * cx) * share)
        };
        let ((ux, uy), (vx, vy)) = (slope(0), slope(1));
        let step = (fixed(ux), fixed(vx));
        // A side is worked out the same way whichever of its two triangles asks.
        let side = |p: [f32; 2], q: [f32; 2]| (p, (q[0] - p[0]) / (q[1] - p[1]));
        let long = side(a.0, c.0);
        let middle = first_centre(b.0[1], self.height).clamp(top, bottom);
        #[cfg(target_arch = "x86_64")]
        if WIDE {
            let sides = [long, side(a.0, b.0), side(b.0, c.0)];
            // SAFETY: only each_wide asks for this, and triangles() has checked the fence.
            return unsafe { self.rows::<PASS>([top, middle, bottom], sides, (a.0, a.1), [[ux, uy], [vx, vy]], step, paint) };
        }
        for (rows, short) in [(top..middle, side(a.0, b.0)), (middle..bottom, side(b.0, c.0))] {
            for y in rows {
                let centre = y as f32 + 0.5;
                let at = |(p, slope): ([f32; 2], f32)| first_centre(p[0] + (centre - p[1]) * slope, self.width);
                let (one, other) = (at(long), at(short));
                let (from, to) = (one.min(other), one.max(other));
                if from == to {
                    continue;
                }
                let (dx, dy) = (from as f32 + 0.5 - a.0[0], centre - a.0[1]);
                let texel = (fixed(a.1[0] + ux * dx + uy * dy - 0.5), fixed(a.1[1] + vx * dx + vy * dy - 0.5));
                let range = y * self.width + from..y * self.width + to;
                let marks = if PASS == 0 { &mut [][..] } else { &mut self.marks[range.clone()] };
                let pixels = &mut self.pixels[range];
                row::<PASS>(pixels, marks, texel, step, paint);
            }
        }
    }
}

/// The first pixel whose centre is at `v` or past it, at most `end`.
#[inline(always)]
fn first_centre(v: f32, end: usize) -> usize {
    let v = (v - 0.5).max(0.0).min(end as f32); // max() first: it also turns what is no number into 0
    let whole = v as i32;
    (whole + (whole as f32 != v) as i32) as usize
}

#[inline(always)]
fn fixed(v: f32) -> i32 {
    (v * 65536.0) as i32
}

#[inline]
fn row<const PASS: u8>(pixels: &mut [u32], marks: &mut [u8], (mut u, mut v): (i32, i32), (du, dv): (i32, i32), paint: &Paint) {
    let tint = paint.tint;
    let plain = tint == [256; 4];
    let [left, right, top, bottom] = paint.fence;
    let (left, right, top, bottom) = (left << 16, (right << 16) - 1, top << 16, (bottom << 16) - 1);
    for i in 0..pixels.len() {
        let (tu, tv) = (u, v);
        u = u.wrapping_add(du);
        v = v.wrapping_add(dv);
        if PASS != 1 && pixels[i] >> 24 == 255 || PASS == 2 && marks[i] == 0 {
            continue; // covered already, or outside the mask
        }
        let mut color = match paint.texture {
            None => !0,
            Some(t) => {
                let tu = tu.max(left).min(right) as usize;
                let tv = tv.max(top).min(bottom) as usize;
                let first = (tv >> 16) * t.width + (tu >> 16);
                let pair = |at: usize| t.texels.get(at..at + 2).map_or(0, |p| p[0] as u64 | (p[1] as u64) << 32);
                let (above, below) = (pair(first), pair(first + t.width));
                if above | below == 0 {
                    continue;
                }
                blend(above, below, (tu >> 8 & 0xff) as u32, (tv >> 8 & 0xff) as u32)
            }
        };
        if !plain {
            color = (0..4).fold(0, |p, c| p | (part(color, c * 8) * tint[c as usize] + 128 >> 8) << (c * 8));
        }
        if PASS == 1 {
            if color >> 24 >= 128 {
                marks[i] = 1;
            }
        } else {
            pixels[i] = beneath(pixels[i], color);
        }
    }
}

#[cfg(target_arch = "x86_64")]
impl Canvas<'_> {
    /// The rows of a triangle, worked out eight at a time, with the same steps as one by one.
    /// Safety: the processor has AVX2, and the slots fit.
    #[inline]
    #[target_feature(enable = "avx2")]
    unsafe fn rows<const PASS: u8>(&mut self, [top, middle, bottom]: [usize; 3], sides: [([f32; 2], f32); 3], (corner, texel): ([f32; 2], [f32; 2]), [[ux, uy], [vx, vy]]: [[f32; 2]; 2], step: (i32, i32), paint: &Paint) {
        use std::arch::x86_64::*;
        let all = |v: f32| _mm256_set1_ps(v);
        let (add, sub, mul) = (|a, b| _mm256_add_ps(a, b), |a, b| _mm256_sub_ps(a, b), |a, b| _mm256_mul_ps(a, b));
        let end = all(self.width as f32);
        let [long, upper, lower] = sides.map(|([x, y], slope)| [all(x), all(y), all(slope)]);
        #[repr(align(32))]
        struct Eight([i32; 8]);
        let mut y = top;
        while y < bottom {
            let number = _mm256_add_epi32(_mm256_set1_epi32(y as i32), _mm256_setr_epi32(0, 1, 2, 3, 4, 5, 6, 7));
            let centre = add(_mm256_cvtepi32_ps(number), all(0.5));
            let below = _mm256_castsi256_ps(_mm256_cmpgt_epi32(number, _mm256_set1_epi32(middle as i32 - 1)));
            let short: [__m256; 3] = [0, 1, 2].map(|i| _mm256_blendv_ps(upper[i], lower[i], below));
            let cross = |[x, y, slope]: [__m256; 3]| {
                let at = add(x, mul(sub(centre, y), slope));
                let at = _mm256_min_ps(_mm256_max_ps(sub(at, all(0.5)), _mm256_setzero_ps()), end); // as in first_centre()
                let whole = _mm256_cvttps_epi32(at);
                _mm256_sub_epi32(whole, _mm256_castps_si256(_mm256_cmp_ps::<_CMP_NEQ_OQ>(_mm256_cvtepi32_ps(whole), at)))
            };
            let (one, other) = (cross(long), cross(short));
            let (from, to) = (_mm256_min_epi32(one, other), _mm256_max_epi32(one, other));
            let dx = sub(add(_mm256_cvtepi32_ps(from), all(0.5)), all(corner[0]));
            let dy = sub(centre, all(corner[1]));
            let start = |t: f32, x: f32, y: f32| _mm256_cvttps_epi32(mul(sub(add(add(all(t), mul(all(x), dx)), mul(all(y), dy)), all(0.5)), all(65536.0)));
            let [mut froms, mut tos, mut us, mut vs] = [const { Eight([0; 8]) }; 4];
            for (to, what) in [(&mut froms, from), (&mut tos, to), (&mut us, start(texel[0], ux, uy)), (&mut vs, start(texel[1], vx, vy))] {
                // SAFETY: eight aligned numbers.
                unsafe { _mm256_store_si256(to.0.as_mut_ptr().cast(), what) };
            }
            for i in 0..(bottom - y).min(8) {
                if froms.0[i] < tos.0[i] {
                    let line = (y + i) * self.width;
                    // SAFETY: as for this one; both ends are at most the width.
                    unsafe { self.want::<PASS>(y + i, line + froms.0[i] as usize..line + tos.0[i] as usize, (us.0[i], vs.0[i]), step, paint) };
                }
            }
            y += 8;
        }
    }

    /// Notes the texels for part of a row. Where the piece lies over itself, the one in front is drawn first.
    /// Safety: the processor has AVX2, `range` is part of row `y`, and the slots fit.
    #[inline]
    #[target_feature(enable = "avx2")]
    unsafe fn want<const PASS: u8>(&mut self, y: usize, range: std::ops::Range<usize>, (u, v): (i32, i32), (du, dv): (i32, i32), paint: &Paint) {
        use std::arch::x86_64::*;
        let [left, right, top, bottom] = paint.fence;
        let all = |v: i32| _mm256_set1_epi32(v);
        let count = _mm256_setr_epi32(0, 1, 2, 3, 4, 5, 6, 7);
        let along = |from: i32, step: i32| _mm256_add_epi32(all(from), _mm256_mullo_epi32(all(step), count));
        let within = |at, lo: i32, hi: i32| _mm256_min_epi32(_mm256_max_epi32(at, all(lo << 16)), all((hi << 16) - 1));
        let (mut across, mut down) = (along(u, du), along(v, dv));
        let (next_u, next_v) = (all(du.wrapping_mul(8)), all(dv.wrapping_mul(8)));
        let row = &mut self.slots.rows[y];
        *row = (row.0.min(range.start), row.1.max(range.end));
        let mut at = range.start;
        while at < range.end {
            let mine = _mm256_cmpgt_epi32(all((range.end - at).min(8) as i32), count);
            // SAFETY: the slots go on for eight past the last pixel.
            unsafe {
                let to = self.slots.across.as_mut_ptr().add(at).cast::<__m256i>();
                let old = _mm256_loadu_si256(to);
                let taken = _mm256_andnot_si256(_mm256_cmpgt_epi32(_mm256_setzero_si256(), old), mine);
                if _mm256_testz_si256(taken, taken) == 0 {
                    self.eight::<PASS>(at, taken, paint);
                }
                _mm256_storeu_si256(to, _mm256_blendv_epi8(old, within(across, left, right), mine));
                let to = self.slots.down.as_mut_ptr().add(at).cast::<__m256i>();
                _mm256_storeu_si256(to, _mm256_blendv_epi8(_mm256_loadu_si256(to), within(down, top, bottom), mine));
            }
            across = _mm256_add_epi32(across, next_u);
            down = _mm256_add_epi32(down, next_v);
            at += 8;
        }
    }

    /// Draws everything the slots want, and empties them.
    #[target_feature(enable = "avx2")]
    fn read_slots<const PASS: u8>(&mut self, paint: &Paint) {
        use std::arch::x86_64::*;
        for y in 0..self.height {
            let (from, to) = std::mem::replace(&mut self.slots.rows[y], (usize::MAX, 0));
            let mut at = from;
            while at < to {
                // Only this row's: the next has not been looked at, and may want something of its own.
                let count = _mm256_setr_epi32(0, 1, 2, 3, 4, 5, 6, 7);
                let mine = _mm256_cmpgt_epi32(_mm256_set1_epi32((to - at).min(8) as i32), count);
                // SAFETY: want() put these there, within the fence; the slots go on for eight past the last pixel.
                unsafe {
                    let slots = self.slots.across.as_mut_ptr().add(at).cast::<__m256i>();
                    let old = _mm256_loadu_si256(slots);
                    let wanted = _mm256_andnot_si256(_mm256_cmpgt_epi32(_mm256_setzero_si256(), old), mine);
                    if _mm256_testz_si256(wanted, wanted) == 0 {
                        self.eight::<PASS>(at, wanted, paint);
                        _mm256_storeu_si256(slots, _mm256_or_si256(old, mine));
                    }
                }
                at += 8;
            }
        }
    }

    /// The same as row(), for those of the eight pixels from `at` that are `active`, with the texels in their slots.
    /// Safety: the processor has AVX2, active pixels exist, and their slots lie within a fence that lies in the texture.
    #[inline]
    #[target_feature(enable = "avx2")]
    unsafe fn eight<const PASS: u8>(&mut self, at: usize, mut active: std::arch::x86_64::__m256i, paint: &Paint) {
        use std::arch::x86_64::*;
        let Some(t) = paint.texture else { return };
        let zero = _mm256_setzero_si256();
        let all = |v: i32| _mm256_set1_epi32(v);
        let half = _mm256_set1_epi16(128);
        let full = _mm256_set1_epi16(256);
        let whole = at + 8 <= self.pixels.len();
        let to = self.pixels[at..].as_mut_ptr().cast::<i32>();
        // SAFETY: all eight are there, or the mask keeps it to those that are.
        let before = unsafe { if whole { _mm256_loadu_si256(to.cast()) } else { _mm256_maskload_epi32(to, active) } };
        if PASS != 1 {
            active = _mm256_andnot_si256(_mm256_cmpeq_epi32(_mm256_srli_epi32::<24>(before), all(255)), active);
        }
        if PASS == 2 {
            let mut eight = [0u8; 8];
            let here = (self.marks.len() - at).min(8);
            eight[..here].copy_from_slice(&self.marks[at..at + here]);
            let marked = _mm256_cvtepu8_epi32(_mm_cvtsi64_si128(i64::from_le_bytes(eight)));
            active = _mm256_and_si256(active, _mm256_cmpgt_epi32(marked, zero));
        }
        if _mm256_testz_si256(active, active) == 1 {
            return;
        }
        // SAFETY: the slots go on for eight past the last pixel. Those not active may hold anything, and read texel 0.
        let (tu, tv) = unsafe {
            let slot = |s: &[i32]| _mm256_and_si256(_mm256_loadu_si256(s.as_ptr().add(at).cast()), active);
            (slot(&self.slots.across), slot(&self.slots.down))
        };
        let texel = _mm256_add_epi32(_mm256_mullo_epi32(_mm256_srli_epi32::<16>(tv), all(t.width as i32)), _mm256_srli_epi32::<16>(tu));
        // A texel and its right neighbour are read as one.
        let pairs = |more: usize| {
            let base = t.texels[more..].as_ptr().cast::<i64>();
            // SAFETY: the fence keeps every place, its right and its lower neighbour inside the texture.
            let (one, two) = unsafe { (_mm256_i32gather_epi64::<4>(base, _mm256_castsi256_si128(texel)), _mm256_i32gather_epi64::<4>(base, _mm256_extracti128_si256::<1>(texel))) };
            let (one, two) = (_mm256_castsi256_ps(one), _mm256_castsi256_ps(two));
            let order = |v| _mm256_permute4x64_epi64::<0b11011000>(_mm256_castps_si256(v));
            (order(_mm256_shuffle_ps::<0b10001000>(one, two)), order(_mm256_shuffle_ps::<0b11011101>(one, two)))
        };
        let ((p00, p10), (p01, p11)) = (pairs(0), pairs(t.width));
        let any = _mm256_and_si256(active, _mm256_or_si256(_mm256_or_si256(p00, p10), _mm256_or_si256(p01, p11)));
        if _mm256_testz_si256(any, any) == 1 {
            return;
        }
        // A number for each pixel, repeated for its four channels: for the pixels unpacklo takes, and for the others.
        let spread = |v: __m256i| {
            let two = _mm256_or_si256(v, _mm256_slli_epi32::<16>(v));
            (_mm256_unpacklo_epi32(two, two), _mm256_unpackhi_epi32(two, two))
        };
        let halves = |p: __m256i| (_mm256_unpacklo_epi8(p, zero), _mm256_unpackhi_epi8(p, zero));
        let mix = |a, b, t| _mm256_srli_epi16::<8>(_mm256_add_epi16(_mm256_add_epi16(_mm256_mullo_epi16(a, _mm256_sub_epi16(full, t)), _mm256_mullo_epi16(b, t)), half));
        let part = |v: __m256i| spread(_mm256_and_si256(_mm256_srli_epi32::<8>(v), all(255)));
        let (across, down) = (part(tu), part(tv));
        let (a, b, c, d) = (halves(p00), halves(p10), halves(p01), halves(p11));
        let mut low = mix(mix(a.0, c.0, down.0), mix(b.0, d.0, down.0), across.0);
        let mut high = mix(mix(a.1, c.1, down.1), mix(b.1, d.1, down.1), across.1);
        if paint.tint != [256; 4] {
            let [tb, tg, tr, ta] = paint.tint.map(|t| t as i64);
            let tint = _mm256_set1_epi64x(tb | tg << 16 | tr << 32 | ta << 48);
            let dim = |v| _mm256_srli_epi16::<8>(_mm256_add_epi16(_mm256_mullo_epi16(v, tint), half));
            (low, high) = (dim(low), dim(high));
        }
        if PASS == 1 {
            let color = _mm256_packus_epi16(low, high);
            let hit = _mm256_movemask_ps(_mm256_castsi256_ps(_mm256_and_si256(color, active)));
            for (i, mark) in self.marks[at..].iter_mut().take(8).enumerate() {
                *mark |= (hit >> i & 1) as u8;
            }
            return;
        }
        let alpha = _mm256_srli_epi32::<24>(before);
        let left = spread(_mm256_sub_epi32(_mm256_sub_epi32(all(256), alpha), _mm256_srli_epi32::<7>(alpha)));
        let under = |v, left| _mm256_srli_epi16::<8>(_mm256_mullo_epi16(v, left));
        let added = _mm256_and_si256(active, _mm256_packus_epi16(under(low, left.0), under(high, left.1)));
        let after = _mm256_add_epi32(before, added);
        // SAFETY: as for the load.
        unsafe { if whole { _mm256_storeu_si256(to.cast(), after) } else { _mm256_maskstore_epi32(to, active, after) } }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Where a mesh folds over itself, its later triangle is in front (a chin over the neck behind it).
    #[test]
    fn later_triangles_are_in_front() {
        let texels = (0..8 * 4).map(|i| if i % 8 < 4 { 0xffff0000 } else { 0xff0000ff }).collect();
        let texture = Texture { width: 8, height: 4, across: 8.0, down: 4.0, texels };
        let points = [[0.0, 0.0], [20.0, 0.0], [0.0, 20.0]].repeat(2);
        let uvs = [[0.2f32, 0.5]; 3].into_iter().chain([[0.8, 0.5]; 3]).flatten().collect::<Vec<_>>();
        for narrow in [false, true] {
            let (mut pixels, mut marks) = (vec![0; 400], vec![0; 400]);
            let mut canvas = Canvas { width: 20, height: 20, pixels: &mut pixels, marks: &mut marks, slots: &mut Slots::default(), narrow };
            canvas.triangles(&points, &uvs, &[0, 1, 2, 3, 4, 5], &Paint { texture: Some(&texture), fence: [0, 7, 0, 3], tint: [256; 4], pass: Pass::Plain });
            assert_eq!(pixels[4 * 20 + 4], 0xff0000ff);
        }
    }

    /// Eight at a time and one at a time give the same pixels, for any triangle.
    #[test]
    fn wide_is_the_same_as_narrow() {
        let mut chance = crate::figure::motion::Chance(3);
        let mut any = |n: f64| (chance.next() * n) as f32;
        let texels = (0..40 * 30).map(|_| {
            let a = [0, 255, 90, 200][any(4.0) as usize];
            (0..3).fold(a << 24, |p, i| p | (any(a as f64 + 1.0) as u32) << (i * 8))
        });
        let texture = Texture { width: 40, height: 30, across: 40.0, down: 30.0, texels: texels.collect() };
        let mut made = [vec![0u32; 70 * 50], vec![0u32; 70 * 50]];
        let mut marks = [vec![0u8; 70 * 50], vec![0u8; 70 * 50]];
        let mut slots = Slots::default();
        for i in 0..600 {
            let points: Vec<[f32; 2]> = (0..9).map(|_| [any(90.0) - 10.0, any(70.0) - 10.0]).collect();
            let uvs: Vec<f32> = (0..18).map(|_| any(1.4) - 0.2).collect();
            let tint = if i % 3 == 0 { [256; 4] } else { [any(200.0) as u32, 90, any(100.0) as u32, 200] };
            let pass = [Pass::Plain, Pass::Mark, Pass::Inside][i % 3];
            for k in 0..2 {
                if i % 40 == 0 {
                    made[k].fill(0);
                    marks[k].fill(0);
                }
                let mut canvas = Canvas { width: 70, height: 50, pixels: &mut made[k], marks: &mut marks[k], slots: &mut slots, narrow: k == 1 };
                canvas.triangles(&points, &uvs, &[0, 1, 2, 3, 4, 5, 6, 7, 8], &Paint { texture: Some(&texture), fence: [2, 37, 1, 28], tint, pass });
            }
            assert_eq!(marks[0], marks[1], "marks after {i}");
            assert_eq!(made[0], made[1], "pixels after {i}");
        }
        assert!(made[0].iter().any(|&p| p >> 24 > 0 && p >> 24 < 255));
    }
}
