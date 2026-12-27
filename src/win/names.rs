//! Friendly names and icons, looked up once per app and only for rows that
//! are actually on screen. All of this reads files, which can be slow, so it
//! never runs on the window's own thread.

use super::{api, narrow, wide};
use crate::gfx::Icon;
use crate::text::Mask;
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use std::sync::{Arc, Mutex, OnceLock};
use windows_sys::Wdk::System::SystemInformation::NtQuerySystemInformation;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// One program, however many processes run it.
pub struct Program {
    pub id: u32,
    pub exe: Arc<str>,
    /// Tells it apart from every other program: the full path, or just the
    /// name for the ones that live in Windows' own folder.
    key: Box<str>,
    /// Where it is on disk, as a device path.
    path: Option<Box<[u16]>>,
    /// It's where Windows keeps a file by that name, not just called that.
    genuine: bool,
    /// Windows needs it.
    pub locked: bool,
}

/// Every program seen so far. Their position is their id.
#[derive(Default)]
pub struct Programs(Mutex<Vec<Arc<Program>>>);

impl Programs {
    /// Finds or adds the program that process `pid` runs.
    pub fn of(&self, pid: u32, name: &[u16]) -> Arc<Program> {
        let path = native_path(pid);
        let exe = match name {
            [] if pid == 4 => "System".to_owned(),
            [] => "Unnamed process".to_owned(),
            n => String::from_utf16_lossy(n),
        };
        let (key, system) = key(&exe, path.as_deref());
        let genuine = system || is_shell(&key) || is_defender(&key);
        let mut all = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(p) = all.iter().find(|p| *p.key == *key) {
            return p.clone();
        }
        let p = Arc::new(Program {
            id: all.len() as u32,
            genuine,
            locked: system && LOCKED.contains(&exe.to_ascii_lowercase().as_str()),
            exe: exe.into(),
            key: key.into(),
            path: path.map(Vec::into_boxed_slice),
        });
        all.push(p.clone());
        p
    }

    pub fn get(&self, id: u32) -> Option<Arc<Program>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).get(id as usize).cloned()
    }
}

impl Program {
    /// Whether process `pid` runs this program right now.
    pub fn runs_in(&self, pid: u32, name: &[u16]) -> bool {
        let exe = String::from_utf16_lossy(name);
        exe.eq_ignore_ascii_case(&self.exe) && *key(&exe, native_path(pid).as_deref()).0 == *self.key
    }

    /// The Windows shell: taskbar, desktop and folder windows.
    pub fn is_shell(&self) -> bool {
        is_shell(&self.key)
    }

    /// Windows brings its shell back unless the exit code is 1, which is what
    /// Task Manager uses.
    pub fn exit_code(&self) -> u32 {
        if self.is_shell() { 2 } else { 1 }
    }

    /// Its file, the way Explorer writes it.
    pub fn file(&self) -> Option<String> {
        self.path.as_deref().and_then(dos_path).map(|p| narrow(&p))
    }

    /// The folders its file is in, starting with the drive.
    pub fn folders(&self) -> String {
        let path = self.path.as_deref().unwrap_or_default();
        // Not everything has a letter. Then it's \Device\HarddiskVolume3.
        let (path, skip) = dos_path(path).map_or_else(|| (String::from_utf16_lossy(path), 2), |p| (narrow(&p), 0));
        let parts: Vec<&str> = path.split('\\').filter(|p| !p.is_empty()).collect();
        parts.get(skip..parts.len().saturating_sub(1)).unwrap_or_default().join("\\")
    }

    /// The name of a part of Windows whose own description says little.
    fn known(&self) -> Option<&'static str> {
        self.genuine.then(|| known(&self.exe)).flatten()
    }

    /// A readable name to show until the file itself has been looked at.
    pub fn short_name(&self) -> String {
        self.known().map(str::to_owned).unwrap_or_else(|| {
            // A file can be called just ".exe". Then that's its name.
            let stem = match self.exe.len().checked_sub(4).and_then(|n| self.exe.split_at_checked(n)) {
                Some((stem, end)) if end.eq_ignore_ascii_case(".exe") => stem.trim(),
                _ => self.exe.trim(),
            };
            if stem.is_empty() { &self.exe } else { stem }.to_owned()
        })
    }

    /// Name and icon, read from the file. No size means no icon.
    pub fn look_up(&self, icon_px: u32) -> (String, Option<Icon>) {
        let path = self.path.as_deref().and_then(dos_path);
        let name = self
            .known()
            .map(str::to_owned)
            .or_else(|| path.as_deref().and_then(description))
            .unwrap_or_else(|| self.short_name());
        (name, path.as_deref().filter(|_| icon_px > 0).and_then(|p| icon(p, icon_px)))
    }
}

