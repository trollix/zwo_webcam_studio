#!/bin/bash
# Local staging only: Homebrew dylib dependencies are not relocated yet.
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ "$(uname -s)" != Darwin || "$(uname -m)" != arm64 ]]; then
  echo 'Run this script on native Apple Silicon macOS.' >&2; exit 1
fi
sdk="${ZWO_SDK:-vendor/zwo/macos-arm64/libASICamera2.dylib}"
ffmpeg="${ZWO_FFMPEG:-$(command -v ffmpeg)}"
mediamtx="${ZWO_MEDIAMTX:-$(command -v mediamtx)}"
for f in "$sdk" "$ffmpeg" "$mediamtx"; do
  [[ -f "$f" ]] || { echo "Missing dependency: $f" >&2; exit 1; }
done
cargo build --release
root="$PWD/dist/macos-arm64"
mkdir -p "$root/runtime"
cp target/release/zwo-camera-studio "$root/zwo-camera-studio"
cp -L "$sdk" "$root/runtime/libASICamera2.dylib"
cp -L "$ffmpeg" "$root/runtime/ffmpeg"
cp -L "$mediamtx" "$root/runtime/mediamtx"
chmod +x "$root/zwo-camera-studio" "$root/runtime/ffmpeg" "$root/runtime/mediamtx"
# Do not overwrite locally edited portable profiles.
for config in config.toml video.toml network.toml; do
  if [[ -f "$config" && ! -e "$root/$config" ]]; then
    cp "$config" "$root/$config"
  fi
done
printf '\nLocal test bundle: %s\n' "$root"
printf 'Not redistributable yet: copied binaries may depend on Homebrew libraries.\n'
