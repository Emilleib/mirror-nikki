//! The windows on X11 (or XWayland), with its keyboard and clipboard. What system-dependent code there is for Linux is here.
use crate::window::{Told, Who};
use egui::{Modifiers, MouseWheelUnit, PointerButton, vec2};
use kbvm::xkb::compose::{ComposeTable, FeedResult, State};
use kbvm::xkb::{Context, x11::KbvmX11Ext};
use kbvm::{GroupIndex, Keycode, Keysym, ModifierMask, lookup::LookupTable};
use mirror_nikki::Error;
use mirror_nikki::system::shortcut::Shortcut;
use mirror_nikki::system::place::{Area, overlap};
use mirror_nikki::chat::service::Wake;
use rustix::event::{PollFd, PollFlags, poll};
use rustix::mm::{MapFlags, ProtFlags, mmap, munmap};
use std::collections::VecDeque;
use std::os::fd::{AsFd, OwnedFd};
use std::sync::Arc;
use std::time::Duration;
use x11rb::connection::{Connection, RequestConnection as _};
use x11rb::protocol::Event;
use x11rb::protocol::randr::{self, ConnectionExt as _};
use x11rb::protocol::shape::{self, ConnectionExt as _};
use x11rb::protocol::shm::{self, ConnectionExt as _};
use x11rb::protocol::xkb::{self, ConnectionExt as _};
use x11rb::protocol::xproto::*;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

const PASTE: u32 = 4 << 20; // bytes, more is refused

x11rb::atom_manager! {
    pub Atoms: AtomsCookie {
        WM_PROTOCOLS, WM_DELETE_WINDOW, UTF8_STRING, CARDINAL,
        _NET_WM_NAME, _NET_WM_PID, _NET_WORKAREA, _NET_WM_STATE, _NET_WM_STATE_ABOVE, _NET_WM_STATE_STICKY,
        _NET_WM_STATE_SKIP_TASKBAR, _NET_WM_STATE_SKIP_PAGER, _NET_WM_WINDOW_TYPE, _NET_WM_WINDOW_TYPE_UTILITY,
        _NET_ACTIVE_WINDOW, _MOTIF_WM_HINTS, CLIPBOARD, TARGETS, MIRROR_NIKKI_HERE,
        MIRROR_NIKKI_TALK, MIRROR_NIKKI_PASTE,
    }
}

/// Pixels that the X server reads straight from our memory.
struct Shared {
    segment: shm::Seg,
    at: *mut std::ffi::c_void,
    bytes: usize,
}

impl Shared {
    fn new(x: &RustConnection, bytes: usize) -> Result<Self, Error> {
        let file = rustix::fs::memfd_create("mirror-nikki", rustix::fs::MemfdFlags::CLOEXEC)?;
        rustix::fs::ftruncate(&file, bytes as u64)?;
        // SAFETY: a fresh mapping of a file only we and the server have, unmapped in drop and nowhere else.
        let at = unsafe { mmap(std::ptr::null_mut(), bytes, ProtFlags::READ | ProtFlags::WRITE, MapFlags::SHARED, &file, 0)? };
        let shared = Shared { segment: x.generate_id()?, at, bytes };
        x.shm_attach_fd(shared.segment, OwnedFd::from(file), false)?.check()?;
        Ok(shared)
    }

    fn pixels(&mut self) -> &mut [u32] {
        // SAFETY: the mapping is this long, page aligned, and borrowed through self alone.
        unsafe { std::slice::from_raw_parts_mut(self.at.cast(), self.bytes / 4) }
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        // SAFETY: see new().
        let _ = unsafe { munmap(self.at, self.bytes) };
    }
}

/// One window and its pixels.
struct Sheet {
    id: u32,
    gc: u32,
    size: (i32, i32),
    pixels: Shared,
    busy: bool, // the server is still reading the last frame
}

pub struct Screen {
    x: RustConnection,
    root: u32,
    atoms: Atoms,
    visual: u32,
    colormap: u32,
    bell: Arc<OwnedFd>,
    figure: Option<Sheet>,
    panel: Option<Sheet>,
    keys: Option<Keys>,
    copied: String,
    cursors: Option<x11rb::cursor::Handle>,
    time: u32, // of the last press
    sure: bool, // whether the server always knows where the pointer is
    nudge: Window, // see through()
    told: VecDeque<Told>,
}

