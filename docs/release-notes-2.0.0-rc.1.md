# ZWO Camera Studio 2.0.0-rc.1

First public release candidate of the Rust implementation, intended for early testers.

## Highlights

- Embedded web camera controls and live RTSP, HLS and WebRTC streaming.
- Hardware H.264 encoding tested on Raspberry Pi 4 with the ASI662MC.
- Argon2id password storage, session authentication, logout and password change with visibility toggles.
- Optional native HTTPS and verified HTTPS upgrade checks.
- Light and dark themes using the RoyalBlue & Co palette; English, French and German UI.
- Linux ARM64 updater with automatic rollback tested after an intentionally failed startup.

## Validation and limitations

- Physical hardware validation: Raspberry Pi 4, Debian 13 ARM64, ASI662MC.
- ARM64 CI builds and automated tests passed on macOS and Ubuntu during development. The final tagged revision must pass CI before publication.
- A preceding development build completed a 25 h 21 min continuous run without a systemd restart; this is not a new endurance test of RC1.
- Clean-system installation and the full hardware matrix remain pending. Pi 5, Windows and other camera models are not claimed as validated.
- Rollback has been tested after startup failure, not every possible configuration migration failure.
- The control panel is password protected, but direct video streams remain unauthenticated. RTSP is unencrypted. Use a trusted LAN; do not expose the service directly to the Internet.
- Source-focused prerelease; no separately packaged executable/runtime bundles. Third-party components retain their own licenses.

See the [README](../README.md) for prerequisites, usage and documentation.
