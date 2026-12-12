//! HTTP control panel. Only the acquisition thread calls the ZWO SDK.
use super::network::NetworkConfig;
use super::video_config::VideoConfig;
use super::{
    AsiControlCaps, c_string, check,
    profile::{Profile, Setting},
};
use crate::auth::AuthStore;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::path::PathBuf;
type AuthState = Option<Arc<tokio::sync::Mutex<AuthStore>>>;
use axum::{
    Json, Router,
    extract::State,
    http::StatusCode,
    response::Html,
    routing::{get, post},
};
use axum::{
    extract::Request as HttpRequest,
    http::header,
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use libloading::{Library, Symbol};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};
use std::{
    error::Error,
    ffi::{c_int, c_long},
    net::TcpListener,
    thread,
    time::Duration,
};
use tokio::sync::{mpsc, oneshot};

const LIVE_EXPOSURE_LIMIT_US: i64 = 1_000_000;
const LIVE_AUTO_LIMIT_MS: i64 = 1_000;

#[derive(Serialize)]
struct Control {
    name: String,
    description: String,
    kind: c_int,
    min: i64,
    max: i64,
    default: i64,
    current: Option<i64>,
    auto: Option<bool>,
    auto_supported: bool,
    writable: bool,
    live_writable: bool,
}

#[derive(Deserialize)]
struct Update {
    name: String,
    value: Option<i64>,
    auto: bool,
}

