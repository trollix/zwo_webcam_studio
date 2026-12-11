use libloading::{Library, Symbol};
use std::error::Error;
use std::ffi::{CStr, c_char, c_int, c_long};
use std::path::Path;

mod capture;
mod record;
mod stream;
mod serve;
mod web;
pub use serve::serve;
pub use stream::StreamOptions;
pub use record::RecordOptions;


#[derive(Clone, Copy)]
pub enum Command<'a> {
    Info,
    Controls,
    Capture {
        output: &'a Path,
        dimensions: Option<(c_int, c_int)>,
        exposure_us: c_long,
    },
    Benchmark {
        dimensions: (c_int, c_int),
        seconds: u64,
        exposure_us: c_long,
    },
    Record(RecordOptions<'a>),
    Stream(StreamOptions<'a>),
    Get(&'a str),
    Set {
        name: &'a str,
        value: Option<c_long>,
    },
}


// Native ZWO SDK camera information structure.
#[repr(C)]
struct AsiCameraInfo {
    name: [c_char; 64],
    camera_id: c_int,
    max_height: c_long,
    max_width: c_long,
    is_color_cam: c_int,
    bayer_pattern: c_int,
    supported_bins: [c_int; 16],
    supported_video_format: [c_int; 8],
    pixel_size: f64,
    mechanical_shutter: c_int,
    st4_port: c_int,
    is_cooler_cam: c_int,
    is_usb3_host: c_int,
    is_usb3_camera: c_int,
    elec_per_adu: f32,
    bit_depth: c_int,
    is_trigger_cam: c_int,
    unused: [c_char; 16],
}

#[repr(C)]
struct AsiControlCaps {
    name: [c_char; 64],
    description: [c_char; 128],
    max_value: c_long,
    min_value: c_long,
    default_value: c_long,
    is_auto_supported: c_int,
    is_writable: c_int,
    control_type: c_int,
    unused: [c_char; 32],
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
const _: () = assert!(std::mem::size_of::<AsiControlCaps>() == 264);

#[cfg(target_os = "windows")]
const _: () = assert!(std::mem::size_of::<AsiControlCaps>() == 248);

#[cfg(any(target_os = "macos", target_os = "linux"))]
const _: () = assert!(std::mem::size_of::<AsiCameraInfo>() == 248);

#[cfg(target_os = "windows")]
const _: () = assert!(std::mem::size_of::<AsiCameraInfo>() == 240);

fn yes_no(value: c_int) -> &'static str {
    if value != 0 { "Yes" } else { "No" }
}

fn bayer_name(value: c_int) -> &'static str {
    match value {
        0 => "RGGB",
        1 => "BGGR",
        2 => "GRBG",
        3 => "GBRG",
        _ => "Unknown",
    }
}

fn image_format_name(value: c_int) -> String {
    match value {
        0 => "RAW8".into(),
        1 => "RGB24".into(),
        2 => "RAW16".into(),
        3 => "Y8".into(),
        _ => format!("Unknown ({value})"),
    }
}

fn print_camera(index: c_int, info: &AsiCameraInfo) {
    let name_bytes = info.name.map(|c| c as u8);

    let name = CStr::from_bytes_until_nul(&name_bytes)
        .map(|s| s.to_string_lossy())
        .unwrap_or_else(|_| String::from_utf8_lossy(&name_bytes));

    let bins = info
        .supported_bins
        .iter()
        .take_while(|&&v| v != 0)
        .map(|v| format!("{v}x{v}"))
        .collect::<Vec<_>>()
        .join(", ");

    let formats = info
        .supported_video_format
        .iter()
        .take_while(|&&v| v != -1)
        .map(|&v| image_format_name(v))
        .collect::<Vec<_>>()
        .join(", ");

    let megapixels = info.max_width as f64 * info.max_height as f64 / 1_000_000.0;

    println!();
    println!("========================================");
    println!("CAMERA #{index}");
    println!("========================================");
    println!("Model              : {name}");
    println!("Camera ID          : {}", info.camera_id);
    println!(
        "Sensor resolution  : {} x {}",
        info.max_width, info.max_height
    );
    println!("Megapixels         : {megapixels:.2} MP");
    println!("Pixel size         : {:.2} um", info.pixel_size);
    println!(
        "Sensor type        : {}",
        if info.is_color_cam != 0 {
            "Color"
        } else {
            "Monochrome"
        }
    );

    if info.is_color_cam != 0 {
        println!("Bayer pattern      : {}", bayer_name(info.bayer_pattern));
    }

    println!("Bit depth          : {} bits", info.bit_depth);
    println!("USB 3 capable      : {}", yes_no(info.is_usb3_camera));
    println!("USB 3 host         : {}", yes_no(info.is_usb3_host));
    println!("Cooling            : {}", yes_no(info.is_cooler_cam));
    println!("Mechanical shutter : {}", yes_no(info.mechanical_shutter));
    println!("ST4 guide port     : {}", yes_no(info.st4_port));
    println!("Trigger support    : {}", yes_no(info.is_trigger_cam));
    println!("Electrons per ADU  : {:.2}", info.elec_per_adu);
    println!("Supported binning  : {bins}");
    println!("Image formats      : {formats}");
    println!("========================================");
}

type CameraFn = unsafe extern "C" fn(c_int) -> c_int;

struct OpenCamera<'lib> {
    id: c_int,
    close: Symbol<'lib, CameraFn>,
}

