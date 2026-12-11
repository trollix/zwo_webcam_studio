# Portable runtime (local staging)

When `runtime/` exists next to the executable, the SDK and available media helpers are resolved there, and configuration defaults to the executable directory. Use a writable directory. Overrides (`ZWO_SDK`, `ZWO_FFMPEG`, `ZWO_MEDIAMTX`, `ZWO_CONFIG`, `ZWO_VIDEO_CONFIG`, `ZWO_NETWORK_CONFIG`) remain available. Missing media helpers fall back to PATH. In development without `runtime/`, previous working-directory paths are preserved.

Run `bash scripts/stage-macos-arm64.sh` on the Mac after compiling and testing. This is a **local staging bundle only**, not a self-contained release. It copies current SDK, FFmpeg and MediaMTX and existing TOML profiles without overwriting existing portable profiles. Do not upload `dist/` or personal settings. Add `/dist/` to `.gitignore`.

Test from a different working directory using the full path to `dist/macos-arm64/zwo-camera-studio info` and `serve`. Stop the previous server before `serve`. The staged binaries may still depend on Homebrew, especially libusb and FFmpeg's linked libraries. The next steps are dependency closure/relocation, OS-specific signing and driver requirements, license review, and clean-machine tests. No third-party binaries are included in this source archive.
