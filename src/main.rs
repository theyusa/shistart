#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod adb;
mod i18n;
mod plugins;
mod shizuku;
mod wifi;

use std::net::{IpAddr, SocketAddr};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use eframe::egui::{
    self, Color32, ColorImage, CornerRadius, FontId, Frame, Margin, RichText, Stroke, TextStyle,
    TextureHandle, TextureOptions, Vec2,
};

use adb::{AdbBackend, DeviceEntry, DeviceHandle, DeviceKind};
use i18n::Lang;
use plugins::{DetectedPlugin, PluginSpec, SUPPORTED_PLUGINS};
use shizuku::Method;
use wifi::{DiscoveredEndpoint, MdnsUpdate, QrSession};

const LOGO_PNG: &[u8] = include_bytes!("../assets/logo.png");

// ───────────────────────── Material 3 Expressive Palette ─────────────────────────

mod m3 {
    use eframe::egui::Color32;

    pub const BG_DIM: Color32 = Color32::from_rgb(14, 16, 23);
    pub const SURFACE_LOW: Color32 = Color32::from_rgb(20, 23, 34);
    pub const SURFACE_CARD: Color32 = Color32::from_rgb(27, 31, 46);
    pub const SURFACE_HIGH: Color32 = Color32::from_rgb(36, 42, 62);
    pub const CODE_BG: Color32 = Color32::from_rgb(16, 19, 29);
    pub const OUTLINE: Color32 = Color32::from_rgb(46, 53, 76);

    pub const PRIMARY: Color32 = Color32::from_rgb(124, 106, 246); // Expressive Violet
    pub const PRIMARY_CONTAINER: Color32 = Color32::from_rgb(46, 40, 88);
    pub const ON_PRIMARY_CONTAINER: Color32 = Color32::from_rgb(228, 220, 255);

    pub const SUCCESS: Color32 = Color32::from_rgb(52, 211, 153); // Mint
    pub const SUCCESS_FILL: Color32 = Color32::from_rgb(24, 118, 86);
    pub const SUCCESS_CONTAINER: Color32 = Color32::from_rgb(17, 46, 38);

    pub const INFO: Color32 = Color32::from_rgb(96, 165, 250); // Sky
    pub const INFO_CONTAINER: Color32 = Color32::from_rgb(20, 39, 66);

    pub const WARN: Color32 = Color32::from_rgb(251, 191, 36);
    pub const ERROR: Color32 = Color32::from_rgb(251, 113, 133); // Rose
    pub const ERROR_CONTAINER: Color32 = Color32::from_rgb(56, 23, 34);

    pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(242, 244, 250);
    pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(160, 168, 190);
    pub const TEXT_MUTED: Color32 = Color32::from_rgb(112, 120, 144);
}

// ───────────────────────── Worker <-> UI Messages ─────────────────────────

enum WorkerCmd {
    Scan,
    Inspect(DeviceEntry),
    StartMethod(DeviceEntry, usize),
    AutoStart(DeviceEntry),
    RestartShizuku(DeviceEntry),
    EnableTcpip(DeviceEntry),
    RunPlugin(DeviceEntry, PluginSpec),
    RunCustomShell {
        device: DeviceEntry,
        label: String,
        command: String,
    },
    ConnectWifi {
        addr: String,
        auto_start: bool,
    },
    PairAndAutoStart {
        pair_addr: String,
        code: String,
        expected_ip: Option<IpAddr>,
    },
}

#[derive(Debug, Clone)]
enum LogLevel {
    Info,
    Ok,
    Err,
    Cmd,
}

#[derive(Debug, Clone)]
struct LogEntry {
    level: LogLevel,
    text: String,
}

enum UiEvent {
    Log(LogEntry),
    Devices(Vec<DeviceEntry>),
    Selected {
        device: DeviceEntry,
        model: String,
        abi: String,
        methods: Vec<Method>,
        plugins: Vec<DetectedPlugin>,
        device_owner: Option<String>,
        pid: Option<u32>,
    },
    ServerPid(Option<u32>),
    Busy(Option<String>),
    QrStatus(String),
    ClearManualPairCode,
}

// ───────────────────────── Background ADB Worker ─────────────────────────

struct Worker {
    backend: AdbBackend,
    extra_tcp: Vec<SocketAddr>,
    methods: Vec<Method>,
    mdns_connect: Arc<Mutex<Vec<DiscoveredEndpoint>>>,
    tx: Sender<UiEvent>,
    ctx: egui::Context,
}

impl Worker {
    fn emit(&self, ev: UiEvent) {
        let _ = self.tx.send(ev);
        self.ctx.request_repaint();
    }

    fn log(&self, level: LogLevel, text: impl Into<String>) {
        self.emit(UiEvent::Log(LogEntry {
            level,
            text: text.into(),
        }));
    }

    fn scan(&mut self, auto_select_first: bool) -> Result<Vec<DeviceEntry>> {
        let list = self.backend.list_devices(&self.extra_tcp)?;
        self.emit(UiEvent::Devices(list.clone()));
        if auto_select_first {
            if let Some(dev) = list
                .iter()
                .find(|d| d.online && d.kind != DeviceKind::Emulator)
                .or_else(|| list.iter().find(|d| d.online))
                .cloned()
            {
                let _ = self.inspect(&dev);
            }
        }
        Ok(list)
    }

    fn inspect(&mut self, dev: &DeviceEntry) -> Result<(Vec<Method>, Option<u32>)> {
        if !dev.online {
            return Err(anyhow!(
                "Device not ready ({}) — accept USB debugging prompt on phone.",
                dev.subtitle
            ));
        }
        self.log(
            LogLevel::Info,
            format!("Inspecting: {} ({})", dev.display_name, dev.subtitle),
        );
        let model = self
            .backend
            .shell(&dev.handle, "getprop ro.product.model")
            .unwrap_or_default()
            .trim()
            .to_string();
        let abi = self
            .backend
            .shell(&dev.handle, "getprop ro.product.cpu.abi")
            .unwrap_or_default()
            .trim()
            .to_string();

        let pm = self.backend.shell(&dev.handle, "pm list packages -f")?;

        let cands = shizuku::parse_pm_list(&pm);
        let mut methods = Vec::new();
        for c in &cands {
            let probe = self
                .backend
                .shell(&dev.handle, &shizuku::probe_command(c))
                .unwrap_or_default();
            methods.extend(shizuku::methods_from_probe(c, &probe, &abi));
        }
        shizuku::sort_methods(&mut methods);

        let dp_out = self
            .backend
            .shell(&dev.handle, "dumpsys device_policy 2>/dev/null | head -n 60")
            .unwrap_or_default();
        let device_owner = plugins::parse_device_owner(&dp_out);

        let installed_specs = plugins::detect_installed_plugins(&pm);
        let mut detected_plugins = Vec::with_capacity(installed_specs.len());
        for spec in installed_specs {
            let active = if let Some(cmd) = spec.status_cmd {
                let out = self.backend.shell(&dev.handle, cmd).unwrap_or_default();
                let is_on = if let Some(needle) = spec.status_match {
                    out.to_ascii_lowercase()
                        .contains(&needle.to_ascii_lowercase())
                } else {
                    shizuku::parse_pid(&out).is_some()
                };
                Some(is_on)
            } else {
                None
            };
            detected_plugins.push(DetectedPlugin { spec, active });
        }

        let pid = self.check_status(&dev.handle)?;
        self.methods = methods.clone();
        self.emit(UiEvent::Selected {
            device: dev.clone(),
            model: if model.is_empty() {
                dev.display_name.clone()
            } else {
                model
            },
            abi,
            methods: methods.clone(),
            plugins: detected_plugins.clone(),
            device_owner,
            pid,
        });

        match pid {
            Some(p) => self.log(
                LogLevel::Ok,
                format!(
                    "Shizuku running (PID {p}) | {} addon(s) detected.",
                    detected_plugins.len()
                ),
            ),
            None => self.log(
                LogLevel::Info,
                format!(
                    "{} Shizuku method(s), {} addon(s) ready.",
                    methods.len(),
                    detected_plugins.len()
                ),
            ),
        }
        Ok((methods, pid))
    }

    fn check_status(&self, handle: &DeviceHandle) -> Result<Option<u32>> {
        let out = self
            .backend
            .shell(handle, &shizuku::status_command())
            .unwrap_or_default();
        Ok(shizuku::parse_pid(&out))
    }

