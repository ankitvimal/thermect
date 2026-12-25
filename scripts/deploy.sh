#!/usr/bin/env bash
set -euo pipefail

if [[ "${EUID}" -ne 0 ]]; then
  echo "Please run with sudo: sudo ./scripts/deploy.sh" >&2
  exit 1
fi

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DAEMON_BIN="${REPO_ROOT}/daemon/zig-out/bin/thermectd"
GUI_BIN="${REPO_ROOT}/gui/target/release/thermect-gui"
UNIT_SRC="${REPO_ROOT}/systemd/thermectd.service"
DESKTOP_SRC="${REPO_ROOT}/desktop/thermect.desktop"
ICON_SRC="${REPO_ROOT}/desktop/thermect.svg"
TARGET_USER="${SUDO_USER:-}"

if [[ ! -x "${DAEMON_BIN}" ]]; then
  echo "Missing daemon binary: ${DAEMON_BIN}" >&2
  echo "Build it first (without sudo): (cd daemon && zig build -Doptimize=ReleaseSafe)" >&2
  exit 1
fi

if [[ ! -x "${GUI_BIN}" ]]; then
  echo "Missing GUI binary: ${GUI_BIN}" >&2
  echo "Build it first (without sudo): cargo build --manifest-path gui/Cargo.toml --release" >&2
  exit 1
fi

echo "==> Creating thermect group"
groupadd -f thermect
if [[ -n "${TARGET_USER}" && "${TARGET_USER}" != "root" ]]; then
  usermod -aG thermect "${TARGET_USER}"
  echo "    Added ${TARGET_USER} to group thermect"
fi

echo "==> Stopping any existing thermectd.service"
systemctl stop thermectd.service 2>/dev/null || true

echo "==> Installing production binaries & config directory"
install -d -m 0755 /etc/thermect
install -m 0755 "${DAEMON_BIN}" /usr/local/bin/thermectd
install -m 0755 "${GUI_BIN}" /usr/local/bin/thermect-gui

echo "==> Installing systemd service"
install -m 0644 "${UNIT_SRC}" /etc/systemd/system/thermectd.service
systemctl daemon-reload
systemctl enable --now thermectd.service

echo "==> Installing custom icon, start-menu launcher & login autostart"
install -d -m 0755 /usr/share/icons/hicolor/scalable/apps
install -m 0644 "${ICON_SRC}" /usr/share/icons/hicolor/scalable/apps/thermect.svg
install -m 0644 "${DESKTOP_SRC}" /usr/share/applications/thermect.desktop
if [[ -n "${TARGET_USER}" && "${TARGET_USER}" != "root" ]]; then
  TARGET_HOME="$(getent passwd "${TARGET_USER}" | cut -d: -f6)"
  if [[ -n "${TARGET_HOME}" ]]; then
    install -d -o "${TARGET_USER}" -g "${TARGET_USER}" "${TARGET_HOME}/.local/share/applications"
    install -m 0644 -o "${TARGET_USER}" -g "${TARGET_USER}" \
      "${DESKTOP_SRC}" "${TARGET_HOME}/.local/share/applications/thermect.desktop"
    install -d -o "${TARGET_USER}" -g "${TARGET_USER}" "${TARGET_HOME}/.config/autostart"
    install -m 0644 -o "${TARGET_USER}" -g "${TARGET_USER}" \
      "${DESKTOP_SRC}" "${TARGET_HOME}/.config/autostart/thermect.desktop"
    if [[ -d "${TARGET_HOME}/Desktop" ]]; then
      install -m 0755 -o "${TARGET_USER}" -g "${TARGET_USER}" \
        "${DESKTOP_SRC}" "${TARGET_HOME}/Desktop/thermect.desktop"
    fi
    echo "    Start menu, Desktop & autostart entries installed for ${TARGET_USER}"
  fi
fi
command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database /usr/share/applications || true
command -v gtk-update-icon-cache >/dev/null 2>&1 && gtk-update-icon-cache -f -t /usr/share/icons/hicolor || true

echo "==> Waiting for /run/thermect.sock"
for _ in $(seq 1 40); do
  [[ -S /run/thermect.sock ]] && break
  sleep 0.1
done

ls -la /run/thermect.sock || true
systemctl --no-pager --lines=5 status thermectd.service || true

cat <<EOF

Deployment complete!
- System service: thermectd.service (enabled on startup)
- Desktop launcher: thermect (also added to login autostart)
- Next: Log out and back in once so your session picks up the 'thermect' group,
  then run the safe live hardware verification script:
    python3 ./scripts/live_hw_test.py --all
  (or via sg while in your current shell: sg thermect -c "python3 ./scripts/live_hw_test.py --all")
EOF
