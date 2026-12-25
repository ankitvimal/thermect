use crate::ipc::{DaemonStatus, FanMode};
use std::time::{Duration, Instant};

pub const ANALYSIS_DURATION: Duration = Duration::from_secs(6);

#[derive(Debug, Clone)]
pub struct AnalysisSample {
    pub pkg_w: f32,
    #[allow(dead_code)]
    pub core_w: f32,
    pub voltage_v: f32,
    pub current_a: f32,
    pub cpu_temp_c: f32,
    pub gpu_temp_c: f32,
    #[allow(dead_code)]
    pub freq_mhz: u32,
}

#[derive(Debug, Clone)]
pub struct AnalysisReport {
    pub samples_count: usize,
    pub classification: String,
    pub summary: String,
    pub avg_pkg_w: f32,
    pub peak_pkg_w: f32,
    pub avg_voltage_v: f32,
    pub avg_current_a: f32,
    pub peak_current_a: f32,
    pub peak_cpu_temp_c: f32,
    pub peak_gpu_temp_c: f32,
    pub pl1_w: u32,
    pub undervolt_locked: bool,
    pub rec_core_mv: i32,
    pub rec_cache_mv: i32,
    pub rec_igpu_mv: i32,
    pub rec_pl1_w: u32,
    pub rec_pl2_w: u32,
    pub rec_gpu_core_mhz: i32,
    pub rec_gpu_mem_mhz: i32,
    pub rec_turbo: bool,
    pub rec_fan_mode: FanMode,
    pub suggested_profile_name: String,
}

#[derive(Debug, Default)]
pub struct PowerAnalyzer {
    started_at: Option<Instant>,
    samples: Vec<AnalysisSample>,
    pub last_report: Option<AnalysisReport>,
}

impl PowerAnalyzer {
    pub fn is_running(&self) -> bool {
        self.started_at.is_some()
    }

    pub fn progress(&self) -> f32 {
        match self.started_at {
            Some(t) => (t.elapsed().as_secs_f32() / ANALYSIS_DURATION.as_secs_f32()).clamp(0.0, 1.0),
            None => 0.0,
        }
    }

    pub fn start(&mut self) {
        self.started_at = Some(Instant::now());
        self.samples.clear();
        self.last_report = None;
    }

    pub fn record(&mut self, status: &DaemonStatus, cpu_temp: Option<f32>, gpu_temp: Option<f32>) {
        let Some(started) = self.started_at else {
            return;
        };

        let sample = AnalysisSample {
            pkg_w: status.power.pkg_power_w.unwrap_or(0.0),
            core_w: status.power.core_power_w.unwrap_or(0.0),
            voltage_v: status.power.core_voltage_v.unwrap_or(0.0),
            current_a: status.power.est_current_a.unwrap_or(0.0),
            cpu_temp_c: cpu_temp.or(status.cpu_temp_c).unwrap_or(0.0),
            gpu_temp_c: gpu_temp.or(status.gpu_temp_c).unwrap_or(0.0),
            freq_mhz: status.power.cpu_freq_mhz.unwrap_or(0),
        };
        self.samples.push(sample);

        if started.elapsed() >= ANALYSIS_DURATION {
            self.last_report = Some(self.finalize(status));
            self.started_at = None;
        }
    }

