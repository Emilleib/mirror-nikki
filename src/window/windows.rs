//! The windows on Windows, with its keyboard and clipboard. Areas are in pixels.
use crate::window::{Told, Who};
use egui::{Modifiers, MouseWheelUnit, PointerButton, vec2};
use mirror_nikki::Error;
use mirror_nikki::system::place::Area;
use mirror_nikki::system::shortcut::Shortcut;
use mirror_nikki::chat::service::Wake;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::ptr::{null, null_mut};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole, GetConsoleWindow};
use windows_sys::Win32::System::DataExchange::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Memory::*;
use windows_sys::Win32::System::Ole::CF_UNICODETEXT;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::Controls::WM_MOUSELEAVE;
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::w;

const CLASS: *const u16 = w!("MirrorNikkiWindow");
const FIGURE: *const u16 = w!("Mirror Nikki"); // by class and title --quit finds it
const PANEL: *const u16 = w!("Mirror Nikki panel");
const LOOK: Duration = Duration::from_millis(500); // between two looks for screens and apps in full screen

thread_local! {
    static TOLD: RefCell<VecDeque<Told>> = const { RefCell::new(VecDeque::new()) };
    static OVER: Cell<Option<Who>> = const { Cell::new(None) }; // where the pointer is
    static HELD: Cell<bool> = const { Cell::new(false) }; // a button is down, and the pointer ours until it is up
    static ICON: Cell<*const u16> = const { Cell::new(IDC_ARROW) }; // the pointer over the panel
    static HALF: Cell<u16> = const { Cell::new(0) }; // the first half of a letter that comes in two
}

