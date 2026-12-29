//! Hibrit ADB arka ucu:
//! - Öncelik: Sistemdeki `adb.exe` (Windows'ta emülatör/Android Studio ile USB çakışması olmaz,
//!   Android 11+ Kablosuz Hata Ayıklama TLS + QR/kod eşleştirme tam desteklenir).
//! - Yedek: Dahili saf Rust `adb_client` (USB + TCP 5555, `adb.exe` kurulu olmasa bile çalışır).

use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::Command;

use adb_client::tcp::ADBTcpDevice;
use adb_client::usb::{find_all_connected_adb_devices, ADBUSBDevice};
use adb_client::ADBDeviceExt;
use anyhow::{anyhow, Context, Result};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceKind {
    Usb,
    Wifi,
    Emulator,
}

impl DeviceKind {
    pub fn badge(self) -> &'static str {
        match self {
            DeviceKind::Usb => "USB",
            DeviceKind::Wifi => "Wi-Fi",
            DeviceKind::Emulator => "Emülatör",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceHandle {
    /// `adb.exe -s <serial>` üzerinden erişilen cihaz
    Cli { serial: String },
    /// Dahili `adb_client` USB cihazı
    DirectUsb { vid: u16, pid: u16 },
    /// Dahili `adb_client` TCP cihazı
    DirectTcp(SocketAddr),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceEntry {
    pub handle: DeviceHandle,
    pub kind: DeviceKind,
    pub display_name: String,
    pub subtitle: String,
    pub online: bool,
}

impl DeviceEntry {
    pub fn id(&self) -> String {
        match &self.handle {
            DeviceHandle::Cli { serial } => format!("cli:{serial}"),
            DeviceHandle::DirectUsb { vid, pid } => format!("usb:{vid:04x}:{pid:04x}"),
            DeviceHandle::DirectTcp(a) => format!("tcp:{a}"),
        }
    }
}

/// Sistemde kullanılabilir `adb` yürütülebilir dosyasını bulur.
pub fn find_adb_binary() -> Option<PathBuf> {
    if run_cmd_raw("adb", &["version"]).is_ok() {
        return Some(PathBuf::from("adb"));
    }
    let mut candidates = vec![PathBuf::from(r"C:\platform-tools\adb.exe")];
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        candidates.push(
            PathBuf::from(local)
                .join("Android")
                .join("Sdk")
                .join("platform-tools")
                .join("adb.exe"),
        );
    }
    if let Ok(sdk) = std::env::var("ANDROID_HOME").or_else(|_| std::env::var("ANDROID_SDK_ROOT")) {
        candidates.push(PathBuf::from(sdk).join("platform-tools").join("adb.exe"));
    }
    candidates.into_iter().find(|p| p.is_file())
}

fn run_cmd_raw(bin: &str, args: &[&str]) -> Result<String> {
    let mut cmd = Command::new(bin);
    cmd.args(args);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let out = cmd
        .output()
        .with_context(|| format!("komut çalıştırılamadı: {bin}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    if !out.status.success() {
        let msg = if !stderr.trim().is_empty() {
            stderr.trim().to_string()
        } else if !stdout.trim().is_empty() {
            stdout.trim().to_string()
        } else {
            format!("çıkış kodu {:?}", out.status.code())
        };
        return Err(anyhow!("{msg}"));
    }
    Ok(if stdout.trim().is_empty() && !stderr.trim().is_empty() {
        stderr.into_owned()
    } else {
        stdout.into_owned()
    })
}

pub struct AdbBackend {
    pub adb_bin: Option<PathBuf>,
}

impl AdbBackend {
    pub fn new() -> Self {
        Self {
            adb_bin: find_adb_binary(),
        }
    }

    pub fn has_cli(&self) -> bool {
        self.adb_bin.is_some()
    }

    fn adb(&self, args: &[&str]) -> Result<String> {
        let bin = self
            .adb_bin
            .as_ref()
            .ok_or_else(|| anyhow!("adb.exe bulunamadı (platform-tools gerekli)"))?;
        run_cmd_raw(&bin.to_string_lossy(), args)
    }

    pub fn list_devices(&self, extra_tcp: &[SocketAddr]) -> Result<Vec<DeviceEntry>> {
        let mut out = Vec::new();
        if self.has_cli() {
            let raw = self.adb(&["devices", "-l"])?;
            out.extend(parse_adb_devices_l(&raw));
        } else if let Ok(list) = find_all_connected_adb_devices() {
            for d in list {
                out.push(DeviceEntry {
                    handle: DeviceHandle::DirectUsb {
                        vid: d.vendor_id,
                        pid: d.product_id,
                    },
                    kind: DeviceKind::Usb,
                    display_name: d.device_description.to_string(),
                    subtitle: format!("{:04x}:{:04x}", d.vendor_id, d.product_id),
                    online: true,
                });
            }
        }

        for addr in extra_tcp {
            let addr_s = addr.to_string();
            let already = out.iter().any(|d| match &d.handle {
                DeviceHandle::Cli { serial } => serial == &addr_s,
                DeviceHandle::DirectTcp(a) => a == addr,
                _ => false,
            });
            if !already {
                out.push(DeviceEntry {
                    handle: DeviceHandle::DirectTcp(*addr),
                    kind: DeviceKind::Wifi,
                    display_name: addr_s.clone(),
                    subtitle: "Doğrudan TCP".into(),
                    online: true,
                });
            }
        }

        // Gerçek telefonlar (USB, Wi-Fi) üstte, emülatörler altta
        out.sort_by_key(|d| match (d.online, d.kind) {
            (true, DeviceKind::Usb) => 0,
            (true, DeviceKind::Wifi) => 1,
            (true, DeviceKind::Emulator) => 2,
            (false, DeviceKind::Usb) => 3,
            (false, DeviceKind::Wifi) => 4,
            (false, DeviceKind::Emulator) => 5,
        });
        Ok(out)
    }

    pub fn shell(&self, handle: &DeviceHandle, command: &str) -> Result<String> {
        match handle {
            DeviceHandle::Cli { serial } => self.adb(&["-s", serial, "shell", command]),
            DeviceHandle::DirectUsb { vid, pid } => {
                let mut dev = ADBUSBDevice::new(*vid, *pid).map_err(|e| {
                    anyhow!(
                        "{e:#} (Windows'ta adb.exe çalışıyorsa USB'yi tutuyor olabilir)"
                    )
                })?;
                let mut buf = Vec::new();
                dev.shell_command(&command.to_string(), Some(&mut buf), None)?;
                Ok(String::from_utf8_lossy(&buf).into_owned())
            }
            DeviceHandle::DirectTcp(addr) => {
                let mut dev = ADBTcpDevice::new(*addr)?;
                let mut buf = Vec::new();
                dev.shell_command(&command.to_string(), Some(&mut buf), None)?;
                Ok(String::from_utf8_lossy(&buf).into_owned())
            }
        }
    }

    pub fn pair(&self, addr: &str, code: &str) -> Result<String> {
        let out = self.adb(&["pair", addr, code])?;
        let lower = out.to_ascii_lowercase();
        if lower.contains("failed") || lower.contains("error") {
            return Err(anyhow!("{}", out.trim()));
        }
        Ok(out.trim().to_string())
    }

    pub fn connect(&self, addr: &str) -> Result<String> {
        if self.has_cli() {
            let out = self.adb(&["connect", addr])?;
            let lower = out.to_ascii_lowercase();
            if lower.contains("failed")
                || lower.contains("cannot connect")
                || lower.contains("unable to connect")
                || lower.contains("refused")
            {
                return Err(anyhow!("{}", out.trim()));
            }
            Ok(out.trim().to_string())
        } else {
            let sock: SocketAddr = addr
                .parse()
                .map_err(|_| anyhow!("Geçersiz IP:PORT formatı: {addr}"))?;
            // Bağlantıyı doğrula
            let _ = ADBTcpDevice::new(sock)?;
            Ok(format!("Doğrudan TCP bağlandı: {sock}"))
        }
    }

    pub fn enable_tcpip(&self, handle: &DeviceHandle, port: u16) -> Result<String> {
        match handle {
            DeviceHandle::Cli { serial } => {
                let p = port.to_string();
                let out = self.adb(&["-s", serial, "tcpip", &p])?;
                Ok(out.trim().to_string())
            }
            _ => Err(anyhow!(
                "tcpip modu için adb.exe üzerinden USB bağlantısı gerekir"
            )),
        }
    }
}

/// `adb devices -l` çıktısını ayrıştırır.
pub fn parse_adb_devices_l(raw: &str) -> Vec<DeviceEntry> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let line = line.trim();
        if line.is_empty()
            || line.starts_with("List of devices")
            || line.starts_with('*')
        {
            continue;
        }
        let mut parts = line.split_whitespace();
        let Some(serial) = parts.next() else {
            continue;
        };
        let Some(state) = parts.next() else {
            continue;
        };

        let mut model: Option<String> = None;
        let mut device: Option<String> = None;
        for tok in parts {
            if let Some(v) = tok.strip_prefix("model:") {
                model = Some(v.replace('_', " "));
            } else if let Some(v) = tok.strip_prefix("device:") {
                device = Some(v.to_string());
            }
        }

        let kind = if serial.starts_with("emulator-") {
            DeviceKind::Emulator
        } else if serial.contains(':') || serial.contains("_adb-tls-connect._tcp") {
            DeviceKind::Wifi
        } else {
            DeviceKind::Usb
        };

        let online = state == "device";
        let display_name = model
            .or(device)
            .unwrap_or_else(|| serial.to_string());
        let subtitle = if online {
            serial.to_string()
        } else {
            format!("{serial} ({state})")
        };

        out.push(DeviceEntry {
            handle: DeviceHandle::Cli {
                serial: serial.to_string(),
            },
            kind,
            display_name,
            subtitle,
            online,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_adb_devices_l_usb_wifi_emulator() {
        let sample = "\
List of devices attached
a63fe691               device product:mondrian_global model:23013PC75G device:mondrian transport_id:4
192.168.1.42:5555      device product:mondrian model:POCO_F5_Pro device:mondrian transport_id:7
emulator-5554          device product:sdk_phone64_x86_64 model:Android_SDK_built_for_x86_64 device:emulator64_x86_64 transport_id:3
deadbeef               unauthorized transport_id:9
";
        let list = parse_adb_devices_l(sample);
        assert_eq!(list.len(), 4);
        assert_eq!(list[0].kind, DeviceKind::Usb);
        assert_eq!(list[0].display_name, "23013PC75G");
        assert!(list[0].online);

        assert_eq!(list[1].kind, DeviceKind::Wifi);
        assert_eq!(list[1].display_name, "POCO F5 Pro");

        assert_eq!(list[2].kind, DeviceKind::Emulator);
        assert!(!list[3].online);
    }
}
