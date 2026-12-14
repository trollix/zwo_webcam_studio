# ZWO Camera Studio

**Turn your ZWO ASI astronomy camera into a standalone IP streaming camera.**

![Version](https://img.shields.io/badge/version-2.0.0--rc.1-4169E1)
![Language](https://img.shields.io/badge/language-Rust-48D1CC)
![License](https://img.shields.io/badge/license-MIT-4169E1)
![Status](https://img.shields.io/badge/status-release%20candidate-C71585)

ZWO Camera Studio is a Rust application for controlling a USB-connected ZWO astronomy camera and publishing live video over a local network. It combines the ZWO ASI SDK, FFmpeg and MediaMTX with an embedded web control panel. It is designed for all-sky projects, weather monitoring and live astronomical observation.

## Features

- Live camera control: gain, exposure, white balance and other SDK-supported controls.
- Persistent camera and video settings, with configurable resolution, frame rate, bitrate and encoder.
- Live RTSP, HLS and WebRTC streaming with supervised media processes.
- Hardware H.264 encoding validated on Raspberry Pi 4 with `h264_v4l2m2m`.
- Password-protected administration, Argon2id password storage, session login and logout, and password visibility controls.
- Optional native HTTPS for the control panel and browser video endpoints.
- RoyalBlue & Co light and dark themes with a remembered browser preference.
- English, French and German interface translations.
- Command-line camera inspection, still capture and recording tools.
- Linux ARM64 installation and upgrade scripts, including automatic rollback after a failed startup check.

## Interface

### Dark theme

![ZWO Camera Studio dark theme with live WebRTC preview](docs/images/zwo-dark.webp)

### Light theme

![ZWO Camera Studio light theme with live WebRTC preview](docs/images/zwo-light.webp)

Actual development screenshots, captured shortly before the RC1 version bump and the final logout-button color adjustment. Both show a live ASI662MC stream.

The palette uses **RoyalBlue** (`#4169E1`), **MediumTurquoise** (`#48D1CC`), **MediumVioletRed** (`#C71585`) and **Gold** (`#FFD700`), with contrast-adjusted shades where needed.

## Release status and tested hardware

**2.0.0-rc.2 is a prerelease, not a stable production release.**

| Platform | Validation status |
| --- | --- |
| Raspberry Pi 4 / Debian 13 ARM64 / ASI662MC | Physical camera, streaming, web controls, authentication, HTTPS and startup-failure rollback tested |
| macOS ARM64 | Build and automated tests validated; complete physical-camera validation not claimed |
| Ubuntu 24.04 ARM64 | GitHub Actions build and automated tests validated |
| Raspberry Pi 5 | Physical validation pending |
| Windows x64 | Validation pending |
| Other ZWO camera models | Compatibility not yet verified |

A previous native-HTTPS development build completed a continuous 25-hour 21-minute service run with zero systemd restarts. The observed Raspberry Pi 4 video profile was 1920 × 1080 at approximately 5 fps, 4 Mbit/s, using hardware H.264 encoding. This is a tested configuration, not a performance guarantee or a frame-loss measurement for every device or the final RC1 build.

## Build and run locally

This RC is intended for developers and early testers. No ready-to-install binary package is offered with this release.

Prerequisites:

- Rust and Cargo (stable toolchain supporting Rust edition 2024).
- A supported USB ZWO ASI camera and the official ASI SDK for your OS and architecture (SDK 1.42 was used in development).
- FFmpeg and MediaMTX (1.22.1 was used in development), installed locally and available in `PATH`, or configured with `ZWO_FFMPEG` and `ZWO_MEDIAMTX`.
- Appropriate USB access permissions and runtime libraries. On Linux, the system installer uses FFmpeg, libusb and the relevant C/C++ runtime libraries.

```sh
git clone https://github.com/trollix/zwo_webcam_studio.git
cd zwo_webcam_studio
cargo build --release --locked
```

Set `ZWO_SDK` to the absolute path of the SDK shared library when it is not in the expected development location. See [PORTABLE.md](PORTABLE.md) for runtime paths and overrides.

With the camera connected and no other application using it:

```sh
./target/release/zwo-camera-studio --help
./target/release/zwo-camera-studio info
./target/release/zwo-camera-studio reset-password
./target/release/zwo-camera-studio serve
```

Run `reset-password` only while the server is stopped. It prompts for the password without echo. Keep the password hash private. These commands start a local development instance; they are not a replacement for a clean-system installation test. The default control address is `http://127.0.0.1:8080/`. For remote LAN access, configure the bind address, credentials and trusted HTTPS as described in [PASSWORDS.md](PASSWORDS.md) and [TLS.md](TLS.md).

The Debian 13 ARM64 staging, installation and update scripts are available in [scripts/](scripts/). They are intended for local test builds. Read their prerequisites and [third-party notices](licenses/THIRD-PARTY.md) before use. Do not redistribute local test bundles without checking the applicable licenses and notices.

## Network and security

| Default port | Purpose |
| --- | --- |
| TCP 8080 | Web control panel, HTTP or optional HTTPS |
| TCP 8554 | RTSP video (unencrypted) |
| TCP 8888 | HLS, HTTP or optional HTTPS |
| TCP 8889 | WebRTC HTTP signaling, HTTP or optional HTTPS |
| UDP 8189 | WebRTC media transport |

> **Trusted local networks only.** The administration password protects the control panel, not the direct MediaMTX video streams. RTSP is unencrypted; video readers remain unauthenticated. Do not expose these ports directly to the Internet. HTTPS requires a certificate trusted by the client and valid for the hostname or IP address used. Never commit private keys, passwords or local authentication files.

## Documentation

- [Architecture](ARCHITECTURE.md) and [specification](SPECIFICATION.md)
- [Passwords and account recovery](PASSWORDS.md)
- [Native HTTPS configuration](TLS.md)
- [Portable runtime and staging](PORTABLE.md)
- [Translations](TRANSLATIONS.md) and [logging](LOGGING.md)
- [Development roadmap](ROADMAP.md)
- [RC2 release notes](docs/release-notes-2.0.0-rc.2.md)
- [RC1 release notes](docs/release-notes-2.0.0-rc.1.md)

## License and dependencies

The ZWO Camera Studio application is licensed under the [MIT License](LICENSE). Third-party software, including the ZWO ASI SDK, FFmpeg, MediaMTX and Rust dependencies, retains its own licensing conditions. See [third-party notices](licenses/THIRD-PARTY.md). No affiliation with or endorsement by ZWO is implied.

Feedback and reproducible bug reports are welcome through [GitHub Issues](https://github.com/trollix/zwo_webcam_studio/issues). Include the OS, architecture, camera model, software version and relevant logs, without credentials or private keys.
