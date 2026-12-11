#!/usr/bin/env bash
# ZWO Camera Studio: local ARM64 test installer (Debian 13 / Raspberry Pi OS).
# Install a previously built distribution; no compilation or remote binary download.
set -euo pipefail

[[ $EUID -eq 0 ]] || { echo 'Run with sudo.' >&2; exit 1; }
[[ $# -eq 1 ]] || { echo "Usage: sudo bash $0 /path/to/dist/linux-arm64" >&2; exit 1; }
[[ $(dpkg --print-architecture) == arm64 ]] || { echo 'ARM64 required.' >&2; exit 1; }
. /etc/os-release
[[ ${VERSION_CODENAME:-} == trixie ]] || { echo 'This test installer targets Debian 13 (trixie).' >&2; exit 1; }
src=$(realpath "$1")
for f in zwo-camera-studio runtime/libASICamera2.so runtime/mediamtx; do
  [[ -f "$src/$f" ]] || { echo "Missing $src/$f" >&2; exit 1; }
done
app=/opt/zwo-camera-studio
state=/var/lib/zwo-camera-studio
conf=/etc/zwo-camera-studio
unit=/etc/systemd/system/zwo-camera-studio.service
# Do not replace an existing service or its executables in this first-install test.
[[ ! -e "$unit" && ! -e "$app" ]] || { echo 'Existing installation found; no files replaced.' >&2; exit 1; }
[[ ! -e "$conf" && ! -e "$state" ]] || { echo 'Existing settings found; no files replaced.' >&2; exit 1; }

apt-get update
apt-get install -y --no-install-recommends ffmpeg libusb-1.0-0 libstdc++6 libgcc-s1

groupadd -f zwo-camera
if ! id zwo-studio >/dev/null 2>&1; then
  useradd --system --gid zwo-camera --groups video --home-dir "$state" --no-create-home --shell /usr/sbin/nologin zwo-studio
else
  echo 'Account zwo-studio already exists; refusing to reuse it automatically.' >&2
  exit 1
fi
install -d -m 755 "$app/runtime" "$conf"
install -d -o zwo-studio -g zwo-camera -m 750 "$state"
install -m 755 "$src/zwo-camera-studio" "$app/"
install -m 644 "$src/runtime/libASICamera2.so" "$app/runtime/"
install -m 755 "$src/runtime/mediamtx" "$app/runtime/"

cat > /etc/udev/rules.d/99-zwo-camera.rules <<'RULE'
SUBSYSTEM=="usb", ENV{DEVTYPE}=="usb_device", ATTR{idVendor}=="03c3", MODE="0660", GROUP="zwo-camera"
RULE
udevadm control --reload-rules
udevadm trigger --action=add --subsystem-match=usb --attr-match=idVendor=03c3
udevadm settle

cat > "$conf/network.toml" <<'TOML'
web_bind = "0.0.0.0"
web_port = 8080
rtsp_port = 8554
hls_port = 8888
webrtc_port = 8889
webrtc_udp_port = 8189
TOML
cat > "$state/video.toml" <<'TOML'
width = 1920
height = 1080
fps = 5
bitrate_kbps = 4000
encoder = "h264_v4l2m2m"
TOML
chown zwo-studio:zwo-camera "$state/video.toml"
chmod 600 "$state/video.toml"
# Generate a distinct password per installation; never add this file to Git.
(umask 077; printf 'ZWO_WEB_PASSWORD=%s\n' "$(od -An -N16 -tx1 /dev/urandom | tr -d ' \n')" > "$conf/web.env")

cat > "$unit" <<'UNIT'
[Unit]
Description=ZWO Camera Studio
After=network.target
StartLimitIntervalSec=0

[Service]
Type=simple
User=zwo-studio
Group=zwo-camera
SupplementaryGroups=video
WorkingDirectory=/var/lib/zwo-camera-studio
Environment=ZWO_CONFIG=/var/lib/zwo-camera-studio/config.toml
Environment=ZWO_VIDEO_CONFIG=/var/lib/zwo-camera-studio/video.toml
Environment=ZWO_NETWORK_CONFIG=/etc/zwo-camera-studio/network.toml
Environment=ZWO_FFMPEG=/usr/bin/ffmpeg
EnvironmentFile=/etc/zwo-camera-studio/web.env
ExecStart=/opt/zwo-camera-studio/zwo-camera-studio serve
Restart=always
RestartSec=10
KillSignal=SIGINT
KillMode=mixed
TimeoutStopSec=30
NoNewPrivileges=true
UMask=0027

[Install]
WantedBy=multi-user.target
UNIT
systemd-analyze verify "$unit"
systemctl daemon-reload
# Do not start or enable until operator has stopped the development instance.
printf '\nInstalled. Stop any development stream first, then run:\n'
printf '  sudo -u zwo-studio /opt/zwo-camera-studio/zwo-camera-studio info\n'
printf '  sudo systemctl enable --now zwo-camera-studio\n'
printf '  sudo cat /etc/zwo-camera-studio/web.env\n'
printf 'HTTP and unauthenticated video streams: trusted LAN only.\n'
