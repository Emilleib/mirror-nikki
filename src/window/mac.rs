//! The windows on macOS, with its keyboard and clipboard. Areas are in points from the top left of the first screen.
use crate::window::{Told, Who, folder};
use egui::{Modifiers, MouseWheelUnit, PointerButton, vec2};
use mirror_nikki::system::desktops::{Desktops, view};
use mirror_nikki::Error;
use mirror_nikki::system::place::Area;
use mirror_nikki::system::shortcut::Shortcut;
use mirror_nikki::chat::service::Wake;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyClass, AnyObject, NSObjectProtocol, Sel};
use objc2::{AllocAnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::*;
use objc2_core_foundation::{CFData, CFString};
use objc2_core_graphics::{CGBitmapInfo, CGColorRenderingIntent, CGColorSpace, CGDataProvider, CGImage};
use objc2_foundation::{NSArray, NSAttributedString, NSAttributedStringKey, NSDate, NSPoint, NSRange, NSRangePointer, NSRect, NSSize, NSString};
use rustix::fs::{FlockOperation, flock};
use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::collections::VecDeque;
use std::fs::File;
use std::io::{Seek, Write};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};

// The values of Apple's constants, so that nothing depends on which library has them.
const TEXT: &str = "public.utf8-plain-text"; // NSPasteboardTypeString
const USUAL: &str = "kCFRunLoopDefaultMode"; // NSDefaultRunLoopMode
const SRGB: &str = "kCGColorSpaceSRGB";
const NOWHERE: usize = isize::MAX as usize; // NSNotFound
const PREMULTIPLIED_BGRA: u32 = 2 | 2 << 12; // alpha first, in 32 bits with the low byte first
const ABOVE: isize = 25; // as the menu bar's own things: over other windows, and over apps in full screen

const APPS: i64 = 0; // the layers of windows, as they are told
const DOCK: i64 = 20;

unsafe extern "C" {
    fn CGWindowListCopyWindowInfo(which: u32, window: u32) -> *mut AnyObject;
}

/// The outlines of the apps' windows in view, and of the Dock's. Those need no permission.
fn outlines() -> Option<(Vec<Area>, Vec<Area>)> {
    let (mut apps, mut dock) = (Vec::new(), Vec::new());
    // SAFETY: a list of dictionaries that is ours to release, which may be used as Foundation's; the names and types are as documented.
    unsafe {
        let list = Retained::from_raw(CGWindowListCopyWindowInfo(1 | 16, 0))?; // in view, without the desktop's own
        let of = |from: &AnyObject, name: &str| -> Option<Retained<AnyObject>> { msg_send![from, objectForKey: &*NSString::from_str(name)] };
        let count: usize = msg_send![&*list, count];
        for i in 0..count {
            let window: Retained<AnyObject> = msg_send![&*list, objectAtIndex: i];
            let Some(layer) = of(&window, "kCGWindowLayer") else { continue };
            let layer: i64 = msg_send![&*layer, longLongValue];
            if layer != APPS && layer != DOCK {
                continue;
            }
            let Some(bounds) = of(&window, "kCGWindowBounds") else { continue };
            let number = |name| of(&bounds, name).map_or(0, |n| { let n: f64 = msg_send![&*n, doubleValue]; n.round() as i32 });
            let at = Area { x: number("X"), y: number("Y"), width: number("Width"), height: number("Height") };
            if layer == APPS { &mut apps } else { &mut dock }.push(at);
        }
    }
    Some((apps, dock))
}

static ENDED: AtomicBool = AtomicBool::new(false);
static TALK: AtomicBool = AtomicBool::new(false);

/// What Carbon, the one way to a shortcut that needs no permission, takes.
#[repr(C)]
struct Kind {
    class: u32,
    kind: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct KeyId {
    signature: u32,
    id: u32,
}

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn GetEventDispatcherTarget() -> *mut c_void;
    fn InstallEventHandler(target: *mut c_void, call: extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> i32, count: usize, kinds: *const Kind, user: *mut c_void, handler: *mut *mut c_void) -> i32;
    fn RegisterEventHotKey(key: u32, mods: u32, id: KeyId, target: *mut c_void, options: u32, made: *mut *mut c_void) -> i32;
    fn UnregisterEventHotKey(made: *mut c_void) -> i32;
}