/// The screens without their panels and docks.
fn areas(x: &RustConnection, root: u32, atoms: &Atoms) -> Result<Vec<Area>, Error> {
    let work = x.get_property(false, root, atoms._NET_WORKAREA, atoms.CARDINAL, 0, 4)?.reply()?;
    let work = work.value32().map(|v| v.map(|n| n as i32).collect::<Vec<_>>()).filter(|v| v.len() == 4);
    let monitors = x.randr_get_monitors(root, true)?.reply()?.monitors;
    Ok(monitors.iter().map(|m| {
        let whole = Area { x: m.x as i32, y: m.y as i32, width: m.width as i32, height: m.height as i32 };
        let free = work.as_ref().and_then(|w| overlap(whole, Area { x: w[0], y: w[1], width: w[2], height: w[3] }));
        free.unwrap_or(whole)
    }).collect())
}

/// Tells the window manager what it needs to know: no frame, above the others, not in the taskbar.
fn dress(x: &RustConnection, atoms: &Atoms, id: u32, at: Area, keyboard: bool) -> Result<(), Error> {
    x.change_property8(PropMode::REPLACE, id, atoms._NET_WM_NAME, atoms.UTF8_STRING, b"Mirror Nikki")?;
    x.change_property8(PropMode::REPLACE, id, AtomEnum::WM_NAME, AtomEnum::STRING, b"Mirror Nikki")?;
    x.change_property8(PropMode::REPLACE, id, AtomEnum::WM_CLASS, AtomEnum::STRING, b"mirror-nikki\0mirror-nikki\0")?;
    x.change_property32(PropMode::REPLACE, id, atoms._NET_WM_PID, AtomEnum::CARDINAL, &[std::process::id()])?;
    x.change_property32(PropMode::REPLACE, id, atoms.WM_PROTOCOLS, AtomEnum::ATOM, &[atoms.WM_DELETE_WINDOW])?;
    x.change_property32(PropMode::REPLACE, id, atoms._MOTIF_WM_HINTS, atoms._MOTIF_WM_HINTS, &[2, 0, 0, 0, 0])?; // no frame
    x.change_property32(PropMode::REPLACE, id, atoms._NET_WM_WINDOW_TYPE, AtomEnum::ATOM, &[atoms._NET_WM_WINDOW_TYPE_UTILITY])?;
    let state = [atoms._NET_WM_STATE_ABOVE, atoms._NET_WM_STATE_STICKY, atoms._NET_WM_STATE_SKIP_TASKBAR, atoms._NET_WM_STATE_SKIP_PAGER];
    x.change_property32(PropMode::REPLACE, id, atoms._NET_WM_STATE, AtomEnum::ATOM, &state)?;
    let mut hints = x11rb::properties::WmHints::new();
    hints.input = Some(keyboard); // a click on her never takes the keyboard away
    hints.set(x, id)?;
    let mut size = x11rb::properties::WmSizeHints::new();
    size.position = Some((x11rb::properties::WmSizeHintsSpecification::UserSpecified, at.x, at.y));
    size.set_normal_hints(x, id)?;
    Ok(())
}

/// What the keys mean, in the layout that is on now.
struct Keys {
    table: Option<LookupTable>,
    compose: Option<(ComposeTable, State)>,
}

impl Keys {
    fn new(x: &RustConnection) -> Self {
        let set = |name| std::env::var(name).ok().filter(|v| !v.is_empty());
        let locale = ["LC_ALL", "LC_CTYPE", "LANG"].into_iter().find_map(set).unwrap_or_else(|| "en_US.UTF-8".into());
        let context = Context::default();
        let mut compose = context.compose_table_builder();
        compose.locale(&locale);
        let compose = compose.build(kbvm::xkb::diagnostic::WriteToLog).map(|table| {
            let state = table.create_state();
            (table, state)
        });
        let mut keys = Keys { table: None, compose };
        keys.read(x);
        // To be told of another layout. Core events for that do not come any more once XKB is in use.
        let which = xkb::EventType::NEW_KEYBOARD_NOTIFY | xkb::EventType::MAP_NOTIFY;
        let parts = xkb::MapPart::KEY_TYPES | xkb::MapPart::KEY_SYMS | xkb::MapPart::MODIFIER_MAP;
        if let Err(err) = x.xkb_select_events(u16::from(xkb::ID::USE_CORE_KBD), xkb::EventType::from(0u16), which, parts, parts, &xkb::SelectEventsAux::new()) {
            eprintln!("mirror-nikki: another keyboard layout will not be noticed: {err}");
        }
        keys
    }

