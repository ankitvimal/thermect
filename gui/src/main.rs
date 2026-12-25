mod analysis;
mod ipc;
mod telemetry;
mod tray;
mod widgets;

use analysis::PowerAnalyzer;
use egui::{Color32, CornerRadius, RichText, Stroke, Vec2};
use ipc::{CurvePoint, DaemonClient, DaemonStatus, FanMode, SavedProfile, DEFAULT_SOCKET_PATH};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};
use telemetry::{PowerProfile, SystemTelemetry};
use tray::{ThermectTray, TrayAction, TrayBridge, TraySnapshot};
use widgets::{
    curve_editor, thermect_logo, sparkline, stat_pill, status_badge, temp_gauge, ACCENT_CYAN,
    BG_CARD, BG_DEEP, BG_INSET, BG_SURFACE, BORDER, BORDER_BRIGHT, OK_GREEN, ACCENT_RED,
    TEXT_MUTED, TEXT_SUBTLE, WARN_AMBER,
};

const HISTORY_CAP: usize = 60;
const MAX_RPM_SCALAR: f32 = 6122.0;

enum PollEvent {
    Daemon(Result<DaemonStatus, String>),
    Telemetry(SystemTelemetry),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Dashboard,
    Curves,
    Performance,
}

struct ThermectApp {
    client: DaemonClient,
    status: Option<DaemonStatus>,
    last_error: Option<String>,
    telemetry: SystemTelemetry,
    tab: Tab,

    cpu_temp_hist: VecDeque<f32>,
    gpu_temp_hist: VecDeque<f32>,
    cpu_rpm_hist: VecDeque<f32>,
    gpu_rpm_hist: VecDeque<f32>,
    power_hist: VecDeque<f32>,

    manual_cpu_pct: u8,
    manual_gpu_pct: u8,
    draft_cpu_curve: Vec<CurvePoint>,
    draft_gpu_curve: Vec<CurvePoint>,
    draft_hysteresis: u8,
    draft_poll_ms: u32,
    curves_dirty: bool,
    cpu_drag_idx: Option<usize>,
    gpu_drag_idx: Option<usize>,

    perf_synced: bool,
    draft_turbo_enabled: bool,
    draft_hwp_boost: bool,
    draft_max_perf_pct: u8,
    draft_pl1_w: u32,
    draft_pl2_w: u32,
    draft_gpu_core_mhz: i32,
    draft_gpu_mem_mhz: i32,
    allow_extended_oc: bool,
    draft_uv_core_mv: i32,
    draft_uv_cache_mv: i32,
    draft_uv_igpu_mv: i32,
    profile_name_input: String,
    analyzer: PowerAnalyzer,

    tray_bridge: TrayBridge,
    _tray_handle: Option<ksni::Handle<ThermectTray>>,
    poll_rx: Receiver<PollEvent>,
    analyzing_flag: Arc<AtomicBool>,
    poll_stop: Arc<AtomicBool>,
    toast: Option<(String, Color32, Instant)>,
}

impl Drop for ThermectApp {
    fn drop(&mut self) {
        self.poll_stop.store(true, Ordering::Relaxed);
    }
}

impl ThermectApp {
    fn new(cc: &eframe::CreationContext<'_>, socket_path: String) -> Self {
        apply_thermect_theme(&cc.egui_ctx);

        let tray_bridge = TrayBridge::new();
        let tray_handle = ThermectTray::spawn(tray_bridge.clone(), cc.egui_ctx.clone());

        let client = DaemonClient::new(socket_path);
        let analyzing_flag = Arc::new(AtomicBool::new(false));
        let poll_stop = Arc::new(AtomicBool::new(false));
        let (tx, poll_rx) = mpsc::channel();

        // Background poller keeps nvidia-smi, powerprofilesctl, and socket I/O off the UI thread.
        {
            let worker_client = client.clone();
            let worker_analyzing = analyzing_flag.clone();
            let worker_stop = poll_stop.clone();
            let worker_ctx = cc.egui_ctx.clone();
            thread::spawn(move || {
                let mut last_daemon = Instant::now() - Duration::from_secs(10);
                let mut last_telemetry = Instant::now() - Duration::from_secs(10);
                while !worker_stop.load(Ordering::Relaxed) {
                    let daemon_interval = if worker_analyzing.load(Ordering::Relaxed) {
                        Duration::from_millis(400)
                    } else {
                        Duration::from_millis(1000)
                    };
                    // Poll daemon status first and wake the UI immediately so startup hits CONNECTED
                    // without waiting ~150-200ms on nvidia-smi + powerprofilesctl subprocesses.
                    if last_daemon.elapsed() >= daemon_interval {
                        let res = worker_client.status();
                        if tx.send(PollEvent::Daemon(res)).is_err() {
                            break;
                        }
                        last_daemon = Instant::now();
                        worker_ctx.request_repaint();
                    }
                    if last_telemetry.elapsed() >= Duration::from_millis(1500) {
                        let tel = telemetry::collect_telemetry();
                        if tx.send(PollEvent::Telemetry(tel)).is_err() {
                            break;
                        }
                        last_telemetry = Instant::now();
                        worker_ctx.request_repaint();
                    }
                    thread::sleep(Duration::from_millis(100));
                }
            });
        }

        Self {
            client,
            status: None,
            last_error: None,
            telemetry: SystemTelemetry::default(),
            tab: Tab::Dashboard,
            cpu_temp_hist: VecDeque::with_capacity(HISTORY_CAP),
            gpu_temp_hist: VecDeque::with_capacity(HISTORY_CAP),
            cpu_rpm_hist: VecDeque::with_capacity(HISTORY_CAP),
            gpu_rpm_hist: VecDeque::with_capacity(HISTORY_CAP),
            power_hist: VecDeque::with_capacity(HISTORY_CAP),
            manual_cpu_pct: 50,
            manual_gpu_pct: 50,
            draft_cpu_curve: default_cpu_curve(),
            draft_gpu_curve: default_gpu_curve(),
            draft_hysteresis: 3,
            draft_poll_ms: 1000,
            curves_dirty: false,
            cpu_drag_idx: None,
            gpu_drag_idx: None,
            perf_synced: false,
            draft_turbo_enabled: true,
            draft_hwp_boost: true,
            draft_max_perf_pct: 100,
            draft_pl1_w: 45,
            draft_pl2_w: 56,
            draft_gpu_core_mhz: 0,
            draft_gpu_mem_mhz: 0,
            allow_extended_oc: false,
            draft_uv_core_mv: 0,
            draft_uv_cache_mv: 0,
            draft_uv_igpu_mv: 0,
            profile_name_input: "Daily Gaming".to_string(),
            analyzer: PowerAnalyzer::default(),
            tray_bridge,
            _tray_handle: tray_handle,
            poll_rx,
            analyzing_flag,
            poll_stop,
            toast: None,
        }
    }

    fn set_toast(&mut self, msg: impl Into<String>, color: Color32) {
        self.toast = Some((msg.into(), color, Instant::now()));
    }

    fn ingest_status(&mut self, status: DaemonStatus) {
        if !self.curves_dirty {
            self.draft_cpu_curve = status.cpu_curve.clone();
            self.draft_gpu_curve = status.gpu_curve.clone();
            self.draft_hysteresis = status.hysteresis_c;
            self.draft_poll_ms = status.poll_ms;
        }
        if !self.perf_synced {
            self.sync_perf_drafts(&status);
        }
        self.manual_cpu_pct = status.manual_cpu_pct;
        self.manual_gpu_pct = status.manual_gpu_pct;
        push_history(&mut self.cpu_rpm_hist, status.cpu_rpm as f32);
        push_history(&mut self.gpu_rpm_hist, status.gpu_rpm as f32);
        if let Some(pkg_w) = status.power.pkg_power_w {
            push_history(&mut self.power_hist, pkg_w);
        }

        let cpu_t = self.telemetry.cpu.package_temp_c.or(status.cpu_temp_c);
        let gpu_t = self.telemetry.gpu.temp_c.or(status.gpu_temp_c);
        if let Some(t) = cpu_t {
            push_history(&mut self.cpu_temp_hist, t);
        }
        if let Some(t) = gpu_t {
            push_history(&mut self.gpu_temp_hist, t);
        }

        if self.analyzer.is_running() {
            self.analyzer.record(&status, cpu_t, gpu_t);
            if !self.analyzer.is_running() {
                if let Some(rep) = &self.analyzer.last_report {
                    self.profile_name_input = rep.suggested_profile_name.clone();
                    self.set_toast(
                        format!("Auto-analysis complete: {}", rep.classification),
                        OK_GREEN,
                    );
                }
            }
        }

        self.tray_bridge.update(TraySnapshot {
            connected: true,
            mode: Some(status.mode),
            cpu_temp_c: cpu_t,
            gpu_temp_c: gpu_t,
            cpu_rpm: status.cpu_rpm,
            gpu_rpm: status.gpu_rpm,
        });

        self.status = Some(status);
        self.last_error = None;
    }

