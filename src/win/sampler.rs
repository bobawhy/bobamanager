//! One pass over the system. A single kernel call returns every process with
//! its CPU time and memory, so nothing has to be opened to read those.

use super::api;
use super::gpu::{self, Gpu, Use};
use super::names::{Program, Programs};
use super::temp::{self, CpuTemp};
use crate::app::{self, EndResult, Machine, Part, Sample, Task, Vitals, PART};
use crate::hash::Map;
use std::arch::x86_64::__cpuid;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use std::sync::Arc;
use windows_sys::Wdk::System::SystemInformation::NtQuerySystemInformation;
use windows_sys::Wdk::System::Threading::NtQueryInformationProcess;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Security::*;
use windows_sys::Win32::System::Performance::*;
use windows_sys::Win32::System::SystemInformation::*;
use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const PROCESS_INFO: i32 = 5;
const PROCESSOR_TIMES: i32 = 8;
/// Set on processes that blue-screen Windows when they die.
const BREAK_ON_TERMINATION: i32 = 29;

/// SYSTEM_PROCESS_INFORMATION up to the fields used here.
#[repr(C)]
#[derive(Clone, Copy)]
struct RawProcess {
    next: u32,
    threads: u32,
    private_ws: u64,
    hard_faults: u32,
    thread_peak: u32,
    cycles: u64,
    created: i64,
    user: i64,
    kernel: i64,
    name_len: u16,
    name_max: u16,
    name: *const u16,
    priority: i32,
    pid: usize,
    parent: usize,
    handles: u32,
    session: u32,
    key: usize,
    peak_virtual: usize,
    virtual_size: usize,
    page_faults: u32,
    peak_ws: usize,
    ws: usize,
}

const _: () = {
    use std::mem::offset_of;
    assert!(size_of::<RawCore>() == 48);
    assert!(offset_of!(RawProcess, name) == 64);
    assert!(offset_of!(RawProcess, pid) == 80);
    assert!(offset_of!(RawProcess, ws) == 144);
};

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct RawCore {
    idle: i64,
    kernel: i64,
    user: i64,
    dpc: i64,
    interrupt: i64,
    interrupts: u32,
}

/// The kernel's answer about every process.
#[derive(Default)]
struct Snapshot {
    buf: Vec<u64>,
    len: usize,
}

impl Snapshot {
    fn take(&mut self) -> bool {
        self.len = 0;
        for _ in 0..6 {
            let size = self.buf.len() * 8;
            let mut need = 0u32;
            let st = unsafe { NtQuerySystemInformation(PROCESS_INFO, self.buf.as_mut_ptr().cast(), size as u32, &mut need) };
            if st == STATUS_INFO_LENGTH_MISMATCH {
                // Threads come and go between calls, so leave some room.
                let want = (need as usize).max(size) / 8 * 9 + 64 * 1024;
                self.buf = Vec::new();
                if self.buf.try_reserve_exact(want / 8).is_err() {
                    return false;
                }
                self.buf.resize(want / 8, 0);
                continue;
            }
            if st >= 0 && need as usize <= size {
                self.len = need as usize;
                return true;
            }
            return false;
        }
        false
    }

    fn each(&self, mut f: impl FnMut(&RawProcess, &[u16])) {
        let base = self.buf.as_ptr().cast::<u8>();
        let (start, end) = (base as usize, base as usize + self.len);
        let mut at = 0usize;
        while at + size_of::<RawProcess>() <= self.len {
            // Wine packs these without padding, so don't assume alignment.
            let p = unsafe { base.add(at).cast::<RawProcess>().read_unaligned() };
            let (from, bytes) = (p.name as usize, p.name_len as usize);
            let name: &[u16] = if bytes == 0 || from < start || from % 2 != 0 || from + bytes > end {
                &[]
            } else {
                unsafe { std::slice::from_raw_parts(p.name, bytes / 2) }
            };
            f(&p, name);
            if p.next == 0 {
                break;
            }
            at += p.next as usize;
        }
    }
}

struct Proc {
    created: i64,
    work: Work,
    app: u32,
    seen: u64,
    /// A number of its own, and where it is in the latest reading.
    id: u32,
    slot: usize,
}

/// What the CPU has done for a process, counted in two ways.
#[derive(Clone, Copy, Default)]
struct Work {
    /// Exact, in ticks of the processor's own clock.
    cycles: u64,
    /// In 100 ns units, but only charged to whoever happens to be running when
    /// Windows looks, 64 times a second. Short bursts can slip through.
    time: i64,
}

impl Work {
    fn since(self, then: Work) -> Work {
        Work { cycles: self.cycles.saturating_sub(then.cycles), time: (self.time - then.time).max(0) }
    }
    fn add(&mut self, o: Work) {
        self.cycles += o.cycles;
        self.time += o.time;
    }
}

/// What all cores together could have done in the same stretch.
#[derive(Clone, Copy, Default)]
struct Most {
    cycles: f64,
    time: f64,
}

