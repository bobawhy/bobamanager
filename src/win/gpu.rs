//! GPU load and temperature straight from the Windows graphics kernel, the
//! same source Task Manager uses. Works for AMD, Nvidia and Intel alike.
//!
//! The accounting follows System Informer: each engine keeps a running total
//! of busy time in 100 ns units, so load is the change divided by the time
//! that passed.
//!
//! That total misses the work of cards that schedule themselves ("hardware
//! accelerated GPU scheduling"). For those, Windows' counters have it all.

use super::api::{EnumProcesses, Kmt, Perf};
use super::counters::Counters;
use super::narrow;
use crate::hash::Map;
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use windows_sys::Wdk::Graphics::Direct3D::*;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, LUID, STATUS_BUFFER_TOO_SMALL};
use windows_sys::Win32::System::Threading::*;

/// Busy time of one engine and when it was read, both in 100 ns units.
#[derive(Clone, Copy, Default)]
pub struct Meter {
    busy: i64,
    at: i64,
}

impl Meter {
    /// Load since the last reading, 0 to 100. The first reading, a failed one
    /// and a counter that went backwards all just start over.
    pub fn read(&mut self, busy: Option<i64>, now: i64) -> f32 {
        let Some(busy) = busy.filter(|b| *b >= 0) else {
            *self = Meter::default();
            return 0.0;
        };
        let last = std::mem::replace(self, Meter { busy, at: now });
        if last.at == 0 || now <= last.at || busy < last.busy {
            return 0.0;
        }
        ((busy - last.busy) as f32 / (now - last.at) as f32 * 100.0).min(100.0)
    }
}

struct User {
    created: i64,
    handle: HANDLE,
    meters: Vec<Meter>,
    /// Readings in a row without any work, and when it was last checked.
    quiet: u8,
    checked: i64,
    seen: u64,
}

impl Drop for User {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe { CloseHandle(self.handle) };
        }
    }
}

/// What one process did on each engine, or that Windows wouldn't say.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Use<'a> {
    Engines(&'a [f32]),
    Hidden,
}

pub struct Gpu {
    k: &'static Kmt,
    adapter: u32,
    luid: LUID,
    pub nodes: u32,
    pub name: String,
    total: Vec<Meter>,
    /// Work Windows itself did, which belongs to no ordinary process.
    system: Vec<Meter>,
    system_load: Vec<f32>,
    pub engines: Vec<f32>,
    /// Degrees from which this card counts as hot.
    pub hot: f32,
    /// It has given its temperature before.
    pub warm: bool,
    /// Parts its memory comes in, and how much of its own it has.
    segments: u32,
    vram: u64,
    users: Map<u32, User>,
    ids: Vec<u32>,
    tick: u64,
    clock: fn() -> i64,
    perf: Option<&'static Perf>,
    /// Open while some of the load can't be explained otherwise.
    counters: Option<Counters>,
    /// Readings in a row that the counters weren't needed for.
    explained: u8,
    /// Load that no process owned up to in the last look.
    unexplained: f32,
    /// The card schedules itself, so all loads come from these counters.
    alone: bool,
    all: Option<Counters>,
    /// What they said last, by process and engine.
    by: Map<u32, Vec<f32>>,
    /// Readings in a row without any 3D work.
    still: u32,
}

unsafe fn query<T>(k: &Kmt, adapter: u32, kind: KMTQUERYADAPTERINFOTYPE, out: &mut T) -> i32 {
    let mut q: D3DKMT_QUERYADAPTERINFO = zeroed();
    q.hAdapter = adapter;
    q.Type = kind;
    q.pPrivateDriverData = out as *mut T as *mut c_void;
    q.PrivateDriverDataSize = size_of::<T>() as u32;
    (k.query)(&mut q)
}

struct Found {
    handle: u32,
    luid: LUID,
    name: String,
    flags: u32,
    vram: u64,
    nodes: u32,
    segments: u32,
}

