//! GPU time per process from Windows' own "GPU Engine" counters.
//!
//! Asking the graphics kernel directly is much cheaper, but it means opening
//! each process, and games with anti-cheat refuse. These counters cover every
//! process and need no special rights, so they fill in for the refusals.

use super::api::Perf;
use super::gpu::Meter;
use crate::hash::Map;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::{ERROR_NOT_ENOUGH_MEMORY, HANDLE};
use windows_sys::Win32::System::Performance::*;

const GPU_ENGINE: GUID = GUID::from_u128(0x978c167d_4764_4d9c_9824_14747351dc81);
const RUNNING_TIME: u32 = 1;

pub struct Counters {
    perf: &'static Perf,
    query: HANDLE,
    buf: Vec<u64>,
    /// By process and engine, with the process' start time.
    meters: Map<(u32, u32), (i64, Meter)>,
    /// The first reply only sets starting points.
    started: bool,
}

/// What the counters ask for: one counter, for every instance.
#[repr(C, align(8))]
struct Wish {
    id: PERF_COUNTER_IDENTIFIER,
    all: [u16; 4],
}

impl Counters {
    pub fn open(perf: &'static Perf) -> Option<Counters> {
        let mut query = null_mut();
        if unsafe { (perf.open)(null(), &mut query) } != 0 {
            return None;
        }
        let c = Counters { perf, query, buf: Vec::new(), meters: Map::default(), started: false };
        let mut w: Wish = unsafe { zeroed() };
        w.id.CounterSetGuid = GPU_ENGINE;
        w.id.CounterId = RUNNING_TIME;
        w.id.InstanceId = u32::MAX;
        w.id.Size = size_of::<Wish>() as u32;
        w.all[0] = b'*' as u16;
        let st = unsafe { (perf.add)(query, (&raw mut w).cast(), size_of::<Wish>() as u32) };
        (st == 0 && w.id.Status == 0).then_some(c)
    }

    fn fetch(&mut self) -> Option<usize> {
        for _ in 0..3 {
            let (size, mut need) = (self.buf.len() * 8, 0u32);
            let st = unsafe { (self.perf.query)(self.query, self.buf.as_mut_ptr().cast(), size as u32, &mut need) };
            match st {
                0 => return Some((need as usize).min(size)),
                ERROR_NOT_ENOUGH_MEMORY => self.buf = vec![0; need as usize / 8 + need as usize / 64 + 512],
                _ => return None,
            }
        }
        None
    }

    /// Load of every process on every engine of one card since the last call:
    /// process id, engine, 0 to 100. False when there's no answer yet.
    pub fn read(&mut self, luid: u64, known: impl Fn(u32) -> Option<i64>, mut found: impl FnMut(u32, u32, f32)) -> bool {
        let Some(len) = self.fetch() else { return false };
        let bytes = unsafe { std::slice::from_raw_parts(self.buf.as_ptr().cast::<u8>(), len) };
        let old = std::mem::take(&mut self.meters);
        let meters = &mut self.meters;
        parse(bytes, |now, name, busy| {
            let Some((pid, card, engine)) = instance(name) else { return };
            let (true, Some(created)) = (card == luid, known(pid)) else { return };
            let key = (pid, engine);
            let mut m = old.get(&key).filter(|m| m.0 == created).map_or(Meter::default(), |m| m.1);
            let load = m.read(Some(busy), now);
            meters.insert(key, (created, m));
            found(pid, engine, load);
        })
        .is_some()
            && std::mem::replace(&mut self.started, true)
    }
}

impl Drop for Counters {
    fn drop(&mut self) {
        unsafe { (self.perf.close)(self.query) };
    }
}

/// Walks the reply and hands over the time, name and value of each instance.
/// Every size comes from outside, so every step is checked.
fn parse(b: &[u8], mut each: impl FnMut(i64, &[u8], i64)) -> Option<()> {
    let u32_at = |i: usize| b.get(i..i + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]));
    let i64_at = |i: usize| b.get(i..i + 8).and_then(|s| s.try_into().ok()).map(i64::from_le_bytes);
    let now = i64_at(std::mem::offset_of!(PERF_DATA_HEADER, PerfTime100NSec))?;
    let mut at = size_of::<PERF_DATA_HEADER>();
    let (status, kind) = (u32_at(at)?, u32_at(at + 4)?);
    if u32_at(4)? != 1 || status != 0 || kind != PERF_MULTIPLE_INSTANCES as u32 {
        return None;
    }
    at += size_of::<PERF_COUNTER_HEADER>();
    let n = u32_at(at + 4)?;
    at += size_of::<PERF_MULTI_INSTANCES>();
    for _ in 0..n {
        let size = u32_at(at)? as usize;
        let name = b.get(at + size_of::<PERF_INSTANCE_HEADER>()..at + size)?;
        at += size;
        let (data, whole) = (u32_at(at)?, u32_at(at + 4)? as usize);
        if whole < size_of::<PERF_COUNTER_DATA>() + 8 {
            return None;
        }
        if data == 8 {
            each(now, name, i64_at(at + size_of::<PERF_COUNTER_DATA>())?);
        }
        at += whole;
    }
    Some(())
}

/// Takes apart `pid_12220_luid_0x00000000_0x0000C85A_phys_0_eng_5_engtype_3D`:
/// the process, the card and the engine.
fn instance(name: &[u8]) -> Option<(u32, u64, u32)> {
    let mut buf = [0u8; 80];
    let mut n = 0;
    for (d, c) in buf.iter_mut().zip(name.chunks_exact(2)) {
        match c {
            [0, 0] => break,
            [c, 0] if c.is_ascii() => *d = *c,
            _ => return None,
        }
        n += 1;
    }
    let mut p = [""; 9];
    p.iter_mut().zip(std::str::from_utf8(&buf[..n]).ok()?.split('_')).for_each(|(d, s)| *d = s);
    let hex = |s: &str| u32::from_str_radix(s.strip_prefix("0x")?, 16).ok();
    match p {
        ["pid", pid, "luid", high, low, "phys", "0", "eng", engine] => {
            Some((pid.parse().ok()?, (hex(high)? as u64) << 32 | hex(low)? as u64, engine.parse().ok()?))
        }
        _ => None,
    }
}