impl Drop for OpenCamera<'_> {
    fn drop(&mut self) {
        let result = unsafe { (self.close)(self.id) };

        if result == 0 {
            println!("Camera {} closed successfully", self.id);
        } else {
            eprintln!("ASICloseCamera failed: error {result}");
        }
    }
}

fn check(result: c_int, operation: &str) -> Result<(), Box<dyn Error>> {
    if result == 0 {
        Ok(())
    } else {
        Err(format!("{operation} failed: error {result}").into())
    }
}

fn c_string<const N: usize>(value: &[c_char; N]) -> String {
    let bytes = value.map(|c| c as u8);

    let end = bytes.iter().position(|&b| b == 0).unwrap_or(N);

    String::from_utf8_lossy(&bytes[..end]).into_owned()
}

fn inspect_controls(
    lib: &Library,
    camera_id: c_int,
    command: Command<'_>,
) -> Result<(), Box<dyn Error>> {
    unsafe {
        let open: Symbol<CameraFn> =
            lib.get(b"ASIOpenCamera\0")?;

        let init: Symbol<CameraFn> =
            lib.get(b"ASIInitCamera\0")?;

        let close: Symbol<CameraFn> =
            lib.get(b"ASICloseCamera\0")?;

        let get_num_controls: Symbol<
            unsafe extern "C" fn(c_int, *mut c_int) -> c_int,
        > = lib.get(b"ASIGetNumOfControls\0")?;

        let get_control_caps: Symbol<
            unsafe extern "C" fn(
                c_int,
                c_int,
                *mut AsiControlCaps,
            ) -> c_int,
        > = lib.get(b"ASIGetControlCaps\0")?;

        let get_control_value: Symbol<
            unsafe extern "C" fn(
                c_int,
                c_int,
                *mut c_long,
                *mut c_int,
            ) -> c_int,
        > = lib.get(b"ASIGetControlValue\0")?;

        let set_control_value: Symbol<
            unsafe extern "C" fn(
                c_int,
                c_int,
                c_long,
                c_int,
            ) -> c_int,
        > = lib.get(b"ASISetControlValue\0")?;

        check(open(camera_id), "ASIOpenCamera")?;

        let _camera = OpenCamera {
            id: camera_id,
            close,
        };

        check(init(camera_id), "ASIInitCamera")?;

        let mut count: c_int = 0;

        check(
            get_num_controls(camera_id, &mut count),
            "ASIGetNumOfControls",
        )?;

        if count < 0 {
            return Err(
                format!("Invalid control count: {count}").into()
            );
        }

        let target = match command {
            Command::Get(name) => Some(name),
            Command::Set { name, .. } => Some(name),
            _ => None,
        };

        if target.is_none() {
            println!();
            println!("========================================");
            println!("CAMERA CONTROLS ({count})");
            println!("========================================");
        }

        for index in 0..count {
            let mut caps: AsiControlCaps =
                std::mem::zeroed();

            check(
                get_control_caps(camera_id, index, &mut caps),
                "ASIGetControlCaps",
            )?;

            let name = c_string(&caps.name);
            let description = c_string(&caps.description);

            // Match control names without case sensitivity.
            if let Some(target_name) = target
                && !name.eq_ignore_ascii_case(target_name)
            {
                continue;
            }

            let mut current: c_long = 0;
            let mut is_auto: c_int = 0;

            let result = get_control_value(
                camera_id,
                caps.control_type,
                &mut current,
                &mut is_auto,
            );

            println!();
            println!("[{index}] {name}");
            println!("  Description    : {description}");
            println!("  Control type   : {}", caps.control_type);
            println!("  Minimum        : {}", caps.min_value);
            println!("  Maximum        : {}", caps.max_value);
            println!("  Default        : {}", caps.default_value);
            println!("  Writable       : {}", yes_no(caps.is_writable));
            println!("  Auto supported : {}", yes_no(caps.is_auto_supported));

            if result == 0 {
                println!("  Current value  : {current}");
                println!("  Auto enabled   : {}", yes_no(is_auto));
            } else {
                println!(
                    "  Current value  : Unavailable (error {result})"
                );
                println!("  Auto enabled   : Unknown");
            }

            match command {
                Command::Get(_) => {
                    check(result, "ASIGetControlValue")?;
                    return Ok(());
                }

                Command::Set { value, .. } => {
                    check(result, "ASIGetControlValue")?;

                    // Reject read-only controls.
                    if caps.is_writable == 0 {
                        return Err(
                            format!("{name} is read-only").into()
                        );
                    }

                    let (requested, auto_mode) = match value {
                        Some(v) => (v, 0),

                        None => {
                            if caps.is_auto_supported == 0 {
                                return Err(format!(
                                    "{name} does not support auto mode"
                                ).into());
                            }

                            (current, 1)
                        }
                    };

                    // Reject out-of-range values.
                    if requested < caps.min_value
                        || requested > caps.max_value
                    {
                        return Err(format!(
                            "{name}: value {requested} outside range {}..={}",
                            caps.min_value,
                            caps.max_value
                        ).into());
                    }

                    check(
                        set_control_value(
                            camera_id,
                            caps.control_type,
                            requested,
                            auto_mode,
                        ),
                        "ASISetControlValue",
                    )?;

                    // Read back the actual camera state.
                    let mut actual: c_long = 0;
                    let mut actual_auto: c_int = 0;

                    check(
                        get_control_value(
                            camera_id,
                            caps.control_type,
                            &mut actual,
                            &mut actual_auto,
                        ),
                        "ASIGetControlValue",
                    )?;

                    println!();
                    println!("CONTROL UPDATE");
                    println!("  Previous value : {current}");
                    println!("  Requested value: {requested}");
                    println!("  Actual value   : {actual}");
                    println!("  Auto enabled   : {}", yes_no(actual_auto));

                    if actual_auto != auto_mode
                        || (auto_mode == 0 && actual != requested)
                    {
                        return Err(
                            "Control readback mismatch".into()
                        );
                    }

                    println!("Control updated successfully");

                    return Ok(());
                }

                _ => {}
            }
        }

        if let Some(name) = target {
            return Err(
                format!("Unknown control: {name}").into()
            );
        }

        println!("========================================");
    }

    Ok(())
}

