//! A window that tells why glacier stopped. Another glacier shows it: the one that failed may not
//! be able to.

use std::ptr::null_mut;
use windows_sys::Win32::Foundation::MAX_PATH;
use windows_sys::Win32::System::Diagnostics::Debug::{EXCEPTION_POINTERS, SetUnhandledExceptionFilter};
use windows_sys::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleFileNameW, GetModuleHandleExW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MB_SETFOREGROUND, MessageBoxW};

const ARGUMENT: &str = "--stopped";

pub fn show(why: &str) {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe).args([ARGUMENT, why]).spawn();
    }
}

/// Whether glacier was started for the message, which has been read then.
pub fn asked() -> bool {
    let mut args = std::env::args_os().skip(1);
    if args.next().is_none_or(|first| first != ARGUMENT) {
        return false;
    }
    let why = args.next().unwrap_or_default();
    let text = format!(
        "Glacier had to stop:\n\n{}\n\nMore about it is in %LOCALAPPDATA%\\glacier\\crash.log\nYou can report it at https://github.com/qatoqat/glacier/issues\n(Ctrl+C copies this message)",
        why.to_string_lossy()
    );
    let (text, title) = (wide(&text), wide("Glacier"));
    // SAFETY: both texts end with a zero and outlive the call; it needs no owner window.
    unsafe { MessageBoxW(null_mut(), text.as_ptr(), title.as_ptr(), MB_OK | MB_ICONERROR | MB_SETFOREGROUND) };
    true
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().filter(|&c| c != 0).chain([0]).collect()
}

/// Crashes that are no panics, such as a graphics driver's, are logged and shown too.
pub fn on_fault() {
    // SAFETY: `fault` stays valid, being a function of the program.
    unsafe { SetUnhandledExceptionFilter(Some(fault)) };
}

unsafe extern "system" fn fault(about: *const EXCEPTION_POINTERS) -> i32 {
    // SAFETY: Windows passes a valid record of the exception.
    let (code, address) = unsafe { ((*(*about).ExceptionRecord).ExceptionCode, (*(*about).ExceptionRecord).ExceptionAddress) };
    let why = format!("crash {code:#010x} in {}", module(address).unwrap_or_else(|| "unknown code".into()));
    super::log(&why);
    show(&why);
    // EXCEPTION_EXECUTE_HANDLER: the process ends.
    1
}

/// The file name of the program or library that has this address, and where in it.
fn module(address: *const std::ffi::c_void) -> Option<String> {
    let mut module = null_mut();
    let mut path = [0; MAX_PATH as usize];
    let flags = GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
    // SAFETY: with these flags the second argument is an address, only looked up; `module` and
    // `path` are valid for writing, `path` for its length.
    let length = unsafe {
        if GetModuleHandleExW(flags, address.cast(), &mut module) == 0 {
            return None;
        }
        GetModuleFileNameW(module, path.as_mut_ptr(), MAX_PATH)
    };
    let path = String::from_utf16_lossy(&path[..length as usize]);
    Some(format!("{} at {:#x}", path.rsplit('\\').next()?, address.addr() - module.addr()))
}