extern "C" fn pressed(_: *mut c_void, _: *mut c_void, _: *mut c_void) -> i32 {
    TALK.store(true, Relaxed);
    0
}

type Queue = Rc<RefCell<VecDeque<Told>>>;

/// In the window, and on the screens.
type Place = ((f32, f32), (i32, i32));

struct Inside {
    who: Who,
    told: Queue,
    over: Cell<Option<Place>>, // where the pointer was last, while it is over the window
    marked: Cell<usize>, // letters of a word that an input method is still at, such as after a dead key
}

define_class!(
    // SAFETY: an NSPanel may be subclassed; there is no Drop.
    #[unsafe(super(NSPanel))]
    #[thread_kind = MainThreadOnly]
    #[name = "MirrorNikkiWindow"]
    #[ivars = Who]
    struct Window;

    unsafe impl NSObjectProtocol for Window {}

    impl Window {
        /// Without a frame a window gets no keyboard unless it says so. A click on her never takes it away.
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key(&self) -> bool {
            *self.ivars() == Who::Panel
        }

        #[unsafe(method(canBecomeMainWindow))]
        fn can_become_main(&self) -> bool {
            false
        }
    }
);

define_class!(
    // SAFETY: an NSView may be subclassed; there is no Drop.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "MirrorNikkiView"]
    #[ivars = Inside]
    struct View;

    unsafe impl NSObjectProtocol for View {}

    impl View {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            true
        }

        #[unsafe(method(mouseEntered:))]
        fn entered(&self, e: &NSEvent) {
            self.moved(e);
        }

        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, e: &NSEvent) {
            self.moved(e);
        }

        #[unsafe(method(mouseDragged:))]
        fn dragged(&self, e: &NSEvent) {
            self.moved(e);
        }

        #[unsafe(method(mouseExited:))]
        fn exited(&self, _: &NSEvent) {
            self.ivars().over.set(None);
            self.tell(Told::Leave(self.ivars().who));
        }

        #[unsafe(method(mouseDown:))]
        fn down(&self, e: &NSEvent) {
            self.button(e, PointerButton::Primary, true);
        }

        #[unsafe(method(mouseUp:))]
        fn up(&self, e: &NSEvent) {
            self.button(e, PointerButton::Primary, false);
        }

        #[unsafe(method(rightMouseDown:))]
        fn right_down(&self, e: &NSEvent) {
            self.button(e, PointerButton::Secondary, true);
        }

        #[unsafe(method(rightMouseUp:))]
        fn right_up(&self, e: &NSEvent) {
            self.button(e, PointerButton::Secondary, false);
        }

        #[unsafe(method(scrollWheel:))]
        fn wheel(&self, e: &NSEvent) {
            if self.ivars().who == Who::Panel {
                let unit = if e.hasPreciseScrollingDeltas() { MouseWheelUnit::Point } else { MouseWheelUnit::Line };
                self.tell(Told::Wheel(unit, vec2(e.scrollingDeltaX() as f32, e.scrollingDeltaY() as f32), modifiers(e)));
            }
        }

        #[unsafe(method(flagsChanged:))]
        fn flags(&self, e: &NSEvent) {
            self.tell(Told::Mods(modifiers(e)));
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, e: &NSEvent) {
            self.press(e);
            let mods = modifiers(e);
            if !mods.mac_cmd && !mods.ctrl {
                self.interpretKeyEvents(&NSArray::from_slice(&[e])); // comes back as text, dead keys and input methods included
            }
        }

        /// Keys with Command come here: there is no menu that would take them.
        #[unsafe(method(performKeyEquivalent:))]
        fn command(&self, e: &NSEvent) -> bool {
            let ours = self.ivars().who == Who::Panel && e.r#type() == NSEventType::KeyDown && modifiers(e).mac_cmd;
            if ours {
                self.press(e);
            }
            ours
        }
    }

    unsafe impl NSTextInputClient for View {
        #[unsafe(method(insertText:replacementRange:))]
        fn insert_text(&self, text: &AnyObject, _: NSRange) {
            self.ivars().marked.set(0);
            let text = words(text);
            if !text.is_empty() && !text.chars().any(|c| c.is_control() || ('\u{f700}'..='\u{f8ff}').contains(&c)) {
                self.tell(Told::Text(text));
            }
        }

        #[unsafe(method(doCommandBySelector:))]
        fn do_command(&self, _: Sel) {} // egui has had the key itself

        #[unsafe(method(setMarkedText:selectedRange:replacementRange:))]
        fn set_marked_text(&self, text: &AnyObject, _: NSRange, _: NSRange) {
            self.ivars().marked.set(words(text).encode_utf16().count());
        }

        #[unsafe(method(unmarkText))]
        fn unmark_text(&self) {
            self.ivars().marked.set(0);
        }

        #[unsafe(method(selectedRange))]
        fn selected_range(&self) -> NSRange {
            NSRange { location: self.ivars().marked.get(), length: 0 }
        }

        #[unsafe(method(markedRange))]
        fn marked_range(&self) -> NSRange {
            let length = self.ivars().marked.get();
            NSRange { location: if length == 0 { NOWHERE } else { 0 }, length }
        }

        #[unsafe(method(hasMarkedText))]
        fn has_marked_text(&self) -> bool {
            self.ivars().marked.get() > 0
        }

        #[unsafe(method_id(attributedSubstringForProposedRange:actualRange:))]
        fn substring(&self, _: NSRange, _: NSRangePointer) -> Option<Retained<NSAttributedString>> {
            None
        }

        #[unsafe(method_id(validAttributesForMarkedText))]
        fn attributes(&self) -> Retained<NSArray<NSAttributedStringKey>> {
            NSArray::new()
        }

        /// Where an input method puts its list: under the panel.
        #[unsafe(method(firstRectForCharacterRange:actualRange:))]
        fn first_rect(&self, _: NSRange, _: NSRangePointer) -> NSRect {
            self.window().map_or(NSRect::ZERO, |w| w.frame())
        }

        #[unsafe(method(characterIndexForPoint:))]
        fn character_at(&self, _: NSPoint) -> usize {
            NOWHERE
        }
    }
);

