//! Wi-Fi mDNS otomatik cihaz keşfi ve Android 11+ QR kod eşleştirme yardımcıları.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::mpsc::Sender;
use std::thread;

use anyhow::{anyhow, Result};
use mdns_sd::{ServiceDaemon, ServiceEvent};
use qrcode::{Color as QrColor, EcLevel, QrCode};
use rand::distributions::Alphanumeric;
use rand::Rng;

/// Android 11+ Kablosuz Hata Ayıklama eşleştirme servisi (QR ve 6 haneli kod).
pub const MDNS_PAIRING: &str = "_adb-tls-pairing._tcp.local.";
/// Android 11+ Kablosuz Hata Ayıklama bağlantı servisi.
pub const MDNS_TLS_CONNECT: &str = "_adb-tls-connect._tcp.local.";
/// Klasik ADB TCP servisi (bazı cihazlar 5555'i duyurur).
pub const MDNS_TCP_CONNECT: &str = "_adb._tcp.local.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredEndpoint {
    pub fullname: String,
    pub service_instance: String,
    pub ip: IpAddr,
    pub port: u16,
    pub is_pairing: bool,
}

impl DiscoveredEndpoint {
    pub fn addr(&self) -> String {
        match self.ip {
            IpAddr::V4(v4) => format!("{v4}:{}", self.port),
            IpAddr::V6(v6) => format!("[{v6}]:{}", self.port),
        }
    }
}

#[derive(Debug, Clone)]
pub enum MdnsUpdate {
    Endpoints {
        connect: Vec<DiscoveredEndpoint>,
        pairing: Vec<DiscoveredEndpoint>,
    },
    Error(String),
}

#[derive(Debug, Clone)]
pub struct QrSession {
    pub service_name: String,
    pub password: String,
    pub payload: String,
}

impl QrSession {
    /// Android Wireless Debugging standart QR biçimi:
    /// `WIFI:T:ADB;S:<service_name>;P:<password>;;`
    pub fn generate() -> Self {
        let mut rng = rand::thread_rng();
        let rand_id: String = (&mut rng)
            .sample_iter(&Alphanumeric)
            .take(10)
            .map(char::from)
            .collect();
        let password: String = (&mut rng)
            .sample_iter(&Alphanumeric)
            .take(10)
            .map(char::from)
            .collect();
        let service_name = format!("ADB_WIFI_{rand_id}");
        let payload = format!("WIFI:T:ADB;S:{service_name};P:{password};;");
        Self {
            service_name,
            password,
            payload,
        }
    }
}

/// QR kod matrisini 4 modül beyaz kenarlıklı (quiet zone) RGBA piksel dizisine çevirir.
pub fn render_qr_rgba(payload: &str, scale: usize) -> Result<(usize, Vec<u8>)> {
    let code = QrCode::with_error_correction_level(payload.as_bytes(), EcLevel::M)
        .map_err(|e| anyhow!("QR üretilemedi: {e}"))?;
    let modules = code.width();
    let quiet = 4usize;
    let total_modules = modules + quiet * 2;
    let px = total_modules * scale;
    let mut rgba = vec![255u8; px * px * 4];

    for y in 0..modules {
        for x in 0..modules {
            if code[(x, y)] == QrColor::Dark {
                let x0 = (x + quiet) * scale;
                let y0 = (y + quiet) * scale;
                for dy in 0..scale {
                    for dx in 0..scale {
                        let idx = ((y0 + dy) * px + (x0 + dx)) * 4;
                        rgba[idx] = 16;
                        rgba[idx + 1] = 18;
                        rgba[idx + 2] = 24;
                        rgba[idx + 3] = 255;
                    }
                }
            }
        }
    }
    Ok((px, rgba))
}

/// Arka planda mDNS tarayıcısını başlatır; bulunan Wi-Fi ADB ve eşleştirme uçlarını gönderir.
pub fn spawn_mdns_watcher(tx: Sender<MdnsUpdate>) {
    thread::spawn(move || {
        let daemon = match ServiceDaemon::new() {
            Ok(d) => d,
            Err(e) => {
                let _ = tx.send(MdnsUpdate::Error(format!("mDNS başlatılamadı: {e}")));
                return;
            }
        };

        let rx_pair = match daemon.browse(MDNS_PAIRING) {
            Ok(r) => r,
            Err(e) => {
                let _ = tx.send(MdnsUpdate::Error(format!("mDNS pairing taraması hatası: {e}")));
                return;
            }
        };
        let rx_tls = daemon.browse(MDNS_TLS_CONNECT).ok();
        let rx_tcp = daemon.browse(MDNS_TCP_CONNECT).ok();

        let mut connect_map: HashMap<String, DiscoveredEndpoint> = HashMap::new();
        let mut pairing_map: HashMap<String, DiscoveredEndpoint> = HashMap::new();

        loop {
            let mut changed = false;

            while let Ok(ev) = rx_pair.try_recv() {
                if apply_event(ev, true, &mut pairing_map) {
                    changed = true;
                }
            }
            if let Some(ref rx) = rx_tls {
                while let Ok(ev) = rx.try_recv() {
                    if apply_event(ev, false, &mut connect_map) {
                        changed = true;
                    }
                }
            }
            if let Some(ref rx) = rx_tcp {
                while let Ok(ev) = rx.try_recv() {
                    if apply_event(ev, false, &mut connect_map) {
                        changed = true;
                    }
                }
            }

            if changed {
                let mut connect: Vec<_> = connect_map.values().cloned().collect();
                connect.sort_by(|a, b| a.addr().cmp(&b.addr()));
                let mut pairing: Vec<_> = pairing_map.values().cloned().collect();
                pairing.sort_by(|a, b| a.addr().cmp(&b.addr()));
                if tx.send(MdnsUpdate::Endpoints { connect, pairing }).is_err() {
                    break;
                }
            }

            thread::sleep(std::time::Duration::from_millis(150));
        }

        let _ = daemon.shutdown();
    });
}

fn apply_event(
    ev: ServiceEvent,
    is_pairing: bool,
    map: &mut HashMap<String, DiscoveredEndpoint>,
) -> bool {
    match ev {
        ServiceEvent::ServiceResolved(info) => {
            let ip = info
                .get_addresses()
                .iter()
                .copied()
                .find(|ip| ip.is_ipv4())
                .or_else(|| info.get_addresses().iter().copied().next());
            let Some(ip) = ip else {
                return false;
            };
            let fullname = info.get_fullname().to_string();
            let instance = fullname
                .split('.')
                .next()
                .unwrap_or(&fullname)
                .to_string();
            let ep = DiscoveredEndpoint {
                fullname: fullname.clone(),
                service_instance: instance,
                ip,
                port: info.get_port(),
                is_pairing,
            };
            map.insert(fullname, ep);
            true
        }
        ServiceEvent::ServiceRemoved(_, fullname) => map.remove(&fullname).is_some(),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qr_payload_matches_android_adb_spec() {
        let q = QrSession::generate();
        assert!(q.payload.starts_with("WIFI:T:ADB;S:ADB_WIFI_"));
        assert!(q.payload.ends_with(";;"));
        assert!(q.payload.contains(&format!(";P:{};;", q.password)));
    }

    #[test]
    fn qr_renders_non_empty_rgba() {
        let q = QrSession::generate();
        let (px, rgba) = render_qr_rgba(&q.payload, 4).unwrap();
        assert!(px > 100);
        assert_eq!(rgba.len(), px * px * 4);
    }
}
