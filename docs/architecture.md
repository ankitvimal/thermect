# Architecture

`thermect` uses a **split-privilege architecture** so the desktop GUI never runs as root and the thermal control loop stays alive even when the GUI is closed.

```mermaid
flowchart LR
    subgraph User["Unprivileged User Session"]
        GUI["thermect-gui (Rust / eframe + egui)"]
        BG["Background Poller Thread (mpsc)"]
        TRAY["D-Bus SNI Tray (ksni)"]
        TEL["hwmon / /proc/cpuinfo / nvidia-smi / powerprofilesctl"]
        GUI <--> BG
        GUI <--> TRAY
        BG --> TEL
    end

    subgraph Root["Root Service (thermectd.service)"]
        IPC["Non-Blocking Unix IPC (/run/thermect.sock, 0660)"]
        LOOP["Control Loop (poll_ms + hysteresis + safety)"]
        EC["ec.zig (/sys/kernel/debug/ec/ec0/io)"]
        NVML["nvml.zig (libnvidia-ml.so.1)"]
        PWR["power.zig (intel_pstate / RAPL / MSR 0x150)"]
        SENS["sensors.zig (coretemp + NVML/nvidia-smi)"]
        CFG["config.zig (/etc/thermect/config.json)"]
        IPC <--> LOOP
        LOOP --> EC
        LOOP --> NVML
        LOOP --> PWR
        LOOP --> SENS
        LOOP <--> CFG
    end

    BG <-->|"NDJSON"| IPC
```

## Daemon (`daemon/`, Zig `0.14.1`)

- **Control loop (`main.zig`):** Runs `poll` on the listening socket with a `250 ms` timeout, handles at most one bounded request (`500 ms` read deadline, `MSG.DONTWAIT`, `8 KiB` max line), and runs `applyControlStep()` at the configured `poll_ms` cadence (`250–10,000 ms`).
- **Sensor strategy (`sensors.zig`):** Queries NVML first and passes `nvml_gpu_temp` to `SensorReader.sample()` so `nvidia-smi` is only forked as a fallback when NVML doesn't supply temperature. CPU package temperature is matched by `tempN_label` starting with `"Package id"`, falling back to `temp1_input` and then the hottest core sensor.
- **Fan curve evaluation (`fan_curve.zig`):** Validates 2–16 strictly ascending `(temp_c, pct)` points (`0–120°C`, `0–100%`), performs piecewise-linear interpolation, and applies falling-edge hysteresis so temperatures rise immediately but only step down after dropping by `hysteresis_c`.
- **Config persistence (`config.zig`):** Writes pretty-printed JSON to `<path>.tmp` and atomically renames it over `/etc/thermect/config.json`. Corrupt JSON falls back safely to defaults (`mode: auto`, `0/0` OC, `0/0/0` undervolt). Out-of-range values are clamped on load.

## GUI & Tray (`gui/`, Rust)

- **Zero UI-thread stalls (`main.rs`):** A dedicated background thread polls the daemon (`1000 ms`, or `400 ms` during the 6 s auto-analysis) and system telemetry (`1500 ms`), pushing events over `std::sync::mpsc::channel` and calling `ctx.request_repaint()`.
- **Fast startup order:** On launch, the worker thread calls `worker_client.status()` and wakes the UI **before** spawning `nvidia-smi` and `powerprofilesctl`, reaching first backend connect in `~88.6 ms` avg (instead of `~274 ms`).
- **Time-aligned history:** CPU temp, GPU temp, CPU RPM, GPU RPM, and package power sparklines all append together inside `ingest_status()`.
- **Closing the window:** Exits the GUI cleanly while `thermectd.service` keeps fan curves, Turbo Boost, RAPL limits, and GPU OC active in the background.

## Safety & Failsafe Guarantees

1. **EC write ordering (`ec.zig`):** Target percentages (`0x37`, `0x3a`) are always written **before** flipping mode registers (`0x22`, `0x21`) to manual, preventing stale fan spikes. Partial mode-switch failure rolls back `cpu_mode` to `cpu_auto`.
2. **Thermal safety overrides (`main.zig`):** In both `manual` and `curve` modes, reaching `cpu_safety_temp_c` (`95°C` default) or `gpu_safety_temp_c` (`88°C` default) forces both fans to `100%` and raises `safety_override_active: true`.
3. **Sensor loss failsafe (`main.zig`):** Three consecutive cycles in `curve` mode with both CPU and GPU temperatures unreadable revert the EC to BIOS Auto.
4. **Boot-loop prevention (`main.zig`):** Undervolt and GPU OC are intentionally **not** auto-applied when the daemon starts; only Turbo Boost and RAPL limits are restored from config.
5. **Graceful & crash restoration:** `SIGINT`, `SIGTERM`, normal exit, and systemd `ExecStopPost` (`--restore-auto`) restore BIOS Auto (`0x21=0x10`, `0x22=0x04`), GPU OC `0/0`, and undervolt `0/0/0`.
6. **Hardware bounds:**
   - NVML GPU OC: `[0, +300]` MHz core, `[0, +800]` MHz memory (also bounded by driver `MinMaxVfOffset`). Core offset rolls back if memory offset fails.
   - MSR `0x150` undervolt: `[-160, 0]` mV (positive overvolt is always rejected). Checks `OC_LOCK` bit 20 in MSR `0x194` and verifies readback on every write; rolls back prior planes on non-lock failures.
   - RAPL: `PL1` `15–65 W`, `PL2` `20–75 W`, enforcing `PL2 >= PL1`.

## Systemd Hardening

`systemd/thermectd.service` loads `ec_sys write_support=1` and `msr` via `ExecStartPre=-/sbin/modprobe`, runs with `Restart=on-failure`, and enables:

- `NoNewPrivileges=true`
- `PrivateTmp=true`
- `ProtectHome=true`
- `ProtectSystem=strict`
- `ReadWritePaths=/etc/thermect /run`
