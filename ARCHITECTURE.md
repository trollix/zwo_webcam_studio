# ZWO Camera Studio — Technical architecture

**Status:** Proposed · **Target:** v2.0.0 · See [SPECIFICATION.md](SPECIFICATION.md)

## 1. Decisions

Rust is the application and orchestration layer. Use the official ZWO ASI SDK through a narrow FFI adapter, Axum/Tokio for HTTP and coordination, FFmpeg for video encoding, MediaMTX for transport, TOML for durable configuration, and tracing for logs. Keep the existing HTML/CSS/JS behavior as a visual and functional reference. Avoid rewriting the streaming protocols. Specific crate versions and dependency hashes will be locked once the first builds succeed.

A single download is the distribution goal, not a promise of a single process or a fully statically linked binary. The SDK and media helpers may need extraction to a private per-version runtime directory or external provisioning, subject to licensing, dependencies and OS policies.

```mermaid
flowchart LR
    C[ZWO ASI USB camera] --> S[SDK adapter / FFI]
    S --> A[Dedicated capture worker]
    A --> Q[Bounded latest-frame buffer]
    Q --> E[Format / scale / cadence stage]
    E --> F[FFmpeg child]
    F -->|RTSP publish on loopback| M[MediaMTX child]
    M --> R[RTSP clients / go2rtc]
    M --> V[WebRTC / HLS preview]
    U[Browser / API client] --> W[Axum web API]
    W -->|Validated control commands| A
    A -->|Actual state| W
    W --> P[Atomic configuration store]
    V --> U
    O[Supervisor] -.-> A
    O -.-> F
    O -.-> M
```

## 2. Proposed repository layout

```text
Cargo.toml
Cargo.lock
src/
  main.rs              # CLI, startup, version
  camera/
    mod.rs             # camera abstraction and capabilities
    zwo.rs             # SDK loader, ABI boundary, safe wrapper
    mock.rs            # test camera
  capture.rs           # acquisition worker and command queue
  video.rs             # frame geometry, format and cadence policy
  encoder.rs           # capability probe and FFmpeg supervision
  streaming.rs         # MediaMTX configuration and supervision
  web.rs               # API and embedded assets
  config.rs            # typed configuration and migration
  supervisor.rs        # lifecycle and recovery
  platform/            # Linux, macOS and Windows adapters
assets/                # HTML, CSS, JS, translations
licenses/              # notices and third-party manifest
scripts/               # developer/build tooling only
.github/workflows/     # CI and tagged release builds
tests/
SPECIFICATION.md
ARCHITECTURE.md
ROADMAP.md
README.md
CHANGELOG.md
```

The Python v1.2 stays in its own historical tag/branch or archive, not in the Rust runtime. Preserve original sources and installation history before creating a Rust branch.

## 3. Camera adapter and ownership

Dynamically load the platform-specific ASI SDK library (`.so`, `.dylib`, `.dll`) using a vetted loader. Generate or check FFI declarations against the exact SDK header for the pinned SDK version, including calling convention, integer width (C `long` differs between Windows and Unix), structure layout, enum constants and buffer length. Validate these in platform builds. Keep `unsafe` code confined to the adapter; own camera handles with RAII and guarantee stop/close on normal exit or errors.

A dedicated blocking worker owns the camera handle and all SDK calls. HTTP handlers communicate with it through bounded messages; they never independently open the camera. Query model properties and controls before accepting configuration. Model-specific workarounds, if needed, belong in the adapter and must be documented. Persist settings by a stable identity where the SDK exposes one; otherwise ask for an explicit device selection rather than assuming enumeration order is stable.

## 4. Video data path

Represent frames with dimensions, pixel format, stride, capture timestamp and sequence number. Validate frame lengths and prevent overflow. Establish channel order with a color target, not assumptions from SDK enum names. Support conversion and independent output geometry; avoid needless full-frame copies. The initial ASI662MC profile uses Full HD, RGB/BGR color capture as confirmed by test, 5 fps and a target bitrate of 2 Mbit/s. Measure actual rates and report drops.

Capture and encoding are independently paced. Use a bounded latest-frame buffer so slow consumers cannot cause unbounded latency; for long exposures, a later scheduler can repeat the most recent image at stream cadence with monotonic timestamps. The UI must report real acquisition cadence separately from stream cadence. Full-resolution still capture is an extension point, not a v2.0 guarantee.

