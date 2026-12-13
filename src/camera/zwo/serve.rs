//! Start a private MediaMTX process and publish the ZWO camera to it.

use super::network::NetworkConfig;
use super::stream::{StreamOptions, install_stop_handler, stop_requested};
use super::{
    Command, probe_inner,
    video_config::{VideoConfig, available_encoders, select_encoder},
    web::WebServer,
};
use std::error::Error;
use std::fs;
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::{Child, Command as ProcessCommand, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

// MediaMTX 1.22.1. Anonymous viewing is permitted on trusted networks;
// only a local publisher can publish to the single camera path.
const CONFIG: &str = r#"logLevel: info
rtsp: yes
rtspAddress: :8554
rtspTransports: [tcp]
rtmp: no
hls: yes
hlsAddress: :8888
webrtc: yes
webrtcAddress: :8889
webrtcLocalUDPAddress: :8189
srt: no
moq: no
authMethod: internal
authInternalUsers:
  - user: any
    ips: ["127.0.0.1", "::1"]
    permissions:
      - action: publish
        path: zwo
  - user: any
    ips: []
    permissions:
      - action: read
        path: zwo
paths:
  zwo:
    source: publisher
    overridePublisher: false
"#;

struct ConfigDir(PathBuf);

impl ConfigDir {
    fn create(network: &NetworkConfig) -> Result<Self, Box<dyn Error>> {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let path = std::env::temp_dir().join(format!("zwo-studio-{}-{stamp}", std::process::id()));
        fs::create_dir(&path)?;
        let dir = Self(path);
        let mut config = CONFIG
            .replace(
                "rtspAddress: :8554",
                &format!("rtspAddress: :{}", network.rtsp_port),
            )
            .replace(
                "hlsAddress: :8888",
                &format!("hlsAddress: :{}", network.hls_port),
            )
            .replace(
                "webrtcAddress: :8889",
                &format!("webrtcAddress: :{}", network.webrtc_port),
            )
            .replace(
                "webrtcLocalUDPAddress: :8189",
                &format!("webrtcLocalUDPAddress: :{}", network.webrtc_udp_port),
            );
        if let (Some(cert), Some(key)) = (&network.tls_cert, &network.tls_key) {
            // Single-quoted YAML scalars: doubled apostrophes, literal backslashes.
            let cert = cert
                .to_str()
                .ok_or("Invalid TLS certificate path")?
                .replace('\'', "''");
            let key = key
                .to_str()
                .ok_or("Invalid TLS key path")?
                .replace('\'', "''");
            config.push_str(&format!("\nhlsEncryption: true\nhlsServerCert: '{cert}'\nhlsServerKey: '{key}'\nwebrtcEncryption: true\nwebrtcServerCert: '{cert}'\nwebrtcServerKey: '{key}'\n"));
        }
        fs::write(dir.0.join("mediamtx.yml"), config)?;
        Ok(dir)
    }
}

impl Drop for ConfigDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct MediaServer(Child);

impl Drop for MediaServer {
    fn drop(&mut self) {
        // Stop and reap only the process started by this application.
        let _ = self.0.kill();
        let _ = self.0.wait();
        println!("MediaMTX stopped");
    }
}

fn check_ports(network: &NetworkConfig) -> Result<(), Box<dyn Error>> {
    for port in [network.rtsp_port, network.hls_port, network.webrtc_port] {
        TcpListener::bind(("0.0.0.0", port)).map_err(|error| {
            format!("TCP port {port} unavailable: {error}. Stop the existing server first.")
        })?;
    }
    TcpListener::bind((network.web_bind, network.web_port))
        .map_err(|error| format!("Web port {} unavailable: {error}", network.web_port))?;
    UdpSocket::bind(("0.0.0.0", network.webrtc_udp_port)).map_err(|error| {
        format!(
            "UDP port {} unavailable: {error}. Stop the existing server first.",
            network.webrtc_udp_port
        )
    })?;
    Ok(())
}

fn wait_ready(child: &mut Child, network: &NetworkConfig) -> Result<bool, Box<dyn Error>> {
    let started = Instant::now();
    loop {
        if stop_requested() {
            return Ok(false);
        }
        if let Some(status) = child.try_wait()? {
            return Err(format!("MediaMTX exited during startup: {status}").into());
        }
        if [network.rtsp_port, network.hls_port, network.webrtc_port]
            .iter()
            .all(|&port| {
                TcpStream::connect_timeout(
                    &std::net::SocketAddr::from(([127, 0, 0, 1], port)),
                    Duration::from_millis(100),
                )
                .is_ok()
            })
        {
            return Ok(true);
        }
        if started.elapsed() >= Duration::from_secs(10) {
            return Err("MediaMTX did not open its TCP listeners within 10 seconds".into());
        }
        thread::sleep(Duration::from_millis(100));
    }
}

pub fn serve(
    sdk: &Path,
    options: StreamOptions<'_>,
    use_saved: bool,
) -> Result<(), Box<dyn Error>> {
    let network_path = crate::runtime::config_path("ZWO_NETWORK_CONFIG", "network.toml");
    let network = NetworkConfig::load(&network_path)?;
    let bootstrap = match std::env::var("ZWO_WEB_PASSWORD") {
        Ok(value) => Some(value),
        Err(std::env::VarError::NotPresent) => None,
        Err(error) => return Err(error.into()),
    };
    let credentials = crate::auth::AuthStore::load(
        crate::auth::path(),
        network.web_bind.is_loopback() && !network.tls_enabled(),
        bootstrap,
    )?;
    if !network.web_bind.is_loopback() && !network.tls_enabled() {
        eprintln!(
            "Remote control uses unencrypted HTTP session authentication, not TLS. Use only a trusted encrypted network; never expose these ports to the Internet."
        );
    }
    let publish_url = format!("rtsp://127.0.0.1:{}/zwo", network.rtsp_port);
    let video_path = crate::runtime::config_path("ZWO_VIDEO_CONFIG", "video.toml");
    let saved = match VideoConfig::load(&video_path) {
        Ok(saved) => saved,
        Err(error) if !use_saved => {
            eprintln!("Ignoring saved video settings: {error}");
            None
        }
        Err(error) => {
            return Err(format!(
                "Cannot load {}: {error}; use explicit serve arguments to recover",
                video_path.display()
            )
            .into());
        }
    };
    let mut active = if use_saved {
        saved
            .clone()
            .unwrap_or_else(|| VideoConfig::from_options(options))
    } else {
        VideoConfig::from_options(options)
    };
    active.validate()?;
    let encoders = available_encoders()?;
    let mut fallback_from = select_encoder(&mut active, &encoders)?;
    if let Some(ref requested) = fallback_from {
        eprintln!(
            "Encoder {requested} replaced for this session by {}. Saved settings unchanged.",
            active.encoder
        );
    }
    println!(
        "Video: {}x{}, {} FPS, {} kbit/s, {}",
        active.width, active.height, active.fps, active.bitrate_kbps, active.encoder
    );
    install_stop_handler()?;
    check_ports(&network)?;
    let config = ConfigDir::create(&network)?;
    let binary = crate::runtime::tool_path("ZWO_MEDIAMTX", "mediamtx");
    let mut command = ProcessCommand::new(binary);
    command.env_remove("ZWO_WEB_PASSWORD");
    command
        .arg(config.0.join("mediamtx.yml"))
        .stdin(Stdio::null())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit());
    // Ctrl-C is handled by Rust; MediaMTX remains alive until FFmpeg finishes.
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0000_0200);
    }
    println!("Starting MediaMTX with generated configuration");
    let child = command.spawn().map_err(|error| {
        format!("Cannot launch MediaMTX: {error}. Install it or set ZWO_MEDIAMTX.")
    })?;
    let mut server = MediaServer(child);
    if !wait_ready(&mut server.0, &network)? {
        return Ok(());
    }
    println!("MediaMTX listeners ready; starting camera publisher");
    println!("RTSP   : {publish_url}");
    println!(
        "WebRTC : {}://127.0.0.1:{}/zwo/",
        network.scheme(),
        network.webrtc_port
    );
    println!(
        "HLS    : {}://127.0.0.1:{}/zwo/",
        network.scheme(),
        network.hls_port
    );
    println!("Viewing is unauthenticated; use on a trusted LAN only.");
    let mut web = WebServer::start(
        video_path,
        active.clone(),
        saved,
        encoders.clone(),
        fallback_from.clone(),
        network.clone(),
        credentials,
    )?;
    println!(
        "Control panel listening on {}://{}:{}",
        network.scheme(),
        network.web_bind,
        network.web_port
    );
    let mut rollback: Option<(VideoConfig, Option<String>)> = None;
    loop {
        if stop_requested() {
            return Ok(());
        }
        let current = StreamOptions {
            url: &publish_url,
            dimensions: (active.width, active.height),
            fps: active.fps,
            encoder: &active.encoder,
            bitrate_kbps: active.bitrate_kbps,
            ..options
        };
        let result = probe_inner(
            sdk,
            Command::Stream(current),
            Some(&mut server.0),
            Some(&mut web),
        );
        if stop_requested() {
            return result;
        }
        if let Err(error) = result {
            if web.restarting()
                && let Some((previous, previous_fallback)) = rollback.take()
            {
                let message =
                    format!("New stream failed: {error}; restoring previous video settings");
                eprintln!("{message}");
                active = previous;
                fallback_from = previous_fallback;
                web.stage_restart(active.clone(), fallback_from.clone(), Some(message));
                continue;
            }
            return Err(error);
        }
        let Some(mut requested) = web.take_restart() else {
            return Ok(());
        };
        println!("Restarting video with requested settings (no implicit save)");
        rollback = Some((active.clone(), fallback_from.clone()));
        match select_encoder(&mut requested, &encoders) {
            Ok(fallback) => {
                active = requested;
                fallback_from = fallback;
                web.stage_restart(active.clone(), fallback_from.clone(), None);
            }
            Err(error) => {
                rollback = None;
                let message =
                    format!("Encoder test failed: {error}; restoring previous video settings");
                eprintln!("{message}");
                web.stage_restart(active.clone(), fallback_from.clone(), Some(message));
            }
        }
    }
}
