# ZWO Camera Studio — Product specification

**Status:** Draft for approval · **Target:** v2.0.0 · **Baseline:** working Python v1.2 prototype

## 1. Purpose

Turn a ZWO ASI USB astronomy camera into a standalone IP camera. An end user downloads a platform-specific executable, connects a supported camera, runs the application and opens a browser. RTSP clients such as go2rtc can consume the stream without a dedicated integration. No cloud account, Python, Docker, INDI or development toolchain is required by the end user.

## 2. Target platforms

| Platform | Initial OS / architecture | Rust target | Preferred encoder | Validation status |
|---|---|---|---|---|
| Raspberry Pi 4 | Raspberry Pi OS Lite 64-bit, Trixie | `aarch64-unknown-linux-gnu` | `h264_v4l2m2m` | Python baseline tested; Rust pending |
| Raspberry Pi 5 | Raspberry Pi OS Lite 64-bit, Trixie | `aarch64-unknown-linux-gnu` | `libx264` | Pending |
| Windows | Windows 11 x64 | `x86_64-pc-windows-msvc` | Available hardware encoder, then `libx264` | Pending |
| macOS | Apple Silicon, ARM64 | `aarch64-apple-darwin` | `h264_videotoolbox`, then `libx264` | Pending |

Windows ARM64, Intel macOS and Linux x86-64 are outside the initial support commitment. Minimum supported OS versions beyond the initial test systems will be documented after testing. Three release executables cover the four targets; the same Linux ARM64 build must run on both Pis.

## 3. Functional requirements for v2.0

| ID | Requirement | Acceptance criterion |
|---|---|---|
| F01 | Camera discovery | List SDK-visible cameras and identify a selected device without hard-coded model, resolution, IP or account. One active camera per instance. |
| F02 | Capability discovery | Read supported pixel formats, ROI constraints, binning and controls (limits, defaults, auto support, writable status) from the SDK; unavailable controls are not presented as usable. |
| F03 | Capture | Capture color frames on ASI662MC; design for mono and other supported models. Respect geometry, stride, Bayer pattern and channel order. |
| F04 | Live controls | Gain, exposure, red/blue white balance and automatic white balance when supported; show requested and applied values separately. Control changes within supported bounds do not restart the video stream. |
| F05 | Encoding | H.264 stream with hardware probe and software fallback; expose selected encoder and effective dimensions/cadence. Baseline 1920×1080 at target 5 fps, 2 Mbit/s. |
| F06 | Streaming | RTSP, WebRTC and HLS; default path `zwo`; VLC and go2rtc playback; multiple viewers do not reopen the USB camera. |
| F07 | Web UI | Embedded HTML/CSS/JS, English and French, live preview, actual control values, camera/service status, version, diagnostics. No external CDN required. |
| F08 | Persistence | Save validated settings atomically, distinguish per-camera preferences, reload on restart and preserve settings on upgrade. |
| F09 | Recovery | Handle absent/unplugged camera, capture or encoder failure, and media-server failure; recover with bounded retries, no busy loop, clear status. |
| F10 | CLI | `--version`, `doctor`, `cameras`, foreground run and platform-appropriate service installation/removal (explicit privilege elevation only when needed). |
| F11 | Security | Safe default bind/access policy; local publisher restrictions; authenticated remote settings changes; documented LAN exposure and security limitations. No public Internet exposure by default. |
| F12 | Delivery | One downloadable executable per platform is the objective. If dependency licenses or OS prerequisites prevent this, provide a documented, minimal alternative rather than claiming full autonomy. |

## 4. Camera roadmap and resolution

- ASI662MC (1920×1080) is the initial physical reference. The Python v1.2 behavior is the regression reference, not proof that the Rust port works.
- ASI585MC (3840×2160) is the next physical target. Support must not be announced until tested. The architecture must allow 4K capture and independent Full HD streaming; native 4K streaming is conditional on encoder capability and measured throughput. Do not equate 4K acquisition with 4K encoding.
- Other ZWO ASI models are candidates; capability discovery is not a guarantee of universal support. Mono capture and device-specific controls need their own tests.
- Acquisition resolution, output resolution, acquisition cadence and stream cadence are separate concepts. Long exposures with repeated last frames at stable output timestamps are planned; no false claim of new captured frames.
- For v2.0, reproduce the validated baseline exposure/cadence behavior (5 fps; exposure capped at 180 ms at that preset). Advanced long-exposure scheduling, auto gain/exposure and astronomical profiles follow after parity unless explicitly brought forward.

## 5. Non-functional requirements

- Local-first operation, no telemetry sent without consent, no Internet dependency in normal runtime after prerequisites are available.
- Least privilege; no administrator/root needed for ordinary capture and streaming where device permissions are configured.
- Bounded frame buffers, explicit drop policy, useful logs without secrets or private LAN configuration in release artifacts.
- Graceful shutdown, no orphaned helper processes, atomic settings, versioned schema and a documented rollback path.
- Prefer native hardware encoding where a real probe succeeds. Publish measured CPU/RAM, frame cadence, temperature and stability rather than speculative claims.
- Initial UI and documentation in English and French. Independent community project; no implied ZWO endorsement.

## 6. Out of scope for initial stable release

Allsky image stacking, scientific FITS processing, observatory automation, cloud access, multi-camera capture in one instance, other camera vendors and a native desktop GUI. These are possible future extensions, not commitments.

## 7. Release gate

All four target systems must pass the physical validation matrix in [ROADMAP.md](ROADMAP.md), and dependency redistribution must be reviewed before a stable release is advertised. A pre-release may be published with explicit platform and prerequisite limitations. No claim of ASI585MC support until that device is physically tested.
