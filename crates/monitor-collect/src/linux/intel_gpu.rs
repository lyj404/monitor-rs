use std::fs::File;
use std::io::{self, Read};
use std::os::fd::FromRawFd;
use std::path::Path;
use std::time::{Duration, Instant};

use super::{paths, read};
use crate::{Gpu, percent};

#[path = "intel_fdinfo.rs"]
mod fdinfo;

pub(super) struct Sampler {
    counters: Vec<Counter>,
    reason: &'static str,
    clients: fdinfo::Sampler,
}

struct Counter {
    file: File,
    previous: Option<(Instant, u64)>,
}

// PERF_ATTR_SIZE_VER0 from linux/perf_event.h. All optional fields stay at zero.
#[repr(C)]
struct PerfAttributes {
    kind: u32,
    size: u32,
    config: u64,
    unused: [u64; 6],
}

impl Sampler {
    pub(super) fn new(id: &str) -> Self {
        let root = Path::new("/sys/bus/event_source/devices");
        let instance = format!("i915_{}", id.replace(':', "_"));
        let mut pmu = root.join(instance);
        if !pmu.exists() && id == "0000:00:02.0" {
            pmu = root.join("i915");
        }
        let mut result = Self {
            counters: Vec::new(),
            reason: "驱动未提供忙碌计数器",
            clients: fdinfo::Sampler::new(id),
        };
        let Ok(kind) = read(pmu.join("type")).trim().parse() else {
            return result;
        };
        let cpus = read(pmu.join("cpumask"));
        let Some(cpu) = cpus
            .trim()
            .split([',', '-'])
            .next()
            .and_then(|value| value.parse().ok())
        else {
            return result;
        };
        for path in paths(pmu.join("events")) {
            if !path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.ends_with("-busy"))
            {
                continue;
            }
            if let Some(config) = event_config(&read(path)) {
                match open(kind, config, cpu) {
                    Ok(file) => result.counters.push(Counter {
                        file,
                        previous: None,
                    }),
                    Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
                        result.reason = "系统拒绝访问 GPU 计数器";
                    }
                    Err(_) => result.reason = "无法打开 GPU 计数器",
                }
            }
        }
        result
    }

    pub(super) fn sample(&mut self) -> Gpu {
        if self.counters.is_empty()
            && let Some(usage) = self.clients.sample()
        {
            return Gpu {
                usage_percent: Some(usage),
                estimated: true,
                ..Gpu::default()
            };
        }
        let mut waiting = false;
        let usage = self
            .counters
            .iter_mut()
            .filter_map(|counter| {
                let mut bytes = [0; 8];
                counter.file.read_exact(&mut bytes).ok()?;
                let time = Instant::now();
                let value = u64::from_ne_bytes(bytes);
                match counter.previous.replace((time, value)) {
                    Some((before, previous)) => busy(value, previous, time - before),
                    None => {
                        waiting = true;
                        None
                    }
                }
            })
            .reduce(f64::max);
        let reason = if self.counters.is_empty() {
            self.reason
        } else if waiting {
            "正在采样"
        } else {
            "无法读取 GPU 计数器"
        };
        Gpu {
            usage_percent: usage,
            unavailable_reason: usage.is_none().then_some(reason),
            ..Gpu::default()
        }
    }
}

fn event_config(event: &str) -> Option<u64> {
    let config = event.trim().strip_prefix("config=")?;
    match config.strip_prefix("0x") {
        Some(hex) => u64::from_str_radix(hex, 16).ok(),
        None => config.parse().ok(),
    }
}

fn busy(current: u64, previous: u64, elapsed: Duration) -> Option<f64> {
    percent(
        current.checked_sub(previous)? as f64,
        elapsed.as_nanos() as f64,
    )
}

fn open(kind: u32, config: u64, cpu: libc::c_int) -> io::Result<File> {
    const PERF_FLAG_FD_CLOEXEC: libc::c_ulong = 1 << 3;
    let attributes = PerfAttributes {
        kind,
        size: std::mem::size_of::<PerfAttributes>() as u32,
        config,
        unused: [0; 6],
    };
    // System-wide device event on the CPU specified by the PMU's cpumask.
    let fd = unsafe {
        libc::syscall(
            libc::SYS_perf_event_open,
            &attributes,
            -1 as libc::c_int,
            cpu,
            -1 as libc::c_int,
            PERF_FLAG_FD_CLOEXEC,
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // The syscall returned an owned descriptor.
    Ok(unsafe { File::from_raw_fd(fd as libc::c_int) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_engine_busy_time_and_handles_counter_reset() {
        assert_eq!(event_config("config=0x10000\n"), Some(65536));
        assert_eq!(busy(60, 10, Duration::from_nanos(100)), Some(50.0));
        assert_eq!(busy(10, 60, Duration::from_nanos(100)), None);
    }
}
