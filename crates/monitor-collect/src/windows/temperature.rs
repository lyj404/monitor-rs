use std::ffi::c_void;
use std::mem::{MaybeUninit, size_of};
use std::ptr::{null, null_mut};
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
use std::time::{Duration, Instant};

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
mod pawnio;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PawnIoStatus {
    Unsupported,
    Missing,
    AccessDenied,
    Unavailable,
    Ready,
}

pub fn pawnio_status() -> PawnIoStatus {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    match pawnio::IntelPackage::open() {
        Ok(package) if package.sample().is_some() => PawnIoStatus::Ready,
        Ok(_) => PawnIoStatus::Unavailable,
        Err(status) => status,
    }
    #[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
    PawnIoStatus::Unsupported
}

#[derive(Default)]
pub(super) struct CpuTemperature {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    intel_package: Option<pawnio::IntelPackage>,
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    last_attempt: Option<Instant>,
}

impl CpuTemperature {
    pub(super) fn sample(&mut self) -> Option<f64> {
        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        if self.intel_package.is_none()
            && self
                .last_attempt
                .is_none_or(|attempt| attempt.elapsed() >= Duration::from_secs(5))
        {
            self.last_attempt = Some(Instant::now());
            self.intel_package = pawnio::IntelPackage::open().ok();
        }
        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        if let Some(value) = self
            .intel_package
            .as_ref()
            .and_then(pawnio::IntelPackage::sample)
        {
            return Some(value);
        }
        read_cpu_zone()
    }
}

type Handle = *mut c_void;

const PDH_MORE_DATA: u32 = 0x8000_07d2;
const PDH_FMT_DOUBLE: u32 = 0x200;
const PDH_FMT_NOSCALE: u32 = 0x1000;

#[repr(C)]
struct CounterItem {
    name: *const u16,
    reading: CounterValue,
}

#[repr(C)]
struct CounterValue {
    status: u32,
    value: f64,
}

#[link(name = "pdh")]
unsafe extern "system" {
    fn PdhOpenQueryW(source: *const u16, user_data: usize, query: *mut Handle) -> u32;
    fn PdhCloseQuery(query: Handle) -> u32;
    fn PdhAddEnglishCounterW(
        query: Handle,
        path: *const u16,
        user_data: usize,
        counter: *mut Handle,
    ) -> u32;
    fn PdhCollectQueryData(query: Handle) -> u32;
    fn PdhGetFormattedCounterArrayW(
        counter: Handle,
        format: u32,
        bytes: *mut u32,
        count: *mut u32,
        items: *mut CounterItem,
    ) -> u32;
}

struct Query(Handle);

impl Drop for Query {
    fn drop(&mut self) {
        // The query owns its counters as well.
        unsafe { PdhCloseQuery(self.0) };
    }
}

fn read_cpu_zone() -> Option<f64> {
    let mut query = null_mut();
    // A null data source selects the local machine's real-time counters.
    if unsafe { PdhOpenQueryW(null(), 0, &mut query) } != 0 {
        return None;
    }
    let query = Query(query);
    let path: Vec<u16> = r"\Thermal Zone Information(*)\High Precision Temperature"
        .encode_utf16()
        .chain([0])
        .collect();
    let mut counter = null_mut();
    // The English counter path works independently of Windows' display language.
    if unsafe { PdhAddEnglishCounterW(query.0, path.as_ptr(), 0, &mut counter) } != 0
        || unsafe { PdhCollectQueryData(query.0) } != 0
    {
        return None;
    }

    let format = PDH_FMT_DOUBLE | PDH_FMT_NOSCALE;
    let mut bytes = 0;
    let mut count = 0;
    // PDH first reports the space required for both the items and their instance names.
    if unsafe { PdhGetFormattedCounterArrayW(counter, format, &mut bytes, &mut count, null_mut()) }
        != PDH_MORE_DATA
    {
        return None;
    }
    let mut buffer = Vec::<MaybeUninit<CounterItem>>::with_capacity(
        (bytes as usize).div_ceil(size_of::<CounterItem>()),
    );
    let items = buffer.as_mut_ptr().cast::<CounterItem>();
    if unsafe { PdhGetFormattedCounterArrayW(counter, format, &mut bytes, &mut count, items) } != 0
        || count as usize > buffer.capacity()
    {
        return None;
    }
    // On success PDH initialized the items and their NUL-terminated names in the buffer.
    let items = unsafe { std::slice::from_raw_parts(items, count as usize) };
    items
        .iter()
        .filter(|item| item.reading.status <= 1 && !item.name.is_null())
        .filter_map(|item| {
            let mut length = 0;
            while unsafe { *item.name.add(length) } != 0 {
                length += 1;
            }
            let name =
                String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(item.name, length) });
            cpu_zone_celsius(&name, item.reading.value)
        })
        .reduce(f64::max)
}

fn cpu_zone_celsius(name: &str, tenths_kelvin: f64) -> Option<f64> {
    // Match the zone itself, even when the ACPI path includes a CPU device as a parent.
    let zone = name.rsplit(['.', '\\']).next()?.to_ascii_uppercase();
    let suffix = zone.trim_end_matches('_').strip_prefix("CPU")?;
    if !suffix.bytes().all(|byte| byte.is_ascii_digit()) || !tenths_kelvin.is_finite() {
        return None;
    }
    let celsius = tenths_kelvin / 10.0 - 273.15;
    (-40.0..=150.0).contains(&celsius).then_some(celsius)
}

#[cfg(test)]
mod tests {
    use super::cpu_zone_celsius;

    #[test]
    fn converts_cpu_zones_and_excludes_unidentified_and_invalid_readings() {
        let celsius = cpu_zone_celsius(r"\_TZ.cpu0", 3232.0).unwrap();
        assert!((celsius - 50.05).abs() < 0.001);
        assert!(cpu_zone_celsius(r"\_TZ.CPU_", 3232.0).is_some());
        assert_eq!(cpu_zone_celsius(r"\_TZ.THM", 2982.0), None);
        assert_eq!(cpu_zone_celsius(r"\_SB.CPU0.THM", 3232.0), None);
        assert_eq!(cpu_zone_celsius(r"\_TZ.CPU0", 0.0), None);
    }
}
