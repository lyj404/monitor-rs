use std::collections::BTreeMap;
use std::ptr::{null, null_mut};

use windows_sys::Win32::System::Performance::{
    PDH_CSTATUS_NEW_DATA, PDH_CSTATUS_VALID_DATA, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE,
    PDH_HCOUNTER, PDH_HQUERY, PDH_MORE_DATA, PdhAddEnglishCounterW, PdhCloseQuery,
    PdhCollectQueryData, PdhGetFormattedCounterArrayW, PdhOpenQueryW,
};
use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RegGetValueW};
use windows_sys::w;

use crate::{Cpu, Device, Disk, Gpu, Snapshot, Volume};

use super::device;

const PDH_FMT_NOSCALE: u32 = 0x1000;
const PDH_FMT_NOCAP100: u32 = 0x8000;

pub(super) struct Counters {
    query: Query,
    cpu_usage: PDH_HCOUNTER,
    cpu_performance: PDH_HCOUNTER,
    disk_idle: PDH_HCOUNTER,
    disk_read: PDH_HCOUNTER,
    disk_write: PDH_HCOUNTER,
    volume_free: PDH_HCOUNTER,
    gpu_usage: PDH_HCOUNTER,
    thermal_zones: PDH_HCOUNTER,
    base_mhz: Option<f64>,
    collected: bool,
}

impl Counters {
    pub(super) fn open() -> Option<Self> {
        let query = Query::open()?;
        Some(Self {
            cpu_usage: query.add(w!(r"\Processor Information(*)\% Processor Time")),
            cpu_performance: query.add(w!(r"\Processor Information(*)\% Processor Performance")),
            disk_idle: query.add(w!(r"\PhysicalDisk(*)\% Idle Time")),
            disk_read: query.add(w!(r"\PhysicalDisk(*)\Disk Read Bytes/sec")),
            disk_write: query.add(w!(r"\PhysicalDisk(*)\Disk Write Bytes/sec")),
            volume_free: query.add(w!(r"\LogicalDisk(*)\% Free Space")),
            gpu_usage: query.add(w!(r"\GPU Engine(*)\Utilization Percentage")),
            thermal_zones: query.add(w!(
                r"\Thermal Zone Information(*)\High Precision Temperature"
            )),
            base_mhz: base_clock_mhz(),
            query,
            collected: false,
        })
    }

    pub(super) fn sample(&mut self, snapshot: &mut Snapshot) {
        let warmed_up = self.collected;
        self.collected = unsafe { PdhCollectQueryData(self.query.0) } == 0;
        if !self.collected {
            return;
        }

        let mut processors = BTreeMap::<_, Cpu>::new();
        for (name, value) in values(self.cpu_usage, 0) {
            processors.entry(name).or_default().usage_percent = value
                .filter(|_| warmed_up)
                .map(|value| value.clamp(0.0, 100.0));
        }
        for (name, value) in values(self.cpu_performance, PDH_FMT_NOCAP100) {
            processors.entry(name).or_default().frequency_mhz = self
                .base_mhz
                .zip(value.filter(|&value| warmed_up && value > 0.0))
                .map(|(base, performance)| base * performance / 100.0);
        }
        for (name, metrics) in processors {
            if name == "_Total" {
                snapshot.cpu = metrics;
            } else if !name.ends_with("_Total") {
                snapshot.cores.push(device(name, metrics));
            }
        }

        let mut disks = BTreeMap::<_, Disk>::new();
        for (name, value) in values(self.disk_idle, 0) {
            disks.entry(name).or_default().busy_percent = value
                .filter(|_| warmed_up)
                .map(|idle| (100.0 - idle).clamp(0.0, 100.0));
        }
        for (name, value) in values(self.disk_read, 0) {
            disks.entry(name).or_default().read_bytes_per_second =
                value.filter(|&value| warmed_up && value >= 0.0);
        }
        for (name, value) in values(self.disk_write, 0) {
            disks.entry(name).or_default().write_bytes_per_second =
                value.filter(|&value| warmed_up && value >= 0.0);
        }
        snapshot.disks = disks
            .into_iter()
            .filter(|(name, _)| name != "_Total")
            .map(|(name, disk)| device(name, disk))
            .collect();

        // Use volume-wide free space, independent of the caller's disk quota.
        for (name, free) in values(self.volume_free, 0) {
            if name == "_Total" {
                continue;
            }
            let used = free.map(|free| (100.0 - free).clamp(0.0, 100.0));
            if let Some(volume) = snapshot.volumes.iter_mut().find(|volume| volume.id == name) {
                volume.metrics.used_percent = used;
            } else {
                snapshot
                    .volumes
                    .push(device(name, Volume { used_percent: used }));
            }
        }

        snapshot.gpus = gpu_usage(values(self.gpu_usage, PDH_FMT_NOCAP100), warmed_up);
    }

    pub(super) fn cpu_zone_temperature(&self) -> Option<f64> {
        if !self.collected {
            return None;
        }
        values(self.thermal_zones, PDH_FMT_NOSCALE)
            .into_iter()
            .filter_map(|(name, value)| super::temperature::cpu_zone_celsius(&name, value?))
            .reduce(f64::max)
    }
}

