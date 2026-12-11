//! Start a private MediaMTX process and publish the ZWO camera to it.

use super::stream::{StreamOptions, install_stop_handler, stop_requested};
use super::{Command, probe_inner, web::WebServer};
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
    fn create() -> Result<Self, Box<dyn Error>> {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let path = std::env::temp_dir().join(format!("zwo-studio-{}-{stamp}", std::process::id()));
        fs::create_dir(&path)?;
        let dir = Self(path);
        fs::write(dir.0.join("mediamtx.yml"), CONFIG)?;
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

fn check_ports() -> Result<(), Box<dyn Error>> {
    for port in [8554, 8888, 8889] {
        TcpListener::bind(("0.0.0.0", port)).map_err(|error| {
            format!("TCP port {port} unavailable: {error}. Stop the existing server first.")
        })?;
    }
    UdpSocket::bind(("0.0.0.0", 8189)).map_err(|error| {
        format!("UDP port 8189 unavailable: {error}. Stop the existing server first.")
    })?;
    Ok(())
}

fn wait_ready(child: &mut Child) -> Result<bool, Box<dyn Error>> {
    let started = Instant::now();
    loop {
        if stop_requested() {
            return Ok(false);
        }
        if let Some(status) = child.try_wait()? {
            return Err(format!("MediaMTX exited during startup: {status}").into());
        }
        if [8554, 8888, 8889].iter().all(|&port| {
            TcpStream::connect_timeout(
                &std::net::SocketAddr::from(([127, 0, 0, 1], port)),
                Duration::from_millis(100),
            )
            .is_ok()
        }) {
            return Ok(true);
        }
        if started.elapsed() >= Duration::from_secs(10) {
            return Err("MediaMTX did not open its TCP listeners within 10 seconds".into());
        }
        thread::sleep(Duration::from_millis(100));
    }
}

pub fn serve(sdk: &Path, options: StreamOptions<'_>) -> Result<(), Box<dyn Error>> {
    install_stop_handler()?;
    check_ports()?;
    let config = ConfigDir::create()?;
    let binary = std::env::var_os("ZWO_MEDIAMTX").unwrap_or_else(|| "mediamtx".into());
    let mut command = ProcessCommand::new(binary);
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
    if !wait_ready(&mut server.0)? {
        return Ok(());
    }
    println!("MediaMTX listeners ready; starting camera publisher");
    println!("RTSP   : rtsp://127.0.0.1:8554/zwo");
    println!("WebRTC : http://127.0.0.1:8889/zwo/");
    println!("HLS    : http://127.0.0.1:8888/zwo/");
    println!("Viewing is unauthenticated; use on a trusted LAN only.");
    let mut web = WebServer::start()?;
    println!("Control panel: http://127.0.0.1:8080/");
    probe_inner(
        sdk,
        Command::Stream(options),
        Some(&mut server.0),
        Some(&mut web),
    )
}