    fn read(&mut self, x: &RustConnection) {
        let table = x.setup_xkb_extension().and_then(|_| x.get_xkb_core_device_id()).and_then(|d| x.get_xkb_keymap(d));
        match table {
            Ok(map) => self.table = Some(map.to_builder().build_lookup_table()),
            Err(err) => eprintln!("mirror-nikki: the keyboard cannot be read: {err}"),
        }
    }

    /// The key as egui names it, and what it writes.
    fn press(&mut self, code: u8, state: u16) -> (Option<egui::Key>, Option<String>) {
        let Some(table) = &self.table else { return (None, None) };
        let (mods, group) = (ModifierMask(state as u32 & 255), GroupIndex(state as u32 >> 13 & 3));
        let code = Keycode::from_x11(code as u32);
        let look = |group| table.lookup(group, mods, code).into_iter().next();
        let Some(given) = look(group) else { return (None, None) };
        // Shortcuts by the first layout where the one in use has no Latin letters.
        let key = named(given.keysym()).or_else(|| look(GroupIndex(0)).and_then(|g| named(g.keysym())));
        let mut text = given.char().map(String::from);
        if let Some((table, state)) = &mut self.compose {
            match table.feed(state, given.keysym()) {
                None => {}
                Some(FeedResult::Pending | FeedResult::Aborted) => return (None, None),
                Some(FeedResult::Composed { string, keysym }) => text = string.map(String::from).or_else(|| keysym.and_then(|k| k.char()).map(String::from)),
            }
        }
        (key, text.filter(|t| !t.chars().any(char::is_control)))
    }
}

fn named(sym: Keysym) -> Option<egui::Key> {
    use egui::Key::*;
    Some(match sym.0 {
        0xff0d | 0xff8d => Enter,
        0xff08 => Backspace,
        0xff09 | 0xfe20 => Tab,
        0xff1b => Escape,
        0xffff | 0xff9f => Delete,
        0xff50 | 0xff95 => Home,
        0xff57 | 0xff9c => End,
        0xff51 | 0xff96 => ArrowLeft,
        0xff52 | 0xff97 => ArrowUp,
        0xff53 | 0xff98 => ArrowRight,
        0xff54 | 0xff99 => ArrowDown,
        0xff55 | 0xff9a => PageUp,
        0xff56 | 0xff9b => PageDown,
        c @ (0x20..=0x7e) => return egui::Key::from_name(&char::from(c as u8).to_ascii_uppercase().to_string()).or((c == 0x20).then_some(Space)),
        _ => return None,
    })
}

fn modifiers(state: u16) -> Modifiers {
    let on = |mask: KeyButMask| state & u16::from(mask) != 0;
    let ctrl = on(KeyButMask::CONTROL);
    Modifiers { alt: on(KeyButMask::MOD1), ctrl, shift: on(KeyButMask::SHIFT), mac_cmd: false, command: ctrl }
}

fn connect() -> Result<(RustConnection, usize), Error> {
    x11rb::connect(None).map_err(|e| format!("there is no X11 display: {e}").into())
}

/// Sends away the one that is there.
pub fn quit() -> Result<(), Error> {
    let (x, _) = connect()?;
    let here = Atoms::new(&x)?.reply()?.MIRROR_NIKKI_HERE;
    x.set_selection_owner(x11rb::NONE, here, x11rb::CURRENT_TIME)?.check()?;
    Ok(())
}

/// Presses the microphone of the one that is there.
pub fn talk() -> Result<(), Error> {
    let (x, _) = connect()?;
    let atoms = Atoms::new(&x)?.reply()?;
    let there = x.get_selection_owner(atoms.MIRROR_NIKKI_HERE)?.reply()?.owner;
    if there == x11rb::NONE {
        return Err("it is not running".into());
    }
    x.send_event(false, there, EventMask::NO_EVENT, ClientMessageEvent::new(32, there, atoms.MIRROR_NIKKI_TALK, [0u32; 5]))?.check()?;
    Ok(())
}

impl Screen {
    /// The desktop has these keys here, and runs talk().
    pub fn shortcut(&mut self, _: Option<Shortcut>) -> Result<(), Error> {
        Ok(())
    }

