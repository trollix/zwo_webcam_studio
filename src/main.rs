mod camera;

use camera::zwo::Command;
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
  zwo-camera-studio --help

Capture defaults: full aligned sensor size, bin 1, manual exposure 20000 us.
Capture requires exactly one camera and will not overwrite an existing file.
Running without arguments lists camera properties and controls.
";

fn run() -> Result<(), Box<dyn Error>> {
    println!("ZWO Camera Studio v{}", env!("CARGO_PKG_VERSION"));
    let args: Vec<String> = std::env::args().skip(1).collect();
    let command = match args.as_slice() {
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
        _ => return Err(USAGE.into()),
    };

    #[cfg(target_os = "macos")]
    let sdk = "vendor/zwo/macos-arm64/libASICamera2.dylib";
    #[cfg(target_os = "linux")]
    let sdk = "vendor/zwo/linux-arm64/libASICamera2.so";
    #[cfg(target_os = "windows")]
    let sdk = "vendor/zwo/windows-amd64/ASICamera2.dll";

    camera::zwo::probe(Path::new(sdk), command)
}

fn main() {
    if let Err(error) = run() {
        eprintln!("Error: {error}");
        std::process::exit(1);
    }
}