    fn run_method(&mut self, dev: &DeviceEntry, idx: usize) -> Result<bool> {
        let m = self
            .methods
            .get(idx)
            .cloned()
            .ok_or_else(|| anyhow!("Invalid method index"))?;
        self.log(LogLevel::Cmd, format!("$ {}", m.command));
        let out = self.backend.shell(&dev.handle, &m.command)?;
        for line in out.lines().filter(|l| !l.trim().is_empty()) {
            self.log(LogLevel::Info, format!("  {line}"));
        }
        for _ in 0..8 {
            thread::sleep(Duration::from_millis(800));
            if let Some(pid) = self.check_status(&dev.handle)? {
                self.emit(UiEvent::ServerPid(Some(pid)));
                self.log(
                    LogLevel::Ok,
                    format!("Shizuku running (PID {pid}) — {}", m.label()),
                );
                return Ok(true);
            }
        }
        self.emit(UiEvent::ServerPid(None));
        self.log(
            LogLevel::Err,
            format!("Server did not start — {}", m.label()),
        );
        Ok(false)
    }

    fn auto_start(&mut self, dev: &DeviceEntry) -> Result<()> {
        let (methods, pid) = self.inspect(dev)?;
        if let Some(p) = pid {
            self.log(LogLevel::Ok, format!("Shizuku already active (PID {p})."));
            return Ok(());
        }
        if methods.is_empty() {
            return Err(anyhow!(
                "No Shizuku starter found. Open Shizuku / Shizuku+ once on phone."
            ));
        }
        for i in 0..methods.len() {
            match self.run_method(dev, i) {
                Ok(true) => return Ok(()),
                Ok(false) => self.log(LogLevel::Info, "Trying next method..."),
                Err(e) => self.log(LogLevel::Err, format!("{e:#}")),
            }
        }
        Err(anyhow!("No method could start Shizuku."))
    }

    fn restart_shizuku(&mut self, dev: &DeviceEntry) -> Result<()> {
        self.log(
            LogLevel::Info,
            "Stopping existing Shizuku server processes...",
        );
        let _ = self.backend.shell(
            &dev.handle,
            "killall shizuku_plus_server shizuku_server 2>/dev/null; pkill -f shizuku_.*server 2>/dev/null; true",
        );
        thread::sleep(Duration::from_millis(800));
        self.emit(UiEvent::ServerPid(None));
        self.auto_start(dev)
    }

    fn run_plugin(&mut self, dev: &DeviceEntry, spec: &PluginSpec) -> Result<()> {
        self.log(LogLevel::Info, format!("Running addon: {}", spec.name));
        self.log(LogLevel::Cmd, format!("$ {}", spec.command));
        match self.backend.shell(&dev.handle, spec.command) {
            Ok(out) => {
                if out.trim().is_empty() {
                    self.log(LogLevel::Ok, format!("{} completed.", spec.name));
                } else {
                    for line in out.lines().filter(|l| !l.trim().is_empty()) {
                        self.log(LogLevel::Ok, format!("  {line}"));
                    }
                }
            }
            Err(e) => {
                self.log(LogLevel::Err, format!("{}: {e:#}", spec.name));
            }
        }
        let _ = self.inspect(dev);
        Ok(())
    }

    fn run_custom_shell(&mut self, dev: &DeviceEntry, label: &str, command: &str) -> Result<()> {
        self.log(LogLevel::Info, format!("{label}..."));
        self.log(LogLevel::Cmd, format!("$ {command}"));
        let out = self.backend.shell(&dev.handle, command)?;
        if out.trim().is_empty() {
            self.log(LogLevel::Ok, format!("{label}: OK"));
        } else {
            for line in out.lines().filter(|l| !l.trim().is_empty()) {
                self.log(LogLevel::Ok, format!("  {line}"));
            }
        }
        Ok(())
    }

    fn enable_tcpip(&mut self, dev: &DeviceEntry) -> Result<()> {
        self.log(LogLevel::Info, "Enabling TCP 5555 mode...");
        let ip = self
            .backend
            .shell(
                &dev.handle,
                "ip -f inet addr show wlan0 2>/dev/null | grep -oE 'inet [0-9.]+' | head -n1 | cut -d' ' -f2",
            )
            .unwrap_or_default()
            .trim()
            .to_string();

        let msg = self.backend.enable_tcpip(&dev.handle, 5555)?;
        self.log(LogLevel::Ok, format!("TCP 5555 enabled: {msg}"));
        thread::sleep(Duration::from_secs(2));

        if !ip.is_empty() {
            let addr = format!("{ip}:5555");
            self.log(
                LogLevel::Info,
                format!("Detected Wi-Fi address: {addr} — connecting..."),
            );
            if let Ok(cmsg) = self.backend.connect(&addr) {
                self.log(LogLevel::Ok, cmsg);
            }
        }
        let _ = self.scan(false);
        Ok(())
    }

    fn connect_wifi(&mut self, addr: &str, auto_start: bool) -> Result<()> {
        let addr = addr.trim();
        if addr.is_empty() {
            return Err(anyhow!("IP:PORT cannot be empty."));
        }
        self.log(LogLevel::Info, format!("Connecting Wi-Fi: {addr}"));
        let msg = self.backend.connect(addr)?;
        self.log(LogLevel::Ok, msg);

        if !self.backend.has_cli() {
            if let Ok(sock) = addr.parse::<SocketAddr>() {
                if !self.extra_tcp.contains(&sock) {
                    self.extra_tcp.push(sock);
                }
            }
        }

        thread::sleep(Duration::from_millis(500));
        let devices = self.scan(false)?;
        let matched = devices
            .into_iter()
            .find(|d| {
                d.online
                    && match &d.handle {
                        DeviceHandle::Cli { serial } => serial == addr,
                        DeviceHandle::DirectTcp(s) => s.to_string() == addr,
                        _ => false,
                    }
            })
            .ok_or_else(|| anyhow!("Connected, but device not listed yet: {addr}"))?;

        if auto_start {
            self.auto_start(&matched)?;
        } else {
            let _ = self.inspect(&matched)?;
        }
        Ok(())
    }

    fn pair_and_autostart(
        &mut self,
        pair_addr: &str,
        code: &str,
        expected_ip: Option<IpAddr>,
    ) -> Result<()> {
        if !self.backend.has_cli() {
            return Err(anyhow!(
                "adb.exe (Android platform-tools) is required for QR / Wireless pairing."
            ));
        }
        let pair_addr = pair_addr.trim();
        let code = code.trim();
        if pair_addr.is_empty() || code.is_empty() {
            return Err(anyhow!("Pairing IP:PORT and code cannot be empty."));
        }

        self.emit(UiEvent::QrStatus(format!("Pairing: {pair_addr}...")));
        self.log(LogLevel::Info, format!("Pairing: {pair_addr}"));
        let pair_out = self.backend.pair(pair_addr, code)?;
        self.log(LogLevel::Ok, format!("Paired: {pair_out}"));
        self.emit(UiEvent::ClearManualPairCode);
        self.emit(UiEvent::QrStatus(
            "Paired! Waiting for Wi-Fi connection...".into(),
        ));

        let target_ip: Option<IpAddr> =
            expected_ip.or_else(|| pair_addr.parse::<SocketAddr>().ok().map(|s| s.ip()));

        let deadline = Instant::now() + Duration::from_secs(10);
        let mut connected_device: Option<DeviceEntry> = None;

        while Instant::now() < deadline {
            let mdns_ep = {
                let guard = self.mdns_connect.lock().unwrap();
                guard
                    .iter()
                    .find(|ep| target_ip.map(|ip| ep.ip == ip).unwrap_or(true))
                    .cloned()
            };

            if let Some(ep) = mdns_ep {
                let addr = ep.addr();
                self.log(LogLevel::Info, format!("mDNS endpoint: {addr}, connecting..."));
                if let Ok(msg) = self.backend.connect(&addr) {
                    self.log(LogLevel::Ok, msg);
                }
            }

            if let Ok(list) = self.scan(false) {
                if let Some(dev) = list.into_iter().find(|d| {
                    if !d.online || d.kind != DeviceKind::Wifi {
                        return false;
                    }
                    if let Some(ip) = target_ip {
                        let ip_s = ip.to_string();
                        d.subtitle.contains(&ip_s) || d.subtitle.contains("_adb-tls-connect")
                    } else {
                        true
                    }
                }) {
                    connected_device = Some(dev);
                    break;
                }
            }

            thread::sleep(Duration::from_millis(600));
        }

        if let Some(dev) = connected_device {
            self.emit(UiEvent::QrStatus(format!(
                "Connected ({}) — starting Shizuku+...",
                dev.display_name
            )));
            self.auto_start(&dev)?;
            self.emit(UiEvent::QrStatus("Shizuku+ started successfully!".into()));
            Ok(())
        } else {
            self.emit(UiEvent::QrStatus(
                "Paired! Connect from the mDNS list or enter IP:PORT.".into(),
            ));
            Ok(())
        }
    }
}

