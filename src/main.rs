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

// ───────────────────────── Modern Obsidian / Light Theme ─────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Palette {
    dark: bool,
    canvas: Color32,
    panel: Color32,
    card: Color32,
    card_hover: Color32,
    code_bg: Color32,
    border: Color32,
    accent: Color32,
    accent_text: Color32,
    accent_soft: Color32,
    secondary: Color32,
    secondary_soft: Color32,
    text: Color32,
    text_muted: Color32,
    text_subtle: Color32,
    danger: Color32,
    danger_soft: Color32,
    warn: Color32,
}

impl Palette {
    const DARK: Self = Self {
        dark: true,
        canvas: Color32::from_rgb(11, 11, 14),
        panel: Color32::from_rgb(17, 17, 21),
        card: Color32::from_rgb(24, 24, 29),
        card_hover: Color32::from_rgb(33, 33, 40),
        code_bg: Color32::from_rgb(14, 14, 18),
        border: Color32::from_rgb(40, 40, 48),
        accent: Color32::from_rgb(16, 185, 129),       // Emerald 500
        accent_text: Color32::from_rgb(52, 211, 153),  // Emerald 400
        accent_soft: Color32::from_rgb(16, 40, 34),
        secondary: Color32::from_rgb(129, 140, 248),   // Indigo 400
        secondary_soft: Color32::from_rgb(28, 30, 52),
        text: Color32::from_rgb(244, 244, 246),
        text_muted: Color32::from_rgb(161, 161, 170),
        text_subtle: Color32::from_rgb(113, 113, 122),
        danger: Color32::from_rgb(244, 63, 94),
        danger_soft: Color32::from_rgb(44, 20, 28),
        warn: Color32::from_rgb(245, 158, 11),
    };

    const LIGHT: Self = Self {
        dark: false,
        canvas: Color32::from_rgb(244, 245, 248),
        panel: Color32::from_rgb(255, 255, 255),
        card: Color32::from_rgb(255, 255, 255),
        card_hover: Color32::from_rgb(241, 242, 246),
        code_bg: Color32::from_rgb(246, 247, 250),
        border: Color32::from_rgb(228, 228, 232),
        accent: Color32::from_rgb(5, 150, 105),        // Emerald 600
        accent_text: Color32::from_rgb(4, 120, 87),
        accent_soft: Color32::from_rgb(214, 245, 232),
        secondary: Color32::from_rgb(79, 70, 229),     // Indigo 600
        secondary_soft: Color32::from_rgb(232, 234, 254),
        text: Color32::from_rgb(24, 24, 27),
        text_muted: Color32::from_rgb(82, 82, 91),
        text_subtle: Color32::from_rgb(113, 113, 122),
        danger: Color32::from_rgb(225, 29, 72),
        danger_soft: Color32::from_rgb(254, 226, 232),
        warn: Color32::from_rgb(217, 119, 6),
    };
}

