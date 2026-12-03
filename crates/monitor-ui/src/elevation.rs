use std::ffi::OsStr;
use std::io;
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::ERROR_CANCELLED;
use windows_sys::Win32::Security::{
    GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation,
};
use windows_sys::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows_sys::Win32::UI::Shell::{
    SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MessageBoxW, SW_SHOWNORMAL};

const ELEVATION_RELAUNCH: &str = "--elevation-relaunch";

pub(crate) fn continue_running(settings_only: bool) -> io::Result<bool> {
    if is_elevated()? {
        return Ok(true);
    }
    if std::env::args_os()
        .skip(1)
        .any(|arg| arg == ELEVATION_RELAUNCH)
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Windows 未授予管理员权限",
        ));
    }

    let exe = wide(std::env::current_exe()?.as_os_str());
    let args = if settings_only {
        format!("--settings {ELEVATION_RELAUNCH}")
    } else {
        ELEVATION_RELAUNCH.into()
    };
    let args = wide(OsStr::new(&args));
    let verb = wide(OsStr::new("runas"));
    let mut request = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpVerb: verb.as_ptr(),
        lpFile: exe.as_ptr(),
        lpParameters: args.as_ptr(),
        nShow: SW_SHOWNORMAL,
        ..Default::default()
    };

    // The shell may use COM during process activation. Read the shell error before
    // uninitializing COM, as Windows only preserves the most recent error on the thread.
    let initialized = unsafe {
        CoInitializeEx(
            null(),
            (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
        )
    };
    if initialized < 0 {
        return Err(io::Error::other(format!(
            "无法初始化 Windows Shell（0x{:08X}）",
            initialized as u32
        )));
    }
    let error = (unsafe { ShellExecuteExW(&mut request) } == 0).then(io::Error::last_os_error);
    unsafe { CoUninitialize() };
    match error {
        Some(error) if error.raw_os_error() != Some(ERROR_CANCELLED as i32) => Err(error),
        _ => Ok(false),
    }
}

fn is_elevated() -> io::Result<bool> {
    let mut token = null_mut();
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let token = unsafe { OwnedHandle::from_raw_handle(token) };
    let mut elevation = TOKEN_ELEVATION::default();
    let mut returned = 0;
    if unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenElevation,
            (&mut elevation as *mut TOKEN_ELEVATION).cast(),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut returned,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(elevation.TokenIsElevated != 0)
}

pub(crate) fn show_error(error: &io::Error) {
    let message = wide(OsStr::new(&format!(
        "无法以管理员身份启动资源监控。{error}"
    )));
    let title = wide(OsStr::new("资源监控"));
    unsafe { MessageBoxW(null_mut(), message.as_ptr(), title.as_ptr(), MB_ICONERROR) };
}

fn wide(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain([0]).collect()
}