Encoder selection must perform a short real encode, not merely list FFmpeg encoders. Linux ARM64 probes hardware H.264 where applicable and falls back to `libx264`; macOS tries VideoToolbox; Windows probes supported hardware encoders before software fallback. Resolution and codec settings must be validated for the chosen encoder. Restart the encoder only for settings that require it, and disclose interruptions. The Pi 4 hardware encoder targets Full HD; 4K modes require measured validation. Pi 5 initial H.264 path is software.

## 5. Streaming and web API

FFmpeg publishes to a loopback-only authorized MediaMTX path. MediaMTX serves RTSP, WebRTC and HLS. The application supervises one publisher and one media server; viewer connections never create camera instances. Generate config with explicit ports and reachable WebRTC candidates, not a hard-coded IP. Disable unnecessary protocols and listeners. Default ports: 8080 HTTP UI/API, 8554 RTSP, 8888 HLS, 8889 WebRTC HTTP, 8189 UDP ICE; all configurable. Check conflicts before launch and report them clearly.

Proposed API (versioned):

| Method | Route | Meaning |
|---|---|---|
| GET | `/api/v1/info` | Version, camera, selected encoder and endpoints |
| GET | `/api/v1/capabilities` | Supported formats and controls |
| GET | `/api/v1/state` | Requested/applied values, frame age, errors |
| PATCH | `/api/v1/settings` | Validate and request control changes; report revision and outcome |
| GET | `/api/v1/health` | Readiness (fresh frames and live publisher), not only process status |

Initial UI assets compile into the application. No cloud/CDN requirement. Control writes must enforce authentication for remote access, bounded requests and origin/CSRF protections appropriate to the auth mechanism. Default local UI/API binding is loopback until the user explicitly enables LAN access (needed for headless Raspberry Pi operation); service installation must document how to configure credentials and LAN viewing. Video access and publisher permissions must be configured separately. Do not expose unauthenticated write endpoints to the Internet. Remote TLS is a deployment decision to be documented, not an implicit guarantee.

## 6. Lifecycle and deployment

One application supervisor owns the capture worker and child media processes. Use readiness checks before publication, bounded exponential backoff and observable state transitions. Handle signals on Unix and Windows shutdown/control events; terminate children cleanly, use job/process-group mechanisms where appropriate, and release USB handles. Provide diagnostic output for SDK missing, USB access denied, no camera, unavailable encoder, port conflicts and repeated capture failures.

Proposed CLI: `run` (default), `doctor`, `cameras`, `--version`, `install`, `uninstall`. Platform-specific service setup: systemd on Linux; launchd on macOS and Windows Service integration are candidates subject to driver/session tests. Foreground run is the first acceptance target on every OS. Service installation needs explicit elevation; no elevation of the ordinary process simply to avoid USB permissions configuration. Use OS-appropriate application/config/data directories, private temporary/cache directories and atomic config replacement. Never overwrite an existing Python installation implicitly; use different ports or stop old services during migration.

## 7. Distribution and licensing gate

- Proposed MIT license applies only to original project code, subject to maintainer approval. The ZWO SDK, FFmpeg builds, x264 and MediaMTX retain their own licenses.
- Verify exact ZWO SDK distribution terms and any notice/driver obligations with the official SDK package before bundling its library. If redistribution is not authorized, require a user-supplied official SDK or a permitted download flow.
- FFmpeg compiled with libx264 is generally GPL-covered; audit actual build configuration, source availability obligations, notices and codec/patent considerations for the distribution. Keeping FFmpeg as a child process is an architectural choice, not a legal ruling. If obligations cannot be met, distribute no such binary until resolved; document user-installed dependencies instead.
- Verify MediaMTX license and transitive notices for the chosen release. Pin helper versions and verify upstream checksums or a reviewed digest manifest; do not silently fetch latest during release builds.
- For bundled files use private, versioned extraction paths, atomic writes and hash verification; do not execute files from untrusted shared temporary locations. Sign/notarize macOS and Windows artifacts as appropriate, and document platform trust requirements. Some systems may require ZWO drivers or OS runtime packages.
- GitHub Actions builds three target artifacts with locked dependencies, tests, SHA256 sums, third-party notices and reproducible provenance where feasible. Building on CI does not validate camera access or GPU encoders.

## 8. Open decisions

Exact SDK version/redistribution terms, FFmpeg packaging and licensing, minimum OS versions, release authentication defaults and credential bootstrap, Windows/macOS service installation, 4K profiles and measured limits. These must be resolved at the appropriate milestone; none is silently assumed complete.