enum Operation {
    List,
    Set(Update),
    Save,
}
type ResultData = Result<Vec<Control>, String>;
struct Request {
    operation: Operation,
    reply: oneshot::Sender<ResultData>,
}
type Sender = mpsc::Sender<Request>;
#[derive(Clone)]
struct HttpState {
    sender: Sender,
    video: Arc<Mutex<VideoState>>,
    network: NetworkConfig,
    auth: AuthState,
}
struct VideoState {
    path: PathBuf,
    active: VideoConfig,
    saved: Option<VideoConfig>,
    max_width: Option<i32>,
    max_height: Option<i32>,
    frames: u64,
    measured_fps: Option<f64>,
    encoders: Vec<String>,
    fallback_from: Option<String>,
    restart_pending: Option<VideoConfig>,
    restarting: bool,
    restart_error: Option<String>,
    generation: u64,
}
async fn video_state(State(state): State<HttpState>) -> Result<Json<serde_video::View>, ApiError> {
    let video = state
        .video
        .lock()
        .map_err(|_| api_error(StatusCode::INTERNAL_SERVER_ERROR, "Video state unavailable"))?;
    Ok(Json(serde_video::View::from(&*video)))
}
// Owned snapshot, so no mutex guard survives the handler.
mod serde_video {
    use super::*;
    #[derive(Serialize)]
    pub(super) struct View {
        active: VideoConfig,
        saved: Option<VideoConfig>,
        max_width: Option<i32>,
        max_height: Option<i32>,
        frames: u64,
        measured_fps: Option<f64>,
        encoders: Vec<String>,
        fallback_from: Option<String>,
        restarting: bool,
        restart_error: Option<String>,
        generation: u64,
    }
    impl From<&VideoState> for View {
        fn from(v: &VideoState) -> Self {
            Self {
                active: v.active.clone(),
                saved: v.saved.clone(),
                max_width: v.max_width,
                max_height: v.max_height,
                frames: v.frames,
                measured_fps: v.measured_fps,
                encoders: v.encoders.clone(),
                fallback_from: v.fallback_from.clone(),
                restarting: v.restarting,
                restart_error: v.restart_error.clone(),
                generation: v.generation,
            }
        }
    }
}
// Saving and applying intentionally have independent effects.
fn validate_video_request(video: &VideoState, config: &VideoConfig) -> Result<(), ApiError> {
    if video.restarting {
        return Err(api_error(StatusCode::CONFLICT, "Video restart in progress"));
    }
    config
        .validate()
        .map_err(|e| api_error(StatusCode::BAD_REQUEST, e.to_string()))?;
    if !video.encoders.contains(&config.encoder) {
        return Err(api_error(
            StatusCode::BAD_REQUEST,
            "Encoder not available in this FFmpeg build",
        ));
    }
    let (Some(w), Some(h)) = (video.max_width, video.max_height) else {
        return Err(api_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "Camera limits not yet available",
        ));
    };
    if config.width > w || config.height > h {
        return Err(api_error(
            StatusCode::BAD_REQUEST,
            format!("Resolution exceeds camera maximum {w}x{h}"),
        ));
    }
    Ok(())
}
fn queue_video_restart(video: &mut VideoState, config: VideoConfig) -> Result<(), ApiError> {
    validate_video_request(video, &config)?;
    // Never update the saved configuration or write video.toml here.
    video.restart_pending = Some(config);
    video.restarting = true;
    video.restart_error = None;
    Ok(())
}
async fn save_video(
    State(state): State<HttpState>,
    Json(config): Json<VideoConfig>,
) -> Result<Json<serde_video::View>, ApiError> {
    let mut video = state
        .video
        .lock()
        .map_err(|_| api_error(StatusCode::INTERNAL_SERVER_ERROR, "Video state unavailable"))?;
    validate_video_request(&video, &config)?;
    config
        .save(&video.path)
        .map_err(|e| api_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    video.saved = Some(config);
    video.restart_error = None;
    Ok(Json(serde_video::View::from(&*video)))
}
async fn restart_video(
    State(state): State<HttpState>,
    Json(config): Json<VideoConfig>,
) -> Result<Json<serde_video::View>, ApiError> {
    let mut video = state
        .video
        .lock()
        .map_err(|_| api_error(StatusCode::INTERNAL_SERVER_ERROR, "Video state unavailable"))?;
    queue_video_restart(&mut video, config)?;
    Ok(Json(serde_video::View::from(&*video)))
}
type ApiError = (StatusCode, Json<ErrorBody>);
#[derive(Serialize)]
struct ErrorBody {
    error: String,
}
fn api_error(status: StatusCode, error: impl Into<String>) -> ApiError {
    (
        status,
        Json(ErrorBody {
            error: error.into(),
        }),
    )
}

async fn request(sender: Sender, operation: Operation) -> Result<Json<Vec<Control>>, ApiError> {
    let (reply, result) = oneshot::channel();
    sender.try_send(Request { operation, reply }).map_err(|_| {
        api_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "Camera busy or unavailable",
        )
    })?;
    match tokio::time::timeout(Duration::from_secs(8), result).await {
        Ok(Ok(Ok(data))) => Ok(Json(data)),
        Ok(Ok(Err(error))) => Err(api_error(StatusCode::BAD_REQUEST, error)),
        Ok(Err(_)) => Err(api_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "Camera unavailable",
        )),
        Err(_) => Err(api_error(
            StatusCode::GATEWAY_TIMEOUT,
            "Camera did not respond; refresh before retrying",
        )),
    }
}
fn ensure_running(state: &HttpState) -> Result<(), ApiError> {
    let video = state
        .video
        .lock()
        .map_err(|_| api_error(StatusCode::INTERNAL_SERVER_ERROR, "Video state unavailable"))?;
    if video.restarting {
        return Err(api_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "Video restart in progress",
        ));
    }
    Ok(())
}
async fn list(State(state): State<HttpState>) -> Result<Json<Vec<Control>>, ApiError> {
    ensure_running(&state)?;
    request(state.sender, Operation::List).await
}
async fn update(
    State(state): State<HttpState>,
    Json(update): Json<Update>,
) -> Result<Json<Vec<Control>>, ApiError> {
    ensure_running(&state)?;
    request(state.sender, Operation::Set(update)).await
}
async fn save(
    State(state): State<HttpState>,
    Json(()): Json<()>,
) -> Result<Json<Vec<Control>>, ApiError> {
    ensure_running(&state)?;
    request(state.sender, Operation::Save).await
}
async fn index(State(state): State<HttpState>) -> Html<String> {
    Html(
        include_str!("web/index.html")
            .replace("__MEDIA_SCHEME__", state.network.scheme())
            .replace(
                "__SECURITY_NOTICE__",
                if state.network.tls_enabled() {
                    "securityHttps"
                } else {
                    "securityHttp"
                },
            )
            .replace(
                "__AUTH_ENABLED__",
                if state.auth.is_some() {
                    "true"
                } else {
                    "false"
                },
            )
            .replace("__RTSP_PORT__", &state.network.rtsp_port.to_string())
            .replace("__HLS_PORT__", &state.network.hls_port.to_string())
            .replace("__WEBRTC_PORT__", &state.network.webrtc_port.to_string()),
    )
}