    pub fn open() -> Result<Self, Error> {
        let (x, number) = connect()?;
        let screen = &x.setup().roots[number];
        let root = screen.root;
        let atoms = Atoms::new(&x)?.reply()?;
        if x.get_selection_owner(atoms.MIRROR_NIKKI_HERE)?.reply()?.owner != x11rb::NONE {
            return Err("it is running already".into());
        }
        let depth = screen.allowed_depths.iter().find(|d| d.depth == 32);
        let visual = depth.and_then(|d| d.visuals.iter().find(|v| v.class == VisualClass::TRUE_COLOR && v.red_mask == 0xff0000));
        let visual = visual.ok_or("this display cannot show see-through windows")?.visual_id;
        let colormap = x.generate_id()?;
        x.create_colormap(ColormapAlloc::NONE, colormap, root, visual)?;
        x.randr_select_input(root, randr::NotifyMask::SCREEN_CHANGE)?;
        x.change_window_attributes(root, &ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE))?;
        let cursors = x11rb::resource_manager::new_from_default(&x).ok().and_then(|r| x11rb::cursor::Handle::new(&x, number, &r).ok()?.reply().ok());
        let sure = !x.query_extension(b"XWAYLAND")?.reply()?.present;
        let bell = Arc::new(rustix::event::eventfd(0, rustix::event::EventfdFlags::CLOEXEC | rustix::event::EventfdFlags::NONBLOCK)?);
        let nudge = x.generate_id()?;
        let looks = CreateWindowAux::new().background_pixel(0).border_pixel(0).colormap(colormap).override_redirect(1);
        x.create_window(32, nudge, root, 0, 0, 1, 1, 0, WindowClass::INPUT_OUTPUT, visual, &looks)?.check()?;
        Ok(Screen { x, root, atoms, visual, colormap, bell, figure: None, panel: None, keys: None, copied: String::new(), cursors, time: 0, sure, nudge, told: VecDeque::new() })
    }

    /// Ends a wait, from any thread.
    pub fn wake(&self) -> Wake {
        let bell = self.bell.clone();
        Arc::new(move || { let _ = rustix::io::write(&*bell, &1u64.to_ne_bytes()); })
    }

    pub fn areas(&self) -> Result<Vec<Area>, Error> {
        areas(&self.x, self.root, &self.atoms)
    }

    /// The height that her size goes by.
    pub fn tall(&self, at: Area) -> f64 {
        at.height as f64
    }

    /// Pixels in one unit of an area: here areas are in pixels.
    pub fn density(&self, _: Area) -> f64 {
        1.0
    }

    /// How large the panel is, in units for each of its points.
    pub fn zoom(&self, area: Area) -> f64 {
        ((area.height as f64 / 1080.0 * 4.0).round() / 4.0).clamp(1.0, 4.0)
    }

    fn sheet(&mut self, who: Who) -> Option<&mut Sheet> {
        if who == Who::Figure { self.figure.as_mut() } else { self.panel.as_mut() }
    }

    pub fn show(&mut self, who: Who, at: Area, _density: f64) -> Result<(), Error> {
        let (x, atoms) = (&self.x, &self.atoms);
        let id = x.generate_id()?;
        let mut events = EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE | EventMask::POINTER_MOTION | EventMask::LEAVE_WINDOW | EventMask::EXPOSURE;
        events |= if who == Who::Figure { EventMask::ENTER_WINDOW } else { EventMask::KEY_PRESS | EventMask::KEY_RELEASE | EventMask::FOCUS_CHANGE };
        let looks = CreateWindowAux::new().background_pixel(0).border_pixel(0).colormap(self.colormap).event_mask(events);
        x.create_window(32, id, self.root, at.x as i16, at.y as i16, at.width as u16, at.height as u16, 0, WindowClass::INPUT_OUTPUT, self.visual, &looks)?.check()?;
        dress(x, atoms, id, at, who == Who::Panel)?;
        if who == Who::Figure {
            x.set_selection_owner(id, atoms.MIRROR_NIKKI_HERE, x11rb::CURRENT_TIME)?;
        }
        let gc = x.generate_id()?;
        x.create_gc(gc, id, &CreateGCAux::new().graphics_exposures(0))?;
        x.map_window(id)?;
        if who == Who::Panel {
            let ask = ClientMessageEvent::new(32, id, atoms._NET_ACTIVE_WINDOW, [2, self.time, 0, 0, 0]);
            x.send_event(false, self.root, EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY, ask)?;
        }
        let sheet = Sheet { id, gc, size: (at.width, at.height), pixels: Shared::new(x, at.width as usize * at.height as usize * 4)?, busy: false };
        if who == Who::Figure {
            self.figure = Some(sheet);
        } else {
            self.keys = Some(Keys::new(x));
            self.panel = Some(sheet);
        }
        Ok(())
    }

    pub fn hide(&mut self, who: Who) -> Result<(), Error> {
        let sheet = if who == Who::Figure { self.figure.take() } else { self.panel.take() };
        if let Some(sheet) = sheet {
            self.x.shm_detach(sheet.pixels.segment)?;
            self.x.free_gc(sheet.gc)?;
            self.x.destroy_window(sheet.id)?;
        }
        Ok(())
    }

    pub fn move_to(&mut self, who: Who, at: Area, _density: f64) -> Result<(), Error> {
        let sheet = if who == Who::Figure { self.figure.as_mut() } else { self.panel.as_mut() };
        let Some(sheet) = sheet else { return Ok(()) };
        if sheet.size != (at.width, at.height) {
            self.x.shm_detach(sheet.pixels.segment)?;
            sheet.pixels = Shared::new(&self.x, at.width as usize * at.height as usize * 4)?;
            sheet.size = (at.width, at.height);
        }
        let to = ConfigureWindowAux::new().x(at.x).y(at.y).width(at.width as u32).height(at.height as u32);
        self.x.configure_window(sheet.id, &to)?;
        Ok(())
    }

    /// Whether what was drawn last is still being read: nothing may be drawn then.
    pub fn busy(&self, who: Who) -> bool {
        if who == Who::Figure { &self.figure } else { &self.panel }.as_ref().is_some_and(|s| s.busy)
    }

    /// Where to draw, and its size.
    pub fn canvas(&mut self, who: Who) -> (&mut [u32], usize, usize) {
        let sheet = self.sheet(who).expect("a window that is shown");
        (sheet.pixels.pixels(), sheet.size.0 as usize, sheet.size.1 as usize)
    }

    /// Shows what was drawn.
    pub fn send(&mut self, who: Who) -> Result<(), Error> {
        let sheet = if who == Who::Figure { self.figure.as_mut() } else { self.panel.as_mut() };
        let Some(sheet) = sheet else { return Ok(()) };
        let (w, h) = (sheet.size.0 as u16, sheet.size.1 as u16);
        self.x.shm_put_image(sheet.id, sheet.gc, w, h, 0, 0, w, h, 0, 0, 32, ImageFormat::Z_PIXMAP.into(), true, sheet.pixels.segment, 0)?;
        sheet.busy = true;
        Ok(())
    }

    /// Keeps her above other windows, or lets her be one of them.
    pub fn pin(&mut self, top: bool) -> Result<(), Error> {
        let Some(sheet) = &self.figure else { return Ok(()) };
        for (a, b) in [(self.atoms._NET_WM_STATE_ABOVE, self.atoms._NET_WM_STATE_STICKY), (self.atoms._NET_WM_STATE_SKIP_TASKBAR, self.atoms._NET_WM_STATE_SKIP_PAGER)] {
            let event = ClientMessageEvent::new(32, sheet.id, self.atoms._NET_WM_STATE, [top as u32, a, b, 1, 0]);
            self.x.send_event(false, self.root, EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY, event)?;
        }
        Ok(())
    }

    /// Lets clicks through her to what lies behind, or no longer. GNOME does not look again at what is under a resting pointer when only
    /// the shape changes, but it does when a window comes or goes: hence the other one, a single clear pixel.
    pub fn through(&mut self, on: bool, at: Area, _density: f64) -> Result<(), Error> {
        let Some(sheet) = &self.figure else { return Ok(()) };
        if on {
            self.x.shape_rectangles(shape::SO::SET, shape::SK::INPUT, ClipOrdering::UNSORTED, sheet.id, 0, 0, &[])?;
            self.x.configure_window(self.nudge, &ConfigureWindowAux::new().x(at.x).y(at.y))?;
            self.x.map_window(self.nudge)?;
        } else {
            self.x.shape_mask(shape::SO::SET, shape::SK::INPUT, sheet.id, 0, 0, x11rb::NONE)?;
            self.x.unmap_window(self.nudge)?;
        }
        Ok(())
    }

    /// Whether it is always known where the pointer is: XWayland hears of it only over X11's windows.
    pub fn sure(&self) -> bool {
        self.sure
    }

    /// Where the pointer is on the screen.
    pub fn pointer(&self) -> Result<Option<(i32, i32)>, Error> {
        let at = self.x.query_pointer(self.root)?.reply()?;
        Ok(at.same_screen.then_some((at.root_x as i32, at.root_y as i32)))
    }

    /// The pointer over the panel.
    pub fn cursor(&mut self, icon: egui::CursorIcon) -> Result<(), Error> {
        let name = match icon {
            egui::CursorIcon::Text => "text",
            egui::CursorIcon::PointingHand => "pointer",
            _ => "default",
        };
        if let (Some(cursors), Some(sheet)) = (&self.cursors, &self.panel) {
            let made = cursors.load_cursor(&self.x, name)?;
            self.x.change_window_attributes(sheet.id, &ChangeWindowAttributesAux::new().cursor(made))?;
            self.x.free_cursor(made)?;
        }
        Ok(())
    }

    pub fn copy(&mut self, text: String) -> Result<(), Error> {
        self.copied = text;
        if let Some(sheet) = &self.panel {
            self.x.set_selection_owner(sheet.id, self.atoms.CLIPBOARD, x11rb::CURRENT_TIME)?;
        }
        Ok(())
    }

    /// The next thing that happened, if anything did.
    pub fn next(&mut self) -> Result<Option<Told>, Error> {
        loop {
            if let Some(told) = self.told.pop_front() {
                return Ok(Some(told));
            }
            let Some(event) = self.x.poll_for_event()? else {
                let _ = rustix::io::read(&*self.bell, &mut [0u8; 8]);
                return Ok(None);
            };
            self.take(event)?;
        }
    }

    /// Rests until something happens, or this long.
    pub fn wait(&mut self, wait: Duration) -> Result<(), Error> {
        self.x.flush()?;
        let wait = rustix::event::Timespec { tv_sec: wait.as_secs() as i64, tv_nsec: wait.subsec_nanos() as i64 };
        match poll(&mut [PollFd::new(&self.x.stream().as_fd(), PollFlags::IN), PollFd::new(&*self.bell, PollFlags::IN)], Some(&wait)) {
            Ok(_) | Err(rustix::io::Errno::INTR) => Ok(()),
            Err(err) => Err(err.into()),
        }
    }

    fn who(&self, id: u32) -> Option<Who> {
        let is = |sheet: &Option<Sheet>| sheet.as_ref().is_some_and(|s| s.id == id);
        if is(&self.figure) { Some(Who::Figure) } else { is(&self.panel).then_some(Who::Panel) }
    }

    fn take(&mut self, event: Event) -> Result<(), Error> {
        let at = |x: i16, y: i16| (x as f32, y as f32);
        let root = |x: i16, y: i16| (x as i32, y as i32);
        match event {
            Event::Expose(e) => self.told.extend(self.who(e.window).map(Told::Redraw)),
            Event::ShmCompletion(e) => if let Some(who) = self.who(e.drawable) {
                self.sheet(who).unwrap().busy = false;
            },
            Event::EnterNotify(e) => self.told.extend(self.who(e.event).map(|who| Told::Move(who, at(e.event_x, e.event_y), root(e.root_x, e.root_y)))),
            Event::LeaveNotify(e) => {
                let who = self.who(e.event).filter(|w| if *w == Who::Figure { e.mode != NotifyMode::GRAB } else { e.mode == NotifyMode::NORMAL });
                self.told.extend(who.map(Told::Leave));
            }
            Event::MotionNotify(e) => self.told.extend(self.who(e.event).map(|who| Told::Move(who, at(e.event_x, e.event_y), root(e.root_x, e.root_y)))),
            Event::ButtonPress(ref e) | Event::ButtonRelease(ref e) => {
                let Some(who) = self.who(e.event) else { return Ok(()) };
                let down = matches!(event, Event::ButtonPress(_));
                let mods = modifiers(e.state.into());
                self.time = e.time;
                let button = match e.detail {
                    1 => PointerButton::Primary,
                    2 => PointerButton::Middle,
                    3 => PointerButton::Secondary,
                    wheel @ 4..=7 => {
                        if down && who == Who::Panel {
                            let delta = [vec2(0.0, 1.0), vec2(0.0, -1.0), vec2(1.0, 0.0), vec2(-1.0, 0.0)][wheel as usize - 4];
                            self.told.push_back(Told::Wheel(MouseWheelUnit::Line, delta, mods));
                        }
                        return Ok(());
                    }
                    _ => return Ok(()),
                };
                self.told.push_back(Told::Button { who, at: at(e.event_x, e.event_y), root: root(e.root_x, e.root_y), button, down, mods });
            }
            Event::KeyPress(e) => {
                let mods = modifiers(e.state.into());
                self.told.push_back(Told::Mods(mods));
                let (key, text) = self.keys.as_mut().map_or((None, None), |k| k.press(e.detail, e.state.into()));
                match key {
                    Some(egui::Key::C) if mods.command => self.told.push_back(Told::Copy),
                    Some(egui::Key::X) if mods.command => self.told.push_back(Told::Cut),
                    Some(egui::Key::V) if mods.command => {
                        self.x.convert_selection(e.event, self.atoms.CLIPBOARD, self.atoms.UTF8_STRING, self.atoms.MIRROR_NIKKI_PASTE, e.time)?;
                    }
                    _ => {
                        self.told.extend(key.map(|key| Told::Key(key, mods)));
                        self.told.extend(text.filter(|_| !mods.ctrl && !mods.alt).map(Told::Text));
                    }
                }
            }
            Event::KeyRelease(e) => self.told.push_back(Told::Mods(modifiers(e.state.into()))),
            Event::FocusIn(_) | Event::FocusOut(_) => {
                let focused = matches!(event, Event::FocusIn(_));
                if focused && let Some(keys) = &mut self.keys {
                    keys.read(&self.x); // the layout may have changed while others had the keyboard
                }
                self.told.push_back(Told::Focus(focused));
            }
            Event::MappingNotify(_) | Event::XkbMapNotify(_) | Event::XkbNewKeyboardNotify(_) => if let Some(keys) = &mut self.keys {
                keys.read(&self.x);
            },
            Event::SelectionNotify(e) if e.property == self.atoms.MIRROR_NIKKI_PASTE => {
                let given = self.x.get_property(true, e.requestor, e.property, AtomEnum::ANY, 0, PASTE / 4)?.reply()?;
                if given.type_ == self.atoms.UTF8_STRING && given.bytes_after == 0 {
                    self.told.push_back(Told::Paste(String::from_utf8_lossy(&given.value).replace("\r\n", "\n")));
                }
            }
            Event::SelectionRequest(e) => self.answer(&e)?,
            Event::RandrScreenChangeNotify(_) => self.told.push_back(Told::Screens),
            Event::PropertyNotify(e) if e.window == self.root && e.atom == self.atoms._NET_WORKAREA => self.told.push_back(Told::Screens),
            Event::ClientMessage(e) if e.type_ == self.atoms.WM_PROTOCOLS && e.data.as_data32()[0] == self.atoms.WM_DELETE_WINDOW => self.told.extend(self.who(e.window).map(Told::Close)),
            Event::ClientMessage(e) if e.type_ == self.atoms.MIRROR_NIKKI_TALK => self.told.push_back(Told::Talk),
            Event::SelectionClear(e) if e.selection == self.atoms.MIRROR_NIKKI_HERE => self.told.push_back(Told::Close(Who::Figure)),
            Event::Error(err) => return Err(format!("the display refused something: {err:?}").into()),
            _ => {}
        }
        Ok(())
    }

    /// Another program pastes what was copied here.
    fn answer(&self, e: &SelectionRequestEvent) -> Result<(), Error> {
        let to = if e.property == x11rb::NONE { e.target } else { e.property };
        let mut property = to;
        if e.target == self.atoms.TARGETS {
            self.x.change_property32(PropMode::REPLACE, e.requestor, to, AtomEnum::ATOM, &[self.atoms.TARGETS, self.atoms.UTF8_STRING])?;
        } else if e.target == self.atoms.UTF8_STRING && self.copied.len() < self.x.maximum_request_bytes() - 64 {
            self.x.change_property8(PropMode::REPLACE, e.requestor, to, self.atoms.UTF8_STRING, self.copied.as_bytes())?;
        } else {
            property = x11rb::NONE;
        }
        let done = SelectionNotifyEvent { response_type: SELECTION_NOTIFY_EVENT, sequence: 0, time: e.time, requestor: e.requestor, selection: e.selection, target: e.target, property };
        self.x.send_event(false, e.requestor, EventMask::NO_EVENT, done)?;
        Ok(())
    }
}
