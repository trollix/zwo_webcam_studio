//! Native video-frame acquisition, PNG export and throughput benchmark.

use super::{AsiCameraInfo, AsiControlCaps, CameraFn, OpenCamera, check, image_format_name};
use libloading::{Library, Symbol};
use std::error::Error;
use std::ffi::{c_int, c_long};
use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::time::{Duration, Instant};

const RAW8: c_int = 0;
pub(super) const RGB24: c_int = 1;
const Y8: c_int = 3;
const EXPOSURE: c_int = 1;
const BIN: c_int = 1;

struct VideoCapture<'lib> {
    camera_id: c_int,
    stop: Symbol<'lib, CameraFn>,
    active: bool,
}

impl VideoCapture<'_> {
    fn stop(&mut self) -> Result<(), Box<dyn Error>> {
        if self.active {
            check(
                unsafe { (self.stop)(self.camera_id) },
                "ASIStopVideoCapture",
            )?;
            self.active = false;
            println!("Video capture stopped");
        }
        Ok(())
    }
}

impl Drop for VideoCapture<'_> {
    fn drop(&mut self) {
        if let Err(error) = self.stop() {
            eprintln!("{error}");
        }
    }
}

pub(super) fn choose_format(info: &AsiCameraInfo) -> Result<c_int, Box<dyn Error>> {
    let supports = |format| {
        info.supported_video_format
            .iter()
            .take_while(|&&v| v != -1)
            .any(|&v| v == format)
    };
    if info.is_color_cam != 0 && supports(RGB24) {
        Ok(RGB24)
    } else if supports(Y8) {
        Ok(Y8)
    } else if info.is_color_cam == 0 && supports(RAW8) {
        Ok(RAW8)
    } else {
        Err("No supported PNG capture format (RGB24, Y8 or monochrome RAW8)".into())
    }
}

fn dimensions(
    info: &AsiCameraInfo,
    requested: Option<(c_int, c_int)>,
) -> Result<(c_int, c_int), Box<dyn Error>> {
    let max_width = c_int::try_from(info.max_width)?;
    let max_height = c_int::try_from(info.max_height)?;
    let (width, height) = requested.unwrap_or((max_width / 8 * 8, max_height / 2 * 2));
    if width <= 0 || height <= 0 || width > max_width || height > max_height {
        return Err(format!(
            "Invalid ROI {width}x{height}; sensor maximum {max_width}x{max_height}"
        )
        .into());
    }
    if width % 8 != 0 || height % 2 != 0 {
        return Err("ROI width must be a multiple of 8 and height a multiple of 2".into());
    }
    Ok((width, height))
}

fn set_exposure(lib: &Library, id: c_int, exposure: c_long) -> Result<c_long, Box<dyn Error>> {
    unsafe {
        let count_fn: Symbol<unsafe extern "C" fn(c_int, *mut c_int) -> c_int> =
            lib.get(b"ASIGetNumOfControls\0")?;
        let caps_fn: Symbol<unsafe extern "C" fn(c_int, c_int, *mut AsiControlCaps) -> c_int> =
            lib.get(b"ASIGetControlCaps\0")?;
        let set_fn: Symbol<unsafe extern "C" fn(c_int, c_int, c_long, c_int) -> c_int> =
            lib.get(b"ASISetControlValue\0")?;
        let get_fn: Symbol<unsafe extern "C" fn(c_int, c_int, *mut c_long, *mut c_int) -> c_int> =
            lib.get(b"ASIGetControlValue\0")?;
        let mut count = 0;
        check(count_fn(id, &mut count), "ASIGetNumOfControls")?;
        for index in 0..count {
            let mut caps: AsiControlCaps = std::mem::zeroed();
            check(caps_fn(id, index, &mut caps), "ASIGetControlCaps")?;
            if caps.control_type != EXPOSURE {
                continue;
            }
            if caps.is_writable == 0
                || exposure <= 0
                || exposure < caps.min_value
                || exposure > caps.max_value
            {
                return Err(format!(
                    "Exposure {exposure} us is not writable or outside {}..={} us",
                    caps.min_value, caps.max_value
                )
                .into());
            }
            check(
                set_fn(id, EXPOSURE, exposure, 0),
                "ASISetControlValue (Exposure)",
            )?;
            let mut actual = 0;
            let mut auto = 0;
            check(
                get_fn(id, EXPOSURE, &mut actual, &mut auto),
                "ASIGetControlValue (Exposure)",
            )?;
            if auto != 0 || actual <= 0 {
                return Err("Exposure readback is not a valid manual exposure".into());
            }
            if actual != exposure {
                eprintln!("Exposure adjusted by SDK: {exposure} -> {actual} us");
            }
            return Ok(actual);
        }
        Err("Exposure control not found".into())
    }
}