fn spawn_worker(
    rx: Receiver<WorkerCmd>,
    tx: Sender<UiEvent>,
    mdns_connect: Arc<Mutex<Vec<DiscoveredEndpoint>>>,
    ctx: egui::Context,
) {
    thread::spawn(move || {
        let mut w = Worker {
            backend: AdbBackend::new(),
            extra_tcp: Vec::new(),
            methods: Vec::new(),
            mdns_connect,
            tx: tx.clone(),
            ctx: ctx.clone(),
        };
        if let Some(ref p) = w.backend.adb_bin {
            w.log(
                LogLevel::Ok,
                format!("ADB engine ready: {} (USB + Wi-Fi + QR)", p.display()),
            );
        } else {
            w.log(
                LogLevel::Info,
                "adb.exe not found — built-in Rust ADB mode active (USB + TCP 5555).",
            );
        }

        let _ = w.scan(true);

        while let Ok(cmd) = rx.recv() {
            let label = match &cmd {
                WorkerCmd::Scan => "Scanning...",
                WorkerCmd::Inspect(_) => "Inspecting...",
                WorkerCmd::StartMethod(_, _) => "Starting Shizuku...",
                WorkerCmd::AutoStart(_) => "Auto-starting Shizuku...",
                WorkerCmd::RestartShizuku(_) => "Restarting Shizuku...",
                WorkerCmd::EnableTcpip(_) => "Enabling TCP 5555...",
                WorkerCmd::RunPlugin(_, _) => "Running addon...",
                WorkerCmd::RunCustomShell { .. } => "Granting permissions...",
                WorkerCmd::ConnectWifi { .. } => "Connecting Wi-Fi...",
                WorkerCmd::PairAndAutoStart { .. } => "Wireless pairing...",
            };
            w.emit(UiEvent::Busy(Some(label.into())));

            let res = match cmd {
                WorkerCmd::Scan => w.scan(false).map(|_| ()),
                WorkerCmd::Inspect(d) => w.inspect(&d).map(|_| ()),
                WorkerCmd::StartMethod(d, i) => w.run_method(&d, i).map(|_| ()),
                WorkerCmd::AutoStart(d) => w.auto_start(&d),
                WorkerCmd::RestartShizuku(d) => w.restart_shizuku(&d),
                WorkerCmd::EnableTcpip(d) => w.enable_tcpip(&d),
                WorkerCmd::RunPlugin(d, spec) => w.run_plugin(&d, &spec),
                WorkerCmd::RunCustomShell {
                    device,
                    label,
                    command,
                } => w.run_custom_shell(&device, &label, &command),
                WorkerCmd::ConnectWifi { addr, auto_start } => w.connect_wifi(&addr, auto_start),
                WorkerCmd::PairAndAutoStart {
                    pair_addr,
                    code,
                    expected_ip,
                } => w.pair_and_autostart(&pair_addr, &code, expected_ip),
            };

            if let Err(e) = res {
                w.log(LogLevel::Err, format!("{e:#}"));
                if label == "Wireless pairing..." {
                    w.emit(UiEvent::QrStatus(format!("Error: {e:#}")));
                }
            }
            w.emit(UiEvent::Busy(None));
        }
    });
}

// ───────────────────────── M3E Reusable UI Helpers ─────────────────────────

fn configure_m3_style(ctx: &egui::Context) {
    let mut style = (*ctx.style()).clone();
    style.text_styles.insert(TextStyle::Heading, FontId::proportional(19.0));
    style.text_styles.insert(TextStyle::Body, FontId::proportional(14.0));
    style.text_styles.insert(TextStyle::Button, FontId::proportional(13.5));
    style.text_styles.insert(TextStyle::Small, FontId::proportional(12.0));
    style.text_styles.insert(TextStyle::Monospace, FontId::monospace(12.0));

    style.spacing.item_spacing = Vec2::new(10.0, 10.0);
    style.spacing.button_padding = Vec2::new(14.0, 7.0);
    style.spacing.interact_size.y = 32.0;

    let mut v = egui::Visuals::dark();
    v.panel_fill = m3::BG_DIM;
    v.window_fill = m3::SURFACE_LOW;
    v.extreme_bg_color = m3::CODE_BG;

    v.widgets.noninteractive.bg_fill = m3::SURFACE_CARD;
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, m3::TEXT_PRIMARY);
    v.widgets.noninteractive.corner_radius = CornerRadius::same(12);

    v.widgets.inactive.bg_fill = m3::SURFACE_HIGH;
    v.widgets.inactive.weak_bg_fill = m3::SURFACE_HIGH;
    v.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, m3::TEXT_PRIMARY);
    v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, m3::OUTLINE);
    v.widgets.inactive.corner_radius = CornerRadius::same(16);

    v.widgets.hovered.bg_fill = Color32::from_rgb(48, 56, 82);
    v.widgets.hovered.weak_bg_fill = Color32::from_rgb(48, 56, 82);
    v.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, m3::PRIMARY);
    v.widgets.hovered.corner_radius = CornerRadius::same(16);

    v.widgets.active.bg_fill = m3::PRIMARY_CONTAINER;
    v.widgets.active.fg_stroke = Stroke::new(1.0_f32, m3::ON_PRIMARY_CONTAINER);
    v.widgets.active.bg_stroke = Stroke::new(1.0_f32, m3::PRIMARY);
    v.widgets.active.corner_radius = CornerRadius::same(16);

    v.selection.bg_fill = m3::PRIMARY_CONTAINER;
    v.selection.stroke = Stroke::new(1.0_f32, m3::PRIMARY);

    style.visuals = v;
    ctx.set_style(style);
}

/// Vector circle dot + label inside a crisp Material 3 pill (never renders tofu boxes).
fn status_pill(ui: &mut egui::Ui, dot_color: Color32, bg: Color32, text: &str) {
    Frame::new()
        .fill(bg)
        .stroke(Stroke::new(1.0_f32, dot_color.linear_multiply(0.75)))
        .corner_radius(CornerRadius::same(16))
        .inner_margin(Margin::symmetric(12, 5))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 7.0;
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(9.0), egui::Sense::hover());
                ui.painter()
                    .circle_filled(rect.center(), 4.2, dot_color);
                ui.label(
                    RichText::new(text)
                        .font(FontId::proportional(12.0))
                        .strong()
                        .color(dot_color),
                );
            });
        });
}

fn m3_card(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui)) {
    Frame::new()
        .fill(m3::SURFACE_CARD)
        .stroke(Stroke::new(1.0_f32, m3::OUTLINE))
        .corner_radius(CornerRadius::same(16))
        .inner_margin(Margin::same(16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add_contents(ui);
        });
}

fn m3_tab_pill(ui: &mut egui::Ui, active: bool, label: &str) -> egui::Response {
    let (fill, text_col, stroke) = if active {
        (
            m3::PRIMARY_CONTAINER,
            m3::ON_PRIMARY_CONTAINER,
            Stroke::new(1.2_f32, m3::PRIMARY),
        )
    } else {
        (Color32::TRANSPARENT, m3::TEXT_SECONDARY, Stroke::NONE)
    };
    let btn = egui::Button::new(
        RichText::new(label)
            .font(FontId::proportional(13.5))
            .strong()
            .color(text_col),
    )
    .fill(fill)
    .stroke(stroke)
    .corner_radius(CornerRadius::same(18))
    .min_size(Vec2::new(0.0, 34.0));
    ui.add(btn)
}

fn m3_primary_button(ui: &mut egui::Ui, label: &str, fill: Color32) -> egui::Response {
    ui.add(
        egui::Button::new(
            RichText::new(label)
                .font(FontId::proportional(14.0))
                .strong()
                .color(Color32::WHITE),
        )
        .fill(fill)
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(20))
        .min_size(Vec2::new(0.0, 38.0)),
    )
}

fn m3_tonal_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    ui.add(
        egui::Button::new(
            RichText::new(label)
                .font(FontId::proportional(13.5))
                .color(m3::TEXT_PRIMARY),
        )
        .fill(m3::SURFACE_HIGH)
        .stroke(Stroke::new(1.0_f32, m3::OUTLINE))
        .corner_radius(CornerRadius::same(18))
        .min_size(Vec2::new(0.0, 38.0)),
    )
}