fn is_shell(key: &str) -> bool {
    key.strip_prefix(windows_folder()) == Some("explorer.exe")
}

/// Defender lives outside of the Windows folder, in places that only Windows
/// can write to.
fn is_defender(key: &str) -> bool {
    let windows = windows_folder().trim_end_matches('\\');
    let drive = &windows[..windows.rfind('\\').map_or(0, |i| i + 1)];
    key.strip_prefix(drive).is_some_and(|k| [r"programdata\microsoft\windows defender\", r"program files\windows defender\"].iter().any(|p| k.starts_with(p)))
}

/// What a program is told apart by, and whether it's one of Windows' own.
fn key(exe: &str, path: Option<&[u16]>) -> (String, bool) {
    let Some(path) = path else { return (exe.to_lowercase(), true) };
    let path = String::from_utf16_lossy(path).to_lowercase();
    if path.strip_prefix(windows_folder()).is_some_and(|r| r.starts_with("system32\\") || r.starts_with("syswow64\\")) {
        (exe.to_lowercase(), true)
    } else {
        (path, false)
    }
}

/// Like `\device\harddiskvolume3\windows\`, in lower case.
fn windows_folder() -> &'static str {
    use windows_sys::Win32::System::SystemInformation::GetSystemWindowsDirectoryW;
    static F: OnceLock<String> = OnceLock::new();
    F.get_or_init(|| {
        let mut buf = [0u16; 260];
        unsafe { GetSystemWindowsDirectoryW(buf.as_mut_ptr(), buf.len() as u32) };
        let dir = narrow(&buf).to_lowercase();
        match dir.get(..1).and_then(|d| device(d.as_bytes()[0].to_ascii_uppercase())) {
            Some(d) => format!("{}{}\\", String::from_utf16_lossy(&d).to_lowercase(), &dir[2..]),
            None => dir + "\\",
        }
    })
}

/// The device behind a drive letter.
fn device(drive: u8) -> Option<Vec<u16>> {
    let mut dev = [0u16; 260];
    let n = unsafe { QueryDosDeviceW([drive as u16, b':' as u16, 0].as_ptr(), dev.as_mut_ptr(), dev.len() as u32) };
    let len = dev.iter().position(|&c| c == 0).unwrap_or(0);
    (n > 0 && len > 0).then(|| dev[..len].to_vec())
}

/// `\Device\HarddiskVolume3\Games\...` becomes `D:\Games\...`, with a NUL.
fn dos_path(path: &[u16]) -> Option<Vec<u16>> {
    let net: Vec<u16> = r"\Device\Mup\".encode_utf16().collect();
    if let Some(rest) = path.strip_prefix(&net[..]) {
        return Some(r"\\".encode_utf16().chain(rest.iter().copied()).chain(Some(0)).collect());
    }
    (b'C'..=b'Z').chain(*b"AB").find_map(|drive| {
        let rest = path.strip_prefix(&device(drive)?[..])?;
        (rest.first() == Some(&(b'\\' as u16)))
            .then(|| [drive as u16, b':' as u16].into_iter().chain(rest.iter().copied()).chain(Some(0)).collect())
    })
}

/// Where a process' exe is on disk. Windows gives this out for any process,
/// including the ones a normal user may not open.
fn native_path(pid: u32) -> Option<Vec<u16>> {
    // Parts of the kernel, like Memory Compression, have a name instead.
    reported_path(pid).filter(|p| p.first() == Some(&(b'\\' as u16)))
}

fn reported_path(pid: u32) -> Option<Vec<u16>> {
    #[repr(C)]
    struct Request {
        pid: usize,
        len: u16,
        max: u16,
        buf: *mut u16,
    }
    const PROCESS_ID_INFO: i32 = 88;
    let mut buf = vec![0u16; 1024];
    let mut q = Request { pid: pid as usize, len: 0, max: 2048, buf: buf.as_mut_ptr() };
    let size = size_of::<Request>() as u32;
    let mut st = unsafe { NtQuerySystemInformation(PROCESS_ID_INFO, (&mut q as *mut Request).cast(), size, null_mut()) };
    if st == STATUS_INFO_LENGTH_MISMATCH && q.max > 2048 {
        buf.resize(q.max as usize / 2 + 1, 0);
        q.buf = buf.as_mut_ptr();
        st = unsafe { NtQuerySystemInformation(PROCESS_ID_INFO, (&mut q as *mut Request).cast(), size, null_mut()) };
    }
    if st >= 0 && q.len > 0 {
        buf.truncate(q.len as usize / 2);
        return Some(buf);
    }
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut n = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_NATIVE, buf.as_mut_ptr(), &mut n) != 0;
        CloseHandle(h);
        buf.truncate(n as usize);
        ok.then_some(buf)
    }
}