async fn stylesheet() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
        include_str!("web/style.css"),
    )
}

async fn javascript() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("web/app.js"),
    )
}

async fn locales() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
        include_str!(concat!(env!("OUT_DIR"), "/locales.json")),
    )
}

fn basic_password(header: &str) -> Option<Vec<u8>> {
    let (scheme, encoded) = header.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("Basic") || encoded.len() > 200 {
        return None;
    }
    let decoded = STANDARD.decode(encoded).ok()?;
    Some(decoded.strip_prefix(b"admin:")?.to_vec())
}
async fn authorize(State(auth): State<AuthState>, request: HttpRequest, next: Next) -> Response {
    if let Some(auth) = auth {
        let password = request
            .headers()
            .get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(basic_password);
        let authorized = if let Some(password) = password {
            let store = auth.lock_owned().await;
            tokio::task::spawn_blocking(move || {
                let valid = store.verify(&password);
                // Serialize failed attempts and slow online guessing without blocking video acquisition.
                if !valid {
                    thread::sleep(Duration::from_secs(1));
                }
                valid
            })
            .await
            .unwrap_or(false)
        } else {
            false
        };
        if !authorized {
            return (
                StatusCode::UNAUTHORIZED,
                [
                    (
                        header::WWW_AUTHENTICATE,
                        "Basic realm=\"ZWO Camera Studio\"",
                    ),
                    (header::CACHE_CONTROL, "no-store"),
                ],
                "Authentication required",
            )
                .into_response();
        }
    }
    let mut response = next.run(request).await;
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static("no-store"),
    );
    response
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PasswordChange {
    current: String,
    new: String,
    confirmation: String,
}
async fn change_password(
    State(state): State<HttpState>,
    headers: axum::http::HeaderMap,
    Json(change): Json<PasswordChange>,
) -> Result<Json<()>, ApiError> {
    // Custom header + JSON requires a preflight from other origins; no CORS is enabled.
    if headers
        .get("x-zwo-password-change")
        .and_then(|h| h.to_str().ok())
        != Some("1")
    {
        return Err(api_error(StatusCode::FORBIDDEN, "securityForbidden"));
    }
    let auth = state
        .auth
        .ok_or_else(|| api_error(StatusCode::FORBIDDEN, "securityDisabled"))?;
    let mut store = auth.lock_owned().await;
    let result = tokio::task::spawn_blocking(move || {
        store.change(
            change.current.as_bytes(),
            change.new.as_bytes(),
            change.confirmation.as_bytes(),
        )
    })
    .await
    .map_err(|_| api_error(StatusCode::INTERNAL_SERVER_ERROR, "securitySaveFailed"))?;
    result.map_err(|key| {
        api_error(
            if key == "securitySaveFailed" {
                StatusCode::INTERNAL_SERVER_ERROR
            } else {
                StatusCode::BAD_REQUEST
            },
            key,
        )
    })?;
    Ok(Json(()))
}

#[cfg(test)]
mod auth_tests {
    use super::*;
    #[test]
    fn parses_only_admin_basic_credentials() {
        assert_eq!(
            basic_password(&format!(
                "Basic {}",
                STANDARD.encode(b"admin:test-password")
            )),
            Some(b"test-password".to_vec())
        );
        assert!(basic_password("Basic invalid!").is_none());
        assert!(
            basic_password(&format!("Basic {}", STANDARD.encode(b"user:test-password"))).is_none()
        );
        assert!(basic_password("Bearer token").is_none());
    }

