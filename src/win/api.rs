//! Windows functions fetched by name instead of being linked.
//!
//! Two reasons. Windows looks for linked libraries next to the exe first, and
//! this app lives in Downloads and may run as admin, so a planted version.dll
//! must never be picked up: everything here is loaded from System32 only. And
//! some of these don't exist on every Windows version, which should cost a
//! reading rather than keep the app from starting.

use super::wide;
use std::ffi::{c_void, CStr};
use std::mem::transmute_copy;
use std::ptr::null_mut;
use std::sync::OnceLock;
use windows_sys::Wdk::Graphics::Direct3D::*;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::LibraryLoader::*;
use windows_sys::Win32::System::Performance::{PERF_COUNTER_IDENTIFIER, PERF_DATA_HEADER};

pub type Status = i32;

fn library(name: &str) -> HMODULE {
    unsafe { LoadLibraryExW(wide(name).as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) }
}

/// Safety: `F` must be the function's real signature.
pub unsafe fn load<F: Copy>(dll: HMODULE, name: &CStr) -> Option<F> {
    find(dll, name.as_ptr().cast())
}

unsafe fn find<F: Copy>(dll: HMODULE, name: *const u8) -> Option<F> {
    const { assert!(size_of::<F>() == size_of::<usize>()) };
    if dll.is_null() {
        return None;
    }
    GetProcAddress(dll, name).map(|f| transmute_copy::<_, F>(&f))
}

pub struct Dwm {
    pub set: Option<unsafe extern "system" fn(HWND, u32, *const c_void, u32) -> i32>,
    pub get: Option<unsafe extern "system" fn(HWND, u32, *mut c_void, u32) -> i32>,
    pub flush: Option<unsafe extern "system" fn() -> i32>,
}

pub fn dwm() -> &'static Dwm {
    static D: OnceLock<Dwm> = OnceLock::new();
    D.get_or_init(|| unsafe {
        let m = library("dwmapi.dll");
        Dwm { set: load(m, c"DwmSetWindowAttribute"), get: load(m, c"DwmGetWindowAttribute"), flush: load(m, c"DwmFlush") }
    })
}

pub struct Version {
    pub size: unsafe extern "system" fn(*const u16, *mut u32) -> u32,
    pub info: unsafe extern "system" fn(*const u16, u32, u32, *mut c_void) -> BOOL,
    pub value: unsafe extern "system" fn(*const c_void, *const u16, *mut *mut c_void, *mut u32) -> BOOL,
}

type BOOL = i32;

pub fn version() -> Option<&'static Version> {
    static V: OnceLock<Option<Version>> = OnceLock::new();
    V.get_or_init(|| unsafe {
        let m = library("version.dll");
        Some(Version {
            size: load(m, c"GetFileVersionInfoSizeW")?,
            info: load(m, c"GetFileVersionInfoW")?,
            value: load(m, c"VerQueryValueW")?,
        })
    })
    .as_ref()
}

/// The process ids using one graphics card. Not in Microsoft's headers; the
/// layout is from System Informer's ntd3dkmt.h.
#[repr(C)]
pub struct EnumProcesses {
    pub luid: LUID,
    pub ids: *mut u32,
    pub count: usize,
}

pub struct Kmt {
    pub adapters: unsafe extern "system" fn(*mut D3DKMT_ENUMADAPTERS2) -> Status,
    pub query: unsafe extern "system" fn(*mut D3DKMT_QUERYADAPTERINFO) -> Status,
    pub statistics: unsafe extern "system" fn(*mut D3DKMT_QUERYSTATISTICS) -> Status,
    pub close: unsafe extern "system" fn(*const D3DKMT_CLOSEADAPTER) -> Status,
    pub processes: Option<unsafe extern "system" fn(*mut EnumProcesses) -> Status>,
}

