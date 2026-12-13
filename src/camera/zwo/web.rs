//! HTTP control panel. Only the acquisition thread calls the ZWO SDK.
use super::network::NetworkConfig;
use super::video_config::VideoConfig;
use super::{
    AsiControlCaps, c_string, check,
    profile::{Profile, Setting},
};
use crate::auth::AuthStore;
mod session;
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
use session::{AuthState, SessionAuth};
use std::path::PathBuf;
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

async fn login_javascript() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("web/login.js"),
    )
}

fn csrf(headers: &axum::http::HeaderMap) -> bool {
    // A cross-origin browser cannot send this header without a successful CORS preflight.
    // No CORS permissions are configured. Applies to every state-changing route.
    headers.get("x-zwo-request").and_then(|h| h.to_str().ok()) == Some("1")
}

async fn authorize(
    State((auth, secure)): State<(AuthState, bool)>,
    request: HttpRequest,
    next: Next,
) -> Response {
    let method = request.method();
    let path = request.uri().path();
    let read = method == axum::http::Method::GET || method == axum::http::Method::HEAD;
    let public = (read
        && matches!(
            path,
            "/assets/style.css" | "/assets/login.js" | "/assets/locales.json"
        ))
        || (method == axum::http::Method::POST && path == "/api/security/login");
    let mut response = if !read && !csrf(request.headers()) {
        api_error(StatusCode::FORBIDDEN, "securityForbidden").into_response()
    } else {
        let authorized = if public {
            true
        } else if let Some(auth) = auth {
            if let Some(token) = session::token(request.headers(), secure) {
                auth.lock().await.contains(&token)
            } else {
                false
            }
        } else {
            true
        };
        if authorized {
            next.run(request).await
        } else if read && path == "/" {
            // Preserve the updater's 401 contract, without triggering a Basic dialog.
            (
                StatusCode::UNAUTHORIZED,
                Html(include_str!("web/login.html")),
            )
                .into_response()
        } else {
            api_error(StatusCode::UNAUTHORIZED, "loginRequired").into_response()
        }
    };
    let headers = response.headers_mut();
    headers.insert(
        header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static("no-store"),
    );
    headers.insert(
        "x-content-type-options",
        axum::http::HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        "x-frame-options",
        axum::http::HeaderValue::from_static("DENY"),
    );
    response
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Login {
    username: String,
    password: String,
}

async fn login(
    State(state): State<HttpState>,
    headers: axum::http::HeaderMap,
    Json(login): Json<Login>,
) -> Result<Response, ApiError> {
    let auth = state
        .auth
        .ok_or_else(|| api_error(StatusCode::FORBIDDEN, "securityDisabled"))?;
    // At most one password verification at a time; don't queue expensive login attempts.
    let mut auth = auth
        .try_lock_owned()
        .map_err(|_| api_error(StatusCode::TOO_MANY_REQUESTS, "loginRetry"))?;
    if auth.rate_limited() {
        return Err(api_error(StatusCode::TOO_MANY_REQUESTS, "loginRetry"));
    }
    let previous = session::token(&headers, state.network.tls_enabled());
    let result = tokio::task::spawn_blocking(move || {
        let valid = auth.store.verify(login.password.as_bytes());
        if !valid || login.username != "admin" {
            auth.failed_attempt();
            return Err(api_error(StatusCode::UNAUTHORIZED, "loginInvalid"));
        }
        let token = auth
            .create()
            .map_err(|key| api_error(StatusCode::SERVICE_UNAVAILABLE, key))?;
        if let Some(previous) = previous {
            auth.revoke(&previous);
        }
        Ok(token)
    })
    .await
    .map_err(|_| api_error(StatusCode::INTERNAL_SERVER_ERROR, "loginUnavailable"))??;
    Ok((
        [(
            header::SET_COOKIE,
            session::cookie(Some(&result), state.network.tls_enabled()),
        )],
        Json(()),
    )
        .into_response())
}

async fn logout(State(state): State<HttpState>, headers: axum::http::HeaderMap) -> Response {
    if let (Some(auth), Some(token)) = (
        state.auth,
        session::token(&headers, state.network.tls_enabled()),
    ) {
        auth.lock().await.revoke(&token);
    }
    (
        [(
            header::SET_COOKIE,
            session::cookie(None, state.network.tls_enabled()),
        )],
        Json(()),
    )
        .into_response()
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
) -> Result<Response, ApiError> {
    // Retain the password-specific header in addition to the general CSRF check.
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
    let mut auth = auth.lock_owned().await;
    let token = session::token(&headers, state.network.tls_enabled())
        .ok_or_else(|| api_error(StatusCode::UNAUTHORIZED, "loginRequired"))?;
    if !auth.contains(&token) {
        return Err(api_error(StatusCode::UNAUTHORIZED, "loginRequired"));
    }
    if auth.rate_limited() {
        return Err(api_error(StatusCode::TOO_MANY_REQUESTS, "loginRetry"));
    }
    let result = tokio::task::spawn_blocking(move || {
        let result = auth.store.change(
            change.current.as_bytes(),
            change.new.as_bytes(),
            change.confirmation.as_bytes(),
        );
        if result.is_ok() {
            auth.revoke_all();
        } else if result == Err("securityWrongPassword") {
            auth.failed_attempt();
        }
        result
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
    Ok((
        [(
            header::SET_COOKIE,
            session::cookie(None, state.network.tls_enabled()),
        )],
        Json(()),
    )
        .into_response())
}

fn control_router(state: HttpState) -> Router {
    Router::new()
        .route("/", get(index))
        .route("/assets/style.css", get(stylesheet))
        .route("/assets/app.js", get(javascript))
        .route("/assets/login.js", get(login_javascript))
        .route(
            "/api/security/login",
            post(login).layer(axum::extract::DefaultBodyLimit::max(4096)),
        )
        .route("/api/security/logout", post(logout))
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
        .layer(middleware::from_fn_with_state(
            (state.auth.clone(), state.network.tls_enabled()),
            authorize,
        ))
        .with_state(state)
}

#[cfg(test)]
mod auth_tests {
    use super::*;
    use axum::{body::Body, http::Request};
    use tower::ServiceExt;

    fn test_router(dir: &std::path::Path, tls: bool, enabled: bool) -> Router {
        let auth = enabled.then(|| {
            Arc::new(tokio::sync::Mutex::new(SessionAuth::new(
                AuthStore::load(dir.join("auth.phc"), false, Some("old-password".into()))
                    .unwrap()
                    .unwrap(),
            )))
        });
        let (sender, _receiver) = mpsc::channel(1);
        let video = Arc::new(Mutex::new(VideoState {
            path: dir.join("video.toml"),
            active: VideoConfig {
                width: 1920,
                height: 1080,
                fps: 5,
                bitrate_kbps: 4000,
                encoder: "libx264".into(),
            },
            saved: None,
            max_width: None,
            max_height: None,
            frames: 0,
            measured_fps: None,
            encoders: vec![],
            fallback_from: None,
            restart_pending: None,
            restarting: false,
            restart_error: None,
            generation: 0,
        }));
        let mut network = NetworkConfig::default();
        if tls {
            network.tls_cert = Some(dir.join("test-cert.pem"));
            network.tls_key = Some(dir.join("test-key.pem"));
        }
        control_router(HttpState {
            sender,
            video,
            network,
            auth,
        })
    }

    async fn call(
        router: &Router,
        method: &str,
        path: &str,
        cookie: Option<&str>,
        body: &str,
        csrf: bool,
    ) -> Response {
        let mut builder = Request::builder()
            .method(method)
            .uri(path)
            .header(header::CONTENT_TYPE, "application/json");
        if let Some(cookie) = cookie {
            builder = builder.header(header::COOKIE, cookie);
        }
        if csrf {
            builder = builder
                .header("x-zwo-request", "1")
                .header("x-zwo-password-change", "1");
        }
        router
            .clone()
            .oneshot(builder.body(Body::from(body.to_owned())).unwrap())
            .await
            .unwrap()
    }
    fn cookie_value(response: &Response) -> String {
        response.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned()
    }
    async fn sign_in(router: &Router, password: &str) -> Response {
        call(
            router,
            "POST",
            "/api/security/login",
            None,
            &format!(r#"{{"username":"admin","password":"{password}"}}"#),
            true,
        )
        .await
    }

    #[test]
    fn sessions_and_password_change_without_camera() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let dir = tempfile::tempdir().unwrap();
            let router = test_router(dir.path(), true, true);
            let response = call(&router, "GET", "/", None, "", false).await;
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
            assert!(!response.headers().contains_key(header::WWW_AUTHENTICATE));
            assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
            let body = axum::body::to_bytes(response.into_body(), 65536)
                .await
                .unwrap();
            assert!(String::from_utf8_lossy(&body).contains("login-form"));
            assert_eq!(
                call(&router, "GET", "/assets/login.js", None, "", false)
                    .await
                    .status(),
                StatusCode::OK
            );
            assert_eq!(
                call(&router, "GET", "/api/video", None, "", false)
                    .await
                    .status(),
                StatusCode::UNAUTHORIZED
            );
            assert_eq!(
                call(
                    &router,
                    "POST",
                    "/api/security/login",
                    None,
                    r#"{"username":"admin","password":"old-password"}"#,
                    false
                )
                .await
                .status(),
                StatusCode::FORBIDDEN
            );
            assert_eq!(
                sign_in(&router, "wrong-password").await.status(),
                StatusCode::UNAUTHORIZED
            );
            assert_eq!(
                sign_in(&router, "old-password").await.status(),
                StatusCode::TOO_MANY_REQUESTS
            );
            tokio::time::sleep(Duration::from_millis(2100)).await;
            let first = sign_in(&router, "old-password").await;
            assert_eq!(first.status(), StatusCode::OK);
            assert!(
                first.headers()[header::SET_COOKIE]
                    .to_str()
                    .unwrap()
                    .contains("; Secure")
            );
            let first = cookie_value(&first);
            let second = cookie_value(&sign_in(&router, "old-password").await);
            assert_ne!(first, second);
            assert_eq!(
                call(&router, "GET", "/api/video", Some(&first), "", false)
                    .await
                    .status(),
                StatusCode::OK
            );
            assert_eq!(
                call(
                    &router,
                    "POST",
                    "/api/settings/save",
                    Some(&first),
                    "null",
                    false
                )
                .await
                .status(),
                StatusCode::FORBIDDEN
            );
            assert_eq!(
                call(
                    &router,
                    "POST",
                    "/api/security/logout",
                    Some(&first),
                    "",
                    false
                )
                .await
                .status(),
                StatusCode::FORBIDDEN
            );
            let logout = call(
                &router,
                "POST",
                "/api/security/logout",
                Some(&first),
                "",
                true,
            )
            .await;
            assert_eq!(logout.status(), StatusCode::OK);
            assert!(
                logout.headers()[header::SET_COOKIE]
                    .to_str()
                    .unwrap()
                    .contains("Max-Age=0")
            );
            assert_eq!(
                call(&router, "GET", "/", Some(&first), "", false)
                    .await
                    .status(),
                StatusCode::UNAUTHORIZED
            );
            assert_eq!(
                call(&router, "GET", "/", Some(&second), "", false)
                    .await
                    .status(),
                StatusCode::OK
            );
            let third = cookie_value(&sign_in(&router, "old-password").await);
            let good =
                r#"{"current":"old-password","new":"new-password","confirmation":"new-password"}"#;
            assert_eq!(
                call(
                    &router,
                    "POST",
                    "/api/security/password",
                    Some(&second),
                    good,
                    false
                )
                .await
                .status(),
                StatusCode::FORBIDDEN
            );
            assert_eq!(
                call(
                    &router,
                    "POST",
                    "/api/security/password",
                    Some(&second),
                    good,
                    true
                )
                .await
                .status(),
                StatusCode::OK
            );
            for id in [&second, &third] {
                assert_eq!(
                    call(&router, "GET", "/api/video", Some(id), "", false)
                        .await
                        .status(),
                    StatusCode::UNAUTHORIZED
                );
            }
            let restored = test_router(dir.path(), true, true);
            assert_eq!(
                call(&restored, "GET", "/", Some(&third), "", false)
                    .await
                    .status(),
                StatusCode::UNAUTHORIZED
            );
            assert_eq!(
                sign_in(&restored, "old-password").await.status(),
                StatusCode::UNAUTHORIZED
            );
            tokio::time::sleep(Duration::from_millis(2100)).await;
            assert_eq!(
                sign_in(&restored, "new-password").await.status(),
                StatusCode::OK
            );
            let local = test_router(dir.path(), false, false);
            assert_eq!(
                call(&local, "GET", "/", None, "", false).await.status(),
                StatusCode::OK
            );
            assert_eq!(
                sign_in(&local, "new-password").await.status(),
                StatusCode::FORBIDDEN
            );
        });
    }

    // Supply a local test certificate, its key and the CA PEM. No camera is used.
    #[test]
    #[ignore = "requires ZWO_TLS_TEST_CERT, ZWO_TLS_TEST_KEY, ZWO_TLS_TEST_CA and curl"]
    fn tls_http_without_camera() {
        let cert = std::env::var_os("ZWO_TLS_TEST_CERT").expect("test certificate");
        let key = std::env::var_os("ZWO_TLS_TEST_KEY").expect("test key");
        let ca = std::env::var_os("ZWO_TLS_TEST_CA").expect("test CA");
        let dir = tempfile::tempdir().unwrap();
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
        let router = test_router(dir.path(), true, true);
        let worker = thread::spawn(move || {
            runtime
                .block_on(serve_router(listener, router, Some(tls), shutdown))
                .unwrap()
        });
        let url = format!("https://localhost:{port}");
        let jar = dir.path().join("cookies.txt");
        let check = |path: &str, extra: &[&str]| {
            let output = std::process::Command::new("curl")
                .args([
                    "--disable",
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
                .arg(&ca)
                .arg("--cookie-jar")
                .arg(&jar)
                .arg("--cookie")
                .arg(&jar)
                .args(extra)
                .arg(format!("{url}{path}"))
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            String::from_utf8(output.stdout).unwrap()
        };
        assert_eq!(check("/", &[]), "401");
        assert_eq!(
            check(
                "/api/security/login",
                &[
                    "-H",
                    "X-ZWO-Request: 1",
                    "-H",
                    "Content-Type: application/json",
                    "--data",
                    r#"{"username":"admin","password":"old-password"}"#
                ]
            ),
            "200"
        );
        assert_eq!(check("/", &[]), "200");
        assert_eq!(
            check(
                "/api/security/logout",
                &["-X", "POST", "-H", "X-ZWO-Request: 1"]
            ),
            "200"
        );
        assert_eq!(check("/", &[]), "401");
        stop.send(()).unwrap();
        worker.join().unwrap();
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
        let auth =
            credentials.map(|store| Arc::new(tokio::sync::Mutex::new(SessionAuth::new(store))));
        let router = control_router(HttpState {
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
        let profile = match self.profile.clone() {
            Some(profile) if profile.camera_model == model => profile,
            other => {
                if let Some(profile) = other {
                    eprintln!(
                        "Saved profile is for {}; using startup settings on {model} without overwriting it",
                        profile.camera_model
                    );
                } else {
                    println!("No saved profile: {}", self.profile_path.display());
                }
                self.initialize_controls(lib, id);
                return;
            }
        };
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

    // Called on the acquisition thread before the first published frame.
    // Do not save an implicit profile: the operator must explicitly save settings.
    fn initialize_controls(&self, lib: &Library, id: c_int) {
        let fps = match self.video.lock() {
            Ok(video) => video.active.fps,
            Err(error) => {
                eprintln!("Startup settings: video state unavailable: {error}");
                return;
            }
        };
        let controls = match read_controls(lib, id) {
            Ok(controls) => controls,
            Err(error) => {
                eprintln!("Startup settings: cannot read camera controls: {error}");
                return;
            }
        };
        let plan = startup_settings(&controls, fps);
        let mut applied = std::collections::HashSet::new();
        for setting in plan {
            if setting.auto {
                let ceiling = if setting.name == "Gain" {
                    "AutoExpMaxGain"
                } else {
                    "AutoExpMaxExpMS"
                };
                if !applied.contains(&setting.name) || !applied.contains(ceiling) {
                    eprintln!(
                        "Startup settings: skipping auto {} after unsuccessful initialization",
                        setting.name
                    );
                    continue;
                }
            }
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
                Ok(_) => {
                    println!(
                        "Startup settings: {name} initialized (auto={})",
                        setting.auto
                    );
                    applied.insert(name);
                }
                Err(error) => eprintln!("Startup settings: {name}: {error}"),
            }
        }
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

// Only select controls supported by this particular camera. Exposure is bounded
// by both the live UI safety limit and the requested frame interval.
fn startup_settings(controls: &[Control], fps: u32) -> Vec<Setting> {
    let find = |name: &str| controls.iter().find(|c| c.name == name && c.live_writable);
    let frame_us = (1_000_000 / i64::from(fps.max(1))).min(LIVE_EXPOSURE_LIMIT_US);
    let mut settings = Vec::new();
    let bounded = |name: &str, preferred: i64, lower: i64, upper: i64| {
        let c = find(name)?;
        let lo = c.min.max(lower);
        let hi = c.max.min(upper);
        (lo <= hi).then(|| Setting {
            name: name.to_owned(),
            value: preferred.clamp(lo, hi),
            auto: false,
        })
    };
    // Set ceilings before enabling any automatic exposure or gain.
    let gain_limit = bounded("AutoExpMaxGain", 300, 0, i64::MAX);
    let exposure_limit = bounded(
        "AutoExpMaxExpMS",
        100,
        1,
        (frame_us / 1000).min(LIVE_AUTO_LIMIT_MS),
    );
    settings.extend(gain_limit.iter().cloned());
    settings.extend(exposure_limit.iter().cloned());
    if let Some(target) = find("AutoExpTargetBrightness") {
        settings.extend(bounded(&target.name, target.default, i64::MIN, i64::MAX));
    }
    for name in ["WB_R", "WB_B"] {
        if let Some(c) = find(name) {
            settings.extend(bounded(name, c.default, i64::MIN, i64::MAX));
        }
    }
    // Manual seeds are applied first because apply_control uses the current
    // value when enabling automatic mode, rather than the supplied value.
    let gain = bounded(
        "Gain",
        100,
        0,
        gain_limit.as_ref().map_or(i64::MAX, |s| s.value),
    );
    let exposure = bounded(
        "Exposure",
        20_000,
        1,
        exposure_limit
            .as_ref()
            .map_or(frame_us, |s| frame_us.min(s.value * 1000)),
    );
    settings.extend(gain.iter().cloned());
    settings.extend(exposure.iter().cloned());
    for (seed, ceiling) in [(gain, gain_limit), (exposure, exposure_limit)] {
        if let (Some(mut seed), Some(_)) = (seed, ceiling)
            && find(&seed.name).is_some_and(|c| c.auto_supported)
        {
            seed.auto = true;
            settings.push(seed);
        }
    }
    settings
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
mod startup_tests {
    use super::*;

    fn control(name: &str, min: i64, max: i64, default: i64, auto: bool) -> Control {
        Control {
            name: name.into(),
            description: String::new(),
            kind: 0,
            min,
            max,
            default,
            current: Some(default),
            auto: Some(false),
            auto_supported: auto,
            writable: true,
            live_writable: true,
        }
    }

    #[test]
    fn initializes_662_like_camera_with_ceilings_before_auto() {
        let controls = [
            control("Gain", 0, 600, 0, true),
            control("Exposure", 32, 2_000_000_000, 10_000, true),
            control("AutoExpMaxGain", 0, 600, 300, false),
            control("AutoExpMaxExpMS", 1, 60_000, 100, false),
            control("AutoExpTargetBrightness", 50, 160, 100, false),
            control("WB_R", 1, 99, 55, true),
            control("WB_B", 1, 99, 75, true),
        ];
        let plan = startup_settings(&controls, 5);
        let got: Vec<_> = plan
            .iter()
            .map(|s| (s.name.as_str(), s.value, s.auto))
            .collect();
        assert_eq!(
            got,
            vec![
                ("AutoExpMaxGain", 300, false),
                ("AutoExpMaxExpMS", 100, false),
                ("AutoExpTargetBrightness", 100, false),
                ("WB_R", 55, false),
                ("WB_B", 75, false),
                ("Gain", 100, false),
                ("Exposure", 20_000, false),
                ("Gain", 100, true),
                ("Exposure", 20_000, true),
            ]
        );
    }

    #[test]
    fn adapts_to_fps_and_sensor_ranges() {
        let controls = [
            control("Gain", 0, 60, 0, false),
            control("Exposure", 32, 1_000_000, 10_000, true),
            control("AutoExpMaxGain", 0, 60, 30, false),
            control("AutoExpMaxExpMS", 1, 60_000, 100, false),
        ];
        let plan = startup_settings(&controls, 120);
        assert!(
            plan.iter()
                .any(|s| s.name == "Gain" && s.value == 60 && !s.auto)
        );
        assert!(!plan.iter().any(|s| s.name == "Gain" && s.auto));
        assert!(
            plan.iter()
                .any(|s| s.name == "AutoExpMaxExpMS" && s.value == 8)
        );
        assert!(
            plan.iter()
                .filter(|s| s.name == "Exposure")
                .all(|s| s.value == 8_000)
        );
    }

    #[test]
    fn missing_or_incompatible_ceilings_keep_manual_mode() {
        let mut gain = control("Gain", 0, 60, 0, true);
        gain.live_writable = false;
        let controls = [
            gain,
            control("Exposure", 32, 1_000_000, 10_000, true),
            control("AutoExpMaxExpMS", 500, 60_000, 500, false),
        ];
        let plan = startup_settings(&controls, 5);
        assert_eq!(plan.len(), 1);
        assert_eq!(plan[0].name, "Exposure");
        assert_eq!(plan[0].value, 20_000);
        assert!(!plan[0].auto);
    }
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