/// Windows parts whose own descriptions are missing or unhelpful.
fn known(exe: &str) -> Option<&'static str> {
    Some(match exe.to_ascii_lowercase().as_str() {
        "svchost.exe" => "Service Host",
        "system" => "Windows Kernel",
        "registry" => "Registry Cache",
        "memory compression" | "memcompression" => "Memory Compression",
        "secure system" => "Secure System",
        "smss.exe" => "Session Manager",
        "csrss.exe" => "Client Server Runtime",
        "wininit.exe" => "Windows Startup",
        "winlogon.exe" => "Windows Sign-in",
        "logonui.exe" => "Lock Screen",
        "sihost.exe" => "Shell Infrastructure Host",
        "services.exe" => "Service Control Manager",
        "lsass.exe" => "Local Security Authority",
        "lsaiso.exe" => "Credential Guard",
        "fontdrvhost.exe" => "Font Driver Host",
        "dwm.exe" => "Desktop Window Manager",
        "msmpeng.exe" => "Defender Antivirus",
        "nissrv.exe" => "Defender Network Inspection",
        "mpdefendercoreservice.exe" => "Defender Core Service",
        "securityhealthservice.exe" => "Windows Security",
        "wmiprvse.exe" => "WMI Provider Host",
        "audiodg.exe" => "Windows Audio",
        "spoolsv.exe" => "Print Spooler",
        "searchindexer.exe" => "Search Indexer",
        "explorer.exe" => "Windows Explorer",
        _ => return None,
    })
}

/// Ending any of these takes Windows down with it, or signs the user out.
const LOCKED: &[&str] = &[
    "system",
    "registry",
    "memory compression",
    "memcompression",
    "secure system",
    "smss.exe",
    "csrss.exe",
    "wininit.exe",
    "winlogon.exe",
    "logonui.exe",
    "sihost.exe",
    "services.exe",
    "lsass.exe",
    "lsaiso.exe",
    "svchost.exe",
    "fontdrvhost.exe",
    "dwm.exe",
];

fn description(path: &[u16]) -> Option<String> {
    let v = api::version()?;
    unsafe {
        let size = (v.size)(path.as_ptr(), null_mut());
        if size == 0 || size > 16 << 20 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        if (v.info)(path.as_ptr(), 0, size, data.as_mut_ptr().cast()) == 0 {
            return None;
        }
        let (mut p, mut n): (*mut c_void, u32) = (null_mut(), 0);
        let mut langs: Vec<(u16, u16)> = Vec::new();
        if (v.value)(data.as_ptr().cast(), wide(r"\VarFileInfo\Translation").as_ptr(), &mut p, &mut n) != 0 {
            for i in 0..(n as usize / 4).min(16) {
                let l = (p as *const [u16; 2]).add(i).read_unaligned();
                langs.push((l[0], l[1]));
            }
        }
        langs.extend([(0x0409, 0x04B0), (0x0409, 0x04E4), (0, 0x04B0)]);
        for (l, cp) in langs {
            let key = wide(&format!(r"\StringFileInfo\{l:04x}{cp:04x}\FileDescription"));
            if (v.value)(data.as_ptr().cast(), key.as_ptr(), &mut p, &mut n) != 0 && n > 1 {
                let s = narrow(std::slice::from_raw_parts(p as *const u16, n as usize));
                let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
                if !s.is_empty() {
                    return Some(s);
                }
            }
        }
        None
    }
}

