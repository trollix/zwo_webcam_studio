# ZWO Camera Studio — Development and release roadmap

**Status:** Proposed · **Target:** v2.0.0 · See [SPECIFICATION.md](SPECIFICATION.md) and [ARCHITECTURE.md](ARCHITECTURE.md)

## 1. Preserve the baseline

- [ ] Snapshot the working Python v1.2 source and configuration templates, excluding secrets, LAN addresses, SDK binaries without redistribution permission, virtual environments and generated state.
- [ ] Record SDK and MediaMTX versions, FFmpeg configuration, actual camera controls and the known-good test conditions. The working ASI662MC/Pi 4 setup used USB 2.0, H.264 hardware encoding, 1080p/5 fps, and became stable after switching from a problematic PoE arrangement to mains power. Do not treat USB 3.0 or every PoE arrangement as validated.
- [ ] Create GitHub repository `zwo-camera-studio`, commit the foundation documents, preserve the baseline in a historical tag/branch or archive, and start `rust-rewrite` from an intentionally chosen commit.
- [ ] Approve the project license and check third-party redistribution terms; no proprietary binaries in Git until permitted.

## 2. Milestones

| Version | Scope | Exit criteria |
|---|---|---|
| `2.0.0-alpha.1` | Rust CLI, SDK adapter | Builds on all three targets; `doctor` and `cameras` work on Pi 4 with ASI662MC; mock tests pass; ABI checked on all targets. |
| `2.0.0-alpha.2` | Capture, frame model, encoder | Actual frames, correct color order, working H.264 encoding on Pi 4 and Pi 5; software fallback tested; no unbounded buffering. |
| `2.0.0-alpha.3` | MediaMTX integration | Local RTSP publication, VLC/go2rtc playback, WebRTC/HLS preview; supervised child shutdown/restart. |
| `2.0.0-alpha.4` | Embedded UI/API | Gain, exposure and manual/auto WB work without restarting the baseline stream; readback, settings persistence, English/French UI. |
| `2.0.0-beta.1` | Feature parity and recovery | Python v1.2 functional parity, settings migration plan, absent/unplugged camera recovery, safe LAN access and diagnostics. |
| `2.0.0-rc.1` | Packaging and cross-platform validation | All four platforms pass the hardware matrix; tested clean OS install; documented prerequisites and rollback; dependency redistribution reviewed. |
| `2.0.0` | Stable public release | All release gates below met; published versioned assets and notes. If a target is untested, keep pre-release status or explicitly revise support scope. |
| `2.1.0` | Advanced astronomy | Long exposures, acquisition/stream cadence independence, auto gain/exposure, day/night profiles, high-resolution stills and ASI585MC validation as hardware becomes available. |

## 3. Physical validation matrix

All cells below are **pending** for the Rust implementation. The Pi 4 Python prototype is a historical reference, not a passed Rust test. The ASI585MC is a future camera; no compatibility claim until physical validation.

| Test | Pi 4 | Pi 5 | Windows x64 | macOS ARM64 |
|---|---|---|---|---|
| Clean OS / documented prerequisites only | Pending | Pending | Pending | Pending |
| Camera discovery and actual frame acquisition | Pending | Pending | Pending | Pending |
| Native preferred encoder or documented fallback | Pending | Pending | Pending | Pending |
| 1080p/5 fps RTSP, WebRTC, HLS playback | Pending | Pending | Pending | Pending |
| Gain, exposure and manual/auto WB with readback | Pending | Pending | Pending | Pending |
| Save settings, exit/relaunch, reboot | Pending | Pending | Pending | Pending |
| Disconnect/reconnect USB; restart failed helper | Pending | Pending | Pending | Pending |
| Stop cleanly, no residual process or camera lock | Pending | Pending | Pending | Pending |
| LAN security, port conflicts, error diagnostics | Pending | Pending | Pending | Pending |
| Extended stability run and resource measurement | Pending | Pending | Pending | Pending |

### Proposed acceptance thresholds (subject to approval)

- Baseline profile: 1920×1080, 5 fps target, 2 Mbit/s target, ASI662MC. Record real input/output rates and actual latency; at least 95% of expected output frames over a 10-minute healthy baseline test, without decode errors or growing delay. Confirm color with a neutral target and distinct red/blue patches.
- 60-minute minimum continuous smoke/soak test per target, with no crash or unbounded memory growth; 24-hour soak on each Pi before stable publication. Record CPU, memory, temperatures, actual encoder, drops and recovery incidents. These are proposed engineering gates, not measured performance claims.
- During a wired Pi baseline run, 100 LAN pings should have zero losses on a known-good network, with SSH remaining responsive. Investigate any regression against a no-capture baseline. Check power quality with a known-good mains supply; PoE is optional and separately validated.
- After reconnecting a supported camera, restore the stream automatically within a proposed 30-second budget once the OS/SDK exposes the device, or show an actionable error. Inject FFmpeg and MediaMTX failures and verify recovery without orphaned processes.
- Verify the original configuration survives restart/upgrade; reject invalid controls and unavailable encoders; no silent overwrite of the working Python deployment.
- Verify the release package on an OS without Rust, Cargo, Python or Docker. Any driver/SDK/runtime prerequisite must be explicitly documented. Test authenticated control access and prevent remote unauthorized writes.

## 4. CI and release process

- Pull requests: formatting, Clippy, unit tests (mock camera), config/API tests, release build checks. Use native target runners or explicitly documented cross-compilation; test actual binary startup where possible. Pin actions and dependency versions. Physical USB/GPU tests remain manual or on dedicated test runners.
- Use SemVer, with the version in `Cargo.toml` as the Rust source of truth; CLI, UI, release tag and notes must agree. Keep a changelog. Alpha/beta/rc tags produce GitHub pre-releases; only approved stable tags produce stable releases. Do not overwrite published assets; issue a new patch version for fixes.
- Release workflow validates a `v<version>` tag, builds and tests, generates hashes, packages notices and publishes only after all required jobs succeed. Maintainer approval is required for stable publication and for changing the public support matrix.

Proposed release assets:

```text
zwo-camera-studio-linux-arm64
zwo-camera-studio-darwin-arm64
zwo-camera-studio-windows-amd64.exe
SHA256SUMS
THIRD_PARTY_NOTICES.txt
```

Single-file runtime delivery is contingent on the packaging/licensing gate. If archives or separately installed dependencies are necessary, name them accurately and document why. Source archives and build instructions must be available; publish corresponding third-party source or offers as required by the actual licenses.

## 5. Definition of done for stable v2.0.0

- [ ] All four platforms validated on actual hardware or scope formally revised and communicated.
- [ ] ASI662MC behavior matches the baseline; supported camera list only includes verified models.
- [ ] Clean installation, recovery and upgrade/rollback documented and tested.
- [ ] SDK and media redistribution reviewed; notices, source obligations, hashes and prerequisites included.
- [ ] Security and LAN exposure reviewed; no secrets or personal network configuration in repository or logs shared publicly.
- [ ] English/French documentation, release notes, known limitations and issue templates available.
- [ ] CI passes, artifacts verified, maintainer approves tag and public release.

## 6. Next implementation task

Create a minimal Rust workspace, CLI (`--version`, `doctor`, `cameras`), mock camera backend and SDK adapter. Start on macOS ARM64 for development and Pi 4 for the first real ASI662MC test; Pi 5 and Windows validation follow. Do not implement streaming until basic SDK discovery and resource ownership are demonstrably correct...
