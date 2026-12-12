mod auth;
mod camera;
mod runtime;

use camera::zwo::{Command, RecordOptions, StreamOptions};
use std::error::Error;
use std::ffi::{c_int, c_long};
use std::path::Path;

const USAGE: &str = "\
ZWO Camera Studio

Usage:
  zwo-camera-studio info
  zwo-camera-studio controls
  zwo-camera-studio get <control>
  zwo-camera-studio set <control> <value|auto>
  zwo-camera-studio capture <file.png> [width height [exposure-us]]
  zwo-camera-studio benchmark <width> <height> <seconds> [exposure-us]
  zwo-camera-studio record <file.mp4> <width> <height> <fps> <seconds> [encoder [exposure-us]]
  zwo-camera-studio stream <rtsp-url> <width> <height> <fps> [encoder [exposure-us]]
  zwo-camera-studio serve [width height fps [encoder [exposure-us]]]
  zwo-camera-studio reset-password (stop the service first)
  zwo-camera-studio --help

Capture defaults: full aligned sensor size, bin 1, manual exposure 20000 us.
Capture requires exactly one camera and will not overwrite an existing file.
Benchmark defaults: manual exposure 20000 us; no encoding or disk writes.
Record defaults: VideoToolbox on macOS, libx264 elsewhere; 20000 us exposure.
Record requires FFmpeg in PATH (or ZWO_FFMPEG); output must not exist.
Stream defaults: VideoToolbox on macOS, libx264 elsewhere; 20000 us exposure.
Stream publishes to a running RTSP server; Ctrl-C requests a clean stop.
Serve starts and stops its own MediaMTX (bundled runtime, PATH or ZWO_MEDIAMTX).
Portable layout: runtime/ beside the executable; TOML files beside the executable.
SDK override: ZWO_SDK.
Serve includes a control panel at http://127.0.0.1:8080/ by default.
Network settings: network.toml (or ZWO_NETWORK_CONFIG).
Non-loopback web bind requires initialized credentials; ZWO_WEB_PASSWORD is first-start only.
Password hash: auth.phc beside video.toml (or ZWO_AUTH_CONFIG). TLS optional; configure tls_cert and tls_key. Trusted LAN only.
Saved camera controls are restored from config.toml (or ZWO_CONFIG).
Serve loads video.toml (or ZWO_VIDEO_CONFIG) when no video arguments are supplied.
Explicit serve arguments override saved video settings; camera profile still applies.
Serve defaults: 1920x1080, 10 FPS, 4000 kbit/s, 20000 us; unauthenticated viewing on the LAN.
Running without arguments lists camera properties and controls.
";

fn run() -> Result<(), Box<dyn Error>> {
    println!("ZWO Camera Studio v{}", env!("CARGO_PKG_VERSION"));
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() == 1 && args[0] == "reset-password" {
        return auth::reset_password();
    }
    let sdk = runtime::sdk_path();

    if args.first().is_some_and(|arg| arg == "serve") {
        let (dimensions, fps, rest) = match &args[1..] {
            [] => ((1920, 1080), 10, &args[0..0]),
            [width, height, fps, rest @ ..] if rest.len() <= 2 => (
                (width.parse::<c_int>()?, height.parse::<c_int>()?),
                fps.parse::<u32>()?,
                rest,
            ),
            _ => return Err(USAGE.into()),
        };
        let options = StreamOptions {
            bitrate_kbps: 4000,
            url: "rtsp://127.0.0.1:8554/zwo",
            dimensions,
            fps,
            encoder: rest
                .first()
                .map(String::as_str)
                .unwrap_or(if cfg!(target_os = "macos") {
                    "h264_videotoolbox"
                } else {
                    "libx264"
                }),
            exposure_us: rest
                .get(1)
                .map(|s| s.parse::<c_long>())
                .transpose()?
                .unwrap_or(20_000),
        };
        return camera::zwo::serve(&sdk, options, args.len() == 1);
    }
    let command =
        match args.as_slice() {
            [] => Command::Controls,
            [cmd] if cmd == "info" => Command::Info,
            [cmd] if cmd == "controls" => Command::Controls,
            [cmd] if matches!(cmd.as_str(), "--help" | "-h" | "help") => {
                println!("{USAGE}");
                return Ok(());
            }
            [cmd, name] if cmd == "get" => Command::Get(name),
            [cmd, name, value] if cmd == "set" => Command::Set {
                name,
                value: if value.eq_ignore_ascii_case("auto") {
                    None
                } else {
                    Some(value.parse::<c_long>()?)
                },
            },
            [cmd, output] if cmd == "capture" => Command::Capture {
                output: Path::new(output),
                dimensions: None,
                exposure_us: 20_000,
            },
            [cmd, output, width, height] if cmd == "capture" => Command::Capture {
                output: Path::new(output),
                dimensions: Some((width.parse::<c_int>()?, height.parse::<c_int>()?)),
                exposure_us: 20_000,
            },
            [cmd, output, width, height, exposure] if cmd == "capture" => Command::Capture {
                output: Path::new(output),
                dimensions: Some((width.parse::<c_int>()?, height.parse::<c_int>()?)),
                exposure_us: exposure.parse::<c_long>()?,
            },
            [cmd, width, height, seconds] if cmd == "benchmark" => Command::Benchmark {
                dimensions: (width.parse::<c_int>()?, height.parse::<c_int>()?),
                seconds: seconds.parse::<u64>()?,
                exposure_us: 20_000,
            },
            [cmd, width, height, seconds, exposure] if cmd == "benchmark" => Command::Benchmark {
                dimensions: (width.parse::<c_int>()?, height.parse::<c_int>()?),
                seconds: seconds.parse::<u64>()?,
                exposure_us: exposure.parse::<c_long>()?,
            },
            [cmd, output, width, height, fps, seconds, rest @ ..]
                if cmd == "record" && rest.len() <= 2 =>
            {
                Command::Record(RecordOptions {
                    output: Path::new(output),
                    dimensions: (width.parse::<c_int>()?, height.parse::<c_int>()?),
                    fps: fps.parse::<u32>()?,
                    seconds: seconds.parse::<u64>()?,
                    encoder: rest.first().map(String::as_str).unwrap_or(
                        if cfg!(target_os = "macos") {
                            "h264_videotoolbox"
                        } else {
                            "libx264"
                        },
                    ),
                    exposure_us: rest
                        .get(1)
                        .map(|s| s.parse::<c_long>())
                        .transpose()?
                        .unwrap_or(20_000),
                })
            }
            [cmd, url, width, height, fps, rest @ ..] if cmd == "stream" && rest.len() <= 2 => {
                Command::Stream(StreamOptions {
                    bitrate_kbps: 4000,
                    url,
                    dimensions: (width.parse::<c_int>()?, height.parse::<c_int>()?),
                    fps: fps.parse::<u32>()?,
                    encoder: rest.first().map(String::as_str).unwrap_or(
                        if cfg!(target_os = "macos") {
                            "h264_videotoolbox"
                        } else {
                            "libx264"
                        },
                    ),
                    exposure_us: rest
                        .get(1)
                        .map(|s| s.parse::<c_long>())
                        .transpose()?
                        .unwrap_or(20_000),
                })
            }
            _ => return Err(USAGE.into()),
        };

    camera::zwo::probe(&sdk, command)
}

fn main() {
    if let Err(error) = run() {
        eprintln!("Error: {error}");
        std::process::exit(1);
    }
}
