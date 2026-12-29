<p align="center">
  <img src="assets/logo.png" width="128" height="128" alt="ShiStart Logo" />
</p>

<h1 align="center">ShiStart</h1>

<p align="center">
  <strong>Shizuku, Shizuku+, Dhizuku ve Android ADB Eklentileri için modern masaüstü başlatıcı</strong><br />
  USB · Wi-Fi (mDNS Otomatik Keşif) · Android 11+ QR Eşleştirme · Çift Dil (TR / EN)
</p>

<p align="center">
  <a href="README.md">🇬🇧 English README</a> •
  <a href="#özellikler">Özellikler</a> •
  <a href="#desteklenen-eklentiler">Desteklenen Eklentiler</a> •
  <a href="#kaynaktan-derleme">Derleme</a> •
  <a href="LICENSE">MIT Lisansı</a>
</p>

---

## Özellikler

- **Shizuku, Shizuku+ ve Fork Otomatik Başlatıcı:** Kurulu Shizuku sürümlerini (`af.shizuku.plus.api`, `moe.shizuku.privileged.api` ve forkları) otomatik algılar; doğru ABI, `LD_LIBRARY_PATH`, `--tcp` ve `start.sh` komutlarını üretir; hem `shizuku_plus_server` hem `shizuku_server` PID durumunu canlı izler.
- **Çökme / Keystore Kurtarma:** Tek tıkla **Yeniden Başlat / Çökme Düzelt** butonu takılı kalan sunucu süreçlerini kapatıp temiz başlatır.
- **USB + Wi-Fi (mDNS) + QR Kod Eşleştirme:**
  - **USB:** Hibrit ADB motoru (Windows'ta emülatör/Android Studio çakışmasını önlemek için sistemdeki `adb.exe`'yi kullanır; yoksa dahili saf Rust `adb_client` yedeğine geçer).
  - **Wi-Fi Otomatik Keşif (mDNS):** Aynı ağdaki Kablosuz Hata Ayıklama açık telefonları (`_adb-tls-connect._tcp` ve `_adb._tcp`) IP yazmadan otomatik listeler.
  - **Android 11+ QR Eşleştirme:** Ekranda keskin QR kod (`WIFI:T:ADB;...`) gösterir, telefonu okuttuğunda otomatik eşleştirip bağlanır ve Shizuku+'ı başlatır. Alternatif **6 haneli kod** desteği de vardır.
  - **Tek Tık TCP 5555:** USB'den bağlı telefonu TCP 5555 moduna alıp Wi-Fi IP'sini otomatik algılayarak bağlanır.
- **Dhizuku & ADB Eklentileri:**
  - **Dhizuku**, **Hail** ve **Ice Box** için canlı **Device Owner** kontrolü ve tek tık etkinleştirme.
  - **Brevent**, **App Ops**, **Battery Guru**, **BetterBatteryStats**, **SystemUI Tuner**, **Tasker**, **MacroDroid** için tek tık başlatma / izin verme.
  - **Özel Paket İzni (`pm grant`):** İstediğin herhangi bir paket adına `WRITE_SECURE_SETTINGS`, `DUMP`, `READ_LOGS`, `PACKAGE_USAGE_STATS` ve `BATTERY_STATS` izinlerini tek tıkla ver.
- **Material 3 Expressive Arayüz & Çift Dil (TR / EN):** Hafif, tek dosya Rust (`egui` / `eframe`) uygulaması; üst bardan anlık Türkçe / İngilizce geçişi.

---

## Desteklenen Eklentiler

| Kategori | Uygulamalar |
| :--- | :--- |
| **Shizuku Ekosistemi** | Shizuku+, Resmi Shizuku ve Shizuku forkları |
| **Device Owner** | Dhizuku (`com.rosan.dhizuku`), Hail (`com.aistra.hail`), Ice Box (`com.catchingnow.icebox`) |
| **Arka Plan Servisleri** | Brevent (`me.piebridge.brevent`), Rikka App Ops (`rikka.appops`) |
| **ADB İzinleri** | Battery Guru, BetterBatteryStats (Play & XDA), SystemUI Tuner, Tasker, MacroDroid + Özel Paket İzni |

---

## Hızlı Başlangıç

1. [GitHub Releases](https://github.com/theyusa/shistart/releases) sayfasından `shistart-windows-x86_64.exe` dosyasını indir (veya kaynaktan derle).
2. Telefonunu **USB** ile bağla, **Wi-Fi** listesinden seç ya da **QR & Kablosuz** sekmesinden telefonla QR kodu okut (*Geliştirici Seçenekleri → Kablosuz hata ayıklama → QR kod ile cihaz eşle*).
3. **Shizuku+ Başlat (Oto)** butonuna tıkla — hepsi bu!

---

## Kaynaktan Derleme

[Rust](https://rustup.rs/) (1.80+) gerektirir:

```bash
git clone https://github.com/theyusa/shistart.git
cd shistart
cargo test
cargo build --release
```

Çıktı dosyası `target/release/shistart.exe` (Windows) veya `target/release/shistart` (Linux) konumunda oluşur.

---

## Lisans

[MIT Lisansı](LICENSE) altında lisanslanmıştır.