fn tell(told: Told) {
    TOLD.with_borrow_mut(|t| t.push_back(told));
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// What is written goes to the terminal it was asked for in; an app without a black window has none of its own.
pub fn terminal() {
    if std::env::args().nth(1).is_some_and(|a| a.starts_with('-') && a != "--with-me") {
        // SAFETY: only joins the terminal of the one that started this, if that has one.
        unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
    }
}

/// Tells why it does not start, unless a terminal has shown it.
pub fn complain(why: &str) {
    if std::env::args().nth(1).is_some_and(|a| a.starts_with('-')) {
        return;
    }
    // SAFETY: both texts live through the call.
    unsafe {
        if GetConsoleWindow().is_null() {
            MessageBoxW(null_mut(), wide(why).as_ptr(), FIGURE, MB_OK | MB_ICONINFORMATION | MB_SETFOREGROUND);
        }
    }
}

fn down(key: VIRTUAL_KEY) -> bool {
    // SAFETY: only asks.
    unsafe { GetKeyState(key as i32) < 0 }
}

fn modifiers() -> Modifiers {
    let third = down(VK_RMENU) && down(VK_CONTROL); // AltGr comes as both, and only chooses a letter
    let ctrl = down(VK_CONTROL) && !third;
    Modifiers { alt: down(VK_MENU) && !third, ctrl, shift: down(VK_SHIFT), mac_cmd: false, command: ctrl }
}

fn named(key: VIRTUAL_KEY) -> Option<egui::Key> {
    use egui::Key::*;
    Some(match key {
        VK_RETURN => Enter,
        VK_BACK => Backspace,
        VK_TAB => Tab,
        VK_ESCAPE => Escape,
        VK_SPACE => Space,
        VK_DELETE => Delete,
        VK_HOME => Home,
        VK_END => End,
        VK_LEFT => ArrowLeft,
        VK_UP => ArrowUp,
        VK_RIGHT => ArrowRight,
        VK_DOWN => ArrowDown,
        VK_PRIOR => PageUp,
        VK_NEXT => PageDown,
        _ => {
            // SAFETY: only asks. A dead key has the highest bit set.
            let letter = unsafe { MapVirtualKeyW(key as u32, MAPVK_VK_TO_CHAR) } & 0x7fff_ffff;
            let letter = char::from_u32(letter).filter(char::is_ascii_graphic)?;
            return egui::Key::from_name(&letter.to_ascii_uppercase().to_string());
        }
    })
}

/// The two halves of a message's number: a place, or a turn of the wheel in the upper.
fn halves(n: isize) -> (i32, i32) {
    (n as u16 as i16 as i32, (n >> 16) as u16 as i16 as i32)
}

unsafe extern "system" fn heard(window: HWND, what: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // SAFETY: Windows calls this with a window of this class, on the thread that made it; the calls get that and values of their own.
    unsafe {
        let who = match GetWindowLongPtrW(window, GWLP_USERDATA) {
            1 => Who::Figure,
            2 => Who::Panel,
            _ => return DefWindowProcW(window, what, w, l), // while it is made
        };
        let spot = || {
            let (x, y) = halves(l);
            let mut root = POINT { x, y };
            ClientToScreen(window, &mut root);
            ((x as f32, y as f32), (root.x, root.y))
        };
        match what {
            WM_MOUSEMOVE => {
                if OVER.get() != Some(who) {
                    OVER.set(Some(who));
                    let mut ask = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: window, dwHoverTime: 0 };
                    TrackMouseEvent(&mut ask);
                }
                let (at, root) = spot();
                tell(Told::Move(who, at, root));
            }
            WM_MOUSELEAVE => {
                if OVER.get() == Some(who) {
                    OVER.set(None);
                }
                tell(Told::Leave(who));
            }
            WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP => {
                let down = matches!(what, WM_LBUTTONDOWN | WM_RBUTTONDOWN);
                let button = if matches!(what, WM_LBUTTONDOWN | WM_LBUTTONUP) { PointerButton::Primary } else { PointerButton::Secondary };
                let (at, root) = spot();
                HELD.set(down); // first, as giving it back tells this window too
                if down {
                    SetCapture(window);
                } else {
                    ReleaseCapture();
                }
                tell(Told::Button { who, at, root, button, down, mods: modifiers() });
            }
            WM_CAPTURECHANGED => {
                if HELD.replace(false) { // something else took the pointer: there will be no more word of the button
                    let mut root = POINT { x: 0, y: 0 };
                    GetCursorPos(&mut root);
                    let mut at = root;
                    ScreenToClient(window, &mut at);
                    tell(Told::Button { who, at: (at.x as f32, at.y as f32), root: (root.x, root.y), button: PointerButton::Primary, down: false, mods: modifiers() });
                }
            }
            WM_MOUSEACTIVATE if who == Who::Figure => return MA_NOACTIVATE as LRESULT, // a click on her never takes the keyboard away
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL if who == Who::Panel => {
                let turn = halves(w as isize).1 as f32 / WHEEL_DELTA as f32;
                tell(Told::Wheel(MouseWheelUnit::Line, if what == WM_MOUSEWHEEL { vec2(0.0, turn) } else { vec2(-turn, 0.0) }, modifiers()));
            }
            WM_SETCURSOR if halves(l).0 == HTCLIENT as i32 => {
                SetCursor(LoadCursorW(null_mut(), if who == Who::Panel { ICON.get() } else { IDC_ARROW }));
                return 1;
            }
            WM_KEYDOWN | WM_SYSKEYDOWN if who == Who::Panel => {
                let mods = modifiers();
                tell(Told::Mods(mods));
                match named(w as VIRTUAL_KEY) {
                    Some(egui::Key::C) if mods.ctrl => tell(Told::Copy),
                    Some(egui::Key::X) if mods.ctrl => tell(Told::Cut),
                    Some(egui::Key::V) if mods.ctrl => if let Some(text) = pasted(window) {
                        tell(Told::Paste(text));
                    },
                    Some(key) => tell(Told::Key(key, mods)),
                    None => {}
                }
                if what == WM_SYSKEYDOWN {
                    return DefWindowProcW(window, what, w, l); // Alt+F4 and such
                }
            }
            WM_KEYUP | WM_SYSKEYUP if who == Who::Panel => tell(Told::Mods(modifiers())),
            WM_CHAR if who == Who::Panel => {
                let unit = w as u16;
                if (0xd800..0xdc00).contains(&unit) {
                    HALF.set(unit);
                } else if let [Ok(letter)] = char::decode_utf16([HALF.replace(0), unit].into_iter().filter(|u| *u != 0)).collect::<Vec<_>>()[..] && !letter.is_control() {
                    tell(Told::Text(letter.into()));
                }
            }
            WM_SYSCHAR => {} // else it would beep
            WM_SETFOCUS | WM_KILLFOCUS if who == Who::Panel => tell(Told::Focus(what == WM_SETFOCUS)),
            WM_HOTKEY => tell(Told::Talk),
            WM_DISPLAYCHANGE | WM_DPICHANGED => tell(Told::Screens),
            WM_CLOSE => tell(Told::Close(who)),
            WM_ENDSESSION if w != 0 => tell(Told::Close(Who::Figure)),
            _ => return DefWindowProcW(window, what, w, l),
        }
        0
    }
}