fn icon(path: &[u16], px: u32) -> Option<Icon> {
    unsafe {
        // Ask for twice the size and average down, which beats GDI's scaler.
        let big = (px * 2) as i32;
        let mut h: HICON = null_mut();
        let got = PrivateExtractIconsW(path.as_ptr(), 0, big, big, &mut h, null_mut(), 1, 0);
        if got == 0 || got == u32::MAX || h.is_null() {
            return None;
        }
        picture(h, big, px, 0.0)
    }
}

/// Reads an icon's pixels and destroys it.
unsafe fn picture(h: HICON, big: i32, px: u32, radius: f32) -> Option<Icon> {
    let mut ii: ICONINFO = zeroed();
    let ok = GetIconInfo(h, &mut ii) != 0;
    let mut out = None;
    if ok && !ii.hbmColor.is_null() {
        let dc = CreateCompatibleDC(null_mut());
        let mut bi: BITMAPINFO = zeroed();
        bi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = big;
        bi.bmiHeader.biHeight = -big;
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        let mut px4 = vec![0u8; (big * big * 4) as usize];
        let lines = GetDIBits(dc, ii.hbmColor, 0, big as u32, px4.as_mut_ptr().cast(), &mut bi, DIB_RGB_COLORS);
        if lines == big {
            if px4.chunks_exact(4).all(|p| p[3] == 0) {
                // Old icons keep their transparency in a separate mask.
                let mut mask = vec![0u8; px4.len()];
                GetDIBits(dc, ii.hbmMask, 0, big as u32, mask.as_mut_ptr().cast(), &mut bi, DIB_RGB_COLORS);
                for (p, m) in px4.chunks_exact_mut(4).zip(mask.chunks_exact(4)) {
                    p[3] = if m[0] == 0 { 255 } else { 0 };
                }
            }
            out = Some(Icon::scaled(&px4, big as u32, px, radius));
        }
        DeleteDC(dc);
    }
    if ok {
        DeleteObject(ii.hbmColor);
        DeleteObject(ii.hbmMask);
    }
    DestroyIcon(h);
    out
}

/// This app's own picture, straight from its exe. It brings its own corners.
pub fn own_picture(px: u32) -> Option<Icon> {
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    // The icon holds a picture drawn for each of these, so take it as it is.
    // Any other size is averaged down from a bigger one.
    let drawn = [16, 20, 24, 30, 32, 36, 40, 48, 60, 64].contains(&px);
    let size = if drawn { px as i32 } else { (px as i32 * 2).max(48) };
    unsafe {
        let h = LoadImageW(GetModuleHandleW(null()), std::ptr::without_provenance(1), IMAGE_ICON, size, size, LR_DEFAULTCOLOR);
        (!h.is_null()).then(|| picture(h.cast(), size, px, 0.0))?
    }
}

