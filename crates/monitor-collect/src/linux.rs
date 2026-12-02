use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::Path;
use std::time::Instant;

use crate::{Cpu, Device, Disk, Gpu, Network, Snapshot, Volume, percent};

#[path = "linux/intel_gpu.rs"]
mod intel_gpu;

#[derive(Default)]
pub struct Collector {
    previous: Counters,
    sampled_at: Option<Instant>,
    intel_gpus: HashMap<String, intel_gpu::Sampler>,
}

#[derive(Default)]
struct Counters {
    cpu: BTreeMap<String, (u64, u64)>,
    disk: BTreeMap<String, [u64; 3]>,
    network: BTreeMap<String, (u64, u64)>,
}

impl Collector {
    pub fn sample(&mut self) -> Snapshot {
        let now = Instant::now();
        let elapsed = self.sampled_at.map(|time| (now - time).as_secs_f64());
        let counters = Counters {
            cpu: cpu_times(&read("/proc/stat")),
            disk: disk_times(&read("/proc/diskstats")),
            network: network_times(&read("/proc/net/dev")),
        };
        let frequencies = cpu_frequencies(&read("/proc/cpuinfo"));
        let (temperature, core_temperatures) = cpu_temperatures();
        let mut snapshot = Snapshot {
            cpu: Cpu {
                usage_percent: cpu_usage(counters.cpu.get("cpu"), self.previous.cpu.get("cpu")),
                frequency_mhz: average(frequencies.values().copied()),
                temperature_celsius: temperature,
            },
            memory_percent: memory_usage(&read("/proc/meminfo")),
            volumes: volumes(),
            gpus: gpus(&mut self.intel_gpus),
            ..Snapshot::default()
        };
        snapshot.cores = counters
            .cpu
            .keys()
            .filter_map(|name| {
                let index = name.strip_prefix("cpu")?.parse::<u32>().ok()?;
                Some(Device {
                    id: index.to_string(),
                    label: format!("CPU {index}"),
                    metrics: Cpu {
                        usage_percent: cpu_usage(
                            counters.cpu.get(name),
                            self.previous.cpu.get(name),
                        ),
                        frequency_mhz: frequencies.get(&index).copied(),
                        temperature_celsius: core_temperatures.get(&index).copied(),
                    },
                })
            })
            .collect();
        snapshot
            .cores
            .sort_by_key(|core| core.id.parse::<u32>().unwrap_or(u32::MAX));
        snapshot.disks = counters
            .disk
            .iter()
            .map(|(name, &[read, written, busy])| {
                let old = self.previous.disk.get(name).copied();
                let busy_percent = elapsed.zip(old).and_then(|(seconds, old)| {
                    percent(busy.checked_sub(old[2])? as f64, seconds * 1000.0)
                });
                Device {
                    id: name.clone(),
                    label: name.clone(),
                    metrics: Disk {
                        busy_percent,
                        read_bytes_per_second: rate(read, old.map(|old| old[0]), elapsed)
                            .map(|rate| rate * 512.0),
                        write_bytes_per_second: rate(written, old.map(|old| old[1]), elapsed)
                            .map(|rate| rate * 512.0),
                    },
                }
            })
            .collect();
        snapshot.networks = counters
            .network
            .iter()
            .map(|(name, &(received, sent))| {
                let old = self.previous.network.get(name).copied();
                Device {
                    id: name.clone(),
                    label: name.clone(),
                    metrics: Network {
                        download_bytes_per_second: rate(received, old.map(|old| old.0), elapsed),
                        upload_bytes_per_second: rate(sent, old.map(|old| old.1), elapsed),
                    },
                }
            })
            .collect();
        self.previous = counters;
        self.sampled_at = Some(now);
        snapshot
    }
}

fn read(path: impl AsRef<Path>) -> String {
    fs::read_to_string(path).unwrap_or_default()
}

