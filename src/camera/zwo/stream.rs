//! Continuous H.264 RTSP publishing to a separately running media server.

use super::capture::{RGB24, choose_format, with_video};
use super::record::{EncoderProcess, encoder_args};
use super::{AsiCameraInfo, check};
use libloading::Library;
use std::error::Error;
use std::ffi::{c_int, c_long};
use std::io::Write;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

static STOP: AtomicBool = AtomicBool::new(false);

pub(super) fn install_stop_handler() -> Result<(), Box<dyn Error>> {
    ctrlc::set_handler(|| STOP.store(true, Ordering::Relaxed))?;
    Ok(())
}

pub(super) fn stop_requested() -> bool {
    STOP.load(Ordering::Relaxed)
}

#[derive(Clone, Copy)]
pub struct StreamOptions<'a> {
    pub url: &'a str,
    pub dimensions: (c_int, c_int),
    pub fps: u32,
    pub bitrate_kbps: u32,
    pub encoder: &'a str,
    pub exposure_us: c_long,
}

pub(super) fn publish_rtsp(
    lib: &Library,
    info: &AsiCameraInfo,
    options: StreamOptions<'_>,
    mut server: Option<&mut Child>,
    mut web: Option<&mut super::web::WebServer>,
) -> Result<(), Box<dyn Error>> {
    let StreamOptions {
        url,
        dimensions,
        fps,
        encoder,
        exposure_us,
        bitrate_kbps,
    } = options;
    if !(1..=120).contains(&fps) {
        return Err("Streaming requires 1..=120 FPS".into());
    }
    if !url.starts_with("rtsp://") || url.len() <= "rtsp://".len() {
        return Err("Destination must be an rtsp:// URL".into());
    }
    if !(250..=100_000).contains(&bitrate_kbps) {
        return Err("Invalid stream bitrate".into());
    }
    let bitrate_arg = format!("{bitrate_kbps}k");
    let extra_args = encoder_args(encoder)?;
    let format = choose_format(info)?;
    let pixel_format = if format == RGB24 { "bgr24" } else { "gray" };
    let (width, height) = dimensions;
    let size = format!("{width}x{height}");
    let fps_arg = fps.to_string();
    let gop = (fps * 2).to_string();
    let interval = Duration::from_secs_f64(1.0 / f64::from(fps));
    let ffmpeg = crate::runtime::tool_path("ZWO_FFMPEG", "ffmpeg");
    if exposure_us as f64 / 1_000_000.0 > interval.as_secs_f64() {
        eprintln!("Warning: exposure is longer than the requested frame interval");
    }
    println!("RTSP publisher: {encoder}; target {fps} FPS; {bitrate_kbps} kbit/s; Ctrl-C to stop");

    let (_, (frames, elapsed), _) =
        with_video(lib, info, Some(dimensions), exposure_us, |reader| {
            if STOP.load(Ordering::Relaxed) {
                return Ok((0_u64, Duration::ZERO));
            }
            if let Some(panel) = web.as_deref_mut() {
                panel.set_sensor_limits(info.max_width, info.max_height);
                panel.restore(lib, info.camera_id, super::c_string(&info.name));
            }
            check(reader.read(), "ASIGetVideoData (warm-up)")?;
            let mut command = Command::new(&ffmpeg);
            command.env_remove("ZWO_WEB_PASSWORD");
            command.args([
                "-hide_banner",
                "-loglevel",
                "warning",
                "-nostdin",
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
                &bitrate_arg,
                "-g",
                &gop,
                "-bf",
                "0",
            ]);
            command.args(extra_args);
            command.args(["-f", "rtsp", "-rtsp_transport", "tcp", url]);
            command
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::inherit());
            // Keep Ctrl-C in the parent; closing the pipe lets FFmpeg flush normally.
            #[cfg(unix)]
            {
                use std::os::unix::process::CommandExt;
                command.process_group(0);
            }
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
                command.creation_flags(CREATE_NEW_PROCESS_GROUP);
            }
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
            let mut last_report = started;
            let mut last_frames = 0_u64;
            let mut frames = 0_u64;
            while !STOP.load(Ordering::Relaxed) {
                let tick = Instant::now();
                if let Some(child) = server.as_mut()
                    && let Some(status) = child.try_wait()?
                {
                    return Err(format!("MediaMTX stopped unexpectedly: {status}").into());
                }
                if let Some(status) = process.child.try_wait()? {
                    return Err(format!("FFmpeg stopped unexpectedly: {status}").into());
                }
                if let Some(panel) = web.as_deref_mut() {
                    panel.poll(lib, info.camera_id);
                    if panel.prepare_restart(lib, info.camera_id) {
                        break;
                    }
                }
                check(reader.read(), "ASIGetVideoData (stream)")?;
                if STOP.load(Ordering::Relaxed) {
                    break;
                }
                input.write_all(&reader.pixels)?;
                frames += 1;
                let now = Instant::now();
                let period = now.duration_since(last_report);
                if period >= Duration::from_secs(5) {
                    let rate = (frames - last_frames) as f64 / period.as_secs_f64();
                    println!("Frames sent: {frames}; acquisition rate: {rate:.2} FPS");
                    if let Some(panel) = web.as_deref_mut() {
                        panel.set_stats(frames, rate);
                        if last_frames == 0 {
                            panel.stream_started();
                        }
                    }
                    last_report = now;
                    last_frames = frames;
                }
                if let Some(delay) = interval.checked_sub(tick.elapsed()) {
                    std::thread::sleep(delay);
                }
            }
            let elapsed = started.elapsed();
            drop(input);
            if frames == 0 {
                // No valid stream to finalize if interrupted before the first frame.
                return Ok((frames, elapsed));
            }
            process.finish()?;
            Ok((frames, elapsed))
        })?;
    println!(
        "RTSP publisher stopped: {frames} frames in {:.2} s",
        elapsed.as_secs_f64()
    );
    Ok(())
}
