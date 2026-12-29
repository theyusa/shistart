//! Shizuku varyantlarını tespit etme ve başlatma komutlarını üretme.
//! Sadece std kullanır; ADB'den bağımsız olarak test edilebilir.
#![allow(dead_code)]

/// Shizuku sunucu süreçlerinin adları (Shizuku+ ve resmi Shizuku).
pub const SERVER_PROCESSES: &[&str] = &["shizuku_plus_server", "shizuku_server"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub package: String,
    /// base.apk'nin bulunduğu dizin, örn. /data/app/~~xxx==/paket-yyy==
    pub apk_dir: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Shizuku+ için LD_LIBRARY_PATH ile kalıcı TCP modunda (--tcp) başlatma
    NativeTcp,
    /// lib/<abi>/libshizuku.so doğrudan çalıştırılır (yeni Shizuku sürümleri / forklar)
    Native,
    /// /sdcard/Android/data/<paket>/start.sh (klasik yöntem)
    Script,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Method {
    pub package: String,
    pub kind: Kind,
    pub command: String,
}

impl Method {
    pub fn label(&self) -> String {
        let k = match self.kind {
            Kind::NativeTcp => "native+tcp",
            Kind::Native => "native",
            Kind::Script => "start.sh",
        };
        format!("[{k}] {}", self.package)
    }
}

fn is_shizuku_like(pkg: &str) -> bool {
    pkg.to_ascii_lowercase().contains("shizuku")
}

fn is_shizuku_plus(pkg: &str) -> bool {
    pkg.to_ascii_lowercase().contains("plus")
}

/// `pm list packages -f` çıktısından Shizuku benzeri paketleri çıkarır.
/// Satır biçimi: `package:/data/app/~~abc==/pkg-xyz==/base.apk=pkg`
/// Yol içinde '=' geçtiği için paket adı SON '=' ile ayrılır.
pub fn parse_pm_list(out: &str) -> Vec<Candidate> {
    let mut v: Vec<Candidate> = Vec::new();
    for line in out.lines() {
        let Some(rest) = line.trim().strip_prefix("package:") else {
            continue;
        };
        let Some((path, pkg)) = rest.rsplit_once('=') else {
            continue;
        };
        let pkg = pkg.trim();
        if !is_shizuku_like(pkg) || v.iter().any(|c| c.package == pkg) {
            continue;
        }
        let Some((dir, _apk)) = path.rsplit_once('/') else {
            continue;
        };
        v.push(Candidate {
            package: pkg.to_string(),
            apk_dir: dir.to_string(),
        });
    }
    v
}

/// ro.product.cpu.abi değerini APK içindeki lib/ klasör adına çevirir.
pub fn abi_dir(abi: &str) -> &'static str {
    match abi.trim() {
        "arm64-v8a" => "arm64",
        "armeabi-v7a" | "armeabi" => "arm",
        "x86_64" => "x86_64",
        "x86" => "x86",
        _ => "",
    }
}

/// Bir adayın hangi başlatma dosyalarına sahip olduğunu öğrenen kabuk komutu.
pub fn probe_command(c: &Candidate) -> String {
    format!(
        "ls -1 '{dir}'/lib/*/libshizuku.so 2>/dev/null; ls -1 '/sdcard/Android/data/{pkg}/start.sh' 2>/dev/null; true",
        dir = c.apk_dir,
        pkg = c.package
    )
}