unsafe fn adapters(k: &Kmt) -> Result<Vec<Found>, i32> {
    let mut e: D3DKMT_ENUMADAPTERS2 = zeroed();
    let st = (k.adapters)(&mut e);
    if st < 0 {
        return Err(st);
    }
    let mut list = vec![zeroed::<D3DKMT_ADAPTERINFO>(); e.NumAdapters as usize + 4];
    e.NumAdapters = list.len() as u32;
    e.pAdapters = list.as_mut_ptr();
    let st = (k.adapters)(&mut e);
    if st < 0 {
        return Err(st);
    }
    list.truncate(e.NumAdapters as usize);
    Ok(list
        .iter()
        .map(|a| {
            let mut kind: D3DKMT_ADAPTERTYPE = zeroed();
            query(k, a.hAdapter, KMTQAITYPE_ADAPTERTYPE, &mut kind);
            let mut mem: D3DKMT_SEGMENTSIZEINFO = zeroed();
            query(k, a.hAdapter, KMTQAITYPE_GETSEGMENTSIZE, &mut mem);
            let mut reg: Box<D3DKMT_ADAPTERREGISTRYINFO> = Box::new(zeroed());
            query(k, a.hAdapter, KMTQAITYPE_ADAPTERREGISTRYINFO, &mut *reg);
            let mut q: D3DKMT_QUERYSTATISTICS = zeroed();
            q.Type = D3DKMT_QUERYSTATISTICS_ADAPTER;
            q.AdapterLuid = a.AdapterLuid;
            let ok = (k.statistics)(&raw mut q) >= 0;
            let (nodes, segments) = if ok { (q.QueryResult.AdapterInformation.NodeCount, q.QueryResult.AdapterInformation.NbSegments) } else { (0, 0) };
            Found {
                handle: a.hAdapter,
                luid: a.AdapterLuid,
                name: narrow(&reg.AdapterString),
                flags: kind.Anonymous.Value,
                vram: mem.DedicatedVideoMemorySize,
                nodes,
                segments,
            }
        })
        .collect())
}

/// Where a card starts to run hot: what its driver calls a warning, or ten
/// degrees below its limit. AMD gives whole degrees, others tenths.
unsafe fn hot(k: &Kmt, adapter: u32) -> f32 {
    let mut p: D3DKMT_ADAPTER_PERFDATACAPS = zeroed();
    let ok = query(k, adapter, KMTQAITYPE_ADAPTERPERFDATA_CAPS, &mut p) >= 0;
    let degrees = |v: u32| if v >= 400 { v as f32 / 10.0 } else { v as f32 };
    let (warn, max) = (degrees(p.TemperatureWarning), degrees(p.TemperatureMax));
    match (ok, warn, max) {
        (true, w, _) if (70.0..=105.0).contains(&w) => w,
        (true, _, m) if (80.0..=115.0).contains(&m) => m - 10.0,
        _ => 85.0,
    }
}

const RENDER: u32 = 1;
const SOFTWARE: u32 = 4;

/// The card with the most memory of its own. The others are closed again.
unsafe fn best(k: &Kmt) -> Option<Found> {
    let mut best: Option<Found> = None;
    for a in adapters(k).ok()? {
        let real = a.flags & RENDER != 0 && a.flags & SOFTWARE == 0 && a.nodes > 0;
        let lost = if real && best.as_ref().is_none_or(|b| a.vram > b.vram) { best.replace(a) } else { Some(a) };
        if let Some(a) = lost {
            (k.close)(&D3DKMT_CLOSEADAPTER { hAdapter: a.handle });
        }
    }
    best
}

/// Whether the card schedules its own work.
unsafe fn alone(k: &Kmt, adapter: u32) -> bool {
    const ENABLED: u32 = 2;
    let mut caps = 0u32;
    query(k, adapter, KMTQAITYPE_WDDM_2_7_CAPS, &mut caps) >= 0 && caps & ENABLED != 0
}