fn rate(current: u64, previous: Option<u64>, elapsed: Option<f64>) -> Option<f64> {
    let seconds = elapsed.filter(|seconds| *seconds > 0.0)?;
    Some(current.checked_sub(previous?)? as f64 / seconds)
}

fn cpu_times(text: &str) -> BTreeMap<String, (u64, u64)> {
    text.lines()
        .map_while(|line| {
            let mut fields = line.split_ascii_whitespace();
            let name = fields.next()?.strip_prefix("cpu")?;
            Some((name, fields))
        })
        .filter_map(|(name, fields)| {
            // Guest time is included in user and nice time by the kernel.
            let ticks: Vec<u64> = fields
                .take(8)
                .map(str::parse)
                .collect::<Result<_, _>>()
                .ok()?;
            let idle = ticks.get(3)? + ticks.get(4).copied().unwrap_or(0);
            Some((format!("cpu{name}"), (ticks.iter().sum(), idle)))
        })
        .collect()
}

fn cpu_usage(now: Option<&(u64, u64)>, old: Option<&(u64, u64)>) -> Option<f64> {
    let ((total, idle), (old_total, old_idle)) = now.zip(old)?;
    let total = total.checked_sub(*old_total)?;
    let idle = idle.checked_sub(*old_idle)?;
    percent(total.checked_sub(idle)? as f64, total as f64)
}

fn cpu_frequencies(text: &str) -> HashMap<u32, f64> {
    text.split("\n\n")
        .filter_map(|block| {
            let fields: HashMap<_, _> = block
                .lines()
                .filter_map(|line| line.split_once(':'))
                .map(|(key, value)| (key.trim(), value.trim()))
                .collect();
            let cpu: u32 = fields.get("processor")?.parse().ok()?;
            let mhz = read(format!(
                "/sys/devices/system/cpu/cpu{cpu}/cpufreq/scaling_cur_freq"
            ))
            .trim()
            .parse::<f64>()
            .ok()
            .map(|khz| khz / 1000.0)
            .or_else(|| fields.get("cpu MHz")?.parse().ok())?;
            Some((cpu, mhz))
        })
        .collect()
}

fn average(values: impl Iterator<Item = f64>) -> Option<f64> {
    let (sum, count) = values.fold((0.0, 0), |(sum, count), value| (sum + value, count + 1));
    (count > 0).then(|| sum / f64::from(count))
}

fn cpu_temperatures() -> (Option<f64>, HashMap<u32, f64>) {
    let mut package = None::<f64>;
    let mut readings = HashMap::new();
    let mut ambiguous_core_ids = false;
    for chip in paths("/sys/class/hwmon") {
        let driver = read(chip.join("name"));
        let driver = driver.trim();
        if !matches!(driver, "coretemp" | "k10temp" | "zenpower" | "cpu_thermal") {
            continue;
        }
        let mut chip_cores = HashMap::new();
        let mut primary = None;
        let mut secondary = None;
        for input in paths(&chip) {
            let name = input
                .file_name()
                .and_then(|part| part.to_str())
                .unwrap_or("");
            let Some(prefix) = name
                .strip_suffix("_input")
                .filter(|prefix| prefix.starts_with("temp"))
            else {
                continue;
            };
            let Ok(millidegrees) = read(&input).trim().parse::<f64>() else {
                continue;
            };
            let value = millidegrees / 1000.0;
            let label = read(chip.join(format!("{prefix}_label")));
            let label = label.trim();
            if let Some(core) = label
                .strip_prefix("Core ")
                .and_then(|id| id.parse::<u32>().ok())
            {
                chip_cores.insert(core, value);
            } else if label == "Tdie" || label.starts_with("Package") {
                primary = Some(value);
            } else if label == "Tctl" || driver == "cpu_thermal" {
                secondary = Some(value);
            }
        }
        if chip_cores.keys().any(|core| readings.contains_key(core)) {
            ambiguous_core_ids = true;
        }
        readings.extend(chip_cores);
        if let Some(value) = primary.or(secondary) {
            package = Some(package.map_or(value, |old| old.max(value)));
        }
    }
    let logical_temperatures = paths("/sys/devices/system/cpu")
        .filter_map(|path| {
            if ambiguous_core_ids {
                return None;
            }
            let id = path
                .file_name()?
                .to_str()?
                .strip_prefix("cpu")?
                .parse::<u32>()
                .ok()?;
            let core = read(path.join("topology/core_id"))
                .trim()
                .parse::<u32>()
                .ok()?;
            Some((id, *readings.get(&core)?))
        })
        .collect();
    (package, logical_temperatures)
}

