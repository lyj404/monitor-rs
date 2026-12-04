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
    pub(super) fn sample(&mut self, acpi: impl FnOnce() -> Option<f64>) -> Option<f64> {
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
        acpi()
    }
}

pub(super) fn cpu_zone_celsius(name: &str, tenths_kelvin: f64) -> Option<f64> {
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
