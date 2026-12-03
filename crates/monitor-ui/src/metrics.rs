use std::collections::BTreeSet;

use monitor_collect::{Cpu, Device, Snapshot};

use crate::settings::Settings;

pub struct Group {
    pub label: String,
    pub rows: Vec<(&'static str, String)>,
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
            label: "内存".into(),
            rows: vec![("使用率", percent(snapshot.memory_percent))],
        });
    }
    if settings.disk {
        let rows = |disk: &monitor_collect::Disk| {
            let mut rows = Vec::new();
            if settings.disk_busy {
                rows.push(("I/O 忙碌率", percent(disk.busy_percent)));
            }
            if settings.disk_read {
                rows.push(("读取", speed(disk.read_bytes_per_second)));
            }
            if settings.disk_write {
                rows.push(("写入", speed(disk.write_bytes_per_second)));
            }
            rows
        };
        add_devices(
            &mut groups,
            "磁盘",
            &snapshot.disks,
            &settings.hidden_disks,
            rows,
        );
        if settings.volume_usage {
            add_devices(
                &mut groups,
                "存储空间",
                &snapshot.volumes,
                &settings.hidden_volumes,
                |volume| vec![("空间占用率", percent(volume.used_percent))],
            );
        }
    }
    if settings.network {
        add_devices(
            &mut groups,
            "网卡",
            &snapshot.networks,
            &settings.hidden_networks,
            |network| {
                vec![
                    ("上传", speed(network.upload_bytes_per_second)),
                    ("下载", speed(network.download_bytes_per_second)),
                ]
            },
        );
    }
    if settings.gpu {
        add_devices(
            &mut groups,
            "GPU",
            &snapshot.gpus,
            &settings.hidden_gpus,
            |gpu| {
                let value = if gpu.estimated {
                    format!("≈ {}", percent(gpu.usage_percent))
                } else {
                    percent(gpu.usage_percent)
                };
                let mut rows = vec![("使用率", value)];
                if gpu.estimated {
                    rows.push(("来源", "可读取进程 · 估算".into()));
                }
                if let Some(reason) = gpu.unavailable_reason {
                    rows.push(("状态", reason.into()));
                }
                rows
            },
        );
    }
    groups
}

fn cpu(label: &str, cpu: &Cpu, settings: &Settings) -> Group {
    let mut rows = vec![("使用率", percent(cpu.usage_percent))];
    if settings.cpu_frequency {
        let speed = cpu
            .frequency_mhz
            .map_or_else(|| "不可用".into(), |mhz| format!("{:.2} GHz", mhz / 1000.0));
        rows.push(("频率", speed));
    }
    if settings.cpu_temperature {
        rows.push(("温度", with_unit(cpu.temperature_celsius, "°C")));
    }
    Group {
        label: label.into(),
        rows,
    }
}

fn add_devices<T: Default>(
    groups: &mut Vec<Group>,
    category: &str,
    devices: &[Device<T>],
    hidden: &BTreeSet<String>,
    rows: impl Fn(&T) -> Vec<(&'static str, String)>,
) {
    if devices.is_empty() {
        let rows = rows(&T::default());
        if !rows.is_empty() {
            groups.push(Group {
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
                label: format!("{category} {}", device.label),
                rows,
            });
        }
    }
}

fn percent(value: Option<f64>) -> String {
    with_unit(value, "%")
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
        assert_eq!(initial[2].rows, [("I/O 忙碌率", "0.0 %".into())]);
        assert_eq!(
            initial[3].rows,
            [("上传", "不可用".into()), ("下载", "1.0 KiB/s".into())]
        );
        settings.hidden_networks.insert("net".into());
        assert_eq!(groups(&snapshot, &settings).len(), 3);
    }
}