impl Most {
    /// Picks the way to count. Cycles are exact, but if they tell a very
    /// different story than the times do, something about this processor is
    /// unusual and the times win.
    fn share(self, all: Work) -> impl Fn(Work) -> f32 {
        let (exact, rough) = (all.cycles as f64 / self.cycles.max(1.0), all.time as f64 / self.time.max(1.0));
        let agree = self.cycles > 0.0 && exact > 0.0 && exact <= rough * 2.0 + 0.1 && exact >= rough * 0.5 - 0.03;
        move |w| {
            let part = if agree { w.cycles as f64 / self.cycles } else if self.time > 0.0 { w.time as f64 / self.time } else { 0.0 };
            (part * 100.0).min(100.0) as f32
        }
    }
}

/// The clock that cycles are counted by, on processors where it runs evenly.
fn cycle_clock() -> u64 {
    static EVEN: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let even = *EVEN.get_or_init(|| __cpuid(0x8000_0000).eax >= 0x8000_0007 && __cpuid(0x8000_0007).edx & 0x100 != 0);
    if even { unsafe { std::arch::x86_64::_rdtsc() } } else { 0 }
}

pub struct Sampler {
    shot: Snapshot,
    cores: Vec<RawCore>,
    procs: Map<u32, Proc>,
    programs: Arc<Programs>,
    /// What the interface needs to know about each program, by id.
    faces: Map<u32, Task>,
    /// Processes seen so far.
    count: u32,
    /// Programs whose processes are on display, by id, and what each of those
    /// is for.
    pub open: Vec<u32>,
    about: Map<u32, Arc<str>>,
    gpu: Option<Gpu>,
    /// When to make sure it's still the right card.
    gpu_check: i64,
    pub temp: CpuTemp,
    /// Load and degrees at the last readings, newest first, for the report.
    recent: Vec<(f32, f32, temp::Looks)>,
    tick: u64,
    /// When it last read everything, in milliseconds.
    looked: u64,
    /// CPU time the cores had when processes were last read, and the clock.
    cores_then: i64,
    clock_then: u64,
    /// Readings in a row that the card's temperature has been missing for.
    cold: u8,
    /// What all processes used in the last reading, counted both ways.
    both: (f64, f64),
}

fn is_exe(name: &[u16]) -> bool {
    name.len() >= 4 && name[name.len() - 4..].iter().zip(*b".exe").all(|(a, b)| a | 0x20 == b as u16)
}

/// Busy and idle time of every thread the processor can run. Windows hands
/// these out in groups of up to 64.
fn core_times() -> Vec<RawCore> {
    let groups = unsafe { GetActiveProcessorGroupCount() }.max(1);
    let mut all = Vec::new();
    for g in 0..groups {
        let mut raw = [RawCore::default(); 64];
        let (size, mut n) = (size_of_val(&raw) as u32, 0u32);
        let st = unsafe {
            if groups == 1 {
                NtQuerySystemInformation(PROCESSOR_TIMES, raw.as_mut_ptr().cast(), size, &mut n)
            } else {
                api::query_group(PROCESSOR_TIMES, g, raw.as_mut_ptr().cast(), size, &mut n)
            }
        };
        if st >= 0 {
            all.extend_from_slice(&raw[..(n as usize / size_of::<RawCore>()).min(raw.len())]);
        }
    }
    all
}

/// Now, in 100 ns units.
pub fn clock() -> i64 {
    let (mut t, mut f) = (0, 1);
    unsafe {
        QueryPerformanceCounter(&mut t);
        QueryPerformanceFrequency(&mut f);
    }
    (t as i128 * 10_000_000 / f as i128) as i64
}

fn open_gpu() -> Option<Gpu> {
    api::kmt().and_then(|k| Gpu::open(k, api::perf(), clock))
}

const SECOND: i64 = 10_000_000;

impl Sampler {
    pub fn new(programs: Arc<Programs>) -> Self {
        Sampler {
            shot: Snapshot::default(),
            cores: Vec::new(),
            procs: Map::default(),
            programs,
            faces: Map::default(),
            count: 0,
            open: Vec::new(),
            about: Map::default(),
            gpu: open_gpu(),
            gpu_check: 0,
            temp: CpuTemp::new(),
            recent: Vec::new(),
            tick: 0,
            looked: 0,
            cores_then: 0,
            clock_then: 0,
            cold: 0,
            both: (0.0, 0.0),
        }
    }

    pub fn gpu_name(&self) -> String {
        self.gpu.as_ref().map(|g| g.name.clone()).unwrap_or_default()
    }

    /// Windows reported a new screen or device. A graphics driver takes a
    /// moment to settle, so look for a better card a little later.
    pub fn look_for_gpu(&mut self) {
        self.gpu_check = clock() + 3 * SECOND;
    }

    fn read_cores(&mut self) -> (f32, Vec<f32>) {
        let raw = core_times();
        let now = &raw[..];
        let (mut busy_all, mut span_all) = (0i64, 0i64);
        let mut each = Vec::with_capacity(now.len());
        for (i, c) in now.iter().enumerate() {
            let p = self.cores.get(i).copied().unwrap_or(*c);
            // Kernel time already contains idle time.
            let span = (c.kernel - p.kernel) + (c.user - p.user);
            let busy = (span - (c.idle - p.idle)).max(0);
            busy_all += busy;
            span_all += span.max(0);
            each.push(if span > 0 { (busy as f32 / span as f32 * 100.0).clamp(0.0, 100.0) } else { 0.0 });
        }
        self.cores = raw;
        let total = if span_all > 0 { busy_all as f32 / span_all as f32 * 100.0 } else { 0.0 };
        (total.clamp(0.0, 100.0), each)
    }

