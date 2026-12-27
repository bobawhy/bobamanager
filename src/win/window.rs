//! The window: its own title bar, input, and frames only while something moves.

use super::names;
use super::sampler::machine;
use super::settings::Settings;
use super::worker::{effort, News, Worker, NEWS};
use super::{api, last_words, wide};
use crate::app::{COMPACT, App, Cmd, Hit, Key, Temp, RATES};
use crate::frame::Painter;
use crate::gfx::TextEngine;
use crate::hash::Map;
use crate::theme::THEMES;
use crate::ui;
use std::cell::RefCell;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::*;
use windows_sys::Win32::System::Power::{RegisterPowerSettingNotification, POWERBROADCAST_SETTING};
use windows_sys::Win32::UI::Accessibility::{SetWinEventHook, HWINEVENTHOOK};
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const CLASS: &str = "bobamanager.main";
const SITE: &str = "https://pawnio.eu/";
/// Another copy was started and would rather have this one come forward.
const SHOW: u32 = WM_APP + 2;
const HERE: LRESULT = 0x626F_6261;
/// Keeps things moving while Windows runs its own loop, as during a drag.
const PULSE: usize = 1;
/// Goes off when readings stop coming.
const STUCK: usize = 2;
/// How long the first reading may take, also after a rest.
const WAKE_MS: u32 = 8000;
const ON_TOP: usize = 0x1000;
/// GUID_SESSION_DISPLAY_STATUS: the monitor, or the remote end's.
const DISPLAY_STATE: GUID = GUID::from_u128(0x2b84c20e_ad23_4ddf_93db_05ffbd7efca5);

struct State {
    app: App,
    painter: Painter,
    worker: Worker,
    hwnd: HWND,
    scale: f32,
    size: (i32, i32),
    /// Something changed that the window doesn't show yet.
    dirty: bool,
    /// Pixels that changed in the last frame.
    painted: i64,
    shown: bool,
    /// The monitor is on.
    lit: bool,
    /// Refreshes a second of the fastest one.
    hz: f64,
    /// Programs whose name and icon were asked for: when, and how often. Zero
    /// times means just the name.
    asked: Map<u32, (u64, u8)>,
    /// The open programs that the worker knows about.
    open: Vec<u32>,
    /// Where the pointer last was on the screen.
    cursor: u32,
    tracking: bool,
    nc_tracking: bool,
    /// Wheel movement that hasn't added up to a row yet, and rows per notch,
    /// where the largest number means a screenful.
    wheel: (i32, u32),
    /// Being put where it was last time.
    placing: bool,
    /// Open the temperature setup unless the first reading makes it needless.
    setup: bool,
    settings: Settings,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

/// Runs `f` on the state. Returns `None` if Windows called back in while the
/// state was already in use, and the caller then falls through to the default.
fn with<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    STATE.with(|s| {
        let mut s = s.try_borrow_mut().ok()?;
        let s = s.as_mut()?;
        s.app.motion.now = clock();
        Some(f(s))
    })
}

/// Same, for anything that changes what the window should show.
fn change<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    with(|s| {
        s.dirty = true;
        f(s)
    })
}

/// Milliseconds with enough precision to pace animation.
fn clock() -> f64 {
    use windows_sys::Win32::System::Performance::*;
    let (mut t, mut f) = (0, 1);
    unsafe {
        QueryPerformanceCounter(&mut t);
        QueryPerformanceFrequency(&mut f);
    }
    t as f64 * 1000.0 / f as f64
}

fn now() -> u64 {
    clock() as u64
}

impl State {
    fn logical(&self, lp: LPARAM) -> (f32, f32) {
        ((lp & 0xFFFF) as i16 as f32 / self.scale, ((lp >> 16) & 0xFFFF) as i16 as f32 / self.scale)
    }

    /// Whether a frame is due, and if so whether the user is waiting on it.
    fn wants_frame(&self) -> Option<bool> {
        let m = &self.app.motion;
        (self.shown && self.lit && (self.dirty || m.busy())).then_some(self.dirty || m.lively)
    }

    /// Paints what changed, or `all`, straight to the window.
    fn draw(&mut self, dc: HDC, all: bool) {
        if !self.shown || self.size.0 <= 0 || self.size.1 <= 0 {
            return;
        }
        let mut bi: BITMAPINFO = unsafe { zeroed() };
        bi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        self.dirty = false;
        self.painted = self.painter.frame(&mut self.app, clock(), self.size, self.scale, all, |a, px| {
            bi.bmiHeader.biWidth = a.w();
            bi.bmiHeader.biHeight = -a.h();
            let (w, h) = (a.w() as u32, a.h() as u32);
            unsafe { SetDIBitsToDevice(dc, a.x0, a.y0, w, h, 0, 0, 0, h, px.as_ptr().cast(), &bi, DIB_RGB_COLORS) };
        });
        // Buttons may have come and gone under a pointer that didn't move.
        self.dirty |= self.app.rehover();
        self.look_up();
        if self.open != self.app.open {
            self.open = self.app.open.clone();
            self.worker.open(self.open.clone());
        }
    }

