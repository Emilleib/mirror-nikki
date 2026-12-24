//! The colours of the panel and of the buttons beside her.
use egui::{Color32, CornerRadius, FontFamily, FontId, Stroke, TextStyle, vec2};

type Rgb = [f32; 3];

/// Name, title, background, accent. The rest is worked out so that text stays readable.
pub const THEMES: [(&str, &str, u32, u32); 6] = [
    ("sky", "Sky", 0xe6f4f8, 0xf2c86a),
    ("night", "Night sky", 0x13212e, 0x86cbc6),
    ("dusk", "Dusk", 0x1a1222, 0xc9a36a),
    ("rose", "Rose", 0xfbeef1, 0xe58aa0),
    ("leaf", "Leaf", 0x16211a, 0x9ccb7c),
    ("paper", "Paper", 0xf5f2ea, 0x5b6fd6),
];

#[derive(Clone, Copy, Debug)]
pub struct Look {
    pub dark: bool,
    pub panel: Rgb,
    pub input: Rgb,
    pub button: Rgb,
    pub text: Rgb,
    pub accent: Rgb,
    pub line: Rgb,
    pub muted: Rgb,
    pub on_accent: Rgb,
    pub danger: Rgb,
    pub accent_text: Rgb,
}

fn rgb(v: u32) -> Rgb {
    [(v >> 16 & 255) as f32, (v >> 8 & 255) as f32, (v & 255) as f32]
}

pub fn color([r, g, b]: Rgb) -> Color32 {
    Color32::from_rgb(r.round() as u8, g.round() as u8, b.round() as u8)
}

fn mix(a: Rgb, b: Rgb, share: f32) -> Rgb {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * share)
}

pub fn contrast(a: Rgb, b: Rgb) -> f32 {
    let light = |c: Rgb| {
        let [r, g, b] = c.map(|v| v / 255.0).map(|v| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) });
        0.2126 * r + 0.7152 * g + 0.0722 * b
    };
    let (x, y) = (light(a), light(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// `color`, moved towards `end` only as far as it takes to be read on `back`.
fn readable(color: Rgb, back: Rgb, end: Rgb, least: f32) -> Rgb {
    (0..25).map(|i| mix(color, end, i as f32 * 0.04)).find(|&c| contrast(c, back) >= least).unwrap_or(end)
}

pub fn look(name: &str) -> Look {
    let (_, _, back, accent) = THEMES.iter().find(|t| t.0 == name).unwrap_or(&THEMES[0]);
    from(*back, *accent)
}

/// `#rrggbb` as a number, and the other way round.
pub fn number(text: &str) -> Option<u32> {
    text.strip_prefix('#').filter(|h| h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit())).and_then(|h| u32::from_str_radix(h, 16).ok())
}

pub fn hex(v: u32) -> String {
    format!("#{v:06x}")
}

/// Everything from a background and an accent.
pub fn from(back: u32, accent: u32) -> Look {
    let (back, accent, white, black) = (rgb(back), rgb(accent), [255.0; 3], [0.0; 3]);
    let dark = contrast(back, white) > contrast(back, black);
    let far = if dark { white } else { black };
    let text = readable(mix(far, accent, 0.14), back, far, 9.0);
    let input = if dark { mix(back, black, 0.35) } else { mix(back, white, 0.65) };
    let nearer = mix(back, text, 0.09);
    let button = if contrast(text, nearer) >= 5.0 { nearer } else { mix(back, if dark { black } else { white }, 0.12) };
    let hardest = [back, button, input].into_iter().min_by(|a, b| contrast(text, *a).total_cmp(&contrast(text, *b))).unwrap();
    Look {
        dark,
        panel: back,
        input,
        button,
        text,
        accent,
        line: mix(back, text, 0.24),
        muted: readable(mix(text, back, 0.45), hardest, text, 4.5),
        on_accent: [rgb(0x14141c), white, black].into_iter().find(|&c| contrast(accent, c) >= 4.5).unwrap(),
        danger: readable(rgb(if dark { 0xe08585 } else { 0xb3363f }), hardest, text, 4.5),
        accent_text: readable(accent, hardest, text, 4.5),
    }
}

/// A background and an accent from the pixels of a figure: its main colour, skin and greys aside, and one that stands out from it.
pub fn match_to(pixels: &[u32], dark: bool) -> (u32, u32) {
    let mut bins = [(0.0f32, [0.0f32; 3]); 36];
    for &p in pixels.iter().filter(|&&p| p >> 24 >= 200) {
        let c = rgb(p);
        let [h, s, l] = hsl(c);
        let strength = s * (1.0 - (2.0 * l - 1.0).abs()); // near white, s alone calls anything strong
        let skin = (8.0..38.0).contains(&h) && l > 0.6 && strength < 0.55;
        if s >= 0.16 && (0.12..=0.93).contains(&l) && !skin {
            let bin = &mut bins[(h / 10.0) as usize % 36];
            bin.0 += s;
            (0..3).for_each(|i| bin.1[i] += c[i] * s);
        }
    }
    let mut ranked: Vec<usize> = (0..36).filter(|&i| bins[i].0 > 0.0).collect();
    ranked.sort_by(|&a, &b| bins[b].0.total_cmp(&bins[a].0));
    let Some(&main) = ranked.first() else { return if dark { (0x1b1d22, 0x7a8fb8) } else { (0xf2f3f5, 0x7a8fb8) } }; // a grey one
    let away = |i: usize| i.abs_diff(main).min(36 - i.abs_diff(main));
    let other = ranked.iter().copied().find(|&i| away(i) >= 5 && bins[i].0 > bins[main].0 * 0.01).unwrap_or(main);
    let mean = |i: usize| hsl(bins[i].1.map(|v| v / bins[i].0));
    let ([h, ..], [ah, as_, al]) = (mean(main), mean(other));
    let back = if dark { from_hsl(h, 0.32, 0.13) } else { from_hsl(h, 0.55, 0.93) };
    (back, from_hsl(ah, as_.max(0.45), al.max(if dark { 0.6 } else { 0.5 }).min(0.72)))
}

fn hsl(c: Rgb) -> Rgb {
    let [r, g, b] = c.map(|v| v / 255.0);
    let (top, low) = (r.max(g).max(b), r.min(g).min(b));
    let (l, d) = ((top + low) / 2.0, top - low);
    if d == 0.0 {
        return [0.0, 0.0, l];
    }
    let h = if top == r { ((g - b) / d + 6.0) % 6.0 } else if top == g { (b - r) / d + 2.0 } else { (r - g) / d + 4.0 };
    [h * 60.0, d / (1.0 - (2.0 * l - 1.0).abs()), l]
}

fn from_hsl(h: f32, s: f32, l: f32) -> u32 {
    let part = |n: f32| {
        let k = (n + h / 30.0) % 12.0;
        ((l - s * l.min(1.0 - l) * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)) * 255.0).round() as u32
    };
    part(0.0) << 16 | part(8.0) << 8 | part(4.0)
}

