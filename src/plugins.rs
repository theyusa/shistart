//! Dhizuku ve diğer popüler ADB / Shizuku ekosistemi eklentileri.
//! `pm list packages -f` çıktısından kurulu olanları otomatik tespit eder.

use crate::i18n::Lang;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PluginKind {
    /// Android Device Owner (`dpm set-device-owner ...`)
    DeviceOwner,
    /// Arka plan servisi / script başlatıcı (`sh ...`)
    Daemon,
    /// ADB ile özel izin verme (`pm grant ...`)
    PermissionGrant,
}

impl PluginKind {
    pub fn badge(self, lang: Lang) -> &'static str {
        match self {
            PluginKind::DeviceOwner => "Device Owner",
            PluginKind::Daemon => lang.pick("Servis", "Daemon"),
            PluginKind::PermissionGrant => lang.pick("ADB İzni", "ADB Grant"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginSpec {
    pub id: &'static str,
    pub name: &'static str,
    pub package: &'static str,
    pub kind: PluginKind,
    pub desc_tr: &'static str,
    pub desc_en: &'static str,
    pub command: &'static str,
    pub status_cmd: Option<&'static str>,
    pub status_match: Option<&'static str>,
}

impl PluginSpec {
    pub fn desc(&self, lang: Lang) -> &'static str {
        lang.pick(self.desc_tr, self.desc_en)
    }
}

/// Desteklenen tüm Dhizuku ve ADB eklentileri.
pub const SUPPORTED_PLUGINS: &[PluginSpec] = &[
    PluginSpec {
        id: "dhizuku",
        name: "Dhizuku",
        package: "com.rosan.dhizuku",
        kind: PluginKind::DeviceOwner,
        desc_tr: "Dhizuku'yu Device Owner olarak etkinleştirir (cihazda hesap olmaması gerekebilir).",
        desc_en: "Activates Dhizuku as Android Device Owner (requires no user accounts on device).",
        command: "dpm set-device-owner com.rosan.dhizuku/.server.DhizukuDAReceiver",
        status_cmd: Some("dumpsys device_policy 2>/dev/null | grep -i 'com.rosan.dhizuku'"),
        status_match: Some("com.rosan.dhizuku"),
    },
    PluginSpec {
        id: "brevent",
        name: "Brevent",
        package: "me.piebridge.brevent",
        kind: PluginKind::Daemon,
        desc_tr: "Brevent arka plan sunucusunu ADB üzerinden başlatır.",
        desc_en: "Starts the Brevent background server via ADB.",
        command: "sh /data/data/me.piebridge.brevent/brevent.sh",
        status_cmd: Some("pidof brevent_server 2>/dev/null || ps -A 2>/dev/null | grep '[b]revent_server'"),
        status_match: None,
    },
    PluginSpec {
        id: "hail",
        name: "Hail (Device Owner)",
        package: "com.aistra.hail",
        kind: PluginKind::DeviceOwner,
        desc_tr: "Hail uygulamasını Device Owner modunda etkinleştirir.",
        desc_en: "Activates Hail in Device Owner mode for freezing apps.",
        command: "dpm set-device-owner com.aistra.hail/.receiver.DeviceAdminReceiver",
        status_cmd: Some("dumpsys device_policy 2>/dev/null | grep -i 'com.aistra.hail'"),
        status_match: Some("com.aistra.hail"),
    },
    PluginSpec {
        id: "icebox",
        name: "Ice Box (Device Owner)",
        package: "com.catchingnow.icebox",
        kind: PluginKind::DeviceOwner,
        desc_tr: "Ice Box uygulamasını Device Owner olarak ayarlar.",
        desc_en: "Sets Ice Box as Device Owner.",
        command: "dpm set-device-owner com.catchingnow.icebox/.receiver.DPMReceiver",
        status_cmd: Some("dumpsys device_policy 2>/dev/null | grep -i 'com.catchingnow.icebox'"),
        status_match: Some("com.catchingnow.icebox"),
    },
    PluginSpec {
        id: "appops",
        name: "App Ops (Starter)",
        package: "rikka.appops",
        kind: PluginKind::Daemon,
        desc_tr: "Rikka App Ops bağımsız ADB başlatıcısını çalıştırır.",
        desc_en: "Runs Rikka App Ops standalone ADB starter script.",
        command: "sh /sdcard/Android/data/rikka.appops/start.sh",
        status_cmd: None,
        status_match: None,
    },
    PluginSpec {
        id: "batteryguru",
        name: "Battery Guru",
        package: "com.paget96.batteryguru",
        kind: PluginKind::PermissionGrant,
        desc_tr: "BATTERY_STATS, DUMP, PACKAGE_USAGE_STATS ve WRITE_SECURE_SETTINGS izinlerini verir.",
        desc_en: "Grants BATTERY_STATS, DUMP, PACKAGE_USAGE_STATS & WRITE_SECURE_SETTINGS.",
        command: "pm grant com.paget96.batteryguru android.permission.BATTERY_STATS && pm grant com.paget96.batteryguru android.permission.DUMP && pm grant com.paget96.batteryguru android.permission.PACKAGE_USAGE_STATS && pm grant com.paget96.batteryguru android.permission.WRITE_SECURE_SETTINGS",
        status_cmd: None,
        status_match: None,
    },
    PluginSpec {
        id: "bbs_xda",
        name: "BetterBatteryStats (XDA)",
        package: "com.asksven.betterbatterystats_xdaedition",
        kind: PluginKind::PermissionGrant,
        desc_tr: "Pil istatistikleri için BATTERY_STATS, DUMP ve USAGE_STATS izinlerini verir.",
        desc_en: "Grants BATTERY_STATS, DUMP & PACKAGE_USAGE_STATS permissions.",
        command: "pm grant com.asksven.betterbatterystats_xdaedition android.permission.BATTERY_STATS && pm grant com.asksven.betterbatterystats_xdaedition android.permission.DUMP && pm grant com.asksven.betterbatterystats_xdaedition android.permission.PACKAGE_USAGE_STATS",
        status_cmd: None,
        status_match: None,
    },
    PluginSpec {
        id: "bbs",
        name: "BetterBatteryStats",
        package: "com.asksven.betterbatterystats",
        kind: PluginKind::PermissionGrant,
        desc_tr: "Pil istatistikleri için BATTERY_STATS, DUMP ve USAGE_STATS izinlerini verir.",
        desc_en: "Grants BATTERY_STATS, DUMP & PACKAGE_USAGE_STATS permissions.",
        command: "pm grant com.asksven.betterbatterystats android.permission.BATTERY_STATS && pm grant com.asksven.betterbatterystats android.permission.DUMP && pm grant com.asksven.betterbatterystats android.permission.PACKAGE_USAGE_STATS",
        status_cmd: None,
        status_match: None,
    },
    PluginSpec {
        id: "systemuituner",
        name: "SystemUI Tuner",
        package: "com.zacharee1.systemuituner",
        kind: PluginKind::PermissionGrant,
        desc_tr: "WRITE_SECURE_SETTINGS, DUMP ve PACKAGE_USAGE_STATS izinlerini verir.",
        desc_en: "Grants WRITE_SECURE_SETTINGS, DUMP & PACKAGE_USAGE_STATS.",
        command: "pm grant com.zacharee1.systemuituner android.permission.WRITE_SECURE_SETTINGS && pm grant com.zacharee1.systemuituner android.permission.DUMP && pm grant com.zacharee1.systemuituner android.permission.PACKAGE_USAGE_STATS",
        status_cmd: None,
        status_match: None,
    },
    PluginSpec {
        id: "tasker",
        name: "Tasker",
        package: "net.dinglisch.android.taskerm",
        kind: PluginKind::PermissionGrant,
        desc_tr: "Tasker için WRITE_SECURE_SETTINGS, READ_LOGS ve DUMP izinlerini verir.",
        desc_en: "Grants WRITE_SECURE_SETTINGS, READ_LOGS & DUMP to Tasker.",
        command: "pm grant net.dinglisch.android.taskerm android.permission.WRITE_SECURE_SETTINGS && pm grant net.dinglisch.android.taskerm android.permission.READ_LOGS && pm grant net.dinglisch.android.taskerm android.permission.DUMP",
        status_cmd: None,
        status_match: None,
    },
    PluginSpec {
        id: "macrodroid",
        name: "MacroDroid",
        package: "com.arlosoft.macrodroid",
        kind: PluginKind::PermissionGrant,
        desc_tr: "MacroDroid için WRITE_SECURE_SETTINGS, READ_LOGS ve DUMP izinlerini verir.",
        desc_en: "Grants WRITE_SECURE_SETTINGS, READ_LOGS & DUMP to MacroDroid.",
        command: "pm grant com.arlosoft.macrodroid android.permission.WRITE_SECURE_SETTINGS && pm grant com.arlosoft.macrodroid android.permission.READ_LOGS && pm grant com.arlosoft.macrodroid android.permission.DUMP",
        status_cmd: None,
        status_match: None,
    },
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedPlugin {
    pub spec: PluginSpec,
    pub active: Option<bool>,
}

/// `pm list packages -f` çıktısında kurulu olan destekli eklentileri bulur.
pub fn detect_installed_plugins(pm_list: &str) -> Vec<PluginSpec> {
    let mut pkgs: Vec<&str> = Vec::new();
    for line in pm_list.lines() {
        let Some(rest) = line.trim().strip_prefix("package:") else {
            continue;
        };
        if let Some((_path, pkg)) = rest.rsplit_once('=') {
            pkgs.push(pkg.trim());
        }
    }
    SUPPORTED_PLUGINS
        .iter()
        .filter(|spec| pkgs.contains(&spec.package))
        .cloned()
        .collect()
}

/// `dumpsys device_policy` çıktısından aktif Device Owner paketini okur.
pub fn parse_device_owner(dumpsys_out: &str) -> Option<String> {
    let mut in_block = false;
    for line in dumpsys_out.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("Device Owner:") {
            in_block = true;
            continue;
        }
        if in_block {
            if let Some(rest) = trimmed.strip_prefix("admin=ComponentInfo{") {
                if let Some((comp, _)) = rest.split_once('}') {
                    return Some(comp.to_string());
                }
            }
            if trimmed.starts_with("Profile Owner") || trimmed.is_empty() {
                in_block = false;
            }
        }
    }
    None
}

/// Paket adı için güvenli karakter doğrulaması (`pm grant` enjeksiyonunu önler).
pub fn is_valid_package_name(pkg: &str) -> bool {
    !pkg.is_empty()
        && pkg.contains('.')
        && pkg
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_')
}

/// Verilen paket adına yaygın ADB izinlerini veren kabuk komutunu üretir.
pub fn build_grant_command(pkg: &str, perms: &[&str]) -> Option<String> {
    let pkg = pkg.trim();
    if !is_valid_package_name(pkg) || perms.is_empty() {
        return None;
    }
    let parts: Vec<String> = perms
        .iter()
        .map(|p| format!("pm grant {pkg} {p}"))
        .collect();
    Some(parts.join(" ; "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_dhizuku_and_other_plugins() {
        let pm = "\
package:/data/app/~~aaa==/com.rosan.dhizuku-111==/base.apk=com.rosan.dhizuku
package:/data/app/~~bbb==/me.piebridge.brevent-222==/base.apk=me.piebridge.brevent
package:/data/app/~~ccc==/com.example.unrelated-333==/base.apk=com.example.unrelated
";
        let found = detect_installed_plugins(pm);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].id, "dhizuku");
        assert_eq!(found[1].id, "brevent");
    }

    #[test]
    fn parses_device_owner_from_dumpsys() {
        let out = "\
  Device Owner:
    admin=ComponentInfo{com.rosan.dhizuku/com.rosan.dhizuku.server.DhizukuDAReceiver}
    name=Dhizuku
";
        assert_eq!(
            parse_device_owner(out).as_deref(),
            Some("com.rosan.dhizuku/com.rosan.dhizuku.server.DhizukuDAReceiver")
        );
    }

    #[test]
    fn validates_package_and_builds_grant() {
        assert!(is_valid_package_name("com.example.app_1"));
        assert!(!is_valid_package_name("bad;rm -rf /"));
        assert!(!is_valid_package_name("nodot"));
        let cmd = build_grant_command(
            "com.example.app",
            &["android.permission.WRITE_SECURE_SETTINGS"],
        )
        .unwrap();
        assert_eq!(
            cmd,
            "pm grant com.example.app android.permission.WRITE_SECURE_SETTINGS"
        );
    }
}