#[cfg(test)]
pub mod fake {
    //! Pretend counters, laid out the way perflib.h describes.
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering::SeqCst};
    use std::sync::Mutex;

    /// Process, card, engine and busy time in 100 ns units.
    pub static ROWS: Mutex<Vec<(u32, u32, u32, i64)>> = Mutex::new(Vec::new());
    pub static ASKED: AtomicU32 = AtomicU32::new(0);

    pub fn reply(now: i64, rows: &[(u32, u32, u32, i64)]) -> Vec<u8> {
        let mut body = Vec::new();
        for (i, (pid, card, engine, busy)) in rows.iter().enumerate() {
            let name = format!("pid_{pid}_luid_0x00000000_0x{card:08X}_phys_0_eng_{engine}_engtype_3D");
            let mut w: Vec<u8> = name.encode_utf16().chain([0]).flat_map(|c| c.to_le_bytes()).collect();
            w.resize(w.len().next_multiple_of(8), 0);
            body.extend((8 + w.len() as u32).to_le_bytes());
            body.extend((i as u32).to_le_bytes());
            body.extend(w);
            body.extend(8u32.to_le_bytes());
            body.extend(16u32.to_le_bytes());
            body.extend(busy.to_le_bytes());
        }
        let mut b = Vec::new();
        let total = (48 + 16 + 8 + body.len()) as u32;
        b.extend(total.to_le_bytes());
        b.extend(1u32.to_le_bytes());
        b.extend([0u8; 8]);
        b.extend(now.to_le_bytes());
        b.extend([0u8; 24]);
        for v in [0, PERF_MULTIPLE_INSTANCES as u32, 16 + 8 + body.len() as u32, 0, 8 + body.len() as u32, rows.len() as u32] {
            b.extend(v.to_le_bytes());
        }
        b.extend(body);
        b
    }

    unsafe extern "system" fn open(_: *const u16, h: *mut HANDLE) -> u32 {
        *h = std::ptr::without_provenance_mut(7);
        0
    }
    unsafe extern "system" fn add(_: HANDLE, w: *mut PERF_COUNTER_IDENTIFIER, size: u32) -> u32 {
        let w = &mut *w;
        assert_eq!((w.Size, size, w.CounterId), (48, 48, 1));
        let name = std::slice::from_raw_parts((w as *const PERF_COUNTER_IDENTIFIER).add(1).cast::<u16>(), 2);
        assert_eq!(name, [b'*' as u16, 0]);
        w.Status = 0;
        0
    }
    unsafe extern "system" fn query(_: HANDLE, out: *mut PERF_DATA_HEADER, size: u32, need: *mut u32) -> u32 {
        ASKED.fetch_add(1, SeqCst);
        let b = reply(super::super::gpu::fake::clock(), &ROWS.lock().unwrap());
        *need = b.len() as u32;
        if size < *need {
            return ERROR_NOT_ENOUGH_MEMORY;
        }
        std::ptr::copy_nonoverlapping(b.as_ptr(), out.cast(), b.len());
        0
    }
    unsafe extern "system" fn close(_: HANDLE) -> u32 {
        0
    }
    pub static PERF: Perf = Perf { open, add, query, close };
}

#[cfg(test)]
mod tests {
    use super::*;

    const _: () = {
        assert!(size_of::<PERF_DATA_HEADER>() == 48);
        assert!(size_of::<PERF_COUNTER_HEADER>() == 16);
        assert!(size_of::<PERF_COUNTER_IDENTIFIER>() == 40);
        assert!(size_of::<Wish>() == 48);
    };

    fn wide(s: &str) -> Vec<u8> {
        s.encode_utf16().chain([0]).flat_map(|c| c.to_le_bytes()).collect()
    }

    #[test]
    fn instance_names_come_apart() {
        assert_eq!(instance(&wide("pid_12220_luid_0x00000001_0x0000C85A_phys_0_eng_5_engtype_Copy")), Some((12220, 0x1_0000_C85A, 5)));
        for odd in ["", "pid", "pid_x_luid_0x0_0x0_phys_0_eng_1", "luid_0x0_0x1_phys_0_eng_1", "pid_1_luid_0x0_0x1_phys_1_eng_1", "pid_é"] {
            assert_eq!(instance(&wide(odd)), None, "{odd}");
        }
    }

    #[test]
    fn broken_replies_are_refused() {
        let good = fake::reply(5, &[(10, 8, 0, 100), (12, 8, 3, 7)]);
        let mut got = Vec::new();
        assert!(parse(&good, |now, name, v| got.push((now, instance(name), v))).is_some());
        assert_eq!(got, [(5, Some((10, 8, 0)), 100), (5, Some((12, 8, 3)), 7)]);
        for cut in 0..good.len() {
            assert!(parse(&good[..cut], |_, _, _| {}).is_none(), "cut at {cut}");
        }
        // Sizes that lie must not make it read past the end or loop forever.
        for i in (0..good.len()).step_by(4) {
            for v in [0u32, 1, 7, u32::MAX] {
                let mut b = good.clone();
                b[i..i + 4].copy_from_slice(&v.to_le_bytes());
                let _ = parse(&b, |_, name, _| _ = instance(name));
            }
        }
    }
}
