# IPC Protocol

`thermectd` exposes a **newline-delimited JSON (NDJSON)** protocol over a Unix stream socket.

- **Default socket:** `/run/thermect.sock` (`0660`, group `thermect`)
- **Request framing:** One JSON object terminated by `\n`, maximum `8192` bytes
- **Read timeout:** `500 ms` non-blocking (`poll` + `MSG.DONTWAIT`) — stalled clients are dropped cleanly without stalling the thermal loop
- **Connection model:** One request → one JSON line response → socket closed

## Error Response

```json
{"ok":false,"error":"InvalidVoltageOffset"}
```

Common error codes: `EmptyRequest`, `RequestTooLarge`, `InvalidJson`, `UnknownCommand`, `MissingMode`, `InvalidMode`, `MissingCpuPct`, `MissingGpuPct`, `InvalidPercentage`, `MissingCpuCurve`, `MissingGpuCurve`, `InvalidCurveLength`, `InvalidTemperature`, `NonAscendingTemperatures`, `InvalidClockOffset`, `InvalidPowerLimit`, `InvalidVoltageOffset`, `InvalidMaxPerfPct`, `InvalidProfileName`, `ProfileNotFound`, `TooManyProfiles`, `MsrUnavailable`, `UndervoltLocked`, `NvmlUnavailable`, `NvmlOcUnsupported`, `NvmlSetCoreFailed`, `NvmlSetMemFailed`.

## Commands

| Command | Request Payload | Validation / Notes |
| :--- | :--- | :--- |
| `ping` | `{"cmd":"ping"}` | Returns `{"ok":true,"pong":true,"version":"0.2.0"}` |
| `status` | `{"cmd":"status"}` | Samples live state & returns full status snapshot |
| `reset_all` | `{"cmd":"reset_all"}` | Sets `mode=auto`, GPU OC `0/0`, undervolt `0/0/0`, Turbo `on` (`100%`) |
| `set_mode` | `{"cmd":"set_mode","mode":"auto\|manual\|turbo\|curve"}` | Switches fan mode immediately |
| `set_manual` | `{"cmd":"set_manual","cpu_pct":65,"gpu_pct":75}` | `0–100` each; enables manual mode |
| `set_curve` | `{"cmd":"set_curve","cpu_curve":[...],"gpu_curve":[...],"hysteresis_c":3,"poll_ms":1000}` | 2–16 ascending points (`temp_c` `0–120`, `pct` `0–100`); `hysteresis_c` clamped `0–20`; `poll_ms` clamped `250–10000` |
| `set_turbo` | `{"cmd":"set_turbo","enabled":true,"hwp_dynamic_boost":true,"max_perf_pct":100}` | `max_perf_pct` clamped `20–100` |
| `set_rapl` | `{"cmd":"set_rapl","pl1_w":45,"pl2_w":56}` | `pl1_w` `15–65`, `pl2_w` `20–75`, requires `pl2_w >= pl1_w` |
| `set_gpu_oc` | `{"cmd":"set_gpu_oc","core_mhz":75,"mem_mhz":200}` | `core_mhz` `0–300`, `mem_mhz` `0–800` (also clamped by driver cap) |
| `set_undervolt` | `{"cmd":"set_undervolt","core_mv":-50,"cache_mv":-50,"igpu_mv":-25}` | Strict `[-160, 0]` mV; refuses if `undervolt_locked` |
| `save_profile` | `{"cmd":"save_profile","name":"...","mode":"...", ...}` | Strictly validates all fields; optional `cpu_curve` + `gpu_curve` (must supply both if either is present), `hysteresis_c`, `poll_ms`; max 16 profiles |
| `apply_profile` | `{"cmd":"apply_profile","name":"..."}` | Applies saved mode/curves/limits; never persists failed hardware writes; reports any skips/failures in `warnings` |
| `delete_profile` | `{"cmd":"delete_profile","name":"..."}` | Removes profile by name (idempotent) |

## Status Response Schema

Every command except `ping` returns the full status object on success:

```json
{
  "ok": true,
  "version": "0.2.0",
  "mode": "auto",
  "manual_cpu_pct": 50,
  "manual_gpu_pct": 50,
  "target_cpu_pct": 0,
  "target_gpu_pct": 0,
  "cpu_raw": 0,
  "gpu_raw": 2027,
  "cpu_rpm": 0,
  "gpu_rpm": 2027,
  "cpu_temp_c": 42.0,
  "gpu_temp_c": 37.0,
  "hysteresis_c": 3,
  "poll_ms": 1000,
  "cpu_safety_temp_c": 95,
  "gpu_safety_temp_c": 88,
  "safety_override_active": false,
  "mock": false,
  "cpu_curve": [{"temp_c": 40, "pct": 25}],
  "gpu_curve": [{"temp_c": 40, "pct": 25}],
  "power": {
    "turbo_enabled": true,
    "hwp_dynamic_boost": true,
    "max_perf_pct": 100,
    "pl1_w": 45,
    "pl2_w": 56,
    "pkg_power_w": 5.3,
    "core_power_w": 3.4,
    "uncore_power_w": 0.2,
    "dram_power_w": 0.5,
    "core_voltage_v": 1.17,
    "est_current_a": 2.9,
    "cpu_freq_mhz": 3899,
    "undervolt_supported": true,
    "undervolt_locked": true,
    "uv_core_mv": 0,
    "uv_cache_mv": 0,
    "uv_igpu_mv": 0
  },
  "gpu_oc": {
    "available": true,
    "core_offset_mhz": 0,
    "mem_offset_mhz": 0,
    "core_min_mhz": 0,
    "core_max_mhz": 300,
    "mem_min_mhz": 0,
    "mem_max_mhz": 800,
    "graphics_clock_mhz": 139,
    "mem_clock_mhz": 405
  },
  "profiles": [],
  "warnings": []
}
```

### Possible `warnings` Entries (Additive)

- `turbo_apply_failed`, `turbo_reset_failed`
- `rapl_apply_failed`
- `undervolt_locked`, `undervolt_apply_failed`
- `gpu_oc_unavailable`, `gpu_oc_apply_failed`
