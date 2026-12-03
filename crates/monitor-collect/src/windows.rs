use std::ffi::OsString;
use std::io;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;

use crate::{Cpu, Device, Disk, Gpu, Network, Snapshot, Volume};

mod temperature;
pub use temperature::{PawnIoStatus, pawnio_status};

#[derive(Default)]
pub struct Collector {
    temperature: temperature::CpuTemperature,
}

impl Collector {
    pub fn sample(&mut self) -> Snapshot {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let output = system_powershell().and_then(|path| {
            Command::new(path)
                .args(["-NoProfile", "-NonInteractive", "-Command", SCRIPT])
                .creation_flags(CREATE_NO_WINDOW)
                .output()
        });
        let mut snapshot = match output {
            Ok(output) if output.status.success() => {
                parse(&String::from_utf8_lossy(&output.stdout))
            }
            _ => Snapshot::default(),
        };
        snapshot.cpu.temperature_celsius = self.temperature.sample();
        snapshot
    }
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetSystemDirectoryW(buffer: *mut u16, capacity: u32) -> u32;
}

pub fn system_powershell() -> io::Result<PathBuf> {
    let mut buffer = [0u16; 260];
    let length = unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) } as usize;
    if length == 0 {
        return Err(io::Error::last_os_error());
    }
    if length >= buffer.len() {
        return Err(io::Error::other("Windows 系统目录路径过长"));
    }
    Ok(PathBuf::from(OsString::from_wide(&buffer[..length]))
        .join(r"WindowsPowerShell\v1.0\powershell.exe"))
}

fn parse(text: &str) -> Snapshot {
    let mut sample = Snapshot::default();
    for row in text.lines() {
        let mut fields = row.split('\t');
        let kind = fields.next().unwrap_or_default();
        let id = fields.next().unwrap_or_default();
        if id.is_empty() {
            continue;
        }
        let mut values =
            fields.map(|value| value.parse::<f64>().ok().filter(|value| value.is_finite()));
        let usage = |value: Option<f64>| value.map(|value| value.clamp(0.0, 100.0));
        match kind {
            "cpu" => {
                let metrics = Cpu {
                    usage_percent: usage(values.next().flatten()),
                    frequency_mhz: values.next().flatten().filter(|value| *value > 0.0),
                    temperature_celsius: None,
                };
                if id == "_Total" {
                    sample.cpu = metrics;
                } else {
                    sample.cores.push(device(id, metrics));
                }
            }
            "memory" => sample.memory_percent = usage(values.next().flatten()),
            "disk" => sample.disks.push(device(
                id,
                Disk {
                    busy_percent: usage(values.next().flatten().map(|idle| 100.0 - idle)),
                    read_bytes_per_second: values.next().flatten(),
                    write_bytes_per_second: values.next().flatten(),
                },
            )),
            "volume" => sample.volumes.push(device(
                id,
                Volume {
                    used_percent: usage(values.next().flatten().map(|free| 100.0 - free)),
                },
            )),
            "network" => sample.networks.push(device(
                id,
                Network {
                    upload_bytes_per_second: values.next().flatten(),
                    download_bytes_per_second: values.next().flatten(),
                },
            )),
            "gpu" => sample.gpus.push(device(
                id,
                Gpu {
                    usage_percent: usage(values.next().flatten()),
                    ..Gpu::default()
                },
            )),
            _ => {}
        }
    }
    sample
}

fn device<T>(id: &str, metrics: T) -> Device<T> {
    Device {
        id: id.to_owned(),
        label: id.to_owned(),
        metrics,
    }
}

const SCRIPT: &str = r#"
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
$ErrorActionPreference = 'SilentlyContinue'
function Emit($kind, $id, $a, $b, $c) {
    [Console]::WriteLine([string]::Join("`t", @($kind, $id, $a, $b, $c)))
}
$processor = Get-ItemProperty -LiteralPath 'HKLM:\HARDWARE\DESCRIPTION\System\CentralProcessor\0' -Name '~MHz'
$baseFrequencyMhz = $processor.'~MHz'
Get-CimInstance Win32_PerfFormattedData_Counters_ProcessorInformation | ForEach-Object {
    if ($_.Name -eq '_Total' -or $_.Name -notlike '*_Total') {
        $frequency = if ($baseFrequencyMhz -gt 0 -and $_.PercentProcessorPerformance -gt 0) {
            ($baseFrequencyMhz * ($_.PercentProcessorPerformance / 100.0)).ToString(
                [Globalization.CultureInfo]::InvariantCulture)
        }
        Emit 'cpu' $_.Name $_.PercentProcessorTime $frequency
    }
}
$memory = Get-CimInstance Win32_OperatingSystem
if ($memory.TotalVisibleMemorySize -gt 0) {
    $used = [math]::Round(100 * (1 - $memory.FreePhysicalMemory / $memory.TotalVisibleMemorySize), 2)
    Emit 'memory' '_Total' $used.ToString([Globalization.CultureInfo]::InvariantCulture)
}
Get-CimInstance Win32_PerfFormattedData_PerfDisk_PhysicalDisk | ForEach-Object {
    if ($_.Name -ne '_Total') {
        Emit 'disk' $_.Name $_.PercentIdleTime $_.DiskReadBytesPerSec $_.DiskWriteBytesPerSec
    }
}
Get-CimInstance Win32_PerfFormattedData_PerfDisk_LogicalDisk | ForEach-Object {
    if ($_.Name -ne '_Total') {
        Emit 'volume' $_.Name $_.PercentFreeSpace
    }
}
Get-CimInstance Win32_PerfFormattedData_Tcpip_NetworkInterface | ForEach-Object {
    Emit 'network' $_.Name $_.BytesSentPerSec $_.BytesReceivedPerSec
}
$engines = @{}
$adapters = @{}
Get-CimInstance Win32_PerfFormattedData_GPUPerformanceCounters_GPUEngine | ForEach-Object {
    if ($_.Name -match '_(luid_.+?_phys_\d+)_eng_(\d+)_') {
        $adapter = $Matches[1]
        $engine = "$adapter/$($Matches[2])"
        $engines[$engine] += $_.UtilizationPercentage
        $adapters[$adapter] = $true
    }
}
foreach ($adapter in ($adapters.Keys | Sort-Object)) {
    $busiest = 0
    foreach ($engine in $engines.Keys) {
        if ($engine.StartsWith("$adapter/")) {
            $busiest = [math]::Max($busiest, $engines[$engine])
        }
    }
    Emit 'gpu' $adapter $busiest
}
"#;