    fn step(&mut self, all: bool) {
        unsafe {
            let dc = GetDC(self.hwnd);
            self.draw(dc, all);
            ReleaseDC(self.hwnd, dc);
        }
    }

    /// Asks for names and icons of rows that are on screen for the first time.
    fn look_up(&mut self) {
        let a = &self.app;
        let want: Vec<u32> = a
            .rows
            .iter()
            .skip(a.scroll)
            .take(a.visible + 1)
            .filter(|t| t.of.is_none())
            .map(|t| t.id)
            .filter(|id| match self.asked.get(id) {
                None | Some((_, 0)) => true,
                // A file can be busy, say because it's being updated.
                Some((at, times)) => matches!(a.icons.get(id), Some(None)) && *times < 3 && now() > at + 20_000,
            })
            .collect();
        if !want.is_empty() {
            for id in &want {
                let times = self.asked.get(id).map_or(1, |a| a.1 + 1);
                self.asked.insert(*id, (now(), times));
            }
            self.worker.look_up(&want, self.icon_size());
        }
    }

    /// Asks for all names, since any of them may be the one that's being typed.
    fn look_up_names(&mut self) {
        let want: Vec<u32> = self.app.rows.iter().filter(|t| t.of.is_none()).map(|t| t.id).filter(|id| !self.asked.contains_key(id)).collect();
        if !want.is_empty() {
            self.asked.extend(want.iter().map(|&id| (id, (now(), 0))));
            self.worker.look_up(&want, 0);
        }
    }

    fn icon_size(&self) -> u32 {
        (20.0 * self.scale).round() as u32
    }

    fn set_scale(&mut self, dpi: u32) {
        self.scale = dpi.max(96) as f32 / 96.0;
        self.app.icons.clear();
        self.asked.clear();
    }

    /// Picks up whatever the worker has ready. Returns a report to copy.
    fn news(&mut self) -> Option<String> {
        let mut report = None;
        for n in self.worker.news() {
            match n {
                News::Vitals(at, v) => self.app.record(v, at),
                News::Sample(s, gpu) => {
                    let temp = s.vitals.cpu_temp;
                    self.app.machine.gpu = gpu;
                    self.app.ctrl = self.app.active && unsafe { GetAsyncKeyState(VK_CONTROL as i32) } < 0;
                    self.app.update(s, now());
                    if std::mem::take(&mut self.setup) && !matches!(temp, Temp::Read(_)) {
                        self.app.sheet = true;
                    }
                    self.dirty = true;
                }
                News::Name { id, name, icon } => {
                    // Asked for before the window moved to a sharper screen.
                    if icon.as_ref().is_some_and(|i| i.size != self.icon_size()) {
                        self.asked.remove(&id);
                        continue;
                    }
                    self.app.set_name(id, name.into(), icon, now());
                    self.dirty = true;
                }
                News::Ended(id, r) => {
                    self.app.end_finished(id, r, now());
                    self.dirty = true;
                }
                News::Words(w) => {
                    self.app.words = w.into_iter().collect();
                    self.dirty = true;
                }
                News::Lost(id) => {
                    if let Some(name) = self.app.task(Some(id)).map(|t| t.title()) {
                        self.app.say(format!("The file of {name} isn't there anymore."), now());
                        self.dirty = true;
                    }
                }
                News::Report(r) => report = Some(r),
            }
        }
        report
    }

    fn settings(&mut self) -> Settings {
        let a = &self.app;
        (self.settings.sort, self.settings.rate, self.settings.theme) = (a.sort, a.rate, a.theme);
        self.settings.clone()
    }
}

fn save(hwnd: HWND) {
    let Some(mut s) = with(|s| s.settings()) else { return };
    let mut p: WINDOWPLACEMENT = unsafe { zeroed() };
    p.length = size_of::<WINDOWPLACEMENT>() as u32;
    if unsafe { GetWindowPlacement(hwnd, &mut p) } != 0 {
        let r = p.rcNormalPosition;
        s.place = Some([r.left, r.top, r.right, r.bottom]);
        s.maximized = p.showCmd == SW_SHOWMAXIMIZED as u32
            || (p.showCmd == SW_SHOWMINIMIZED as u32 && p.flags & WPF_RESTORETOMAXIMIZED != 0);
    }
    s.save();
}

