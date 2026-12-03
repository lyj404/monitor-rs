#[cfg(target_arch = "x86")]
use std::arch::x86::__cpuid;
#[cfg(target_arch = "x86_64")]
use std::arch::x86_64::__cpuid;
use std::ffi::{OsString, c_void};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::PathBuf;
use std::ptr::null_mut;

use super::PawnIoStatus;

type Handle = *mut c_void;
type Open = unsafe extern "system" fn(*mut Handle) -> i32;
type Load = unsafe extern "system" fn(Handle, *const u8, usize) -> i32;
type Execute = unsafe extern "system" fn(
    Handle,
    *const u8,
    *const u64,
    usize,
    *mut u64,
    usize,
    *mut usize,
) -> i32;

const SIGNED_INTEL_MODULE: &[u8] = include_bytes!("../../../assets/pawnio/IntelMSR.bin");
const IA32_TEMPERATURE_TARGET: u64 = 0x1a2;
const IA32_PACKAGE_THERM_STATUS: u64 = 0x1b1;
const LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR: u32 = 0x100;
const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x800;
const CSIDL_PROGRAM_FILES: i32 = 0x26;
const E_ACCESSDENIED: i32 = 0x8007_0005u32 as i32;

#[derive(Default)]
#[repr(C)]
struct ProcessorNumber {
    group: u16,
    number: u8,
    reserved: u8,
}

#[derive(Default)]
#[repr(C)]
struct GroupAffinity {
    mask: usize,
    group: u16,
    reserved: [u16; 3],
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn LoadLibraryExW(path: *const u16, file: Handle, flags: u32) -> Handle;
    fn FreeLibrary(library: Handle) -> i32;
    fn GetProcAddress(library: Handle, name: *const u8) -> *const c_void;
    fn GetCurrentProcessorNumberEx(processor: *mut ProcessorNumber);
    fn GetCurrentThread() -> Handle;
    fn SetThreadGroupAffinity(
        thread: Handle,
        new_affinity: *const GroupAffinity,
        previous_affinity: *mut GroupAffinity,
    ) -> i32;
}

#[link(name = "shell32")]
unsafe extern "system" {
    fn SHGetFolderPathW(
        owner: Handle,
        folder: i32,
        token: Handle,
        flags: u32,
        path: *mut u16,
    ) -> i32;
}

struct Library(Handle);