fn memory_usage(text: &str) -> Option<f64> {
    let value = |key: &str| -> Option<u64> {
        text.lines().find_map(|line| {
            line.strip_prefix(key)?
                .split_ascii_whitespace()
                .next()?
                .parse()
                .ok()
        })
    };
    let total = value("MemTotal:")?;
    let used = total.checked_sub(value("MemAvailable:")?)?;
    percent(used as f64, total as f64)
}

fn disk_times(text: &str) -> BTreeMap<String, [u64; 3]> {
    text.lines()
        .filter_map(|line| {
            let fields: Vec<_> = line.split_ascii_whitespace().collect();
            let name = *fields.get(2)?;
            let path = Path::new("/sys/block").join(name);
            let physical = path.is_dir()
                && !name.starts_with("loop")
                && !name.starts_with("ram")
                && !name.starts_with("zram");
            physical.then_some((
                name.to_owned(),
                [
                    fields.get(5)?.parse().ok()?,
                    fields.get(9)?.parse().ok()?,
                    fields.get(12)?.parse().ok()?,
                ],
            ))
        })
        .collect()
}

fn network_times(text: &str) -> BTreeMap<String, (u64, u64)> {
    text.lines()
        .filter_map(|line| {
            let (name, counters) = line.rsplit_once(':')?;
            let fields: Vec<_> = counters.split_ascii_whitespace().collect();
            Some((
                name.trim().to_owned(),
                (fields.first()?.parse().ok()?, fields.get(8)?.parse().ok()?),
            ))
        })
        .collect()
}

fn volumes() -> Vec<Device<Volume>> {
    let mut devices = BTreeMap::new();
    for line in read("/proc/self/mountinfo").lines() {
        let Some((mount, filesystem)) = line.split_once(" - ") else {
            continue;
        };
        let Some(source) = filesystem.split_ascii_whitespace().nth(1) else {
            continue;
        };
        if !source.starts_with("/dev/") {
            continue;
        }
        let Some(point) = mount.split_ascii_whitespace().nth(4) else {
            continue;
        };
        let point = point
            .replace("\\040", " ")
            .replace("\\011", "\t")
            .replace("\\012", "\n")
            .replace("\\134", "\\");
        devices.insert(
            point.clone(),
            Device {
                id: point.clone(),
                label: point.clone(),
                metrics: Volume {
                    used_percent: volume_usage(&point),
                },
            },
        );
    }
    devices.into_values().collect()
}

fn volume_usage(point: &str) -> Option<f64> {
    let point = std::ffi::CString::new(point).ok()?;
    let mut stats = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // statvfs initializes the output on success.
    let stats = unsafe {
        if libc::statvfs(point.as_ptr(), stats.as_mut_ptr()) != 0 {
            return None;
        }
        stats.assume_init()
    };
    if stats.f_blocks == 0 {
        return None;
    }
    percent(
        stats.f_blocks.saturating_sub(stats.f_bfree) as f64,
        stats.f_blocks as f64,
    )
}

