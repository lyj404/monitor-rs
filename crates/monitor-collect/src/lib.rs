#[cfg(target_os = "linux")]
mod linux;

#[cfg(target_os = "windows")]
mod windows;

#[cfg(target_os = "linux")]
pub use linux::Collector;

#[cfg(target_os = "windows")]
pub use windows::{Collector, PawnIoStatus, pawnio_status};

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub cpu: Cpu,
    pub cores: Vec<Device<Cpu>>,
    pub memory_percent: Option<f64>,
    pub disks: Vec<Device<Disk>>,
    pub volumes: Vec<Device<Volume>>,
    pub networks: Vec<Device<Network>>,
    #[cfg(target_os = "windows")]
    pub legacy_network_ids: std::collections::HashMap<String, String>,
    pub gpus: Vec<Device<Gpu>>,
}

#[derive(Clone, Debug)]
pub struct Device<T> {
    pub id: String,
    pub label: String,
    pub metrics: T,
}

#[derive(Clone, Debug, Default)]
pub struct Cpu {
    pub usage_percent: Option<f64>,
    pub frequency_mhz: Option<f64>,
    pub temperature_celsius: Option<f64>,
}

#[derive(Clone, Debug, Default)]
pub struct Disk {
    pub busy_percent: Option<f64>,
    pub read_bytes_per_second: Option<f64>,
    pub write_bytes_per_second: Option<f64>,
}

#[derive(Clone, Debug, Default)]
pub struct Volume {
    pub used_percent: Option<f64>,
}

#[derive(Clone, Debug, Default)]
pub struct Network {
    pub upload_bytes_per_second: Option<f64>,
    pub download_bytes_per_second: Option<f64>,
}

#[derive(Clone, Debug, Default)]
pub struct Gpu {
    pub usage_percent: Option<f64>,
    pub unavailable_reason: Option<&'static str>,
    pub estimated: bool,
}

fn percent(part: f64, whole: f64) -> Option<f64> {
    (whole > 0.0).then(|| (part / whole * 100.0).clamp(0.0, 100.0))
}