    /// The readings on top. Cheap enough to keep up while nobody is looking,
    /// so the last minute is there when they come back.
    pub fn vitals(&mut self) -> Vitals {
        self.tick += 1;
        // First of all, because the work below warms up the chip as well.
        let cpu_temp = self.temp.sample(self.tick);
        let (cpu, threads) = self.read_cores();
        if let crate::app::Temp::Read(t) = cpu_temp {
            self.recent.truncate(59);
            self.recent.insert(0, (cpu, t, self.temp.went_in));
        }
        let now = clock();
        if now >= self.gpu_check {
            let due = std::mem::replace(&mut self.gpu_check, now + if self.gpu.is_some() { 60 } else { 10 } * SECOND);
            if due > 0 && self.gpu.as_ref().is_none_or(|g| g.outdated()) {
                self.gpu = open_gpu();
            }
        }
        let gpu = self.gpu.as_mut().and_then(|g| g.sample());
        if gpu.is_none() && self.gpu.take().is_some() {
            // Driver restarted or the card changed.
            self.look_for_gpu();
        }
        let gpu_temp = self.gpu.as_ref().and_then(|g| g.temperature());
        let (vram_used, vram_total) = self.gpu.as_ref().and_then(|g| g.memory()).unwrap_or_default();
        if let Some(g) = &mut self.gpu {
            // A driver that restarted may not know this handle anymore.
            g.warm |= gpu_temp.is_some();
            self.cold = if g.warm && gpu_temp.is_none() { self.cold + 1 } else { 0 };
            if self.cold >= 5 {
                self.cold = 0;
                self.gpu = open_gpu();
            }
        }
        let mut mem: MEMORYSTATUSEX = unsafe { zeroed() };
        mem.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
        unsafe { GlobalMemoryStatusEx(&mut mem) };
        let total = mem.ullTotalPhys.max(1);
        Vitals {
            cpu,
            threads,
            cpu_temp,
            gpu,
            gpu_temp,
            gpu_hot: self.gpu.as_ref().map_or(85.0, |g| g.hot),
            vram_used,
            vram_total,
            ram_used: total - mem.ullAvailPhys.min(total),
            ram_total: total,
        }
    }

