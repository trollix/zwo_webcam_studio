//! H.264 MP4 recording using an external FFmpeg encoder.

use super::capture::{RGB24, choose_format, with_video};
use super::{AsiCameraInfo, check};
use libloading::Library;
use std::error::Error;
use std::ffi::{c_int, c_long};
use std::io::Write;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Clone, Copy)]
pub struct RecordOptions<'a> {
    pub output: &'a Path,
    pub dimensions: (c_int, c_int),
    pub fps: u32,
    pub seconds: u64,
    pub encoder: &'a str,
    pub exposure_us: c_long,
}

// Ensure FFmpeg is reaped if acquisition or pipe writing fails.
pub(super) struct EncoderProcess {
    pub(super) child: Child,
    pub(super) finished: bool,
}

impl EncoderProcess {
    pub(super) fn finish(mut self) -> Result<(), Box<dyn Error>> {
        let status = self.child.wait()?;
        self.finished = true;
        if !status.success() {
            return Err(format!("FFmpeg failed: {status}; output may be incomplete").into());
        }
        Ok(())
    }
}

impl Drop for EncoderProcess {
    fn drop(&mut self) {
        if !self.finished {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

pub(super) fn encoder_args(encoder: &str) -> Result<&'static [&'static str], Box<dyn Error>> {
    match encoder {
        "h264_videotoolbox" => Ok(&["-allow_sw", "0"]),
        "libx264" => Ok(&["-preset", "veryfast", "-tune", "zerolatency"]),
        "h264_v4l2m2m" | "h264_nvenc" | "h264_qsv" | "h264_amf" => Ok(&[]),
        _ => Err(format!("Unsupported H.264 encoder: {encoder}").into()),
    }
}

pub(super) fn record_mp4(
    lib: &Library,
    info: &AsiCameraInfo,
    options: RecordOptions<'_>,
) -> Result<(), Box<dyn Error>> {
    let RecordOptions {
        output,
        dimensions,
        fps,
        seconds,
        encoder,
        exposure_us,
    } = options;
    if !(1..=120).contains(&fps) || !(1..=3600).contains(&seconds) {
        return Err("Recording requires 1..=120 FPS and 1..=3600 seconds".into());
    }
    if !output
        .extension()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.eq_ignore_ascii_case("mp4"))
    {
        return Err("Output filename must end in .mp4".into());
    }
    let output = std::path::absolute(output)?;
    if output.try_exists()? {
        return Err(format!("Output already exists: {}", output.display()).into());
    }
    let extra_args = encoder_args(encoder)?;
    let format = choose_format(info)?;
    // The SDK's RGB24 byte order is BGR. FFmpeg handles the conversion.
    let pixel_format = if format == RGB24 { "bgr24" } else { "gray" };
    let (width, height) = dimensions;
    let size = format!("{width}x{height}");
    let fps_arg = fps.to_string();
    let total_frames = seconds * u64::from(fps);
    let ffmpeg = crate::runtime::tool_path("ZWO_FFMPEG", "ffmpeg");
    if exposure_us as f64 / 1_000_000.0 > 1.0 / f64::from(fps) {
        eprintln!("Warning: exposure is longer than the requested frame interval");
    }

    println!("Encoder: {encoder}; target: {fps} FPS; {total_frames} frames; bitrate: 4 Mbit/s");
    let result = with_video(lib, info, Some(dimensions), exposure_us, |reader| {
        check(reader.read(), "ASIGetVideoData (warm-up)")?;
        let mut command = Command::new(&ffmpeg);
        command.env_remove("ZWO_WEB_PASSWORD");
        command.args([
            "-hide_banner",
            "-loglevel",
            "warning",
            "-nostdin",
            "-n",
            "-f",
            "rawvideo",
            "-pixel_format",
            pixel_format,
            "-video_size",
            &size,
            "-framerate",
            &fps_arg,
            "-i",
            "pipe:0",
            "-an",
            "-c:v",
            encoder,
            "-pix_fmt",
            "yuv420p",
            "-b:v",
            "4M",
        ]);
        command.args(extra_args);
        command.args(["-movflags", "+faststart", "-f", "mp4"]);
        command
            .arg(&output)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit());
        let child = command
            .spawn()
            .map_err(|error| format!("Cannot launch FFmpeg: {error}"))?;
        let mut process = EncoderProcess {
            child,
            finished: false,
        };
        let mut input = process
            .child
            .stdin
            .take()
            .ok_or("FFmpeg stdin unavailable")?;
        let started = Instant::now();
        for index in 0..total_frames {
            let target = Duration::from_secs_f64(index as f64 / f64::from(fps));
            if let Some(delay) = target.checked_sub(started.elapsed()) {
                std::thread::sleep(delay);
            }
            check(reader.read(), "ASIGetVideoData (record)")?;
            input.write_all(&reader.pixels)?;
        }
        let acquisition_time = started.elapsed();
        drop(input); // EOF allows FFmpeg to flush and finalize the MP4 container.
        process.finish()?;
        Ok(acquisition_time)
    });
    let (_, elapsed, _) = result.map_err(|error| {
        format!("Recording failed: {error}. If an output file was created, it may be incomplete.")
    })?;
    let elapsed = elapsed.as_secs_f64();
    let actual_fps = total_frames as f64 / elapsed;
    println!("Frames sent        : {total_frames}");
    println!("Acquisition time   : {elapsed:.3} s");
    println!("Acquisition rate   : {actual_fps:.2} FPS");
    println!("Nominal duration   : {seconds} s (constant frame rate)");
    if elapsed > seconds as f64 * 1.05 {
        eprintln!(
            "Warning: acquisition slower than target; video playback is faster than real time"
        );
    }
    println!(
        "MP4 saved: {} ({} bytes)",
        output.display(),
        std::fs::metadata(&output)?.len()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn supported_encoders() {
        assert_eq!(
            encoder_args("h264_videotoolbox").unwrap(),
            &["-allow_sw", "0"]
        );
        assert!(encoder_args("libx264").is_ok());
        assert!(encoder_args("h264_v4l2m2m").is_ok());
        assert!(encoder_args("unknown").is_err());
    }
}
