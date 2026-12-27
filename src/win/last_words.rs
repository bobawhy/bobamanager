//! When the app can't go on, it says why instead of just vanishing.

use super::{api, narrow, wide};
use std::panic::PanicHookInfo;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use windows_sys::Win32::System::Diagnostics::Debug::{SetUnhandledExceptionFilter, EXCEPTION_POINTERS};
use windows_sys::Win32::System::LibraryLoader::*;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub fn prepare() {
    std::panic::set_hook(Box::new(|why: &PanicHookInfo| say(&why.to_string())));
    unsafe { SetUnhandledExceptionFilter(Some(fault)) };
}

/// Something went wrong outside of Rust's reach, like in a driver's library.
unsafe extern "system" fn fault(e: *const EXCEPTION_POINTERS) -> i32 {
    let r = &*(*e).ExceptionRecord;
    let at = r.ExceptionAddress;
    let (mut module, mut file) = (null_mut(), [0u16; 260]);
    let by_address = GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
    if GetModuleHandleExW(by_address, at.cast(), &mut module) != 0 {
        GetModuleFileNameW(module, file.as_mut_ptr(), file.len() as u32);
    }
    say(&format!("error {:08x} at {}+{:x}", r.ExceptionCode, narrow(&file), at as usize - module as usize))
}

fn say(what: &str) -> ! {
    static SAID: AtomicBool = AtomicBool::new(false);
    if SAID.swap(true, SeqCst) {
        // Another thread is already at it. This one can only make it worse.
        loop {
            std::thread::park();
        }
    }
    let text = format!(
        "bobamanager hit a bug and has to close.\n\nPress Ctrl+C to copy this, so it can be fixed:\n\nbobamanager {}, Windows build {}\n{what}",
        env!("CARGO_PKG_VERSION"),
        api::build()
    );
    // On a thread of its own, or the window would carry on behind the message.
    let shown = std::thread::Builder::new().spawn(move || unsafe {
        MessageBoxW(null_mut(), wide(&text).as_ptr(), wide("bobamanager").as_ptr(), MB_ICONERROR | MB_SETFOREGROUND);
    });
    let _ = shown.map(|t| t.join());
    unsafe { TerminateProcess(GetCurrentProcess(), 1) };
    std::process::abort()
}