/// A text that comes plain or with attributes.
fn words(text: &AnyObject) -> String {
    if let Some(text) = text.downcast_ref::<NSString>() {
        return text.to_string();
    }
    text.downcast_ref::<NSAttributedString>().map(|t| t.string().to_string()).unwrap_or_default()
}

fn modifiers(e: &NSEvent) -> Modifiers {
    let on = |flag| e.modifierFlags().contains(flag);
    let command = on(NSEventModifierFlags::Command);
    Modifiers { alt: on(NSEventModifierFlags::Option), ctrl: on(NSEventModifierFlags::Control), shift: on(NSEventModifierFlags::Shift), mac_cmd: command, command }
}

/// The key as egui names it: by where it is for the ones without a letter, and for shortcuts in a layout without Latin letters.
fn named(e: &NSEvent) -> Option<egui::Key> {
    use egui::Key::*;
    Some(match e.keyCode() {
        36 | 76 => Enter,
        48 => Tab,
        49 => Space,
        51 => Backspace,
        53 => Escape,
        117 => Delete,
        115 => Home,
        119 => End,
        116 => PageUp,
        121 => PageDown,
        123 => ArrowLeft,
        124 => ArrowRight,
        125 => ArrowDown,
        126 => ArrowUp,
        code => {
            let letter = e.charactersIgnoringModifiers().map(|c| c.to_string().to_ascii_uppercase()).filter(|c| c.is_ascii());
            return letter.and_then(|c| egui::Key::from_name(&c)).or(match code {
                0 => Some(A),
                6 => Some(Z),
                7 => Some(X),
                8 => Some(C),
                9 => Some(V),
                _ => None,
            });
        }
    })
}

/// The height of the first screen: macOS counts from its bottom, this app from its top.
fn top() -> f64 {
    let first = MainThreadMarker::new().and_then(|m| NSScreen::screens(m).firstObject());
    first.map_or(0.0, |s| s.frame().size.height)
}

fn turned(at: Area) -> NSRect {
    NSRect::new(NSPoint::new(at.x as f64, top() - (at.y + at.height) as f64), NSSize::new(at.width as f64, at.height as f64))
}