pub fn kmt() -> Option<&'static Kmt> {
    static K: OnceLock<Option<Kmt>> = OnceLock::new();
    K.get_or_init(|| unsafe {
        if on_wine() {
            // Wine lists these but aborts the program when they're called.
            return None;
        }
        let m = library("gdi32.dll");
        Some(Kmt {
            adapters: load(m, c"D3DKMTEnumAdapters2")?,
            query: load(m, c"D3DKMTQueryAdapterInfo")?,
            statistics: load(m, c"D3DKMTQueryStatistics")?,
            close: load(m, c"D3DKMTCloseAdapter")?,
            processes: load(m, c"D3DKMTEnumProcesses"),
        })
    })
    .as_ref()
}

/// Readers for Windows' performance counters.
pub struct Perf {
    pub open: unsafe extern "system" fn(*const u16, *mut HANDLE) -> u32,
    pub add: unsafe extern "system" fn(HANDLE, *mut PERF_COUNTER_IDENTIFIER, u32) -> u32,
    pub query: unsafe extern "system" fn(HANDLE, *mut PERF_DATA_HEADER, u32, *mut u32) -> u32,
    pub close: unsafe extern "system" fn(HANDLE) -> u32,
}

pub fn perf() -> Option<&'static Perf> {
    static P: OnceLock<Option<Perf>> = OnceLock::new();
    P.get_or_init(|| unsafe {
        if on_wine() {
            return None;
        }
        let m = library("advapi32.dll");
        Some(Perf {
            open: load(m, c"PerfOpenQueryHandle")?,
            add: load(m, c"PerfAddCounters")?,
            query: load(m, c"PerfQueryCounterData")?,
            close: load(m, c"PerfCloseQueryHandle")?,
        })
    })
    .as_ref()
}

/// The same question as `NtQuerySystemInformation`, about one group of 64
/// processor threads. Only PCs with more than that have a second group.
pub unsafe fn query_group(class: i32, group: u16, out: *mut c_void, size: u32, need: *mut u32) -> Status {
    type Ex = unsafe extern "system" fn(i32, *const c_void, u32, *mut c_void, u32, *mut u32) -> Status;
    match load::<Ex>(GetModuleHandleW(wide("ntdll.dll").as_ptr()), c"NtQuerySystemInformationEx") {
        Some(f) => f(class, (&raw const group).cast(), 2, out, size, need),
        None => -1,
    }
}

/// Lets an admin's copy look at, and end, services and the like. Being admin
/// alone isn't enough: Windows leaves this right switched off.
pub fn debug_privilege() {
    use windows_sys::Win32::Security::*;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    unsafe {
        let mut token = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut token) == 0 {
            return;
        }
        let mut p: TOKEN_PRIVILEGES = std::mem::zeroed();
        p.PrivilegeCount = 1;
        p.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
        if LookupPrivilegeValueW(std::ptr::null(), wide("SeDebugPrivilege").as_ptr(), &mut p.Privileges[0].Luid) != 0 {
            AdjustTokenPrivileges(token, 0, &p, 0, null_mut(), null_mut());
        }
        CloseHandle(token);
    }
}

/// Has the title bar's menu, which Windows draws, match the window. The
/// functions for that have numbers instead of names, the same ones since 2019.
pub fn menus(dark: bool) {
    type Prefer = unsafe extern "system" fn(i32) -> i32;
    type Refresh = unsafe extern "system" fn();
    static F: OnceLock<Option<(Prefer, Refresh)>> = OnceLock::new();
    let f = F.get_or_init(|| unsafe {
        if on_wine() || build() < 18362 {
            return None;
        }
        let m = library("uxtheme.dll");
        Some((find(m, std::ptr::without_provenance(135))?, find(m, std::ptr::without_provenance(136))?))
    });
    if let Some((prefer, refresh)) = f {
        const FORCE_DARK: i32 = 2;
        const FORCE_LIGHT: i32 = 3;
        unsafe {
            prefer(if dark { FORCE_DARK } else { FORCE_LIGHT });
            refresh();
        }
    }
}

/// On another virtual desktop, or a store app that isn't really showing.
pub fn cloaked(window: HWND) -> bool {
    const CLOAKED: u32 = 14;
    let mut v = 0u32;
    dwm().get.is_some_and(|f| unsafe { f(window, CLOAKED, (&mut v as *mut u32).cast(), 4) } >= 0 && v != 0)
}