fn gpu_usage(
    readings: impl IntoIterator<Item = (String, Option<f64>)>,
    warmed_up: bool,
) -> Vec<Device<Gpu>> {
    let mut adapters = BTreeMap::<String, BTreeMap<u32, Option<f64>>>::new();
    for (instance, value) in readings {
        let Some((_, instance)) = instance.split_once("_luid_") else {
            continue;
        };
        let Some((adapter, engine)) = instance.split_once("_eng_") else {
            continue;
        };
        let Some(engine) = engine
            .split('_')
            .next()
            .and_then(|number| number.parse::<u32>().ok())
        else {
            continue;
        };
        let reading = adapters
            .entry(format!("luid_{adapter}"))
            .or_default()
            .entry(engine)
            .or_default();
        if let Some(value) = value.filter(|&value| warmed_up && value >= 0.0) {
            *reading = Some(reading.unwrap_or(0.0) + value);
        }
    }
    adapters
        .into_iter()
        .map(|(id, engines)| {
            let usage_percent = engines
                .into_values()
                .flatten()
                .reduce(f64::max)
                .map(|value| value.clamp(0.0, 100.0));
            device(
                id,
                Gpu {
                    usage_percent,
                    ..Gpu::default()
                },
            )
        })
        .collect()
}

fn base_clock_mhz() -> Option<f64> {
    let mut value = 0u32;
    let mut length = size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0"),
            w!("~MHz"),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&mut value as *mut u32).cast(),
            &mut length,
        )
    };
    (status == 0 && value > 0).then_some(f64::from(value))
}

struct Query(PDH_HQUERY);

impl Query {
    fn open() -> Option<Self> {
        let mut query = null_mut();
        if unsafe { PdhOpenQueryW(null(), 0, &mut query) } != 0 || query.is_null() {
            return None;
        }
        Some(Self(query))
    }

    fn add(&self, path: *const u16) -> PDH_HCOUNTER {
        let mut counter = null_mut();
        if unsafe { PdhAddEnglishCounterW(self.0, path, 0, &mut counter) } != 0 {
            return null_mut();
        }
        counter
    }
}

impl Drop for Query {
    fn drop(&mut self) {
        unsafe { PdhCloseQuery(self.0) };
    }
}

fn values(counter: PDH_HCOUNTER, flags: u32) -> Vec<(String, Option<f64>)> {
    if counter.is_null() {
        return Vec::new();
    }
    let format = PDH_FMT_DOUBLE | flags;
    let mut bytes = 0;
    let mut count = 0;
    if unsafe { PdhGetFormattedCounterArrayW(counter, format, &mut bytes, &mut count, null_mut()) }
        != PDH_MORE_DATA
    {
        return Vec::new();
    }
    let mut buffer = vec![
        PDH_FMT_COUNTERVALUE_ITEM_W::default();
        (bytes as usize).div_ceil(size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>())
    ];
    if unsafe {
        PdhGetFormattedCounterArrayW(counter, format, &mut bytes, &mut count, buffer.as_mut_ptr())
    } != 0
        || count as usize > buffer.len()
    {
        return Vec::new();
    }

    // A successful call initializes the item headers and NUL-terminated names in the buffer.
    // The numeric union is valid only for data with a successful CStatus.
    buffer[..count as usize]
        .iter()
        .filter(|item| !item.szName.is_null())
        .map(|item| {
            let mut length = 0;
            while unsafe { *item.szName.add(length) } != 0 {
                length += 1;
            }
            let name = String::from_utf16_lossy(unsafe {
                std::slice::from_raw_parts(item.szName, length)
            });
            let value = matches!(
                item.FmtValue.CStatus,
                PDH_CSTATUS_VALID_DATA | PDH_CSTATUS_NEW_DATA
            )
            .then(|| unsafe { item.FmtValue.Anonymous.doubleValue })
            .filter(|value| value.is_finite());
            (name, value)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::gpu_usage;

    #[test]
    fn gpu_usage_uses_the_busiest_engine_per_adapter() {
        let readings = [
            (
                "pid_1_luid_0x00_0x01_phys_0_eng_2_engtype_3D".into(),
                Some(15.0),
            ),
            (
                "pid_2_luid_0x00_0x01_phys_0_eng_2_engtype_3D".into(),
                Some(12.0),
            ),
            (
                "pid_1_luid_0x00_0x01_phys_0_eng_3_engtype_Copy".into(),
                Some(23.0),
            ),
            ("pid_1_luid_0x00_0x02_phys_0_eng_0_engtype_3D".into(), None),
        ];
        let warmup = gpu_usage(readings.clone(), false);
        assert!(warmup.iter().all(|gpu| gpu.metrics.usage_percent.is_none()));
        let gpus = gpu_usage(readings, true);
        assert_eq!(gpus[0].id, "luid_0x00_0x01_phys_0");
        assert_eq!(gpus[0].metrics.usage_percent, Some(27.0));
        assert_eq!(gpus[1].metrics.usage_percent, None);
    }
}