fn encode_png(
    width: u32,
    height: u32,
    format: c_int,
    pixels: &mut [u8],
) -> Result<Vec<u8>, Box<dyn Error>> {
    let color = match format {
        RGB24 => {
            // The ZWO SDK returns BGR byte order for RGB24 frames.
            for pixel in pixels.as_chunks_mut::<3>().0 {
                pixel.swap(0, 2);
            }
            png::ColorType::Rgb
        }
        RAW8 | Y8 => png::ColorType::Grayscale,
        _ => return Err("Unsupported PNG pixel format".into()),
    };
    let mut encoded = Vec::new();
    let mut encoder = png::Encoder::new(&mut encoded, width, height);
    encoder.set_color(color);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(pixels)?;
    writer.finish()?;
    Ok(encoded)
}

type GetFrameFn = unsafe extern "C" fn(c_int, *mut u8, c_long, c_int) -> c_int;

pub(super) struct FrameReader<'lib> {
    id: c_int,
    get_frame: Symbol<'lib, GetFrameFn>,
    pub(super) pixels: Vec<u8>,
    sdk_len: c_long,
    timeout: c_int,
}

impl FrameReader<'_> {
    pub(super) fn read(&mut self) -> c_int {
        // The vector is allocated once and is not resized while capturing.
        unsafe {
            (self.get_frame)(
                self.id,
                self.pixels.as_mut_ptr(),
                self.sdk_len,
                self.timeout,
            )
        }
    }
}

pub(super) fn with_video<T>(
    lib: &Library,
    info: &AsiCameraInfo,
    requested: Option<(c_int, c_int)>,
    exposure_us: c_long,
    acquire: impl FnOnce(&mut FrameReader<'_>) -> Result<T, Box<dyn Error>>,
) -> Result<(Vec<u8>, T, c_int), Box<dyn Error>> {
    let (width, height) = dimensions(info, requested)?;
    let format = choose_format(info)?;
    let id = info.camera_id;
    unsafe {
        let open: Symbol<CameraFn> = lib.get(b"ASIOpenCamera\0")?;
        let init: Symbol<CameraFn> = lib.get(b"ASIInitCamera\0")?;
        let close: Symbol<CameraFn> = lib.get(b"ASICloseCamera\0")?;
        let start: Symbol<CameraFn> = lib.get(b"ASIStartVideoCapture\0")?;
        let stop: Symbol<CameraFn> = lib.get(b"ASIStopVideoCapture\0")?;
        let set_roi: Symbol<unsafe extern "C" fn(c_int, c_int, c_int, c_int, c_int) -> c_int> =
            lib.get(b"ASISetROIFormat\0")?;
        let get_roi: Symbol<
            unsafe extern "C" fn(c_int, *mut c_int, *mut c_int, *mut c_int, *mut c_int) -> c_int,
        > = lib.get(b"ASIGetROIFormat\0")?;
        let get_frame: Symbol<GetFrameFn> = lib.get(b"ASIGetVideoData\0")?;

        check(open(id), "ASIOpenCamera")?;
        let _camera = OpenCamera { id, close };
        check(init(id), "ASIInitCamera")?;
        check(set_roi(id, width, height, BIN, format), "ASISetROIFormat")?;
        let (mut w, mut h, mut bin, mut img) = (0, 0, 0, -1);
        check(
            get_roi(id, &mut w, &mut h, &mut bin, &mut img),
            "ASIGetROIFormat",
        )?;
        if (w, h, bin, img) != (width, height, BIN, format) {
            return Err(format!("ROI readback mismatch: {w}x{h}, bin {bin}, format {img}").into());
        }
        let exposure = set_exposure(lib, id, exposure_us)?;
        let timeout_ms = (i128::from(exposure) * 2 / 1000 + 500).max(5_000);
        let timeout = c_int::try_from(timeout_ms)?;
        let bpp = if format == RGB24 { 3 } else { 1 };
        let len = usize::try_from(w)?
            .checked_mul(usize::try_from(h)?)
            .and_then(|n| n.checked_mul(bpp))
            .ok_or("Frame buffer size overflow")?;
        let sdk_len = c_long::try_from(len)?;
        let mut pixels = Vec::new();
        pixels.try_reserve_exact(len)?;
        pixels.resize(len, 0);
        println!("Capture: {w} x {h}, bin {bin}, {}", image_format_name(img));
        println!("Exposure: {exposure} us; timeout: {timeout} ms; buffer: {len} bytes");
        check(start(id), "ASIStartVideoCapture")?;
        let mut video = VideoCapture {
            camera_id: id,
            stop,
            active: true,
        };
        let mut reader = FrameReader {
            id,
            get_frame,
            pixels,
            sdk_len,
            timeout,
        };
        let result = acquire(&mut reader);
        let stop_result = video.stop();
        // Preserve the acquisition error if both operations fail.
        let value = result?;
        stop_result?;
        Ok((reader.pixels, value, format))
    }
}

pub(super) fn capture_png(
    lib: &Library,
    info: &AsiCameraInfo,
    output: &Path,
    requested: Option<(c_int, c_int)>,
    exposure_us: c_long,
) -> Result<(), Box<dyn Error>> {
    if !output
        .extension()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.eq_ignore_ascii_case("png"))
    {
        return Err("Output filename must end in .png".into());
    }
    if output.try_exists()? {
        return Err(format!("Output already exists: {}", output.display()).into());
    }
    let (width, height) = dimensions(info, requested)?;
    let (mut pixels, elapsed, format) = with_video(lib, info, requested, exposure_us, |reader| {
        let started = Instant::now();
        check(reader.read(), "ASIGetVideoData")?;
        Ok(started.elapsed())
    })?;
    println!(
        "Frame received in {:.2} ms",
        elapsed.as_secs_f64() * 1_000.0
    );
    let encoded = encode_png(
        u32::try_from(width)?,
        u32::try_from(height)?,
        format,
        &mut pixels,
    )?;
    let mut file = File::create_new(output)?;
    file.write_all(&encoded)?;
    file.flush()?;
    println!("PNG saved: {} ({} bytes)", output.display(), encoded.len());
    Ok(())
}