/// One face for everything, and egui's own for what it lacks.
pub fn fonts() -> egui::FontDefinitions {
    let mut fonts = egui::FontDefinitions::default();
    let face = egui::FontData::from_static(include_bytes!("../../assets/JetBrainsMono-Regular.ttf"));
    fonts.font_data.insert("own".into(), face.into());
    for family in fonts.families.values_mut() {
        family.insert(0, "own".into());
    }
    fonts
}

impl Look {
    pub fn style(&self) -> egui::Style {
        let mut style = egui::Style { animation_time: 0.0, ..Default::default() };
        style.text_styles = [(TextStyle::Heading, 14.0), (TextStyle::Body, 14.0), (TextStyle::Button, 14.0), (TextStyle::Small, 12.0), (TextStyle::Monospace, 14.0)]
            .map(|(s, size)| (s.clone(), FontId::new(size, if s == TextStyle::Monospace { FontFamily::Monospace } else { FontFamily::Proportional })))
            .into();
        style.spacing.item_spacing = vec2(8.0, 8.0);
        style.spacing.button_padding = vec2(12.0, 9.0);
        style.spacing.interact_size.y = 20.0;
        style.spacing.icon_width = 15.0;
        style.spacing.icon_width_inner = 9.0;
        style.spacing.scroll = egui::style::ScrollStyle { bar_width: 6.0, handle_min_length: 28.0, bar_inner_margin: 2.0, bar_outer_margin: 2.0, foreground_color: true, ..egui::style::ScrollStyle::solid() };
        style.scroll_animation = egui::style::ScrollAnimation::none();
        let mut v = if self.dark { egui::Visuals::dark() } else { egui::Visuals::light() };
        let (text, line, accent) = (color(self.text), color(self.line), color(self.accent));
        v.override_text_color = None;
        v.weak_text_color = Some(color(self.muted));
        v.panel_fill = color(self.panel);
        v.window_fill = color(self.panel);
        v.window_stroke = Stroke::new(1.0, line);
        v.extreme_bg_color = color(self.input);
        v.text_edit_bg_color = Some(color(self.input));
        v.faint_bg_color = color(self.button);
        v.error_fg_color = color(self.danger);
        v.selection.bg_fill = color(mix(self.accent, self.input, 0.45));
        v.selection.stroke = Stroke::new(2.0, accent); // around what has the keyboard
        v.interact_cursor = Some(egui::CursorIcon::PointingHand);
        v.popup_shadow = egui::Shadow::NONE;
        v.menu_corner_radius = CornerRadius::ZERO;
        v.text_cursor.stroke = Stroke::new(1.5, text);
        v.text_cursor.blink = false; // nothing is drawn while nothing happens
        for (w, fill, edge) in [
            (&mut v.widgets.noninteractive, self.panel, line),
            (&mut v.widgets.inactive, self.button, line),
            (&mut v.widgets.hovered, self.button, accent),
            (&mut v.widgets.active, mix(self.button, self.text, 0.12), accent),
            (&mut v.widgets.open, self.button, line),
        ] {
            w.bg_fill = color(fill);
            w.weak_bg_fill = color(fill);
            w.bg_stroke = Stroke::new(1.0, edge);
            w.fg_stroke = Stroke::new(1.5, text);
            w.corner_radius = CornerRadius::ZERO;
            w.expansion = 0.0;
        }
        v.widgets.inactive.bg_fill = color(self.input); // a tick box
        v.widgets.inactive.bg_stroke.color = color(mix(self.line, self.text, 0.25));
        style.visuals = v;
        style
    }
}