fn area(r: NSRect) -> Area {
    Area { x: r.origin.x as i32, y: (top() - r.origin.y - r.size.height) as i32, width: r.size.width as i32, height: r.size.height as i32 }
}

impl View {
    fn tell(&self, told: Told) {
        self.ivars().told.borrow_mut().push_back(told);
    }

    fn spot(&self, e: &NSEvent) -> ((f32, f32), (i32, i32)) {
        let at = self.convertPoint_fromView(e.locationInWindow(), None);
        let root = NSEvent::mouseLocation();
        ((at.x as f32, at.y as f32), (root.x.round() as i32, (top() - root.y).round() as i32))
    }

    fn moved(&self, e: &NSEvent) {
        let (at, root) = self.spot(e);
        self.ivars().over.set(Some((at, root)));
        self.tell(Told::Move(self.ivars().who, at, root));
    }

    /// Looks where the pointer is: an app that is not the active one may be told that it came, and then nothing of its way.
    fn follow(&self, window: &Window) {
        let Some(before) = self.ivars().over.get() else { return };
        let (mouse, frame) = (NSEvent::mouseLocation(), window.frame());
        let at = ((mouse.x - frame.origin.x) as f32, (frame.origin.y + frame.size.height - mouse.y) as f32);
        let now = (at, (mouse.x.round() as i32, (top() - mouse.y).round() as i32));
        if (now.0.0 - before.0.0).abs() >= 0.5 || (now.0.1 - before.0.1).abs() >= 0.5 {
            self.ivars().over.set(Some(now));
            self.tell(Told::Move(self.ivars().who, now.0, now.1));
        }
    }

    fn button(&self, e: &NSEvent, button: PointerButton, down: bool) {
        let (at, root) = self.spot(e);
        self.tell(Told::Button { who: self.ivars().who, at, root, button, down, mods: modifiers(e) });
    }

    fn press(&self, e: &NSEvent) {
        let mods = modifiers(e);
        self.tell(Told::Mods(mods));
        if self.ivars().marked.get() > 0 {
            return; // the input method's
        }
        match named(e) {
            Some(egui::Key::C) if mods.command => self.tell(Told::Copy),
            Some(egui::Key::X) if mods.command => self.tell(Told::Cut),
            Some(egui::Key::V) if mods.command => {
                if let Some(text) = NSPasteboard::generalPasteboard().stringForType(&NSString::from_str(TEXT)) {
                    self.tell(Told::Paste(text.to_string().replace("\r\n", "\n")));
                }
            }
            Some(egui::Key::W) if mods.command => self.tell(Told::Close(Who::Panel)),
            Some(egui::Key::Q) if mods.command => self.tell(Told::Close(Who::Figure)),
            Some(key) => self.tell(Told::Key(key, mods)),
            None => {}
        }
    }
}

struct Sheet {
    window: Retained<Window>,
    view: Retained<View>,
    size: (usize, usize), // pixels
    density: f64,
    pixels: Vec<u32>,
}

pub struct Screen {
    main: MainThreadMarker,
    app: Retained<NSApplication>,
    told: Queue,
    figure: Option<Sheet>,
    panel: Option<Sheet>,
    top: bool,
    focused: bool,
    areas: (Instant, Vec<Area>), // when they were looked at, as nothing tells of all changes
    desktops: Desktops,
    begun: Instant,
    key: Option<*mut c_void>, // the shortcut that is taken
    hears: bool, // whether shortcuts are listened for
    _running: File,              // locked as long as the app is there
    _awake: Option<Retained<AnyObject>>,
}

fn running() -> Result<File, Error> {
    std::fs::create_dir_all(folder())?;
    Ok(File::options().read(true).write(true).create(true).truncate(false).open(folder().join("running"))?)
}

/// Sends away the one that is there.
pub fn quit() -> Result<(), Error> {
    let file = running()?;
    if flock(&file, FlockOperation::NonBlockingLockExclusive).is_err() {
        let pid: i32 = std::io::read_to_string(file)?.trim().parse()?;
        // SAFETY: only sends a signal, to the process that holds the lock.
        unsafe { libc::kill(pid, libc::SIGTERM) };
    }
    Ok(())
}

/// Only Linux needs this: here the app has the shortcut itself.
pub fn talk() -> Result<(), Error> {
    Err("choose a shortcut in the LLM tab, under Listening".into())
}