/// Drops vendor prefixes and marks that only add noise.
pub fn tidy(name: &str) -> String {
    let mut s = name.replace("(R)", "").replace("(TM)", "").replace("(tm)", "");
    for p in ["AMD ", "NVIDIA ", "Intel "] {
        if let Some(rest) = s.trim_start().strip_prefix(p) {
            s = rest.to_owned();
        }
    }
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Gpu {
    /// Picks the card with the most memory of its own, so a Ryzen's built-in
    /// graphics never wins over a real one.
    pub fn open(k: &'static Kmt, perf: Option<&'static Perf>, clock: fn() -> i64) -> Option<Gpu> {
        unsafe {
            let a = best(k)?;
            let n = a.nodes.min(64) as usize;
            let mut g = Gpu {
                k,
                adapter: a.handle,
                luid: a.luid,
                nodes: n as u32,
                name: tidy(&a.name),
                total: vec![Meter::default(); n],
                system: vec![Meter::default(); n],
                system_load: vec![0.0; n],
                engines: vec![0.0; n],
                hot: hot(k, a.handle),
                warm: false,
                segments: a.segments.min(64),
                vram: a.vram,
                users: Map::default(),
                ids: Vec::new(),
                tick: 0,
                clock,
                perf,
                counters: None,
                explained: 0,
                unexplained: 0.0,
                alone: alone(k, a.handle),
                all: None,
                by: Map::default(),
                still: 0,
            };
            g.sample();
            Some(g)
        }
    }

    /// True when another card would be picked today, for example because the
    /// real one just got its driver.
    pub fn outdated(&self) -> bool {
        let Some(a) = (unsafe { best(self.k) }) else { return false };
        unsafe { (self.k.close)(&D3DKMT_CLOSEADAPTER { hAdapter: a.handle }) };
        (a.luid.LowPart, a.luid.HighPart) != (self.luid.LowPart, self.luid.HighPart)
    }

    /// Busy time of one engine: everyone's, and Windows' own share of it.
    unsafe fn node(&self, node: u32) -> Option<(i64, i64)> {
        let mut q: D3DKMT_QUERYSTATISTICS = zeroed();
        q.Type = D3DKMT_QUERYSTATISTICS_NODE;
        q.AdapterLuid = self.luid;
        q.Anonymous.QueryNode.NodeId = node;
        ((self.k.statistics)(&raw mut q) >= 0).then(|| {
            let n = q.QueryResult.NodeInformation;
            (n.GlobalInformation.RunningTime, n.SystemInformation.RunningTime)
        })
    }

    unsafe fn process_node(&self, process: HANDLE, node: u32) -> Option<i64> {
        let mut q: D3DKMT_QUERYSTATISTICS = zeroed();
        q.Type = D3DKMT_QUERYSTATISTICS_PROCESS_NODE;
        q.AdapterLuid = self.luid;
        q.hProcess = process;
        q.Anonymous.QueryProcessNode.NodeId = node;
        ((self.k.statistics)(&raw mut q) >= 0).then(|| q.QueryResult.ProcessNodeInformation.RunningTime)
    }

    /// Load of the busiest engine, 0 to 100. `None` means the card went away.
    pub fn sample(&mut self) -> Option<f32> {
        self.tick += 1;
        let mut answered = false;
        for n in 0..self.nodes as usize {
            let t = unsafe { self.node(n as u32) };
            let now = (self.clock)();
            answered |= t.is_some();
            self.engines[n] = self.total[n].read(t.map(|t| t.0), now);
            self.system_load[n] = self.system[n].read(t.map(|t| t.1), now);
        }
        self.count();
        answered.then(|| self.engines.iter().copied().fold(0.0, f32::max))
    }

    /// Takes the loads from the counters if this card needs that. Not every
    /// driver says so, but with a desktop to draw, the 3D engine never rests
    /// for long. When it seems to, the counters get asked now and then.
    fn count(&mut self) {
        self.still = if self.engines.first().is_some_and(|&l| l > 0.0) { 0 } else { self.still.saturating_add(1) };
        if !self.alone && !(5..8).contains(&(self.still % 64)) {
            self.all = None;
            return;
        }
        if self.all.is_none() {
            self.all = self.perf.and_then(Counters::open);
        }
        let (nodes, card) = (self.nodes as usize, self.card());
        let by = &mut self.by;
        by.clear();
        let ok = self.all.as_mut().is_some_and(|c| {
            c.read(card, |_| Some(0), |pid, engine, load| {
                if (engine as usize) < nodes {
                    by.entry(pid).or_insert_with(|| vec![0.0; nodes])[engine as usize] += load;
                }
            })
        });
        let mut sum = vec![0.0f32; nodes];
        for load in by.values() {
            sum.iter_mut().zip(load).for_each(|(a, b)| *a += b);
        }
        self.alone |= ok && sum.first().is_some_and(|&l| l > 1.0);
        if ok && self.alone {
            self.engines.iter_mut().zip(sum).for_each(|(e, s)| *e = s.min(100.0));
        }
    }

    /// The card's id, the way the counters spell it.
    fn card(&self) -> u64 {
        (self.luid.HighPart as u32 as u64) << 32 | self.luid.LowPart as u64
    }

    /// Asks Windows which processes use this card at all. Without that list,
    /// everyone is a candidate.
    fn list(&mut self) -> bool {
        let Some(f) = self.k.processes else { return false };
        for _ in 0..4 {
            let mut e = EnumProcesses { luid: self.luid, ids: self.ids.as_mut_ptr(), count: self.ids.len() };
            let st = unsafe { f(&mut e) };
            if st == STATUS_BUFFER_TOO_SMALL {
                self.ids.resize(e.count + 32, 0);
                continue;
            }
            if st >= 0 && e.count <= self.ids.len() {
                self.ids.truncate(e.count);
                return true;
            }
            return false;
        }
        false
    }

    /// Reads what each process did since last time. `known` gives a process'
    /// start time, or `None` if it isn't running.
    pub fn processes(
        &mut self,
        everyone: impl Iterator<Item = u32>,
        known: impl Fn(u32) -> Option<i64>,
        mut found: impl FnMut(u32, Use),
    ) {
        if self.alone && self.all.is_some() {
            for (&pid, load) in self.by.iter().filter(|p| known(*p.0).is_some()) {
                found(pid, Use::Engines(load));
            }
            return;
        }
        if !self.list() {
            self.ids.clear();
            self.ids.extend(everyone);
        }
        let ids = std::mem::take(&mut self.ids);
        let tick = self.tick;
        let nodes = self.nodes as usize;
        let now = (self.clock)();
        let mut sum = vec![0.0f32; nodes];
        let mut load: Vec<f32> = Vec::with_capacity(nodes);
        let mut hidden: Vec<u32> = Vec::new();
        let missing = self.missing(&[]) > 5.0;
        // What Windows itself does on the card, which no process list covers.
        sum.iter_mut().zip(&self.system_load).for_each(|(a, b)| *a += b);
        found(4, Use::Engines(&self.system_load));
        for &pid in &ids {
            let Some(created) = known(pid).filter(|_| pid != 4) else { continue };
            // Windows reuses process ids, so the start time has to match too.
            let mut u = match self.users.remove(&pid).filter(|u| u.created == created) {
                Some(u) => u,
                None => User { created, handle: open(pid), meters: vec![Meter::default(); nodes], quiet: 0, checked: 0, seen: 0 },
            };
            u.seen = tick;
            if u.handle.is_null() {
                hidden.push(pid);
                self.users.insert(pid, u);
                continue;
            }
            // Most of them sit idle. Look at those now and then, or when the
            // card is busy and nobody seems to be behind it.
            if u.quiet >= 3 && !missing && now - u.checked < 25_000_000 {
                self.users.insert(pid, u);
                continue;
            }
            u.checked = now;
            load.clear();
            let mut answered = false;
            for n in 0..self.nodes {
                let t = unsafe { self.process_node(u.handle, n) };
                answered = t.is_some();
                if !answered {
                    // Refused, like for programs that run as admin.
                    break;
                }
                load.push(u.meters[n as usize].read(t, (self.clock)()));
            }
            u.quiet = if !answered || load.iter().any(|&l| l > 0.0) { 0 } else { u.quiet.saturating_add(1) };
            if answered {
                sum.iter_mut().zip(&load).for_each(|(a, b)| *a += b);
                found(pid, Use::Engines(&load));
            } else {
                hidden.push(pid);
            }
            self.users.insert(pid, u);
        }
        self.ids = ids;
        self.users.retain(|_, u| u.seen == tick);
        self.unexplained = self.missing(&sum);
        self.reveal(&hidden, &mut sum, known, found);
        self.unexplained = self.missing(&sum);
    }

    /// The largest part of an engine's load that `sum` doesn't account for.
    /// Without a sum, what the last look left open.
    fn missing(&self, sum: &[f32]) -> f32 {
        if sum.is_empty() {
            return self.unexplained;
        }
        self.engines.iter().zip(sum).map(|(all, known)| all - known).fold(0.0, f32::max)
    }

    /// Fills in for processes that can't be opened. Asks the counters only
    /// while there's load to explain, and for a while after.
    fn reveal(&mut self, hidden: &[u32], sum: &mut [f32], known: impl Fn(u32) -> Option<i64>, mut found: impl FnMut(u32, Use)) {
        if hidden.is_empty() {
            self.counters = None;
            return;
        }
        if self.unexplained > 3.0 {
            self.explained = 0;
            if self.counters.is_none() {
                self.counters = self.perf.and_then(Counters::open);
                if self.counters.is_none() {
                    self.perf = None;
                }
            }
        } else {
            self.explained = self.explained.saturating_add(1);
            if self.explained > 30 {
                self.counters = None;
            }
        }
        let (nodes, card) = (self.nodes as usize, self.card());
        let mut loads: Map<u32, Vec<f32>> = Map::default();
        let ok = self.counters.as_mut().is_some_and(|c| {
            c.read(card, known, |pid, engine, load| {
                if hidden.contains(&pid) && (engine as usize) < nodes {
                    loads.entry(pid).or_insert_with(|| vec![0.0; nodes])[engine as usize] += load;
                }
            })
        });
        for &pid in hidden {
            match loads.get(&pid) {
                Some(l) => {
                    sum.iter_mut().zip(l).for_each(|(a, b)| *a += b);
                    found(pid, Use::Engines(l))
                }
                // Not in the counters means it isn't using the card.
                None if ok => found(pid, Use::Engines(&[])),
                None => found(pid, Use::Hidden),
            }
        }
    }

    /// Closes every process handle, for when nobody is looking.
    pub fn rest(&mut self) {
        self.users = Map::default();
        self.counters = None;
    }

    /// How much of the card's own memory is in use, and all it has. The rest of
    /// what it can reach belongs to the PC.
    pub fn memory(&self) -> Option<(u64, u64)> {
        let mut used = None;
        for i in 0..self.segments {
            let mut q: D3DKMT_QUERYSTATISTICS = unsafe { zeroed() };
            q.Type = D3DKMT_QUERYSTATISTICS_SEGMENT;
            q.AdapterLuid = self.luid;
            q.Anonymous.QuerySegment.SegmentId = i;
            if unsafe { (self.k.statistics)(&raw mut q) } >= 0 {
                let s = unsafe { q.QueryResult.SegmentInformation };
                if s.Aperture == 0 {
                    *used.get_or_insert(0) += s.BytesResident;
                }
            }
        }
        used.filter(|_| self.vram > 0).map(|u: u64| (u.min(self.vram), self.vram))
    }

    pub fn temperature(&self) -> Option<f32> {
        let mut p: D3DKMT_ADAPTER_PERFDATA = unsafe { zeroed() };
        let ok = unsafe { query(self.k, self.adapter, KMTQAITYPE_ADAPTERPERFDATA, &mut p) } >= 0;
        // Tenths of a degree. Zero means the driver doesn't report it.
        let t = p.Temperature as f32 / 10.0;
        (ok && t > 0.0 && t < 150.0).then_some(t)
    }
}

impl Drop for Gpu {
    fn drop(&mut self) {
        unsafe { (self.k.close)(&D3DKMT_CLOSEADAPTER { hAdapter: self.adapter }) };
    }
}

/// The rights System Informer asks for, with its fallback.
fn open(pid: u32) -> HANDLE {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_INFORMATION, 0, pid);
        if h.is_null() {
            OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid)
        } else {
            h
        }
    }
}