    /// Everything, with one entry per program.
    pub fn everything(&mut self) -> Sample {
        let at = clock() as u64 / 10_000;
        let span = at - std::mem::replace(&mut self.looked, at);
        let vitals = self.vitals();
        let tick = self.tick;
        // What the cores had to give since processes were last read, which may
        // be longer ago than the last look at the cores.
        let cores_now: i64 = self.cores.iter().map(|c| c.kernel + c.user).sum();
        let clock_now = cycle_clock();
        let known = self.cores_then > 0;
        let most = Most {
            cycles: if self.clock_then > 0 { clock_now.saturating_sub(self.clock_then) as f64 * self.cores.len() as f64 } else { 0.0 },
            time: if known { (cores_now - self.cores_then).max(0) as f64 } else { 0.0 },
        };
        (self.cores_then, self.clock_then) = (cores_now, clock_now);

        #[derive(Default)]
        struct Sum {
            count: u32,
            work: Work,
            ram: u64,
            engines: Vec<f32>,
            hidden: bool,
            hung: bool,
            own: bool,
        }
        let mut sums: Map<u32, Sum> = Map::default();
        let mut parts: Vec<Part> = Vec::with_capacity(self.procs.len() + 8);
        let mut works: Vec<Work> = Vec::with_capacity(self.procs.len() + 8);
        let me = unsafe { GetCurrentProcessId() };
        let (mut all, mut mine, mut self_ram) = (Work::default(), Work::default(), 0);
        let mut shot = std::mem::take(&mut self.shot);
        if shot.take() {
            shot.each(|p, name| {
                let pid = p.pid as u32;
                // What's left of a program that already quit has no threads.
                if pid == 0 || (p.threads == 0 && (p.ws == 0 || is_exe(name))) {
                    return;
                }
                let used = Work { cycles: p.cycles, time: p.user + p.kernel };
                // Windows reuses process ids, so the start time has to match.
                let st = match self.procs.get_mut(&pid).filter(|s| s.created == p.created) {
                    Some(s) => s,
                    None => {
                        let program = self.programs.of(pid, name);
                        self.faces.entry(program.id).or_insert_with(|| Task {
                            id: program.id,
                            exe: program.exe.clone(),
                            name: program.short_name().into(),
                            locked: program.locked,
                            shell: program.is_shell(),
                            folders: program.folders().into(),
                            ..Task::default()
                        });
                        // One that started since the last look did all of its
                        // work since then.
                        let work = if known && !self.procs.is_empty() { Work::default() } else { used };
                        self.count += 1;
                        self.procs.insert(pid, Proc { created: p.created, work, app: program.id, seen: 0, id: PART | self.count, slot: 0 });
                        self.procs.get_mut(&pid).expect("just added")
                    }
                };
                let spent = used.since(st.work);
                st.work = used;
                st.seen = tick;
                all.add(spent);
                // The number Task Manager calls Memory.
                let ram = if p.private_ws > 0 { p.private_ws } else { p.ws as u64 };
                st.slot = parts.len();
                parts.push(Part { id: st.id, of: st.app, pid, created: p.created, now: app::Use { ram, gpu: Some(0.0), ..Default::default() }, ..Default::default() });
                works.push(spent);
                let sum = sums.entry(st.app).or_default();
                sum.count += 1;
                sum.work.add(spent);
                sum.ram += ram;
                if pid == me {
                    sum.own = true;
                    (mine, self_ram) = (spent, ram);
                }
            });
            self.procs.retain(|_, p| p.seen == tick);
        }
        self.shot = shot;

        let procs = &self.procs;
        if let Some(g) = &mut self.gpu {
            g.processes(
                procs.keys().copied(),
                |pid| procs.get(&pid).map(|p| p.created),
                |pid, u| {
                    let Some(p) = procs.get(&pid) else { return };
                    let (Some(sum), Some(part)) = (sums.get_mut(&p.app), parts.get_mut(p.slot)) else { return };
                    match u {
                        Use::Hidden => {
                            sum.hidden = true;
                            part.now.gpu = None;
                        }
                        Use::Engines(e) => {
                            part.now.gpu = Some(e.iter().copied().fold(0.0, f32::max).min(100.0));
                            // Some of its processes may come without numbers.
                            sum.engines.resize(sum.engines.len().max(e.len()), 0.0);
                            sum.engines.iter_mut().zip(e).for_each(|(a, b)| *a += b);
                        }
                    }
                },
            );
        }
        for pid in frozen() {
            let Some(p) = procs.get(&pid) else { continue };
            if let (Some(sum), Some(part)) = (sums.get_mut(&p.app), parts.get_mut(p.slot)) {
                sum.hung = true;
                part.hung = pid != me;
            }
        }

        let share = most.share(all);
        self.both = (all.cycles as f64 / most.cycles.max(1.0) * 100.0, all.time as f64 / most.time.max(1.0) * 100.0);
        let total = vitals.ram_total.max(1);
        for (p, w) in parts.iter_mut().zip(works) {
            p.now.cpu = share(w);
            p.ram_pct = p.now.ram as f32 / total as f32 * 100.0;
        }
        let tasks = sums
            .into_iter()
            .filter_map(|(id, s)| {
                let face = self.faces.get(&id)?;
                let gpu = s.engines.iter().copied().fold(0.0, f32::max).min(100.0);
                Some(Task {
                    count: s.count,
                    // A program Windows won't open up about might be busy, so
                    // zero would be a guess.
                    now: app::Use { cpu: share(s.work), ram: s.ram, gpu: (!s.hidden || gpu > 0.0).then_some(gpu), all: 0.0 },
                    ram_pct: s.ram as f32 / total as f32 * 100.0,
                    locked: face.locked || s.own,
                    own: s.own,
                    hung: s.hung && !s.own,
                    ..face.clone()
                })
            })
            .collect();
        Sample { at, span, vitals, tasks, parts, self_cpu: share(mine), self_ram }
    }

    /// What the processes of open programs are for: the title of their window,
    /// the services they run, or else how they were started.
    pub fn words(&mut self) -> Vec<(u32, Arc<str>)> {
        let open = &self.open;
        let shown: Vec<(u32, &Proc)> = self.procs.iter().filter(|p| open.contains(&p.1.app)).map(|p| (*p.0, p.1)).collect();
        // Titles change all the time. The rest never does.
        let known = &mut self.about;
        known.retain(|id, _| shown.iter().any(|p| p.1.id == *id));
        if shown.iter().any(|p| !known.contains_key(&p.1.id)) {
            let hosts: Vec<u32> = open.iter().copied().filter(|&id| self.programs.get(id).is_some_and(|p| p.exe.eq_ignore_ascii_case("svchost.exe"))).collect();
            let services = if hosts.is_empty() { Map::default() } else { services() };
            for (pid, p) in &shown {
                known.entry(p.id).or_insert_with(|| match services.get(pid) {
                    Some(s) if hosts.contains(&p.app) => s.as_str().into(),
                    _ => command_line(*pid).and_then(|l| crate::words::purpose(&l)).unwrap_or_default().into(),
                });
            }
        }
        let titles = if shown.is_empty() { Map::default() } else { titles() };
        shown.iter().map(|(pid, p)| (p.id, titles.get(pid).cloned().unwrap_or_else(|| known[&p.id].clone()))).collect()
    }

    /// Lets go of everything only the task list needs.
    pub fn rest(&mut self) {
        self.shot = Snapshot::default();
        if let Some(g) = &mut self.gpu {
            g.rest();
        }
    }

    pub fn report(&self) -> String {
        format!(
            "bobamanager {}\nwindows: build {}\ncpu: {}, {} threads\nload by cycles: {:.2}%, by times: {:.2}%\nadmin: {}\npawnio: {}\nload and cpu temperature (lowest-highest), newest first:{}\nengines: {:?}\n{}",
            env!("CARGO_PKG_VERSION"),
            api::build(),
            cpu_brand(),
            self.cores.len(),
            self.both.0,
            self.both.1,
            is_admin(),
            self.temp.status(),
            self.recent.iter().map(|(cpu, t, l)| format!(" {cpu:.0}%/{t:.0}({:.0}-{:.0})", l.low, l.high)).collect::<String>(),
            self.gpu.as_ref().map(|g| g.engines.iter().map(|v| v.round()).collect::<Vec<_>>()),
            gpu::report(api::kmt())
        )
    }
}