    fn sync_perf_drafts(&mut self, status: &DaemonStatus) {
        self.draft_turbo_enabled = status.power.turbo_enabled;
        self.draft_hwp_boost = status.power.hwp_dynamic_boost;
        self.draft_max_perf_pct = status.power.max_perf_pct.clamp(20, 100);
        self.draft_pl1_w = status.power.pl1_w.clamp(15, 65);
        self.draft_pl2_w = status.power.pl2_w.clamp(20, 75);
        self.draft_gpu_core_mhz = status.gpu_oc.core_offset_mhz;
        self.draft_gpu_mem_mhz = status.gpu_oc.mem_offset_mhz;
        self.draft_uv_core_mv = status.power.uv_core_mv;
        self.draft_uv_cache_mv = status.power.uv_cache_mv;
        self.draft_uv_igpu_mv = status.power.uv_igpu_mv;
        self.perf_synced = true;
    }

    fn drain_poll_events(&mut self) {
        while let Ok(ev) = self.poll_rx.try_recv() {
            match ev {
                PollEvent::Telemetry(tel) => {
                    self.telemetry = tel;
                }
                PollEvent::Daemon(Ok(status)) => {
                    self.ingest_status(status);
                }
                PollEvent::Daemon(Err(err)) => {
                    self.last_error = Some(err);
                    self.tray_bridge.update(TraySnapshot {
                        connected: false,
                        mode: None,
                        cpu_temp_c: self.telemetry.cpu.package_temp_c,
                        gpu_temp_c: self.telemetry.gpu.temp_c,
                        cpu_rpm: 0,
                        gpu_rpm: 0,
                    });
                }
            }
        }
    }

    fn poll_daemon(&mut self) {
        match self.client.status() {
            Ok(status) => self.ingest_status(status),
            Err(err) => {
                self.last_error = Some(err);
                self.tray_bridge.update(TraySnapshot {
                    connected: false,
                    mode: None,
                    cpu_temp_c: self.telemetry.cpu.package_temp_c,
                    gpu_temp_c: self.telemetry.gpu.temp_c,
                    cpu_rpm: 0,
                    gpu_rpm: 0,
                });
            }
        }
    }

    fn handle_result(&mut self, res: Result<DaemonStatus, String>, ok_msg: impl Into<String>) {
        match res {
            Ok(status) => {
                let warnings = status.warnings.clone();
                self.ingest_status(status);
                if warnings.is_empty() {
                    self.set_toast(ok_msg, OK_GREEN);
                } else {
                    self.set_toast(
                        format!("{} (warnings: {})", ok_msg.into(), warnings.join(", ")),
                        WARN_AMBER,
                    );
                }
            }
            Err(err) => {
                self.last_error = Some(err.clone());
                self.set_toast(err, ACCENT_RED);
            }
        }
    }

    fn apply_mode(&mut self, mode: FanMode) {
        let res = self.client.set_mode(mode);
        self.handle_result(res, format!("Switched fan mode to {}", mode.label()));
    }

    fn activate_turbo_boost_macro(&mut self) {
        let mut issues = Vec::new();
        match telemetry::set_power_profile(PowerProfile::Performance) {
            Ok(label) => self.telemetry.power_profile = Some(label),
            Err(err) => issues.push(err),
        }
        if let Err(err) = self.client.set_turbo(true, true, 100) {
            issues.push(err);
        }
        let res = self.client.set_mode(FanMode::Turbo);
        self.perf_synced = false;
        match res {
            Ok(status) => {
                self.ingest_status(status);
                if issues.is_empty() {
                    self.set_toast(
                        "Turbo Boost ON: CPU Turbo + Performance Profile + 100% Fans",
                        OK_GREEN,
                    );
                } else {
                    self.set_toast(
                        format!("Turbo Boost partially applied ({})", issues.join("; ")),
                        WARN_AMBER,
                    );
                }
            }
            Err(err) => {
                self.last_error = Some(err.clone());
                self.set_toast(err, ACCENT_RED);
            }
        }
    }

    fn apply_manual(&mut self) {
        let res = self
            .client
            .set_manual(self.manual_cpu_pct, self.manual_gpu_pct);
        self.handle_result(
            res,
            format!(
                "Manual fan speeds applied (CPU {}% / GPU {}%)",
                self.manual_cpu_pct, self.manual_gpu_pct
            ),
        );
    }

    fn apply_curves(&mut self) {
        match self.client.set_curve(
            &self.draft_cpu_curve,
            &self.draft_gpu_curve,
            self.draft_hysteresis,
            self.draft_poll_ms,
        ) {
            Ok(status) => {
                self.curves_dirty = false;
                self.ingest_status(status);
                self.set_toast("Custom fan curves applied & enabled", OK_GREEN);
            }
            Err(err) => {
                self.last_error = Some(err.clone());
                self.set_toast(err, ACCENT_RED);
            }
        }
    }

    fn apply_curve_preset(&mut self, name: &str, cpu: Vec<CurvePoint>, gpu: Vec<CurvePoint>, hyst: u8) {
        self.draft_cpu_curve = cpu;
        self.draft_gpu_curve = gpu;
        self.draft_hysteresis = hyst;
        self.curves_dirty = true;
        self.set_toast(
            format!("Loaded \"{name}\" preset — click Apply to activate"),
            ACCENT_CYAN,
        );
    }

    fn save_current_profile(&mut self, name: String) {
        let trimmed = name.trim().to_string();
        if trimmed.is_empty() {
            self.set_toast("Enter a profile name first", WARN_AMBER);
            return;
        }
        let mode = self.status.as_ref().map(|s| s.mode).unwrap_or(FanMode::Auto);
        let prof = SavedProfile {
            name: trimmed.clone(),
            mode,
            manual_cpu_pct: self.manual_cpu_pct,
            manual_gpu_pct: self.manual_gpu_pct,
            turbo_enabled: self.draft_turbo_enabled,
            hwp_dynamic_boost: self.draft_hwp_boost,
            max_perf_pct: self.draft_max_perf_pct,
            pl1_w: self.draft_pl1_w,
            pl2_w: self.draft_pl2_w.max(self.draft_pl1_w),
            uv_core_mv: self.draft_uv_core_mv,
            uv_cache_mv: self.draft_uv_cache_mv,
            uv_igpu_mv: self.draft_uv_igpu_mv,
            gpu_core_oc_mhz: self.draft_gpu_core_mhz,
            gpu_mem_oc_mhz: self.draft_gpu_mem_mhz,
            cpu_curve: self.draft_cpu_curve.clone(),
            gpu_curve: self.draft_gpu_curve.clone(),
            hysteresis_c: Some(self.draft_hysteresis),
            poll_ms: Some(self.draft_poll_ms),
        };
        let res = self.client.save_profile(&prof);
        self.handle_result(res, format!("Saved profile \"{trimmed}\""));
    }

    fn process_tray_actions(&mut self, ctx: &egui::Context) {
        for action in self.tray_bridge.drain_actions() {
            match action {
                TrayAction::ShowWindow => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                TrayAction::SetMode(mode) => self.apply_mode(mode),
                TrayAction::TurboBoostMacro => self.activate_turbo_boost_macro(),
                TrayAction::Quit => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
    }

    fn draw_header(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            thermect_logo(ui, 28.0);
            ui.add_space(6.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = -2.0;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.label(
                        RichText::new("THERM")
                            .strong()
                            .size(19.0)
                            .color(ACCENT_RED),
                    );
                    ui.label(
                        RichText::new("ECT")
                            .strong()
                            .size(19.0)
                            .color(Color32::WHITE),
                    );
                });
                ui.label(RichText::new("THERMAL & EC • PH315-51").size(9.5).color(TEXT_SUBTLE));
            });

