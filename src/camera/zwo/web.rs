//! Local HTTP control panel. Only the acquisition thread calls the ZWO SDK.
use super::{AsiControlCaps, c_string, check};
use axum::{
    Json, Router,
    extract::State,
    http::StatusCode,
    response::Html,
    routing::{get, post},
};
use libloading::{Library, Symbol};
use serde::{Deserialize, Serialize};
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
}
type ResultData = Result<Vec<Control>, String>;
struct Request {
    operation: Operation,
    reply: oneshot::Sender<ResultData>,
}
type Sender = mpsc::Sender<Request>;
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
async fn list(State(sender): State<Sender>) -> Result<Json<Vec<Control>>, ApiError> {
    request(sender, Operation::List).await
}
async fn update(
    State(sender): State<Sender>,
    Json(update): Json<Update>,
) -> Result<Json<Vec<Control>>, ApiError> {
    request(sender, Operation::Set(update)).await
}
async fn index() -> Html<&'static str> {
    Html(include_str!("web/index.html"))
}

pub(super) struct WebServer {
    receiver: mpsc::Receiver<Request>,
    shutdown: Option<oneshot::Sender<()>>,
    worker: Option<thread::JoinHandle<()>>,
}
impl WebServer {
    pub(super) fn start() -> Result<Self, Box<dyn Error>> {
        // Deliberately local only until authentication is implemented.
        let listener = TcpListener::bind(("127.0.0.1", 8080))?;
        listener.set_nonblocking(true)?;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let (sender, receiver) = mpsc::channel(16);
        let (shutdown, shutdown_rx) = oneshot::channel();
        let router = Router::new()
            .route("/", get(index))
            .route("/api/controls", get(list))
            .route("/api/control", post(update))
            .with_state(sender);
        let worker = thread::Builder::new()
            .name("zwo-web".into())
            .spawn(move || {
                runtime.block_on(async move {
                    let listener = match tokio::net::TcpListener::from_std(listener) {
                        Ok(listener) => listener,
                        Err(error) => {
                            eprintln!("Web listener: {error}");
                            return;
                        }
                    };
                    if let Err(error) = axum::serve(listener, router)
                        .with_graceful_shutdown(async {
                            let _ = shutdown_rx.await;
                        })
                        .await
                    {
                        eprintln!("Web server: {error}");
                    }
                });
            })?;
        Ok(Self {
            receiver,
            shutdown: Some(shutdown),
            worker: Some(worker),
        })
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