    fn finalize(&self, status: &DaemonStatus) -> AnalysisReport {
        let n = self.samples.len().max(1) as f32;
        let avg_pkg_w = self.samples.iter().map(|s| s.pkg_w).sum::<f32>() / n;
        let peak_pkg_w = self
            .samples
            .iter()
            .map(|s| s.pkg_w)
            .fold(0.0_f32, f32::max);
        let avg_voltage_v = self.samples.iter().map(|s| s.voltage_v).sum::<f32>() / n;
        let avg_current_a = self.samples.iter().map(|s| s.current_a).sum::<f32>() / n;
        let peak_current_a = self
            .samples
            .iter()
            .map(|s| s.current_a)
            .fold(0.0_f32, f32::max);
        let peak_cpu_temp_c = self
            .samples
            .iter()
            .map(|s| s.cpu_temp_c)
            .fold(0.0_f32, f32::max);
        let peak_gpu_temp_c = self
            .samples
            .iter()
            .map(|s| s.gpu_temp_c)
            .fold(0.0_f32, f32::max);
        let pl1_w = status.power.pl1_w.max(15);
        let pl_ratio = peak_pkg_w / (pl1_w as f32);

        let uv_locked = status.power.undervolt_locked;

        let (
            classification,
            summary,
            raw_core_mv,
            raw_cache_mv,
            raw_igpu_mv,
            rec_pl1_w,
            rec_pl2_w,
            rec_gpu_core_mhz,
            rec_gpu_mem_mhz,
            rec_turbo,
            rec_fan_mode,
            suggested_name,
        ) = if peak_cpu_temp_c >= 86.0 || peak_gpu_temp_c >= 80.0 {
            let msg = if uv_locked {
                "Temps approached throttling thresholds. Recommending aggressive fan curve, modest 38/48W PL1/PL2 cap, and light GPU OC (+50/+150 MHz) since MSR 0x150 is locked.".to_string()
            } else {
                "Temps approached throttling thresholds. Recommending aggressive cooling, safe -90 mV undervolt to reduce current/heat, and modest PL1 cap.".to_string()
            };
            (
                "Thermal-Limited",
                msg,
                -90,
                -90,
                -45,
                38,
                48,
                50,
                150,
                true,
                FanMode::Curve,
                "Cool Gaming",
            )
        } else if pl_ratio >= 0.85 || peak_current_a >= 32.0 {
            let msg = if uv_locked {
                format!(
                    "CPU is hitting sustained package power/current budget ({pl1_w}W PL1). Since MSR 0x150 is locked, recommending Turbo fans and +100/+300 MHz GPU OC to maximize sustained frames."
                )
            } else {
                format!(
                    "CPU is hitting sustained package power/current budget. Undervolting cuts wasted watts so clocks boost higher inside {pl1_w}W PL1."
                )
            };
            (
                "Power-Limited (PL1)",
                msg,
                -85,
                -85,
                -40,
                45,
                56,
                100,
                300,
                true,
                FanMode::Turbo,
                "Power Turbo",
            )
        } else if peak_pkg_w >= 18.0 || avg_current_a >= 12.0 {
            let msg = if uv_locked {
                "Good thermal and power headroom detected. Recommending a balanced fan curve, 45/56W PL1/PL2, and moderate +80/+220 MHz GPU OC (MSR 0x150 locked).".to_string()
            } else {
                "Good thermal and power headroom detected. Recommending a conservative -70 mV undervolt and moderate GPU boost for smoother frames.".to_string()
            };
            (
                "Balanced Active Load",
                msg,
                -70,
                -70,
                -35,
                45,
                56,
                80,
                220,
                true,
                FanMode::Curve,
                "Balanced OC",
            )
        } else {
            let msg = if uv_locked {
                "Low idle draw observed. Recommending 42/52W PL1/PL2, fan curve, and mild +60/+150 MHz GPU OC (undervolt kept at 0 mV — MSR 0x150 is locked). Re-run during a game or stress test for load tuning.".to_string()
            } else {
                "Low current draw observed. Recommending a mild, widely stable -50 mV daily offset; re-run analysis during a game or CPU stress test for finer tuning.".to_string()
            };
            (
                "Idle / Light Load",
                msg,
                -50,
                -50,
                -25,
                42,
                52,
                60,
                150,
                true,
                FanMode::Curve,
                "Daily Cool",
            )
        };

        let (rec_core_mv, rec_cache_mv, rec_igpu_mv) = if uv_locked {
            (0, 0, 0)
        } else {
            (raw_core_mv, raw_cache_mv, raw_igpu_mv)
        };

        let final_summary = summary;

        AnalysisReport {
            samples_count: self.samples.len(),
            classification: classification.to_string(),
            summary: final_summary,
            avg_pkg_w,
            peak_pkg_w,
            avg_voltage_v,
            avg_current_a,
            peak_current_a,
            peak_cpu_temp_c,
            peak_gpu_temp_c,
            pl1_w,
            undervolt_locked: uv_locked,
            rec_core_mv,
            rec_cache_mv,
            rec_igpu_mv,
            rec_pl1_w,
            rec_pl2_w,
            rec_gpu_core_mhz,
            rec_gpu_mem_mhz,
            rec_turbo,
            rec_fan_mode,
            suggested_profile_name: suggested_name.to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ipc::{GpuOcStatus, PowerStatus};

    fn fake_status(pl1_w: u32, uv_locked: bool, pkg_w: f32, vcore: f32, curr_a: f32, cpu_t: f32, gpu_t: f32) -> DaemonStatus {
        DaemonStatus {
            ok: true,
            version: "0.2.1".into(),
            mode: FanMode::Auto,
            manual_cpu_pct: 50,
            manual_gpu_pct: 50,
            target_cpu_pct: 0,
            target_gpu_pct: 0,
            cpu_raw: 2000,
            gpu_raw: 2000,
            cpu_rpm: 2000,
            gpu_rpm: 2000,
            cpu_temp_c: Some(cpu_t),
            gpu_temp_c: Some(gpu_t),
            hysteresis_c: 3,
            poll_ms: 1000,
            cpu_safety_temp_c: 95,
            gpu_safety_temp_c: 88,
            safety_override_active: false,
            mock: true,
            cpu_curve: vec![],
            gpu_curve: vec![],
            power: PowerStatus {
                turbo_enabled: true,
                hwp_dynamic_boost: true,
                max_perf_pct: 100,
                pl1_w,
                pl2_w: 56,
                pkg_power_w: Some(pkg_w),
                core_power_w: Some(pkg_w * 0.7),
                uncore_power_w: Some(1.5),
                dram_power_w: Some(2.0),
                core_voltage_v: Some(vcore),
                est_current_a: Some(curr_a),
                cpu_freq_mhz: Some(3600),
                undervolt_supported: true,
                undervolt_locked: uv_locked,
                uv_core_mv: 0,
                uv_cache_mv: 0,
                uv_igpu_mv: 0,
            },
            gpu_oc: GpuOcStatus::default(),
            profiles: vec![],
            warnings: vec![],
        }
    }

    #[test]
    fn classifies_all_four_regimes() {
        let mut a = PowerAnalyzer::default();
        let thermal = fake_status(45, false, 40.0, 1.15, 30.0, 91.0, 74.0);
        a.start();
        a.record(&thermal, Some(91.0), Some(74.0));
        let rep = a.finalize(&thermal);
        assert_eq!(rep.classification, "Thermal-Limited");
        assert_eq!(rep.rec_core_mv, -90);
        assert_eq!(rep.rec_fan_mode, FanMode::Curve);

        let mut a = PowerAnalyzer::default();
        let power_lim = fake_status(45, false, 44.0, 1.08, 34.0, 76.0, 66.0);
        a.start();
        a.record(&power_lim, Some(76.0), Some(66.0));
        let rep = a.finalize(&power_lim);
        assert_eq!(rep.classification, "Power-Limited (PL1)");
        assert_eq!(rep.rec_fan_mode, FanMode::Turbo);

        let mut a = PowerAnalyzer::default();
        let balanced = fake_status(45, false, 24.0, 1.04, 16.0, 62.0, 54.0);
        a.start();
        a.record(&balanced, Some(62.0), Some(54.0));
        let rep = a.finalize(&balanced);
        assert_eq!(rep.classification, "Balanced Active Load");
        assert_eq!(rep.rec_core_mv, -70);

        let mut a = PowerAnalyzer::default();
        let idle = fake_status(45, false, 8.0, 0.85, 6.0, 44.0, 39.0);
        a.start();
        a.record(&idle, Some(44.0), Some(39.0));
        let rep = a.finalize(&idle);
        assert_eq!(rep.classification, "Idle / Light Load");
        assert_eq!(rep.rec_core_mv, -50);
    }

    #[test]
    fn locked_msr_forces_zero_undervolt_recommendation() {
        let mut a = PowerAnalyzer::default();
        let thermal_locked = fake_status(45, true, 42.0, 1.15, 31.0, 92.0, 82.0);
        a.start();
        a.record(&thermal_locked, Some(92.0), Some(82.0));
        let rep = a.finalize(&thermal_locked);
        assert!(rep.undervolt_locked);
        assert_eq!(rep.rec_core_mv, 0);
        assert_eq!(rep.rec_cache_mv, 0);
        assert_eq!(rep.rec_igpu_mv, 0);
        assert!(rep.summary.contains("MSR 0x150 is locked"));
        assert!(!rep.summary.contains("-90 mV"));
        assert!(!rep.summary.contains("-50 mV"));

        let mut a_idle = PowerAnalyzer::default();
        let idle_locked = fake_status(45, true, 4.1, 0.763, 2.3, 47.0, 41.0);
        a_idle.start();
        a_idle.record(&idle_locked, Some(47.0), Some(41.0));
        let rep_idle = a_idle.finalize(&idle_locked);
        assert_eq!(rep_idle.classification, "Idle / Light Load");
        assert!(rep_idle.summary.contains("0 mV"));
        assert!(!rep_idle.summary.contains("-50 mV"));
    }

    #[test]
    fn zero_samples_never_panics_or_produces_nan() {
        let a = PowerAnalyzer::default();
        let st = fake_status(45, false, 10.0, 1.0, 8.0, 45.0, 40.0);
        let rep = a.finalize(&st);
        assert!(!rep.avg_pkg_w.is_nan());
        assert!(!rep.avg_current_a.is_nan());
        assert_eq!(rep.samples_count, 0);
        assert_eq!(a.progress(), 0.0);
    }
}
