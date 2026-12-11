use libloading::{Library, Symbol};
use std::error::Error;
use std::ffi::{CStr, c_char, c_int, c_long};
use std::path::Path;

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

#[cfg(any(target_os = "macos", target_os = "linux"))]
const _: () = assert!(std::mem::size_of::<AsiCameraInfo>() == 248);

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

pub fn probe(path: &Path) -> Result<(), Box<dyn Error>> {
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
        }
    }

    Ok(())
}