// ───────────────────────── GUI App ─────────────────────────

#[derive(PartialEq, Eq, Clone, Copy)]
enum Tab {
    Shizuku,
    Addons,
    QrPair,
}

struct ShiStartApp {
    lang: Lang,
    cmd_tx: Sender<WorkerCmd>,
    ev_rx: Receiver<UiEvent>,
    mdns_rx: Receiver<MdnsUpdate>,
    mdns_connect_shared: Arc<Mutex<Vec<DiscoveredEndpoint>>>,

    logo_texture: Option<TextureHandle>,
    has_adb_cli: bool,
    tab: Tab,
    busy: Option<String>,

    devices: Vec<DeviceEntry>,
    selected_device: Option<DeviceEntry>,
    selected_model: String,
    selected_abi: String,
    methods: Vec<Method>,
    plugins: Vec<DetectedPlugin>,
    device_owner: Option<String>,
    server_pid: Option<u32>,

    mdns_connect: Vec<DiscoveredEndpoint>,
    mdns_pairing: Vec<DiscoveredEndpoint>,
    manual_wifi_addr: String,

    qr_session: QrSession,
    qr_texture: Option<TextureHandle>,
    qr_triggered_for: Option<String>,
    qr_status: Option<String>,

    pair_addr_input: String,
    pair_code_input: String,

    custom_pkg: String,
    perm_write_secure: bool,
    perm_dump: bool,
    perm_read_logs: bool,
    perm_usage: bool,
    perm_battery: bool,

    logs: Vec<LogEntry>,
}

