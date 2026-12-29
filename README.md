<p align="center">
  <img src="assets/logo.png" width="128" height="128" alt="ShiStart Logo" />
</p>

<h1 align="center">ShiStart</h1>

<p align="center">
  <strong>Modern, lightweight desktop launcher for Shizuku, Shizuku+, Dhizuku &amp; Android ADB Addons</strong><br />
  USB · Wi-Fi (mDNS Auto-Discovery) · Android 11+ QR Pairing · Bilingual (EN / TR)
</p>

<p align="center">
  <a href="README.tr.md">🇹🇷 Türkçe Dokümantasyon</a> •
  <a href="#features">Features</a> •
  <a href="#supported-addons">Supported Addons</a> •
  <a href="#build-from-source">Build</a> •
  <a href="LICENSE">MIT License</a>
</p>

---

## Features

- **Shizuku, Shizuku+ & Forks Auto-Starter:** Automatically detects installed Shizuku variants (`af.shizuku.plus.api`, `moe.shizuku.privileged.api`, and forks), builds the exact ABI-matched `LD_LIBRARY_PATH` + `--tcp` / native / `start.sh` command, and tracks both `shizuku_plus_server` and `shizuku_server` PIDs live.
- **Crash & Keystore Recovery:** One-click **Restart / Fix Crash** kills stale server processes and starts cleanly.
- **USB + Wi-Fi (mDNS) + QR Code Pairing:**
  - **USB:** Hybrid ADB engine (`adb.exe` when available to avoid Windows USB conflicts with emulators/Android Studio, with built-in pure Rust `adb_client` fallback).
  - **Wi-Fi Auto-Discovery (mDNS):** Automatically finds devices broadcasting `_adb-tls-connect._tcp` and `_adb._tcp` on your LAN — no manual IP typing required.
  - **Android 11+ Wireless QR Pairing:** Displays a crisp QR code (`WIFI:T:ADB;...`), listens on `_adb-tls-pairing._tcp`, pairs automatically upon scan, connects, and launches Shizuku+. Also supports **6-digit pairing codes**.
  - **One-Click TCP 5555:** Switches a USB-connected phone to TCP 5555 and automatically detects & connects to its Wi-Fi IP.
- **Dhizuku & ADB Addons Hub:**
  - Live **Device Owner** status check and one-click activation for **Dhizuku**, **Hail**, and **Ice Box**.
  - One-click daemon starters & `pm grant` permission helpers for popular power-user apps.
  - **Custom `pm grant` Tool:** Grant `WRITE_SECURE_SETTINGS`, `DUMP`, `READ_LOGS`, `PACKAGE_USAGE_STATS`, or `BATTERY_STATS` to any package in one click.
- **Material 3 Expressive UI & Bilingual (EN / TR):** Fast native single-file Rust (`egui` / `eframe`) executable with instant English / Turkish switching.

---

## Supported Addons

| Category | Apps |
| :--- | :--- |
| **Shizuku Ecosystem** | Shizuku+, Official Shizuku, and Shizuku forks |
| **Device Owner** | Dhizuku (`com.rosan.dhizuku`), Hail (`com.aistra.hail`), Ice Box (`com.catchingnow.icebox`) |
| **Background Daemons** | Brevent (`me.piebridge.brevent`), Rikka App Ops (`rikka.appops`) |
| **ADB Permission Grants** | Battery Guru, BetterBatteryStats (Play & XDA), SystemUI Tuner, Tasker, MacroDroid + Custom Package Grant |

---

## Quick Start

1. Download the latest `shistart-windows-x86_64.exe` from [GitHub Releases](https://github.com/theyusa/shistart/releases) (or build from source).
2. Connect your phone via **USB** (with USB Debugging enabled), **Wi-Fi**, or open the **QR & Wireless** tab and scan the QR code from **Developer Options → Wireless Debugging → Pair device with QR code**.
3. Click **Start Shizuku+ (Auto)** — done!

> **Note:** For Android 11+ QR / Wireless Pairing, having Android `platform-tools` (`adb`) installed on PATH (or `C:\platform-tools\adb.exe`) is recommended. USB and direct TCP 5555 also work via the built-in Rust ADB fallback.

---

## Build from Source

Requires [Rust](https://rustup.rs/) (1.80+):

```bash
git clone https://github.com/theyusa/shistart.git
cd shistart
cargo test
cargo build --release
```

The standalone binary will be created at `target/release/shistart.exe` (Windows) or `target/release/shistart` (Linux).

---

## License

Licensed under the [MIT License](LICENSE).