/// Raw readings for the F12 report.
pub fn report(k: Option<&'static Kmt>) -> String {
    use std::fmt::Write;
    let mut s = String::new();
    let Some(k) = k else { return "graphics kernel calls: not available\n".into() };
    unsafe {
        let _ = writeln!(s, "stats struct: {} bytes, process list: {}", size_of::<D3DKMT_QUERYSTATISTICS>(), k.processes.is_some());
        match adapters(k) {
            Err(st) => {
                let _ = writeln!(s, "adapter list failed: {st:#010x}");
            }
            Ok(all) => {
                for a in all {
                    let mut p: D3DKMT_ADAPTER_PERFDATA = zeroed();
                    let st = query(k, a.handle, KMTQAITYPE_ADAPTERPERFDATA, &mut p);
                    let _ = writeln!(
                        s,
                        "{:?} flags={:#x} self-scheduled={} vram={}MB in {} parts, engines={} perf={:#010x} temp={} fan={} power={}",
                        a.name,
                        a.flags,
                        alone(k, a.handle),
                        a.vram >> 20,
                        a.segments,
                        a.nodes,
                        st,
                        p.Temperature,
                        p.FanRPM,
                        p.Power
                    );
                    (k.close)(&D3DKMT_CLOSEADAPTER { hAdapter: a.handle });
                }
            }
        }
    }
    s
}