/// Draws text the bundled fonts can't spell. Windows gets every script right,
/// including those that join their letters or run from right to left.
pub fn spell(text: &str, px: f32) -> Option<(Mask, f32)> {
    let text: Vec<u16> = text.encode_utf16().take(300).collect();
    unsafe {
        let dc = CreateCompatibleDC(null_mut());
        let font = CreateFontW(-(px.round() as i32), 0, 0, 0, FW_NORMAL as i32, 0, 0, 0, DEFAULT_CHARSET as u32, 0, 0, ANTIALIASED_QUALITY as u32, 0, wide("Segoe UI").as_ptr());
        let first_font = SelectObject(dc, font);
        let mut size: SIZE = zeroed();
        GetTextExtentPoint32W(dc, text.as_ptr(), text.len() as i32, &mut size);
        let mut t: TEXTMETRICW = zeroed();
        GetTextMetricsW(dc, &mut t);
        // Some letters lean out over the space they're given.
        let lean = px.ceil() as i32;
        let (w, h) = (size.cx.clamp(0, 4000) + 2 * lean, t.tmHeight.clamp(1, 400) + lean);
        let mut bi: BITMAPINFO = zeroed();
        bi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = w;
        bi.bmiHeader.biHeight = -h;
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        let mut bits: *mut c_void = null_mut();
        let bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        let mut out = None;
        if !bmp.is_null() && !bits.is_null() {
            let first_bmp = SelectObject(dc, bmp);
            SetTextColor(dc, 0xFF_FFFF);
            SetBkMode(dc, TRANSPARENT as i32);
            ExtTextOutW(dc, lean, lean / 2, 0, null(), text.as_ptr(), text.len() as u32, null());
            GdiFlush();
            let data = std::slice::from_raw_parts(bits as *const u32, (w * h) as usize).iter().map(|p| (p >> 8) as u8).collect();
            out = Some((Mask { left: -lean, top: -(lean / 2 + t.tmAscent), w, h, data }, size.cx as f32));
            SelectObject(dc, first_bmp);
        }
        DeleteObject(bmp);
        SelectObject(dc, first_font);
        DeleteObject(font);
        DeleteDC(dc);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_draws_other_scripts() {
        for s in ["שלום", "مدير المهام", "タスク管理", "Диспетчер"] {
            let (m, w) = spell(s, 20.0).expect(s);
            assert!(w > 10.0 && m.data.len() == (m.w * m.h) as usize, "{s}");
            assert!(m.data.iter().filter(|c| **c > 128).count() > 30, "{s} is blank");
        }
    }

    #[test]
    fn every_program_gets_a_name() {
        let named = |exe: &str| Program { id: 0, exe: exe.into(), key: "".into(), path: None, genuine: false, locked: false }.short_name();
        assert_eq!(named("firefox.exe"), "firefox");
        assert_eq!(named("Setup.EXE"), "Setup");
        assert_eq!(named(".exe"), ".exe");
        assert_eq!(named("  .exe"), "  .exe");
        assert_eq!(named("  boba .exe"), "boba");
        assert_eq!(named("archive.tar"), "archive.tar");
        assert_eq!(named("é"), "é");
    }

    #[test]
    fn parts_of_the_kernel_are_locked() {
        // Windows gives these a name where others have a path, and none at all
        // for the kernel itself.
        for exe in ["Memory Compression", "MemCompression", "Registry", "System"] {
            assert!(key(exe, None).1 && LOCKED.contains(&exe.to_lowercase().as_str()), "{exe}");
        }
    }

    #[test]
    fn a_name_alone_impresses_nobody() {
        let at = |path: &str, exe: &str| {
            let path: Vec<u16> = path.encode_utf16().collect();
            let (key, system) = key(exe, Some(&path));
            let genuine = system || is_shell(&key) || is_defender(&key);
            Program { id: 0, exe: exe.into(), key: key.into(), path: Some(path.into()), genuine, locked: false }
        };
        let windows = windows_folder();
        let real = at(&format!("{windows}explorer.exe"), "explorer.exe");
        assert!(real.is_shell() && real.short_name() == "Windows Explorer");
        let fake = at(r"\Device\HarddiskVolume9\Users\me\windows\explorer.exe", "explorer.exe");
        assert!(!fake.is_shell() && fake.short_name() == "explorer");
        assert_eq!(fake.folders(), r"Users\me\windows");
        assert_eq!(at(&format!("{windows}system32\\audiodg.exe"), "audiodg.exe").short_name(), "Windows Audio");
        assert_eq!(at(r"\Device\HarddiskVolume9\Temp\audiodg.exe", "audiodg.exe").short_name(), "audiodg");
        assert_eq!(at(r"\Device\HarddiskVolume9\x.exe", "x.exe").folders(), "");
        let drive = String::from_utf16_lossy(&device(b'C').unwrap());
        assert_eq!(at(&format!(r"{drive}\Games\bin\x.exe"), "x.exe").folders(), r"C:\Games\bin");
        assert_eq!(at(r"\Device\Mup\nas\games\x.exe", "x.exe").folders(), r"nas\games");
        let defender = windows.replace(r"\windows\", r"\ProgramData\Microsoft\Windows Defender\Platform\4.18\");
        let named = known("msmpeng.exe").unwrap();
        assert_eq!(at(&format!("{defender}MsMpEng.exe"), "MsMpEng.exe").short_name(), named);
        assert_eq!(at(r"\Device\HarddiskVolume9\Temp\ProgramData\Microsoft\Windows Defender\MsMpEng.exe", "MsMpEng.exe").short_name(), "MsMpEng");
    }
}