            ui.add_space(28.0);
            for (tab, label) in [
                (Tab::Dashboard, "Dashboard"),
                (Tab::Curves, "Fan Curves"),
                (Tab::Performance, "Performance & OC"),
            ] {
                let active = self.tab == tab;
                let btn = egui::Button::new(
                    RichText::new(label)
                        .size(13.0)
                        .strong()
                        .color(if active { Color32::WHITE } else { TEXT_MUTED }),
                )
                .fill(if active {
                    Color32::from_rgba_unmultiplied(230, 36, 41, 34)
                } else {
                    Color32::TRANSPARENT
                })
                .stroke(Stroke::new(
                    1.0,
                    if active { ACCENT_RED } else { Color32::TRANSPARENT },
                ))
                .corner_radius(CornerRadius::same(7))
                .min_size(Vec2::new(100.0, 30.0));
                if ui.add(btn).clicked() {
                    self.tab = tab;
                }
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let (col, label) = match &self.status {
                    Some(s) if s.mock => (WARN_AMBER, "MOCK MODE"),
                    Some(_) => (OK_GREEN, "CONNECTED"),
                    None => (ACCENT_RED, "OFFLINE"),
                };
                status_badge(ui, label, col);

                if let Some(s) = &self.status {
                    if s.safety_override_active {
                        ui.add_space(6.0);
                        status_badge(ui, "THERMAL 100%", ACCENT_RED);
                    }
                }
            });
        });
    }

    fn draw_connection_banner(&mut self, ui: &mut egui::Ui) {
        let Some(err) = self.last_error.clone() else {
            return;
        };
        if self.status.is_some() {
            return;
        }
        let is_perm = err.to_ascii_lowercase().contains("permission denied");
        let banner_col = if is_perm { WARN_AMBER } else { ACCENT_RED };
        egui::Frame::new()
            .fill(Color32::from_rgba_unmultiplied(
                banner_col.r(),
                banner_col.g(),
                banner_col.b(),
                24,
            ))
            .stroke(Stroke::new(1.0, banner_col))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(egui::Margin::symmetric(14, 10))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        let title = if is_perm {
                            "Socket permission denied — refresh your session group"
                        } else {
                            "Background daemon unreachable"
                        };
                        ui.label(RichText::new(title).strong().size(13.0).color(banner_col));
                        let hint = if is_perm {
                            "Log out and back in once, or run: sudo setfacl -m u:$USER:rw /run/thermect.sock"
                        } else {
                            "Ensure thermectd.service is running: sudo systemctl start thermectd.service"
                        };
                        ui.label(RichText::new(hint).size(11.5).color(TEXT_MUTED));
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add(egui::Button::new("Retry Now").min_size(Vec2::new(88.0, 28.0)))
                            .clicked()
                        {
                            self.poll_daemon();
                        }
                    });
                });
            });
        ui.add_space(10.0);
    }

    fn draw_dashboard(&mut self, ui: &mut egui::Ui) {
        self.draw_connection_banner(ui);

        let cpu_temp = self
            .telemetry
            .cpu
            .package_temp_c
            .or_else(|| self.status.as_ref().and_then(|s| s.cpu_temp_c));
        let gpu_temp = self
            .telemetry
            .gpu
            .temp_c
            .or_else(|| self.status.as_ref().and_then(|s| s.gpu_temp_c));

        let cpu_rpm = self.status.as_ref().map(|s| s.cpu_rpm).unwrap_or(0);
        let gpu_rpm = self.status.as_ref().map(|s| s.gpu_rpm).unwrap_or(0);
        let cpu_raw = self.status.as_ref().map(|s| s.cpu_raw).unwrap_or(0);
        let gpu_raw = self.status.as_ref().map(|s| s.gpu_raw).unwrap_or(0);
        let cpu_target = self.status.as_ref().map(|s| s.target_cpu_pct).unwrap_or(0);
        let gpu_target = self.status.as_ref().map(|s| s.target_gpu_pct).unwrap_or(0);
        let active_mode = self.status.as_ref().map(|s| s.mode);
        let pkg_w = self.status.as_ref().and_then(|s| s.power.pkg_power_w);
        let vcore = self.status.as_ref().and_then(|s| s.power.core_voltage_v);
        let cur_a = self.status.as_ref().and_then(|s| s.power.est_current_a);
        let freq_mhz = self.status.as_ref().and_then(|s| s.power.cpu_freq_mhz);
        let gpu_core_oc = self
            .status
            .as_ref()
            .map(|s| s.gpu_oc.core_offset_mhz)
            .unwrap_or(0);
        let gpu_mem_oc = self
            .status
            .as_ref()
            .map(|s| s.gpu_oc.mem_offset_mhz)
            .unwrap_or(0);

        // Hero Row: CPU & GPU telemetry cards with radial gauges.
        ui.columns(2, |cols| {
            card_frame().show(&mut cols[0], |ui| {
                ui.horizontal(|ui| {
                    temp_gauge(ui, cpu_temp, 30.0, 100.0, 104.0);
                    ui.add_space(10.0);
                    ui.vertical(|ui| {
                        ui.label(RichText::new("CPU").size(11.0).color(ACCENT_RED).strong());
                        ui.label(
                            RichText::new(
                                self.telemetry
                                    .cpu
                                    .model_name
                                    .as_deref()
                                    .unwrap_or("Intel Core i5-8300H"),
                            )
                                .size(15.0)
                                .strong()
                                .color(Color32::WHITE),
                        );
                        ui.add_space(6.0);
                        fan_bar(ui, "CPU Fan", cpu_rpm, cpu_raw, cpu_target, ACCENT_RED);
                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
                            if let Some(w) = pkg_w {
                                stat_pill(ui, "PKG", &format!("{w:.1} W"), Color32::WHITE);
                            }
                            if let Some(v) = vcore {
                                stat_pill(ui, "V", &format!("{v:.2}"), TEXT_MUTED);
                            }
                            if let Some(a) = cur_a {
                                stat_pill(ui, "I", &format!("{a:.1} A"), WARN_AMBER);
                            }
                            if let Some(f) = freq_mhz {
                                stat_pill(ui, "CLK", &format!("{:.1} GHz", f as f32 / 1000.0), ACCENT_CYAN);
                            }
                        });
                    });
                });

                if !self.telemetry.cpu.core_temps_c.is_empty() {
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 12.0;
                        for (label, t) in &self.telemetry.cpu.core_temps_c {
                            ui.label(
                                RichText::new(format!("{label}: {t:.0}°C"))
                                    .size(11.0)
                                    .color(TEXT_SUBTLE),
                            );
                        }
                    });
                }

                ui.add_space(8.0);
                let hist: Vec<f32> = self.cpu_temp_hist.iter().copied().collect();
                sparkline(ui, "CPU TEMPERATURE (°C)", &hist, ACCENT_RED, 30.0, 100.0);
            });

            card_frame().show(&mut cols[1], |ui| {
                ui.horizontal(|ui| {
                    temp_gauge(ui, gpu_temp, 30.0, 95.0, 104.0);
                    ui.add_space(10.0);
                    ui.vertical(|ui| {
                        ui.label(RichText::new("GPU").size(11.0).color(ACCENT_CYAN).strong());
                        ui.label(
                            RichText::new(&self.telemetry.gpu.name)
                                .size(15.0)
                                .strong()
                                .color(Color32::WHITE),
                        );
                        ui.add_space(6.0);
                        fan_bar(ui, "GPU Fan", gpu_rpm, gpu_raw, gpu_target, ACCENT_CYAN);
                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
                            if let Some(u) = self.telemetry.gpu.util_pct {
                                stat_pill(ui, "LOAD", &format!("{u}%"), Color32::WHITE);
                            }
                            if let (Some(used), Some(total)) =
                                (self.telemetry.gpu.mem_used_mb, self.telemetry.gpu.mem_total_mb)
                            {
                                stat_pill(ui, "VRAM", &format!("{used}/{total}"), TEXT_MUTED);
                            }
                            if let Some(clk) = self.telemetry.gpu.clock_mhz {
                                stat_pill(ui, "CLK", &format!("{clk} MHz"), ACCENT_CYAN);
                            }
                            let oc_label = if gpu_core_oc > 0 || gpu_mem_oc > 0 {
                                format!("+{gpu_core_oc}/+{gpu_mem_oc}")
                            } else {
                                "Stock".to_string()
                            };
                            stat_pill(ui, "OC", &oc_label, if gpu_core_oc > 0 || gpu_mem_oc > 0 { OK_GREEN } else { TEXT_MUTED });
                        });
                    });
                });

                ui.add_space(6.0);
                let nvme = self
                    .telemetry
                    .nvme_temp_c
                    .map(|t| format!("{t:.0}°C"))
                    .unwrap_or_else(|| "--".into());
                let pch = self
                    .telemetry
                    .pch_temp_c
                    .map(|t| format!("{t:.0}°C"))
                    .unwrap_or_else(|| "--".into());
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    ui.label(RichText::new(format!("NVMe SSD: {nvme}")).size(11.0).color(TEXT_SUBTLE));
                    ui.label(RichText::new(format!("Chipset PCH: {pch}")).size(11.0).color(TEXT_SUBTLE));
                });

                ui.add_space(8.0);
                let hist: Vec<f32> = self.gpu_temp_hist.iter().copied().collect();
                sparkline(ui, "GPU TEMPERATURE (°C)", &hist, ACCENT_CYAN, 30.0, 95.0);
            });
        });

        ui.add_space(12.0);

        // Middle Row: Fan Control & Turbo Boost / Power Profile
        ui.columns(2, |cols| {
            card_frame().show(&mut cols[0], |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Fan Control Mode").strong().size(15.0).color(Color32::WHITE));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if let Some(m) = active_mode {
                            status_badge(
                                ui,
                                m.label(),
                                if m == FanMode::Turbo { ACCENT_RED } else { ACCENT_CYAN },
                            );
                        }
                    });
                });
                ui.add_space(10.0);

                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                    for mode in [FanMode::Auto, FanMode::Manual, FanMode::Turbo, FanMode::Curve] {
                        let selected = active_mode == Some(mode);
                        let btn = egui::Button::new(
                            RichText::new(mode.label())
                                .strong()
                                .color(if selected { Color32::WHITE } else { TEXT_MUTED }),
                        )
                        .fill(if selected { ACCENT_RED } else { BG_INSET })
                        .stroke(Stroke::new(
                            1.0,
                            if selected { ACCENT_RED } else { BORDER },
                        ))
                        .corner_radius(CornerRadius::same(7))
                        .min_size(Vec2::new(104.0, 34.0));
                        if ui.add_enabled(self.status.is_some(), btn).clicked() {
                            self.apply_mode(mode);
                        }
                    }
                });

                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Manual Targets").size(12.5).color(TEXT_MUTED));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        for pct in [100u8, 75, 50, 25] {
                            if ui
                                .add(
                                    egui::Button::new(RichText::new(format!("{pct}%")).size(10.5))
                                        .min_size(Vec2::new(38.0, 20.0)),
                                )
                                .clicked()
                            {
                                self.manual_cpu_pct = pct;
                                self.manual_gpu_pct = pct;
                            }
                        }
                    });
                });
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("CPU").size(12.0).color(ACCENT_RED));
                    ui.add(egui::Slider::new(&mut self.manual_cpu_pct, 0..=100).suffix("%"));
                });
                ui.horizontal(|ui| {
                    ui.label(RichText::new("GPU").size(12.0).color(ACCENT_CYAN));
                    ui.add(egui::Slider::new(&mut self.manual_gpu_pct, 0..=100).suffix("%"));
                });
                ui.add_space(8.0);
                let apply_manual_btn = egui::Button::new(
                    RichText::new("Apply Manual Speeds").strong().color(Color32::WHITE),
                )
                .fill(Color32::from_rgb(38, 46, 62))
                .stroke(Stroke::new(1.0, BORDER_BRIGHT))
                .corner_radius(CornerRadius::same(7))
                .min_size(Vec2::new(170.0, 30.0));
                if ui.add_enabled(self.status.is_some(), apply_manual_btn).clicked() {
                    self.apply_manual();
                }
            });

            card_frame().show(&mut cols[1], |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Turbo Boost & Power").strong().size(15.0).color(Color32::WHITE));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let tb_btn = egui::Button::new(
                            RichText::new("⚡ TURBO BOOST").strong().color(Color32::WHITE),
                        )
                        .fill(ACCENT_RED)
                        .stroke(Stroke::new(1.0, Color32::from_rgb(255, 100, 100)))
                        .corner_radius(CornerRadius::same(7))
                        .min_size(Vec2::new(146.0, 30.0));
                        if ui.add_enabled(self.status.is_some(), tb_btn).clicked() {
                            self.activate_turbo_boost_macro();
                        }
                    });
                });
                ui.label(
                    RichText::new("One-click enables CPU Turbo, Performance profile & 100% fans.")
                        .size(11.0)
                        .color(TEXT_SUBTLE),
                );

                ui.add_space(10.0);
                ui.label(RichText::new("System Power Profile").size(12.5).color(TEXT_MUTED));
                ui.add_space(4.0);
                let current_profile = self
                    .telemetry
                    .power_profile
                    .as_deref()
                    .and_then(PowerProfile::from_label);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    for profile in [
                        PowerProfile::Battery,
                        PowerProfile::Balanced,
                        PowerProfile::Performance,
                    ] {
                        let selected = current_profile == Some(profile);
                        let btn = egui::Button::new(
                            RichText::new(profile.label())
                                .strong()
                                .color(if selected { Color32::WHITE } else { TEXT_MUTED }),
                        )
                        .fill(if selected {
                            Color32::from_rgb(38, 62, 86)
                        } else {
                            BG_INSET
                        })
                        .stroke(Stroke::new(
                            1.0,
                            if selected { ACCENT_CYAN } else { BORDER },
                        ))
                        .corner_radius(CornerRadius::same(7))
                        .min_size(Vec2::new(108.0, 32.0));
                        if ui.add(btn).clicked() {
                            match telemetry::set_power_profile(profile) {
                                Ok(label) => {
                                    self.telemetry.power_profile = Some(label.clone());
                                    self.set_toast(format!("Power profile set to {label}"), OK_GREEN);
                                }
                                Err(err) => self.set_toast(err, ACCENT_RED),
                            }
                        }
                    }
                });

                ui.add_space(14.0);
                ui.label(RichText::new("Hardware Snapshot").size(12.5).color(TEXT_MUTED));
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
                    let uv_txt = self
                        .status
                        .as_ref()
                        .map(|s| {
                            if s.power.undervolt_locked {
                                "OC-Locked".to_string()
                            } else {
                                format!("{}/{} mV", s.power.uv_core_mv, s.power.uv_cache_mv)
                            }
                        })
                        .unwrap_or_else(|| "--".into());
                    stat_pill(ui, "UNDERVOLT", &uv_txt, WARN_AMBER);
                    if let Some(s) = &self.status {
                        stat_pill(
                            ui,
                            "PL1/PL2",
                            &format!("{}/{} W", s.power.pl1_w, s.power.pl2_w),
                            Color32::WHITE,
                        );
                        stat_pill(
                            ui,
                            "TURBO",
                            if s.power.turbo_enabled { "ON" } else { "OFF" },
                            if s.power.turbo_enabled { OK_GREEN } else { TEXT_MUTED },
                        );
                    }
                });
            });
        });

        ui.add_space(12.0);

        // Bottom Row: Fan RPM sparklines
        card_frame().show(ui, |ui| {
            ui.columns(2, |cols| {
                let cpu_h: Vec<f32> = self.cpu_rpm_hist.iter().copied().collect();
                let gpu_h: Vec<f32> = self.gpu_rpm_hist.iter().copied().collect();
                sparkline(
                    &mut cols[0],
                    "CPU FAN SPEED (RPM)",
                    &cpu_h,
                    ACCENT_RED,
                    0.0,
                    MAX_RPM_SCALAR,
                );
                sparkline(
                    &mut cols[1],
                    "GPU FAN SPEED (RPM)",
                    &gpu_h,
                    ACCENT_CYAN,
                    0.0,
                    MAX_RPM_SCALAR,
                );
            });
        });
    }

    fn draw_curves(&mut self, ui: &mut egui::Ui) {
        self.draw_connection_banner(ui);

        let cpu_live = self
            .telemetry
            .cpu
            .package_temp_c
            .or_else(|| self.status.as_ref().and_then(|s| s.cpu_temp_c));
        let gpu_live = self
            .telemetry
            .gpu
            .temp_c
            .or_else(|| self.status.as_ref().and_then(|s| s.gpu_temp_c));
        let cpu_safe = self
            .status
            .as_ref()
            .map(|s| s.cpu_safety_temp_c)
            .unwrap_or(95);
        let gpu_safe = self
            .status
            .as_ref()
            .map(|s| s.gpu_safety_temp_c)
            .unwrap_or(88);

        card_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new("Interactive Fan Curves")
                            .strong()
                            .size(16.0)
                            .color(Color32::WHITE),
                    );
                    ui.label(
                        RichText::new("Drag points to tune • Click empty area to add • Right-click a point to delete")
                            .size(11.5)
                            .color(TEXT_SUBTLE),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    for (name, cpu, gpu, hyst) in [
                        (
                            "Aggressive",
                            vec![
                                CurvePoint { temp_c: 35, pct: 45 },
                                CurvePoint { temp_c: 55, pct: 70 },
                                CurvePoint { temp_c: 70, pct: 90 },
                                CurvePoint { temp_c: 80, pct: 100 },
                            ],
                            vec![
                                CurvePoint { temp_c: 35, pct: 45 },
                                CurvePoint { temp_c: 55, pct: 75 },
                                CurvePoint { temp_c: 68, pct: 92 },
                                CurvePoint { temp_c: 76, pct: 100 },
                            ],
                            2u8,
                        ),
                        ("Balanced", default_cpu_curve(), default_gpu_curve(), 3u8),
                        (
                            "Silent",
                            vec![
                                CurvePoint { temp_c: 45, pct: 18 },
                                CurvePoint { temp_c: 62, pct: 32 },
                                CurvePoint { temp_c: 76, pct: 55 },
                                CurvePoint { temp_c: 86, pct: 85 },
                                CurvePoint { temp_c: 92, pct: 100 },
                            ],
                            vec![
                                CurvePoint { temp_c: 45, pct: 18 },
                                CurvePoint { temp_c: 60, pct: 35 },
                                CurvePoint { temp_c: 74, pct: 60 },
                                CurvePoint { temp_c: 82, pct: 90 },
                                CurvePoint { temp_c: 86, pct: 100 },
                            ],
                            5u8,
                        ),
                    ] {
                        if ui
                            .add(egui::Button::new(name).corner_radius(CornerRadius::same(6)))
                            .clicked()
                        {
                            self.apply_curve_preset(name, cpu, gpu, hyst);
                        }
                    }
                    ui.label(RichText::new("Presets:").size(11.5).color(TEXT_MUTED));
                });
            });
            ui.add_space(12.0);

            ui.columns(2, |cols| {
                if curve_editor(
                    &mut cols[0],
                    "cpu_curve",
                    "CPU Fan Curve",
                    ACCENT_RED,
                    &mut self.draft_cpu_curve,
                    cpu_live,
                    cpu_safe,
                    &mut self.cpu_drag_idx,
                ) {
                    self.curves_dirty = true;
                }
                if curve_editor(
                    &mut cols[1],
                    "gpu_curve",
                    "GPU Fan Curve",
                    ACCENT_CYAN,
                    &mut self.draft_gpu_curve,
                    gpu_live,
                    gpu_safe,
                    &mut self.gpu_drag_idx,
                ) {
                    self.curves_dirty = true;
                }
            });

            ui.add_space(14.0);
            egui::Frame::new()
                .fill(BG_INSET)
                .stroke(Stroke::new(1.0, BORDER))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(egui::Margin::symmetric(12, 10))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Hysteresis").size(12.5).color(TEXT_MUTED));
                        if ui
                            .add(egui::Slider::new(&mut self.draft_hysteresis, 0..=15).suffix(" °C"))
                            .changed()
                        {
                            self.curves_dirty = true;
                        }
                        ui.add_space(18.0);
                        ui.label(RichText::new("Poll Interval").size(12.5).color(TEXT_MUTED));
                        if ui
                            .add(egui::Slider::new(&mut self.draft_poll_ms, 250..=5000).suffix(" ms"))
                            .changed()
                        {
                            self.curves_dirty = true;
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let apply_btn = egui::Button::new(
                                RichText::new("Apply & Enable Curve")
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(ACCENT_RED)
                            .corner_radius(CornerRadius::same(7))
                            .min_size(Vec2::new(186.0, 32.0));
                            if ui.add_enabled(self.status.is_some(), apply_btn).clicked() {
                                self.apply_curves();
                            }
                            if ui
                                .add(
                                    egui::Button::new("Reset")
                                        .corner_radius(CornerRadius::same(7))
                                        .min_size(Vec2::new(72.0, 32.0)),
                                )
                                .clicked()
                            {
                                self.draft_cpu_curve = default_cpu_curve();
                                self.draft_gpu_curve = default_gpu_curve();
                                self.draft_hysteresis = 3;
                                self.draft_poll_ms = 1000;
                                self.curves_dirty = true;
                            }
                            if self.curves_dirty {
                                status_badge(ui, "UNSAVED", WARN_AMBER);
                            }
                        });
                    });
                });
        });
    }

    fn draw_performance(&mut self, ui: &mut egui::Ui) {
        self.draw_connection_banner(ui);

        let connected = self.status.is_some();
        let nvml_avail = self.status.as_ref().map(|s| s.gpu_oc.available).unwrap_or(false);
        let uv_locked = self
            .status
            .as_ref()
            .map(|s| s.power.undervolt_locked)
            .unwrap_or(true);
        let core_max_hw = self
            .status
            .as_ref()
            .map(|s| s.gpu_oc.core_max_mhz)
            .unwrap_or(250);
        let mem_max_hw = self
            .status
            .as_ref()
            .map(|s| s.gpu_oc.mem_max_mhz)
            .unwrap_or(600);

        ui.columns(2, |cols| {
            // Card 1: Turbo Boost & RAPL Power Limits
            card_frame().show(&mut cols[0], |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("CPU Turbo Boost & RAPL")
                            .strong()
                            .size(15.0)
                            .color(Color32::WHITE),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let macro_btn = egui::Button::new(
                            RichText::new("⚡ Turbo Boost")
                                .strong()
                                .color(Color32::WHITE),
                        )
                        .fill(ACCENT_RED)
                        .corner_radius(CornerRadius::same(7));
                        if ui.add_enabled(connected, macro_btn).clicked() {
                            self.activate_turbo_boost_macro();
                        }
                    });
                });
                ui.add_space(6.0);

                ui.checkbox(&mut self.draft_turbo_enabled, "Enable Intel Turbo Boost (up to 4.0 GHz)");
                ui.checkbox(&mut self.draft_hwp_boost, "HWP Dynamic Boost");
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Max Perf").size(12.0).color(TEXT_MUTED));
                    ui.add(egui::Slider::new(&mut self.draft_max_perf_pct, 20..=100).suffix("%"));
                });
                ui.add_space(4.0);
                if ui
                    .add_enabled(
                        connected,
                        egui::Button::new("Apply Turbo Settings")
                            .corner_radius(CornerRadius::same(6)),
                    )
                    .clicked()
                {
                    let res = self.client.set_turbo(
                        self.draft_turbo_enabled,
                        self.draft_hwp_boost,
                        self.draft_max_perf_pct,
                    );
                    self.handle_result(res, "CPU Turbo Boost settings updated");
                }

                ui.add_space(6.0);
                ui.separator();
                ui.add_space(4.0);
                ui.label(
                    RichText::new("Package Power Limits (RAPL)")
                        .size(12.5)
                        .color(TEXT_MUTED),
                );
                ui.horizontal(|ui| {
                    ui.label("PL1 Sustained:");
                    ui.add(egui::Slider::new(&mut self.draft_pl1_w, 15..=65).suffix(" W"));
                });
                ui.horizontal(|ui| {
                    ui.label("PL2 Short Burst:");
                    ui.add(egui::Slider::new(&mut self.draft_pl2_w, 20..=75).suffix(" W"));
                });
                if ui
                    .add_enabled(
                        connected,
                        egui::Button::new("Apply Power Limits").corner_radius(CornerRadius::same(6)),
                    )
                    .clicked()
                {
                    let pl2 = self.draft_pl2_w.max(self.draft_pl1_w);
                    let res = self.client.set_rapl(self.draft_pl1_w, pl2);
                    self.handle_result(res, format!("RAPL limits set to {}/{} W", self.draft_pl1_w, pl2));
                }

                ui.add_space(8.0);
                let p_hist: Vec<f32> = self.power_hist.iter().copied().collect();
                sparkline(ui, "CPU PACKAGE POWER (W)", &p_hist, WARN_AMBER, 0.0, 65.0);
            });

            // Card 2: GPU Overclocking (Direct NVML)
            card_frame().show(&mut cols[1], |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("GPU Overclocking")
                            .strong()
                            .size(15.0)
                            .color(Color32::WHITE),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        status_badge(
                            ui,
                            if nvml_avail { "NVML LIVE" } else { "UNAVAILABLE" },
                            if nvml_avail { OK_GREEN } else { WARN_AMBER },
                        );
                    });
                });
                ui.label(
                    RichText::new("Wayland-native GTX 1050 Ti Mobile offsets • Auto-resets to 0 MHz on exit")
                        .size(11.0)
                        .color(TEXT_SUBTLE),
                );
                ui.add_space(10.0);

                let core_cap = if self.allow_extended_oc {
                    core_max_hw.min(300)
                } else {
                    core_max_hw.min(250)
                };
                let mem_cap = if self.allow_extended_oc {
                    mem_max_hw.min(800)
                } else {
                    mem_max_hw.min(600)
                };

                if connected {
                    self.draft_gpu_core_mhz = self.draft_gpu_core_mhz.clamp(0, core_cap.max(0));
                    self.draft_gpu_mem_mhz = self.draft_gpu_mem_mhz.clamp(0, mem_cap.max(0));
                }

                ui.horizontal(|ui| {
                    ui.label("Core Offset:");
                    ui.add(
                        egui::Slider::new(&mut self.draft_gpu_core_mhz, 0..=core_cap)
                            .prefix("+")
                            .suffix(" MHz"),
                    );
                });
                ui.horizontal(|ui| {
                    ui.label("Memory Offset:");
                    ui.add(
                        egui::Slider::new(&mut self.draft_gpu_mem_mhz, 0..=mem_cap)
                            .prefix("+")
                            .suffix(" MHz"),
                    );
                });
                ui.checkbox(&mut self.allow_extended_oc, "Unlock extended range (+300 / +800 MHz)");

                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    for (label, c, m) in [
                        ("Stock (0/0)", 0, 0),
                        ("Balanced (+75/+200)", 75, 200),
                        ("Turbo (+120/+350)", 120, 350),
                    ] {
                        if ui
                            .add(egui::Button::new(label).corner_radius(CornerRadius::same(6)))
                            .clicked()
                        {
                            self.draft_gpu_core_mhz = c.min(core_cap);
                            self.draft_gpu_mem_mhz = m.min(mem_cap);
                        }
                    }
                });

                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    let btn = egui::Button::new(
                        RichText::new("Apply GPU OC").strong().color(Color32::BLACK),
                    )
                    .fill(ACCENT_CYAN)
                    .corner_radius(CornerRadius::same(7))
                    .min_size(Vec2::new(138.0, 32.0));
                    if ui.add_enabled(connected && nvml_avail, btn).clicked() {
                        let res = self
                            .client
                            .set_gpu_oc(self.draft_gpu_core_mhz, self.draft_gpu_mem_mhz);
                        self.handle_result(
                            res,
                            format!(
                                "GPU OC applied: +{} MHz core / +{} MHz mem",
                                self.draft_gpu_core_mhz, self.draft_gpu_mem_mhz
                            ),
                        );
                    }
                    if ui
                        .add_enabled(
                            connected && nvml_avail,
                            egui::Button::new("Reset Stock")
                                .corner_radius(CornerRadius::same(7))
                                .min_size(Vec2::new(100.0, 32.0)),
                        )
                        .clicked()
                    {
                        self.draft_gpu_core_mhz = 0;
                        self.draft_gpu_mem_mhz = 0;
                        let res = self.client.set_gpu_oc(0, 0);
                        self.handle_result(res, "GPU clocks reset to stock");
                    }
                });

                if let Some(s) = &self.status {
                    ui.add_space(12.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
                        stat_pill(
                            ui,
                            "GFX CLK",
                            &s.gpu_oc
                                .graphics_clock_mhz
                                .map(|c| format!("{c} MHz"))
                                .unwrap_or_else(|| "--".into()),
                            ACCENT_CYAN,
                        );
                        stat_pill(
                            ui,
                            "MEM CLK",
                            &s.gpu_oc
                                .mem_clock_mhz
                                .map(|c| format!("{c} MHz"))
                                .unwrap_or_else(|| "--".into()),
                            TEXT_MUTED,
                        );
                        stat_pill(
                            ui,
                            "ACTIVE",
                            &format!("+{}/+{}", s.gpu_oc.core_offset_mhz, s.gpu_oc.mem_offset_mhz),
                            if s.gpu_oc.core_offset_mhz > 0 || s.gpu_oc.mem_offset_mhz > 0 {
                                OK_GREEN
                            } else {
                                TEXT_MUTED
                            },
                        );
                    });
                }
            });
        });

        ui.add_space(12.0);

        // Row 2: Intelligent Undervolting & Auto-Analysis
        card_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Intelligent Undervolting & Power/Current Analysis")
                        .strong()
                        .size(15.0)
                        .color(Color32::WHITE),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    status_badge(
                        ui,
                        if uv_locked {
                            "MSR 0x150 LOCKED"
                        } else {
                            "MSR 0x150 UNLOCKED"
                        },
                        if uv_locked { WARN_AMBER } else { OK_GREEN },
                    );
                });
            });
            ui.add_space(8.0);

            if let Some(s) = &self.status {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
                    stat_pill(
                        ui,
                        "PACKAGE",
                        &s.power.pkg_power_w.map(|v| format!("{v:.1} W")).unwrap_or_else(|| "--".into()),
                        Color32::WHITE,
                    );
                    stat_pill(
                        ui,
                        "CORE",
                        &s.power.core_power_w.map(|v| format!("{v:.1} W")).unwrap_or_else(|| "--".into()),
                        TEXT_MUTED,
                    );
                    stat_pill(
                        ui,
                        "VOLTAGE",
                        &s.power.core_voltage_v.map(|v| format!("{v:.3} V")).unwrap_or_else(|| "--".into()),
                        ACCENT_CYAN,
                    );
                    stat_pill(
                        ui,
                        "EST CURRENT",
                        &s.power.est_current_a.map(|v| format!("{v:.1} A")).unwrap_or_else(|| "--".into()),
                        WARN_AMBER,
                    );
                    stat_pill(
                        ui,
                        "CLOCK",
                        &s.power.cpu_freq_mhz.map(|v| format!("{v} MHz")).unwrap_or_else(|| "--".into()),
                        OK_GREEN,
                    );
                });
            }

            if uv_locked {
                ui.add_space(8.0);
                egui::Frame::new()
                    .fill(Color32::from_rgba_unmultiplied(245, 172, 46, 20))
                    .stroke(Stroke::new(1.0, Color32::from_rgba_unmultiplied(245, 172, 46, 100)))
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(egui::Margin::symmetric(10, 7))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new("Acer BIOS/Plundervolt microcode write-locks MSR 0x150 on this machine. Auto-analysis, RAPL PL1/PL2 tuning, Turbo Boost, fan curves, and NVML GPU OC all remain fully active.")
                                .size(11.5)
                                .color(WARN_AMBER),
                        );
                    });
            }

            ui.add_space(10.0);
            ui.columns(2, |cols| {
                cols[0].add_enabled_ui(!uv_locked, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("CPU Core:");
                        ui.add(egui::Slider::new(&mut self.draft_uv_core_mv, -160..=0).suffix(" mV"));
                    });
                    ui.horizontal(|ui| {
                        ui.label("CPU Cache:");
                        ui.add(egui::Slider::new(&mut self.draft_uv_cache_mv, -160..=0).suffix(" mV"));
                    });
                    ui.horizontal(|ui| {
                        ui.label("Intel iGPU:");
                        ui.add(egui::Slider::new(&mut self.draft_uv_igpu_mv, -160..=0).suffix(" mV"));
                    });

                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        for (label, c, ca, ig) in [
                            ("Stock", 0, 0, 0),
                            ("Mild -50", -50, -50, -25),
                            ("Balanced -80", -80, -80, -40),
                            ("Cool -110", -110, -110, -50),
                        ] {
                            if ui.add(egui::Button::new(label).corner_radius(CornerRadius::same(6))).clicked() {
                                self.draft_uv_core_mv = c;
                                self.draft_uv_cache_mv = ca;
                                self.draft_uv_igpu_mv = ig;
                            }
                        }
                    });
                    ui.add_space(8.0);
                    if ui
                        .add_enabled(
                            connected && !uv_locked,
                            egui::Button::new("Apply Undervolt")
                                .corner_radius(CornerRadius::same(7))
                                .min_size(Vec2::new(140.0, 30.0)),
                        )
                        .clicked()
                    {
                        let res = self.client.set_undervolt(
                            self.draft_uv_core_mv,
                            self.draft_uv_cache_mv,
                            self.draft_uv_igpu_mv,
                        );
                        self.handle_result(
                            res,
                            format!(
                                "Undervolt applied ({} / {} / {} mV)",
                                self.draft_uv_core_mv, self.draft_uv_cache_mv, self.draft_uv_igpu_mv
                            ),
                        );
                    }
                });

                cols[1].vertical(|ui| {
                    if self.analyzer.is_running() {
                        ui.label(
                            RichText::new("Sampling power, voltage, current & thermals...")
                                .strong()
                                .color(WARN_AMBER),
                        );
                        ui.add_space(4.0);
                        ui.add(
                            egui::ProgressBar::new(self.analyzer.progress())
                                .fill(ACCENT_CYAN)
                                .desired_height(10.0)
                                .corner_radius(CornerRadius::same(5))
                                .show_percentage(),
                        );
                    } else {
                        let analyze_btn = egui::Button::new(
                            RichText::new("🔍 Run 6s Auto-Analysis")
                                .strong()
                                .color(Color32::WHITE),
                        )
                        .fill(Color32::from_rgb(38, 62, 86))
                        .stroke(Stroke::new(1.0, ACCENT_CYAN))
                        .corner_radius(CornerRadius::same(7))
                        .min_size(Vec2::new(210.0, 32.0));
                        if ui.add_enabled(connected, analyze_btn).clicked() {
                            self.analyzer.start();
                            self.set_toast(
                                "Sampling power, current & thermals for 6 seconds...",
                                ACCENT_CYAN,
                            );
                        }
                    }

                    if let Some(rep) = self.analyzer.last_report.clone() {
                        ui.add_space(8.0);
                        egui::Frame::new()
                            .fill(BG_INSET)
                            .stroke(Stroke::new(1.0, BORDER))
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(egui::Margin::same(10))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    status_badge(ui, &rep.classification, OK_GREEN);
                                    ui.label(
                                        RichText::new(format!("{} samples", rep.samples_count))
                                            .size(11.0)
                                            .color(TEXT_SUBTLE),
                                    );
                                });
                                ui.add_space(4.0);
                                ui.label(RichText::new(&rep.summary).size(11.5).color(TEXT_MUTED));
                                ui.add_space(4.0);
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
                                    stat_pill(ui, "AVG/PEAK", &format!("{:.1}/{:.1} W", rep.avg_pkg_w, rep.peak_pkg_w), Color32::WHITE);
                                    stat_pill(ui, "PL1", &format!("{} W", rep.pl1_w), TEXT_MUTED);
                                    stat_pill(ui, "VCORE", &format!("{:.3} V", rep.avg_voltage_v), ACCENT_CYAN);
                                    stat_pill(ui, "I AVG/PK", &format!("{:.1}/{:.1} A", rep.avg_current_a, rep.peak_current_a), WARN_AMBER);
                                    stat_pill(ui, "PEAK T", &format!("{:.0}°/{:.0}°", rep.peak_cpu_temp_c, rep.peak_gpu_temp_c), ACCENT_RED);
                                });
                                ui.add_space(6.0);
                                if ui
                                    .add_enabled(
                                        connected,
                                        egui::Button::new(
                                            RichText::new("Apply Recommended Settings")
                                                .strong()
                                                .color(Color32::WHITE),
                                        )
                                        .fill(ACCENT_RED)
                                        .corner_radius(CornerRadius::same(6)),
                                    )
                                    .clicked()
                                {
                                    self.draft_turbo_enabled = rep.rec_turbo;
                                    self.draft_pl1_w = rep.rec_pl1_w;
                                    self.draft_pl2_w = rep.rec_pl2_w;
                                    self.draft_gpu_core_mhz = rep.rec_gpu_core_mhz;
                                    self.draft_gpu_mem_mhz = rep.rec_gpu_mem_mhz;
                                    self.draft_uv_core_mv = rep.rec_core_mv;
                                    self.draft_uv_cache_mv = rep.rec_cache_mv;
                                    self.draft_uv_igpu_mv = rep.rec_igpu_mv;
                                    self.profile_name_input = rep.suggested_profile_name.clone();

                                    let mut issues = Vec::new();
                                    if let Err(err) = self.client.set_turbo(rep.rec_turbo, true, 100) {
                                        issues.push(err);
                                    }
                                    if let Err(err) = self.client.set_rapl(rep.rec_pl1_w, rep.rec_pl2_w) {
                                        issues.push(err);
                                    }
                                    if !rep.undervolt_locked {
                                        if let Err(err) = self.client.set_undervolt(
                                            rep.rec_core_mv,
                                            rep.rec_cache_mv,
                                            rep.rec_igpu_mv,
                                        ) {
                                            issues.push(err);
                                        }
                                    }
                                    if nvml_avail {
                                        if let Err(err) = self
                                            .client
                                            .set_gpu_oc(rep.rec_gpu_core_mhz, rep.rec_gpu_mem_mhz)
                                        {
                                            issues.push(err);
                                        }
                                    }
                                    self.perf_synced = false;
                                    let res = self.client.set_mode(rep.rec_fan_mode);
                                    if issues.is_empty() {
                                        self.handle_result(
                                            res,
                                            format!("Applied recommended \"{}\" tuning", rep.suggested_profile_name),
                                        );
                                    } else {
                                        match res {
                                            Ok(status) => {
                                                self.ingest_status(status);
                                                self.set_toast(
                                                    format!(
                                                        "Recommended \"{}\" partially applied ({})",
                                                        rep.suggested_profile_name,
                                                        issues.join("; ")
                                                    ),
                                                    WARN_AMBER,
                                                );
                                            }
                                            Err(err) => {
                                                self.last_error = Some(err.clone());
                                                self.set_toast(err, ACCENT_RED);
                                            }
                                        }
                                    }
                                }
                            });
                    }
                });
            });
        });

        ui.add_space(12.0);

        // Row 3: Saved Profiles Manager
        card_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Saved Performance Profiles")
                        .strong()
                        .size(15.0)
                        .color(Color32::WHITE),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add_enabled(
                            connected,
                            egui::Button::new(
                                RichText::new("Reset All to Stock").color(WARN_AMBER),
                            )
                            .corner_radius(CornerRadius::same(6)),
                        )
                        .clicked()
                    {
                        self.perf_synced = false;
                        let res = self.client.reset_all();
                        self.handle_result(res, "Reset fans, GPU OC, undervolt, and Turbo to stock");
                    }
                });
            });
            ui.add_space(8.0);

            ui.horizontal(|ui| {
                ui.label(RichText::new("Name:").size(12.5).color(TEXT_MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut self.profile_name_input)
                        .hint_text("e.g. Gaming Turbo")
                        .desired_width(220.0),
                );
                if ui
                    .add_enabled(
                        connected,
                        egui::Button::new(
                            RichText::new("Save Current Profile")
                                .strong()
                                .color(Color32::WHITE),
                        )
                        .fill(Color32::from_rgb(38, 46, 62))
                        .stroke(Stroke::new(1.0, BORDER_BRIGHT))
                        .corner_radius(CornerRadius::same(6)),
                    )
                    .clicked()
                {
                    let name = self.profile_name_input.clone();
                    self.save_current_profile(name);
                }
            });

            ui.add_space(10.0);
            let profiles = self
                .status
                .as_ref()
                .map(|s| s.profiles.clone())
                .unwrap_or_default();

            if profiles.is_empty() {
                egui::Frame::new()
                    .fill(BG_INSET)
                    .stroke(Stroke::new(1.0, BORDER))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(egui::Margin::same(14))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new("No saved profiles yet — tune your settings or run Auto-Analysis, then save a profile for instant switching.")
                                .size(12.0)
                                .color(TEXT_SUBTLE),
                        );
                    });
            } else {
                for p in profiles {
                    egui::Frame::new()
                        .fill(BG_INSET)
                        .stroke(Stroke::new(1.0, BORDER))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(egui::Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(&p.name).strong().size(13.5).color(Color32::WHITE));
                                ui.add_space(6.0);
                                stat_pill(ui, "FAN", p.mode.label(), ACCENT_CYAN);
                                stat_pill(ui, "PL", &format!("{}/{}W", p.pl1_w, p.pl2_w), TEXT_MUTED);
                                stat_pill(
                                    ui,
                                    "OC",
                                    &format!("+{}/+{}", p.gpu_core_oc_mhz, p.gpu_mem_oc_mhz),
                                    if p.gpu_core_oc_mhz > 0 || p.gpu_mem_oc_mhz > 0 {
                                        OK_GREEN
                                    } else {
                                        TEXT_MUTED
                                    },
                                );
                                stat_pill(
                                    ui,
                                    "UV",
                                    &format!("{}/{}", p.uv_core_mv, p.uv_cache_mv),
                                    WARN_AMBER,
                                );

                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if ui
                                        .add(egui::Button::new("Delete").corner_radius(CornerRadius::same(6)))
                                        .clicked()
                                    {
                                        let res = self.client.delete_profile(&p.name);
                                        self.handle_result(res, format!("Deleted profile \"{}\"", p.name));
                                    }
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new("Apply").strong().color(Color32::WHITE),
                                            )
                                            .fill(ACCENT_RED)
                                            .corner_radius(CornerRadius::same(6)),
                                        )
                                        .clicked()
                                    {
                                        self.perf_synced = false;
                                        let res = self.client.apply_profile(&p.name);
                                        self.handle_result(res, format!("Applied profile \"{}\"", p.name));
                                    }
                                });
                            });
                        });
                    ui.add_space(6.0);
                }
            }
        });
    }
}

