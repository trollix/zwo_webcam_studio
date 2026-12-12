#!/usr/bin/env bash
# Build a local or external-MediaMTX test distribution on Debian 13 ARM64.
# Runtime dependencies (including FFmpeg) are managed by the installer.
# Not for public redistribution until third-party licensing is reviewed.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
[[ $(uname -s) == Linux && $(uname -m) == aarch64 ]] || {
  echo 'Run on native Linux ARM64.' >&2; exit 1;
}
. /etc/os-release
[[ ${VERSION_CODENAME:-} == trixie ]] || {
  echo 'This build targets Debian 13 (trixie).' >&2; exit 1;
}
mode=local
case $# in
  0) ;;
  1) [[ $1 == --external-mediamtx ]] || { echo 'Usage: stage-linux-arm64.sh [--external-mediamtx]' >&2; exit 1; }; mode=external ;;
  *) echo 'Usage: stage-linux-arm64.sh [--external-mediamtx]' >&2; exit 1 ;;
esac
sdk=${ZWO_SDK:-vendor/zwo/linux-arm64/libASICamera2.so}
mtx_sha=licenses/MediaMTX-1.22.1-linux-arm64.sha256
mtx_info=licenses/MediaMTX-1.22.1-linux-arm64.buildinfo.txt
installer=scripts/install-zwo-linux-arm64.sh
updater=scripts/update-zwo-linux-arm64.sh
for f in "$sdk" "$installer" "$updater" LICENSE \
  licenses/ZWO-1.42.txt licenses/ZWO-1.42-linux-arm64.sha256 \
  licenses/MediaMTX.txt "$mtx_sha" "$mtx_info" licenses/THIRD-PARTY.md \
  licenses/about-linux.toml licenses/about.hbs; do
  [[ -f "$f" ]] || { echo "Missing: $f" >&2; exit 1; }
done
# Tie the ZWO license to the exact official binary selected for staging.
expected=$(cat licenses/ZWO-1.42-linux-arm64.sha256)
actual=$(sha256sum "$sdk" | cut -d ' ' -f1)
[[ $expected =~ ^[0-9a-f]{64}$ && $actual == "$expected" ]] || {
  echo 'ZWO SDK does not match the recorded official 1.42 ARM64 binary.' >&2; exit 1;
}
mtx_expected=$(cat "$mtx_sha")
[[ $mtx_expected =~ ^[0-9a-f]{64}$ ]] || { echo 'Invalid MediaMTX archive SHA256.' >&2; exit 1; }
if [[ $mode == local ]]; then
  mediamtx=${ZWO_MEDIAMTX:-$(command -v mediamtx || true)}
  [[ -n $mediamtx && -x $mediamtx ]] || { echo 'Missing local MediaMTX executable.' >&2; exit 1; }
  mtx_version=$("$mediamtx" --version)
  case "$mtx_version" in
    v1.22.1|1.22.1) ;;
    *) echo "MediaMTX version differs from the reviewed version: $mtx_version" >&2; exit 1 ;;
  esac
fi
command -v cargo-about >/dev/null || {
  echo 'Build tool missing: cargo-about. Install it with cargo install cargo-about --version 0.9.3 --locked --features cli.' >&2; exit 1;
}
# Build with the checked-in dependency lockfile.
cargo build --release --locked
bin=target/release/zwo-camera-studio
help_output=$("$bin" --help)
first_line=${help_output%%$'\n'*}
version=${first_line#ZWO Camera Studio v}
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+[A-Za-z0-9.+-]*$ ]] || {
  echo 'Cannot determine application version.' >&2; exit 1;
}
mkdir -p dist
# Fresh staging: no existing TOML files, keys or other private data enter the archive.
tmp=$(mktemp -d "$PWD/dist/.stage-arm64.XXXXXXXX")
trap 'rm -rf -- "$tmp"' EXIT
root="$tmp/linux-arm64"
install -d -m 755 "$root/runtime"
install -m 755 "$bin" "$root/zwo-camera-studio"
install -m 644 "$sdk" "$root/runtime/libASICamera2.so"
if [[ $mode == local ]]; then
  install -m 755 "$mediamtx" "$root/runtime/mediamtx"
else
  printf '%s\n' 'v1.22.1' > "$root/runtime/mediamtx.external"
fi
install -m 755 "$installer" "$tmp/install-zwo-linux-arm64.sh"
install -m 755 "$updater" "$tmp/update-zwo-linux-arm64.sh"
# Copy only reviewed, explicitly named files. Never copy a whole personal directory.
install -d -m 755 "$tmp/licenses"
install -m 644 LICENSE "$tmp/LICENSE"
for f in ZWO-1.42.txt ZWO-1.42-linux-arm64.sha256 MediaMTX.txt MediaMTX-1.22.1-linux-arm64.sha256 MediaMTX-1.22.1-linux-arm64.buildinfo.txt THIRD-PARTY.md; do
  install -m 644 "licenses/$f" "$tmp/licenses/$f"
done
cargo about generate --locked --fail -c licenses/about-linux.toml \
  licenses/about.hbs > "$tmp/licenses/Rust-dependencies.txt"
[[ -s "$tmp/licenses/Rust-dependencies.txt" ]] || { echo 'Empty Rust license report.' >&2; exit 1; }
for f in "$root/zwo-camera-studio" "$root/runtime/libASICamera2.so"; do
  deps=$(ldd "$f")
  printf '%s\n' "$deps"
  if grep -q 'not found' <<< "$deps"; then
    echo "Unresolved dependency: $f" >&2; exit 1
  fi
done
{
  printf 'Application: %s\n' "$version"
  printf 'Git commit: %s\n' "$(git rev-parse HEAD)"
  printf 'Working tree (tracked files): %s\n' "$(if git diff --quiet HEAD --; then echo clean; else echo modified; fi)"
  printf 'Target: Debian 13 / Linux ARM64\n'
  rustc --version
  cargo about --version
  printf 'MediaMTX: v1.22.1 (%s)\n' "$mode"
  printf 'Upstream MediaMTX archive SHA256: %s\n' "$mtx_expected"
  printf 'SDK SHA256: '
  sha256sum "$root/runtime/libASICamera2.so" | cut -d ' ' -f1
} > "$tmp/BUILD-INFO.txt"
name="zwo-camera-studio-${version}-linux-arm64-${mode}.tar.gz"
# Archive only the explicitly staged files. Never archive the development directory.
tar -C "$tmp" -czf "$tmp/$name" linux-arm64 install-zwo-linux-arm64.sh update-zwo-linux-arm64.sh BUILD-INFO.txt LICENSE licenses
mv -f -- "$tmp/$name" "dist/$name"
(cd dist && sha256sum "$name" > "$name.sha256")
printf '\nTest package (not approved for public redistribution):\n'
ls -lh "dist/$name" "dist/$name.sha256"
tar -tzf "dist/$name"
printf '\nUse the contents extracted from this new archive, not an old dist/linux-arm64 directory.\n'
