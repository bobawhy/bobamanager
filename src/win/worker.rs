//! The threads that do anything slow, so the window never has to wait.
//!
//! One thread takes the readings. Ending a task and looking up names each get
//! a short-lived thread of their own: if a graphics driver hangs or a disk is
//! asleep, the window still answers and End task still works.

use super::api;
use super::names::Programs;
use super::sampler::{self, clock, Sampler};
use super::window::frame;
use crate::app::{EndResult, Part, Sample, Vitals};
use crate::gfx::Icon;
use std::ptr::null;
use std::sync::{Arc, Mutex, MutexGuard};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::GetWindowRgnBox;
use windows_sys::Win32::System::StationsAndDesktops::{CloseDesktop, OpenInputDesktop, DESKTOP_READOBJECTS};
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// Posted to the window when something is waiting to be picked up.
pub const NEWS: u32 = WM_APP + 1;

pub enum News {
    /// Readings on top only, and when they were taken. The window can't be
    /// seen right now.
    Vitals(u64, Vitals),
    Sample(Sample, String),
    Name { id: u32, name: String, icon: Option<Icon> },
    Ended(u32, EndResult),
    /// What the processes of open programs are for.
    Words(Vec<(u32, Arc<str>)>),
    /// A program's file isn't where it was.
    Lost(u32),
    Report(String),
}

#[derive(Default)]
struct Orders {
    /// Milliseconds between readings.
    every: u32,
    now: bool,
    report: bool,
    /// The monitor is off.
    dark: bool,
    /// Screens or devices changed, so the graphics card may have too.
    devices: bool,
    /// Other programs were opened up.
    open: Option<Vec<u32>>,
    quit: bool,
}

struct Shared {
    window: usize,
    programs: Arc<Programs>,
    news: Mutex<Vec<News>>,
    orders: Mutex<Orders>,
    /// Programs waiting for a name and icon, and whether a thread is on it.
    lookups: Mutex<(Vec<(u32, u32)>, bool)>,
}

pub struct Worker {
    shared: Arc<Shared>,
    /// Kernel handles are plain numbers, so they can cross threads as such.
    wake: usize,
    thread: Option<std::thread::JoinHandle<()>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Shared {
    fn tell(&self, n: News) {
        let mut q = lock(&self.news);
        // If the window is behind, only the newest list matters. The charts
        // still want to know about all of them.
        if matches!(n, News::Sample(..)) {
            for old in q.iter_mut() {
                if let News::Sample(s, _) = old {
                    let v = News::Vitals(s.at, std::mem::take(&mut s.vitals));
                    *old = v;
                }
            }
        }
        q.push(n);
        drop(q);
        unsafe { PostMessageW(self.window as HWND, NEWS, 0, 0) };
    }
}

impl Worker {
    pub fn start(window: HWND, every: u32) -> Worker {
        let shared = Arc::new(Shared {
            window: window as usize,
            programs: Arc::default(),
            news: Mutex::default(),
            orders: Mutex::new(Orders { every, ..Orders::default() }),
            lookups: Mutex::default(),
        });
        let wake = unsafe { CreateEventW(null(), 0, 0, null()) } as usize;
        let s = shared.clone();
        let thread = std::thread::Builder::new().name("readings".into()).stack_size(256 * 1024).spawn(move || run(&s, wake)).ok();
        Worker { shared, wake, thread }
    }

    pub fn news(&self) -> Vec<News> {
        std::mem::take(&mut *lock(&self.shared.news))
    }

    fn order(&self, f: impl FnOnce(&mut Orders)) {
        f(&mut lock(&self.shared.orders));
        self.nudge();
    }

    /// Something changed that may mean the window can be seen again.
    pub fn nudge(&self) {
        unsafe { SetEvent(self.wake as HANDLE) };
    }

    pub fn every(&self, ms: u32) {
        self.order(|o| o.every = ms);
    }

    /// Takes a reading right away.
    pub fn refresh(&self) {
        self.order(|o| o.now = true);
    }

    pub fn dark(&self, yes: bool) {
        self.order(|o| o.dark = yes);
    }

    pub fn devices(&self) {
        self.order(|o| o.devices = true);
    }

    pub fn report(&self) {
        self.order(|o| o.report = true);
    }

    /// Which programs show their processes.
    pub fn open(&self, ids: Vec<u32>) {
        self.order(|o| o.open = Some(ids));
    }