/// probe_command çıktısından başlatma yöntemlerini üretir.
pub fn methods_from_probe(c: &Candidate, out: &str, abi: &str) -> Vec<Method> {
    let want = abi_dir(abi);
    let libs: Vec<&str> = out
        .lines()
        .map(str::trim)
        .filter(|l| l.ends_with("/libshizuku.so"))
        .collect();
    let preferred = if want.is_empty() {
        None
    } else {
        let needle = format!("/lib/{want}/");
        libs.iter().find(|l| l.contains(&needle)).copied()
    };
    let mut m = Vec::new();
    if let Some(lib) = preferred.or_else(|| libs.first().copied()) {
        let base_cmd = match lib.rsplit_once('/') {
            Some((lib_dir, _)) => format!("LD_LIBRARY_PATH='{lib_dir}' '{lib}'"),
            None => format!("'{lib}'"),
        };
        if is_shizuku_plus(&c.package) {
            m.push(Method {
                package: c.package.clone(),
                kind: Kind::NativeTcp,
                command: format!("{base_cmd} --tcp"),
            });
        }
        m.push(Method {
            package: c.package.clone(),
            kind: Kind::Native,
            command: base_cmd,
        });
    }
    if out.lines().any(|l| l.trim().ends_with("/start.sh")) {
        m.push(Method {
            package: c.package.clone(),
            kind: Kind::Script,
            command: format!("sh '/sdcard/Android/data/{}/start.sh'", c.package),
        });
    }
    m
}

/// Shizuku+ ve native yöntemler önce denenir (klasik start.sh bazı sürümlerde çalışmıyor).
pub fn sort_methods(m: &mut [Method]) {
    m.sort_by_key(|x| {
        let pkg_rank = if is_shizuku_plus(&x.package) { 0 } else { 1 };
        let kind_rank = match x.kind {
            Kind::NativeTcp => 0,
            Kind::Native => 1,
            Kind::Script => 2,
        };
        (pkg_rank, kind_rank)
    });
}

/// Sunucu çalışıyor mu? Hem Shizuku+ (`shizuku_plus_server`) hem resmi (`shizuku_server`) kontrol edilir.
pub fn status_command() -> String {
    let pidof_chain = SERVER_PROCESSES
        .iter()
        .map(|p| format!("pidof {p} 2>/dev/null"))
        .collect::<Vec<_>>()
        .join(" || ");
    format!("{pidof_chain} || ps -A 2>/dev/null | grep -E '[s]hizuku(_plus)?_server'")
}

