//! Ryzen temperature through PawnIO, a signed driver that only runs signed
//! modules. The bundled module can read chip registers for family 17h and up.

use super::wide;
use crate::app::Temp;
use std::arch::x86_64::__cpuid;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::System::IO::DeviceIoControl;

const MODULE: &[u8] = include_bytes!("../../assets/pawnio/AMDFamily17.bin");
const LOAD: u32 = (41394 << 16) | (0x821 << 2);
const EXECUTE: u32 = (41394 << 16) | (0x841 << 2);
/// THM_TCON_CUR_TMP, the sensor the chip's own boost control uses.
const CUR_TMP: u64 = 0x0005_9800;

pub struct CpuTemp {
    ryzen: bool,
    dev: HANDLE,
    pci: HANDLE,
    last: Temp,
    /// Failed readings in a row.
    failed: u8,
    pub error: u32,
    /// What the sensor said since the last reading, and what went into that.
    looks: Looks,
    pub went_in: Looks,
}

/// Several looks at a sensor. This one follows the hottest spot of a very small
/// chip, which can jump by 40 degrees and back within a second.
#[derive(Clone, Copy, Debug, Default)]
pub struct Looks {
    n: u32,
    sum: f32,
    pub low: f32,
    pub high: f32,
}

impl Looks {
    fn add(&mut self, t: f32) {
        if self.n == 0 {
            (self.low, self.high) = (t, t);
        }
        (self.low, self.high) = (self.low.min(t), self.high.max(t));
        self.sum += t;
        self.n += 1;
    }

    /// Their average without the highest and the lowest. That way a single
    /// false one, when some other program gets in between, changes nothing.
    fn value(&self) -> Option<f32> {
        match self.n {
            0 => None,
            n @ 1..=2 => Some(self.sum / n as f32),
            n => Some((self.sum - self.low - self.high) / (n - 2) as f32),
        }
    }
}

/// Turns the raw register into degrees.
fn decode(reg: u32) -> f32 {
    let t = (reg >> 21) as f32 * 0.125;
    if reg & 0x80000 != 0 || reg & 0x30000 == 0x30000 {
        t - 49.0
    } else {
        t
    }
}

/// Family and model of an AMD processor.
fn chip() -> Option<(u32, u32)> {
    let v = __cpuid(0);
    let amd = v.ebx == u32::from_le_bytes(*b"Auth") && v.edx == u32::from_le_bytes(*b"enti");
    let eax = __cpuid(1).eax;
    let base = (eax >> 8) & 0xF;
    let family = if base == 0xF { base + ((eax >> 20) & 0xFF) } else { base };
    amd.then_some((family, (eax >> 12 & 0xF0) | (eax >> 4 & 0xF)))
}

/// Ryzen 7000 and later are made to sit at 95 degrees under full load.
fn runs_at_95((family, model): (u32, u32)) -> bool {
    family > 0x19 || family == 0x19 && matches!(model >> 4, 0x1 | 0x6 | 0x7 | 0xA)
}

/// Degrees from which this processor counts as hot.
pub fn hot() -> f32 {
    if chip().is_some_and(runs_at_95) { 96.0 } else { 90.0 }
}

impl CpuTemp {
    pub fn new() -> Self {
        let mut t = CpuTemp { ryzen: chip().is_some_and(|c| c.0 >= 0x17), dev: null_mut(), pci: null_mut(), last: Temp::Missing, failed: 0, error: 0, looks: Looks::default(), went_in: Looks::default() };
        t.open();
        t
    }

    fn open(&mut self) {
        if !self.ryzen {
            self.last = Temp::Missing;
            return;
        }
        unsafe {
            let path = wide(r"\\?\GLOBALROOT\Device\PawnIO");
            let h = CreateFileW(
                path.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                null(),
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                null_mut(),
            );
            if h == INVALID_HANDLE_VALUE {
                self.error = GetLastError();
                self.last = if self.error == ERROR_ACCESS_DENIED { Temp::NeedsAdmin } else { Temp::NeedsDriver };
                return;
            }
            let mut n = 0;
            if DeviceIoControl(h, LOAD, MODULE.as_ptr().cast(), MODULE.len() as u32, null_mut(), 0, &mut n, null_mut()) == 0 {
                self.error = GetLastError();
                self.last = Temp::Missing;
                CloseHandle(h);
                return;
            }
            self.dev = h;
            // Monitoring tools share this lock so their reads don't collide.
            if self.pci.is_null() {
                let name = wide(r"Global\Access_PCI");
                self.pci = CreateMutexW(null(), 0, name.as_ptr());
                if self.pci.is_null() {
                    // Someone else made it, and only lets others use it.
                    self.pci = OpenMutexW(SYNCHRONIZE, 0, name.as_ptr());
                }
            }
        }
    }