fn apply_theme(ctx: &egui::Context, p: Palette) {
    let mut style = (*ctx.style()).clone();
    style.text_styles.insert(TextStyle::Heading, FontId::proportional(19.0));
    style.text_styles.insert(TextStyle::Body, FontId::proportional(13.5));
    style.text_styles.insert(TextStyle::Button, FontId::proportional(13.0));
    style.text_styles.insert(TextStyle::Small, FontId::proportional(11.5));
    style.text_styles.insert(TextStyle::Monospace, FontId::monospace(12.0));

    style.spacing.item_spacing = Vec2::new(8.0, 8.0);
    style.spacing.button_padding = Vec2::new(12.0, 6.0);
    style.spacing.interact_size.y = 30.0;

    let mut v = if p.dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    v.panel_fill = p.canvas;
    v.window_fill = p.panel;
    v.extreme_bg_color = p.code_bg;

    v.widgets.noninteractive.bg_fill = p.card;
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, p.text);
    v.widgets.noninteractive.corner_radius = CornerRadius::same(10);

    v.widgets.inactive.bg_fill = p.card;
    v.widgets.inactive.weak_bg_fill = p.card;
    v.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, p.text);
    v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, p.border);
    v.widgets.inactive.corner_radius = CornerRadius::same(10);

    v.widgets.hovered.bg_fill = p.card_hover;
    v.widgets.hovered.weak_bg_fill = p.card_hover;
    v.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, p.text);
    v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, p.secondary);
    v.widgets.hovered.corner_radius = CornerRadius::same(10);

    v.widgets.active.bg_fill = p.secondary_soft;
    v.widgets.active.fg_stroke = Stroke::new(1.0_f32, p.secondary);
    v.widgets.active.bg_stroke = Stroke::new(1.0_f32, p.secondary);
    v.widgets.active.corner_radius = CornerRadius::same(10);

    v.selection.bg_fill = p.secondary_soft;
    v.selection.stroke = Stroke::new(1.0_f32, p.secondary);

    style.visuals = v;
    ctx.set_style(style);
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
                "adb (Android platform-tools) is required for QR / Wireless pairing."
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
                format!("ADB ready: {} (USB + Wi-Fi + QR)", p.display()),
            );
        } else {
            w.log(
                LogLevel::Info,
                "adb not found — built-in Rust ADB mode active (USB + TCP 5555).",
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

// ───────────────────────── Reusable UI Components ─────────────────────────

fn status_chip(ui: &mut egui::Ui, dot: Color32, bg: Color32, text: &str) {
    Frame::new()
        .fill(bg)
        .corner_radius(CornerRadius::same(14))
        .inner_margin(Margin::symmetric(10, 4))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(8.0), egui::Sense::hover());
                ui.painter().circle_filled(rect.center(), 3.8, dot);
                ui.label(
                    RichText::new(text)
                        .font(FontId::proportional(11.5))
                        .strong()
                        .color(dot),
                );
            });
        });
}

