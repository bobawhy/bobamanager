//! Processor temperature through PawnIO, a signed driver that only runs signed
//! modules. There's one bundled for each way of asking: Ryzen, older AMD chips
//! and Intel. Only the Ryzen one has been tried on real hardware.

use super::wide;
use crate::app::Temp;
use std::arch::x86_64::__cpuid;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::System::IO::DeviceIoControl;

const ZEN: &[u8] = include_bytes!("../../assets/pawnio/AMDFamily17.bin");
const OLD_AMD: &[u8] = include_bytes!("../../assets/pawnio/AMDFamily10.bin");
const INTEL: &[u8] = include_bytes!("../../assets/pawnio/IntelMSR.bin");
const LOAD: u32 = (41394 << 16) | (0x821 << 2);
const EXECUTE: u32 = (41394 << 16) | (0x841 << 2);
/// THM_TCON_CUR_TMP, the sensor the chip's own boost control uses.
const CUR_TMP: u64 = 0x0005_9800;
/// The same before Ryzen: a PCI register, or behind the SMU on late FX-era
/// laptop chips.
const OLD_TMP: u64 = 0xA4;
const OLD_SMU_TMP: u64 = 0xD820_0CA4;
/// Intel counts down from a limit, per core and for the whole package.
const TJ_TARGET: u64 = 0x1A2;
const CORE_STATUS: u64 = 0x19C;
const PACKAGE_STATUS: u64 = 0x1B1;

/// How this processor is asked.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Zen,
    OldAmd { smu: bool },
    Intel { package: bool },
}

fn kind_of(vendor: [u8; 4], (family, model): (u32, u32), thermal: u32) -> Option<Kind> {
    match &vendor {
        b"Auth" if family >= 0x17 => Some(Kind::Zen),
        b"Auth" if (0x10..=0x16).contains(&family) => Some(Kind::OldAmd { smu: family == 0x15 && (0x60..=0x7F).contains(&model) }),
        // It has to say it has a sensor at all.
        b"Genu" if thermal & 1 != 0 => Some(Kind::Intel { package: thermal & 0x40 != 0 }),
        _ => None,
    }
}

fn kind() -> Option<Kind> {
    let v = __cpuid(0);
    let thermal = if v.eax >= 6 { __cpuid(6).eax } else { 0 };
    kind_of(v.ebx.to_le_bytes(), family_model(__cpuid(1).eax), thermal)
}

fn family_model(eax: u32) -> (u32, u32) {
    let base = (eax >> 8) & 0xF;
    let family = if base == 0xF { base + ((eax >> 20) & 0xFF) } else { base };
    (family, (eax >> 12 & 0xF0) | (eax >> 4 & 0xF))
}

fn decode_old(reg: u32, smu: bool) -> Option<f32> {
    let select = reg & 0x30000;
    if smu && select != 0 {
        return None;
    }
    let t = (reg >> 21) as f32 * 0.125;
    Some(if select == 0x30000 { t - 49.0 } else { t })
}

/// Degrees from the two Intel registers. A core says whether its number is
/// good; the package's is always taken.
fn decode_intel(status: u64, tj: u32, package: bool) -> Option<f32> {
    (package || status & 0x8000_0000 != 0).then(|| tj as f32 - ((status >> 16) & 0x7F) as f32)
}

pub struct CpuTemp {
    kind: Option<Kind>,
    /// The limit Intel counts down from, once it's been asked.
    tj: u32,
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
    let amd = __cpuid(0).ebx == u32::from_le_bytes(*b"Auth");
    amd.then(|| family_model(__cpuid(1).eax))
}

/// Ryzen 7000 and later are made to sit at 95 degrees under full load.
fn runs_at_95((family, model): (u32, u32)) -> bool {
    family > 0x19 || family == 0x19 && matches!(model >> 4, 0x1 | 0x6 | 0x7 | 0xA)
}

/// Degrees from which this processor counts as hot.
pub fn hot() -> f32 {
    if matches!(kind(), Some(Kind::Intel { .. })) || chip().is_some_and(runs_at_95) { 96.0 } else { 90.0 }
}

impl CpuTemp {
    pub fn new() -> Self {
        let mut t = CpuTemp { kind: kind(), tj: 0, dev: null_mut(), pci: null_mut(), last: Temp::Missing, failed: 0, error: 0, looks: Looks::default(), went_in: Looks::default() };
        t.open();
        t
    }

