#!/usr/bin/env bash
# ZWO Camera Studio: local ARM64 installer with Argon2id (Debian 13 / Raspberry Pi OS).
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
if id zwo-studio >/dev/null 2>&1; then
  echo 'Account zwo-studio already exists; refusing to reuse it automatically.' >&2
  exit 1
fi
[[ -t 0 ]] || { echo 'Run interactively to choose the administrator password.' >&2; exit 1; }
help_output=$("$src/zwo-camera-studio" --help)
grep -q 'reset-password' <<< "$help_output" || { echo 'Package lacks password recovery.' >&2; exit 1; }
# Use a private, root-owned temporary directory; no password in argv or environment.
umask 077
secret_tmp=$(mktemp -d /tmp/zwo-install.XXXXXXXX)
trap 'rm -rf -- "$secret_tmp"' EXIT
printf '\nChoose the admin password (8–128 printable ASCII characters without spaces).\n'
env -u ZWO_WEB_PASSWORD ZWO_AUTH_CONFIG="$secret_tmp/auth.phc" \
  "$src/zwo-camera-studio" reset-password
[[ -f "$secret_tmp/auth.phc" && ! -L "$secret_tmp/auth.phc" ]] && \
  grep -q '^\$argon2id\$' "$secret_tmp/auth.phc" || { echo 'No Argon2id hash generated.' >&2; exit 1; }

apt-get update
apt-get install -y --no-install-recommends ffmpeg libusb-1.0-0 libstdc++6 libgcc-s1 curl ca-certificates

groupadd -f zwo-camera
if ! id zwo-studio >/dev/null 2>&1; then
  useradd --system --gid zwo-camera --groups video --home-dir "$state" --no-create-home --shell /usr/sbin/nologin zwo-studio
else
  echo 'Account zwo-studio already exists; refusing to reuse it automatically.' >&2
  exit 1
fi
install -d -m 755 "$app" "$app/runtime" "$conf"
install -d -o zwo-studio -g zwo-camera -m 750 "$state"
install -m 755 "$src/zwo-camera-studio" "$app/"
install -m 644 "$src/runtime/libASICamera2.so" "$app/runtime/"
install -m 755 "$src/runtime/mediamtx" "$app/runtime/"

cat > /etc/udev/rules.d/99-zwo-camera.rules <<'RULE'
SUBSYSTEM=="usb", ENV{DEVTYPE}=="usb_device", ATTR{idVendor}=="03c3", MODE="0660", GROUP="zwo-camera"
RULE
chmod 644 /etc/udev/rules.d/99-zwo-camera.rules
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
chmod 644 "$conf/network.toml"
cat > "$state/video.toml" <<'TOML'
width = 1920
height = 1080
fps = 5
bitrate_kbps = 4000
encoder = "h264_v4l2m2m"
TOML
chown zwo-studio:zwo-camera "$state/video.toml"
chmod 600 "$state/video.toml"
install -o zwo-studio -g zwo-camera -m 600 "$secret_tmp/auth.phc" "$state/auth.phc"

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
Environment=ZWO_AUTH_CONFIG=/var/lib/zwo-camera-studio/auth.phc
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
chmod 644 "$unit"
systemd-analyze verify "$unit"
systemctl daemon-reload
# Do not start or enable until operator has stopped the development instance.
printf '\nInstalled. Stop any development stream first, then run:\n'
printf '  sudo -u zwo-studio /opt/zwo-camera-studio/zwo-camera-studio info\n'
printf '  sudo systemctl enable --now zwo-camera-studio\n'
printf '  Login: admin / the password chosen during installation.\n'
printf '  For password recovery, stop the service and run reset-password as zwo-studio with ZWO_AUTH_CONFIG set.\n'
printf 'HTTP and unauthenticated video streams: trusted LAN only.\n'