/// The frozen window that `window` stands in for, or null if it's a real one.
pub fn behind_ghost(window: HWND) -> HWND {
    type Real = unsafe extern "system" fn(HWND) -> HWND;
    static F: OnceLock<Option<Real>> = OnceLock::new();
    let f = F.get_or_init(|| unsafe { load(GetModuleHandleW(wide("user32.dll").as_ptr()), c"HungWindowFromGhostWindow") });
    f.map_or(null_mut(), |f| unsafe { f(window) })
}

/// Keeps input methods for Asian languages out of this process.
pub fn no_ime() {
    type Disable = unsafe extern "system" fn(u32) -> i32;
    if let Some(f) = unsafe { load::<Disable>(library("imm32.dll"), c"ImmDisableIME") } {
        unsafe { f(u32::MAX) };
    }
}

/// The real build number, like 26200. Windows tells apps an older one.
pub fn build() -> u32 {
    #[repr(C)]
    struct Version {
        size: u32,
        major: u32,
        minor: u32,
        build: u32,
        platform: u32,
        pack: [u16; 128],
    }
    type Get = unsafe extern "system" fn(*mut Version) -> Status;
    unsafe {
        let mut v: Version = std::mem::zeroed();
        v.size = size_of::<Version>() as u32;
        if let Some(f) = load::<Get>(GetModuleHandleW(wide("ntdll.dll").as_ptr()), c"RtlGetVersion") {
            f(&mut v);
        }
        v.build
    }
}

pub fn on_wine() -> bool {
    unsafe { load::<usize>(GetModuleHandleW(wide("ntdll.dll").as_ptr()), c"wine_get_version").is_some() }
}

/// Opens a link in the normal browser, or the taskbar and desktop when `what`
/// is empty. Going through Explorer keeps admin rights from being passed on,
/// and starting it by its full path, without asking the registry how, keeps
/// anything else from taking its place.
pub fn explore(what: &str) -> bool {
    use windows_sys::Win32::System::SystemInformation::GetSystemWindowsDirectoryW;
    use windows_sys::Win32::System::Threading::*;
    unsafe {
        let mut dir = [0u16; 260];
        GetSystemWindowsDirectoryW(dir.as_mut_ptr(), dir.len() as u32);
        let exe = format!(r"{}\explorer.exe", super::narrow(&dir));
        let mut line = wide(&format!("\"{exe}\" {what}"));
        let mut start: STARTUPINFOW = std::mem::zeroed();
        start.cb = size_of::<STARTUPINFOW>() as u32;
        let mut p: PROCESS_INFORMATION = std::mem::zeroed();
        let ok = CreateProcessW(wide(&exe).as_ptr(), line.as_mut_ptr(), std::ptr::null(), std::ptr::null(), 0, 0, std::ptr::null(), std::ptr::null(), &start, &mut p);
        if ok != 0 {
            CloseHandle(p.hThread);
            CloseHandle(p.hProcess);
        }
        ok != 0
    }
}

/// Whether the taskbar slides out of view when it isn't used.
pub fn taskbar_hides() -> bool {
    #[repr(C)]
    struct Bar {
        size: u32,
        window: HWND,
        message: u32,
        edge: u32,
        at: RECT,
        extra: LPARAM,
    }
    type Ask = unsafe extern "system" fn(u32, *mut Bar) -> usize;
    const GET_STATE: u32 = 4;
    unsafe {
        let Some(f) = load::<Ask>(library("shell32.dll"), c"SHAppBarMessage") else { return false };
        let mut b: Bar = std::mem::zeroed();
        b.size = size_of::<Bar>() as u32;
        f(GET_STATE, &mut b) & 1 != 0
    }
}

/// Relaunches a program. shell32 only loads when it's needed.
pub fn shell(verb: &str, file: &str, args: &str) -> bool {
    type Exec = unsafe extern "system" fn(HWND, *const u16, *const u16, *const u16, *const u16, i32) -> isize;
    unsafe {
        let Some(f) = load::<Exec>(library("shell32.dll"), c"ShellExecuteW") else { return false };
        f(null_mut(), wide(verb).as_ptr(), wide(file).as_ptr(), wide(args).as_ptr(), std::ptr::null(), 1) > 32
    }
}