/// Brings the window to its compact size, around the middle of where it was.
fn compact(hwnd: HWND) {
    unsafe {
        if IsZoomed(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        }
        let dpi = GetDpiForWindow(hwnd).max(96);
        let k = dpi as f32 / 96.0;
        let (w, h) = ((COMPACT.0 * k) as i32 + 2 * frame(dpi), (COMPACT.1 * k) as i32 + frame(dpi));
        let mut r: RECT = zeroed();
        GetWindowRect(hwnd, &mut r);
        let room = monitor(hwnd).rcWork;
        let (w, h) = (w.min(room.right - room.left), h.min(room.bottom - room.top));
        let x = ((r.left + r.right - w) / 2).clamp(room.left, room.right - w);
        let y = ((r.top + r.bottom - h) / 2).clamp(room.top, room.bottom - h);
        SetWindowPos(hwnd, null_mut(), x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
    }
}

/// Matches the parts Windows draws, the outer border and shadow, to the theme.
fn dress(hwnd: HWND) {
    const DARK: u32 = 20;
    const BORDER: u32 = 34;
    let (Some(i), Some(set)) = (with(|s| s.app.theme), api::dwm().set) else { return };
    let t = &THEMES[i];
    api::menus(!t.light);
    let line = t.pal.edge;
    let border = (line.2 as u32) << 16 | (line.1 as u32) << 8 | line.0 as u32;
    for (attr, v) in [(DARK, !t.light as u32), (BORDER, border)] {
        unsafe { set(hwnd, attr, (&v as *const u32).cast(), 4) };
    }
}

/// How often the fastest monitor redraws, which is what Windows goes by.
fn refresh_rate() -> f64 {
    let mut best = 0;
    unsafe {
        for i in 0..16 {
            let mut d: DISPLAY_DEVICEW = zeroed();
            d.cb = size_of::<DISPLAY_DEVICEW>() as u32;
            if EnumDisplayDevicesW(null(), i, &mut d, 0) == 0 {
                break;
            }
            let mut m: DEVMODEW = zeroed();
            m.dmSize = size_of::<DEVMODEW>() as u16;
            if d.StateFlags & DISPLAY_DEVICE_ATTACHED_TO_DESKTOP != 0 && EnumDisplaySettingsW(d.DeviceName.as_ptr(), ENUM_CURRENT_SETTINGS, &mut m) != 0 {
                best = best.max(m.dmDisplayFrequency);
            }
        }
    }
    // 0 and 1 mean that the driver won't say.
    if best > 1 { best as f64 } else { 60.0 }
}

/// Waits until it's time for the next frame. What the user does shows at up to
/// 144 frames a second. New readings ease in at about 60, since nobody can
/// tell, and at half that when the window is so large that each frame is real
/// work.
fn next_frame(last: &mut f64, hz: f64, lively: bool, heavy: bool) {
    let want = if lively { 7.0 } else if heavy { 33.3 } else { 16.7 };
    // Counted in refreshes. Going by the clock, one that comes a touch early
    // would be let through, and motion would stutter.
    for _ in 0..(want * hz / 1000.0).round().max(1.0) as u32 {
        // After a pause the first frame goes out at once.
        if clock() - *last >= 40.0 || !api::dwm().flush.is_some_and(|f| unsafe { f() } >= 0) {
            break;
        }
    }
    let since = clock() - *last;
    if since < 400.0 / hz {
        // There was no compositor to wait for, so pace it here.
        let rest = (want.max(8.0) - since).max(0.0);
        std::thread::sleep(std::time::Duration::from_micros((rest * 1000.0) as u64));
    }
    *last = clock();
}

fn copy_text(hwnd: HWND, s: &str) -> bool {
    use windows_sys::Win32::System::DataExchange::*;
    use windows_sys::Win32::System::Memory::*;
    const UNICODE: u32 = 13;
    let w = wide(&s.replace('\n', "\r\n"));
    unsafe {
        if OpenClipboard(hwnd) == 0 {
            return false;
        }
        EmptyClipboard();
        let m = GlobalAlloc(GMEM_MOVEABLE, w.len() * 2);
        let p = if m.is_null() { null_mut() } else { GlobalLock(m) as *mut u16 };
        let ok = !p.is_null() && {
            std::ptr::copy_nonoverlapping(w.as_ptr(), p, w.len());
            GlobalUnlock(m);
            !SetClipboardData(UNICODE, m).is_null()
        };
        if !ok && !m.is_null() {
            GlobalFree(m);
        }
        CloseClipboard();
        ok
    }
}

fn this_exe() -> String {
    std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()
}

fn run(hwnd: HWND, cmd: Cmd) {
    unsafe {
        match cmd {
            Cmd::End(id) => drop(with(|s| s.worker.end(id, s.app.parts.iter().find(|p| p.id == id).copied()))),
            Cmd::Folder(id) => drop(with(|s| s.worker.show_file(id))),
            Cmd::OpenSite => drop(api::explore(SITE)),
            Cmd::RestartAdmin => {
                with(|s| s.settings.admin = true);
                save(hwnd);
                if api::shell("runas", &this_exe(), "--takeover --setup") {
                    DestroyWindow(hwnd);
                    return;
                }
                with(|s| s.settings.admin = false);
                save(hwnd);
            }
            Cmd::Theme => {
                dress(hwnd);
                save(hwnd);
            }
            Cmd::Layout(full) => {
                if full {
                    ShowWindow(hwnd, SW_MAXIMIZE);
                } else {
                    compact(hwnd);
                }
                save(hwnd);
            }
            Cmd::Sort => save(hwnd),
            Cmd::Rate => {
                with(|s| s.worker.every(RATES[s.app.rate]));
                save(hwnd);
            }
            Cmd::Minimize => drop(ShowWindow(hwnd, SW_MINIMIZE)),
            Cmd::ToggleMaximize => drop(ShowWindow(hwnd, if IsZoomed(hwnd) != 0 { SW_RESTORE } else { SW_MAXIMIZE })),
            Cmd::Close => drop(PostMessageW(hwnd, WM_CLOSE, 0, 0)),
        }
    }
}

fn act(hwnd: HWND, cmd: Option<Option<Cmd>>) {
    if let Some(c) = cmd.flatten() {
        run(hwnd, c);
    }
}

/// Thickness of the invisible border that resizes the window.
pub fn frame(dpi: u32) -> i32 {
    unsafe { GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi) }
}