    // Supply a local test certificate, its key and the CA PEM. No camera is used.
    #[test]
    #[ignore = "requires ZWO_TLS_TEST_CERT, ZWO_TLS_TEST_KEY, ZWO_TLS_TEST_CA and curl"]
    fn tls_http_without_camera() {
        let cert = std::env::var_os("ZWO_TLS_TEST_CERT").expect("test certificate");
        let key = std::env::var_os("ZWO_TLS_TEST_KEY").expect("test key");
        let ca = std::env::var_os("ZWO_TLS_TEST_CA").expect("test CA");
        let dir = tempfile::tempdir().unwrap();
        let auth = Some(Arc::new(tokio::sync::Mutex::new(
            AuthStore::load(
                dir.path().join("auth.phc"),
                false,
                Some("test-password".into()),
            )
            .unwrap()
            .unwrap(),
        )));
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let tls = runtime
            .block_on(axum_server::tls_rustls::RustlsConfig::from_pem_file(
                cert, key,
            ))
            .unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let (stop, shutdown) = oneshot::channel();
        let router = Router::new()
            .route("/", get(|| async { "OK" }))
            .layer(middleware::from_fn_with_state(auth, authorize));
        let worker = thread::spawn(move || {
            runtime
                .block_on(serve_router(listener, router, Some(tls), shutdown))
                .unwrap()
        });
        let url = format!("https://localhost:{port}/");
        let check = |password: Option<&str>| {
            let mut cmd = std::process::Command::new("curl");
            cmd.args([
                "--noproxy",
                "*",
                "--silent",
                "--show-error",
                "--max-time",
                "10",
                "--output",
                "/dev/null",
                "--write-out",
                "%{http_code}",
                "--cacert",
            ])
            .arg(&ca);
            if let Some(password) = password {
                cmd.arg("--user").arg(format!("admin:{password}"));
            }
            let output = cmd.arg(&url).output().unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            String::from_utf8(output.stdout).unwrap()
        };
        assert_eq!(check(None), "401");
        assert_eq!(check(Some("test-password")), "200");
        stop.send(()).unwrap();
        worker.join().unwrap();
    }

    #[test]
    fn password_change_http_without_camera() {
        use axum::{body::Body, http::Request};
        use tower::ServiceExt;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("auth.phc");
            let auth = Some(Arc::new(tokio::sync::Mutex::new(AuthStore::load(path.clone(), false, Some("old-password".into())).unwrap().unwrap())));
            let (sender, _receiver) = mpsc::channel(1);
            let video = Arc::new(Mutex::new(VideoState {
                path: dir.path().join("video.toml"), active: VideoConfig { width:1920, height:1080, fps:5, bitrate_kbps:4000, encoder:"libx264".into() },
                saved:None, max_width:None, max_height:None, frames:0, measured_fps:None, encoders:vec![], fallback_from:None, restart_pending:None, restarting:false, restart_error:None, generation:0,
            }));
            let router = Router::new().route("/", get(|| async { "OK" }))
                .route("/api/security/password", post(change_password))
                .layer(middleware::from_fn_with_state(auth.clone(), authorize))
                .with_state(HttpState { sender, video, network:NetworkConfig::default(), auth });
            let make_request = |method: &str, url: &str, password: Option<&str>, body: &'static str, custom: bool| {
                let mut builder = Request::builder().method(method).uri(url).header(header::CONTENT_TYPE, "application/json");
                if let Some(password) = password { builder = builder.header(header::AUTHORIZATION, format!("Basic {}", STANDARD.encode(format!("admin:{password}")))); }
                if custom { builder = builder.header("x-zwo-password-change", "1"); }
                builder.body(Body::from(body)).unwrap()
            };
            let good = r#"{"current":"old-password","new":"new-password","confirmation":"new-password"}"#;
            let wrong = r#"{"current":"wrong-password","new":"new-password","confirmation":"new-password"}"#;
            for (method, url, password, body, custom, expected) in [
                ("GET", "/", None, "", false, StatusCode::UNAUTHORIZED),
                ("GET", "/", Some("old-password"), "", false, StatusCode::OK),
                ("POST", "/api/security/password", Some("old-password"), good, false, StatusCode::FORBIDDEN),
                ("POST", "/api/security/password", Some("old-password"), wrong, true, StatusCode::BAD_REQUEST),
                ("POST", "/api/security/password", Some("old-password"), good, true, StatusCode::OK),
                ("GET", "/", Some("old-password"), "", false, StatusCode::UNAUTHORIZED),
                ("GET", "/", Some("new-password"), "", false, StatusCode::OK),
            ] {
                let response = router.clone().oneshot(make_request(method, url, password, body, custom)).await.unwrap();
                assert_eq!(response.status(), expected, "{method} {url}");
            }
            let restored = AuthStore::load(path, false, Some("old-password".into())).unwrap().unwrap();
            assert!(restored.verify(b"new-password"));
            assert!(!restored.verify(b"old-password"));
        });
    }
}