extern "C" fn ended(_: libc::c_int) {
    ENDED.store(true, Relaxed);
}

impl Screen {
    /// Takes these keys in every app, and gives back the ones before.
    pub fn shortcut(&mut self, keys: Option<Shortcut>) -> Result<(), Error> {
        // SAFETY: as Apple's headers have it, on the first thread; the handler lives as long as the program, and the key until it is given back.
        unsafe {
            if let Some(before) = self.key.take() {
                UnregisterEventHotKey(before);
            }
            let Some(keys) = keys else { return Ok(()) };
            let target = GetEventDispatcherTarget();
            if !self.hears {
                let end = InstallEventHandler(target, pressed, 1, &Kind { class: u32::from_be_bytes(*b"keyb"), kind: 5 }, std::ptr::null_mut(), std::ptr::null_mut());
                if end != 0 {
                    return Err(format!("macOS does not give shortcuts to this app ({end}).").into());
                }
                self.hears = true;
            }
            let mods = [(keys.command, 0x100), (keys.shift, 0x200), (keys.alt, 0x800), (keys.ctrl, 0x1000)].into_iter().filter(|m| m.0).map(|m| m.1).sum();
            let mut made = std::ptr::null_mut();
            let end = RegisterEventHotKey(keys.place(), mods, KeyId { signature: u32::from_be_bytes(*b"Nikk"), id: 1 }, target, 0, &mut made);
            if end != 0 {
                return Err(format!("macOS does not give these keys to this app; another one may have them ({end}).").into());
            }
            self.key = Some(made);
        }
        Ok(())
    }

    pub fn open() -> Result<Self, Error> {
        let mut file = running()?;
        flock(&file, FlockOperation::NonBlockingLockExclusive).map_err(|_| "it is running already")?;
        file.set_len(0)?;
        file.rewind()?;
        write!(file, "{}", std::process::id())?;
        // SAFETY: the handler only sets a flag.
        unsafe { libc::signal(libc::SIGTERM, ended as extern "C" fn(libc::c_int) as libc::sighandler_t) };

        let main = MainThreadMarker::new().ok_or("windows need the first thread")?;
        let app = NSApplication::sharedApplication(main);
        app.setActivationPolicy(NSApplicationActivationPolicy::Accessory); // macOS lets no app with a Dock icon over another's full screen
        app.finishLaunching();
        // Or macOS slows it down once nothing of it is in view.
        let awake = AnyClass::get(c"NSProcessInfo").map(|class| {
            let why = NSString::from_str("a figure that moves, and work for the user");
            // SAFETY: the names and types are those of Foundation; the option lets the computer sleep.
            unsafe {
                let info: Retained<AnyObject> = msg_send![class, processInfo];
                msg_send![&*info, beginActivityWithOptions: 0x00EFFFFFu64, reason: &*why]
            }
        });
        let mut screen = Screen { main, app, told: Queue::default(), figure: None, panel: None, top: true, focused: false, areas: (Instant::now(), Vec::new()), desktops: Desktops::default(), begun: Instant::now(), key: None, hears: false, _running: file, _awake: awake };
        screen.areas.1 = screen.areas()?;
        Ok(screen)
    }

    /// Ends a wait, from any thread.
    pub fn wake(&self) -> Wake {
        Arc::new(|| autoreleasepool(|_| {
            let event = NSEvent::otherEventWithType_location_modifierFlags_timestamp_windowNumber_context_subtype_data1_data2(
                NSEventType::ApplicationDefined, NSPoint::ZERO, NSEventModifierFlags::empty(), 0.0, 0, None, 0, 0, 0);
            if let (Some(event), Some(class)) = (event, AnyClass::get(c"NSApplication")) {
                // SAFETY: Apple documents this one method for use from other threads; the application was made before this was handed out.
                unsafe {
                    let app: *mut AnyObject = msg_send![class, sharedApplication];
                    let _: () = msg_send![app, postEvent: &*event, atStart: false];
                }
            }
        }))
    }