impl ShiStartApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        configure_m3_style(&cc.egui_ctx);

        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (ev_tx, ev_rx) = mpsc::channel();
        let (mdns_tx, mdns_rx) = mpsc::channel();
        let mdns_connect_shared = Arc::new(Mutex::new(Vec::new()));

        let has_adb_cli = adb::find_adb_binary().is_some();
        wifi::spawn_mdns_watcher(mdns_tx);
        spawn_worker(
            cmd_rx,
            ev_tx,
            Arc::clone(&mdns_connect_shared),
            cc.egui_ctx.clone(),
        );

        let logo_texture = load_logo_texture(&cc.egui_ctx);
        let qr_session = QrSession::generate();
        let qr_texture = build_qr_texture(&cc.egui_ctx, &qr_session.payload);

        Self {
            lang: Lang::Tr,
            cmd_tx,
            ev_rx,
            mdns_rx,
            mdns_connect_shared,
            logo_texture,
            has_adb_cli,
            tab: Tab::Shizuku,
            busy: None,
            devices: Vec::new(),
            selected_device: None,
            selected_model: String::new(),
            selected_abi: String::new(),
            methods: Vec::new(),
            plugins: Vec::new(),
            device_owner: None,
            server_pid: None,
            mdns_connect: Vec::new(),
            mdns_pairing: Vec::new(),
            manual_wifi_addr: String::new(),
            qr_session,
            qr_texture,
            qr_triggered_for: None,
            qr_status: None,
            pair_addr_input: String::new(),
            pair_code_input: String::new(),
            custom_pkg: String::new(),
            perm_write_secure: true,
            perm_dump: false,
            perm_read_logs: false,
            perm_usage: false,
            perm_battery: false,
            logs: Vec::new(),
        }
    }

    fn regenerate_qr(&mut self, ctx: &egui::Context) {
        self.qr_session = QrSession::generate();
        self.qr_texture = build_qr_texture(ctx, &self.qr_session.payload);
        self.qr_triggered_for = None;
        self.qr_status = None;
    }

    fn poll_events(&mut self) {
        while let Ok(ev) = self.ev_rx.try_recv() {
            match ev {
                UiEvent::Log(entry) => {
                    self.logs.push(entry);
                    if self.logs.len() > 400 {
                        self.logs.drain(..100);
                    }
                }
                UiEvent::Devices(list) => {
                    self.devices = list;
                    if let Some(sel) = &self.selected_device {
                        if let Some(updated) = self.devices.iter().find(|d| d.id() == sel.id()) {
                            self.selected_device = Some(updated.clone());
                        }
                    }
                }
                UiEvent::Selected {
                    device,
                    model,
                    abi,
                    methods,
                    plugins,
                    device_owner,
                    pid,
                } => {
                    self.selected_device = Some(device);
                    self.selected_model = model;
                    self.selected_abi = abi;
                    self.methods = methods;
                    self.plugins = plugins;
                    self.device_owner = device_owner;
                    self.server_pid = pid;
                }
                UiEvent::ServerPid(pid) => self.server_pid = pid,
                UiEvent::Busy(b) => self.busy = b,
                UiEvent::QrStatus(s) => self.qr_status = Some(s),
                UiEvent::ClearManualPairCode => self.pair_code_input.clear(),
            }
        }

        while let Ok(up) = self.mdns_rx.try_recv() {
            match up {
                MdnsUpdate::Endpoints { connect, pairing } => {
                    {
                        let mut guard = self.mdns_connect_shared.lock().unwrap();
                        *guard = connect.clone();
                    }
                    self.mdns_connect = connect;
                    self.mdns_pairing = pairing.clone();

                    if self.qr_triggered_for.as_deref()
                        != Some(self.qr_session.service_name.as_str())
                    {
                        if let Some(ep) = pairing
                            .iter()
                            .find(|e| e.service_instance == self.qr_session.service_name)
                        {
                            self.qr_triggered_for = Some(self.qr_session.service_name.clone());
                            let _ = self.cmd_tx.send(WorkerCmd::PairAndAutoStart {
                                pair_addr: ep.addr(),
                                code: self.qr_session.password.clone(),
                                expected_ip: Some(ep.ip),
                            });
                        }
                    }

                    if self.pair_addr_input.trim().is_empty() {
                        if let Some(ep) = pairing
                            .iter()
                            .find(|e| e.service_instance != self.qr_session.service_name)
                        {
                            self.pair_addr_input = ep.addr();
                        }
                    }
                }
                MdnsUpdate::Error(e) => {
                    self.logs.push(LogEntry {
                        level: LogLevel::Err,
                        text: e,
                    });
                }
            }
        }
    }

    fn render_top_bar(&mut self, ctx: &egui::Context) {
        let lang = self.lang;
        egui::TopBottomPanel::top("top_bar")
            .frame(
                Frame::new()
                    .fill(m3::SURFACE_LOW)
                    .inner_margin(Margin::symmetric(18, 12))
                    .stroke(Stroke::new(1.0_f32, m3::OUTLINE)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if let Some(ref tex) = self.logo_texture {
                        ui.add(
                            egui::Image::new((tex.id(), Vec2::splat(30.0)))
                                .corner_radius(CornerRadius::same(8)),
                        );
                    }
                    ui.label(
                        RichText::new("ShiStart")
                            .font(FontId::proportional(20.0))
                            .strong()
                            .color(m3::TEXT_PRIMARY),
                    );
                    Frame::new()
                        .fill(m3::PRIMARY_CONTAINER)
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(Margin::symmetric(7, 2))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new("v1.0")
                                    .font(FontId::proportional(11.0))
                                    .strong()
                                    .color(m3::ON_PRIMARY_CONTAINER),
                            );
                        });

                    ui.add_space(10.0);

                    // Shizuku status pill
                    if self.selected_device.is_none() {
                        status_pill(
                            ui,
                            m3::TEXT_MUTED,
                            m3::SURFACE_CARD,
                            lang.pick("CİHAZ SEÇİLMEDİ", "NO DEVICE"),
                        );
                    } else if let Some(pid) = self.server_pid {
                        let txt = format!(
                            "{} (PID {pid})",
                            lang.pick("SHIZUKU ÇALIŞIYOR", "SHIZUKU RUNNING")
                        );
                        status_pill(ui, m3::SUCCESS, m3::SUCCESS_CONTAINER, &txt);
                    } else {
                        status_pill(
                            ui,
                            m3::ERROR,
                            m3::ERROR_CONTAINER,
                            lang.pick("SHIZUKU KAPALI", "SHIZUKU STOPPED"),
                        );
                    }

                    // Dhizuku active pill
                    if let Some(ref owner) = self.device_owner {
                        if owner.to_ascii_lowercase().contains("dhizuku") {
                            status_pill(
                                ui,
                                m3::INFO,
                                m3::INFO_CONTAINER,
                                lang.pick("DHIZUKU AKTİF", "DHIZUKU ACTIVE"),
                            );
                        }
                    }

                    if let Some(ref b) = self.busy {
                        ui.add_space(6.0);
                        ui.spinner();
                        ui.label(RichText::new(b).small().color(m3::WARN));
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(lang.pick("↻ Yenile", "↻ Refresh"))
                                        .font(FontId::proportional(13.0)),
                                )
                                .corner_radius(CornerRadius::same(16))
                                .min_size(Vec2::new(0.0, 32.0)),
                            )
                            .clicked()
                        {
                            let _ = self.cmd_tx.send(WorkerCmd::Scan);
                        }

                        // Segmented TR / EN switcher
                        Frame::new()
                            .fill(m3::CODE_BG)
                            .stroke(Stroke::new(1.0_f32, m3::OUTLINE))
                            .corner_radius(CornerRadius::same(16))
                            .inner_margin(Margin::same(3))
                            .show(ui, |ui| {
                                ui.spacing_mut().item_spacing.x = 2.0;
                                for (opt, label) in [(Lang::En, "EN"), (Lang::Tr, "TR")] {
                                    let active = self.lang == opt;
                                    let btn = egui::Button::new(
                                        RichText::new(label)
                                            .font(FontId::proportional(12.0))
                                            .strong()
                                            .color(if active {
                                                m3::ON_PRIMARY_CONTAINER
                                            } else {
                                                m3::TEXT_MUTED
                                            }),
                                    )
                                    .fill(if active {
                                        m3::PRIMARY_CONTAINER
                                    } else {
                                        Color32::TRANSPARENT
                                    })
                                    .stroke(Stroke::NONE)
                                    .corner_radius(CornerRadius::same(12))
                                    .min_size(Vec2::new(34.0, 24.0));
                                    if ui.add(btn).clicked() {
                                        self.lang = opt;
                                    }
                                }
                            });

                        let engine = if self.has_adb_cli {
                            "ADB: adb.exe"
                        } else {
                            lang.pick("ADB: Dahili", "ADB: Built-in")
                        };
                        ui.label(
                            RichText::new(engine)
                                .font(FontId::proportional(12.0))
                                .color(m3::TEXT_MUTED),
                        );
                    });
                });
            });
    }

    fn render_left_sidebar(&mut self, ctx: &egui::Context) {
        let lang = self.lang;
        egui::SidePanel::left("devices_panel")
            .default_width(315.0)
            .min_width(275.0)
            .frame(
                Frame::new()
                    .fill(m3::SURFACE_LOW)
                    .inner_margin(Margin::same(16))
                    .stroke(Stroke::new(1.0_f32, m3::OUTLINE)),
            )
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(lang.pick(
                        "Bağlı Cihazlar (USB & Wi-Fi)",
                        "Connected Devices (USB & Wi-Fi)",
                    ))
                    .font(FontId::proportional(14.5))
                    .strong()
                    .color(m3::TEXT_PRIMARY),
                );
                ui.add_space(4.0);

                if self.devices.is_empty() {
                    m3_card(ui, |ui| {
                        ui.label(
                            RichText::new(lang.pick(
                                "Bağlı cihaz yok.\nUSB tak veya Wi-Fi / QR ile bağlan.",
                                "No devices connected.\nPlug in USB or connect via Wi-Fi / QR.",
                            ))
                            .small()
                            .color(m3::TEXT_SECONDARY),
                        );
                    });
                } else {
                    egui::ScrollArea::vertical()
                        .id_salt("connected_devices_scroll")
                        .max_height(240.0)
                        .show(ui, |ui| {
                            let selected_id = self.selected_device.as_ref().map(|d| d.id());
                            let devices = self.devices.clone();
                            for dev in devices {
                                let is_sel = selected_id.as_deref() == Some(&dev.id());
                                let bg = if is_sel {
                                    m3::PRIMARY_CONTAINER.linear_multiply(0.75)
                                } else {
                                    m3::SURFACE_CARD
                                };
                                let stroke = if is_sel {
                                    Stroke::new(1.5_f32, m3::PRIMARY)
                                } else {
                                    Stroke::new(1.0_f32, m3::OUTLINE)
                                };
                                Frame::new()
                                    .fill(bg)
                                    .stroke(stroke)
                                    .corner_radius(CornerRadius::same(14))
                                    .inner_margin(Margin::same(12))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.horizontal(|ui| {
                                            let (badge_col, badge_bg) = match dev.kind {
                                                DeviceKind::Usb => (m3::PRIMARY, m3::PRIMARY_CONTAINER),
                                                DeviceKind::Wifi => (m3::SUCCESS, m3::SUCCESS_CONTAINER),
                                                DeviceKind::Emulator => (m3::TEXT_SECONDARY, m3::SURFACE_HIGH),
                                            };
                                            let badge_txt = match dev.kind {
                                                DeviceKind::Usb => "USB",
                                                DeviceKind::Wifi => "Wi-Fi",
                                                DeviceKind::Emulator => {
                                                    lang.pick("Emülatör", "Emulator")
                                                }
                                            };
                                            Frame::new()
                                                .fill(badge_bg)
                                                .corner_radius(CornerRadius::same(8))
                                                .inner_margin(Margin::symmetric(7, 2))
                                                .show(ui, |ui| {
                                                    ui.label(
                                                        RichText::new(badge_txt)
                                                            .font(FontId::proportional(11.0))
                                                            .strong()
                                                            .color(badge_col),
                                                    );
                                                });
                                            ui.label(
                                                RichText::new(&dev.display_name)
                                                    .font(FontId::proportional(14.5))
                                                    .strong()
                                                    .color(m3::TEXT_PRIMARY),
                                            );
                                        });
                                        ui.label(
                                            RichText::new(&dev.subtitle)
                                                .font(FontId::monospace(11.5))
                                                .color(m3::TEXT_SECONDARY),
                                        );
                                        ui.add_space(4.0);
                                        ui.horizontal(|ui| {
                                            if ui
                                                .add(
                                                    egui::Button::new(
                                                        RichText::new(lang.pick("Seç", "Select"))
                                                            .small(),
                                                    )
                                                    .corner_radius(CornerRadius::same(14))
                                                    .min_size(Vec2::new(56.0, 28.0)),
                                                )
                                                .clicked()
                                            {
                                                let _ = self
                                                    .cmd_tx
                                                    .send(WorkerCmd::Inspect(dev.clone()));
                                            }
                                            if dev.online
                                                && ui
                                                    .add(
                                                        egui::Button::new(
                                                            RichText::new(lang.pick(
                                                                "▶ Oto-Başlat",
                                                                "▶ Auto-Start",
                                                            ))
                                                            .small()
                                                            .strong()
                                                            .color(Color32::WHITE),
                                                        )
                                                        .fill(m3::SUCCESS_FILL)
                                                        .stroke(Stroke::NONE)
                                                        .corner_radius(CornerRadius::same(14))
                                                        .min_size(Vec2::new(0.0, 28.0)),
                                                    )
                                                    .clicked()
                                            {
                                                self.tab = Tab::Shizuku;
                                                let _ = self
                                                    .cmd_tx
                                                    .send(WorkerCmd::AutoStart(dev.clone()));
                                            }
                                        });
                                    });
                                ui.add_space(4.0);
                            }
                        });
                }

                ui.add_space(8.0);
                ui.separator();
                ui.add_space(6.0);

                ui.label(
                    RichText::new(lang.pick(
                        "Wi-Fi Keşif (mDNS Otomatik)",
                        "Wi-Fi Discovery (mDNS Auto)",
                    ))
                    .font(FontId::proportional(14.5))
                    .strong()
                    .color(m3::TEXT_PRIMARY),
                );
                if self.mdns_connect.is_empty() {
                    ui.label(
                        RichText::new(lang.pick(
                            "Ağda kablosuz ADB cihazı aranıyor...",
                            "Scanning LAN for wireless ADB devices...",
                        ))
                        .small()
                        .color(m3::TEXT_MUTED),
                    );
                } else {
                    let eps = self.mdns_connect.clone();
                    for ep in eps {
                        Frame::new()
                            .fill(m3::SUCCESS_CONTAINER)
                            .stroke(Stroke::new(1.0_f32, m3::SUCCESS.linear_multiply(0.5)))
                            .corner_radius(CornerRadius::same(14))
                            .inner_margin(Margin::same(10))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(
                                    RichText::new(ep.addr())
                                        .font(FontId::monospace(13.0))
                                        .strong()
                                        .color(m3::SUCCESS),
                                );
                                ui.horizontal(|ui| {
                                    if ui
                                        .small_button(lang.pick("Bağlan", "Connect"))
                                        .clicked()
                                    {
                                        let _ = self.cmd_tx.send(WorkerCmd::ConnectWifi {
                                            addr: ep.addr(),
                                            auto_start: false,
                                        });
                                    }
                                    if ui
                                        .small_button(lang.pick(
                                            "▶ Bağlan & Başlat",
                                            "▶ Connect & Start",
                                        ))
                                        .clicked()
                                    {
                                        self.tab = Tab::Shizuku;
                                        let _ = self.cmd_tx.send(WorkerCmd::ConnectWifi {
                                            addr: ep.addr(),
                                            auto_start: true,
                                        });
                                    }
                                });
                            });
                    }
                }

                ui.add_space(8.0);
                ui.separator();
                ui.add_space(6.0);

                ui.label(
                    RichText::new(lang.pick(
                        "Manuel Wi-Fi / TCP Bağlan",
                        "Manual Wi-Fi / TCP Connect",
                    ))
                    .font(FontId::proportional(14.5))
                    .strong()
                    .color(m3::TEXT_PRIMARY),
                );
                ui.horizontal(|ui| {
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut self.manual_wifi_addr)
                            .desired_width(175.0)
                            .margin(Margin::symmetric(10, 7))
                            .hint_text("192.168.1.25:5555"),
                    );
                    let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if ui
                        .add(
                            egui::Button::new(lang.pick("Bağlan", "Connect"))
                                .corner_radius(CornerRadius::same(14))
                                .min_size(Vec2::new(72.0, 32.0)),
                        )
                        .clicked()
                        || enter
                    {
                        let addr = self.manual_wifi_addr.clone();
                        let _ = self.cmd_tx.send(WorkerCmd::ConnectWifi {
                            addr,
                            auto_start: true,
                        });
                    }
                });
            });
    }

    fn render_bottom_log(&mut self, ctx: &egui::Context) {
        let lang = self.lang;
        egui::TopBottomPanel::bottom("log_panel")
            .default_height(150.0)
            .min_height(110.0)
            .resizable(true)
            .frame(
                Frame::new()
                    .fill(m3::CODE_BG)
                    .inner_margin(Margin::symmetric(16, 10))
                    .stroke(Stroke::new(1.0_f32, m3::OUTLINE)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(lang.pick("Çıktı & Log", "Output & Log"))
                            .font(FontId::proportional(13.0))
                            .strong()
                            .color(m3::TEXT_SECONDARY),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .small_button(lang.pick("Temizle", "Clear"))
                            .clicked()
                        {
                            self.logs.clear();
                        }
                        if ui
                            .small_button(lang.pick("Kopyala", "Copy"))
                            .clicked()
                        {
                            let all = self
                                .logs
                                .iter()
                                .map(|l| l.text.as_str())
                                .collect::<Vec<_>>()
                                .join("\n");
                            ctx.copy_text(all);
                        }
                    });
                });
                ui.add_space(4.0);
                egui::ScrollArea::vertical()
                    .stick_to_bottom(true)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for entry in &self.logs {
                            let col = match entry.level {
                                LogLevel::Ok => m3::SUCCESS,
                                LogLevel::Err => m3::ERROR,
                                LogLevel::Cmd => m3::INFO,
                                LogLevel::Info => m3::TEXT_SECONDARY,
                            };
                            ui.label(
                                RichText::new(&entry.text)
                                    .font(FontId::monospace(12.0))
                                    .color(col),
                            );
                        }
                    });
            });
    }

    fn render_shizuku_tab(&mut self, ui: &mut egui::Ui) {
        let lang = self.lang;
        let Some(dev) = self.selected_device.clone() else {
            ui.add_space(16.0);
            m3_card(ui, |ui| {
                ui.label(
                    RichText::new(lang.pick(
                        "Soldan bir USB/Wi-Fi cihazı seç veya 'QR & Kablosuz' sekmesinden telefonunu eşleştir.",
                        "Select a USB/Wi-Fi device on the left, or pair your phone in the 'QR & Wireless' tab.",
                    ))
                    .color(m3::TEXT_SECONDARY),
                );
            });
            return;
        };

        m3_card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(&self.selected_model)
                        .font(FontId::proportional(20.0))
                        .strong()
                        .color(m3::TEXT_PRIMARY),
                );
                Frame::new()
                    .fill(m3::SURFACE_HIGH)
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Margin::symmetric(8, 3))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(dev.kind.badge())
                                .font(FontId::proportional(11.5))
                                .strong()
                                .color(m3::INFO),
                        );
                    });
            });
            ui.label(
                RichText::new(format!(
                    "{}: {}   |   ABI: {}",
                    lang.pick("Seri / Adres", "Serial / Addr"),
                    dev.subtitle,
                    if self.selected_abi.is_empty() {
                        "-"
                    } else {
                        &self.selected_abi
                    }
                ))
                .small()
                .color(m3::TEXT_SECONDARY),
            );
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                if m3_primary_button(
                    ui,
                    lang.pick("▶  Shizuku+ Başlat (Oto)", "▶  Start Shizuku+ (Auto)"),
                    m3::SUCCESS_FILL,
                )
                .clicked()
                {
                    let _ = self.cmd_tx.send(WorkerCmd::AutoStart(dev.clone()));
                }

                if m3_tonal_button(
                    ui,
                    lang.pick(
                        "↻ Yeniden Başlat / Çökme Düzelt",
                        "↻ Restart / Fix Crash",
                    ),
                )
                .clicked()
                {
                    let _ = self.cmd_tx.send(WorkerCmd::RestartShizuku(dev.clone()));
                }

                if dev.kind == DeviceKind::Usb
                    && self.has_adb_cli
                    && m3_tonal_button(
                        ui,
                        lang.pick("TCP 5555 Aç (Wi-Fi)", "Enable TCP 5555 (Wi-Fi)"),
                    )
                    .clicked()
                {
                    let _ = self.cmd_tx.send(WorkerCmd::EnableTcpip(dev.clone()));
                }

                if m3_tonal_button(ui, lang.pick("Durumu Kontrol Et", "Check Status")).clicked() {
                    let _ = self.cmd_tx.send(WorkerCmd::Inspect(dev.clone()));
                }
            });
        });

        ui.add_space(12.0);
        ui.label(
            RichText::new(lang.pick(
                "Algılanan Shizuku / Fork Başlatma Yöntemleri",
                "Detected Shizuku / Fork Start Methods",
            ))
            .font(FontId::proportional(15.0))
            .strong()
            .color(m3::TEXT_PRIMARY),
        );

        if self.methods.is_empty() {
            m3_card(ui, |ui| {
                ui.label(
                    RichText::new(lang.pick(
                        "Yöntem bulunamadı. Telefonda Shizuku / Shizuku+ uygulamasını bir kez açıp 'Durumu Kontrol Et' butonuna bas.",
                        "No methods found. Open Shizuku / Shizuku+ once on your phone and click 'Check Status'.",
                    ))
                    .color(m3::TEXT_SECONDARY),
                );
            });
        } else {
            egui::ScrollArea::vertical()
                .id_salt("methods_scroll")
                .show(ui, |ui| {
                    let methods = self.methods.clone();
                    for (idx, m) in methods.iter().enumerate() {
                        m3_card(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(m.label())
                                        .font(FontId::proportional(14.5))
                                        .strong()
                                        .color(m3::ON_PRIMARY_CONTAINER),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui
                                            .add(
                                                egui::Button::new(
                                                    RichText::new(lang.pick("▶ Çalıştır", "▶ Run"))
                                                        .strong()
                                                        .color(m3::ON_PRIMARY_CONTAINER),
                                                )
                                                .fill(m3::PRIMARY_CONTAINER)
                                                .stroke(Stroke::new(1.0_f32, m3::PRIMARY))
                                                .corner_radius(CornerRadius::same(16))
                                                .min_size(Vec2::new(88.0, 30.0)),
                                            )
                                            .clicked()
                                        {
                                            let _ = self
                                                .cmd_tx
                                                .send(WorkerCmd::StartMethod(dev.clone(), idx));
                                        }
                                    },
                                );
                            });
                            ui.add_space(4.0);
                            Frame::new()
                                .fill(m3::CODE_BG)
                                .stroke(Stroke::new(1.0_f32, m3::OUTLINE))
                                .corner_radius(CornerRadius::same(10))
                                .inner_margin(Margin::symmetric(10, 8))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.label(
                                        RichText::new(&m.command)
                                            .font(FontId::monospace(11.5))
                                            .color(m3::TEXT_SECONDARY),
                                    );
                                });
                        });
                        ui.add_space(4.0);
                    }
                });
        }
    }

    fn render_addons_tab(&mut self, ui: &mut egui::Ui) {
        let lang = self.lang;
        let Some(dev) = self.selected_device.clone() else {
            ui.add_space(16.0);
            m3_card(ui, |ui| {
                ui.label(
                    RichText::new(lang.pick(
                        "Dhizuku ve eklentileri görmek için soldan bir cihaz seç.",
                        "Select a device on the left to manage Dhizuku and ADB addons.",
                    ))
                    .color(m3::TEXT_SECONDARY),
                );
            });
            return;
        };

        egui::ScrollArea::vertical()
            .id_salt("addons_scroll")
            .show(ui, |ui| {
                // Device Owner status card
                m3_card(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Device Owner")
                                .font(FontId::proportional(14.5))
                                .strong()
                                .color(m3::TEXT_PRIMARY),
                        );
                        ui.add_space(6.0);
                        match &self.device_owner {
                            Some(owner) => {
                                status_pill(ui, m3::SUCCESS, m3::SUCCESS_CONTAINER, owner);
                            }
                            None => {
                                status_pill(
                                    ui,
                                    m3::TEXT_MUTED,
                                    m3::CODE_BG,
                                    lang.pick("Ayarlı değil", "Not set"),
                                );
                            }
                        }
                    });
                });

                ui.add_space(8.0);
                ui.label(
                    RichText::new(lang.pick(
                        "Telefonda Kurulu Eklentiler (Dhizuku, Brevent, Hail, vb.)",
                        "Installed Addons on Device (Dhizuku, Brevent, Hail, etc.)",
                    ))
                    .font(FontId::proportional(15.0))
                    .strong()
                    .color(m3::TEXT_PRIMARY),
                );

                if self.plugins.is_empty() {
                    m3_card(ui, |ui| {
                        ui.label(
                            RichText::new(lang.pick(
                                "Desteklenen ek uygulama kurulu görünmüyor. Aşağıdan desteklenen listeye bakabilir veya özel ADB izni verebilirsin.",
                                "No supported addons detected on this device. See the supported list below or use Custom ADB Permission Grant.",
                            ))
                            .small()
                            .color(m3::TEXT_SECONDARY),
                        );
                    });
                } else {
                    let plugins = self.plugins.clone();
                    for dp in plugins {
                        m3_card(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(dp.spec.name)
                                        .font(FontId::proportional(15.0))
                                        .strong()
                                        .color(m3::TEXT_PRIMARY),
                                );
                                Frame::new()
                                    .fill(m3::INFO_CONTAINER)
                                    .corner_radius(CornerRadius::same(8))
                                    .inner_margin(Margin::symmetric(8, 2))
                                    .show(ui, |ui| {
                                        ui.label(
                                            RichText::new(dp.spec.kind.badge(lang))
                                                .font(FontId::proportional(11.0))
                                                .strong()
                                                .color(m3::INFO),
                                        );
                                    });
                                if let Some(active) = dp.active {
                                    if active {
                                        status_pill(
                                            ui,
                                            m3::SUCCESS,
                                            m3::SUCCESS_CONTAINER,
                                            lang.pick("AKTİF", "ACTIVE"),
                                        );
                                    } else {
                                        status_pill(
                                            ui,
                                            m3::WARN,
                                            m3::CODE_BG,
                                            lang.pick("PASİF", "INACTIVE"),
                                        );
                                    }
                                }
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui
                                            .add(
                                                egui::Button::new(
                                                    RichText::new(lang.pick(
                                                        "▶ Etkinleştir",
                                                        "▶ Activate",
                                                    ))
                                                    .strong()
                                                    .color(m3::ON_PRIMARY_CONTAINER),
                                                )
                                                .fill(m3::PRIMARY_CONTAINER)
                                                .stroke(Stroke::new(1.0_f32, m3::PRIMARY))
                                                .corner_radius(CornerRadius::same(16))
                                                .min_size(Vec2::new(105.0, 30.0)),
                                            )
                                            .clicked()
                                        {
                                            let _ = self.cmd_tx.send(WorkerCmd::RunPlugin(
                                                dev.clone(),
                                                dp.spec.clone(),
                                            ));
                                        }
                                    },
                                );
                            });
                            ui.label(
                                RichText::new(dp.spec.desc(lang))
                                    .small()
                                    .color(m3::TEXT_SECONDARY),
                            );
                            Frame::new()
                                .fill(m3::CODE_BG)
                                .stroke(Stroke::new(1.0_f32, m3::OUTLINE))
                                .corner_radius(CornerRadius::same(10))
                                .inner_margin(Margin::symmetric(10, 7))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.label(
                                        RichText::new(dp.spec.command)
                                            .font(FontId::monospace(11.0))
                                            .color(m3::TEXT_MUTED),
                                    );
                                });
                        });
                        ui.add_space(4.0);
                    }
                }

                ui.add_space(8.0);

                // Custom ADB permission grant card
                m3_card(ui, |ui| {
                    ui.label(
                        RichText::new(lang.pick(
                            "Özel Uygulamaya ADB İzni Ver (pm grant)",
                            "Custom ADB Permission Grant (pm grant)",
                        ))
                        .font(FontId::proportional(14.5))
                        .strong()
                        .color(m3::TEXT_PRIMARY),
                    );
                    ui.horizontal(|ui| {
                        ui.label(lang.pick("Paket adı:", "Package:"));
                        ui.add(
                            egui::TextEdit::singleline(&mut self.custom_pkg)
                                .desired_width(260.0)
                                .margin(Margin::symmetric(10, 7))
                                .hint_text("com.example.app"),
                        );
                    });
                    ui.horizontal_wrapped(|ui| {
                        ui.checkbox(&mut self.perm_write_secure, "WRITE_SECURE_SETTINGS");
                        ui.checkbox(&mut self.perm_dump, "DUMP");
                        ui.checkbox(&mut self.perm_read_logs, "READ_LOGS");
                        ui.checkbox(&mut self.perm_usage, "PACKAGE_USAGE_STATS");
                        ui.checkbox(&mut self.perm_battery, "BATTERY_STATS");
                    });
                    if m3_primary_button(
                        ui,
                        lang.pick("✓  Seçili İzinleri Ver", "✓  Grant Selected Permissions"),
                        m3::PRIMARY,
                    )
                    .clicked()
                    {
                        let mut perms = Vec::new();
                        if self.perm_write_secure {
                            perms.push("android.permission.WRITE_SECURE_SETTINGS");
                        }
                        if self.perm_dump {
                            perms.push("android.permission.DUMP");
                        }
                        if self.perm_read_logs {
                            perms.push("android.permission.READ_LOGS");
                        }
                        if self.perm_usage {
                            perms.push("android.permission.PACKAGE_USAGE_STATS");
                        }
                        if self.perm_battery {
                            perms.push("android.permission.BATTERY_STATS");
                        }
                        if let Some(cmd) = plugins::build_grant_command(&self.custom_pkg, &perms) {
                            let _ = self.cmd_tx.send(WorkerCmd::RunCustomShell {
                                device: dev.clone(),
                                label: format!("pm grant ({})", self.custom_pkg.trim()),
                                command: cmd,
                            });
                        } else {
                            self.logs.push(LogEntry {
                                level: LogLevel::Err,
                                text: lang
                                    .pick(
                                        "Geçerli bir paket adı gir ve en az bir izin seç.",
                                        "Enter a valid package name and select at least one permission.",
                                    )
                                    .into(),
                            });
                        }
                    }
                });

                ui.add_space(6.0);
                egui::CollapsingHeader::new(format!(
                    "{} ({})",
                    lang.pick("Desteklenen Tüm Eklentiler", "All Supported Addons"),
                    SUPPORTED_PLUGINS.len()
                ))
                .default_open(false)
                .show(ui, |ui| {
                    for spec in SUPPORTED_PLUGINS {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(spec.name).strong().color(m3::TEXT_PRIMARY));
                            ui.label(
                                RichText::new(format!("({})", spec.package))
                                    .small()
                                    .color(m3::TEXT_MUTED),
                            );
                        });
                    }
                });
            });
    }

    fn render_qr_tab(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        let lang = self.lang;
        if !self.has_adb_cli {
            Frame::new()
                .fill(m3::ERROR_CONTAINER)
                .stroke(Stroke::new(1.0_f32, m3::ERROR))
                .corner_radius(CornerRadius::same(14))
                .inner_margin(Margin::same(12))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(lang.pick(
                            "QR / Android 11+ Kablosuz Eşleştirme için sistemde `adb.exe` (Android platform-tools) bulunmalıdır.",
                            "Android platform-tools (`adb.exe`) is required for QR / Android 11+ Wireless Pairing.",
                        ))
                        .color(m3::ERROR),
                    );
                });
            ui.add_space(8.0);
        }

        egui::ScrollArea::vertical().show(ui, |ui| {
            m3_card(ui, |ui| {
                ui.horizontal(|ui| {
                    Frame::new()
                        .fill(Color32::WHITE)
                        .corner_radius(CornerRadius::same(16))
                        .inner_margin(Margin::same(8))
                        .show(ui, |ui| {
                            if let Some(ref tex) = self.qr_texture {
                                ui.image((tex.id(), Vec2::splat(216.0)));
                            } else {
                                ui.label("QR error");
                            }
                        });

                    ui.add_space(16.0);

                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new(lang.pick(
                                "QR Kod ile Kablosuz Eşleştir & Başlat",
                                "Wireless Pair & Start via QR Code",
                            ))
                            .font(FontId::proportional(17.0))
                            .strong()
                            .color(m3::TEXT_PRIMARY),
                        );
                        ui.add_space(6.0);
                        ui.label(lang.pick(
                            "1. Telefonda Ayarlar -> Geliştirici Seçenekleri'ni aç.",
                            "1. Open Settings -> Developer Options on your phone.",
                        ));
                        ui.label(lang.pick(
                            "2. Kablosuz hata ayıklama -> 'QR kod ile cihaz eşle'ye dokun.",
                            "2. Tap Wireless Debugging -> 'Pair device with QR code'.",
                        ));
                        ui.label(lang.pick(
                            "3. Kamerayı QR koda tut; eşleşme ve Shizuku+ otomatik başlar.",
                            "3. Scan the QR code; pairing & Shizuku+ start automatically.",
                        ));
                        ui.add_space(10.0);

                        let default_qr_status = lang.pick(
                            "Telefon QR okutmaya hazır (mDNS dinleniyor)...",
                            "Ready to scan QR code (listening on mDNS)...",
                        );
                        let status_text = self.qr_status.as_deref().unwrap_or(default_qr_status);
                        status_pill(ui, m3::INFO, m3::INFO_CONTAINER, status_text);

                        ui.add_space(10.0);
                        if m3_tonal_button(
                            ui,
                            lang.pick("↻ Yeni QR Üret", "↻ New QR Code"),
                        )
                        .clicked()
                        {
                            self.regenerate_qr(ctx);
                        }
                    });
                });
            });

            ui.add_space(10.0);

            m3_card(ui, |ui| {
                ui.label(
                    RichText::new(lang.pick(
                        "Alternatif: 6 Haneli Eşleştirme Kodu ile",
                        "Alternative: Pair with 6-Digit Pairing Code",
                    ))
                    .font(FontId::proportional(15.0))
                    .strong()
                    .color(m3::TEXT_PRIMARY),
                );
                ui.label(
                    RichText::new(lang.pick(
                        "Telefonda 'Eşleştirme koduyla cihaz eşle' açıldığında IP:PORT otomatik algılanır.",
                        "When 'Pair device with pairing code' is open on phone, IP:PORT is auto-detected.",
                    ))
                    .small()
                    .color(m3::TEXT_SECONDARY),
                );

                if !self.mdns_pairing.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(lang.pick("Algılanan eşleştirme:", "Detected pairing:"))
                                .small()
                                .color(m3::SUCCESS),
                        );
                        let eps = self.mdns_pairing.clone();
                        for ep in eps {
                            if ui.small_button(ep.addr()).clicked() {
                                self.pair_addr_input = ep.addr();
                            }
                        }
                    });
                }

                ui.horizontal(|ui| {
                    ui.label("IP:PORT");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.pair_addr_input)
                            .desired_width(180.0)
                            .margin(Margin::symmetric(10, 7))
                            .hint_text("192.168.1.25:37123"),
                    );
                    ui.label(lang.pick("Kod", "Code"));
                    ui.add(
                        egui::TextEdit::singleline(&mut self.pair_code_input)
                            .desired_width(100.0)
                            .margin(Margin::symmetric(10, 7))
                            .hint_text("123456"),
                    );
                    if m3_primary_button(
                        ui,
                        lang.pick("Eşleştir & Başlat", "Pair & Start"),
                        m3::PRIMARY,
                    )
                    .clicked()
                    {
                        let _ = self.cmd_tx.send(WorkerCmd::PairAndAutoStart {
                            pair_addr: self.pair_addr_input.clone(),
                            code: self.pair_code_input.clone(),
                            expected_ip: None,
                        });
                    }
                });
            });
        });
    }
}