// Shared by the production panel and the opt-in TLS smoke test.
async fn serve_router(
    listener: TcpListener,
    router: Router,
    tls: Option<axum_server::tls_rustls::RustlsConfig>,
    shutdown_rx: oneshot::Receiver<()>,
) -> std::io::Result<()> {
    if let Some(config) = tls {
        let server = axum_server::tls_rustls::from_tcp_rustls(listener, config)?;
        let handle = axum_server::Handle::new();
        let stop = handle.clone();
        let task = tokio::spawn(async move {
            let _ = shutdown_rx.await;
            stop.graceful_shutdown(Some(Duration::from_secs(3)));
        });
        let result = server
            .handle(handle)
            .serve(router.into_make_service())
            .await;
        task.abort();
        result
    } else {
        let listener = tokio::net::TcpListener::from_std(listener)?;
        axum::serve(listener, router)
            .with_graceful_shutdown(async {
                let _ = shutdown_rx.await;
            })
            .await
    }
}

pub(super) struct WebServer {
    receiver: mpsc::Receiver<Request>,
    video: Arc<Mutex<VideoState>>,
    profile_path: PathBuf,
    profile: Option<Profile>,
    camera_model: Option<String>,
    shutdown: Option<oneshot::Sender<()>>,
    worker: Option<thread::JoinHandle<()>>,
}
impl WebServer {
    pub(super) fn start(
        video_path: PathBuf,
        active: VideoConfig,
        saved: Option<VideoConfig>,
        encoders: Vec<String>,
        fallback_from: Option<String>,
        network: NetworkConfig,
        credentials: Option<AuthStore>,
    ) -> Result<Self, Box<dyn Error>> {
        let video = Arc::new(Mutex::new(VideoState {
            path: video_path,
            active,
            saved,
            max_width: None,
            max_height: None,
            frames: 0,
            measured_fps: None,
            encoders,
            fallback_from,
            restart_pending: None,
            restarting: false,
            restart_error: None,
            generation: 0,
        }));
        let profile_path = crate::runtime::config_path("ZWO_CONFIG", "config.toml");
        let profile = Profile::load(&profile_path)
            .map_err(|e| format!("Cannot load {}: {e}", profile_path.display()))?;
        let listener = TcpListener::bind((network.web_bind, network.web_port))?;
        listener.set_nonblocking(true)?;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        // Parse the PEM files before starting the worker: never fall back to HTTP.
        let tls = match (&network.tls_cert, &network.tls_key) {
            (Some(cert), Some(key)) => Some(runtime.block_on(
                axum_server::tls_rustls::RustlsConfig::from_pem_file(cert, key),
            )?),
            (None, None) => None,
            _ => return Err("Incomplete TLS configuration".into()),
        };
        let (sender, receiver) = mpsc::channel(16);
        let (shutdown, shutdown_rx) = oneshot::channel();
        let auth = credentials.map(|store| Arc::new(tokio::sync::Mutex::new(store)));
        let router = Router::new()
            .route("/", get(index))
            .route("/assets/style.css", get(stylesheet))
            .route("/assets/app.js", get(javascript))
            .route("/assets/locales.json", get(locales))
            .route("/api/controls", get(list))
            .route("/api/control", post(update))
            .route("/api/settings/save", post(save))
            .route("/api/video", get(video_state).post(save_video))
            .route("/api/video/restart", post(restart_video))
            .route(
                "/api/security/password",
                post(change_password).layer(axum::extract::DefaultBodyLimit::max(4096)),
            )
            .layer(middleware::from_fn_with_state(auth.clone(), authorize))
            .with_state(HttpState {
                sender,
                video: Arc::clone(&video),
                network,
                auth,
            });
        let worker = thread::Builder::new()
            .name("zwo-web".into())
            .spawn(move || {
                runtime.block_on(async move {
                    if let Err(error) = serve_router(listener, router, tls, shutdown_rx).await {
                        eprintln!("Web server: {error}");
                    }
                });
            })?;
        Ok(Self {
            receiver,
            video,
            profile_path,
            profile,
            camera_model: None,
            shutdown: Some(shutdown),
            worker: Some(worker),
        })
    }
    pub(super) fn set_sensor_limits(&self, width: c_long, height: c_long) {
        if let Ok(mut video) = self.video.lock() {
            #[cfg(not(target_os = "windows"))]
            {
                video.max_width = i32::try_from(width).ok();
                video.max_height = i32::try_from(height).ok();
            }
            #[cfg(target_os = "windows")]
            {
                video.max_width = Some(width);
                video.max_height = Some(height);
            }
        }
    }
    pub(super) fn set_stats(&self, frames: u64, rate: f64) {
        if let Ok(mut video) = self.video.lock() {
            video.frames = frames;
            video.measured_fps = Some(rate);
        }
    }
    pub(super) fn restore(&mut self, lib: &Library, id: c_int, model: String) {
        self.camera_model = Some(model.clone());
        let Some(profile) = self.profile.clone() else {
            println!("No saved profile: {}", self.profile_path.display());
            return;
        };
        if profile.camera_model != model {
            eprintln!(
                "Saved profile is for {}; skipping restoration on {model}",
                profile.camera_model
            );
            return;
        }
        let mut settings = profile.controls;
        // Apply automatic exposure ceilings first; enable automatic modes last.
        settings.sort_by_key(|s| {
            if s.name == "AutoExpMaxExpMS" {
                0
            } else if s.auto {
                2
            } else {
                1
            }
        });
        let mut restored = 0;
        for setting in settings {
            let name = setting.name;
            match apply_control(
                lib,
                id,
                Update {
                    name: name.clone(),
                    value: Some(setting.value),
                    auto: setting.auto,
                },
            ) {
                Ok(_) => restored += 1,
                Err(error) => eprintln!("Profile: {name} not restored: {error}"),
            }
        }
        println!(
            "Restored {restored} controls from {}",
            self.profile_path.display()
        );
    }