pub fn probe(path: &Path, command: Command<'_>) -> Result<(), Box<dyn Error>> {
    if matches!(command, Command::Stream(_)) {
        stream::install_stop_handler()?;
    }
    probe_inner(path, command, None, None)
}

fn probe_inner(
    path: &Path,
    command: Command<'_>,
    mut server: Option<&mut std::process::Child>,
    mut web: Option<&mut web::WebServer>,
) -> Result<(), Box<dyn Error>> {
    unsafe {
        let lib = Library::new(path)?;

        let get_count: Symbol<unsafe extern "C" fn() -> c_int> =
            lib.get(b"ASIGetNumOfConnectedCameras\0")?;

        let get_version: Symbol<unsafe extern "C" fn() -> *const c_char> =
            lib.get(b"ASIGetSDKVersion\0")?;

        let get_property: Symbol<unsafe extern "C" fn(*mut AsiCameraInfo, c_int) -> c_int> =
            lib.get(b"ASIGetCameraProperty\0")?;

        let count = get_count();
        let version = get_version();

        if version.is_null() {
            return Err("Invalid SDK version".into());
        }

        println!("ZWO SDK: {}", CStr::from_ptr(version).to_string_lossy());

        if count < 0 {
            return Err(format!("Invalid camera count: {count}").into());
        }

        println!("Connected cameras: {count}");

        if matches!(command, Command::Get(_) | Command::Set { .. } | Command::Capture { .. } | Command::Benchmark { .. } | Command::Record(_) | Command::Stream(_)) && count != 1 {
            return Err(format!(
                "This command requires exactly one connected camera, found {count}"
            ).into());
        }

        for index in 0..count {
            let mut info: AsiCameraInfo = std::mem::zeroed();

            let result = get_property(&mut info, index);

            if result != 0 {
                return Err(format!(
                    "ASIGetCameraProperty failed for camera {index}: error {result}"
                )
                .into());
            }

            print_camera(index, &info);
            match command {
                Command::Info => {},
                Command::Capture { output, dimensions, exposure_us } => {
                    capture::capture_png(&lib, &info, output, dimensions, exposure_us)?;
                }
                Command::Benchmark { dimensions, seconds, exposure_us } => {
                    capture::benchmark(&lib, &info, dimensions, seconds, exposure_us)?;
                }
                Command::Record(options) => record::record_mp4(&lib, &info, options)?,
                Command::Stream(options) => stream::publish_rtsp(&lib, &info, options, server.take(), web.take())?,
                _ => inspect_controls(&lib, info.camera_id, command)?,
            }
        }
    }

    Ok(())
}