/// The mark of what opens: down where it is open, to the right where it can be. Also for egui's own headers.
pub fn chevron(ui: &mut egui::Ui, openness: f32, given: &egui::Response) {
    let tone = if given.hovered() || given.has_focus() { ui.visuals().widgets.hovered.fg_stroke.color } else { ui.visuals().weak_text_color() };
    let middle = given.rect.center();
    let at = |x: f32, y: f32| middle + if openness > 0.5 { vec2(x, y) } else { vec2(y, x) };
    ui.painter().line(vec![at(-4.5, -2.5), at(0.0, 2.0), at(4.5, -2.5)], Stroke::new(1.5, tone));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_of_a_figure() {
        let of = |main: u32, small: u32| {
            let mut pixels = vec![0xff00_0000 | main; 900];
            pixels.extend(vec![0xff00_0000 | small; 60]);
            pixels.extend(vec![0xffff_d8c0; 2000]); // skin
            pixels.extend(vec![0x0000_ff00; 500]); // see-through
            [false, true].map(|dark| match_to(&pixels, dark)).map(|(b, a)| (hsl(rgb(b)), hsl(rgb(a))))
        };
        for (back, accent) in of(0x4aa8d8, 0xe8c040) {
            assert!((back[0] - 200.0).abs() < 8.0 && (accent[0] - 46.0).abs() < 8.0, "{back:?} {accent:?}");
        }
        assert_eq!(match_to(&[0xff80_8080; 9], false), (0xf2f3f5, 0x7a8fb8));
        assert_eq!((number("#e6f4f8"), number("red"), hex(0x0a0b0c)), (Some(0xe6f4f8), None, "#0a0b0c".into()));
    }

    #[test]
    fn everything_can_be_read() {
        let mut all: Vec<(String, Look)> = THEMES.iter().map(|t| (t.0.into(), look(t.0))).collect();
        // Whatever two colours someone picks.
        let steps = [0x00, 0x55, 0x80, 0xaa, 0xff];
        let colours: Vec<u32> = (0..125).map(|i| steps[i / 25] << 16 | steps[i / 5 % 5] << 8 | steps[i % 5]).collect();
        all.extend(colours.iter().flat_map(|&b| colours.iter().step_by(7).map(move |&a| (format!("{} {}", hex(b), hex(a)), from(b, a)))));
        for (name, l) in all {
            for (what, a, b, least) in [("text", l.text, l.panel, 4.5), ("text on a button", l.text, l.button, 4.5), ("text in a field", l.text, l.input, 4.5),
                ("muted", l.muted, l.panel, 4.5), ("danger", l.danger, l.panel, 4.5), ("on accent", l.on_accent, l.accent, 4.5)] {
                assert!(contrast(a, b) >= least - 0.01, "{name}: {what} is {:.1}", contrast(a, b));
            }
        }
    }
}
