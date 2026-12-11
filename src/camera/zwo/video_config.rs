//! Persistent settings for the next managed stream, separate from camera controls.
use super::{record::encoder_args, stream::StreamOptions};
use serde::{Deserialize, Serialize};
use std::{error::Error, fs, io::Write, path::Path};

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct VideoConfig {
    pub width: i32,
    pub height: i32,
    pub fps: u32,
    pub bitrate_kbps: u32,
    pub encoder: String,
}

impl VideoConfig {
    pub(super) fn from_options(options: StreamOptions<'_>) -> Self {
        Self {
            width: options.dimensions.0,
            height: options.dimensions.1,
            fps: options.fps,
            bitrate_kbps: options.bitrate_kbps,
            encoder: options.encoder.to_owned(),
        }
    }
    pub(super) fn validate(&self) -> Result<(), Box<dyn Error>> {
        if !(8..=16384).contains(&self.width)
            || self.width % 8 != 0
            || !(2..=16384).contains(&self.height)
            || self.height % 2 != 0
        {
            return Err(
                "Invalid resolution: width must be a multiple of 8 and height a multiple of 2"
                    .into(),
            );
        }
        if !(1..=120).contains(&self.fps) || !(250..=100_000).contains(&self.bitrate_kbps) {
            return Err("FPS must be 1..=120 and bitrate 250..=100000 kbit/s".into());
        }
        encoder_args(&self.encoder)?;
        Ok(())
    }
    pub(super) fn load(path: &Path) -> Result<Option<Self>, Box<dyn Error>> {
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let config: Self = toml::from_str(&text)?;
        config.validate()?;
        Ok(Some(config))
    }
    pub(super) fn save(&self, path: &Path) -> Result<(), Box<dyn Error>> {
        self.validate()?;
        let dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let mut temp = tempfile::NamedTempFile::new_in(dir)?;
        temp.write_all(toml::to_string_pretty(self)?.as_bytes())?;
        temp.as_file().sync_all()?;
        temp.persist(path)?;
        Ok(())
    }
}

// A listed encoder is a candidate, not proof of working hardware.
const ENCODERS: &[&str] = &[
    "h264_videotoolbox",
    "h264_v4l2m2m",
    "h264_nvenc",
    "h264_qsv",
    "h264_amf",
    "libx264",
];

fn parse_encoders(text: &str) -> Vec<String> {
    ENCODERS
        .iter()
        .filter(|&&name| {
            text.lines().any(|line| {
                let mut fields = line.split_whitespace();
                fields.next().is_some_and(|flags| flags.starts_with('V'))
                    && fields.next() == Some(name)
            })
        })
        .map(|&name| name.to_owned())
        .collect()
}

pub(super) fn available_encoders() -> Result<Vec<String>, Box<dyn Error>> {
    let binary = crate::runtime::tool_path("ZWO_FFMPEG", "ffmpeg");
    let output = std::process::Command::new(binary)
        .env_remove("ZWO_WEB_PASSWORD")
        .args(["-hide_banner", "-encoders"])
        .output()?;
    if !output.status.success() {
        return Err("FFmpeg encoder discovery failed".into());
    }
    let names = parse_encoders(&String::from_utf8_lossy(&output.stdout));
    if names.is_empty() {
        return Err("No supported H.264 encoder found in FFmpeg".into());
    }
    Ok(names)
}

// Probe before opening the camera or starting the streaming processes.
fn test_encoder(config: &VideoConfig) -> Result<(), Box<dyn Error>> {
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};
    let binary = crate::runtime::tool_path("ZWO_FFMPEG", "ffmpeg");
    let source = format!(
        "color=c=black:s={}x{}:r={}",
        config.width, config.height, config.fps
    );
    let bitrate = format!("{}k", config.bitrate_kbps);
    let gop = (config.fps * 2).to_string();
    let mut cmd = Command::new(binary);
    cmd.env_remove("ZWO_WEB_PASSWORD");
    cmd.args([
        "-hide_banner",
        "-loglevel",
        "error",
        "-nostdin",
        "-f",
        "lavfi",
        "-i",
        &source,
        "-frames:v",
        "3",
        "-an",
        "-c:v",
        &config.encoder,
        "-pix_fmt",
        "yuv420p",
        "-b:v",
        &bitrate,
        "-g",
        &gop,
        "-bf",
        "0",
    ]);
    cmd.args(encoder_args(&config.encoder)?)
        .args(["-f", "null", "-"]);
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .spawn()?;
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                return if status.success() {
                    Ok(())
                } else {
                    Err(format!("Encoder {} test failed: {status}", config.encoder).into())
                };
            }
            Ok(None) if started.elapsed() < Duration::from_secs(15) => {
                std::thread::sleep(Duration::from_millis(50))
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("FFmpeg encoder test timed out".into());
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error.into());
            }
        }
    }
}

pub(super) fn select_encoder(
    config: &mut VideoConfig,
    available: &[String],
) -> Result<Option<String>, Box<dyn Error>> {
    let requested = config.encoder.clone();
    let result = if available.contains(&requested) {
        test_encoder(config)
    } else {
        Err(format!("Encoder {requested} not available in FFmpeg").into())
    };
    if let Err(error) = result {
        if requested == "libx264" || !available.iter().any(|name| name == "libx264") {
            return Err(error);
        }
        eprintln!("{error}; testing software fallback libx264");
        config.encoder = "libx264".to_owned();
        test_encoder(config)?;
        return Ok(Some(requested));
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> VideoConfig {
        VideoConfig {
            width: 1920,
            height: 1080,
            fps: 10,
            bitrate_kbps: 4000,
            encoder: "libx264".into(),
        }
    }
    #[test]
    fn filters_encoder_listing() {
        let listing = " V....D libx264 libx264 H.264\n V....D libx264rgb RGB\n V....D h264_videotoolbox Apple\n V....D h264_vulkan Vulkan\n A..... h264_nvenc audio\n";
        assert_eq!(
            parse_encoders(listing),
            vec!["h264_videotoolbox".to_owned(), "libx264".to_owned()]
        );
    }
    #[test]
    fn video_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("video.toml");
        assert_eq!(VideoConfig::load(&path).unwrap(), None);
        let mut cfg = sample();
        cfg.save(&path).unwrap();
        assert_eq!(VideoConfig::load(&path).unwrap(), Some(cfg.clone()));
        cfg.fps = 5;
        cfg.save(&path).unwrap();
        assert_eq!(VideoConfig::load(&path).unwrap(), Some(cfg));
    }
    #[test]
    fn rejects_invalid_video() {
        let mut cfg = sample();
        cfg.width = 1919;
        assert!(cfg.validate().is_err());
        cfg.width = 1920;
        cfg.fps = 0;
        assert!(cfg.validate().is_err());
        cfg.fps = 10;
        cfg.encoder = "invalid".into();
        assert!(cfg.validate().is_err());
    }
}