/// Processes with a visible window that has stopped answering Windows.
fn frozen() -> Vec<u32> {
    unsafe extern "system" fn each(h: HWND, out: LPARAM) -> i32 {
        // Store apps that Windows put to sleep don't answer either, but their
        // windows are cloaked.
        if IsWindowVisible(h) != 0 && IsHungAppWindow(h) != 0 && !api::cloaked(h) {
            // Windows puts a stand-in over a frozen window.
            let real = api::behind_ghost(h);
            let mut pid = 0;
            GetWindowThreadProcessId(if real.is_null() { h } else { real }, &mut pid);
            (*(out as *mut Vec<u32>)).push(pid);
        }
        1
    }
    let mut out: Vec<u32> = Vec::new();
    unsafe { EnumWindows(Some(each), &mut out as *mut Vec<u32> as LPARAM) };
    out
}

/// The title of each process' front window, for those that have one.
fn titles() -> Map<u32, Arc<str>> {
    unsafe extern "system" fn each(h: HWND, out: LPARAM) -> i32 {
        if IsWindowVisible(h) != 0 && GetWindow(h, GW_OWNER).is_null() && !api::cloaked(h) {
            let mut text = [0u16; 160];
            let n = InternalGetWindowText(h, text.as_mut_ptr(), text.len() as i32).max(0) as usize;
            let title = String::from_utf16_lossy(&text[..n]);
            if !title.trim().is_empty() {
                let mut pid = 0;
                GetWindowThreadProcessId(h, &mut pid);
                // They come front to back.
                (*(out as *mut Map<u32, Arc<str>>)).entry(pid).or_insert_with(|| title.trim().into());
            }
        }
        1
    }
    let mut out: Map<u32, Arc<str>> = Map::default();
    unsafe { EnumWindows(Some(each), &raw mut out as LPARAM) };
    out
}

/// The services that run in each process.
fn services() -> Map<u32, String> {
    use windows_sys::Win32::System::Services::*;
    let mut out: Map<u32, String> = Map::default();
    unsafe {
        let m = OpenSCManagerW(null(), null(), SC_MANAGER_ENUMERATE_SERVICE);
        if m.is_null() {
            return out;
        }
        let mut buf: Vec<u64> = Vec::new();
        for _ in 0..4 {
            let (size, mut need, mut n, mut from) = ((buf.len() * 8) as u32, 0u32, 0u32, 0u32);
            let ok = EnumServicesStatusExW(m, SC_ENUM_PROCESS_INFO, SERVICE_WIN32, SERVICE_ACTIVE, buf.as_mut_ptr().cast(), size, &mut need, &mut n, &mut from, null());
            if ok != 0 {
                for s in std::slice::from_raw_parts(buf.as_ptr().cast::<ENUM_SERVICE_STATUS_PROCESSW>(), n as usize) {
                    let name = text_at(s.lpDisplayName);
                    let all = out.entry(s.ServiceStatusProcess.dwProcessId).or_default();
                    if !all.is_empty() {
                        all.push_str(", ");
                    }
                    all.push_str(&name);
                }
                break;
            }
            if GetLastError() != ERROR_MORE_DATA {
                break;
            }
            // One may start between two calls, so leave some room.
            buf = vec![0; (size + need) as usize / 8 + 512];
        }
        CloseServiceHandle(m);
    }
    out
}

/// Text that ends with a NUL.
unsafe fn text_at(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let n = (0..1024).find(|&i| *p.add(i) == 0).unwrap_or(0);
    String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
}

/// Text that follows its own length and address, all in one buffer.
fn text_in(buf: &[u64]) -> Option<String> {
    let (len, at) = ((buf.first()? & 0xFFFF) as usize, *buf.get(1)? as usize);
    let from = at.checked_sub(buf.as_ptr() as usize).filter(|f| f % 2 == 0 && f + len <= buf.len() * 8)?;
    Some(String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<u16>().add(from / 2), len / 2) }))
}

/// What a process was started with. Windows only tells about the user's own.
fn command_line(pid: u32) -> Option<String> {
    const COMMAND_LINE: i32 = 60;
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut buf = vec![0u64; 512];
        let mut out = None;
        for _ in 0..2 {
            let (size, mut need) = ((buf.len() * 8) as u32, 0u32);
            let st = NtQueryInformationProcess(h, COMMAND_LINE, buf.as_mut_ptr().cast(), size, &mut need);
            if st >= 0 {
                out = text_in(&buf);
                break;
            }
            if need <= size || need > 1 << 20 {
                break;
            }
            buf = vec![0; need as usize / 8 + 1];
        }
        CloseHandle(h);
        out
    }
}

