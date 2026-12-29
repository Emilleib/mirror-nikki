//! The tab of a program in which lines are entered, such as a shell: what was entered, by whom, what came of it, and a field for more.
use crate::modules::program::Console;
use crate::panel::theme::{Look, color};
use egui::{Align, Key, Label, Layout, Margin, Modifiers, RichText, ScrollArea, Ui, vec2};

const FIELD: f32 = 64.0; // with what is around it

/// What stands in the field, and which earlier line that is.
#[derive(Default)]
pub struct Typing {
    text: String,
    back: usize, // so many lines ago; 0: a new one
}

impl Typing {
    /// To an earlier line of theirs, or a later one.
    fn turn(&mut self, console: &Console, earlier: bool) {
        let mut own: Vec<&str> = console.lines.iter().rev().filter(|l| l.own).map(|l| l.command.as_str()).collect();
        own.dedup();
        self.back = if earlier { (self.back + 1).min(own.len()) } else { self.back.saturating_sub(1) };
        self.text = self.back.checked_sub(1).map(|at| own[at].to_string()).unwrap_or_default();
    }
}

pub enum Act {
    Enter(String),
    Stop,
}

pub fn show(ui: &mut Ui, look: Look, name: &str, console: &Console, typing: &mut Typing, height: f32) -> Option<Act> {
    let small = |text: &str, tone| RichText::new(text).small().color(color(tone));
    let mut act = None;
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 30.0), Layout::right_to_left(Align::Center), |ui| {
        ui.set_min_height(30.0);
        if console.busy && ui.button(RichText::new("Stop").small()).clicked() {
            act = Some(Act::Stop);
        }
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            ui.add(Label::new(RichText::new(&console.folder).color(color(look.accent_text))).truncate()).on_hover_text(&console.folder);
        });
    });
    ui.add_space(4.0);
    let left = height - FIELD - ui.min_rect().height();
    ScrollArea::vertical().id_salt("console").max_height(left.max(120.0)).auto_shrink(false).stick_to_bottom(true).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 3.0;
        if console.lines.is_empty() {
            ui.label(small("Nothing was run yet.", look.muted));
        }
        for (at, line) in console.lines.iter().enumerate() {
            let who = if line.own { "You" } else { name };
            ui.add(Label::new(small(&format!("{}  {who}  {}", line.at, line.folder), look.muted)).truncate());
            ui.add(Label::new(RichText::new(format!("$ {}", line.command)).size(13.0).color(color(if line.own { look.text } else { look.accent_text }))).wrap());
            if !line.output.is_empty() {
                ui.add(Label::new(small(&line.output, look.text)).wrap());
            }
            if console.busy && at + 1 == console.lines.len() {
                ui.label(small("Running…", look.muted));
            } else if !line.end.is_empty() {
                ui.label(small(&line.end, look.danger));
            }
            ui.add_space(8.0);
        }
    });
    ui.add_space(6.0);
    let id = ui.id().with("enter");
    let has = ui.memory(|m| m.has_focus(id));
    // Before the field sees them: it would move its cursor.
    for (key, earlier) in [(Key::ArrowUp, true), (Key::ArrowDown, false)] {
        if has && ui.input_mut(|i| i.consume_key(Modifiers::NONE, key)) {
            typing.turn(console, earlier);
            let end = egui::text::CCursor::new(typing.text.chars().count());
            if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), id) {
                state.cursor.set_char_range(Some(egui::text::CCursorRange::one(end)));
                state.store(ui.ctx(), id);
            }
        }
    }
    let hint = RichText::new("Type a command…").color(color(look.muted));
    let field = ui.add(egui::TextEdit::singleline(&mut typing.text).id(id).hint_text(hint).desired_width(f32::INFINITY).margin(Margin::symmetric(8, 8)));
    if field.changed() {
        typing.back = 0;
    }
    if field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
        field.request_focus();
        if !console.busy && !typing.text.trim().is_empty() { // what is typed meanwhile waits there
            typing.back = 0;
            act = Some(Act::Enter(std::mem::take(&mut typing.text)));
        }
    }
    act
}
