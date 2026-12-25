//! The panel beside her: what happens there goes to egui, and it is drawn only when something did.
use crate::window::os::Screen;
use crate::window::{Told, Who};
use egui::{Event as Given, Modifiers, Pos2, RawInput, Rect, TouchPhase, Vec2, pos2, vec2};
use mirror_nikki::panel::desk::Desk;
use mirror_nikki::Error;
use mirror_nikki::panel::paint::Painter;
use mirror_nikki::system::place::{Area, beside};
use std::time::{Duration, Instant};

const SIZE: (f64, f64) = (420.0, 640.0);

pub struct Panel {
    at: Area,
    density: f64,
    zoom: f32,
    ctx: egui::Context,
    painter: Painter,
    events: Vec<Given>,
    mods: Modifiers,
    focused: bool,
    cursor: egui::CursorIcon,
    start: Instant,
    next: Option<Instant>, // when it wants to be drawn again
}

impl Panel {
    pub fn open(screen: &mut Screen, her: Area, area: Area) -> Result<Self, Error> {
        let (zoom, density) = (screen.zoom(area), screen.density(area));
        let at = beside(her, ((SIZE.0 * zoom) as i32, (SIZE.1 * zoom) as i32), area);
        screen.show(Who::Panel, at, density)?;
        let ctx = egui::Context::default();
        ctx.set_fonts(mirror_nikki::panel::theme::fonts());
        ctx.options_mut(|o| o.max_passes = 1.try_into().unwrap()); // or a page would run twice
        let start = Instant::now();
        Ok(Panel { at, density, zoom: zoom as f32, ctx, painter: Painter::default(), events: Vec::new(), mods: Modifiers::NONE, focused: false, cursor: egui::CursorIcon::None, start, next: Some(start) })
    }

    pub fn follow(&mut self, screen: &mut Screen, her: Area, area: Area) -> Result<(), Error> {
        let to = beside(her, (self.at.width, self.at.height), area);
        let density = screen.density(area);
        if (to.x, to.y, density) != (self.at.x, self.at.y, self.density) {
            if density != self.density {
                self.again();
            }
            (self.at, self.density) = (to, density);
            screen.move_to(Who::Panel, to, density)?;
        }
        Ok(())
    }

    /// How long until it wants to be drawn: nothing while nothing happens.
    pub fn wait(&self, screen: &Screen) -> Option<Duration> {
        if screen.busy(Who::Panel) { None } else { self.next.map(|n| n.saturating_duration_since(Instant::now())) }
    }

    pub fn again(&mut self) {
        self.next = Some(Instant::now());
    }

    pub fn hear(&mut self, told: Told) {
        let spot = |(x, y): (f32, f32)| pos2(x / self.zoom, y / self.zoom);
        match told {
            Told::Move(_, at, _) => self.events.push(Given::PointerMoved(spot(at))),
            Told::Leave(_) => self.events.push(Given::PointerGone),
            Told::Button { at, button, down, mods, .. } => {
                self.mods = mods;
                let pos = spot(at);
                self.events.extend([Given::PointerMoved(pos), Given::PointerButton { pos, button, pressed: down, modifiers: mods }]);
            }
            Told::Wheel(unit, delta, mods) => {
                self.mods = mods;
                self.events.push(Given::MouseWheel { unit, delta, phase: TouchPhase::Move, modifiers: mods });
            }
            Told::Mods(mods) => {
                self.mods = mods;
                return;
            }
            Told::Key(key, modifiers) => self.events.push(Given::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }),
            Told::Text(text) => self.events.push(Given::Text(text)),
            Told::Copy => self.events.push(Given::Copy),
            Told::Cut => self.events.push(Given::Cut),
            Told::Paste(text) => self.events.push(Given::Paste(text)),
            Told::Focus(focused) => {
                self.focused = focused;
                self.events.push(Given::WindowFocused(focused));
            }
            Told::Redraw(_) | Told::Close(_) | Told::Screens | Told::Talk => {}
        }
        self.again();
    }

    /// Draws it if it is time to; whether it should close.
    pub fn draw(&mut self, screen: &mut Screen, desk: &mut Desk) -> Result<bool, Error> {
        if screen.busy(Who::Panel) || self.next.is_none_or(|n| n > Instant::now()) {
            return Ok(false);
        }
        let events = std::mem::take(&mut self.events);
        let escape = events.iter().any(|e| matches!(e, Given::Key { key: egui::Key::Escape, .. })) && self.ctx.memory(|m| m.focused().is_none());
        let size: Vec2 = vec2(self.at.width as f32, self.at.height as f32) / self.zoom;
        let mut input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            time: Some(self.start.elapsed().as_secs_f64()),
            modifiers: self.mods,
            focused: self.focused,
            events,
            ..Default::default()
        };
        input.viewports.entry(input.viewport_id).or_default().native_pixels_per_point = Some(self.zoom * self.density as f32);
        let style = desk.look().style();
        self.ctx.all_styles_mut(|s| *s = style.clone());
        let mut close = false;
        let out = self.ctx.run_ui(input, |ui| close |= desk.show(ui));
        for command in out.platform_output.commands {
            if let egui::OutputCommand::CopyText(text) = command {
                screen.copy(text)?;
            }
        }
        if out.platform_output.cursor_icon != self.cursor {
            self.cursor = out.platform_output.cursor_icon;
            screen.cursor(self.cursor)?;
        }
        self.painter.take(&out.textures_delta);
        let again = out.viewport_output.values().map(|v| v.repaint_delay).min().unwrap_or(Duration::MAX);
        self.next = (again < Duration::from_secs(3600)).then(|| Instant::now() + again.max(Duration::from_millis(16)));
        let shapes = self.ctx.tessellate(out.shapes, out.pixels_per_point);
        let (pixels, w, h) = screen.canvas(Who::Panel);
        pixels.fill(0);
        self.painter.draw(&shapes, out.pixels_per_point, w, h, pixels);
        screen.send(Who::Panel)?;
        Ok(close || escape)
    }
}
