use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const DEFAULT_SOCKET_PATH: &str = "/run/thermect.sock";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FanMode {
    Auto,
    Manual,
    Turbo,
    Curve,
}

impl FanMode {
    pub fn label(self) -> &'static str {
        match self {
            FanMode::Auto => "BIOS Auto",
            FanMode::Manual => "Manual",
            FanMode::Turbo => "Turbo",
            FanMode::Curve => "Custom Curve",
        }
    }

    pub fn as_wire(self) -> &'static str {
        match self {
            FanMode::Auto => "auto",
            FanMode::Manual => "manual",
            FanMode::Turbo => "turbo",
            FanMode::Curve => "curve",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CurvePoint {
    pub temp_c: u8,
    pub pct: u8,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct PowerStatus {
    pub turbo_enabled: bool,
    pub hwp_dynamic_boost: bool,
    pub max_perf_pct: u8,
    pub pl1_w: u32,
    pub pl2_w: u32,
    pub pkg_power_w: Option<f32>,
    pub core_power_w: Option<f32>,
    #[allow(dead_code)]
    pub uncore_power_w: Option<f32>,
    #[allow(dead_code)]
    pub dram_power_w: Option<f32>,
    pub core_voltage_v: Option<f32>,
    pub est_current_a: Option<f32>,
    pub cpu_freq_mhz: Option<u32>,
    #[allow(dead_code)]
    pub undervolt_supported: bool,
    pub undervolt_locked: bool,
    pub uv_core_mv: i32,
    pub uv_cache_mv: i32,
    pub uv_igpu_mv: i32,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct GpuOcStatus {
    pub available: bool,
    pub core_offset_mhz: i32,
    pub mem_offset_mhz: i32,
    #[allow(dead_code)]
    pub core_min_mhz: i32,
    pub core_max_mhz: i32,
    #[allow(dead_code)]
    pub mem_min_mhz: i32,
    pub mem_max_mhz: i32,
    pub graphics_clock_mhz: Option<u32>,
    pub mem_clock_mhz: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedProfile {
    pub name: String,
    pub mode: FanMode,
    pub manual_cpu_pct: u8,
    pub manual_gpu_pct: u8,
    pub turbo_enabled: bool,
    pub hwp_dynamic_boost: bool,
    pub max_perf_pct: u8,
    pub pl1_w: u32,
    pub pl2_w: u32,
    pub uv_core_mv: i32,
    pub uv_cache_mv: i32,
    pub uv_igpu_mv: i32,
    pub gpu_core_oc_mhz: i32,
    pub gpu_mem_oc_mhz: i32,
    #[serde(default)]
    pub cpu_curve: Vec<CurvePoint>,
    #[serde(default)]
    pub gpu_curve: Vec<CurvePoint>,
    #[serde(default)]
    pub hysteresis_c: Option<u8>,
    #[serde(default)]
    pub poll_ms: Option<u32>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DaemonStatus {
    #[allow(dead_code)]
    pub ok: bool,
    pub version: String,
    pub mode: FanMode,
    pub manual_cpu_pct: u8,
    pub manual_gpu_pct: u8,
    pub target_cpu_pct: u8,
    pub target_gpu_pct: u8,
    pub cpu_raw: u16,
    pub gpu_raw: u16,
    pub cpu_rpm: u16,
    pub gpu_rpm: u16,
    pub cpu_temp_c: Option<f32>,
    pub gpu_temp_c: Option<f32>,
    pub hysteresis_c: u8,
    pub poll_ms: u32,
    pub cpu_safety_temp_c: u8,
    pub gpu_safety_temp_c: u8,
    pub safety_override_active: bool,
    pub mock: bool,
    pub cpu_curve: Vec<CurvePoint>,
    pub gpu_curve: Vec<CurvePoint>,
    #[serde(default)]
    pub power: PowerStatus,
    #[serde(default)]
    pub gpu_oc: GpuOcStatus,
    #[serde(default)]
    pub profiles: Vec<SavedProfile>,
    #[serde(default)]
    pub warnings: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct ErrorResponse {
    error: String,
}

#[derive(Debug, Clone)]
pub struct DaemonClient {
    socket_path: PathBuf,
}

impl DaemonClient {
    pub fn new(socket_path: impl AsRef<Path>) -> Self {
        Self {
            socket_path: socket_path.as_ref().to_path_buf(),
        }
    }

    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    pub fn status(&self) -> Result<DaemonStatus, String> {
        self.send_status_request(&serde_json::json!({ "cmd": "status" }))
    }

    pub fn reset_all(&self) -> Result<DaemonStatus, String> {
        self.send_status_request(&serde_json::json!({ "cmd": "reset_all" }))
    }

    pub fn set_mode(&self, mode: FanMode) -> Result<DaemonStatus, String> {
        self.send_status_request(&serde_json::json!({
            "cmd": "set_mode",
            "mode": mode.as_wire(),
        }))
    }

    pub fn set_manual(&self, cpu_pct: u8, gpu_pct: u8) -> Result<DaemonStatus, String> {
        self.send_status_request(&serde_json::json!({
            "cmd": "set_manual",
            "cpu_pct": cpu_pct.min(100),
            "gpu_pct": gpu_pct.min(100),
        }))
    }

    pub fn set_curve(
        &self,
        cpu_curve: &[CurvePoint],
        gpu_curve: &[CurvePoint],
        hysteresis_c: u8,
        poll_ms: u32,
    ) -> Result<DaemonStatus, String> {
        self.send_status_request(&serde_json::json!({
            "cmd": "set_curve",
            "cpu_curve": cpu_curve,
            "gpu_curve": gpu_curve,
            "hysteresis_c": hysteresis_c.min(20),
            "poll_ms": poll_ms.clamp(250, 10_000),
        }))
    }

    pub fn set_turbo(
        &self,
        enabled: bool,
        hwp_dynamic_boost: bool,
        max_perf_pct: u8,
    ) -> Result<DaemonStatus, String> {
        self.send_status_request(&serde_json::json!({
            "cmd": "set_turbo",
            "enabled": enabled,
            "hwp_dynamic_boost": hwp_dynamic_boost,
            "max_perf_pct": max_perf_pct.clamp(20, 100),
        }))
    }

    pub fn set_gpu_oc(&self, core_mhz: i32, mem_mhz: i32) -> Result<DaemonStatus, String> {
        self.send_status_request(&serde_json::json!({
            "cmd": "set_gpu_oc",
            "core_mhz": core_mhz,
            "mem_mhz": mem_mhz,
        }))
    }

    pub fn set_rapl(&self, pl1_w: u32, pl2_w: u32) -> Result<DaemonStatus, String> {
        self.send_status_request(&serde_json::json!({
            "cmd": "set_rapl",
            "pl1_w": pl1_w,
            "pl2_w": pl2_w,
        }))
    }

    pub fn set_undervolt(
        &self,
        core_mv: i32,
        cache_mv: i32,
        igpu_mv: i32,
    ) -> Result<DaemonStatus, String> {
        self.send_status_request(&serde_json::json!({
            "cmd": "set_undervolt",
            "core_mv": core_mv,
            "cache_mv": cache_mv,
            "igpu_mv": igpu_mv,
        }))
    }

    pub fn save_profile(&self, profile: &SavedProfile) -> Result<DaemonStatus, String> {
        let mut payload = serde_json::json!({
            "cmd": "save_profile",
            "name": profile.name,
            "mode": profile.mode.as_wire(),
            "manual_cpu_pct": profile.manual_cpu_pct,
            "manual_gpu_pct": profile.manual_gpu_pct,
            "turbo_enabled": profile.turbo_enabled,
            "hwp_dynamic_boost": profile.hwp_dynamic_boost,
            "max_perf_pct": profile.max_perf_pct,
            "pl1_w": profile.pl1_w,
            "pl2_w": profile.pl2_w,
            "uv_core_mv": profile.uv_core_mv,
            "uv_cache_mv": profile.uv_cache_mv,
            "uv_igpu_mv": profile.uv_igpu_mv,
            "gpu_core_oc_mhz": profile.gpu_core_oc_mhz,
            "gpu_mem_oc_mhz": profile.gpu_mem_oc_mhz,
        });
        if profile.cpu_curve.len() >= 2 && profile.gpu_curve.len() >= 2 {
            payload["cpu_curve"] = serde_json::to_value(&profile.cpu_curve).unwrap_or_default();
            payload["gpu_curve"] = serde_json::to_value(&profile.gpu_curve).unwrap_or_default();
            if let Some(h) = profile.hysteresis_c {
                payload["hysteresis_c"] = serde_json::json!(h.min(20));
            }
            if let Some(p) = profile.poll_ms {
                payload["poll_ms"] = serde_json::json!(p.clamp(250, 10_000));
            }
        }
        self.send_status_request(&payload)
    }

    pub fn apply_profile(&self, name: &str) -> Result<DaemonStatus, String> {
        self.send_status_request(&serde_json::json!({
            "cmd": "apply_profile",
            "name": name,
        }))
    }

    pub fn delete_profile(&self, name: &str) -> Result<DaemonStatus, String> {
        self.send_status_request(&serde_json::json!({
            "cmd": "delete_profile",
            "name": name,
        }))
    }

    fn send_status_request(&self, payload: &serde_json::Value) -> Result<DaemonStatus, String> {
        let mut stream = UnixStream::connect(&self.socket_path)
            .map_err(|e| format!("Cannot connect to {}: {e}", self.socket_path.display()))?;
        let _ = stream.set_read_timeout(Some(Duration::from_millis(1500)));
        let _ = stream.set_write_timeout(Some(Duration::from_millis(1500)));

        let mut encoded = serde_json::to_vec(payload)
            .map_err(|e| format!("Failed to encode request: {e}"))?;
        encoded.push(b'\n');

        stream
            .write_all(&encoded)
            .map_err(|e| format!("Socket write failed: {e}"))?;
        stream
            .flush()
            .map_err(|e| format!("Socket flush failed: {e}"))?;

        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        reader
            .read_line(&mut line)
            .map_err(|e| format!("Socket read failed: {e}"))?;

        if line.trim().is_empty() {
            return Err("Daemon closed connection without responding".to_string());
        }

        let value: serde_json::Value = serde_json::from_str(&line)
            .map_err(|e| format!("Invalid JSON from daemon: {e}"))?;

        if value.get("ok").and_then(|v| v.as_bool()) == Some(false) {
            let err: ErrorResponse = serde_json::from_value(value)
                .map_err(|_| "Daemon returned an error".to_string())?;
            return Err(format!("Daemon error: {}", err.error));
        }

        serde_json::from_value(value).map_err(|e| format!("Unexpected status schema: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;
    use std::thread;

    fn one_shot_server(path: &str, response: &'static str) -> thread::JoinHandle<()> {
        let _ = std::fs::remove_file(path);
        let listener = UnixListener::bind(path).unwrap();
        let path_owned = path.to_string();
        thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut req = String::new();
                let _ = reader.read_line(&mut req);
                let _ = stream.write_all(response.as_bytes());
                let _ = stream.flush();
            }
            let _ = std::fs::remove_file(path_owned);
        })
    }

    #[test]
    fn handles_missing_socket_empty_bad_json_and_error_response() {
        let missing = DaemonClient::new("/tmp/definitely-no-thermect-sock.sock");
        assert!(missing.status().is_err());

        let p1 = "/tmp/ps-ipc-test-empty.sock";
        let h1 = one_shot_server(p1, "");
        let err1 = DaemonClient::new(p1).status().unwrap_err();
        assert!(err1.contains("closed connection"));
        let _ = h1.join();

        let p2 = "/tmp/ps-ipc-test-badjson.sock";
        let h2 = one_shot_server(p2, "{not-json\n");
        let err2 = DaemonClient::new(p2).status().unwrap_err();
        assert!(err2.contains("Invalid JSON"));
        let _ = h2.join();

        let p3 = "/tmp/ps-ipc-test-err.sock";
        let h3 = one_shot_server(p3, "{\"ok\":false,\"error\":\"UndervoltLocked\"}\n");
        let err3 = DaemonClient::new(p3).set_undervolt(-80, -80, 0).unwrap_err();
        assert!(err3.contains("UndervoltLocked"));
        let _ = h3.join();
    }
}