    fn open(&mut self) {
        let Some(kind) = self.kind else {
            self.last = Temp::Missing;
            return;
        };
        let module = match kind {
            Kind::Zen => ZEN,
            Kind::OldAmd { .. } => OLD_AMD,
            Kind::Intel { .. } => INTEL,
        };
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
            if DeviceIoControl(h, LOAD, module.as_ptr().cast(), module.len() as u32, null_mut(), 0, &mut n, null_mut()) == 0 {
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

    /// Runs one function of the loaded module.
    unsafe fn call(&mut self, name: &str, args: &[u64]) -> Option<u64> {
        if !self.pci.is_null() {
            let w = WaitForSingleObject(self.pci, 20);
            if w != WAIT_OBJECT_0 && w != WAIT_ABANDONED {
                return None;
            }
        }
        // The name in 32 bytes, then the arguments.
        let mut input = [0u8; 48];
        input[..name.len()].copy_from_slice(name.as_bytes());
        for (i, a) in args.iter().take(2).enumerate() {
            input[32 + 8 * i..40 + 8 * i].copy_from_slice(&a.to_le_bytes());
        }
        let (mut out, mut n) = (0u64, 0u32);
        let ok = DeviceIoControl(
            self.dev,
            EXECUTE,
            input.as_ptr().cast(),
            32 + 8 * args.len().min(2) as u32,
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
        Some(out)
    }

    unsafe fn read(&mut self) -> Option<f32> {
        match self.kind? {
            Kind::Zen => self.call("ioctl_read_smn", &[CUR_TMP]).map(|v| decode(v as u32)),
            Kind::OldAmd { smu: true } => self.call("ioctl_read_smu", &[OLD_SMU_TMP]).and_then(|v| decode_old(v as u32, true)),
            Kind::OldAmd { smu: false } => self.call("ioctl_read_miscctl", &[0, OLD_TMP]).and_then(|v| decode_old(v as u32, false)),
            Kind::Intel { package } => {
                if self.tj == 0 {
                    let t = (self.call("ioctl_read_msr", &[TJ_TARGET])? >> 16) as u32 & 0xFF;
                    self.tj = if t == 0 { 100 } else { t };
                }
                let status = self.call("ioctl_read_msr", &[if package { PACKAGE_STATUS } else { CORE_STATUS }])?;
                decode_intel(status, self.tj, package)
            }
        }
    }

    pub fn status(&self) -> String {
        format!("sensor {:?}, open {}, last error {}, {:?}", self.kind, !self.dev.is_null(), self.error, self.last)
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
    use super::{decode, decode_intel, decode_old, kind_of, runs_at_95, Kind, Looks};

    #[test]
    fn each_maker_is_asked_its_own_way() {
        assert_eq!(kind_of(*b"Auth", (0x19, 0x61), 0), Some(Kind::Zen));
        assert_eq!(kind_of(*b"Auth", (0x15, 0x02), 0), Some(Kind::OldAmd { smu: false }));
        assert_eq!(kind_of(*b"Auth", (0x15, 0x65), 0), Some(Kind::OldAmd { smu: true }));
        assert_eq!(kind_of(*b"Genu", (6, 0x97), 0x41), Some(Kind::Intel { package: true }));
        assert_eq!(kind_of(*b"Genu", (6, 0x17), 0x01), Some(Kind::Intel { package: false }));
        assert_eq!((kind_of(*b"Genu", (6, 0x97), 0), kind_of(*b"Auth", (0x0F, 4), 0), kind_of(*b"Cent", (6, 1), 1)), (None, None, None));
    }

    #[test]
    fn older_and_intel_registers_decode() {
        assert_eq!(decode_old(400 << 21, false), Some(50.0));
        assert_eq!(decode_old((792 << 21) | 0x30000, false), Some(50.0));
        assert_eq!(decode_old((400 << 21) | 0x30000, true), None);
        assert_eq!(decode_intel(0x8000_0000 | (45 << 16), 100, false), Some(55.0));
        assert_eq!(decode_intel(45 << 16, 100, false), None);
        assert_eq!(decode_intel(30 << 16, 105, true), Some(75.0));
    }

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