fn clean_card(ui: &mut egui::Ui, p: Palette, add: impl FnOnce(&mut egui::Ui)) {
    Frame::new()
        .fill(p.card)
        .stroke(Stroke::new(1.0_f32, p.border))
        .corner_radius(CornerRadius::same(14))
        .inner_margin(Margin::same(16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
}

fn primary_btn(ui: &mut egui::Ui, p: Palette, label: &str) -> egui::Response {
    ui.add(
        egui::Button::new(
            RichText::new(label)
                .font(FontId::proportional(13.5))
                .strong()
                .color(Color32::WHITE),
        )
        .fill(p.accent)
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(10))
        .min_size(Vec2::new(0.0, 36.0)),
    )
}

fn subtle_btn(ui: &mut egui::Ui, p: Palette, label: &str) -> egui::Response {
    ui.add(
        egui::Button::new(
            RichText::new(label)
                .font(FontId::proportional(13.0))
                .color(p.text),
        )
        .fill(p.card_hover)
        .stroke(Stroke::new(1.0_f32, p.border))
        .corner_radius(CornerRadius::same(10))
        .min_size(Vec2::new(0.0, 36.0)),
    )
}

fn nav_tab(ui: &mut egui::Ui, p: Palette, active: bool, label: &str) -> egui::Response {
    let (fill, text_col) = if active {
        (p.card_hover, p.text)
    } else {
        (Color32::TRANSPARENT, p.text_muted)
    };
    let resp = ui.add(
        egui::Button::new(
            RichText::new(label)
                .font(FontId::proportional(13.5))
                .strong()
                .color(text_col),
        )
        .fill(fill)
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(10))
        .min_size(Vec2::new(0.0, 32.0)),
    );
    if active {
        let r = resp.rect;
        ui.painter().line_segment(
            [
                egui::pos2(r.left() + 12.0, r.bottom() - 1.5),
                egui::pos2(r.right() - 12.0, r.bottom() - 1.5),
            ],
            Stroke::new(2.0_f32, p.accent),
        );
    }
    resp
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
    dark_mode: bool,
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
        apply_theme(&cc.egui_ctx, Palette::DARK);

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
            dark_mode: true,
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

    fn palette(&self) -> Palette {
        if self.dark_mode {
            Palette::DARK
        } else {
            Palette::LIGHT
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
        let p = self.palette();
        let lang = self.lang;
        egui::TopBottomPanel::top("top_bar")
            .frame(
                Frame::new()
                    .fill(p.panel)
                    .inner_margin(Margin::symmetric(18, 12))
                    .stroke(Stroke::new(1.0_f32, p.border)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if let Some(ref tex) = self.logo_texture {
                        ui.add(
                            egui::Image::new((tex.id(), Vec2::splat(28.0)))
                                .corner_radius(CornerRadius::same(7)),
                        );
                    }
                    ui.label(
                        RichText::new("ShiStart")
                            .font(FontId::proportional(18.0))
                            .strong()
                            .color(p.text),
                    );
                    ui.label(
                        RichText::new("1.0")
                            .font(FontId::proportional(11.5))
                            .color(p.text_subtle),
                    );

                    ui.add_space(10.0);

                    if self.selected_device.is_none() {
                        status_chip(
                            ui,
                            p.text_subtle,
                            p.code_bg,
                            lang.pick("Cihaz seçilmedi", "No device"),
                        );
                    } else if let Some(pid) = self.server_pid {
                        let txt = format!(
                            "{} · PID {pid}",
                            lang.pick("Shizuku Aktif", "Shizuku Active")
                        );
                        status_chip(ui, p.accent_text, p.accent_soft, &txt);
                    } else {
                        status_chip(
                            ui,
                            p.danger,
                            p.danger_soft,
                            lang.pick("Shizuku Kapalı", "Shizuku Stopped"),
                        );
                    }

                    if let Some(ref owner) = self.device_owner {
                        if owner.to_ascii_lowercase().contains("dhizuku") {
                            status_chip(
                                ui,
                                p.secondary,
                                p.secondary_soft,
                                lang.pick("Dhizuku Aktif", "Dhizuku Active"),
                            );
                        }
                    }

                    if let Some(ref b) = self.busy {
                        ui.add_space(4.0);
                        ui.spinner();
                        ui.label(RichText::new(b).small().color(p.warn));
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(lang.pick("↻ Yenile", "↻ Refresh"))
                                        .font(FontId::proportional(12.5)),
                                )
                                .corner_radius(CornerRadius::same(8))
                                .min_size(Vec2::new(0.0, 28.0)),
                            )
                            .clicked()
                        {
                            let _ = self.cmd_tx.send(WorkerCmd::Scan);
                        }

                        // Dark / Light toggle
                        let theme_lbl = if self.dark_mode {
                            lang.pick("Açık", "Light")
                        } else {
                            lang.pick("Koyu", "Dark")
                        };
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(theme_lbl)
                                        .font(FontId::proportional(12.0))
                                        .color(p.text_muted),
                                )
                                .corner_radius(CornerRadius::same(8))
                                .min_size(Vec2::new(48.0, 28.0)),
                            )
                            .clicked()
                        {
                            self.dark_mode = !self.dark_mode;
                            apply_theme(ctx, self.palette());
                        }

                        // Segmented TR / EN
                        Frame::new()
                            .fill(p.code_bg)
                            .stroke(Stroke::new(1.0_f32, p.border))
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(Margin::same(2))
                            .show(ui, |ui| {
                                ui.spacing_mut().item_spacing.x = 2.0;
                                for (opt, label) in [(Lang::En, "EN"), (Lang::Tr, "TR")] {
                                    let active = self.lang == opt;
                                    let btn = egui::Button::new(
                                        RichText::new(label)
                                            .font(FontId::proportional(11.5))
                                            .strong()
                                            .color(if active { p.text } else { p.text_subtle }),
                                    )
                                    .fill(if active {
                                        p.card_hover
                                    } else {
                                        Color32::TRANSPARENT
                                    })
                                    .stroke(Stroke::NONE)
                                    .corner_radius(CornerRadius::same(6))
                                    .min_size(Vec2::new(30.0, 22.0));
                                    if ui.add(btn).clicked() {
                                        self.lang = opt;
                                    }
                                }
                            });
                    });
                });
            });
    }

    fn render_left_sidebar(&mut self, ctx: &egui::Context) {
        let p = self.palette();
        let lang = self.lang;
        egui::SidePanel::left("devices_panel")
            .default_width(295.0)
            .min_width(260.0)
            .frame(
                Frame::new()
                    .fill(p.panel)
                    .inner_margin(Margin::same(14))
                    .stroke(Stroke::new(1.0_f32, p.border)),
            )
            .show(ctx, |ui| {
                // Single smooth scroll area for the entire sidebar — zero clipping!
                egui::ScrollArea::vertical()
                    .id_salt("sidebar_full_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(lang.pick("BAĞLI CİHAZLAR", "CONNECTED DEVICES"))
                                .font(FontId::proportional(11.0))
                                .strong()
                                .color(p.text_subtle),
                        );
                        ui.add_space(4.0);

                        if self.devices.is_empty() {
                            Frame::new()
                                .fill(p.code_bg)
                                .corner_radius(CornerRadius::same(10))
                                .inner_margin(Margin::same(12))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.label(
                                        RichText::new(lang.pick(
                                            "Cihaz yok. USB bağla veya QR / Wi-Fi kullan.",
                                            "No devices. Plug in USB or use QR / Wi-Fi.",
                                        ))
                                        .small()
                                        .color(p.text_muted),
                                    );
                                });
                        } else {
                            let selected_id = self.selected_device.as_ref().map(|d| d.id());
                            let devices = self.devices.clone();
                            for dev in devices {
                                let is_sel = selected_id.as_deref() == Some(&dev.id());
                                let fill = if is_sel { p.card_hover } else { p.card };
                                let border = if is_sel {
                                    Stroke::new(1.2_f32, p.secondary)
                                } else {
                                    Stroke::new(1.0_f32, p.border)
                                };

                                let resp = Frame::new()
                                    .fill(fill)
                                    .stroke(border)
                                    .corner_radius(CornerRadius::same(12))
                                    .inner_margin(Margin::symmetric(12, 10))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.horizontal(|ui| {
                                            let (tag_col, tag_bg, tag_txt) = match dev.kind {
                                                DeviceKind::Usb => (p.secondary, p.secondary_soft, "USB"),
                                                DeviceKind::Wifi => (p.accent_text, p.accent_soft, "Wi-Fi"),
                                                DeviceKind::Emulator => (
                                                    p.text_muted,
                                                    p.code_bg,
                                                    lang.pick("Emu", "Emu"),
                                                ),
                                            };
                                            Frame::new()
                                                .fill(tag_bg)
                                                .corner_radius(CornerRadius::same(6))
                                                .inner_margin(Margin::symmetric(6, 2))
                                                .show(ui, |ui| {
                                                    ui.label(
                                                        RichText::new(tag_txt)
                                                            .font(FontId::proportional(10.5))
                                                            .strong()
                                                            .color(tag_col),
                                                    );
                                                });

                                            ui.label(
                                                RichText::new(&dev.display_name)
                                                    .font(FontId::proportional(13.5))
                                                    .strong()
                                                    .color(p.text),
                                            );

                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    if dev.online
                                                        && ui
                                                            .add(
                                                                egui::Button::new(
                                                                    RichText::new("▶")
                                                                        .font(FontId::proportional(11.0))
                                                                        .color(Color32::WHITE),
                                                                )
                                                                .fill(p.accent)
                                                                .stroke(Stroke::NONE)
                                                                .corner_radius(CornerRadius::same(8))
                                                                .min_size(Vec2::new(26.0, 24.0)),
                                                            )
                                                            .on_hover_text(lang.pick(
                                                                "Oto-Başlat",
                                                                "Auto-Start",
                                                            ))
                                                            .clicked()
                                                    {
                                                        self.tab = Tab::Shizuku;
                                                        let _ = self
                                                            .cmd_tx
                                                            .send(WorkerCmd::AutoStart(dev.clone()));
                                                    }
                                                },
                                            );
                                        });

                                        ui.label(
                                            RichText::new(&dev.subtitle)
                                                .font(FontId::monospace(11.0))
                                                .color(p.text_subtle),
                                        );
                                    })
                                    .response;

                                if resp.interact(egui::Sense::click()).clicked() {
                                    let _ = self.cmd_tx.send(WorkerCmd::Inspect(dev.clone()));
                                }
                            }
                        }

                        ui.add_space(14.0);
                        ui.label(
                            RichText::new(lang.pick("WI-FI KEŞİF (mDNS)", "WI-FI DISCOVERY (mDNS)"))
                                .font(FontId::proportional(11.0))
                                .strong()
                                .color(p.text_subtle),
                        );
                        ui.add_space(4.0);

                        if self.mdns_connect.is_empty() {
                            ui.label(
                                RichText::new(lang.pick(
                                    "Ağda kablosuz cihaz bekleniyor...",
                                    "Scanning LAN for wireless devices...",
                                ))
                                .small()
                                .color(p.text_subtle),
                            );
                        } else {
                            let eps = self.mdns_connect.clone();
                            for ep in eps {
                                Frame::new()
                                    .fill(p.accent_soft)
                                    .corner_radius(CornerRadius::same(10))
                                    .inner_margin(Margin::symmetric(10, 8))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                RichText::new(ep.addr())
                                                    .font(FontId::monospace(12.0))
                                                    .strong()
                                                    .color(p.accent_text),
                                            );
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    if ui
                                                        .small_button(lang.pick("▶ Başlat", "▶ Start"))
                                                        .clicked()
                                                    {
                                                        self.tab = Tab::Shizuku;
                                                        let _ = self.cmd_tx.send(
                                                            WorkerCmd::ConnectWifi {
                                                                addr: ep.addr(),
                                                                auto_start: true,
                                                            },
                                                        );
                                                    }
                                                },
                                            );
                                        });
                                    });
                            }
                        }

                        ui.add_space(14.0);
                        ui.label(
                            RichText::new(lang.pick("MANUEL WI-FI / TCP", "MANUAL WI-FI / TCP"))
                                .font(FontId::proportional(11.0))
                                .strong()
                                .color(p.text_subtle),
                        );
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            let resp = ui.add(
                                egui::TextEdit::singleline(&mut self.manual_wifi_addr)
                                    .desired_width(172.0)
                                    .margin(Margin::symmetric(10, 6))
                                    .hint_text("192.168.1.25:5555"),
                            );
                            let enter =
                                resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                            if ui
                                .add(
                                    egui::Button::new(lang.pick("Bağlan", "Connect"))
                                        .corner_radius(CornerRadius::same(8))
                                        .min_size(Vec2::new(66.0, 30.0)),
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
            });
    }

    fn render_bottom_log(&mut self, ctx: &egui::Context) {
        let p = self.palette();
        let lang = self.lang;
        egui::TopBottomPanel::bottom("log_panel")
            .default_height(135.0)
            .min_height(95.0)
            .resizable(true)
            .frame(
                Frame::new()
                    .fill(p.code_bg)
                    .inner_margin(Margin::symmetric(16, 8))
                    .stroke(Stroke::new(1.0_f32, p.border)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(lang.pick("ÇIKTI", "OUTPUT"))
                            .font(FontId::proportional(11.0))
                            .strong()
                            .color(p.text_subtle),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button(lang.pick("Temizle", "Clear")).clicked() {
                            self.logs.clear();
                        }
                        if ui.small_button(lang.pick("Kopyala", "Copy")).clicked() {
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
                ui.add_space(2.0);
                egui::ScrollArea::vertical()
                    .stick_to_bottom(true)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for entry in &self.logs {
                            let col = match entry.level {
                                LogLevel::Ok => p.accent_text,
                                LogLevel::Err => p.danger,
                                LogLevel::Cmd => p.secondary,
                                LogLevel::Info => p.text_muted,
                            };
                            ui.label(
                                RichText::new(&entry.text)
                                    .font(FontId::monospace(11.5))
                                    .color(col),
                            );
                        }
                    });
            });
    }

    fn render_shizuku_tab(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        let p = self.palette();
        let lang = self.lang;
        let Some(dev) = self.selected_device.clone() else {
            clean_card(ui, p, |ui| {
                ui.label(
                    RichText::new(lang.pick(
                        "Soldan bir cihaz seç veya 'QR & Kablosuz' sekmesinden telefonunu eşleştir.",
                        "Select a device on the left, or pair your phone in the 'QR & Wireless' tab.",
                    ))
                    .color(p.text_muted),
                );
            });
            return;
        };

        clean_card(ui, p, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(&self.selected_model)
                        .font(FontId::proportional(20.0))
                        .strong()
                        .color(p.text),
                );
                Frame::new()
                    .fill(p.code_bg)
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::symmetric(8, 3))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(dev.kind.badge())
                                .font(FontId::proportional(11.0))
                                .strong()
                                .color(p.text_muted),
                        );
                    });
            });
            ui.label(
                RichText::new(format!(
                    "{}   ·   ABI {}",
                    dev.subtitle,
                    if self.selected_abi.is_empty() {
                        "-"
                    } else {
                        &self.selected_abi
                    }
                ))
                .font(FontId::monospace(12.0))
                .color(p.text_subtle),
            );
            ui.add_space(10.0);
            ui.horizontal_wrapped(|ui| {
                if primary_btn(
                    ui,
                    p,
                    lang.pick("▶  Shizuku+ Başlat", "▶  Start Shizuku+"),
                )
                .clicked()
                {
                    let _ = self.cmd_tx.send(WorkerCmd::AutoStart(dev.clone()));
                }

                if subtle_btn(
                    ui,
                    p,
                    lang.pick("↻ Yeniden Başlat / Düzelt", "↻ Restart / Fix"),
                )
                .clicked()
                {
                    let _ = self.cmd_tx.send(WorkerCmd::RestartShizuku(dev.clone()));
                }

                if dev.kind == DeviceKind::Usb
                    && self.has_adb_cli
                    && subtle_btn(ui, p, lang.pick("TCP 5555 Aç", "Enable TCP 5555")).clicked()
                {
                    let _ = self.cmd_tx.send(WorkerCmd::EnableTcpip(dev.clone()));
                }

                if subtle_btn(ui, p, lang.pick("Kontrol Et", "Check Status")).clicked() {
                    let _ = self.cmd_tx.send(WorkerCmd::Inspect(dev.clone()));
                }
            });
        });

        ui.add_space(12.0);
        ui.label(
            RichText::new(lang.pick(
                "BAŞLATMA YÖNTEMLERİ",
                "START METHODS",
            ))
            .font(FontId::proportional(11.0))
            .strong()
            .color(p.text_subtle),
        );

        if self.methods.is_empty() {
            clean_card(ui, p, |ui| {
                ui.label(
                    RichText::new(lang.pick(
                        "Yöntem bulunamadı. Telefonda Shizuku / Shizuku+ uygulamasını bir kez açıp 'Kontrol Et' butonuna bas.",
                        "No methods found. Open Shizuku / Shizuku+ once on your phone and click 'Check Status'.",
                    ))
                    .color(p.text_muted),
                );
            });
        } else {
            egui::ScrollArea::vertical()
                .id_salt("methods_scroll")
                .show(ui, |ui| {
                    let methods = self.methods.clone();
                    for (idx, m) in methods.iter().enumerate() {
                        clean_card(ui, p, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(m.label())
                                        .font(FontId::proportional(14.0))
                                        .strong()
                                        .color(p.text),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui
                                            .add(
                                                egui::Button::new(
                                                    RichText::new(lang.pick("▶ Çalıştır", "▶ Run"))
                                                        .font(FontId::proportional(12.5))
                                                        .strong()
                                                        .color(Color32::WHITE),
                                                )
                                                .fill(p.accent)
                                                .stroke(Stroke::NONE)
                                                .corner_radius(CornerRadius::same(8))
                                                .min_size(Vec2::new(78.0, 28.0)),
                                            )
                                            .clicked()
                                        {
                                            let _ = self
                                                .cmd_tx
                                                .send(WorkerCmd::StartMethod(dev.clone(), idx));
                                        }
                                        if ui
                                            .small_button(lang.pick("Kopyala", "Copy"))
                                            .clicked()
                                        {
                                            ctx.copy_text(m.command.clone());
                                        }
                                    },
                                );
                            });
                            ui.add_space(4.0);
                            Frame::new()
                                .fill(p.code_bg)
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(Margin::symmetric(10, 8))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.label(
                                        RichText::new(&m.command)
                                            .font(FontId::monospace(11.5))
                                            .color(p.text_muted),
                                    );
                                });
                        });
                    }
                });
        }
    }

    fn render_addons_tab(&mut self, ui: &mut egui::Ui) {
        let p = self.palette();
        let lang = self.lang;
        let Some(dev) = self.selected_device.clone() else {
            clean_card(ui, p, |ui| {
                ui.label(
                    RichText::new(lang.pick(
                        "Dhizuku ve eklentileri görmek için soldan bir cihaz seç.",
                        "Select a device on the left to manage Dhizuku and ADB addons.",
                    ))
                    .color(p.text_muted),
                );
            });
            return;
        };

        egui::ScrollArea::vertical()
            .id_salt("addons_scroll")
            .show(ui, |ui| {
                clean_card(ui, p, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Device Owner")
                                .font(FontId::proportional(14.0))
                                .strong()
                                .color(p.text),
                        );
                        ui.add_space(6.0);
                        match &self.device_owner {
                            Some(owner) => status_chip(ui, p.accent_text, p.accent_soft, owner),
                            None => status_chip(
                                ui,
                                p.text_subtle,
                                p.code_bg,
                                lang.pick("Ayarlı değil", "Not set"),
                            ),
                        }
                    });
                });

                ui.add_space(8.0);
                ui.label(
                    RichText::new(lang.pick("KURULU EKLENTİLER", "INSTALLED ADDONS"))
                        .font(FontId::proportional(11.0))
                        .strong()
                        .color(p.text_subtle),
                );

                if self.plugins.is_empty() {
                    clean_card(ui, p, |ui| {
                        ui.label(
                            RichText::new(lang.pick(
                                "Desteklenen ek uygulama kurulu görünmüyor. Aşağıdan özel ADB izni verebilirsin.",
                                "No supported addons detected. Use Custom ADB Permission Grant below.",
                            ))
                            .small()
                            .color(p.text_muted),
                        );
                    });
                } else {
                    let plugins = self.plugins.clone();
                    for dp in plugins {
                        clean_card(ui, p, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(dp.spec.name)
                                        .font(FontId::proportional(14.5))
                                        .strong()
                                        .color(p.text),
                                );
                                Frame::new()
                                    .fill(p.secondary_soft)
                                    .corner_radius(CornerRadius::same(6))
                                    .inner_margin(Margin::symmetric(7, 2))
                                    .show(ui, |ui| {
                                        ui.label(
                                            RichText::new(dp.spec.kind.badge(lang))
                                                .font(FontId::proportional(10.5))
                                                .strong()
                                                .color(p.secondary),
                                        );
                                    });
                                if let Some(active) = dp.active {
                                    if active {
                                        status_chip(
                                            ui,
                                            p.accent_text,
                                            p.accent_soft,
                                            lang.pick("Aktif", "Active"),
                                        );
                                    } else {
                                        status_chip(
                                            ui,
                                            p.warn,
                                            p.code_bg,
                                            lang.pick("Pasif", "Inactive"),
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
                                                    .font(FontId::proportional(12.5))
                                                    .strong()
                                                    .color(Color32::WHITE),
                                                )
                                                .fill(p.accent)
                                                .stroke(Stroke::NONE)
                                                .corner_radius(CornerRadius::same(8))
                                                .min_size(Vec2::new(92.0, 28.0)),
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
                                    .color(p.text_muted),
                            );
                        });
                    }
                }

                ui.add_space(8.0);
                clean_card(ui, p, |ui| {
                    ui.label(
                        RichText::new(lang.pick(
                            "Özel Uygulamaya ADB İzni Ver (pm grant)",
                            "Custom ADB Permission Grant (pm grant)",
                        ))
                        .font(FontId::proportional(14.0))
                        .strong()
                        .color(p.text),
                    );
                    ui.horizontal(|ui| {
                        ui.label(lang.pick("Paket:", "Package:"));
                        ui.add(
                            egui::TextEdit::singleline(&mut self.custom_pkg)
                                .desired_width(260.0)
                                .margin(Margin::symmetric(10, 6))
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
                    if primary_btn(
                        ui,
                        p,
                        lang.pick("✓  İzinleri Ver", "✓  Grant Permissions"),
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
                            ui.label(RichText::new(spec.name).strong().color(p.text));
                            ui.label(
                                RichText::new(spec.package)
                                    .font(FontId::monospace(11.0))
                                    .color(p.text_subtle),
                            );
                        });
                    }
                });
            });
    }

    fn render_qr_tab(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        let p = self.palette();
        let lang = self.lang;
        if !self.has_adb_cli {
            Frame::new()
                .fill(p.danger_soft)
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin::same(12))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(lang.pick(
                            "QR / Android 11+ Kablosuz Eşleştirme için sistemde `adb` (Android platform-tools) bulunmalıdır.",
                            "Android platform-tools (`adb`) is required for QR / Android 11+ Wireless Pairing.",
                        ))
                        .color(p.danger),
                    );
                });
            ui.add_space(6.0);
        }

        egui::ScrollArea::vertical().show(ui, |ui| {
            clean_card(ui, p, |ui| {
                ui.horizontal(|ui| {
                    Frame::new()
                        .fill(Color32::WHITE)
                        .corner_radius(CornerRadius::same(14))
                        .inner_margin(Margin::same(8))
                        .show(ui, |ui| {
                            if let Some(ref tex) = self.qr_texture {
                                ui.image((tex.id(), Vec2::splat(204.0)));
                            } else {
                                ui.label("QR error");
                            }
                        });

                    ui.add_space(16.0);

                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new(lang.pick(
                                "QR Kod ile Kablosuz Eşleştir",
                                "Wireless Pair via QR Code",
                            ))
                            .font(FontId::proportional(16.5))
                            .strong()
                            .color(p.text),
                        );
                        ui.add_space(4.0);
                        ui.label(lang.pick(
                            "1. Ayarlar -> Geliştirici Seçenekleri'ni aç.",
                            "1. Open Settings -> Developer Options.",
                        ));
                        ui.label(lang.pick(
                            "2. Kablosuz hata ayıklama -> 'QR kod ile cihaz eşle'.",
                            "2. Wireless Debugging -> 'Pair device with QR code'.",
                        ));
                        ui.label(lang.pick(
                            "3. QR kodu okut; eşleşme ve Shizuku+ otomatik başlar.",
                            "3. Scan QR; pairing & Shizuku+ start automatically.",
                        ));
                        ui.add_space(8.0);

                        let default_qr_status = lang.pick(
                            "QR okutmaya hazır (mDNS dinleniyor)...",
                            "Ready to scan (listening on mDNS)...",
                        );
                        let status_text = self.qr_status.as_deref().unwrap_or(default_qr_status);
                        status_chip(ui, p.secondary, p.secondary_soft, status_text);

                        ui.add_space(8.0);
                        if subtle_btn(ui, p, lang.pick("↻ Yeni QR Üret", "↻ New QR Code"))
                            .clicked()
                        {
                            self.regenerate_qr(ctx);
                        }
                    });
                });
            });

            ui.add_space(8.0);

            clean_card(ui, p, |ui| {
                ui.label(
                    RichText::new(lang.pick(
                        "6 Haneli Eşleştirme Kodu ile",
                        "Pair with 6-Digit Code",
                    ))
                    .font(FontId::proportional(14.5))
                    .strong()
                    .color(p.text),
                );
                ui.label(
                    RichText::new(lang.pick(
                        "Telefonda eşleştirme ekranı açıldığında IP:PORT otomatik algılanır.",
                        "IP:PORT is auto-detected when the pairing dialog is open on your phone.",
                    ))
                    .small()
                    .color(p.text_muted),
                );

                if !self.mdns_pairing.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(lang.pick("Algılanan:", "Detected:"))
                                .small()
                                .color(p.accent_text),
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
                            .desired_width(175.0)
                            .margin(Margin::symmetric(10, 6))
                            .hint_text("192.168.1.25:37123"),
                    );
                    ui.label(lang.pick("Kod", "Code"));
                    ui.add(
                        egui::TextEdit::singleline(&mut self.pair_code_input)
                            .desired_width(96.0)
                            .margin(Margin::symmetric(10, 6))
                            .hint_text("123456"),
                    );
                    if primary_btn(
                        ui,
                        p,
                        lang.pick("Eşleştir & Başlat", "Pair & Start"),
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

        let p = self.palette();
        let lang = self.lang;
        egui::CentralPanel::default()
            .frame(Frame::new().fill(p.canvas).inner_margin(Margin::same(18)))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if nav_tab(
                        ui,
                        p,
                        self.tab == Tab::Shizuku,
                        lang.pick("Shizuku", "Shizuku"),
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
                    if nav_tab(ui, p, self.tab == Tab::Addons, &addon_label).clicked() {
                        self.tab = Tab::Addons;
                    }
                    if nav_tab(
                        ui,
                        p,
                        self.tab == Tab::QrPair,
                        lang.pick("QR & Kablosuz", "QR & Wireless"),
                    )
                    .clicked()
                    {
                        self.tab = Tab::QrPair;
                    }
                });
                ui.separator();
                ui.add_space(10.0);

                match self.tab {
                    Tab::Shizuku => self.render_shizuku_tab(ctx, ui),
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
    let resized = img
        .resize_exact(64, 64, image::imageops::FilterType::Lanczos3)
        .to_rgba8();
    Some(egui::IconData {
        rgba: resized.into_raw(),
        width: 64,
        height: 64,
    })
}

fn main() -> eframe::Result<()> {
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("ShiStart — Shizuku & Dhizuku Manager")
        .with_inner_size([1040.0, 680.0])
        .with_min_inner_size([840.0, 560.0]);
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
