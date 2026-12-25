# Troubleshooting

## 1. Socket Permission Denied

If the GUI banner says **"Socket permission denied"**:

- Make sure you ran `sudo ./scripts/deploy.sh` (creates group `thermect` and adds your user).
- **Log out and back in once** so your desktop session inherits the new group.
- Quick check in a shell:
  ```bash
  id | grep thermect
  ls -la /run/thermect.sock
  # Expected: srw-rw---- 1 root thermect ... /run/thermect.sock
  ```
- Temporary workaround before logging out:
  ```bash
  sg thermect -c "/usr/local/bin/thermect-gui"
  ```

## 2. `ec_sys` or `/dev/cpu/0/msr` Blocked / Permission Denied

- Check kernel lockdown and Secure Boot:
  ```bash
  cat /sys/kernel/security/lockdown
  mokutil --sb-state
  ```
  If lockdown is `integrity` or `confidentiality`, Linux blocks raw writes to `/sys/kernel/debug/ec/ec0/io` and `/dev/cpu/0/msr` until Secure Boot is disabled.
- Check module loading:
  ```bash
  sudo modprobe ec_sys write_support=1
  sudo modprobe msr
  lsmod | grep -E 'ec_sys|msr'
  ```

## 3. Undervolt Shows `MSR 0x150 LOCKED`

On newer Acer BIOS updates or microcode that enforce Plundervolt mitigation, `MSR 0x150` is write-locked. The daemon detects this via `OC_LOCK` or post-write readback verification and latches `undervolt_locked = true`. Fan curves, Turbo Boost, RAPL PL1/PL2 tuning, and NVML GPU OC remain fully active.

*(On `PH315-51` BIOS `V1.26`, `v0.2.1` fixes a missing `<< 32` shift in the `MSR 0x150` mailbox command header — undervolting is confirmed working live on `V1.26` once updated to `v0.2.1`.)*

## 4. `cpu_rpm` Reads `0` While Fans Are Blowing

On PH315-51 BIOS `V1.26`, `0x13`–`0x14` is confirmed to be the CPU fan tachometer register (no alternate register exists in the 256-byte EC dump). If `gpu_rpm` responds normally while `cpu_rpm` stays `0` even under Turbo airflow, inspect the CPU fan tachometer wire/header or dust/bearings if you open the chassis. The daemon still drives `0x37` (CPU target %) normally.

## 5. GPU Power Draw Missing / `[N/A]`

The GTX 1050 Ti Mobile does not expose `power.draw` in `nvidia-smi` (`[N/A]`). This is expected and handled safely without errors.

## 6. System Tray Icon Missing on GNOME

Ensure the AppIndicator extension is enabled:

```bash
gnome-extensions list --enabled | grep appindicator
# Expected: ubuntu-appindicators@ubuntu.com
```

## 7. Service Logs & Emergency Restore

```bash
# View recent daemon logs
journalctl -u thermectd.service -n 50 --no-pager

# Stop service and restore BIOS Auto + stock clocks/voltages
sudo systemctl stop thermectd.service
sudo /usr/local/bin/thermectd --restore-auto
```