fn gpus(intel: &mut HashMap<String, intel_gpu::Sampler>) -> Vec<Device<Gpu>> {
    let mut has_nvidia = false;
    let mut devices: BTreeMap<_, _> = paths("/sys/class/drm")
        .filter_map(|path| {
            let name = path.file_name()?.to_str()?;
            name.strip_prefix("card")?.parse::<u32>().ok()?;
            let device = path.join("device");
            let identity = fs::canonicalize(&device).ok()?;
            let id = identity.file_name()?.to_str()?.to_owned();
            let driver = fs::read_link(device.join("driver")).ok();
            let driver = driver
                .as_deref()
                .and_then(Path::file_name)
                .and_then(|name| name.to_str());
            let vendor = match driver {
                Some("i915" | "xe") => "Intel",
                Some("amdgpu" | "radeon") => "AMD",
                Some("nvidia") => {
                    has_nvidia = true;
                    "NVIDIA"
                }
                _ => name,
            };
            let usage_percent = read(device.join("gpu_busy_percent")).trim().parse().ok();
            let metrics = match (usage_percent, driver) {
                (None, Some("i915")) => intel
                    .entry(id.clone())
                    .or_insert_with(|| intel_gpu::Sampler::new(&id))
                    .sample(),
                (None, Some("nvidia")) => Gpu {
                    unavailable_reason: Some("NVIDIA 驱动未返回数据"),
                    ..Gpu::default()
                },
                _ => Gpu {
                    usage_percent,
                    ..Gpu::default()
                },
            };
            let device = Device {
                label: format!("{vendor} · {id}"),
                id: id.clone(),
                metrics,
            };
            Some((id, device))
        })
        .collect();
    intel.retain(|id, _| devices.contains_key(id));
    if (has_nvidia || devices.is_empty())
        && let Ok(output) = std::process::Command::new("nvidia-smi")
            .args([
                "--query-gpu=pci.bus_id,name,utilization.gpu",
                "--format=csv,noheader,nounits",
            ])
            .output()
        && output.status.success()
    {
        for line in String::from_utf8_lossy(&output.stdout).lines() {
            let Some((bus, rest)) = line.split_once(',') else {
                continue;
            };
            let Some((label, usage)) = rest.rsplit_once(',') else {
                continue;
            };
            let Some((domain, address)) = bus.trim().split_once(':') else {
                continue;
            };
            let Ok(domain) = u32::from_str_radix(domain, 16) else {
                continue;
            };
            let id = format!("{domain:04x}:{}", address.to_ascii_lowercase());
            let usage_percent = usage.trim().parse().ok();
            let device = devices.entry(id.clone()).or_insert_with(|| Device {
                id: id.clone(),
                label: label.trim().to_owned(),
                metrics: Gpu::default(),
            });
            device.label = label.trim().to_owned();
            device.metrics.usage_percent = usage_percent.or(device.metrics.usage_percent);
            if device.metrics.usage_percent.is_some() {
                device.metrics.unavailable_reason = None;
            }
        }
    }
    devices.into_values().collect()
}

fn paths(path: impl AsRef<Path>) -> impl Iterator<Item = std::path::PathBuf> {
    fs::read_dir(path)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_excludes_guest_ticks_and_reports_first_sample_as_unavailable() {
        let first = cpu_times("cpu 20 0 0 80 0 0 0 0 5 0\n");
        let later = cpu_times("cpu 60 0 0 140 0 0 0 0 35 0\n");
        assert_eq!(cpu_usage(first.get("cpu"), None), None);
        assert_eq!(cpu_usage(later.get("cpu"), first.get("cpu")), Some(40.0));
    }

    #[test]
    fn network_delta_handles_resets_and_new_devices() {
        let network = network_times("  enp1s0: 100 2 0 0 0 0 0 0 42 1 0 0 0 0 0 0");
        assert_eq!(network.get("enp1s0"), Some(&(100, 42)));
        assert_eq!(rate(42, Some(12), Some(2.0)), Some(15.0));
        assert_eq!(rate(42, Some(100), Some(2.0)), None);
        assert_eq!(rate(42, None, Some(2.0)), None);
    }
}