impl eframe::App for ThermectApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.process_tray_actions(ctx);
        self.drain_poll_events();
        self.analyzing_flag
            .store(self.analyzer.is_running(), Ordering::Relaxed);

        egui::TopBottomPanel::top("header")
            .frame(
                egui::Frame::new()
                    .fill(BG_SURFACE)
                    .inner_margin(egui::Margin::symmetric(18, 12))
                    .stroke(Stroke::new(1.0, BORDER)),
            )
            .show(ctx, |ui| {
                self.draw_header(ui);
            });

        egui::TopBottomPanel::bottom("footer")
            .frame(
                egui::Frame::new()
                    .fill(BG_SURFACE)
                    .inner_margin(egui::Margin::symmetric(18, 7))
                    .stroke(Stroke::new(1.0, BORDER)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if let Some((msg, color, at)) = &self.toast {
                        if at.elapsed() < Duration::from_secs(4) {
                            ui.label(RichText::new(msg).size(12.0).color(*color));
                        } else {
                            self.toast = None;
                        }
                    } else if let Some(err) = &self.last_error {
                        ui.label(RichText::new(err).size(12.0).color(WARN_AMBER));
                    } else {
                        let ver = self
                            .status
                            .as_ref()
                            .map(|s| format!(" • daemon v{}", s.version))
                            .unwrap_or_default();
                        ui.label(
                            RichText::new(format!(
                                "{}{ver} • Fan curves & limits stay active in background after closing",
                                self.client.socket_path().display()
                            ))
                            .size(11.0)
                            .color(TEXT_SUBTLE),
                        );
                    }
                });
            });

        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(BG_DEEP)
                    .inner_margin(egui::Margin::same(16)),
            )
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| match self.tab {
                    Tab::Dashboard => self.draw_dashboard(ui),
                    Tab::Curves => self.draw_curves(ui),
                    Tab::Performance => self.draw_performance(ui),
                });
            });

        ctx.request_repaint_after(Duration::from_secs(1));
    }
}