    pub fn areas(&self) -> Result<Vec<Area>, Error> {
        Ok(NSScreen::screens(self.main).iter().map(|s| {
            let (whole, free) = (area(s.frame()), area(s.visibleFrame()));
            if self.desktops.full.contains(&whole) { // there is no Dock, whatever macOS says
                return Area { x: whole.x, y: free.y, width: whole.width, height: whole.y + whole.height - free.y };
            }
            free
        }).collect())
    }

    fn screen_at(&self, at: Area) -> Option<Retained<NSScreen>> {
        let (x, y) = (at.x + at.width / 2, at.y + at.height / 2);
        NSScreen::screens(self.main).iter().find(|s| {
            let a = area(s.frame());
            (a.x..a.x + a.width).contains(&x) && (a.y..a.y + a.height).contains(&y)
        })
    }

    /// The height that her size goes by: the same with the Dock and without.
    pub fn tall(&self, at: Area) -> f64 {
        self.screen_at(at).map_or(at.height as f64, |s| s.visibleFrame().size.height)
    }

    /// Looks for apps in full screen, and keeps out of sight while one comes or goes.
    fn look(&mut self) {
        let now = self.begun.elapsed().as_secs_f64() * 1000.0;
        if !self.top || !self.desktops.due(now) {
            return; // not on top, no window of ours gets to a desktop with an app in full screen
        }
        let Some((apps, dock)) = outlines() else { return };
        let views: Vec<_> = NSScreen::screens(self.main).iter().map(|s| area(s.frame())).map(|s| (s, view(s, &apps, &dock))).collect();
        let before = (self.desktops.full.clone(), self.desktops.moving);
        self.desktops.weigh(now, &views);
        if before.1 != self.desktops.moving {
            self.veil();
        }
        if before.0 != self.desktops.full {
            self.areas.1.clear(); // told at once
        }
    }

    fn veil(&self) {
        for sheet in [&self.figure, &self.panel].into_iter().flatten() {
            sheet.window.setAlphaValue(if self.desktops.moving { 0.0 } else { 1.0 });
        }
    }

    /// Pixels in a point there.
    pub fn density(&self, at: Area) -> f64 {
        self.screen_at(at).map_or(2.0, |s| s.backingScaleFactor())
    }

    /// Points are the same size everywhere.
    pub fn zoom(&self, _: Area) -> f64 {
        1.0
    }

    fn sheet(&mut self, who: Who) -> Option<&mut Sheet> {
        if who == Who::Figure { self.figure.as_mut() } else { self.panel.as_mut() }
    }

    pub fn show(&mut self, who: Who, at: Area, density: f64) -> Result<(), Error> {
        let style = NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel;
        let window = Window::alloc(self.main).set_ivars(who);
        // SAFETY: the initializer of NSPanel's own, with its types.
        let window: Retained<Window> = unsafe { msg_send![super(window), initWithContentRect: turned(at), styleMask: style, backing: NSBackingStoreType::Buffered, defer: false] };
        // SAFETY: it is kept in a Retained, so closing it must not release it as well.
        unsafe { window.setReleasedWhenClosed(false) };
        window.setOpaque(false);
        window.setBackgroundColor(Some(&NSColor::clearColor()));
        window.setHasShadow(false);
        window.setHidesOnDeactivate(false);
        window.setAcceptsMouseMovedEvents(true);
        window.setTitle(&NSString::from_str("Mirror Nikki"));

        let view = View::alloc(self.main).set_ivars(Inside { who, told: self.told.clone(), over: Cell::new(None), marked: Cell::new(0) });
        let bounds = NSRect::new(NSPoint::ZERO, NSSize::new(at.width as f64, at.height as f64));
        // SAFETY: the initializer of NSView's own.
        let view: Retained<View> = unsafe { msg_send![super(view), initWithFrame: bounds] };
        view.setWantsLayer(true);
        view.setLayerContentsRedrawPolicy(NSViewLayerContentsRedrawPolicy::Never); // the pictures are ours
        let looks = NSTrackingAreaOptions::MouseEnteredAndExited | NSTrackingAreaOptions::MouseMoved | NSTrackingAreaOptions::ActiveAlways | NSTrackingAreaOptions::InVisibleRect;
        // SAFETY: the owner is the view itself, which goes away together with it.
        let area = unsafe { NSTrackingArea::initWithRect_options_owner_userInfo(NSTrackingArea::alloc(), bounds, looks, Some(&view), None) };
        view.addTrackingArea(&area);
        window.setContentView(Some(&view));
        window.makeFirstResponder(Some(&view));

        let size = ((at.width as f64 * density).round() as usize, (at.height as f64 * density).round() as usize);
        let sheet = Sheet { window, view, size, density, pixels: vec![0; size.0 * size.1] };
        self.level(&sheet);
        if who == Who::Figure {
            sheet.window.orderFrontRegardless();
            self.figure = Some(sheet);
        } else {
            sheet.window.makeKeyAndOrderFront(None);
            self.panel = Some(sheet);
        }
        Ok(())
    }

