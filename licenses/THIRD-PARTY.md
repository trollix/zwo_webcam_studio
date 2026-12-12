# Third-party notices - Linux ARM64 local build

- ZWO Camera Studio: see the accompanying LICENSE.
- ZWO ASI SDK 1.42: official Linux/macOS archive; see ZWO-1.42.txt.
  The recorded SHA-256 identifies the official ARM64 shared library selected
  by the maintainer, not a publisher-signed checksum.
  Source: https://www.zwoastro.com/software/product-sdk/
- MediaMTX v1.22.1: see MediaMTX.txt. Upstream license:
  https://github.com/bluenviron/mediamtx/blob/v1.22.1/LICENSE
  Its bundled Go, JavaScript and Raspberry Pi camera components may have
  additional notices: https://mediamtx.org/docs/misc/license
- Rust dependencies: Rust-dependencies.txt, generated using Cargo.lock and
  the Linux ARM64 target. Review the report for completeness and attribution.
- FFmpeg and system libraries: installed by APT, not included in this archive.
  See https://ffmpeg.org/legal.html and Debian's installed copyright files
  under /usr/share/doc/ for the relevant packages.

## Release status

LOCAL TEST PACKAGE ONLY. The MediaMTX transitive notices, the completeness
of generated Rust notices (including any embedded build-time data and Rust
runtime/toolchain notices), and other applicable obligations must be reviewed
before public binary redistribution. The macOS FFmpeg bundle is outside the
scope of this Linux report; its redistribution and corresponding-source
requirements must be handled separately. No public release is authorized by
this file or by the presence of the generated report.