/// `pidof` ("1234") veya `ps -A` ("shell 1234 ...") çıktısından PID okur.
pub fn parse_pid(out: &str) -> Option<u32> {
    let mut it = out.split_whitespace();
    let first = it.next()?;
    first.parse().ok().or_else(|| it.next()?.parse().ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PM: &str = "package:/data/app/~~aXKIKLklHNljtUWonZF6TA==/af.shizuku.plus.api-G7TBBBFU2dng5rFevR38hg==/base.apk=af.shizuku.plus.api\n\
package:/data/app/~~zzz==/com.example.app-abc==/base.apk=com.example.app\n\
package:/data/app/~~qqq==/moe.shizuku.privileged.api-www==/base.apk=moe.shizuku.privileged.api\n";

    #[test]
    fn parses_fork_and_official() {
        let c = parse_pm_list(PM);
        assert_eq!(c.len(), 2);
        assert_eq!(c[0].package, "af.shizuku.plus.api");
        assert_eq!(
            c[0].apk_dir,
            "/data/app/~~aXKIKLklHNljtUWonZF6TA==/af.shizuku.plus.api-G7TBBBFU2dng5rFevR38hg=="
        );
        assert_eq!(c[1].package, "moe.shizuku.privileged.api");
    }

    #[test]
    fn native_command_matches_users_working_path() {
        let c = &parse_pm_list(PM)[0];
        let out = format!("{}/lib/arm64/libshizuku.so\n", c.apk_dir);
        let m = methods_from_probe(c, &out, "arm64-v8a");
        assert_eq!(m.len(), 2);
        assert_eq!(m[0].kind, Kind::NativeTcp);
        assert_eq!(
            m[0].command,
            "LD_LIBRARY_PATH='/data/app/~~aXKIKLklHNljtUWonZF6TA==/af.shizuku.plus.api-G7TBBBFU2dng5rFevR38hg==/lib/arm64' '/data/app/~~aXKIKLklHNljtUWonZF6TA==/af.shizuku.plus.api-G7TBBBFU2dng5rFevR38hg==/lib/arm64/libshizuku.so' --tcp"
        );
        assert_eq!(m[1].kind, Kind::Native);
        assert_eq!(
            m[1].command,
            "LD_LIBRARY_PATH='/data/app/~~aXKIKLklHNljtUWonZF6TA==/af.shizuku.plus.api-G7TBBBFU2dng5rFevR38hg==/lib/arm64' '/data/app/~~aXKIKLklHNljtUWonZF6TA==/af.shizuku.plus.api-G7TBBBFU2dng5rFevR38hg==/lib/arm64/libshizuku.so'"
        );
    }

    #[test]
    fn prefers_device_abi_and_adds_script_fallback() {
        let c = &parse_pm_list(PM)[1];
        let out = format!(
            "{d}/lib/arm/libshizuku.so\n{d}/lib/arm64/libshizuku.so\n/sdcard/Android/data/moe.shizuku.privileged.api/start.sh\n",
            d = c.apk_dir
        );
        let mut m = methods_from_probe(c, &out, "arm64-v8a");
        assert!(m[0].command.contains("/lib/arm64/"));
        assert!(m[0].command.starts_with("LD_LIBRARY_PATH='"));
        assert_eq!(
            m[1].command,
            "sh '/sdcard/Android/data/moe.shizuku.privileged.api/start.sh'"
        );
        m.reverse();
        sort_methods(&mut m);
        assert_eq!(m[0].kind, Kind::Native);
    }

    #[test]
    fn sorts_shizuku_plus_before_official() {
        let cands = parse_pm_list(PM);
        let plus = &cands[0];
        let official = &cands[1];
        let mut m = Vec::new();
        m.extend(methods_from_probe(
            official,
            &format!("{}/lib/arm64/libshizuku.so\n", official.apk_dir),
            "arm64-v8a",
        ));
        m.extend(methods_from_probe(
            plus,
            &format!("{}/lib/arm64/libshizuku.so\n", plus.apk_dir),
            "arm64-v8a",
        ));
        sort_methods(&mut m);
        assert_eq!(m[0].package, "af.shizuku.plus.api");
        assert_eq!(m[0].kind, Kind::NativeTcp);
        assert_eq!(m[1].package, "af.shizuku.plus.api");
        assert_eq!(m[1].kind, Kind::Native);
        assert_eq!(m[2].package, "moe.shizuku.privileged.api");
    }

    #[test]
    fn client_apps_without_files_yield_nothing() {
        let c = &parse_pm_list(PM)[0];
        assert!(methods_from_probe(c, "", "arm64-v8a").is_empty());
    }

    #[test]
    fn abi_mapping() {
        assert_eq!(abi_dir("arm64-v8a\n"), "arm64");
        assert_eq!(abi_dir("armeabi-v7a"), "arm");
        assert_eq!(abi_dir("x86_64"), "x86_64");
        assert_eq!(abi_dir("mips"), "");
    }

    #[test]
    fn pid_parsing() {
        assert_eq!(parse_pid("12345\n"), Some(12345));
        assert_eq!(parse_pid("shell  4321  1 0 ... shizuku_server"), Some(4321));
        assert_eq!(
            parse_pid("shell  10813  1 0 ... shizuku_plus_server"),
            Some(10813)
        );
        assert_eq!(parse_pid("pidof: not found"), None);
        assert_eq!(parse_pid(""), None);
    }

    #[test]
    fn status_command_shape() {
        assert_eq!(
            status_command(),
            "pidof shizuku_plus_server 2>/dev/null || pidof shizuku_server 2>/dev/null || ps -A 2>/dev/null | grep -E '[s]hizuku(_plus)?_server'"
        );
    }
}