/// Ends one process of a program.
pub fn end_part(program: &Program, pid: u32, created: i64) -> EndResult {
    let me = unsafe { GetCurrentProcessId() };
    if program.locked || pid <= 4 || pid == me {
        return EndResult::Denied { ended: 0 };
    }
    let (mut mine, mut its) = (0, 0);
    if unsafe { ProcessIdToSessionId(me, &mut mine) != 0 && ProcessIdToSessionId(pid, &mut its) != 0 } && its != mine && its != 0 {
        return EndResult::Others { ended: 0 };
    }
    match unsafe { end_one(pid, created, program.exit_code()) } {
        Told::Refused => EndResult::Denied { ended: 0 },
        Told::Gone => EndResult::Gone,
        Told::Leaving(h) => {
            let gone = unsafe { WaitForSingleObject(h, 5000) == WAIT_OBJECT_0 };
            unsafe { CloseHandle(h) };
            if program.is_shell() {
                bring_back_shell();
            }
            if gone { EndResult::Ended(1) } else { EndResult::Slow }
        }
    }
}

/// Ends every process of a program, working from a fresh list so nothing that
/// started or stopped in the meantime is missed or mistaken.
pub fn end(program: &Program) -> EndResult {
    let me = unsafe { GetCurrentProcessId() };
    let mut shot = Snapshot::default();
    if program.locked || !shot.take() {
        return EndResult::Denied { ended: 0 };
    }
    let mut session = 0;
    unsafe { ProcessIdToSessionId(me, &mut session) };
    let mut all: Vec<(u32, i64)> = Vec::new();
    let mut others = 0;
    shot.each(|p, name| {
        let pid = p.pid as u32;
        if pid > 4 && pid != me && p.threads > 0 && program.runs_in(pid, name) {
            // Leave alone what someone else who's signed in is running.
            if p.session == session || p.session == 0 {
                all.push((pid, p.created));
            } else {
                others += 1;
            }
        }
    });
    drop(shot);
    // Oldest first, so a program's main process goes before the ones it would
    // otherwise start again.
    all.sort_by_key(|p| p.1);
    let code = program.exit_code();
    let (mut leaving, mut denied, mut gone) = (Vec::new(), 0, 0);
    for (pid, created) in all {
        match unsafe { end_one(pid, created, code) } {
            Told::Leaving(h) => leaving.push(h),
            Told::Refused => denied += 1,
            Told::Gone => gone += 1,
        }
    }
    // Some leave by themselves when the main one does, and count as well.
    let ended = if leaving.is_empty() { 0 } else { leaving.len() as u32 + gone };
    // All take a moment to go, and until then they'd still be in the list.
    let until = clock() + 5 * SECOND;
    let mut slow = false;
    for h in leaving {
        unsafe {
            slow |= WaitForSingleObject(h, ((until - clock()) / 10_000).max(0) as u32) != WAIT_OBJECT_0;
            CloseHandle(h);
        }
    }
    if program.is_shell() && ended > 0 {
        bring_back_shell();
        return EndResult::Restarted;
    }
    if slow {
        return EndResult::Slow;
    }
    match (ended, denied, others) {
        (0, 0, 0) => EndResult::Gone,
        (n, 0, 0) => EndResult::Ended(n),
        (n, 0, _) => EndResult::Others { ended: n },
        (n, ..) => EndResult::Denied { ended: n },
    }
}

/// Windows restarts the shell by itself. If it doesn't, do it here, because
/// without one there's no taskbar.
fn bring_back_shell() {
    for _ in 0..30 {
        std::thread::sleep(std::time::Duration::from_millis(200));
        if !unsafe { GetShellWindow() }.is_null() {
            return;
        }
    }
    api::explore("");
}

/// What came of telling a process to end.
enum Told {
    /// On its way out. The handle tells when it's gone.
    Leaving(HANDLE),
    Refused,
    Gone,
}

unsafe fn end_one(pid: u32, created: i64, code: u32) -> Told {
    let h = OpenProcess(PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, 0, pid);
    if h.is_null() {
        return if GetLastError() == ERROR_INVALID_PARAMETER { Told::Gone } else { Told::Refused };
    }
    let quit = || WaitForSingleObject(h, 0) == WAIT_OBJECT_0;
    let mut t: [FILETIME; 4] = zeroed();
    let [c, e, k, u] = &mut t;
    let timed = GetProcessTimes(h, c, e, k, u) != 0;
    let started = (t[0].dwHighDateTime as i64) << 32 | t[0].dwLowDateTime as i64;
    let (mut critical, mut n) = (1u32, 0u32);
    let vital = match NtQueryInformationProcess(h, BREAK_ON_TERMINATION, (&raw mut critical).cast(), 4, &mut n) {
        s if s >= 0 => critical != 0,
        // This Windows has never heard of vital processes.
        STATUS_NOT_IMPLEMENTED | STATUS_INVALID_INFO_CLASS => false,
        _ => true,
    };
    let r = if quit() || (timed && started != created) {
        // Windows reuses process ids, so it has to be the very same one.
        Told::Gone
    } else if !timed || vital {
        // Without a clear answer on whether Windows survives this, don't.
        Told::Refused
    } else if TerminateProcess(h, code) != 0 || quit() {
        return Told::Leaving(h);
    } else {
        Told::Refused
    };
    CloseHandle(h);
    r
}