pub(super) fn benchmark(
    lib: &Library,
    info: &AsiCameraInfo,
    requested: (c_int, c_int),
    seconds: u64,
    exposure_us: c_long,
) -> Result<(), Box<dyn Error>> {
    if !(1..=3600).contains(&seconds) {
        return Err("Benchmark duration must be between 1 and 3600 seconds".into());
    }
    let duration = Duration::from_secs(seconds);
    with_video(lib, info, Some(requested), exposure_us, |reader| {
        println!("Benchmark: {seconds} s (one warm-up frame excluded)");
        check(reader.read(), "ASIGetVideoData (warm-up)")?;

        let started = Instant::now();
        let mut frames = 0_u64;
        let mut read_time = Duration::ZERO;
        let mut failure = None;

        while started.elapsed() < duration {
            let before = Instant::now();
            let result = reader.read();
            if result != 0 {
                failure = Some(result);
                break;
            }
            read_time += before.elapsed();
            frames += 1;
        }

        let elapsed = started.elapsed().as_secs_f64();
        let fps = if elapsed > 0.0 {
            frames as f64 / elapsed
        } else {
            0.0
        };
        let total_bytes = u128::from(frames) * reader.pixels.len() as u128;
        let mb_per_second = if elapsed > 0.0 {
            total_bytes as f64 / 1_000_000.0 / elapsed
        } else {
            0.0
        };
        println!();
        println!("========================================");
        println!("BENCHMARK RESULTS");
        println!("========================================");
        println!("Target duration    : {seconds} s");
        println!("Measured duration  : {elapsed:.3} s");
        println!("Frames received    : {frames}");
        println!("Frame rate         : {fps:.2} FPS");
        println!("Bytes per frame    : {}", reader.pixels.len());
        println!(
            "Payload received   : {:.2} MB",
            total_bytes as f64 / 1_000_000.0
        );
        println!("Payload throughput : {mb_per_second:.2} MB/s");
        if frames > 0 {
            println!(
                "Mean frame wait    : {:.2} ms",
                read_time.as_secs_f64() * 1_000.0 / frames as f64
            );
        } else {
            println!("Mean frame wait    : N/A");
        }
        println!("SDK read errors    : {}", u8::from(failure.is_some()));
        println!("========================================");
        if let Some(code) = failure {
            return Err(format!("Benchmark interrupted: ASIGetVideoData error {code}").into());
        }
        Ok(())
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bgr_to_rgb() {
        let mut pixel = [10, 20, 30];
        let bytes = encode_png(1, 1, RGB24, &mut pixel).unwrap();
        assert_eq!(pixel, [30, 20, 10]);
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
    }

    #[test]
    fn mono_pixel_unchanged() {
        let mut pixel = [42];
        let bytes = encode_png(1, 1, RAW8, &mut pixel).unwrap();
        assert_eq!(pixel, [42]);
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
    }
}
