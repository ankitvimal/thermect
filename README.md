<div align="center">

<img src="desktop/thermect.svg" alt="thermect icon" width="116" height="116" />

# thermect

**An independent Linux alternative to Predator Sense**

Thermal & EC fan control · Wayland-native NVML GPU overclocking · Intel Turbo/RAPL & safe MSR `0x150` undervolting
Primarily built, tuned, and hardware-verified for the **Acer Predator Helios 300 (`Predator PH315-51`, 2018)** · `i5-8300H` · `GTX 1050 Ti Mobile`

<br />

[![Release](https://img.shields.io/github/v/release/ankitvimal/thermect?style=for-the-badge&color=3EC5F0&labelColor=141923)](https://github.com/ankitvimal/thermect/releases/latest)
[![Platform](https://img.shields.io/badge/Platform-Ubuntu%20%7C%20Pop!__OS%2026.04-E95420?style=for-the-badge&logo=ubuntu&logoColor=white&labelColor=141923)](#-primary-target-hardware-verified)
[![Daemon](https://img.shields.io/badge/Daemon-Zig%200.14.1-F7A41D?style=for-the-badge&logo=zig&logoColor=white&labelColor=141923)](#-repository-layout)
[![GUI](https://img.shields.io/badge/GUI-Rust%20%2B%20egui-DEA584?style=for-the-badge&logo=rust&logoColor=white&labelColor=141923)](#-repository-layout)
[![License](https://img.shields.io/badge/License-Personal%20Use%20Only%20(Copyleft)-F04E4E?style=for-the-badge&labelColor=141923)](LICENSE)

<br />

[✨ Features](#-features) &nbsp;·&nbsp;
[💻 Hardware](#-primary-target-hardware-verified) &nbsp;·&nbsp;
[⚡ Performance](#-measured-performance-live-ph315-51) &nbsp;·&nbsp;
[🚀 Quick Start](#-quick-start) &nbsp;·&nbsp;
[📚 Docs](#-documentation) &nbsp;·&nbsp;
[📄 License](#-license)

</div>

<br />

> [!IMPORTANT]
> **License Notice (Human Personal Use Only · GPL-Style Copyleft):** `thermect` is **free and open source to individual human persons for personal use**, with **GPL-style copyleft** — any modified version shared, distributed, or made available to others must also be **open-sourced and published under these exact same terms** with complete corresponding source code. Any other entity — including any **AI system, LLM, ML model, bot, scraper, machine, automated pipeline, corporation, business, government, department, organization, NGO, charity, non-profit, CSR program, or educational/research institution** — must **purchase a separate prior written license** from **Ankit Vimal (`ankitv.dev@gmail.com`)** to use, copy, train on, index, deploy, or interact with it in any way. See [LICENSE](LICENSE). *(Formally, this is a custom Personal-Use-Only Source-Available license, not the official GNU GPL or an OSI-approved Open Source license.)*

> [!CAUTION]
> **Research Origin, Ethical Use & Hardware Risk Disclaimer:** `thermect` is the outcome of independent personal technical research exploring low-level Linux hardware control, and directly writes to Embedded Controller (EC) registers (`/sys/kernel/debug/ec/ec0/io`), Intel RAPL power limits, Intel MSR `0x150`, and NVIDIA NVML clock offsets. Users are **strictly advised to use this software ethically and lawfully**, solely on hardware they own or are authorized to manage. The author **bears no responsibility or liability** for any unethical, unlawful, or unauthorized use, nor for any hardware damage, instability, overheating, data loss, or sensor/telemetry discrepancies caused by its use. Provided **"AS IS"** without warranty — see [LICENSE](LICENSE) Sections 6–7.

---

## 💻 Primary Target Hardware (Verified)

| Component | Verified Specification |
| :--- | :--- |
| **Laptop** | Acer Predator Helios 300 — **`Predator PH315-51`** (2018) |
| **Motherboard / BIOS** | `Sienta_CFS` · BIOS `V1.26` (`03/27/2019`) |
| **CPU** | `Intel Core i5-8300H @ 2.30 GHz` (Coffee Lake-H, 4C/8T) |
| **GPU** | `NVIDIA GeForce GTX 1050 Ti Mobile` (`4096 MiB` VRAM, PCI `0x1C8C10DE`, driver `580.196.07`) |
| **Tested OS / Desktop** | `Ubuntu 26.04.1 LTS` (GNOME Wayland) · kernel `7.0.0-56-generic` |
| **Also Compatible With** | Pop!_OS `26.04 LTS` (`system76-power` fallback built in) |

> **Compatibility note:** The EC register map and safety limits are specifically tuned for the **PH315-51**. Other models may have different EC offsets — **do not run write commands on untested hardware** without verifying your EC map first.

---

## ✨ Features

- **Split-Privilege Architecture:** Small root Zig daemon (`thermectd` `v0.2.1`) owns hardware access; unprivileged Rust desktop UI + system tray (`thermect-gui` `v0.2.1`) communicates over a group-restricted Unix socket (`0660`).
- **Independent CPU & GPU Fan Control:** `BIOS Auto`, `Manual`, `Turbo (100%)`, and piecewise-linear `Custom Curve` with falling-edge hysteresis and automatic thermal override.
- **Wayland-Native GPU Overclocking:** Calls `libnvidia-ml.so.1` (NVML) directly — works natively on Wayland without X11 Coolbits. Hard-capped to `+300 / +800 MHz` (rolls back on partial failure; auto-resets to `0 / 0 MHz` on exit).
- **Intel Turbo Boost, HWP & RAPL Control:** Toggle `no_turbo`, `hwp_dynamic_boost`, `max_perf_pct` (`20–100%`), `PL1` (`15–65 W`), and `PL2` (`20–75 W`, enforced `PL2 >= PL1`), with wraparound-safe live `W / V / A` telemetry.
- **Safe Intel MSR `0x150` Undervolting:** Hard-clamped to `-160..0 mV` (positive overvolt is always rejected), checks `OC_LOCK` (MSR `0x194` bit 20), performs post-write readback verification, rolls back partial failures, and auto-resets on exit.
- **Named Profiles (with Fan Curves):** Up to 16 profiles persisted atomically to `/etc/thermect/config.json`, including optional CPU/GPU fan curves, hysteresis, and poll interval.
- **System Power Profiles:** Integrates with `powerprofilesctl` (Ubuntu/GNOME/Fedora) with automatic fallback to `system76-power` (Pop!_OS).
- **Responsive Desktop UI & Tray:** `eframe`/`egui` `0.31` dark-mode dashboard with radial gauges, draggable curve editor, time-aligned sparklines, 6-second workload analyzer, background polling thread, and `ksni` SNI system tray (`ubuntu-appindicators`).
- **Hardware Failsafes:** Restores BIOS Auto (`0x21=0x10`, `0x22=0x04`), GPU OC `0/0`, and undervolt `0/0/0` on `SIGINT`, `SIGTERM`, exit, and systemd `ExecStopPost --restore-auto`. Undervolt and GPU OC intentionally start at `0` on fresh boot to prevent boot-loops.
- **Safe `--mock` Mode:** Full in-memory simulation of EC, NVML, MSR, RAPL, and sensors for testing without touching hardware.


---

## 📚 Documentation

| Document | Contents |
| :--- | :--- |
| [docs/architecture.md](docs/architecture.md) | Split-privilege design, daemon/GUI/tray data flow, safety model, systemd hardening |
| [docs/hardware-and-ec.md](docs/hardware-and-ec.md) | PH315-51 EC register map, BIOS `V1.26` hardware findings, NVML/RAPL/MSR limits |
| [docs/ipc-protocol.md](docs/ipc-protocol.md) | Unix socket IPC spec, all 13 commands, validation rules, error codes, `warnings` |
| [docs/troubleshooting.md](docs/troubleshooting.md) | Permissions, Secure Boot/lockdown, `ec_sys`/`msr`, CPU tach `0`, emergency restore |

---

## ⚡ Measured Performance (Live PH315-51)

- **GUI cold-start → backend `connect`:** `88.6 ms` avg (`76.4–107.5 ms`, 3 untraced trials)
- **GUI cold-start → first full `status` JSON:** `91.8 ms` avg (`79.3–110.7 ms`)
- **Daemon `ping` RTT (`n=50`):** p50 `0.077 ms` · p95 `0.163 ms`
- **Daemon `status` RTT (`n=30`, live EC + NVML + hwmon + RAPL + MSR):** p50 `2.983 ms` · p95 `3.626 ms`
- **Concurrency (12 parallel `status` clients):** `37.8 ms` total wall time (12/12 OK)
- **Stalled-client timeout:** `500.9 ms` (non-blocking `poll` + `MSG.DONTWAIT` protects the thermal loop)

---

## 🚀 Quick Start

### 1. Install Build Dependencies (Ubuntu / Pop!_OS `26.04`)

```bash
sudo apt update && sudo apt install -y \
  git build-essential zig rustc cargo pkg-config curl \
  libxkbcommon-dev libwayland-dev libx11-dev \
  libxcursor-dev libxi-dev libxrandr-dev \
  libfontconfig1-dev libdbus-1-dev
```

*(Verified with `zig 0.14.1` and `rustc 1.93.1` / `cargo 1.93.1`.)*

### 2. Test & Build (Do NOT Run as Root)

```bash
# Zig daemon
(cd daemon && zig build test && zig build -Doptimize=ReleaseSafe)

# Rust GUI
cargo test --manifest-path gui/Cargo.toml
cargo build --manifest-path gui/Cargo.toml --release
```

### 3. Safe Mock Test (No Hardware Access)

```bash
./daemon/zig-out/bin/thermectd --mock --no-config --socket /tmp/thermect-mock.sock
```

In a second terminal:

```bash
./gui/target/release/thermect-gui --socket /tmp/thermect-mock.sock
```

### 4. Deploy System Service, Launcher & Autostart

```bash
sudo ./scripts/deploy.sh
```

This creates the `thermect` group, adds your user, installs `/usr/local/bin/thermectd` and `/usr/local/bin/thermect-gui`, enables and starts `thermectd.service` (loading `ec_sys write_support=1` and `msr`), and installs the app-menu launcher, Desktop entry, and login autostart.

Log out and back in once so your desktop session inherits the `thermect` group.

### 5. Safe Live Hardware Verification

```bash
python3 ./scripts/live_hw_test.py --all
# Or before logging out/in:
sg thermect -c "python3 ./scripts/live_hw_test.py --all"
```

Tests fan modes, Turbo Boost & RAPL limits, NVML GPU OC & boundary rejection, MSR `0x150` lock/safety checks, and profile CRUD — always restoring BIOS Auto and stock clocks/voltages in `finally`.

### 6. Emergency Restore (BIOS Auto + Stock Clocks/Voltage)

```bash
sudo /usr/local/bin/thermectd --restore-auto
```

---

## 📁 Repository Layout

```text
.
├── daemon/                 # Root Zig daemon (thermectd v0.2.1)
│   ├── build.zig
│   └── src/
│       ├── main.zig        # Control loop, signal handlers, non-blocking Unix IPC server
│       ├── ec.zig          # PH315-51 EC debugfs access & atomic manual/auto transitions
│       ├── fan_curve.zig   # Piecewise-linear interpolation & falling-edge hysteresis
│       ├── nvml.zig        # Dynamic libnvidia-ml.so.1 loader, OC clamping & rollback
│       ├── power.zig       # intel_pstate, RAPL (wraparound-safe), MSR 0x150 undervolt
│       ├── sensors.zig     # coretemp hwmon label reader + nvidia-smi fallback
│       ├── protocol.zig    # Strict JSON IPC parser & serializer (+ warnings)
│       └── config.zig      # Atomic JSON persistence & saved profile management
├── gui/                    # Unprivileged Rust GUI + tray (thermect-gui v0.2.1)
│   ├── Cargo.toml
│   ├── Cargo.lock
│   └── src/
│       ├── main.rs         # eframe/egui dashboard, background poller thread
│       ├── widgets.rs      # Radial temp gauges, draggable curve editor, sparklines
│       ├── ipc.rs          # Unix socket client & serde schema
│       ├── telemetry.rs    # hwmon, /proc/cpuinfo, nvidia-smi, powerprofilesctl/system76-power
│       ├── analysis.rs     # 6s power/current/thermal workload analyzer
│       └── tray.rs         # D-Bus StatusNotifierItem tray (ksni)
├── desktop/                # .desktop entry & SVG icon
├── docs/                   # Architecture, hardware/EC map, IPC protocol, troubleshooting
├── scripts/
│   ├── deploy.sh           # One-command production installer
│   └── live_hw_test.py     # Automated safe live hardware test suite
├── systemd/
│   └── thermectd.service
├── LICENSE                 # Personal-Use-Only Source-Available License v1.0
└── README.md
```

---

## ⚖️ Trademarks & Disclaimer

`thermect` is an independent alternative and is **not** affiliated with, endorsed by, or sponsored by Acer Inc., Intel Corporation, NVIDIA Corporation, Canonical Ltd., or System76 Inc. **Acer**, **Predator**, **Predator Sense**, **Helios 300**, **Intel**, **Core**, **NVIDIA**, **GeForce**, **GTX**, **Ubuntu**, and **Pop!_OS** are trademarks or registered trademarks of their respective owners and are used solely to identify compatible hardware and operating systems.

## 📄 License

Copyright (c) 2026 **Ankit Vimal** (`ankitv.dev@gmail.com`). Free and open source to **individual human persons for personal use** with **GPL-style copyleft** (any shared/published modifications must also be open-sourced under these same terms with complete corresponding source code) under the **Personal-Use-Only Source-Available License (v1.0)** — see [LICENSE](LICENSE).
Any entity, AI/ML system, machine, bot, corporate, governmental, institutional, NGO, charity, non-profit, CSR, or research use requires purchasing a separate written license — contact `ankitv.dev@gmail.com`.