    unsafe fn read(&mut self) -> Option<f32> {
        if !self.pci.is_null() {
            let w = WaitForSingleObject(self.pci, 20);
            if w != WAIT_OBJECT_0 && w != WAIT_ABANDONED {
                return None;
            }
        }
        let mut input = [0u8; 40];
        input[..14].copy_from_slice(b"ioctl_read_smn");
        input[32..].copy_from_slice(&CUR_TMP.to_le_bytes());
        let (mut out, mut n) = (0u64, 0u32);
        let ok = DeviceIoControl(
            self.dev,
            EXECUTE,
            input.as_ptr().cast(),
            input.len() as u32,
            (&mut out as *mut u64).cast(),
            8,
            &mut n,
            null_mut(),
        );
        let err = GetLastError();
        if !self.pci.is_null() {
            ReleaseMutex(self.pci);
        }
        if ok == 0 || n != 8 {
            self.error = err;
            CloseHandle(self.dev);
            self.dev = null_mut();
            return None;
        }
        Some(decode(out as u32))
    }

    pub fn status(&self) -> String {
        format!("ryzen {}, open {}, last error {}, {:?}", self.ryzen, !self.dev.is_null(), self.error, self.last)
    }

    pub fn works(&self) -> bool {
        !self.dev.is_null()
    }

    /// One look, for the next reading.
    pub fn look(&mut self) {
        if self.works() {
            if let Some(t) = unsafe { self.read() }.filter(|t| *t > 0.0 && *t < 130.0) {
                self.looks.add(t);
            }
        }
    }

    /// How warm it was since the last reading.
    pub fn sample(&mut self, tick: u64) -> Temp {
        if !self.works() && tick % 3 == 0 {
            self.open();
        }
        if self.works() {
            // Always a fresh one, and never fewer than it takes to tell a
            // false one from the others.
            for _ in self.looks.n.min(2)..3 {
                self.look();
            }
            self.went_in = std::mem::take(&mut self.looks);
            match self.went_in.value() {
                Some(t) => (self.last, self.failed) = (Temp::Read(t), 0),
                // One miss is normal. An old number that never moves is a lie.
                None if self.failed >= 4 => self.last = Temp::Missing,
                None => self.failed += 1,
            }
        }
        self.last
    }
}

impl Default for CpuTemp {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::{decode, runs_at_95, Looks};

    #[test]
    fn a_false_reading_changes_nothing() {
        let of = |all: &[f32]| {
            let mut l = Looks::default();
            all.iter().for_each(|t| l.add(*t));
            l.value()
        };
        assert_eq!((of(&[]), of(&[50.0]), of(&[50.0, 52.0])), (None, Some(50.0), Some(51.0)));
        assert_eq!(of(&[50.0, 118.0, 51.0]), Some(51.0));
        assert_eq!(of(&[50.0, 50.0, 0.5, 51.0, 52.0]), Some(151.0 / 3.0));
        assert_eq!(of(&[92.0, 50.0, 50.0, 50.0, 50.0]), Some(50.0));
        // Heat that lasts still shows in full.
        assert_eq!(of(&[95.0; 5]), Some(95.0));
    }

    #[test]
    fn only_newer_chips_may_sit_at_95() {
        // Ryzen 7600X, 8700G, 9700X against 5600X, 3600, 6900HS.
        assert!([(0x19, 0x61), (0x19, 0x75), (0x1A, 0x44)].into_iter().all(runs_at_95));
        assert!(![(0x19, 0x21), (0x17, 0x71), (0x19, 0x44)].into_iter().any(runs_at_95));
    }

    #[test]
    fn register_decodes_like_the_linux_driver() {
        // 0x59800 layout from k10temp: bits 31:21 are eighths of a degree.
        assert_eq!(decode((400 << 21) | 0), 50.0);
        assert_eq!(decode((880 << 21) | 0x80000), 61.0);
        assert_eq!(decode((880 << 21) | 0x30000), 61.0);
        assert_eq!(decode((880 << 21) | 0x10000), 110.0);
    }
}
