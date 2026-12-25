use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Default)]
pub struct CpuTelemetry {
    pub model_name: Option<String>,
    pub package_temp_c: Option<f32>,
    pub core_temps_c: Vec<(String, f32)>,
}

#[derive(Debug, Clone, Default)]
pub struct GpuTelemetry {
    pub name: String,
    pub temp_c: Option<f32>,
    pub util_pct: Option<u32>,
    pub mem_used_mb: Option<u32>,
    pub mem_total_mb: Option<u32>,
    pub clock_mhz: Option<u32>,
    /// GTX 1050 Ti Mobile reports `[N/A]` for power.draw; treat as optional.
    pub power_w: Option<f32>,
}

#[derive(Debug, Clone, Default)]
pub struct SystemTelemetry {
    pub cpu: CpuTelemetry,
    pub gpu: GpuTelemetry,
    pub nvme_temp_c: Option<f32>,
    pub pch_temp_c: Option<f32>,
    pub power_profile: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerProfile {
    Battery,
    Balanced,
    Performance,
}

impl PowerProfile {
    pub fn as_arg(self) -> &'static str {
        match self {
            PowerProfile::Battery => "battery",
            PowerProfile::Balanced => "balanced",
            PowerProfile::Performance => "performance",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            PowerProfile::Battery => "Battery",
            PowerProfile::Balanced => "Balanced",
            PowerProfile::Performance => "Performance",
        }
    }

    pub fn as_powerprofiles_arg(self) -> &'static str {
        match self {
            PowerProfile::Battery => "power-saver",
            PowerProfile::Balanced => "balanced",
            PowerProfile::Performance => "performance",
        }
    }

    pub fn from_label(s: &str) -> Option<Self> {
        let lower = s.trim().to_ascii_lowercase();
        if lower.contains("battery") || lower.contains("power-saver") || lower.contains("power saver") {
            Some(PowerProfile::Battery)
        } else if lower.contains("balanced") {
            Some(PowerProfile::Balanced)
        } else if lower.contains("performance") {
            Some(PowerProfile::Performance)
        } else {
            None
        }
    }
}

pub fn collect_telemetry() -> SystemTelemetry {
    SystemTelemetry {
        cpu: read_coretemp(),
        gpu: read_nvidia_smi(),
        nvme_temp_c: read_single_hwmon_temp("nvme"),
        pch_temp_c: read_single_hwmon_temp("pch_cannonlake"),
        power_profile: read_power_profile(),
    }
}

pub fn set_power_profile(profile: PowerProfile) -> Result<String, String> {
    // Prefer standard Linux powerprofilesctl (Ubuntu/GNOME/Fedora); fall back to system76-power (Pop!_OS).
    match Command::new("powerprofilesctl")
        .args(["set", profile.as_powerprofiles_arg()])
        .output()
    {
        Ok(output) => {
            if output.status.success() {
                return Ok(profile.label().to_string());
            }
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(format!("powerprofilesctl failed: {}", stderr.trim()));
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("Failed to invoke powerprofilesctl: {e}")),
    }

    let output = Command::new("system76-power")
        .args(["profile", profile.as_arg()])
        .output()
        .map_err(|e| format!("Failed to invoke system76-power: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("system76-power failed: {}", stderr.trim()));
    }

    Ok(profile.label().to_string())
}

fn find_hwmon_by_name(target: &str) -> Option<PathBuf> {
    let entries = fs::read_dir("/sys/class/hwmon").ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(name) = fs::read_to_string(path.join("name")) else {
            continue;
        };
        if name.trim() == target {
            return Some(path);
        }
    }
    None
}

fn read_millic_temp(path: &Path) -> Option<f32> {
    let raw = fs::read_to_string(path).ok()?;
    let val: f32 = raw.trim().parse().ok()?;
    let deg = val / 1000.0;
    if (-20.0..=150.0).contains(&deg) {
        Some(deg)
    } else {
        None
    }
}

fn read_cpu_model_name() -> Option<String> {
    let content = fs::read_to_string("/proc/cpuinfo").ok()?;
    for line in content.lines() {
        if let Some(rest) = line.strip_prefix("model name") {
            if let Some((_, val)) = rest.split_once(':') {
                let cleaned = val
                    .trim()
                    .replace("(R)", "")
                    .replace("(TM)", "")
                    .replace("CPU @", "@");
                let normalized = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
                if !normalized.is_empty() {
                    return Some(normalized);
                }
            }
        }
    }
    None
}

