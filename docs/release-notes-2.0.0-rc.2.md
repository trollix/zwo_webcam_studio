# ZWO Camera Studio 2.0.0-rc.2

## Release Candidate 2

This corrective prerelease focuses on authentication
and first-start camera initialization.

### Fixes

- Separate HTTP and HTTPS session cookies.
- Prevent conflicts with legacy secure cookies.
- Display an explicit error when session establishment fails.
- Initialize camera controls on first startup.
- Enable automatic gain and exposure when supported.
- Adapt initial settings to camera capabilities and video FPS.
- Preserve saved user camera settings.

### Validation

- Raspberry Pi 4, Debian 13 ARM64.
- ZWO ASI662MC.
- HTTP and HTTPS authentication.
- HTTP to HTTPS to HTTP transition without clearing cookies.
- Camera settings persistence after service restart.
- Clean OS installation followed by corrective update.
- 25 automated Rust tests passed on macOS.

### Status

This is a release candidate, not a stable release.