impl eframe::App for ShiStartApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_events();
        ctx.request_repaint_after(Duration::from_millis(250));

        self.render_top_bar(ctx);
        self.render_bottom_log(ctx);
        self.render_left_sidebar(ctx);

        let lang = self.lang;
        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(m3::BG_DIM)
                    .inner_margin(Margin::same(18)),
            )
            .show(ctx, |ui| {
                // Material 3 Expressive segmented pill tab bar
                Frame::new()
                    .fill(m3::SURFACE_LOW)
                    .stroke(Stroke::new(1.0_f32, m3::OUTLINE))
                    .corner_radius(CornerRadius::same(22))
                    .inner_margin(Margin::same(5))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            if m3_tab_pill(
                                ui,
                                self.tab == Tab::Shizuku,
                                lang.pick("Shizuku Kontrol", "Shizuku Control"),
                            )
                            .clicked()
                            {
                                self.tab = Tab::Shizuku;
                            }
                            let addon_label = if self.plugins.is_empty() {
                                lang.pick("Dhizuku & Eklentiler", "Dhizuku & Addons")
                                    .to_string()
                            } else {
                                format!(
                                    "{} ({})",
                                    lang.pick("Dhizuku & Eklentiler", "Dhizuku & Addons"),
                                    self.plugins.len()
                                )
                            };
                            if m3_tab_pill(ui, self.tab == Tab::Addons, &addon_label).clicked() {
                                self.tab = Tab::Addons;
                            }
                            if m3_tab_pill(
                                ui,
                                self.tab == Tab::QrPair,
                                lang.pick("QR & Kablosuz", "QR & Wireless"),
                            )
                            .clicked()
                            {
                                self.tab = Tab::QrPair;
                            }
                        });
                    });

                ui.add_space(14.0);

                match self.tab {
                    Tab::Shizuku => self.render_shizuku_tab(ui),
                    Tab::Addons => self.render_addons_tab(ui),
                    Tab::QrPair => self.render_qr_tab(ctx, ui),
                }
            });
    }
}

