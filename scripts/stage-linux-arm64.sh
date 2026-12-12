#!/usr/bin/env bash
# Build a local test distribution on Debian 13 ARM64 / Raspberry Pi OS.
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
sdk=${ZWO_SDK:-vendor/zwo/linux-arm64/libASICamera2.so}
mediamtx=${ZWO_MEDIAMTX:-$(command -v mediamtx)}
installer=scripts/install-zwo-linux-arm64.sh
updater=scripts/update-zwo-linux-arm64.sh
for f in "$sdk" "$mediamtx" "$installer" "$updater"; do
  [[ -f "$f" ]] || { echo "Missing: $f" >&2; exit 1; }
done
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
install -m 755 "$mediamtx" "$root/runtime/mediamtx"
install -m 755 "$installer" "$tmp/install-zwo-linux-arm64.sh"
install -m 755 "$updater" "$tmp/update-zwo-linux-arm64.sh"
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
  "$root/runtime/mediamtx" --version
  printf 'SDK SHA256: '
  sha256sum "$root/runtime/libASICamera2.so" | cut -d ' ' -f1
} > "$tmp/BUILD-INFO.txt"
name="zwo-camera-studio-${version}-linux-arm64-local.tar.gz"
# Archive only the explicitly staged files. Never archive the development directory.
tar -C "$tmp" -czf "$tmp/$name" linux-arm64 install-zwo-linux-arm64.sh update-zwo-linux-arm64.sh BUILD-INFO.txt
mv -f -- "$tmp/$name" "dist/$name"
(cd dist && sha256sum "$name" > "$name.sha256")
printf '\nLocal test package (not approved for public redistribution):\n'
ls -lh "dist/$name" "dist/$name.sha256"
tar -tzf "dist/$name"
printf '\nUse the contents extracted from this new archive, not an old dist/linux-arm64 directory.\n'
