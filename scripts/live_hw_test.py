#!/usr/bin/env python3
"""Safe, automated live hardware verification suite for thermect Linux (PH315-51).

Always restores BIOS Auto fans, GPU OC (0/0 MHz), and CPU undervolt (0/0/0 mV) on exit or Ctrl+C.
Never attempts positive overvoltage or extreme/unsafe GPU clock offsets.
"""

import argparse
import json
import socket
import sys
import time


def send(sock_path: str, payload: dict) -> dict:
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as s:
        s.settimeout(3.0)
        s.connect(sock_path)
        s.sendall((json.dumps(payload) + "\n").encode())
        chunks = []
        while True:
            buf = s.recv(16384)
            if not buf:
                break
            chunks.append(buf)
    return json.loads(b"".join(chunks).decode())


def fmt_opt(val, suffix=""):
    return f"{val}{suffix}" if val is not None else "N/A"


def print_snapshot(label: str, st: dict) -> None:
    p = st.get("power", {})
    g = st.get("gpu_oc", {})
    print(
        f"  [{label}] mode={st['mode']} | "
        f"CPU fan raw={st['cpu_raw']} rpm={st['cpu_rpm']} tgt={st['target_cpu_pct']}% | "
        f"GPU fan raw={st['gpu_raw']} rpm={st['gpu_rpm']} tgt={st['target_gpu_pct']}% | "
        f"T_cpu={fmt_opt(st['cpu_temp_c'], 'C')} T_gpu={fmt_opt(st['gpu_temp_c'], 'C')} | "
        f"Pkg={fmt_opt(p.get('pkg_power_w'), 'W')} V={fmt_opt(p.get('core_voltage_v'), 'V')} "
        f"I={fmt_opt(p.get('est_current_a'), 'A')} Freq={fmt_opt(p.get('cpu_freq_mhz'), 'MHz')} | "
        f"GPU +{g.get('core_offset_mhz', 0)}/+{g.get('mem_offset_mhz', 0)}MHz"
    )