    fn level(&self, sheet: &Sheet) {
        use NSWindowCollectionBehavior as B;
        sheet.window.setLevel(if self.top { ABOVE } else { 0 });
        sheet.window.setCollectionBehavior(if self.top { B::CanJoinAllSpaces | B::FullScreenAuxiliary | B::Stationary | B::IgnoresCycle } else { B::Managed });
    }

    pub fn hide(&mut self, who: Who) -> Result<(), Error> {
        let sheet = if who == Who::Figure { self.figure.take() } else { self.panel.take() };
        if let Some(sheet) = sheet {
            sheet.window.orderOut(None);
            sheet.window.close();
        }
        Ok(())
    }

    pub fn move_to(&mut self, who: Who, at: Area, density: f64) -> Result<(), Error> {
        if let Some(sheet) = self.sheet(who) {
            let size = ((at.width as f64 * density).round() as usize, (at.height as f64 * density).round() as usize);
            if size != sheet.size {
                sheet.size = size;
                sheet.pixels = vec![0; size.0 * size.1];
            }
            sheet.density = density;
            sheet.window.setFrame_display(turned(at), false);
        }
        Ok(())
    }

    /// What is sent is a copy, so there is nothing to wait for.
    pub fn busy(&self, _: Who) -> bool {
        false
    }

    /// Where to draw, and its size.
    pub fn canvas(&mut self, who: Who) -> (&mut [u32], usize, usize) {
        let sheet = self.sheet(who).expect("a window that is shown");
        (&mut sheet.pixels, sheet.size.0, sheet.size.1)
    }

    /// Shows what was drawn.
    pub fn send(&mut self, who: Who) -> Result<(), Error> {
        let Some(sheet) = self.sheet(who) else { return Ok(()) };
        autoreleasepool(|_| {
            let (w, h) = sheet.size;
            // SAFETY: the same memory as bytes; a u32 has no gaps.
            let bytes = unsafe { std::slice::from_raw_parts(sheet.pixels.as_ptr().cast::<u8>(), sheet.pixels.len() * 4) };
            let data = CFData::from_bytes(bytes);
            let space = CGColorSpace::with_name(Some(&CFString::from_static_str(SRGB)));
            let from = CGDataProvider::with_cf_data(Some(&data));
            // SAFETY: the size, the width of a row and the kind of pixels are those of the data; there is no decode array.
            let image = unsafe { CGImage::new(w, h, 8, 32, w * 4, space.as_deref(), CGBitmapInfo(PREMULTIPLIED_BGRA), from.as_deref(), std::ptr::null(), false, CGColorRenderingIntent::RenderingIntentDefault) };
            let image = image.ok_or("a picture could not be made")?;
            let class = AnyClass::get(c"CATransaction").ok_or("there is no Core Animation")?;
            // SAFETY: the names and types are those of QuartzCore; a layer takes a CGImage as its contents.
            unsafe {
                let layer: Option<Retained<AnyObject>> = msg_send![&*sheet.view, layer];
                let layer = layer.ok_or("the window has no layer")?;
                let _: () = msg_send![class, begin];
                let _: () = msg_send![class, setDisableActions: true]; // or each picture would fade into the next
                let _: () = msg_send![&*layer, setContentsScale: sheet.density];
                let image: *const CGImage = &*image;
                let _: () = msg_send![&*layer, setContents: image.cast::<AnyObject>()];
                let _: () = msg_send![class, commit];
            }
            Ok(())
        })
    }

