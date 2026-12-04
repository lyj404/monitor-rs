use std::ptr::null_mut;

use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
use windows_sys::Win32::System::Diagnostics::Debug::{
    GetThreadErrorMode, SEM_FAILCRITICALERRORS, SetThreadErrorMode,
};
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows_sys::Win32::System::WindowsProgramming::{DRIVE_FIXED, DRIVE_RAMDISK, DRIVE_REMOVABLE};

use crate::{Device, Snapshot, Volume, percent};

mod network;
mod performance;
mod temperature;
pub use temperature::{PawnIoStatus, pawnio_status};

#[derive(Default)]
pub struct Collector {
    performance: Option<performance::Counters>,
    network: network::Interfaces,
    temperature: temperature::CpuTemperature,
}

impl Collector {
    pub fn sample(&mut self) -> Snapshot {
        let mut snapshot = Snapshot {
            memory_percent: memory_percent(),
            volumes: volumes(),
            ..Snapshot::default()
        };
        self.network.sample(&mut snapshot);

        if self.performance.is_none() {
            self.performance = performance::Counters::open();
        }
        if let Some(counters) = &mut self.performance {
            counters.sample(&mut snapshot);
        }
        snapshot.cpu.temperature_celsius = self.temperature.sample(|| {
            self.performance
                .as_ref()
                .and_then(performance::Counters::cpu_zone_temperature)
        });
        snapshot
    }
}

fn device<T>(id: String, metrics: T) -> Device<T> {
    Device {
        label: id.clone(),
        id,
        metrics,
    }
}

fn memory_percent() -> Option<f64> {
    let mut memory = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    if unsafe { GlobalMemoryStatusEx(&mut memory) } == 0 {
        return None;
    }
    percent(
        memory.ullTotalPhys.saturating_sub(memory.ullAvailPhys) as f64,
        memory.ullTotalPhys as f64,
    )
}

fn volumes() -> Vec<Device<Volume>> {
    let drives = unsafe { GetLogicalDrives() };
    if drives == 0 {
        return Vec::new();
    }

    // A removable drive can be present without media. Suppress its system error dialog
    // so one unavailable volume cannot block the sampling thread.
    let mut previous_mode = 0;
    let restore_mode = unsafe {
        SetThreadErrorMode(
            GetThreadErrorMode() | SEM_FAILCRITICALERRORS,
            &mut previous_mode,
        )
    } != 0;
    let volumes = (b'A'..=b'Z')
        .filter(|letter| drives & (1 << (letter - b'A')) != 0)
        .filter_map(|letter| {
            let root = [u16::from(letter), b':' as u16, b'\\' as u16, 0];
            match unsafe { GetDriveTypeW(root.as_ptr()) } {
                DRIVE_FIXED | DRIVE_RAMDISK => {}
                DRIVE_REMOVABLE if restore_mode => {}
                _ => return None,
            }
            Some(device(
                format!("{}:", char::from(letter)),
                Volume::default(),
            ))
        })
        .collect();
    if restore_mode {
        unsafe { SetThreadErrorMode(previous_mode, null_mut()) };
    }
    volumes
}