fn card_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(BG_CARD)
        .corner_radius(CornerRadius::same(12))
        .stroke(Stroke::new(1.0, BORDER))
        .inner_margin(egui::Margin::same(16))
}

fn fan_bar(ui: &mut egui::Ui, label: &str, rpm: u16, raw: u16, target_pct: u8, color: Color32) {
    let frac = ((rpm as f32) / MAX_RPM_SCALAR).clamp(0.0, 1.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).size(12.0).color(TEXT_MUTED));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let suffix = if target_pct > 0 {
                format!("•  {target_pct}%")
            } else {
                "•  AUTO".to_string()
            };
            ui.label(RichText::new(suffix).size(11.0).color(TEXT_SUBTLE));
            ui.label(RichText::new(format!("{rpm} RPM")).size(12.5).strong().color(Color32::WHITE))
                .on_hover_text(format!("Raw EC scalar: {raw} (0–6122)"));
        });
    });
    let bar = egui::ProgressBar::new(frac)
        .fill(color)
        .desired_height(8.0)
        .corner_radius(CornerRadius::same(4));
    ui.add(bar);
}

fn push_history(hist: &mut VecDeque<f32>, value: f32) {
    if hist.len() >= HISTORY_CAP {
        hist.pop_front();
    }
    hist.push_back(value);
}

