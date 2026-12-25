# Hardware & EC Register Map (`Predator PH315-51`)

## Verified System Profile

| Field | Value |
| :--- | :--- |
| Vendor / Model | `Acer` / `Predator PH315-51` (Helios 300, 2018) |
| Motherboard | `Sienta_CFS` |
| BIOS | `V1.26` (`03/27/2019`) |
| CPU | `Intel(R) Core(TM) i5-8300H CPU @ 2.30GHz` |
| GPU | `NVIDIA GeForce GTX 1050 Ti` (`4096 MiB` VRAM, PCI `0x1C8C10DE`, driver `580.196.07`) |
| Kernel / OS | `Ubuntu 26.04.1 LTS`, kernel `7.0.0-56-generic` |
| Secure Boot / Lockdown | Disabled / `[none]` (required for `ec_sys` and `msr` writes) |
| RAPL `max_energy_range_uj` | `262143328850` (~262.14 J wraparound) |

## Embedded Controller (EC) Register Map

Accessed via `/sys/kernel/debug/ec/ec0/io` (requires `ec_sys write_support=1`) using `pread`/`pwrite`.

| Purpose | Offset | Access | Encoding / Verified Values |
| :--- | :--- | :--- | :--- |
| CPU fan tachometer | `0x13`–`0x14` | Read | `u16` little-endian (`0–6122` scalar units) |
| GPU fan tachometer | `0x15`–`0x16` | Read | `u16` little-endian (`0–6122` scalar units) |
| GPU fan mode | `0x21` | Read/Write | `0x10` = BIOS Auto, `0x30` = Manual |
| CPU fan mode | `0x22` | Read/Write | `0x04` = BIOS Auto, `0x0c` = Manual |
| CPU fan target % | `0x37` | Read/Write | `0x00`–`0x64` (`0–100%`) |
| GPU fan target % | `0x3a` | Read/Write | `0x00`–`0x64` (`0–100%`) |

All values above were confirmed against live 256-byte EC dumps on BIOS `V1.26`:
- In BIOS Auto idle, `0x21=0x10`, `0x22=0x04`, and the EC firmware resets `0x37`/`0x3a` back to `0x19` (`25%`).
- Switching to Turbo writes `0x37=0x64`, `0x3a=0x64`, `0x22=0x0c`, `0x21=0x30`.

## Observed Hardware Quirks (BIOS `V1.26`)

1. **MSR `0x150` Undervolting Works on BIOS `V1.26`:**
   - Even with Ubuntu `intel-microcode` `0xfa` (`3.20260210.1ubuntu2`), `OC_LOCK` (MSR `0x194` bit 20) is `0` on this unit and `MSR 0x150` accepts properly formatted 64-bit OC Mailbox writes (`((0x80000011 | (plane << 8)) << 32) | (offset << 21)`).
   - Verified live voltage drop at idle: `0 mV → 0.765 V`, `-25 mV → 0.740 V`, `-50 mV → 0.721 V`, `-70 mV → 0.704 V` (readback matched `-25/-25/-13`, `-50/-50/-25`, `-70/-70/-35`, and cleanly restored to `0/0/0`).
   - On firmware where Plundervolt *is* locked, `power.zig` still detects `OC_LOCK` / readback mismatch and safely latches `undervolt_locked = true`.
2. **GTX 1050 Ti Mobile `power.draw` reports `[N/A]`:**
   - Handled cleanly as `Option<f32>` in `gui/src/telemetry.rs`.
   - NVML clock offsets are supported natively on Wayland with driver-reported safe caps `+300 / +800 MHz`.
3. **GPU Fan Spin-Down / Cold-Start Tachometer:**
   - From spinning idle (`~1935 RPM`), Turbo ramps `gpu_rpm` to `6122` within `2 s`.
   - After restoring BIOS Auto from `100%`, physical spin-down back to `~2027 RPM` takes ~30–60 s.
   - At cool idle (`~34–43°C`), BIOS Auto can drop both fans to `0 RPM`; waking from `0 RPM` may briefly report `0` in EC tach bytes while airflow ramps up.
4. **CPU Fan Tachometer (`0x13`–`0x14`) Hardware Note:**
   - A full 256-byte EC diff confirmed no alternate CPU RPM register exists on BIOS `V1.26`. If a unit reports `cpu_raw=0` while both vents physically blow air under Turbo, the CPU fan tachometer wire/sensor itself may be degraded or loose. `thermect` intentionally reports the real EC scalar (`0`) rather than fabricating an RPM value.

## Sysfs & Device Paths

| Feature | Path |
| :--- | :--- |
| EC debugfs | `/sys/kernel/debug/ec/ec0/io` |
| CPU Turbo Boost | `/sys/devices/system/cpu/intel_pstate/no_turbo` |
| HWP Dynamic Boost | `/sys/devices/system/cpu/intel_pstate/hwp_dynamic_boost` |
| Max Perf % | `/sys/devices/system/cpu/intel_pstate/max_perf_pct` |
| CPU Frequency | `/sys/devices/system/cpu/cpufreq/policy0/scaling_cur_freq` |
| RAPL Energy & Limits | `/sys/class/powercap/intel-rapl/intel-rapl:0/*` |
| Intel MSR | `/dev/cpu/0/msr` (`0x150` OC mailbox, `0x194` flex ratio, `0x198` perf status) |
| Thermal Sensors | `/sys/class/hwmon/hwmon*` (`coretemp`, `nvme`, `pch_cannonlake`) |
| NVML | `libnvidia-ml.so.1` (loaded via `std.DynLib`) |
| System Power Profiles | `powerprofilesctl` (fallback: `system76-power`) |