pub fn is_admin() -> bool {
    unsafe {
        let mut tok = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok) == 0 {
            return false;
        }
        let (mut e, mut n): (TOKEN_ELEVATION, u32) = (zeroed(), 0);
        let ok = GetTokenInformation(
            tok,
            TokenElevation,
            (&mut e as *mut TOKEN_ELEVATION).cast(),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut n,
        );
        CloseHandle(tok);
        ok != 0 && e.TokenIsElevated != 0
    }
}

fn cpu_brand() -> String {
    if __cpuid(0x8000_0000).eax < 0x8000_0004 {
        return String::new();
    }
    let mut b = Vec::with_capacity(48);
    for leaf in 0x8000_0002u32..=0x8000_0004 {
        let r = __cpuid(leaf);
        for v in [r.eax, r.ebx, r.ecx, r.edx] {
            b.extend(v.to_le_bytes());
        }
    }
    String::from_utf8_lossy(&b).trim_matches(['\0', ' ']).to_owned()
}

/// "AMD Ryzen 5 7600X 6-Core Processor" becomes "Ryzen 5 7600X".
fn tidy_cpu(brand: &str) -> String {
    let s = gpu::tidy(brand);
    let s = [" w/", " with ", " @"].iter().fold(s.as_str(), |s, cut| s.split(cut).next().unwrap_or(""));
    s.split(' ')
        .filter(|w| !w.ends_with("-Core") && !matches!(*w, "Processor" | "CPU"))
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn machine() -> Machine {
    let admin = is_admin();
    if admin {
        api::debug_privilege();
    }
    Machine { cpu: tidy_cpu(&cpu_brand()), gpu: String::new(), admin, cpu_hot: temp::hot() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn command_lines_come_out_whole() {
        let line: Vec<u16> = "srcds.exe -console +map gm_construct".encode_utf16().collect();
        let mut buf = vec![0u64; 32];
        let at = buf.as_ptr() as u64 + 16;
        (buf[0], buf[1]) = (line.len() as u64 * 2 | 0xFF << 16, at);
        unsafe { std::ptr::copy_nonoverlapping(line.as_ptr(), buf.as_mut_ptr().add(2).cast(), line.len()) };
        assert_eq!(text_in(&buf).unwrap(), "srcds.exe -console +map gm_construct");
        // Anything that points elsewhere is refused.
        for (len, to) in [(500, at), (10, at - 32), (10, at + 1), (10, 0), (10, u64::MAX - 3)] {
            (buf[0], buf[1]) = (len, to);
            assert_eq!(text_in(&buf), None);
        }
        assert_eq!(text_in(&[]), None);
    }

    #[test]
    fn processes_get_told_apart() {
        let mut s = Sampler::new(Arc::default());
        s.everything();
        let r = s.everything();
        let me = unsafe { GetCurrentProcessId() };
        let mine = r.parts.iter().find(|p| p.pid == me).unwrap();
        let of = r.tasks.iter().find(|t| t.id == mine.of).unwrap();
        assert!(of.own && mine.id & PART != 0 && of.id & PART == 0 && mine.now.ram > 0);
        for t in &r.tasks {
            assert_eq!(r.parts.iter().filter(|p| p.of == t.id).count(), t.count as usize, "{}", t.exe);
            assert_eq!(r.parts.iter().filter(|p| p.of == t.id).map(|p| p.now.ram).sum::<u64>(), t.now.ram, "{}", t.exe);
        }
        // Their numbers stay the same, and only open programs are looked into.
        let again = s.everything();
        assert!(r.parts.iter().all(|p| again.parts.iter().all(|q| q.pid != p.pid || q.created != p.created || q.id == p.id)));
        assert!(s.words().is_empty());
        s.open = vec![mine.of];
        assert!(s.words().iter().all(|w| w.0 == mine.id));
    }

    #[test]
    fn services_and_windows_say_what_a_process_is_for() {
        let all = services();
        assert!(all.iter().any(|s| *s.0 > 4 && s.1.len() > 2), "{all:?}");
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        let title: Vec<u16> = " bobamanager test window \0".encode_utf16().collect();
        unsafe {
            let h = CreateWindowExW(0, class.as_ptr(), title.as_ptr(), WS_OVERLAPPEDWINDOW | WS_VISIBLE, 0, 0, 200, 100, null_mut(), null_mut(), null_mut(), null());
            let titles = titles();
            DestroyWindow(h);
            assert_eq!(titles.get(&GetCurrentProcessId()).map(|t| &**t), Some("bobamanager test window"));
        }
    }

    #[test]
    fn cpu_names_are_short() {
        assert_eq!(tidy_cpu("AMD Ryzen 5 7600X 6-Core Processor"), "Ryzen 5 7600X");
        assert_eq!(tidy_cpu("Intel(R) Core(TM) i7-12700K CPU @ 3.60GHz"), "Core i7-12700K");
        assert_eq!(tidy_cpu("AMD Ryzen 7 5800H with Radeon Graphics"), "Ryzen 7 5800H");
    }

    #[test]
    fn cycles_count_unless_they_make_no_sense() {
        let most = Most { cycles: 1000.0, time: 1000.0 };
        // A short burst that the times missed.
        assert_eq!(most.share(Work { cycles: 30, time: 0 })(Work { cycles: 30, time: 0 }), 3.0);
        assert_eq!(most.share(Work { cycles: 500, time: 480 })(Work { cycles: 250, time: 100 }), 25.0);
        // This processor counts something else entirely.
        assert_eq!(most.share(Work { cycles: 5000, time: 480 })(Work { cycles: 2500, time: 100 }), 10.0);
        // Neither does one that hardly counts anything.
        assert_eq!(most.share(Work { cycles: 1, time: 190 })(Work { cycles: 1, time: 190 }), 19.0);
        // Wine doesn't count cycles.
        assert_eq!(most.share(Work { cycles: 0, time: 480 })(Work { cycles: 0, time: 100 }), 10.0);
        // The first look has nothing to compare with.
        assert_eq!(Most::default().share(Work { cycles: 9, time: 9 })(Work { cycles: 9, time: 9 }), 0.0);
    }

    fn ping() -> std::process::Child {
        std::process::Command::new("ping")
            .args(["-n", "60", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap()
    }

    #[test]
    fn finds_and_ends_a_real_process() {
        let programs = Arc::new(Programs::default());
        let mut s = Sampler::new(programs.clone());
        let (mut a, mut b) = (ping(), ping());
        std::thread::sleep(Duration::from_millis(400));
        let shot = s.everything();
        let t = shot.tasks.iter().find(|t| t.exe.eq_ignore_ascii_case("ping.exe")).expect("listed").clone();
        assert!(t.now.ram > 0 && !t.locked && t.count >= 2);
        let p = programs.get(t.id).unwrap();
        assert_eq!(end(&p), EndResult::Ended(t.count));
        assert!(!s.everything().tasks.iter().any(|o| o.id == t.id), "gone means gone");
        assert!(!a.wait().unwrap().success() && !b.wait().unwrap().success());
        assert_eq!(end(&p), EndResult::Gone);
        let own = shot.tasks.iter().find(|t| t.own).expect("sees itself");
        assert!(own.locked, "whatever its file is called");
        assert_eq!(end(&programs.get(own.id).unwrap()), EndResult::Gone, "never ends itself");
    }

    #[test]
    fn programs_that_share_a_name_stay_apart() {
        let dir = std::env::temp_dir().join(format!("boba-{}", std::process::id()));
        let from = format!(r"{}\System32\ping.exe", std::env::var("SystemRoot").unwrap());
        let run = |sub: &str| {
            let d = dir.join(sub);
            std::fs::create_dir_all(&d).unwrap();
            let exe = d.join("launcher.exe");
            std::fs::copy(&from, &exe).unwrap();
            std::process::Command::new(exe).args(["-n", "60", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap()
        };
        let (mut a, mut b) = (run("one"), run("two"));
        std::thread::sleep(Duration::from_millis(400));
        let programs = Arc::new(Programs::default());
        let shot = Sampler::new(programs.clone()).everything();
        let found: Vec<_> = shot.tasks.iter().filter(|t| &*t.exe == "launcher.exe").collect();
        assert_eq!(found.len(), 2);
        assert_eq!(end(&programs.get(found[0].id).unwrap()), EndResult::Ended(1));
        std::thread::sleep(Duration::from_millis(200));
        let left = [a.try_wait().unwrap().is_none(), b.try_wait().unwrap().is_none()];
        assert_eq!(left.iter().filter(|l| **l).count(), 1, "only the chosen one ends");
        let _ = (a.kill(), b.kill(), a.wait(), b.wait());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn cpu_load_tracks_a_busy_thread() {
        let mut s = Sampler::new(Arc::new(Programs::default()));
        s.everything();
        let start = std::time::Instant::now();
        let mut t: [FILETIME; 4] = unsafe { zeroed() };
        let [c, e, k, u] = &mut t;
        unsafe { GetProcessTimes(GetCurrentProcess(), c, e, k, u) };
        let before = t[2..].iter().map(|t| (t.dwHighDateTime as i64) << 32 | t.dwLowDateTime as i64).sum::<i64>();
        let until = std::time::Instant::now() + Duration::from_millis(1500);
        std::thread::spawn(move || while std::time::Instant::now() < until {});
        // Looking at the cores in between must not skew the processes' share.
        std::thread::sleep(Duration::from_millis(500));
        s.vitals();
        std::thread::sleep(Duration::from_millis(500));
        let shot = s.everything();
        // Ask Windows directly what this process got, since a busy machine
        // may not have had a whole core for it.
        let mut t: [FILETIME; 4] = unsafe { zeroed() };
        let [c, e, k, u] = &mut t;
        unsafe { GetProcessTimes(GetCurrentProcess(), c, e, k, u) };
        let used = t[2..].iter().map(|t| (t.dwHighDateTime as i64) << 32 | t.dwLowDateTime as i64).sum::<i64>() - before;
        let want = used as f32 / (start.elapsed().as_nanos() as f32 / 100.0) / shot.vitals.threads.len() as f32 * 100.0;
        assert!((shot.self_cpu - want).abs() < want * 0.3 + 1.0, "{} vs {want}", shot.self_cpu);
        assert!(shot.vitals.ram_used > 0 && shot.vitals.ram_used < shot.vitals.ram_total);
    }
}