unsafe fn hit_test(hwnd: HWND, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let d = DefWindowProcW(hwnd, WM_NCHITTEST, wp, lp);
    if d != HTCLIENT as LRESULT {
        return d;
    }
    let mut p = POINT { x: (lp & 0xFFFF) as i16 as i32, y: ((lp >> 16) & 0xFFFF) as i16 as i32 };
    ScreenToClient(hwnd, &mut p);
    let mut r: RECT = zeroed();
    GetClientRect(hwnd, &mut r);
    let zoomed = IsZoomed(hwnd) != 0;
    let side = frame(GetDpiForWindow(hwnd).max(96));
    with(|s| {
        let (x, y) = (p.x as f32 / s.scale, p.y as f32 / s.scale);
        // The top edge resizes, even above the window buttons.
        if !zoomed && y < 4.0 {
            return match p.x {
                x if x < side => HTTOPLEFT,
                x if x >= r.right - side => HTTOPRIGHT,
                _ => HTTOP,
            };
        }
        match s.app.hit(x, y) {
            Some(Hit::Minimize) => HTMINBUTTON,
            Some(Hit::Maximize) => HTMAXBUTTON,
            Some(Hit::Close) => HTCLOSE,
            Some(Hit::Open(_) | Hit::Item(_) | Hit::MenuBox | Hit::Away) => HTCLIENT,
            _ if y < ui::CAPTION => HTCAPTION,
            _ => HTCLIENT,
        }
    })
    .unwrap_or(HTCLIENT) as LRESULT
}

fn cap_hit(wp: WPARAM) -> Option<Hit> {
    match wp as u32 {
        HTMINBUTTON => Some(Hit::Minimize),
        HTMAXBUTTON => Some(Hit::Maximize),
        HTCLOSE => Some(Hit::Close),
        _ => None,
    }
}

/// Where the pointer is on the screen, the way messages say it.
fn pointer() -> u32 {
    let mut p: POINT = unsafe { zeroed() };
    unsafe { GetCursorPos(&mut p) };
    (p.y as u16 as u32) << 16 | p.x as u16 as u32
}

unsafe fn track(hwnd: HWND, flags: u32) {
    let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: flags, hwndTrack: hwnd, dwHoverTime: 0 };
    TrackMouseEvent(&mut t);
}

/// Windows has its own switch for animations. They also don't travel well
/// over a remote connection.
fn animations_off() -> bool {
    let mut on = 1i32;
    unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&raw mut on).cast(), 0) };
    on == 0 || unsafe { GetSystemMetrics(SM_REMOTESESSION) } != 0
}

/// Rows to scroll per notch of the wheel, as set in Windows.
fn wheel_rows() -> u32 {
    let mut n = 3u32;
    unsafe { SystemParametersInfoW(SPI_GETWHEELSCROLLLINES, 0, (&raw mut n).cast(), 0) };
    n
}

unsafe fn float(hwnd: HWND, on: bool) {
    SetWindowPos(hwnd, if on { HWND_TOPMOST } else { HWND_NOTOPMOST }, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    CheckMenuItem(GetSystemMenu(hwnd, 0), ON_TOP as u32, if on { MF_CHECKED } else { MF_UNCHECKED });
}

/// The menu Windows normally shows for a title bar.
unsafe fn window_menu(hwnd: HWND, x: i32, y: i32) {
    let m = GetSystemMenu(hwnd, 0);
    let big = IsZoomed(hwnd) != 0;
    for (id, on) in [(SC_RESTORE, big), (SC_MOVE, !big), (SC_SIZE, !big), (SC_MAXIMIZE, !big)] {
        EnableMenuItem(m, id, if on { MF_ENABLED } else { MF_GRAYED });
    }
    let id = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, x, y, 0, hwnd, null());
    if id != 0 {
        PostMessageW(hwnd, WM_SYSCOMMAND, id as usize, 0);
    }
}