    /// Keeps her above other windows, or lets her be one of them, with a Dock icon to find her by.
    pub fn pin(&mut self, top: bool) -> Result<(), Error> {
        self.top = top;
        self.desktops = Desktops::default();
        self.veil();
        self.app.setActivationPolicy(if top { NSApplicationActivationPolicy::Accessory } else { NSApplicationActivationPolicy::Regular });
        for sheet in [&self.figure, &self.panel].into_iter().flatten() {
            self.level(sheet);
            sheet.window.orderFrontRegardless();
        }
        Ok(())
    }

    /// Lets clicks through her to what lies behind, or no longer.
    pub fn through(&mut self, on: bool, at: Area, density: f64) -> Result<(), Error> {
        if on {
            if let Some(sheet) = &self.figure {
                sheet.window.setIgnoresMouseEvents(true);
            }
            return Ok(());
        }
        // Once told either way, a window no longer lets clicks through where nothing is drawn: only a new one does.
        let Some(before) = self.figure.take() else { return Ok(()) };
        self.show(Who::Figure, at, density)?;
        if let Some(sheet) = self.figure.as_mut().filter(|s| s.size == before.size) {
            sheet.pixels.copy_from_slice(&before.pixels);
        }
        self.send(Who::Figure)?;
        self.veil();
        before.window.orderOut(None);
        before.window.close();
        Ok(())
    }

    /// Whether it is always known where the pointer is.
    pub fn sure(&self) -> bool {
        true
    }

    /// Where the pointer is on the screen.
    pub fn pointer(&self) -> Result<Option<(i32, i32)>, Error> {
        let at = NSEvent::mouseLocation();
        Ok(Some((at.x.floor() as i32, (top() - at.y).floor() as i32)))
    }

    /// The pointer over the panel.
    pub fn cursor(&mut self, icon: egui::CursorIcon) -> Result<(), Error> {
        match icon {
            egui::CursorIcon::Text => NSCursor::IBeamCursor(),
            egui::CursorIcon::PointingHand => NSCursor::pointingHandCursor(),
            _ => NSCursor::arrowCursor(),
        }.set();
        Ok(())
    }

    pub fn copy(&mut self, text: String) -> Result<(), Error> {
        let board = NSPasteboard::generalPasteboard();
        board.clearContents();
        board.setString_forType(&NSString::from_str(&text), &NSString::from_str(TEXT));
        Ok(())
    }

    fn event(&self, until: &NSDate) -> bool {
        let event = self.app.nextEventMatchingMask_untilDate_inMode_dequeue(NSEventMask::Any, Some(until), &NSString::from_str(USUAL), true);
        if let Some(event) = &event {
            self.app.sendEvent(event);
        }
        event.is_some()
    }

    /// The next thing that happened, if anything did.
    pub fn next(&mut self) -> Result<Option<Told>, Error> {
        if ENDED.load(Relaxed) {
            return Ok(Some(Told::Close(Who::Figure)));
        }
        loop {
            if TALK.swap(false, Relaxed) {
                return Ok(Some(Told::Talk));
            }
            if let Some(told) = self.told.borrow_mut().pop_front() {
                return Ok(Some(told));
            }
            if autoreleasepool(|_| self.event(&NSDate::distantPast())) {
                continue;
            }
            [&self.figure, &self.panel].into_iter().flatten().for_each(|s| s.view.follow(&s.window));
            if !self.told.borrow().is_empty() {
                continue;
            }
            let focused = self.panel.as_ref().is_some_and(|p| p.window.isKeyWindow());
            if focused != self.focused {
                self.focused = focused;
                return Ok(self.panel.is_some().then_some(Told::Focus(focused)));
            }
            autoreleasepool(|_| self.look());
            if self.areas.1.is_empty() || self.areas.0.elapsed() > Duration::from_secs(1) {
                let areas = autoreleasepool(|_| self.areas())?;
                let changed = areas != self.areas.1;
                self.areas = (Instant::now(), areas);
                if changed {
                    return Ok(Some(Told::Screens));
                }
            }
            return Ok(None);
        }
    }

    /// Rests until something happens, or this long.
    pub fn wait(&mut self, wait: Duration) -> Result<(), Error> {
        autoreleasepool(|_| self.event(&NSDate::dateWithTimeIntervalSinceNow(wait.as_secs_f64())));
        Ok(())
    }
}