    /// Ends a program, or just one process of it.
    pub fn end(&self, id: u32, part: Option<Part>) {
        let s = self.shared.clone();
        let started = std::thread::Builder::new().stack_size(256 * 1024).spawn(move || {
            let program = s.programs.get(part.map_or(id, |p| p.of));
            let r = program.map_or(EndResult::Gone, |p| match part {
                Some(one) => sampler::end_part(&p, one.pid, one.created),
                None => sampler::end(&p),
            });
            s.tell(News::Ended(id, r));
        });
        if started.is_err() {
            self.shared.tell(News::Ended(id, EndResult::Denied { ended: 0 }));
        }
    }

    /// Shows a program's file in Explorer.
    pub fn show_file(&self, id: u32) {
        let s = self.shared.clone();
        let _ = std::thread::Builder::new().stack_size(256 * 1024).spawn(move || {
            let file = s.programs.get(id).and_then(|p| p.file());
            if !file.is_some_and(|f| std::path::Path::new(&f).exists() && api::explore(&format!("/select,\"{f}\""))) {
                s.tell(News::Lost(id));
            }
        });
    }

    /// Finds the names for some programs, and icons `px` pixels big.
    pub fn look_up(&self, ids: &[u32], px: u32) {
        let mut q = lock(&self.shared.lookups);
        q.0.extend(ids.iter().map(|&id| (id, px)));
        if std::mem::replace(&mut q.1, true) {
            return;
        }
        drop(q);
        let s = self.shared.clone();
        let started = std::thread::Builder::new().stack_size(512 * 1024).spawn(move || loop {
            let (id, px) = {
                let mut q = lock(&s.lookups);
                if q.0.is_empty() {
                    // Said under the lock, so nothing can slip in between.
                    q.1 = false;
                    return;
                }
                // Icons are for rows on screen, so those can't wait.
                let next = q.0.iter().position(|l| l.1 > 0).unwrap_or(0);
                q.0.remove(next)
            };
            if let Some(p) = s.programs.get(id) {
                let (name, icon) = p.look_up(px);
                s.tell(News::Name { id, name, icon });
            }
        });
        if started.is_err() {
            lock(&self.shared.lookups).1 = false;
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.order(|o| o.quit = true);
        // Closing the app must not hang on a driver that does.
        if let Some(t) = self.thread.take() {
            use std::os::windows::io::AsRawHandle;
            unsafe { WaitForSingleObject(t.as_raw_handle(), 300) };
        }
    }
}

/// True when nobody can see the window: it's minimized, on another virtual
/// desktop, behind something that covers all of it, like a fullscreen game, or
/// the PC is locked.
fn unseen(window: HWND) -> bool {
    unsafe {
        if IsIconic(window) != 0 || api::cloaked(window) {
            return true;
        }
        // Whatever else is going on, a window with the focus is in use.
        if GetForegroundWindow() == window {
            return false;
        }
        let desk = OpenInputDesktop(0, 0, DESKTOP_READOBJECTS);
        if desk.is_null() {
            return true;
        }
        CloseDesktop(desk);
        let mut own: RECT = std::mem::zeroed();
        if GetWindowRect(window, &mut own) == 0 {
            return false;
        }
        // Leave out the invisible border, which sticks out over the edge of
        // the screen when the window is maximized or snapped to a side.
        let edge = frame(GetDpiForWindow(window).max(96));
        own.left += edge;
        own.right -= edge;
        own.bottom -= edge;
        own.top += if IsZoomed(window) != 0 { edge } else { 0 };
        // Everything in front of it, nearest first.
        let mut h = window;
        for _ in 0..500 {
            h = GetWindow(h, GW_HWNDPREV);
            if h.is_null() {
                break;
            }
            // Anything that might be see-through doesn't count, nor do the
            // kinds of windows that overlays are made of.
            const CLEAR: u32 = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
            if IsWindowVisible(h) == 0 || IsIconic(h) != 0 || GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 & CLEAR != 0 {
                continue;
            }
            let mut r: RECT = std::mem::zeroed();
            if GetWindowRect(h, &mut r) != 0
                && r.left <= own.left
                && r.top <= own.top
                && r.right >= own.right
                && r.bottom >= own.bottom
                && GetWindowRgnBox(h, &mut r) == 0
                && !api::cloaked(h)
            {
                return true;
            }
        }
        false
    }
}

const MS: i64 = 10_000;

fn run(shared: &Shared, wake: usize) {
    let mut s = Sampler::new(shared.programs.clone());
    let window = shared.window as HWND;
    let timer = unsafe { CreateWaitableTimerExW(null(), null(), 0, TIMER_ALL_ACCESS) };
    let (mut seen, mut started, mut fresh) = (false, false, true);
    let (mut last, mut due, mut pace) = (0i64, 0i64, 0i64);
    loop {
        let (every, now_please, report, devices, open) = {
            let mut o = lock(&shared.orders);
            if o.quit {
                return;
            }
            if o.dark {
                drop(o);
                // Nothing to do for anyone until the monitor comes back on.
                if std::mem::take(&mut seen) {
                    s.rest();
                }
                unsafe { WaitForSingleObject(wake as HANDLE, INFINITE) };
                continue;
            }
            let once = |b: &mut bool| std::mem::take(b);
            (o.every as i64 * MS, once(&mut o.now), once(&mut o.report), once(&mut o.devices), o.open.take())
        };
        if let Some(open) = open {
            s.open = open;
            shared.tell(News::Words(s.words()));
        }
        if devices {
            s.look_for_gpu();
        }
        if report {
            shared.tell(News::Report(s.report()));
        }
        let now = clock();
        if every != pace {
            pace = every;
            due = due.min(last + every);
        }
        if now_please && now - last > 100 * MS {
            due = now;
        }
        // The very first reading is for a window that's about to appear.
        let hidden = started && unseen(window);
        if hidden && seen {
            s.rest();
        }
        if !hidden && !seen {
            // Whatever happened while nobody looked would blur into one
            // number. This only marks where the next reading starts.
            s.everything();
            due = clock() + if started { 160 } else { 220 } * MS;
        } else if now >= due {
            // Keep a steady beat instead of drifting by the work's own time.
            due = if now - due < every { due + every } else { now + every };
            last = now;
            if hidden {
                shared.tell(News::Vitals(now as u64 / 10_000, s.vitals()));
            } else {
                let mut sample = s.everything();
                if std::mem::take(&mut fresh) {
                    // This app starting up isn't what anyone wants to know.
                    sample.vitals.cpu = (sample.vitals.cpu - sample.self_cpu).max(0.0);
                }
                shared.tell(News::Sample(sample, s.gpu_name()));
                if !s.open.is_empty() {
                    shared.tell(News::Words(s.words()));
                }
            }
        }
        seen = !hidden;
        started = true;
        // Whatever covers the window may just move away, which nothing reports,
        // so have a look every second.
        let blind = !seen && unsafe { IsIconic(window) } == 0;
        let until = due.min(if blind { clock() + 1000 * MS } else { i64::MAX });
        // The temperature changes faster than anything else, so there are a few
        // looks at that in between.
        let beat = every / if seen { 5 } else { 3 };
        loop {
            let rest = (until - clock()).max(MS);
            let look = s.temp.works() && rest > beat * 3 / 2;
            let left = if look { -beat } else { -rest };
            // Letting Windows bundle this with other wake-ups saves power.
            let slack = if seen { 30 } else if look { 100 } else { 250 };
            let both = [wake as HANDLE, timer];
            let woken = unsafe {
                SetWaitableTimerEx(timer, &left, 0, None, null(), null(), slack);
                WaitForMultipleObjects(2, both.as_ptr(), 0, INFINITE)
            };
            if !look || woken != WAIT_OBJECT_0 + 1 {
                break;
            }
            s.temp.look();
        }
    }
}

/// Lets Windows run this on slow, frugal clocks while another app is in use,
/// and puts it ahead of a busy PC's queue while the user is looking at it.
pub fn effort(front: bool) {
    unsafe {
        let s = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
            StateMask: if front { 0 } else { PROCESS_POWER_THROTTLING_EXECUTION_SPEED },
        };
        SetProcessInformation(
            GetCurrentProcess(),
            ProcessPowerThrottling,
            (&s as *const PROCESS_POWER_THROTTLING_STATE).cast(),
            size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
        );
        SetPriorityClass(GetCurrentProcess(), if front { HIGH_PRIORITY_CLASS } else { NORMAL_PRIORITY_CLASS });
    }
}