/// The clipboard, which another program may be holding for a moment.
fn clipboard<T>(window: HWND, work: impl FnOnce() -> T) -> Option<T> {
    for _ in 0..10 {
        // SAFETY: a window of ours; it is closed again on the same thread.
        unsafe {
            if OpenClipboard(window) != 0 {
                let done = work();
                CloseClipboard();
                return Some(done);
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    None
}

fn pasted(window: HWND) -> Option<String> {
    clipboard(window, || {
        // SAFETY: the clipboard is open, so the memory stays; it is read no further than it is long.
        unsafe {
            let held = GetClipboardData(CF_UNICODETEXT as u32);
            let from = if held.is_null() { null_mut() } else { GlobalLock(held) };
            if from.is_null() {
                return None;
            }
            let units = std::slice::from_raw_parts(from.cast::<u16>(), GlobalSize(held) / 2);
            let text = String::from_utf16_lossy(units.split(|u| *u == 0).next().unwrap_or_default());
            GlobalUnlock(held);
            Some(text.replace("\r\n", "\n"))
        }
    })?
}

/// Pixels in memory that Windows can put into a window.
struct Picture {
    context: HDC,
    bitmap: HBITMAP,
    before: HGDIOBJ,
    pixels: *mut u32,
    size: (i32, i32),
}

impl Picture {
    fn new(size: (i32, i32)) -> Result<Self, Error> {
        // SAFETY: the head describes 32 bits a pixel, from the top; the memory belongs to the bitmap and lives as long.
        unsafe {
            let mut head: BITMAPINFO = std::mem::zeroed();
            head.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: size.0, biHeight: -size.1, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB, ..head.bmiHeader };
            let context = CreateCompatibleDC(null_mut());
            let mut pixels = null_mut();
            let bitmap = CreateDIBSection(context, &head, DIB_RGB_COLORS, &mut pixels, null_mut(), 0);
            if context.is_null() || bitmap.is_null() || pixels.is_null() {
                DeleteDC(context);
                return Err("a picture could not be made".into());
            }
            Ok(Picture { context, bitmap, before: SelectObject(context, bitmap), pixels: pixels.cast(), size })
        }
    }
}

impl Drop for Picture {
    fn drop(&mut self) {
        // SAFETY: made in new() and given up only here.
        unsafe {
            SelectObject(self.context, self.before);
            DeleteObject(self.bitmap);
            DeleteDC(self.context);
        }
    }
}

struct Sheet {
    window: HWND,
    at: Area,
    pixels: Vec<u32>,
    picture: Picture,
}

pub struct Screen {
    bell: Arc<Bell>,
    figure: Option<Sheet>,
    panel: Option<Sheet>,
    top: bool,
    looked: Instant,
    areas: Vec<Area>,
    full: Vec<Area>, // screens with an app in full screen
    _one: HANDLE, // there as long as the app is
}

struct Bell(HANDLE);

// SAFETY: an event may be set from any thread, and it is never closed.
unsafe impl Send for Bell {}
unsafe impl Sync for Bell {}

fn there() -> HWND {
    // SAFETY: both texts are constants.
    unsafe { FindWindowW(CLASS, FIGURE) }
}

/// Sends away the one that is there.
pub fn quit() -> Result<(), Error> {
    let window = there();
    if !window.is_null() {
        // SAFETY: only sends a word; the window is one of this app's.
        unsafe { PostMessageW(window, WM_CLOSE, 0, 0) };
    }
    Ok(())
}

/// Only Linux needs this: here the app has the shortcut itself.
pub fn talk() -> Result<(), Error> {
    Err("choose a shortcut in the LLM tab, under Listening".into())
}

fn area(r: RECT) -> Area {
    Area { x: r.left, y: r.top, width: r.right - r.left, height: r.bottom - r.top }
}

/// Every screen: all of it, and what the taskbar leaves free.
fn screens() -> Vec<(Area, Area)> {
    unsafe extern "system" fn each(monitor: HMONITOR, _: HDC, _: *mut RECT, all: LPARAM) -> i32 {
        // SAFETY: `all` is the list below, which lives through the call.
        unsafe {
            let mut about = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..std::mem::zeroed() };
            if GetMonitorInfoW(monitor, &mut about) != 0 {
                (*(all as *mut Vec<(Area, Area)>)).push((area(about.rcMonitor), area(about.rcWork)));
            }
        }
        1
    }
    let mut all: Vec<(Area, Area)> = Vec::new();
    // SAFETY: each() gets the list, and only until this returns.
    unsafe { EnumDisplayMonitors(null_mut(), null(), Some(each), &raw mut all as LPARAM) };
    all
}

/// The screens that the app in front covers with the taskbar: a film, a game. None if one of ours is in front, which tells nothing.
fn covered(screens: &[(Area, Area)]) -> Option<Vec<Area>> {
    // SAFETY: only asks about a window, which may be gone meanwhile: then the calls fail.
    let front = unsafe {
        let window = GetForegroundWindow();
        let mut owner = 0;
        GetWindowThreadProcessId(window, &mut owner);
        if owner == GetCurrentProcessId() {
            return None;
        }
        let mut name = [0u16; 32];
        let long = GetClassNameW(window, name.as_mut_ptr(), name.len() as i32).max(0) as usize;
        let mut at = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        let desktop = matches!(String::from_utf16_lossy(&name[..long]).as_str(), "Progman" | "WorkerW" | "#32769");
        if window.is_null() || desktop || GetWindowRect(window, &mut at) == 0 { return Some(Vec::new()) }
        at
    };
    let covers = |s: &Area| front.left <= s.x && front.top <= s.y && front.right >= s.x + s.width && front.bottom >= s.y + s.height;
    Some(screens.iter().map(|s| s.0).filter(covers).collect())
}

impl Screen {
    pub fn open() -> Result<Self, Error> {
        // SAFETY: plain calls with constants, and values of this function's own.
        unsafe {
            let one = CreateMutexW(null(), 0, w!("Local\\MirrorNikki"));
            if one.is_null() || GetLastError() == ERROR_ALREADY_EXISTS {
                return Err("it is running already".into());
            }
            SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let me = GetModuleHandleW(null());
            let class = WNDCLASSEXW { cbSize: size_of::<WNDCLASSEXW>() as u32, lpfnWndProc: Some(heard), hInstance: me, lpszClassName: CLASS, hIcon: LoadIconW(me, 1 as *const u16), ..std::mem::zeroed() };
            if RegisterClassExW(&class) == 0 {
                return Err(std::io::Error::last_os_error().into());
            }
            let bell = CreateEventW(null(), 0, 0, null());
            if bell.is_null() {
                return Err(std::io::Error::last_os_error().into());
            }
            let mut screen = Screen { bell: Arc::new(Bell(bell)), figure: None, panel: None, top: true, looked: Instant::now(), areas: Vec::new(), full: Vec::new(), _one: one };
            screen.areas = screen.areas()?;
            Ok(screen)
        }
    }

    /// Ends a wait, from any thread.
    pub fn wake(&self) -> Wake {
        let bell = self.bell.clone();
        // SAFETY: the event is never closed.
        Arc::new(move || { unsafe { SetEvent(bell.0) }; })
    }

    pub fn areas(&self) -> Result<Vec<Area>, Error> {
        let all: Vec<Area> = screens().into_iter().map(|(whole, free)| if self.full.contains(&whole) { whole } else { free }).collect();
        if all.is_empty() { Err("there is no screen".into()) } else { Ok(all) }
    }

    fn monitor(at: Area) -> HMONITOR {
        // SAFETY: only asks; there is always a nearest.
        unsafe { MonitorFromPoint(POINT { x: at.x + at.width / 2, y: at.y + at.height / 2 }, MONITOR_DEFAULTTONEAREST) }
    }

    /// The height that her size goes by: the same with the taskbar and without.
    pub fn tall(&self, at: Area) -> f64 {
        screens().iter().find(|(whole, _)| mirror_nikki::system::place::overlap(*whole, at).is_some()).map_or(at.height, |s| s.1.height) as f64
    }

    /// Pixels in one unit of an area: here areas are in pixels.
    pub fn density(&self, _: Area) -> f64 {
        1.0
    }

    /// How large the panel is, in units for each of its points: as the user has set it for that screen.
    pub fn zoom(&self, at: Area) -> f64 {
        let (mut x, mut y) = (96, 96);
        // SAFETY: writes both numbers.
        unsafe { GetDpiForMonitor(Self::monitor(at), MDT_EFFECTIVE_DPI, &mut x, &mut y) };
        (x as f64 / 96.0).clamp(1.0, 5.0)
    }

    fn sheet(&mut self, who: Who) -> Option<&mut Sheet> {
        if who == Who::Figure { self.figure.as_mut() } else { self.panel.as_mut() }
    }

    /// How a window is listed: not at all while it stays on top, else the figure is, to be found by.
    fn listed(&self, who: Who) -> WINDOW_EX_STYLE {
        WS_EX_LAYERED | match (who, self.top) {
            (Who::Figure, true) => WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            (Who::Figure, false) => WS_EX_APPWINDOW,
            (Who::Panel, _) => WS_EX_TOOLWINDOW,
        }
    }

    pub fn show(&mut self, who: Who, at: Area, _density: f64) -> Result<(), Error> {
        let picture = Picture::new((at.width, at.height))?;
        let owner = self.figure.as_ref().map_or(null_mut(), |f| f.window); // the panel stays above her and goes with her
        let looks = self.listed(who) | if self.top { WS_EX_TOPMOST } else { 0 };
        // SAFETY: the class was registered with heard(), which leaves the window alone until its number is set.
        let window = unsafe {
            let title = if who == Who::Figure { FIGURE } else { PANEL };
            let window = CreateWindowExW(looks, CLASS, title, WS_POPUP, at.x, at.y, at.width, at.height, owner, null_mut(), GetModuleHandleW(null()), null());
            if window.is_null() {
                return Err(std::io::Error::last_os_error().into());
            }
            SetWindowLongPtrW(window, GWLP_USERDATA, if who == Who::Figure { 1 } else { 2 });
            window
        };
        let sheet = Sheet { window, at, pixels: vec![0; at.width as usize * at.height as usize], picture };
        if who == Who::Figure {
            self.figure = Some(sheet);
        } else {
            self.panel = Some(sheet);
        }
        self.send(who)?;
        // SAFETY: a window of ours.
        unsafe {
            if who == Who::Figure {
                ShowWindow(window, SW_SHOWNOACTIVATE);
            } else {
                ShowWindow(window, SW_SHOW);
                SetForegroundWindow(window);
            }
        }
        Ok(())
    }

    pub fn hide(&mut self, who: Who) -> Result<(), Error> {
        let sheet = if who == Who::Figure { self.figure.take() } else { self.panel.take() };
        if let Some(sheet) = sheet {
            if OVER.get() == Some(who) {
                OVER.set(None);
            }
            HELD.set(false);
            // SAFETY: a window of ours, on the thread that made it.
            unsafe { DestroyWindow(sheet.window) };
        }
        Ok(())
    }

    pub fn move_to(&mut self, who: Who, at: Area, _density: f64) -> Result<(), Error> {
        let Some(sheet) = self.sheet(who) else { return Ok(()) };
        let same = (at.width, at.height) == sheet.picture.size;
        sheet.at = at;
        if same {
            // SAFETY: a window of ours.
            unsafe { SetWindowPos(sheet.window, null_mut(), at.x, at.y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER) };
        } else { // place and size change together with the picture, in send()
            sheet.picture = Picture::new((at.width, at.height))?;
            sheet.pixels = vec![0; at.width as usize * at.height as usize];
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
        (&mut sheet.pixels, sheet.at.width as usize, sheet.at.height as usize)
    }

    /// Shows what was drawn. Where nothing is, the pointer goes through to what lies behind her; but once it is over her
    /// that ends, or her buttons could not be reached.
    pub fn send(&mut self, who: Who) -> Result<(), Error> {
        let Some(sheet) = self.sheet(who) else { return Ok(()) };
        // SAFETY: the bitmap has as many pixels as the list, and both are ours. GdiFlush ends what is still read of it.
        unsafe {
            GdiFlush();
            let to = std::slice::from_raw_parts_mut(sheet.picture.pixels, sheet.pixels.len());
            if who == Who::Figure && OVER.get() == Some(Who::Figure) {
                to.iter_mut().zip(&sheet.pixels).for_each(|(to, from)| *to = if *from >> 24 == 0 { 1 << 24 } else { *from });
            } else {
                to.copy_from_slice(&sheet.pixels);
            }
            let (place, size, from) = (POINT { x: sheet.at.x, y: sheet.at.y }, SIZE { cx: sheet.at.width, cy: sheet.at.height }, POINT { x: 0, y: 0 });
            let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
            if UpdateLayeredWindow(sheet.window, null_mut(), &place, &size, sheet.picture.context, &from, 0, &blend, ULW_ALPHA) == 0 {
                let err = std::io::Error::last_os_error();
                eprintln!("mirror-nikki: a picture was not shown: {err}"); // as while the screen is locked
            }
        }
        Ok(())
    }

    /// Keeps her above other windows, or lets her be one of them, in the taskbar to find her by.
    pub fn pin(&mut self, top: bool) -> Result<(), Error> {
        self.top = top;
        let still = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
        for (who, sheet) in [(Who::Figure, &self.figure), (Who::Panel, &self.panel)] {
            let Some(sheet) = sheet else { continue };
            // SAFETY: a window of ours. The taskbar looks at the style only when a window appears.
            unsafe {
                if who == Who::Figure {
                    ShowWindow(sheet.window, SW_HIDE);
                    SetWindowLongPtrW(sheet.window, GWL_EXSTYLE, self.listed(who) as isize);
                    ShowWindow(sheet.window, SW_SHOWNOACTIVATE);
                }
                SetWindowPos(sheet.window, if top { HWND_TOPMOST } else { HWND_NOTOPMOST }, 0, 0, 0, 0, still);
            }
        }
        Ok(())
    }

    /// Lets clicks through her to what lies behind, or no longer.
    pub fn through(&mut self, on: bool, _: Area, _density: f64) -> Result<(), Error> {
        let looks = self.listed(Who::Figure) | if self.top { WS_EX_TOPMOST } else { 0 } | if on { WS_EX_TRANSPARENT } else { 0 };
        if let Some(sheet) = &self.figure {
            // SAFETY: a window of ours.
            unsafe { SetWindowLongPtrW(sheet.window, GWL_EXSTYLE, looks as isize) };
            if OVER.get() == Some(Who::Figure) {
                OVER.set(None);
            }
        }
        Ok(())
    }

    /// Whether it is always known where the pointer is.
    pub fn sure(&self) -> bool {
        true
    }

    /// Where the pointer is on the screen. Windows does not say while the screen is locked.
    pub fn pointer(&self) -> Result<Option<(i32, i32)>, Error> {
        let mut at = POINT { x: 0, y: 0 };
        // SAFETY: writes the place.
        let known = unsafe { GetCursorPos(&mut at) } != 0;
        Ok(known.then_some((at.x, at.y)))
    }

    /// The pointer over the panel.
    pub fn cursor(&mut self, icon: egui::CursorIcon) -> Result<(), Error> {
        ICON.set(match icon {
            egui::CursorIcon::Text => IDC_IBEAM,
            egui::CursorIcon::PointingHand => IDC_HAND,
            _ => IDC_ARROW,
        });
        if OVER.get() == Some(Who::Panel) {
            // SAFETY: one of the system's own pointers.
            unsafe { SetCursor(LoadCursorW(null_mut(), ICON.get())) };
        }
        Ok(())
    }

    pub fn copy(&mut self, text: String) -> Result<(), Error> {
        let Some(sheet) = &self.panel else { return Ok(()) };
        let text = wide(&text.replace("\r\n", "\n").replace('\n', "\r\n"));
        clipboard(sheet.window, || {
            // SAFETY: the memory is as long as the text, and the clipboard's once it has taken it.
            unsafe {
                let held = GlobalAlloc(GMEM_MOVEABLE, text.len() * 2);
                let to = if held.is_null() { null_mut() } else { GlobalLock(held) };
                if to.is_null() {
                    return;
                }
                std::ptr::copy_nonoverlapping(text.as_ptr(), to.cast(), text.len());
                GlobalUnlock(held);
                EmptyClipboard();
                if SetClipboardData(CF_UNICODETEXT as u32, held).is_null() {
                    GlobalFree(held);
                }
            }
        });
        Ok(())
    }

    /// Takes these keys in every app, and gives back the ones before.
    pub fn shortcut(&mut self, keys: Option<Shortcut>) -> Result<(), Error> {
        let window = there();
        // SAFETY: the figure's window is this thread's, and lives as long as the program.
        unsafe {
            UnregisterHotKey(window, 1);
            let Some(keys) = keys else { return Ok(()) };
            let mods = [(keys.alt, MOD_ALT), (keys.ctrl, MOD_CONTROL), (keys.shift, MOD_SHIFT), (keys.command, MOD_WIN)].into_iter().filter(|m| m.0).fold(MOD_NOREPEAT, |all, m| all | m.1);
            if RegisterHotKey(window, 1, mods, keys.key as u32) == 0 {
                return Err("Windows does not give these keys to this app; another one may have them.".into());
            }
        }
        Ok(())
    }

    /// The next thing that happened, if anything did.
    pub fn next(&mut self) -> Result<Option<Told>, Error> {
        loop {
            if let Some(told) = TOLD.with_borrow_mut(VecDeque::pop_front) {
                return Ok(Some(told));
            }
            // SAFETY: the message is written before it is read; heard() is called from in here.
            unsafe {
                let mut message: MSG = std::mem::zeroed();
                if PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
                    if message.message == WM_QUIT {
                        return Ok(Some(Told::Close(Who::Figure)));
                    }
                    TranslateMessage(&message);
                    DispatchMessageW(&message);
                    continue;
                }
            }
            if !TOLD.with_borrow(VecDeque::is_empty) {
                continue; // told without a message, as a sent one is
            }
            if self.looked.elapsed() > LOOK {
                self.looked = Instant::now();
                let screens = screens();
                if screens.is_empty() {
                    return Ok(None); // between two screens, or while it is locked
                }
                if let Some(full) = covered(&screens) {
                    self.full = full;
                }
                let areas = self.areas()?;
                if areas != self.areas {
                    self.areas = areas;
                    return Ok(Some(Told::Screens));
                }
            }
            return Ok(None);
        }
    }

    /// Rests until something happens, or this long.
    pub fn wait(&mut self, wait: Duration) -> Result<(), Error> {
        let most = wait.as_micros().div_ceil(1000).min(LOOK.as_millis()) as u32;
        // SAFETY: the event is ours and never closed.
        unsafe { MsgWaitForMultipleObjectsEx(1, &self.bell.0, most, QS_ALLINPUT, MWMO_INPUTAVAILABLE) };
        Ok(())
    }
}