fn build_qr_texture(ctx: &egui::Context, payload: &str) -> Option<TextureHandle> {
    let (px, rgba) = wifi::render_qr_rgba(payload, 6).ok()?;
    let img = ColorImage::from_rgba_unmultiplied([px, px], &rgba);
    Some(ctx.load_texture("adb_qr", img, TextureOptions::NEAREST))
}

fn load_logo_texture(ctx: &egui::Context) -> Option<TextureHandle> {
    let img = image::load_from_memory(LOGO_PNG).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    let color = ColorImage::from_rgba_unmultiplied([w as usize, h as usize], img.as_raw());
    Some(ctx.load_texture("shistart_logo", color, TextureOptions::LINEAR))
}

fn load_window_icon() -> Option<egui::IconData> {
    let img = image::load_from_memory(LOGO_PNG).ok()?;
    let resized = img.resize_exact(64, 64, image::imageops::FilterType::Lanczos3).to_rgba8();
    Some(egui::IconData {
        rgba: resized.into_raw(),
        width: 64,
        height: 64,
    })
}

fn main() -> eframe::Result<()> {
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("ShiStart — Shizuku & Dhizuku Manager")
        .with_inner_size([1060.0, 700.0])
        .with_min_inner_size([860.0, 580.0]);
    if let Some(icon) = load_window_icon() {
        viewport = viewport.with_icon(Arc::new(icon));
    }

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "ShiStart",
        options,
        Box::new(|cc| Ok(Box::new(ShiStartApp::new(cc)))),
    )
}
