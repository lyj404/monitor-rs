use std::collections::BTreeSet;

use monitor_collect::{Cpu, Device, Snapshot};

use crate::settings::Settings;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Cpu,
    Memory,
    Disk,
    Network,
    Gpu,
}

pub struct Group {
    pub kind: Kind,
    pub label: String,
    pub rows: Vec<Metric>,
}

pub struct Metric {
    pub label: &'static str,
    pub value: String,
    pub fraction: Option<f32>,
    pub is_rate: bool,
}

impl Metric {
    fn text(label: &'static str, value: impl Into<String>) -> Self {
        Self {
            label,
            value: value.into(),
            fraction: None,
            is_rate: false,
        }
    }

    fn rate(label: &'static str, bytes_per_second: Option<f64>) -> Self {
        Self {
            is_rate: true,
            ..Self::text(label, speed(bytes_per_second))
        }
    }

    fn percent(label: &'static str, value: Option<f64>) -> Self {
        let value = value.filter(|value| value.is_finite());
        Self {
            label,
            value: with_unit(value, "%"),
            fraction: value.map(|value| (value / 100.0).clamp(0.0, 1.0) as f32),
            is_rate: false,
        }
    }
}

pub fn groups(snapshot: &Snapshot, settings: &Settings) -> Vec<Group> {
    let mut groups = Vec::new();
    if settings.cpu {
        if settings.per_core && !snapshot.cores.is_empty() {
            for core in &snapshot.cores {
                groups.push(cpu(&core.label, &core.metrics, settings));
            }
        } else {
            groups.push(cpu("CPU", &snapshot.cpu, settings));
        }
    }
    if settings.memory {
        groups.push(Group {
            kind: Kind::Memory,
            label: "内存".into(),
            rows: vec![Metric::percent("使用率", snapshot.memory_percent)],
        });
    }
    if settings.disk {
        let rows = |disk: &monitor_collect::Disk| {
            let mut rows = Vec::new();
            if settings.disk_busy {
                rows.push(Metric::percent("I/O 忙碌率", disk.busy_percent));
            }
            if settings.disk_read {
                rows.push(Metric::rate("读取", disk.read_bytes_per_second));
            }
            if settings.disk_write {
                rows.push(Metric::rate("写入", disk.write_bytes_per_second));
            }
            rows
        };
        add_devices(
            &mut groups,
            Kind::Disk,
            "磁盘",
            &snapshot.disks,
            &settings.hidden_disks,
            rows,
        );
        if settings.volume_usage {
            add_devices(
                &mut groups,
                Kind::Disk,
                "存储空间",
                &snapshot.volumes,
                &settings.hidden_volumes,
                |volume| vec![Metric::percent("空间占用率", volume.used_percent)],
            );
        }
    }
    if settings.network {
        #[cfg(target_os = "windows")]
        let hidden_networks = &settings.resolved_hidden_networks(snapshot);
        #[cfg(target_os = "linux")]
        let hidden_networks = &settings.hidden_networks;
        add_devices(
            &mut groups,
            Kind::Network,
            "网卡",
            &snapshot.networks,
            hidden_networks,
            |network| {
                vec![
                    Metric::rate("↓ 下载", network.download_bytes_per_second),
                    Metric::rate("↑ 上传", network.upload_bytes_per_second),
                ]
            },
        );
    }
    if settings.gpu {
        add_devices(
            &mut groups,
            Kind::Gpu,
            "GPU",
            &snapshot.gpus,
            &settings.hidden_gpus,
            |gpu| {
                let mut usage = Metric::percent("使用率", gpu.usage_percent);
                if gpu.estimated && usage.fraction.is_some() {
                    usage.value.insert_str(0, "≈ ");
                }
                let mut rows = vec![usage];
                if gpu.estimated {
                    rows.push(Metric::text("来源", "可读取进程 · 估算"));
                }
                if let Some(reason) = gpu.unavailable_reason {
                    rows.push(Metric::text("状态", reason));
                }
                rows
            },
        );
    }
    groups
}

fn cpu(label: &str, cpu: &Cpu, settings: &Settings) -> Group {
    let mut rows = vec![Metric::percent("使用率", cpu.usage_percent)];
    if settings.cpu_frequency {
        let speed = cpu
            .frequency_mhz
            .map_or_else(|| "不可用".into(), |mhz| format!("{:.2} GHz", mhz / 1000.0));
        rows.push(Metric::text("频率", speed));
    }
    if settings.cpu_temperature {
        rows.push(Metric::text(
            "温度",
            with_unit(cpu.temperature_celsius, "°C"),
        ));
    }
    Group {
        kind: Kind::Cpu,
        label: label.into(),
        rows,
    }
}

fn add_devices<T: Default>(
    groups: &mut Vec<Group>,
    kind: Kind,
    category: &str,
    devices: &[Device<T>],
    hidden: &BTreeSet<String>,
    rows: impl Fn(&T) -> Vec<Metric>,
) {
    if devices.is_empty() {
        let rows = rows(&T::default());
        if !rows.is_empty() {
            groups.push(Group {
                kind,
                label: category.into(),
                rows,
            });
        }
        return;
    }
    for device in devices.iter().filter(|device| !hidden.contains(&device.id)) {
        let rows = rows(&device.metrics);
        if !rows.is_empty() {
            groups.push(Group {
                kind,
                label: format!("{category} {}", device.label),
                rows,
            });
        }
    }
}

fn speed(value: Option<f64>) -> String {
    let Some(mut value) = value else {
        return "不可用".into();
    };
    for unit in ["B/s", "KiB/s", "MiB/s"] {
        if value < 1024.0 {
            return format!("{value:.1} {unit}");
        }
        value /= 1024.0;
    }
    format!("{value:.1} GiB/s")
}

fn with_unit(value: Option<f64>, unit: &str) -> String {
    value.map_or_else(|| "不可用".into(), |value| format!("{value:.1} {unit}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use monitor_collect::{Disk, Network};

    #[test]
    fn defaults_show_disk_busy_and_network_rates_and_filter_devices() {
        let snapshot = Snapshot {
            disks: vec![Device {
                id: "disk".into(),
                label: "磁盘 0".into(),
                metrics: Disk {
                    busy_percent: Some(0.0),
                    ..Disk::default()
                },
            }],
            networks: vec![Device {
                id: "net".into(),
                label: "网卡 0".into(),
                metrics: Network {
                    upload_bytes_per_second: None,
                    download_bytes_per_second: Some(1024.0),
                },
            }],
            ..Snapshot::default()
        };
        let mut settings = Settings::default();
        let initial = groups(&snapshot, &settings);
        assert_eq!(initial.len(), 4);
        let disk = &initial[2].rows[0];
        assert_eq!(
            (disk.label, disk.value.as_str(), disk.fraction),
            ("I/O 忙碌率", "0.0 %", Some(0.0))
        );
        let network = &initial[3].rows;
        assert_eq!(
            (network[0].label, network[0].value.as_str()),
            ("↓ 下载", "1.0 KiB/s")
        );
        assert_eq!(
            (network[1].label, network[1].value.as_str()),
            ("↑ 上传", "不可用")
        );
        settings.hidden_networks.insert("net".into());
        assert_eq!(groups(&snapshot, &settings).len(), 3);
    }
}