fn default_cpu_curve() -> Vec<CurvePoint> {
    vec![
        CurvePoint { temp_c: 40, pct: 25 },
        CurvePoint { temp_c: 55, pct: 40 },
        CurvePoint { temp_c: 70, pct: 65 },
        CurvePoint { temp_c: 80, pct: 85 },
        CurvePoint { temp_c: 88, pct: 100 },
    ]
}

fn default_gpu_curve() -> Vec<CurvePoint> {
    vec![
        CurvePoint { temp_c: 40, pct: 25 },
        CurvePoint { temp_c: 55, pct: 45 },
        CurvePoint { temp_c: 68, pct: 70 },
        CurvePoint { temp_c: 78, pct: 90 },
        CurvePoint { temp_c: 84, pct: 100 },
    ]
}

fn apply_thermect_theme(ctx: &egui::Context) {
    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = Vec2::new(8.0, 6.0);
    style.spacing.button_padding = Vec2::new(10.0, 5.0);
    style.spacing.slider_width = 165.0;

    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = BG_DEEP;
    visuals.window_fill = BG_CARD;
    visuals.extreme_bg_color = BG_INSET;
    visuals.override_text_color = Some(Color32::from_rgb(228, 234, 244));
    visuals.widgets.inactive.bg_fill = BG_INSET;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(6);
    visuals.widgets.hovered.bg_fill = Color32::from_rgb(33, 40, 54);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, ACCENT_RED);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(6);
    visuals.widgets.active.bg_fill = Color32::from_rgb(44, 52, 68);
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, ACCENT_RED);
    visuals.selection.bg_fill = ACCENT_RED;
    visuals.selection.stroke = Stroke::new(1.0, Color32::WHITE);
    style.visuals = visuals;
    ctx.set_style(style);
}

