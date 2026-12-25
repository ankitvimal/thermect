use crate::ipc::FanMode;
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone)]
pub enum TrayAction {
    ShowWindow,
    SetMode(FanMode),
    TurboBoostMacro,
    Quit,
}

#[derive(Debug, Clone, Default)]
pub struct TraySnapshot {
    pub connected: bool,
    pub mode: Option<FanMode>,
    pub cpu_temp_c: Option<f32>,
    pub gpu_temp_c: Option<f32>,
    pub cpu_rpm: u16,
    pub gpu_rpm: u16,
}

#[derive(Clone)]
pub struct TrayBridge {
    pub snapshot: Arc<Mutex<TraySnapshot>>,
    pub actions: Arc<Mutex<Vec<TrayAction>>>,
}

impl TrayBridge {
    pub fn new() -> Self {
        Self {
            snapshot: Arc::new(Mutex::new(TraySnapshot::default())),
            actions: Arc::new(Mutex::new(Vec::new())),
        }
    }

    pub fn update(&self, snap: TraySnapshot) {
        if let Ok(mut guard) = self.snapshot.lock() {
            *guard = snap;
        }
    }

    pub fn drain_actions(&self) -> Vec<TrayAction> {
        if let Ok(mut guard) = self.actions.lock() {
            std::mem::take(&mut *guard)
        } else {
            Vec::new()
        }
    }

    fn push_action(&self, action: TrayAction) {
        if let Ok(mut guard) = self.actions.lock() {
            guard.push(action);
        }
    }
}

pub struct ThermectTray {
    bridge: TrayBridge,
    ctx: egui::Context,
}

impl ThermectTray {
    pub fn spawn(bridge: TrayBridge, ctx: egui::Context) -> Option<ksni::Handle<Self>> {
        let service = ksni::TrayService::new(Self { bridge, ctx });
        let handle = service.handle();
        service.spawn();
        Some(handle)
    }
}

impl ksni::Tray for ThermectTray {
    fn id(&self) -> String {
        "thermect".into()
    }

    fn icon_name(&self) -> String {
        "thermect".into()
    }

    fn title(&self) -> String {
        let snap = self.bridge.snapshot.lock().ok();
        match snap.as_deref() {
            Some(s) => {
                let cpu = s
                    .cpu_temp_c
                    .map(|t| format!("{t:.0}°C"))
                    .unwrap_or_else(|| "--°C".into());
                let gpu = s
                    .gpu_temp_c
                    .map(|t| format!("{t:.0}°C"))
                    .unwrap_or_else(|| "--°C".into());
                format!("thermect • CPU {cpu} / GPU {gpu}")
            }
            None => "thermect".into(),
        }
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        let title = self.title();
        let description = match self.bridge.snapshot.lock().ok().as_deref() {
            Some(s) if s.connected => format!(
                "Mode: {}\nCPU: {} RPM • GPU: {} RPM",
                s.mode.map(FanMode::label).unwrap_or("Unknown"),
                s.cpu_rpm,
                s.gpu_rpm
            ),
            _ => "Daemon disconnected (/run/thermect.sock)".into(),
        };
        ksni::ToolTip {
            title,
            description,
            icon_name: String::new(),
            icon_pixmap: Vec::new(),
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        self.bridge.push_action(TrayAction::ShowWindow);
        self.ctx.request_repaint();
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::*;
        let (mode, summary) = match self.bridge.snapshot.lock().ok().as_deref() {
            Some(s) => {
                let cpu = s
                    .cpu_temp_c
                    .map(|t| format!("{t:.0}°C"))
                    .unwrap_or_else(|| "--".into());
                let gpu = s
                    .gpu_temp_c
                    .map(|t| format!("{t:.0}°C"))
                    .unwrap_or_else(|| "--".into());
                let text = if s.connected {
                    format!("CPU {cpu} ({} RPM)  |  GPU {gpu} ({} RPM)", s.cpu_rpm, s.gpu_rpm)
                } else {
                    "Daemon disconnected".to_string()
                };
                (s.mode, text)
            }
            None => (None, "thermect".to_string()),
        };

        vec![
            StandardItem {
                label: summary,
                enabled: false,
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: "Open Dashboard".into(),
                activate: Box::new(|this: &mut Self| {
                    this.bridge.push_action(TrayAction::ShowWindow);
                    this.ctx.request_repaint();
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Turbo Boost (Max Perf)".into(),
                activate: Box::new(|this: &mut Self| {
                    this.bridge.push_action(TrayAction::TurboBoostMacro);
                    this.ctx.request_repaint();
                }),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            CheckmarkItem {
                label: "BIOS Auto".into(),
                checked: mode == Some(FanMode::Auto),
                activate: Box::new(|this: &mut Self| {
                    this.bridge.push_action(TrayAction::SetMode(FanMode::Auto));
                    this.ctx.request_repaint();
                }),
                ..Default::default()
            }
            .into(),
            CheckmarkItem {
                label: "Turbo Fans (100%)".into(),
                checked: mode == Some(FanMode::Turbo),
                activate: Box::new(|this: &mut Self| {
                    this.bridge.push_action(TrayAction::SetMode(FanMode::Turbo));
                    this.ctx.request_repaint();
                }),
                ..Default::default()
            }
            .into(),
            CheckmarkItem {
                label: "Custom Curve".into(),
                checked: mode == Some(FanMode::Curve),
                activate: Box::new(|this: &mut Self| {
                    this.bridge.push_action(TrayAction::SetMode(FanMode::Curve));
                    this.ctx.request_repaint();
                }),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: "Quit".into(),
                activate: Box::new(|this: &mut Self| {
                    this.bridge.push_action(TrayAction::Quit);
                    this.ctx.request_repaint();
                }),
                ..Default::default()
            }
            .into(),
        ]
    }
}