    fn snapshot(
        &self,
        lib: &Library,
        id: c_int,
    ) -> Result<(Profile, Vec<Control>), Box<dyn Error>> {
        let camera_model = self
            .camera_model
            .clone()
            .ok_or("Camera model unavailable")?;
        let controls = read_controls(lib, id)?;
        let mut settings = Vec::new();
        for control in &controls {
            if !control.live_writable {
                continue;
            }
            let (Some(value), Some(auto)) = (control.current, control.auto) else {
                continue;
            };
            if (control.name == "Exposure" && value > LIVE_EXPOSURE_LIMIT_US)
                || (control.name == "AutoExpMaxExpMS" && value > LIVE_AUTO_LIMIT_MS)
            {
                continue;
            }
            settings.push(Setting {
                name: control.name.clone(),
                value,
                auto,
            });
        }
        if settings.is_empty() {
            return Err("No writable controls available to save".into());
        }
        Ok((
            Profile {
                schema_version: 1,
                camera_model,
                controls: settings,
            },
            controls,
        ))
    }

    fn save_profile(&self, lib: &Library, id: c_int) -> Result<Vec<Control>, Box<dyn Error>> {
        let (profile, controls) = self.snapshot(lib, id)?;
        profile.save(&self.profile_path)?;
        println!(
            "Saved {} controls to {}",
            profile.controls.len(),
            self.profile_path.display()
        );
        Ok(controls)
    }