/// Another app came to the front, so this window may have been covered or
/// uncovered.
unsafe extern "system" fn front_changed(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
    with(|s| s.worker.nudge());
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        NEWS => {
            if let Some(Some(report)) = with(|s| s.news()) {
                let ok = copy_text(hwnd, &report);
                change(|s| s.app.say(if ok { "Sensor report copied. Paste it anywhere." } else { "Another app is holding the clipboard. Try again." }.into(), now()));
            }
            // Nothing arrives while the monitor is off, and that's fine.
            if let Some(Some(wait)) = with(|s| s.lit.then(|| RATES[s.app.rate] * 3 + 5000)) {
                SetTimer(hwnd, STUCK, wait, None);
            }
            return 0;
        }
        SHOW => {
            if IsIconic(hwnd) != 0 {
                ShowWindow(hwnd, SW_RESTORE);
            }
            SetForegroundWindow(hwnd);
            return HERE;
        }
        WM_TIMER if wp == PULSE => {
            with(|s| {
                if s.wants_frame().is_some() {
                    s.step(false);
                }
            });
            return 0;
        }
        WM_TIMER if wp == STUCK => {
            KillTimer(hwnd, STUCK);
            change(|s| s.app.stuck = true);
            return 0;
        }
        WM_ENTERSIZEMOVE | WM_ENTERMENULOOP => drop(SetTimer(hwnd, PULSE, 15, None)),
        WM_EXITSIZEMOVE | WM_EXITMENULOOP => drop(KillTimer(hwnd, PULSE)),
        WM_NCCALCSIZE if wp != 0 => {
            // Keep the normal side and bottom borders, take over the top.
            let r = &raw mut (*(lp as *mut NCCALCSIZE_PARAMS)).rgrc[0];
            let top = (*r).top;
            DefWindowProcW(hwnd, msg, wp, lp);
            let r = &mut *r;
            r.top = top;
            if IsZoomed(hwnd) != 0 {
                r.top += frame(GetDpiForWindow(hwnd));
                // An auto-hidden taskbar only comes back if it can feel the
                // pointer at the edge of the screen.
                let m = monitor(hwnd);
                if m.rcWork.bottom == m.rcMonitor.bottom && api::taskbar_hides() {
                    r.bottom = r.bottom.min(m.rcMonitor.bottom - 2);
                }
            }
            return 0;
        }
        WM_NCHITTEST => return hit_test(hwnd, wp, lp),
        WM_NCMOUSEMOVE => {
            let h = cap_hit(wp);
            with(|s| {
                if h.is_some() && !s.nc_tracking {
                    s.nc_tracking = true;
                    track(hwnd, TME_LEAVE | TME_NONCLIENT);
                }
                s.dirty |= s.app.hover != h;
                s.app.hover = h;
            });
        }
        WM_NCMOUSELEAVE => {
            with(|s| {
                s.nc_tracking = false;
                // The pointer may already be on something further down.
                if s.app.hover.is_some_and(Hit::in_title_bar) {
                    s.app.press = None;
                    s.dirty |= s.app.mouse_leave();
                }
            });
        }
        WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK => {
            if let Some(h) = cap_hit(wp) {
                change(|s| s.app.press = Some(h));
                return 0;
            }
            // Dragging the title bar counts as clicking elsewhere.
            change(|s| s.app.let_go());
            if msg == WM_NCLBUTTONDOWN && wp as u32 == HTCAPTION {
                // Windows now waits up to half a second to see whether this
                // turns into a drag, and nothing in here would move until
                // then. A pointer that seems to move ends the wait.
                with(|s| s.step(false));
                let mut p: POINT = zeroed();
                GetCursorPos(&mut p);
                ScreenToClient(hwnd, &mut p);
                PostMessageW(hwnd, WM_MOUSEMOVE, 0, (p.y as u16 as LPARAM) << 16 | p.x as u16 as LPARAM);
            }
        }
        WM_NCLBUTTONUP => {
            let press = change(|s| s.app.press.take()).flatten();
            if let Some(h) = cap_hit(wp) {
                if press == Some(h) {
                    act(hwnd, change(|s| s.app.activate(h, now())));
                }
                return 0;
            }
        }
        // Windows would swallow the release if it saw this press.
        WM_NCRBUTTONDOWN if wp as u32 == HTCAPTION => return 0,
        WM_NCRBUTTONUP | WM_CONTEXTMENU => {
            let mut p = POINT { x: (lp & 0xFFFF) as i16 as i32, y: ((lp >> 16) & 0xFFFF) as i16 as i32 };
            if lp == -1 {
                // From the keyboard.
                change(|s| s.app.context(None, now()));
            } else if hit_test(hwnd, 0, lp) == HTCAPTION as LRESULT {
                window_menu(hwnd, p.x, p.y);
            } else if msg == WM_CONTEXTMENU {
                ScreenToClient(hwnd, &mut p);
                change(|s| s.app.context(Some((p.x as f32 / s.scale, p.y as f32 / s.scale)), now()));
            }
            return 0;
        }
        // -1 stops the classic caption from being painted over this one.
        WM_NCACTIVATE => return DefWindowProcW(hwnd, msg, wp, -1),
        WM_ACTIVATE => {
            let on = wp & 0xFFFF != WA_INACTIVE as usize;
            change(|s| {
                s.app.active = on;
                if !on {
                    s.app.menu = None;
                }
                s.worker.nudge();
            });
            effort(on);
        }
        WM_GETMINMAXINFO => {
            let dpi = GetDpiForWindow(hwnd).max(96);
            let k = dpi as f32 / 96.0;
            let m = &mut *(lp as *mut MINMAXINFO);
            m.ptMinTrackSize.x = (ui::MIN_SIZE.0 * k) as i32 + 2 * frame(dpi);
            m.ptMinTrackSize.y = (ui::MIN_SIZE.1 * k) as i32 + frame(dpi);
            return 0;
        }
        WM_SIZE => {
            let small = wp as u32 == SIZE_MINIMIZED;
            with(|s| {
                s.shown = !small;
                s.worker.nudge();
                if small {
                    s.app.mouse_leave();
                    s.app.mouse_cancel();
                    s.painter.rest();
                    return;
                }
                s.app.maximized = wp as u32 == SIZE_MAXIMIZED;
                s.size = ((lp & 0xFFFF) as i32, ((lp >> 16) & 0xFFFF) as i32);
            });
            // Painting before this returns keeps the edges tight during a
            // resize. A window that isn't on screen yet gets painted later.
            RedrawWindow(hwnd, null(), null_mut(), RDW_INVALIDATE | RDW_UPDATENOW);
            return 0;
        }
        WM_DPICHANGED => {
            let r = &*(lp as *const RECT);
            let placing = change(|s| {
                s.set_scale((wp & 0xFFFF) as u32);
                s.placing
            });
            // The size saved last time already fits this monitor.
            if placing == Some(true) {
                return 0;
            }
            SetWindowPos(hwnd, null_mut(), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            return 0;
        }
        WM_SETTINGCHANGE => {
            with(|s| {
                s.app.motion.off = animations_off();
                s.wheel = (0, wheel_rows());
            });
        }
        // Going to sleep. The time until the next reading says nothing then.
        WM_POWERBROADCAST if wp as u32 == PBT_APMSUSPEND => {
            KillTimer(hwnd, STUCK);
            return 1;
        }
        WM_POWERBROADCAST if wp as u32 == PBT_APMRESUMEAUTOMATIC => {
            // It may just wake up to do something in the dark.
            if with(|s| s.lit) == Some(true) {
                SetTimer(hwnd, STUCK, WAKE_MS, None);
            }
            return 1;
        }
        // Nobody's looking while the monitor is off.
        WM_POWERBROADCAST if wp as u32 == PBT_POWERSETTINGCHANGE => {
            let p = &*(lp as *const POWERBROADCAST_SETTING);
            if p.PowerSetting.data1 == DISPLAY_STATE.data1 {
                let on = p.Data[0] != 0;
                if on {
                    SetTimer(hwnd, STUCK, WAKE_MS, None);
                } else {
                    KillTimer(hwnd, STUCK);
                }
                with(|s| {
                    s.lit = on;
                    s.app.stuck &= !on;
                    s.dirty = true;
                    s.worker.dark(!on);
                });
            }
            return 1;
        }
        WM_DISPLAYCHANGE | WM_DEVICECHANGE => drop(with(|s| {
            if msg == WM_DISPLAYCHANGE {
                s.hz = refresh_rate();
            }
            s.worker.devices();
        })),
        WM_ERASEBKGND => return 1,
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = zeroed();
            BeginPaint(hwnd, &mut ps);
            EndPaint(hwnd, &ps);
            // That would leave out whatever changed outside of the part that
            // Windows asks for.
            with(|s| s.step(true));
            return 0;
        }
        WM_MOUSEMOVE => {
            with(|s| {
                if !s.tracking {
                    s.tracking = true;
                    track(hwnd, TME_LEAVE);
                }
                let (x, y) = s.logical(lp);
                // Windows also sends this when something else moved.
                let at = GetMessagePos();
                let moved = std::mem::replace(&mut s.cursor, at) != at;
                s.dirty |= if moved { s.app.mouse_move(x, y, now()) } else { s.app.moved_below(x, y) };
            });
            return 0;
        }
        WM_MOUSELEAVE => {
            with(|s| {
                s.tracking = false;
                if !s.app.hover.is_some_and(Hit::in_title_bar) {
                    s.dirty |= s.app.mouse_leave();
                }
            });
            return 0;
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            SetCapture(hwnd);
            change(|s| {
                let (x, y) = s.logical(lp);
                if msg == WM_LBUTTONDOWN {
                    s.app.mouse_down(x, y, now());
                } else {
                    s.app.double_click(x, y, now());
                }
            });
            return 0;
        }
        WM_LBUTTONUP => {
            let cmd = change(|s| {
                let (x, y) = s.logical(lp);
                s.app.mouse_up(x, y, now())
            });
            ReleaseCapture();
            act(hwnd, cmd);
            return 0;
        }
        WM_RBUTTONDOWN | WM_MBUTTONDOWN => {
            change(|s| {
                let (x, y) = s.logical(lp);
                s.app.other_button(x, y);
            });
        }
        WM_CAPTURECHANGED => drop(change(|s| s.app.mouse_cancel())),
        WM_MOUSEWHEEL => {
            with(|s| {
                let notch = if s.wheel.1 == u32::MAX { s.app.visible as i32 } else { s.wheel.1.min(100) as i32 };
                s.wheel.0 += ((wp >> 16) & 0xFFFF) as i16 as i32 * notch;
                let rows = s.wheel.0 / 120;
                s.wheel.0 -= rows * 120;
                s.dirty |= s.app.wheel(-rows, now());
            });
            return 0;
        }
        WM_KEYDOWN => {
            let down = |k: VIRTUAL_KEY| GetKeyState(k as i32) < 0;
            // Holding a key down must not press a button twice.
            let again = lp & (1 << 30) != 0;
            let key = match wp as VIRTUAL_KEY {
                VK_UP => Key::Up,
                VK_DOWN => Key::Down,
                VK_LEFT => Key::Left,
                VK_RIGHT => Key::Right,
                VK_PRIOR => Key::PageUp,
                VK_NEXT => Key::PageDown,
                VK_HOME => Key::Home,
                VK_END => Key::End,
                VK_TAB => Key::Tab(down(VK_SHIFT)),
                VK_RETURN if !again => Key::Enter,
                VK_SPACE if !again && with(|s| s.app.focus.is_some()) == Some(true) => Key::Enter,
                VK_ESCAPE => Key::Escape,
                VK_DELETE if !again => Key::Delete,
                VK_F5 => {
                    with(|s| s.worker.refresh());
                    return 0;
                }
                VK_F12 => {
                    with(|s| s.worker.report());
                    return 0;
                }
                _ => return DefWindowProcW(hwnd, msg, wp, lp),
            };
            act(hwnd, change(|s| s.app.key(key, now())));
            return 0;
        }
        WM_CHAR => {
            if let Some(c) = char::from_u32(wp as u32).filter(|c| !c.is_control()) {
                act(hwnd, change(|s| {
                    let cmd = s.app.letter(c, now());
                    if s.app.seeking(now()) {
                        s.look_up_names();
                    }
                    cmd
                }));
            }
            return 0;
        }
        WM_SYSCOMMAND if wp & 0xFFF0 == ON_TOP => {
            let on = with(|s| {
                s.settings.on_top ^= true;
                s.settings.on_top
            });
            float(hwnd, on == Some(true));
            save(hwnd);
            return 0;
        }
        WM_ENDSESSION if wp != 0 => save(hwnd),
        WM_DESTROY => {
            save(hwnd);
            PostQuitMessage(0);
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

/// Brings an already open copy to the front. False when there's none, or it
/// doesn't answer anymore and a fresh one is needed.
unsafe fn open_already(class: &[u16]) -> bool {
    let open = FindWindowW(class.as_ptr(), null());
    if open.is_null() {
        return false;
    }
    let mut pid = 0;
    GetWindowThreadProcessId(open, &mut pid);
    AllowSetForegroundWindow(pid);
    let mut answer = 0usize;
    SendMessageTimeoutW(open, SHOW, 0, 0, SMTO_ABORTIFHUNG | SMTO_BLOCK, 2000, &mut answer) != 0 && answer == HERE as usize
}

/// Sees to it that only one copy is open. False when another one is, and has
/// been brought to the front. With `replace`, that one is on its way out.
unsafe fn alone(class: &[u16], replace: bool) -> bool {
    use windows_sys::Win32::System::Threading::*;
    // Belongs to whichever copy runs, and to nobody once that one is gone.
    let one = CreateMutexW(null(), 1, wide(r"Local\bobamanager.one").as_ptr());
    if !one.is_null() && GetLastError() != ERROR_ALREADY_EXISTS {
        return true;
    }
    let start = clock();
    while clock() - start < 5000.0 {
        if !replace && open_already(class) {
            return false;
        }
        // It may be starting up right now, or closing.
        if one.is_null() {
            Sleep(100);
        } else if matches!(WaitForSingleObject(one, 100), WAIT_OBJECT_0 | WAIT_ABANDONED) {
            return true;
        }
    }
    // It hangs, so this one takes its place.
    true
}

/// Where the window goes when no earlier spot is known: the middle.
unsafe fn middle(hwnd: HWND, dpi: u32) -> RECT {
    let k = dpi as f32 / 96.0;
    let m = monitor(hwnd);
    let a = m.rcWork;
    let w = ((ui::START_SIZE.0 * k) as i32 + 2 * frame(dpi)).min(a.right - a.left);
    let h = ((ui::START_SIZE.1 * k) as i32 + frame(dpi)).min(a.bottom - a.top);
    // Placements count from the corner of the usable area, not the screen's.
    let (x, y) = (m.rcMonitor.left + (a.right - a.left - w) / 2, m.rcMonitor.top + (a.bottom - a.top - h) / 2);
    RECT { left: x, top: y, right: x + w, bottom: y + h }
}

unsafe fn monitor(hwnd: HWND) -> MONITORINFO {
    info(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST))
}

unsafe fn info(monitor: HMONITOR) -> MONITORINFO {
    let mut m: MONITORINFO = zeroed();
    m.cbSize = size_of::<MONITORINFO>() as u32;
    GetMonitorInfoW(monitor, &mut m);
    m
}

/// Whether a window at `r` could be grabbed by its title bar. Monitors get
/// unplugged and rearranged while the app is closed.
unsafe fn in_reach(r: &RECT) -> bool {
    let bar = RECT { bottom: r.top.saturating_add(30), ..*r };
    let on = MonitorFromRect(&bar, MONITOR_DEFAULTTONULL);
    if on.is_null() {
        return false;
    }
    let m = info(on);
    let a = m.rcWork;
    // Placements count from the corner of the usable area, not the screen's.
    let (x, y) = (a.left - m.rcMonitor.left, a.top - m.rcMonitor.top);
    (r.right + x).min(a.right) - (r.left + x).max(a.left) >= 200 && (a.top - 8..a.bottom - 30).contains(&(r.top + y))
}

pub fn main() {
    last_words::prepare();
    let arg = |name: &str| std::env::args().any(|a| a == name);
    // Started as admin by a copy that isn't, which then closes.
    let takeover = arg("--takeover");
    let setup = arg("--setup");
    unsafe {
        // From here on, Windows only looks for its own libraries in System32,
        // not next to this exe.
        SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32);
        let class = wide(CLASS);
        if !alone(&class, takeover && setup) {
            return;
        }
        let mut settings = Settings::load();
        let machine = machine();
        if settings.admin && !machine.admin && !takeover {
            if api::shell("runas", &this_exe(), "--takeover") {
                return;
            }
            // Saying no to Windows' question also means no for next time.
            settings.admin = false;
        }
        // Nobody types Japanese or Chinese here, so skip loading all that.
        api::no_ime();

        let inst = GetModuleHandleW(null());
        let icon = |px: i32| LoadImageW(inst, std::ptr::without_provenance(1), IMAGE_ICON, px, px, LR_DEFAULTCOLOR);
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(proc),
            hInstance: inst,
            hIcon: icon(GetSystemMetrics(SM_CXICON).max(32)),
            hIconSm: icon(GetSystemMetrics(SM_CXSMICON).max(16)),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpszClassName: class.as_ptr(),
            ..zeroed()
        };
        RegisterClassExW(&wc);
        // Start out on the monitor it was last on, so the scale is right.
        let (x, y) = settings.place.map_or((CW_USEDEFAULT, CW_USEDEFAULT), |p| (p[0], p[1]));
        let style = WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN;
        let hwnd = CreateWindowExW(0, class.as_ptr(), wide("bobamanager").as_ptr(), style, x, y, 800, 600, null_mut(), null_mut(), inst, null());
        if hwnd.is_null() {
            return;
        }
        ChangeWindowMessageFilterEx(hwnd, SHOW, MSGFLT_ALLOW, null_mut());

        let mut app = App::new(machine);
        (app.sort, app.rate, app.theme) = (settings.sort, settings.rate, settings.theme);
        app.motion.off = animations_off();
        let dpi = GetDpiForWindow(hwnd).max(96);
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            let s = s.insert(State {
                worker: Worker::start(hwnd, RATES[app.rate]),
                app,
                painter: Painter::new(TextEngine::new(Some(names::spell))),
                hwnd,
                scale: 1.0,
                size: (0, 0),
                dirty: true,
                painted: 0,
                shown: false,
                lit: true,
                hz: refresh_rate(),
                asked: Map::default(),
                open: Vec::new(),
                cursor: pointer(),
                tracking: false,
                nc_tracking: false,
                wheel: (0, wheel_rows()),
                placing: true,
                setup,
                settings: settings.clone(),
            });
            s.set_scale(dpi);
        });
        // In case not even the first readings come.
        SetTimer(hwnd, STUCK, WAKE_MS, None);
        dress(hwnd);
        let menu = GetSystemMenu(hwnd, 0);
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        AppendMenuW(menu, MF_STRING, ON_TOP, wide("Always on top").as_ptr());
        if settings.on_top {
            float(hwnd, true);
        }

        let mut p: WINDOWPLACEMENT = zeroed();
        p.length = size_of::<WINDOWPLACEMENT>() as u32;
        GetWindowPlacement(hwnd, &mut p);
        let place = settings.place.map(|[l, t, r, b]| RECT { left: l, top: t, right: r, bottom: b });
        let place = place.filter(|r| in_reach(r));
        p.rcNormalPosition = place.unwrap_or_else(|| middle(hwnd, dpi));
        p.showCmd = if settings.maximized { SW_SHOWMAXIMIZED } else { SW_SHOWNORMAL } as u32;
        SetWindowPos(hwnd, null_mut(), 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        SetWindowPlacement(hwnd, &p);
        with(|s| s.placing = false);
        SetForegroundWindow(hwnd);
        RegisterPowerSettingNotification(hwnd, &DISPLAY_STATE, DEVICE_NOTIFY_WINDOW_HANDLE);
        SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, null_mut(), Some(front_changed), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);

        let mut m: MSG = zeroed();
        let mut last = 0.0;
        loop {
            while PeekMessageW(&mut m, null_mut(), 0, 0, PM_REMOVE) != 0 {
                if m.message == WM_QUIT {
                    STATE.with(|s| s.take());
                    return;
                }
                TranslateMessage(&m);
                DispatchMessageW(&m);
            }
            // Asleep unless something is moving.
            match with(|s| s.wants_frame().map(|l| (s.hz, l, s.painted > 300_000))).flatten() {
                Some((hz, lively, heavy)) => {
                    next_frame(&mut last, hz, lively, heavy);
                    with(|s| s.step(false));
                }
                None => drop(WaitMessage()),
            }
        }
    }
}