const _: () = {
    // Offsets from Wine's own d3dkmthk.h, compiled for x64. The kernel reads
    // these structs blind, so a wrong layout must not even compile.
    use std::mem::offset_of;
    assert!(size_of::<D3DKMT_QUERYSTATISTICS>() == 808);
    assert!(offset_of!(D3DKMT_QUERYSTATISTICS, hProcess) == 16);
    assert!(offset_of!(D3DKMT_QUERYSTATISTICS, QueryResult) == 24);
    assert!(offset_of!(D3DKMT_QUERYSTATISTICS, Anonymous) == 800);
    assert!(size_of::<D3DKMT_ADAPTERINFO>() == 20);
    assert!(offset_of!(D3DKMT_ADAPTER_PERFDATA, Temperature) == 56);
    assert!(offset_of!(D3DKMT_QUERYSTATISTICS_SEGMENT_INFORMATION, BytesResident) == 16);
    assert!(offset_of!(D3DKMT_QUERYSTATISTICS_SEGMENT_INFORMATION, Aperture) == 40);
    assert!(size_of::<EnumProcesses>() == 24);
};

#[cfg(test)]
pub mod fake {
    //! A pretend graphics kernel: a Ryzen's built-in graphics, a Radeon card
    //! and Windows' software renderer, in the order Windows might list them.

    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicI64, Ordering::SeqCst};

    /// Now, in 100 ns units.
    pub static NOW: AtomicI64 = AtomicI64::new(1);
    pub static GONE: AtomicBool = AtomicBool::new(false);
    pub static HANDLES: AtomicI64 = AtomicI64::new(0);
    /// Which process is doing the work, at 40% of the 3D engine.
    pub static WORKER: AtomicI64 = AtomicI64::new(0);
    /// Set while questions about processes fail, as they do for some.
    pub static SHY: AtomicBool = AtomicBool::new(false);
    /// Memory of the real card, in MB.
    pub static CARD: AtomicI64 = AtomicI64::new(12 << 10);
    /// Set while that card schedules itself, and while it also says so.
    pub static ALONE: AtomicBool = AtomicBool::new(false);
    pub static SAYS_SO: AtomicBool = AtomicBool::new(false);

    pub fn clock() -> i64 {
        NOW.load(SeqCst)
    }
    pub fn pass(ms: i64) {
        NOW.fetch_add(ms * 10_000, SeqCst);
    }

    unsafe extern "system" fn adapters(e: *mut D3DKMT_ENUMADAPTERS2) -> i32 {
        let e = &mut *e;
        if !e.pAdapters.is_null() {
            assert!(e.NumAdapters >= 3);
            for i in 0..3 {
                let a = &mut *e.pAdapters.add(i);
                a.hAdapter = 100 + i as u32;
                a.AdapterLuid = LUID { LowPart: 7 + i as u32, HighPart: 0 };
                HANDLES.fetch_add(1, SeqCst);
            }
        }
        e.NumAdapters = 3;
        0
    }
    unsafe extern "system" fn info(q: *mut D3DKMT_QUERYADAPTERINFO) -> i32 {
        let q = &mut *q;
        let i = (q.hAdapter - 100) as usize;
        match q.Type {
            KMTQAITYPE_ADAPTERTYPE => {
                assert_eq!(q.PrivateDriverDataSize, 4);
                *(q.pPrivateDriverData as *mut u32) = [0b11, 0b11, 0b101][i];
            }
            KMTQAITYPE_GETSEGMENTSIZE => {
                (*(q.pPrivateDriverData as *mut D3DKMT_SEGMENTSIZEINFO)).DedicatedVideoMemorySize = [512 << 20, (CARD.load(SeqCst) as u64) << 20, 0][i];
            }
            KMTQAITYPE_ADAPTERREGISTRYINFO => {
                let r = &mut *(q.pPrivateDriverData as *mut D3DKMT_ADAPTERREGISTRYINFO);
                for (d, c) in r.AdapterString.iter_mut().zip(["AMD Radeon(TM) Graphics", "AMD Radeon RX 6750 XT", "Microsoft Basic Render Driver"][i].encode_utf16()) {
                    *d = c;
                }
            }
            KMTQAITYPE_ADAPTERPERFDATA_CAPS => {
                (*(q.pPrivateDriverData as *mut D3DKMT_ADAPTER_PERFDATACAPS)).TemperatureMax = 100;
            }
            KMTQAITYPE_WDDM_2_7_CAPS => {
                assert_eq!(q.PrivateDriverDataSize, 4);
                *(q.pPrivateDriverData as *mut u32) = if i == 1 && SAYS_SO.load(SeqCst) { 0b111 } else { 0b101 };
            }
            KMTQAITYPE_ADAPTERPERFDATA => {
                (*(q.pPrivateDriverData as *mut D3DKMT_ADAPTER_PERFDATA)).Temperature = [0, 643, 0][i];
            }
            _ => return -1,
        }
        0
    }
    unsafe extern "system" fn statistics(q: *mut D3DKMT_QUERYSTATISTICS) -> i32 {
        let q = &mut *q;
        if GONE.load(SeqCst) {
            return -1;
        }
        let card = q.AdapterLuid.LowPart == 8;
        let now = clock();
        match q.Type {
            D3DKMT_QUERYSTATISTICS_ADAPTER => {
                q.QueryResult.AdapterInformation.NodeCount = if card { 12 } else { 6 };
                q.QueryResult.AdapterInformation.NbSegments = 3;
            }
            D3DKMT_QUERYSTATISTICS_SEGMENT => {
                // 1 and 5 GB of its own, and 2 GB of the PC's.
                let i = q.Anonymous.QuerySegment.SegmentId as usize;
                q.QueryResult.SegmentInformation.BytesResident = [1 << 30, 2 << 30, 5 << 30][i];
                q.QueryResult.SegmentInformation.Aperture = (i == 1) as u32;
            }
            D3DKMT_QUERYSTATISTICS_NODE => {
                // Engine 0 runs at 70%, engine 5 at 20%, a tenth of 0 is Windows.
                let n = q.Anonymous.QueryNode.NodeId;
                let i = &mut q.QueryResult.NodeInformation;
                let alone = ALONE.load(SeqCst);
                i.GlobalInformation.RunningTime = if !card || n == 0 && alone { 0 } else if n == 0 { now * 7 / 10 } else if n == 5 { now / 5 } else { 0 };
                i.SystemInformation.RunningTime = if card && n == 0 && !alone { now / 10 } else { 0 };
            }
            D3DKMT_QUERYSTATISTICS_PROCESS_NODE if SHY.load(SeqCst) => return -1,
            D3DKMT_QUERYSTATISTICS_PROCESS_NODE => {
                let busy = GetProcessId(q.hProcess) as i64 == WORKER.load(SeqCst) && q.Anonymous.QueryProcessNode.NodeId == 0;
                q.QueryResult.ProcessNodeInformation.RunningTime = if busy { now * 4 / 10 } else { 0 };
            }
            _ => return -1,
        }
        0
    }
    unsafe extern "system" fn close(_: *const D3DKMT_CLOSEADAPTER) -> i32 {
        HANDLES.fetch_sub(1, SeqCst);
        0
    }
    unsafe extern "system" fn processes(e: *mut EnumProcesses) -> i32 {
        let e = &mut *e;
        if e.count < 3 {
            e.count = 3;
            return STATUS_BUFFER_TOO_SMALL;
        }
        // Windows itself, the worker, and one that already exited.
        for (i, id) in [4, WORKER.load(SeqCst) as u32, 999_999].into_iter().enumerate() {
            *e.ids.add(i) = id;
        }
        e.count = 3;
        0
    }
    pub static FULL: Kmt = Kmt { adapters, query: info, statistics, close, processes: Some(processes) };
    pub static OLDER: Kmt = Kmt { adapters, query: info, statistics, close, processes: None };
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering::SeqCst;
    use std::sync::Mutex;

    static ONE: Mutex<()> = Mutex::new(());

    #[test]
    fn names_lose_the_noise() {
        assert_eq!(tidy("AMD Radeon RX 6750 XT"), "Radeon RX 6750 XT");
        assert_eq!(tidy("NVIDIA GeForce RTX 5070"), "GeForce RTX 5070");
        assert_eq!(tidy("AMD Radeon(TM) Graphics"), "Radeon Graphics");
    }

    #[test]
    fn picks_the_real_card_and_reads_it() {
        let _g = ONE.lock().unwrap_or_else(|e| e.into_inner());
        fake::HANDLES.store(0, SeqCst);
        let mut g = Gpu::open(&fake::FULL, None, fake::clock).unwrap();
        assert_eq!((g.name.as_str(), g.nodes), ("Radeon RX 6750 XT", 12));
        assert_eq!(fake::HANDLES.load(SeqCst), 1, "the other adapters are closed again");
        assert_eq!((g.temperature(), g.hot), (Some(64.3), 90.0));
        assert_eq!(g.memory(), Some((6 << 30, 12 << 30)));
        for ms in [1000, 300, 5000] {
            fake::pass(ms);
            let l = g.sample().unwrap();
            assert!((l - 70.0).abs() < 0.1, "{l} after {ms} ms");
        }
        fake::GONE.store(true, SeqCst);
        fake::pass(1000);
        assert_eq!(g.sample(), None);
        fake::GONE.store(false, SeqCst);
        fake::pass(1000);
        assert_eq!(g.sample(), Some(0.0), "starts over instead of inventing a spike");
        assert!(!g.outdated());
        // The built-in graphics win while the real card has no driver yet.
        fake::CARD.store(0, SeqCst);
        assert!(g.outdated());
        fake::CARD.store(12 << 10, SeqCst);
        drop(g);
        assert_eq!(fake::HANDLES.load(SeqCst), 0);
    }

    fn looks(g: &mut Gpu, times: usize, pids: &[u32]) -> Vec<(u32, i32)> {
        let mut got = Vec::new();
        for _ in 0..times {
            fake::pass(1000);
            g.sample();
            got.clear();
            g.processes(pids.iter().copied(), |p| (p != 999_999 && p != 4).then_some(1), |pid, u| {
                got.push((pid, match u {
                    Use::Engines(e) => e.iter().copied().fold(0.0, f32::max).round() as i32,
                    Use::Hidden => -1,
                }));
            });
        }
        got.sort();
        got
    }

    /// No process has this id, so opening it fails like it does for others.
    const NOBODY: u32 = 0xFFFF_FFF0;

    #[test]
    fn credits_the_right_process_with_or_without_the_list() {
        let _g = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let me = std::process::id();
        fake::WORKER.store(me as i64, SeqCst);
        for k in [&fake::FULL, &fake::OLDER] {
            let mut g = Gpu::open(k, None, fake::clock).unwrap();
            let got = looks(&mut g, 3, &[4, me, NOBODY]);
            assert!(got.contains(&(4, 10)), "{got:?}");
            assert!(got.contains(&(me, 40)), "{got:?}");
            if k.processes.is_none() {
                assert!(got.contains(&(NOBODY, -1)), "can't be opened, so it's hidden, not zero: {got:?}");
            }
        }
    }

    #[test]
    fn counters_fill_in_for_games_that_refuse() {
        use super::super::counters::fake::{ASKED, PERF, ROWS};
        let _g = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let me = std::process::id();
        fake::WORKER.store(me as i64, SeqCst);
        fake::SHY.store(true, SeqCst);
        let mut g = Gpu::open(&fake::OLDER, Some(&PERF), fake::clock).unwrap();
        let rows = || {
            let t = fake::clock();
            // On this card: a game at 55%, on two engines. Elsewhere: noise.
            vec![(NOBODY, 8, 0, t * 55 / 100), (NOBODY, 8, 5, t / 10), (NOBODY, 7, 0, t), (me, 8, 0, 0)]
        };
        let mut got = Vec::new();
        for _ in 0..3 {
            fake::pass(1000);
            *ROWS.lock().unwrap() = rows();
            fake::pass(-1000);
            got = looks(&mut g, 1, &[4, me, NOBODY]);
        }
        assert_eq!(got, [(4, 10), (me, 0), (NOBODY, 55)].into_iter().collect::<std::collections::BTreeSet<_>>().into_iter().collect::<Vec<_>>());
        // Once everything answers for itself there's no need to ask.
        fake::SHY.store(false, SeqCst);
        let before = ASKED.load(SeqCst);
        looks(&mut g, 2, &[4, me]);
        assert_eq!(ASKED.load(SeqCst), before);
    }

    #[test]
    fn cards_that_schedule_themselves_count_in_full() {
        use super::super::counters::fake::{PERF, ROWS};
        let _g = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let me = std::process::id();
        fake::WORKER.store(0, SeqCst);
        fake::ALONE.store(true, SeqCst);
        for says_so in [true, false] {
            fake::SAYS_SO.store(says_so, SeqCst);
            let mut g = Gpu::open(&fake::FULL, Some(&PERF), fake::clock).unwrap();
            let mut seen = Vec::new();
            for _ in 0..12 {
                let t = fake::clock() + 10_000_000;
                // A game at 55%, this app at 20% and Windows at 5%. The other
                // card and a program that just closed don't matter.
                *ROWS.lock().unwrap() = vec![(NOBODY, 8, 0, t * 55 / 100), (me, 8, 0, t / 5), (4, 8, 0, t / 20), (me, 7, 0, t), (NOBODY, 8, 5, t / 10)];
                let got = looks(&mut g, 1, &[4, me, NOBODY]);
                seen.push((g.engines.iter().copied().fold(0.0, f32::max).round() as i32, got));
            }
            let (total, by) = seen.last().unwrap();
            assert_eq!(*total, 80, "{seen:?}");
            assert_eq!(*by, [(me, 20), (NOBODY, 55)], "{seen:?}");
            let first = seen.iter().position(|s| s.0 == 80).unwrap();
            assert!(first <= if says_so { 1 } else { 6 }, "after {first} readings");
        }
        fake::ALONE.store(false, SeqCst);
        fake::SAYS_SO.store(false, SeqCst);
    }

    #[test]
    fn a_program_that_refuses_never_reads_as_idle() {
        let _g = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let me = std::process::id();
        fake::WORKER.store(0, SeqCst);
        fake::SHY.store(true, SeqCst);
        let mut g = Gpu::open(&fake::OLDER, None, fake::clock).unwrap();
        for i in 0..12 {
            let got = looks(&mut g, 1, &[me]);
            assert!(got.contains(&(me, -1)), "reading {i}: {got:?}");
        }
        fake::SHY.store(false, SeqCst);
    }

    #[test]
    fn new_load_on_an_idle_process_shows_up_right_away() {
        let _g = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let me = std::process::id();
        fake::WORKER.store(0, SeqCst);
        let mut g = Gpu::open(&fake::OLDER, None, fake::clock).unwrap();
        // 60% of the card is busy without an owner, so nobody gets skipped.
        looks(&mut g, 8, &[4, me]);
        fake::WORKER.store(me as i64, SeqCst);
        looks(&mut g, 1, &[4, me]);
        assert!(looks(&mut g, 1, &[4, me]).contains(&(me, 40)));
    }

    #[test]
    fn meters_never_spike() {
        let mut m = Meter::default();
        assert_eq!(m.read(Some(500), 1000), 0.0);
        assert_eq!(m.read(Some(1000), 2000), 50.0);
        assert_eq!(m.read(None, 3000), 0.0);
        assert_eq!(m.read(Some(900_000), 4000), 0.0);
        assert_eq!(m.read(Some(10), 5000), 0.0);
        assert_eq!(m.read(Some(99_999), 5001), 100.0);
    }
}