impl Library {
    fn load() -> Result<Self, PawnIoStatus> {
        let mut directory = [0u16; 260];
        if unsafe {
            SHGetFolderPathW(
                null_mut(),
                CSIDL_PROGRAM_FILES,
                null_mut(),
                0,
                directory.as_mut_ptr(),
            )
        } != 0
        {
            return Err(PawnIoStatus::Unavailable);
        }
        let end = directory
            .iter()
            .position(|&unit| unit == 0)
            .ok_or(PawnIoStatus::Unavailable)?;
        let program_files = OsString::from_wide(&directory[..end]);
        let path = PathBuf::from(program_files).join(r"PawnIO\PawnIOLib.dll");
        if !path.is_absolute() {
            return Err(PawnIoStatus::Unavailable);
        }
        match path.try_exists() {
            Ok(false) => return Err(PawnIoStatus::Missing),
            Err(_) => return Err(PawnIoStatus::Unavailable),
            Ok(true) => {}
        }
        let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        // Load the installed library and limit resolution of its dependencies to trusted paths.
        let handle = unsafe {
            LoadLibraryExW(
                path.as_ptr(),
                null_mut(),
                LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
        };
        (!handle.is_null())
            .then(|| Self(handle))
            .ok_or(PawnIoStatus::Unavailable)
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        unsafe { FreeLibrary(self.0) };
    }
}

struct PinnedThread(GroupAffinity);

impl PinnedThread {
    fn pin() -> Option<Self> {
        let mut cpu = ProcessorNumber::default();
        // The two registers must be read on the same logical processor.
        unsafe { GetCurrentProcessorNumberEx(&mut cpu) };
        let affinity = GroupAffinity {
            mask: 1usize.checked_shl(cpu.number.into())?,
            group: cpu.group,
            reserved: [0; 3],
        };
        let mut previous = GroupAffinity::default();
        if unsafe { SetThreadGroupAffinity(GetCurrentThread(), &affinity, &mut previous) } == 0 {
            return None;
        }
        Some(Self(previous))
    }
}

impl Drop for PinnedThread {
    fn drop(&mut self) {
        unsafe { SetThreadGroupAffinity(GetCurrentThread(), &self.0, null_mut()) };
    }
}

pub(super) struct IntelPackage {
    device: OwnedHandle,
    execute: Execute,
    _library: Library,
}

impl IntelPackage {
    pub(super) fn open() -> Result<Self, PawnIoStatus> {
        let cpu = __cpuid(0);
        let vendor = (cpu.ebx, cpu.edx, cpu.ecx);
        let intel = (
            u32::from_le_bytes(*b"Genu"),
            u32::from_le_bytes(*b"ineI"),
            u32::from_le_bytes(*b"ntel"),
        );
        if vendor != intel || cpu.eax < 6 || __cpuid(6).eax & (1 << 6) == 0 {
            return Err(PawnIoStatus::Unsupported);
        }

        let library = Library::load()?;
        // The function types match the installed PawnIOLib header. Keep the DLL loaded
        // for as long as any of these addresses can be called.
        let (open, load, execute) = unsafe {
            let open = GetProcAddress(library.0, c"pawnio_open".as_ptr().cast());
            let load = GetProcAddress(library.0, c"pawnio_load".as_ptr().cast());
            let execute = GetProcAddress(library.0, c"pawnio_execute".as_ptr().cast());
            if open.is_null() || load.is_null() || execute.is_null() {
                return Err(PawnIoStatus::Unavailable);
            }
            (
                std::mem::transmute::<*const c_void, Open>(open),
                std::mem::transmute::<*const c_void, Load>(load),
                std::mem::transmute::<*const c_void, Execute>(execute),
            )
        };
        let mut device = null_mut();
        let result = unsafe { open(&mut device) };
        if result == E_ACCESSDENIED {
            return Err(PawnIoStatus::AccessDenied);
        }
        if result != 0 || device.is_null() {
            return Err(PawnIoStatus::Unavailable);
        }
        let device = unsafe { OwnedHandle::from_raw_handle(device) };
        let result = unsafe {
            load(
                device.as_raw_handle(),
                SIGNED_INTEL_MODULE.as_ptr(),
                SIGNED_INTEL_MODULE.len(),
            )
        };
        if result == E_ACCESSDENIED {
            return Err(PawnIoStatus::AccessDenied);
        }
        if result != 0 {
            return Err(PawnIoStatus::Unavailable);
        }
        Ok(Self {
            device,
            execute,
            _library: library,
        })
    }

    pub(super) fn sample(&self) -> Option<f64> {
        let _pinned = PinnedThread::pin()?;
        let target = self.read_msr(IA32_TEMPERATURE_TARGET)?;
        let status = self.read_msr(IA32_PACKAGE_THERM_STATUS)?;
        package_celsius(target, status)
    }

    fn read_msr(&self, register: u64) -> Option<u64> {
        let mut value = 0;
        let mut count = 0;
        // IntelMSR takes one register index and returns one 64-bit value.
        let hr = unsafe {
            (self.execute)(
                self.device.as_raw_handle(),
                c"ioctl_read_msr".as_ptr().cast(),
                &register,
                1,
                &mut value,
                1,
                &mut count,
            )
        };
        (hr == 0 && count == 1).then_some(value)
    }
}

fn package_celsius(target: u64, status: u64) -> Option<f64> {
    let tj_max = ((target >> 16) & 0xff) as u8;
    if tj_max == 0 || status & (1 << 31) == 0 {
        return None;
    }
    let distance = ((status >> 16) & 0x7f) as u8;
    Some(f64::from(tj_max) - f64::from(distance))
}

#[cfg(test)]
mod tests {
    use super::package_celsius;

    #[test]
    fn decodes_package_temperature_only_when_the_registers_are_valid() {
        let target = 100 << 16;
        let status = (1 << 31) | (35 << 16) | 1;
        assert_eq!(package_celsius(target, status), Some(65.0));
        assert_eq!(package_celsius(target, status & !(1 << 31)), None);
        assert_eq!(package_celsius(0, status), None);
        assert_eq!(package_celsius(target, 1 << 31), Some(100.0));
    }
}
