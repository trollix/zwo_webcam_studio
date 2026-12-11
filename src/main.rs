mod camera;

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
  zwo-camera-studio --help

Capture defaults: full aligned sensor size, bin 1, manual exposure 20000 us.
Capture requires exactly one camera and will not overwrite an existing file.
Benchmark defaults: manual exposure 20000 us; no encoding or disk writes.
Record defaults: VideoToolbox on macOS, libx264 elsewhere; 20000 us exposure.
Record requires FFmpeg in PATH (or ZWO_FFMPEG); output must not exist.
Stream defaults: VideoToolbox on macOS, libx264 elsewhere; 20000 us exposure.
Stream publishes to a running RTSP server; Ctrl-C requests a clean stop.
Serve starts and stops its own MediaMTX (PATH or ZWO_MEDIAMTX).
Serve includes a local control panel at http://127.0.0.1:8080/.
Serve defaults: 1920x1080, 10 FPS, 20000 us; unauthenticated viewing on the LAN.
Running without arguments lists camera properties and controls.
";

fn run() -> Result<(), Box<dyn Error>> {
    println!("ZWO Camera Studio v{}", env!("CARGO_PKG_VERSION"));
    let args: Vec<String> = std::env::args().skip(1).collect();
    #[cfg(target_os = "macos")]
    let sdk = "vendor/zwo/macos-arm64/libASICamera2.dylib";
    #[cfg(target_os = "linux")]
    let sdk = "vendor/zwo/linux-arm64/libASICamera2.so";
    #[cfg(target_os = "windows")]
    let sdk = "vendor/zwo/windows-amd64/ASICamera2.dll";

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
        return camera::zwo::serve(Path::new(sdk), options);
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

    camera::zwo::probe(Path::new(sdk), command)
}

fn main() {
    if let Err(error) = run() {
        eprintln!("Error: {error}");
        std::process::exit(1);
    }
}