fn read_coretemp() -> CpuTelemetry {
    let mut out = CpuTelemetry {
        model_name: read_cpu_model_name(),
        ..Default::default()
    };
    let Some(dir) = find_hwmon_by_name("coretemp") else {
        return out;
    };

    let Ok(entries) = fs::read_dir(&dir) else {
        return out;
    };

    let mut inputs: Vec<(u32, String, f32)> = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if !name.starts_with("temp") || !name.ends_with("_input") {
            continue;
        }
        let idx_str = name
            .trim_start_matches("temp")
            .trim_end_matches("_input");
        let idx: u32 = idx_str.parse().unwrap_or(99);
        let Some(temp) = read_millic_temp(&entry.path()) else {
            continue;
        };

        let label_path = dir.join(format!("temp{idx_str}_label"));
        let label = fs::read_to_string(label_path)
            .map(|s| s.trim().to_string())
            .unwrap_or_else(|_| format!("Sensor {idx_str}"));

        if label.to_ascii_lowercase().contains("package") {
            out.package_temp_c = Some(temp);
        } else {
            inputs.push((idx, label, temp));
        }
    }

    inputs.sort_by_key(|(idx, _, _)| *idx);
    out.core_temps_c = inputs.into_iter().map(|(_, label, t)| (label, t)).collect();

    if out.package_temp_c.is_none() {
        out.package_temp_c = out
            .core_temps_c
            .iter()
            .map(|(_, t)| *t)
            .reduce(f32::max);
    }

    out
}

fn read_single_hwmon_temp(sensor_name: &str) -> Option<f32> {
    let dir = find_hwmon_by_name(sensor_name)?;
    read_millic_temp(&dir.join("temp1_input"))
}

fn parse_opt_u32(field: &str) -> Option<u32> {
    let t = field.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("[N/A]") || t.eq_ignore_ascii_case("N/A") {
        return None;
    }
    t.parse::<u32>().ok()
}

fn parse_opt_f32(field: &str) -> Option<f32> {
    let t = field.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("[N/A]") || t.eq_ignore_ascii_case("N/A") {
        return None;
    }
    t.parse::<f32>().ok()
}

fn read_nvidia_smi() -> GpuTelemetry {
    let mut gpu = GpuTelemetry {
        name: "NVIDIA GPU".to_string(),
        ..Default::default()
    };

    let Ok(output) = Command::new("nvidia-smi")
        .args([
            "--query-gpu=name,temperature.gpu,utilization.gpu,memory.used,memory.total,clocks.gr,power.draw",
            "--format=csv,noheader,nounits",
        ])
        .output()
    else {
        return gpu;
    };

    if !output.status.success() {
        return gpu;
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let Some(first_line) = stdout.lines().next() else {
        return gpu;
    };

    let parts: Vec<&str> = first_line.split(',').collect();
    if parts.len() >= 7 {
        gpu.name = parts[0].trim().to_string();
        gpu.temp_c = parse_opt_f32(parts[1]);
        gpu.util_pct = parse_opt_u32(parts[2]);
        gpu.mem_used_mb = parse_opt_u32(parts[3]);
        gpu.mem_total_mb = parse_opt_u32(parts[4]);
        gpu.clock_mhz = parse_opt_u32(parts[5]);
        gpu.power_w = parse_opt_f32(parts[6]);
    }
    gpu
}

fn read_power_profile() -> Option<String> {
    if let Ok(output) = Command::new("powerprofilesctl").arg("get").output() {
        if output.status.success() {
            let stdout = String::from_utf8_lossy(&output.stdout);
            if let Some(prof) = PowerProfile::from_label(&stdout) {
                return Some(prof.label().to_string());
            }
        }
    }

    let output = Command::new("system76-power")
        .arg("profile")
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    for line in stdout.lines() {
        if let Some(rest) = line.strip_prefix("Power Profile:") {
            return Some(rest.trim().to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nvidia_smi_optional_fields() {
        assert_eq!(parse_opt_u32("4096"), Some(4096));
        assert_eq!(parse_opt_u32(" 139 "), Some(139));
        assert_eq!(parse_opt_u32("[N/A]"), None);
        assert_eq!(parse_opt_u32("N/A"), None);
        assert_eq!(parse_opt_u32(""), None);
        assert_eq!(parse_opt_u32("bad"), None);

        assert_eq!(parse_opt_f32("42.5"), Some(42.5));
        assert_eq!(parse_opt_f32(" [N/A] "), None);
        assert_eq!(parse_opt_f32("n/a"), None);
        assert_eq!(parse_opt_f32(""), None);
    }

    #[test]
    fn parses_power_profile_labels() {
        assert_eq!(PowerProfile::from_label("Battery"), Some(PowerProfile::Battery));
        assert_eq!(PowerProfile::from_label("power-saver"), Some(PowerProfile::Battery));
        assert_eq!(PowerProfile::from_label("Power Saver"), Some(PowerProfile::Battery));
        assert_eq!(PowerProfile::from_label("  balanced "), Some(PowerProfile::Balanced));
        assert_eq!(PowerProfile::from_label("PERFORMANCE"), Some(PowerProfile::Performance));
        assert_eq!(PowerProfile::from_label("Unknown"), None);
    }

    #[test]
    fn live_telemetry_reads_hardware_safely() {
        let t = collect_telemetry();
        // PH315-51 coretemp sensor should always be readable.
        let pkg = t.cpu.package_temp_c.expect("coretemp package temp missing");
        assert!((10.0..=115.0).contains(&pkg), "implausible cpu temp: {pkg}");
        assert!(!t.cpu.core_temps_c.is_empty(), "expected core temp entries");
        // GTX 1050 Ti Mobile reports [N/A] power draw — must never panic.
        assert!(t.gpu.temp_c.map(|g| (10.0..=110.0).contains(&g)).unwrap_or(true));
    }
}