fn main() -> eframe::Result<()> {
    let socket_path = std::env::args()
        .skip_while(|a| a != "--socket")
        .nth(1)
        .unwrap_or_else(|| DEFAULT_SOCKET_PATH.to_string());

    // On Pop!_OS COSMIC, eframe/winit 0.30's XWayland backend provides reliable
    // native titlebar Minimize/Maximize/Close handling. Respect explicit overrides.
    if std::env::var_os("WINIT_UNIX_BACKEND").is_none()
        && std::env::var_os("DISPLAY").is_some()
        && std::env::var("XDG_CURRENT_DESKTOP")
            .map(|d| d.to_ascii_uppercase().contains("COSMIC"))
            .unwrap_or(false)
    {
        std::env::remove_var("WAYLAND_DISPLAY");
    }

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_app_id("thermect")
            .with_title("thermect — PH315-51")
            .with_icon(Arc::new(widgets::build_window_icon()))
            .with_inner_size([1120.0, 760.0])
            .with_min_inner_size([900.0, 620.0])
            .with_decorations(true)
            .with_resizable(true),
        ..Default::default()
    };

    eframe::run_native(
        "thermect",
        options,
        Box::new(move |cc| Ok(Box::new(ThermectApp::new(cc, socket_path)))),
    )
}