def main() -> int:
    parser = argparse.ArgumentParser(description="Safe live hardware test for thermect")
    parser.add_argument("--socket", default="/run/thermect.sock")
    parser.add_argument("--all", action="store_true", help="Run every live test stage")
    parser.add_argument("--fans", action="store_true", help="Test independent CPU/GPU fan control")
    parser.add_argument("--turbo", action="store_true", help="Test Turbo Boost & RAPL limits")
    parser.add_argument("--oc", action="store_true", help="Test conservative NVML GPU OC & bounds")
    parser.add_argument("--undervolt", action="store_true", help="Test MSR 0x150 lock & safe UV steps")
    parser.add_argument("--profiles", action="store_true", help="Test curves & profile CRUD")
    parser.add_argument("--fan-settle", type=float, default=4.0, help="Seconds to wait per fan step")
    args = parser.parse_args()

    run_fans = args.all or args.fans
    run_turbo = args.all or args.turbo
    run_oc = args.all or args.oc
    run_uv = args.all or args.undervolt
    run_prof = args.all or args.profiles

    sock = args.socket
    print(f"=== thermect Live Hardware Test ({sock}) ===")

    try:
        st = send(sock, {"cmd": "status"})
    except OSError as e:
        print(f"ERROR: Cannot connect to {sock}: {e}")
        print("Hint: Run 'sudo ./scripts/deploy.sh' and ensure you are in the 'thermect' group.")
        return 1

    print(f"Daemon version: {st['version']} (mock={st['mock']})")
    p = st["power"]
    g = st["gpu_oc"]
    print(f"NVML available: {g['available']} | Driver-clamped safe cap: +{g['core_max_mhz']}/+{g['mem_max_mhz']} MHz")
    print(f"MSR 0x150 supported: {p['undervolt_supported']} | OC_LOCK'd: {p['undervolt_locked']}")
    print(f"RAPL limits: PL1={p['pl1_w']}W / PL2={p['pl2_w']}W | Turbo={p['turbo_enabled']}")
    print_snapshot("BASELINE", st)

    try:
        if run_fans:
            print("\n--- Stage 1: Independent CPU & GPU Fan Control ---")
            for label, cpu_pct, gpu_pct in [
                ("CPU 65% / GPU 25%", 65, 25),
                ("CPU 25% / GPU 75%", 25, 75),
                ("TURBO 100% / 100%", 100, 100),
            ]:
                if label.startswith("TURBO"):
                    res = send(sock, {"cmd": "set_mode", "mode": "turbo"})
                else:
                    res = send(sock, {"cmd": "set_manual", "cpu_pct": cpu_pct, "gpu_pct": gpu_pct})
                assert res["ok"], res
                time.sleep(args.fan_settle)
                print_snapshot(label, send(sock, {"cmd": "status"}))

            res = send(sock, {"cmd": "set_mode", "mode": "auto"})
            assert res["ok"], res
            time.sleep(min(args.fan_settle, 3.0))
            print_snapshot("AUTO RESTORED", send(sock, {"cmd": "status"}))

        if run_turbo:
            print("\n--- Stage 2: CPU Turbo Boost & RAPL Power Limits ---")
            orig_pl1, orig_pl2 = p["pl1_w"], p["pl2_w"]
            r = send(sock, {"cmd": "set_turbo", "enabled": False, "hwp_dynamic_boost": False, "max_perf_pct": 100})
            assert r["ok"], r
            time.sleep(1.5)
            print_snapshot("TURBO OFF", send(sock, {"cmd": "status"}))

            r = send(sock, {"cmd": "set_turbo", "enabled": True, "hwp_dynamic_boost": True, "max_perf_pct": 100})
            assert r["ok"], r
            time.sleep(1.5)
            print_snapshot("TURBO ON", send(sock, {"cmd": "status"}))

            r = send(sock, {"cmd": "set_rapl", "pl1_w": 40, "pl2_w": 50})
            assert r["ok"] and r["power"]["pl1_w"] == 40, r
            print("  RAPL 40/50W write OK")
            bad = send(sock, {"cmd": "set_rapl", "pl1_w": 100, "pl2_w": 120})
            assert bad["ok"] is False, bad
            print(f"  RAPL out-of-range rejected OK ({bad['error']})")
            r = send(sock, {"cmd": "set_rapl", "pl1_w": orig_pl1, "pl2_w": orig_pl2})
            assert r["ok"], r
            print(f"  RAPL restored to {orig_pl1}/{orig_pl2}W OK")

        if run_oc:
            print("\n--- Stage 3: Safe NVML GPU Overclocking & Boundary Rejection ---")
            # Boundary safety checks (must be hard-rejected regardless of NVML availability).
            for bad_c, bad_m in [(900, 0), (0, 1500), (-50, 0)]:
                bad = send(sock, {"cmd": "set_gpu_oc", "core_mhz": bad_c, "mem_mhz": bad_m})
                assert bad["ok"] is False, f"expected reject for {bad_c}/{bad_m}: {bad}"
                print(f"  Unsafe offset {bad_c}/{bad_m} MHz rejected OK ({bad['error']})")

            if g["available"]:
                for c_off, m_off in [(50, 100), (75, 200), (0, 0)]:
                    r = send(sock, {"cmd": "set_gpu_oc", "core_mhz": c_off, "mem_mhz": m_off})
                    assert r["ok"], r
                    time.sleep(1.0)
                    chk = send(sock, {"cmd": "status"})
                    got_c = chk["gpu_oc"]["core_offset_mhz"]
                    got_m = chk["gpu_oc"]["mem_offset_mhz"]
                    print(f"  Set +{c_off}/+{m_off} MHz -> readback +{got_c}/+{got_m} MHz (clk={chk['gpu_oc']['graphics_clock_mhz']} MHz)")
            else:
                print("  SKIP live NVML writes (unavailable)")

        if run_uv:
            print("\n--- Stage 4: MSR 0x150 Undervolt Safety & Lock Check ---")
            # Positive overvolt & extreme undervolt MUST always be hard-rejected.
            for bad_mv in [10, 50, -161, -300]:
                bad = send(sock, {"cmd": "set_undervolt", "core_mv": bad_mv, "cache_mv": 0, "igpu_mv": 0})
                assert bad["ok"] is False, f"expected reject for {bad_mv} mV: {bad}"
                print(f"  Unsafe voltage {bad_mv:+d} mV rejected OK ({bad['error']})")

            if p["undervolt_locked"]:
                locked = send(sock, {"cmd": "set_undervolt", "core_mv": -50, "cache_mv": -50, "igpu_mv": 0})
                assert locked["ok"] is False, locked
                print(f"  BIOS/Plundervolt OC_LOCK verified: daemon safely refused write ({locked['error']})")
            else:
                # Conservative safe step-down ONLY — never pushes unstable extreme voltages.
                for mv in [-25, -50, -70, 0]:
                    r = send(sock, {"cmd": "set_undervolt", "core_mv": mv, "cache_mv": mv, "igpu_mv": min(0, mv // 2)})
                    if not r["ok"] and r.get("error") == "UndervoltLocked":
                        print("  Runtime writeback check caught BIOS/microcode MSR 0x150 lock -> safely latched UndervoltLocked!")
                        break
                    assert r["ok"], r
                    time.sleep(1.5)
                    chk = send(sock, {"cmd": "status"})
                    cp = chk["power"]
                    print(
                        f"  Set {mv} mV -> readback {cp['uv_core_mv']}/{cp['uv_cache_mv']}/{cp['uv_igpu_mv']} mV "
                        f"| Pkg={fmt_opt(cp['pkg_power_w'], 'W')} V={fmt_opt(cp['core_voltage_v'], 'V')} I={fmt_opt(cp['est_current_a'], 'A')}"
                    )

        if run_prof:
            print("\n--- Stage 5: Curve & Profile CRUD ---")
            r = send(sock, {
                "cmd": "save_profile",
                "name": "__live_test__",
                "mode": "curve",
                "turbo_enabled": True,
                "hwp_dynamic_boost": True,
                "max_perf_pct": 100,
                "pl1_w": 45,
                "pl2_w": 56,
                "uv_core_mv": 0,
                "uv_cache_mv": 0,
                "uv_igpu_mv": 0,
                "gpu_core_oc_mhz": 0,
                "gpu_mem_oc_mhz": 0,
            })
            assert r["ok"], r
            r = send(sock, {"cmd": "apply_profile", "name": "__live_test__"})
            assert r["ok"] and r["mode"] == "curve", r
            r = send(sock, {"cmd": "delete_profile", "name": "__live_test__"})
            assert r["ok"], r
            print("  Profile save / apply / delete OK")

    finally:
        print("\n--- Cleanup Failsafe: Restoring Stock / BIOS Auto ---")
        try:
            final_st = send(sock, {"cmd": "reset_all"})
            print_snapshot("RESET_ALL", final_st)
        except Exception as exc:
            print(f"WARNING: reset_all failed: {exc}")

    print("\n=== Live Hardware Test Complete ===")
    return 0


if __name__ == "__main__":
    sys.exit(main())