    // Called only by the SDK owner, while the old camera session is still open.
    pub(super) fn prepare_restart(&mut self, lib: &Library, id: c_int) -> bool {
        if !self.video.lock().is_ok_and(|v| v.restart_pending.is_some()) {
            return false;
        }
        match self.snapshot(lib, id) {
            Ok((profile, _)) => {
                self.profile = Some(profile);
                true
            }
            Err(error) => {
                if let Ok(mut v) = self.video.lock() {
                    v.restart_pending = None;
                    v.restarting = false;
                    v.restart_error = Some(format!("Cannot preserve camera controls: {error}"));
                }
                false
            }
        }
    }
    pub(super) fn take_restart(&self) -> Option<VideoConfig> {
        self.video.lock().ok()?.restart_pending.take()
    }
    pub(super) fn stage_restart(
        &self,
        active: VideoConfig,
        fallback_from: Option<String>,
        error: Option<String>,
    ) {
        if let Ok(mut v) = self.video.lock() {
            v.active = active;
            v.fallback_from = fallback_from;
            v.restart_error = error;
            v.frames = 0;
            v.measured_fps = None;
        }
    }
    pub(super) fn restarting(&self) -> bool {
        self.video
            .lock()
            .is_ok_and(|v| v.restarting && v.restart_pending.is_none())
    }
    pub(super) fn stream_started(&self) {
        if let Ok(mut v) = self.video.lock()
            && v.restart_pending.is_none()
        {
            v.restarting = false;
            v.generation = v.generation.wrapping_add(1);
        }
    }

    pub(super) fn poll(&mut self, lib: &Library, id: c_int) {
        // Limit work per frame. Never call SDK functions from an HTTP thread.
        for _ in 0..2 {
            let Ok(req) = self.receiver.try_recv() else {
                break;
            };
            if req.reply.is_closed() {
                continue;
            }
            let result = match req.operation {
                Operation::List => read_controls(lib, id),
                Operation::Set(update) => apply_control(lib, id, update),
                Operation::Save => self.save_profile(lib, id),
            }
            .map_err(|error| error.to_string());
            let _ = req.reply.send(result);
        }
    }
}
impl Drop for WebServer {
    fn drop(&mut self) {
        self.receiver.close();
        while self.receiver.try_recv().is_ok() {}
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

// Deliberate first-pass live allowlist: don't change ROI/binning/cooling modes mid-stream.
// The SDK still supplies each control's actual capabilities and range.
fn live_allowed(name: &str) -> bool {
    matches!(
        name,
        "Gain"
            | "Exposure"
            | "WB_R"
            | "WB_B"
            | "Offset"
            | "Flip"
            | "BandWidth"
            | "AutoExpMaxGain"
            | "AutoExpMaxExpMS"
            | "AutoExpTargetBrightness"
    )
}

fn read_controls(lib: &Library, id: c_int) -> Result<Vec<Control>, Box<dyn Error>> {
    unsafe {
        let count_fn: Symbol<unsafe extern "C" fn(c_int, *mut c_int) -> c_int> =
            lib.get(b"ASIGetNumOfControls\0")?;
        let caps_fn: Symbol<unsafe extern "C" fn(c_int, c_int, *mut AsiControlCaps) -> c_int> =
            lib.get(b"ASIGetControlCaps\0")?;
        let get_fn: Symbol<unsafe extern "C" fn(c_int, c_int, *mut c_long, *mut c_int) -> c_int> =
            lib.get(b"ASIGetControlValue\0")?;
        let mut count = 0;
        check(count_fn(id, &mut count), "ASIGetNumOfControls")?;
        if !(0..=1024).contains(&count) {
            return Err("Invalid control count".into());
        }
        let mut controls = Vec::new();
        for index in 0..count {
            let mut caps: AsiControlCaps = std::mem::zeroed();
            check(caps_fn(id, index, &mut caps), "ASIGetControlCaps")?;
            let name = c_string(&caps.name);
            let (mut value, mut auto) = (0, 0);
            let available = get_fn(id, caps.control_type, &mut value, &mut auto) == 0;
            let writable = caps.is_writable != 0;
            let live_writable = writable && available && live_allowed(&name);
            controls.push(Control {
                name,
                description: c_string(&caps.description),
                kind: caps.control_type,
                min: long_to_i64(caps.min_value),
                max: long_to_i64(caps.max_value),
                default: long_to_i64(caps.default_value),
                current: available.then_some(long_to_i64(value)),
                auto: available.then_some(auto != 0),
                auto_supported: caps.is_auto_supported != 0,
                writable,
                live_writable,
            });
        }
        Ok(controls)
    }
}

// Windows C long is 32-bit; macOS/Linux ARM64 C long is 64-bit.
#[cfg(target_os = "windows")]
fn long_to_i64(value: c_long) -> i64 {
    i64::from(value)
}
#[cfg(not(target_os = "windows"))]
fn long_to_i64(value: c_long) -> i64 {
    value
}

fn apply_control(lib: &Library, id: c_int, update: Update) -> Result<Vec<Control>, Box<dyn Error>> {
    let controls = read_controls(lib, id)?;
    let control = controls
        .iter()
        .find(|c| c.name == update.name)
        .ok_or("Unknown control")?;
    if !control.live_writable {
        return Err("Control is not writable during live streaming".into());
    }
    let value = if update.auto {
        if !control.auto_supported {
            return Err("Automatic mode not supported".into());
        }
        control.current.ok_or("Current value unavailable")?
    } else {
        update.value.ok_or("Manual mode requires a value")?
    };
    if !(control.min..=control.max).contains(&value) {
        return Err(format!("Value outside SDK range {}..={}", control.min, control.max).into());
    }
    // The existing streaming reader uses a timeout of at least five seconds.
    // Keep web-driven exposures at most one second for this first live UI.
    if control.name == "Exposure" {
        if value > LIVE_EXPOSURE_LIMIT_US {
            return Err("Live exposure limited to 1000000 us (1 second)".into());
        }
        if update.auto
            && !controls.iter().any(|c| {
                c.name == "AutoExpMaxExpMS"
                    && c.current.is_some_and(|v| v > 0 && v <= LIVE_AUTO_LIMIT_MS)
            })
        {
            return Err(
                "Set AutoExpMaxExpMS to 1..=1000 ms before enabling automatic exposure".into(),
            );
        }
    }
    if control.name == "AutoExpMaxExpMS" && value > LIVE_AUTO_LIMIT_MS {
        return Err("Live automatic exposure limit is 1000 ms".into());
    }
    #[cfg(target_os = "windows")]
    let sdk_value = c_long::try_from(value)?;
    #[cfg(not(target_os = "windows"))]
    let sdk_value = value;
    unsafe {
        let set: Symbol<unsafe extern "C" fn(c_int, c_int, c_long, c_int) -> c_int> =
            lib.get(b"ASISetControlValue\0")?;
        check(
            set(id, control.kind, sdk_value, c_int::from(update.auto)),
            "ASISetControlValue",
        )?;
    }
    let actual = read_controls(lib, id)?;
    let updated = actual
        .iter()
        .find(|c| c.name == update.name)
        .ok_or("Control missing after update")?;
    if updated.auto != Some(update.auto) || (!update.auto && updated.current != Some(value)) {
        return Err("Control readback differs from request; refresh to see actual value".into());
    }
    Ok(actual)
}

#[cfg(test)]
mod video_request_tests {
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

    fn state(path: PathBuf, saved: Option<VideoConfig>) -> VideoState {
        VideoState {
            path,
            active: sample(),
            saved,
            max_width: Some(1920),
            max_height: Some(1080),
            frames: 0,
            measured_fps: None,
            encoders: vec!["libx264".into()],
            fallback_from: None,
            restart_pending: None,
            restarting: false,
            restart_error: None,
            generation: 0,
        }
    }

    #[test]
    fn apply_does_not_change_saved_configuration() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("video.toml");
        let original = sample();
        original.save(&path).unwrap();
        let before = std::fs::read(&path).unwrap();
        let mut video = state(path.clone(), Some(original.clone()));
        let mut requested = original.clone();
        requested.fps = 5;
        assert!(queue_video_restart(&mut video, requested.clone()).is_ok());
        assert_eq!(video.restart_pending, Some(requested));
        assert_eq!(video.saved, Some(original));
        assert_eq!(std::fs::read(&path).unwrap(), before);
        assert!(queue_video_restart(&mut video, sample()).is_err());
    }

    #[test]
    fn apply_works_without_a_saved_file_and_rejects_bad_values() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("video.toml");
        let mut video = state(path.clone(), None);
        let mut bad = sample();
        bad.width = 3840;
        assert!(queue_video_restart(&mut video, bad).is_err());
        assert!(!video.restarting);
        assert!(queue_video_restart(&mut video, sample()).is_ok());
        assert!(video.saved.is_none());
        assert!(!path.exists());
    }
}
