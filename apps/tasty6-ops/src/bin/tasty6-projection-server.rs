use anyhow::{Context, Result, bail};
use axum::{
    Router,
    extract::{Query, State},
    http::StatusCode,
    response::{
        IntoResponse, Json, Response,
        sse::{Event, KeepAlive, Sse},
    },
    routing::{get, post},
};
use chrono::{DateTime, Utc};
use clap::Parser;
use futures_util::stream::{self, Stream};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    convert::Infallible,
    fs,
    os::unix::fs::{FileTypeExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, RwLock},
    time::{Duration, Instant},
};
use tasty6_ops::projection_transport::{ProjectionSnapshot, read_snapshot_frame};
use tasty6_platform::{PerformanceMode, PerformanceMonitor, PerformanceSessionReport};
use tasty6_wave::{
    TRADE_LEARNER_ARTIFACT_MARKER_VERSION, TRADE_MULTI_LEARNER_AUTHORITY,
    TRADE_MULTI_LEARNER_SCHEMA_VERSION, TradeLearnerActivation, TradeLearnerArtifactMarker,
    TradeMultiLearnerArtifact, validate_trade_learner_activation,
};
use tokio::net::{TcpListener, UnixListener, UnixStream};

#[derive(Debug, Parser)]
#[command(
    name = "tasty6-projection-server",
    about = "Read-only, coalesced authoritative projection stream"
)]
struct Arguments {
    #[arg(long, default_value = "ui/public")]
    projection_root: PathBuf,
    #[arg(long, default_value = "127.0.0.1:4175")]
    bind: String,
    #[arg(long, default_value_t = 250)]
    interval_ms: u64,
    /// Optional RAM-first latest-state socket. Files remain a startup/failover path in this
    /// legacy listener mode.
    #[arg(long, conflicts_with = "snapshot_connect")]
    snapshot_socket: Option<PathBuf>,
    /// Connect to the shared in-memory state fan-out instead of owning the producer socket.
    #[arg(long, conflicts_with = "snapshot_socket")]
    snapshot_connect: Option<PathBuf>,
    /// Optional SIM-only command inbox shared with `tasty6-session-engine`.
    #[arg(long)]
    operator_inbox: Option<PathBuf>,
    /// Optional bounded learner-artifact directory exposed read-only to the cockpit.
    #[arg(long)]
    learning_root: Option<PathBuf>,
    /// Optional shadow volatility report exposed read-only to the cockpit. The report never
    /// changes execution authority.
    #[arg(long)]
    volatility_report: Option<PathBuf>,
    /// Optional health/status artifact for the live shadow-volatility producer. When present,
    /// an uninitialized producer prevents an older report from being presented as current.
    #[arg(long)]
    volatility_status: Option<PathBuf>,
}

#[derive(Clone)]
struct AppState {
    projection_root: Arc<PathBuf>,
    interval: Duration,
    performance: Arc<Mutex<PerformanceMonitor>>,
    operator_inbox: Option<Arc<PathBuf>>,
    learning_root: Option<Arc<PathBuf>>,
    volatility_report: Option<Arc<PathBuf>>,
    volatility_status: Option<Arc<PathBuf>>,
    snapshot_cache: Arc<RwLock<Option<Arc<ProjectionSnapshot>>>>,
    snapshot_socket_enabled: bool,
    file_fallback_enabled: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProjectionQuery {
    symbol: Option<String>,
    market_hours: Option<String>,
    execution_mode: Option<String>,
    broker_environment: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct VolatilityQuery {
    symbol: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct VolatilityPipelineStatus {
    schema_version: u16,
    status: String,
    detail: String,
    session: String,
    checked_at: DateTime<Utc>,
    attempts: u64,
    published: u64,
    authority: String,
    broker_write_capability: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ActiveViewManifest {
    schema_version: u16,
    views: Vec<ActiveViewEntry>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ActiveViewEntry {
    symbol: String,
    snapshot_id: String,
    decision_timestamp: DateTime<Utc>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct HealthResponse {
    status: &'static str,
    authority: &'static str,
    interval_ms: u128,
    transport: &'static str,
    cached_generation: Option<u64>,
    cache_age_ms: Option<i64>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OperatorCommandInput {
    run_id: String,
    command: String,
    target_id: Option<String>,
    reason: String,
    #[serde(default)]
    payload: Option<Value>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct OperatorCommandReceipt {
    status: &'static str,
    command_id: String,
    issued_at: DateTime<Utc>,
    authority: &'static str,
}

#[derive(Clone)]
struct StreamCursor {
    state: AppState,
    query: ProjectionQuery,
    last_digest: Option<String>,
    has_polled: bool,
    consecutive_errors: u32,
}

fn stream_poll_delay(interval: Duration, consecutive_errors: u32) -> Duration {
    let backoff_shift = consecutive_errors.min(4);
    interval.saturating_mul(1_u32 << backoff_shift)
}

#[tokio::main]
#[allow(clippy::too_many_lines)]
async fn main() -> Result<()> {
    let arguments = Arguments::parse();
    if !(100..=1_000).contains(&arguments.interval_ms) {
        bail!("--interval-ms must be between 100 and 1000");
    }
    let root = arguments.projection_root.canonicalize().with_context(|| {
        format!(
            "projection root is unavailable: {}",
            arguments.projection_root.display()
        )
    })?;
    let file_fallback_enabled = arguments.snapshot_connect.is_none();
    if file_fallback_enabled && !root.join("replay-view.json").is_file() {
        bail!("projection root does not contain replay-view.json");
    }
    let operator_inbox = if let Some(path) = arguments.operator_inbox {
        tokio::fs::create_dir_all(&path).await?;
        tokio::fs::create_dir_all(path.join("processed")).await?;
        Some(Arc::new(path.canonicalize()?))
    } else {
        None
    };
    let snapshot_cache = Arc::new(RwLock::new(None));
    let performance_monitor = Arc::new(Mutex::new(PerformanceMonitor::default()));
    let snapshot_socket_enabled =
        arguments.snapshot_socket.is_some() || arguments.snapshot_connect.is_some();
    let learning_root = arguments
        .learning_root
        .as_deref()
        .map(Path::canonicalize)
        .transpose()
        .context("learning root is unavailable")?
        .map(Arc::new);
    let volatility_report = arguments.volatility_report.map(Arc::new);
    let volatility_status = arguments.volatility_status.map(Arc::new);
    if let Some(path) = arguments.snapshot_socket.as_deref() {
        let listener = bind_snapshot_listener(path).await?;
        tokio::spawn(run_snapshot_listener(
            listener,
            Arc::clone(&snapshot_cache),
            Arc::clone(&performance_monitor),
        ));
    }
    if let Some(path) = arguments.snapshot_connect.as_ref() {
        tokio::spawn(run_snapshot_connector(
            path.clone(),
            Arc::clone(&snapshot_cache),
            Arc::clone(&performance_monitor),
        ));
    }
    let state = AppState {
        projection_root: Arc::new(root),
        interval: Duration::from_millis(arguments.interval_ms),
        performance: performance_monitor,
        operator_inbox,
        learning_root,
        volatility_report,
        volatility_status,
        snapshot_cache,
        snapshot_socket_enabled,
        file_fallback_enabled,
    };
    let app = Router::new()
        .route("/projection-api/health", get(health))
        .route("/projection-api/view", get(view))
        .route("/projection-api/heart", get(heart))
        .route("/projection-api/stream", get(projection_stream))
        .route("/projection-api/performance", get(performance))
        .route("/projection-api/learners", get(learners))
        .route("/projection-api/volatility", get(volatility))
        .route("/operator-api/commands", post(operator_command))
        .with_state(state.clone());
    let listener = TcpListener::bind(&arguments.bind)
        .await
        .with_context(|| format!("could not bind projection server to {}", arguments.bind))?;
    println!("PROJECTION_SERVER {}", arguments.bind);
    println!("AUTHORITY         READ_ONLY_PROJECTION");
    println!("UPDATE_INTERVAL   {}ms", arguments.interval_ms);
    println!(
        "SNAPSHOT_TRANSPORT {}",
        arguments.snapshot_connect.as_ref().map_or_else(
            || {
                arguments.snapshot_socket.as_ref().map_or_else(
                    || "FILE_FALLBACK_ONLY".to_owned(),
                    |path| format!("UNIX_SOCKET_LISTEN {}", path.display()),
                )
            },
            |path| format!("MEMORY_STATE_CONNECT {}", path.display()),
        )
    );
    println!(
        "OPERATOR_AUTHORITY {}",
        if state.operator_inbox.is_some() {
            "AUDITED_SIM_OPERATIONS"
        } else {
            "DISABLED"
        }
    );
    println!(
        "VOLATILITY_EVIDENCE {}",
        state.volatility_report.as_deref().map_or_else(
            || "DISABLED".to_owned(),
            |path| format!("READ_ONLY {}", path.display())
        )
    );
    axum::serve(listener, app)
        .await
        .context("projection server failed")
}

async fn bind_snapshot_listener(path: &Path) -> Result<UnixListener> {
    let parent = path.parent().context("snapshot socket has no parent")?;
    tokio::fs::create_dir_all(parent).await?;
    if let Ok(metadata) = fs::symlink_metadata(path) {
        if !metadata.file_type().is_socket() {
            bail!(
                "refusing to replace non-socket snapshot transport path {}",
                path.display()
            );
        }
        tokio::fs::remove_file(path).await?;
    }
    let listener = UnixListener::bind(path)
        .with_context(|| format!("could not bind snapshot socket {}", path.display()))?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    Ok(listener)
}

async fn run_snapshot_listener(
    listener: UnixListener,
    cache: Arc<RwLock<Option<Arc<ProjectionSnapshot>>>>,
    performance: Arc<Mutex<PerformanceMonitor>>,
) {
    loop {
        let Ok((mut stream, _)) = listener.accept().await else {
            continue;
        };
        let cache = Arc::clone(&cache);
        let performance = Arc::clone(&performance);
        tokio::spawn(async move {
            loop {
                let snapshot = match read_snapshot_frame(&mut stream).await {
                    Ok(Some(snapshot)) => snapshot,
                    Ok(None) => return,
                    Err(_) => {
                        performance
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .increment("snapshot_transport_invalid_frames", 1);
                        return;
                    }
                };
                cache_snapshot(&cache, &performance, snapshot);
            }
        });
    }
}

async fn run_snapshot_connector(
    path: PathBuf,
    cache: Arc<RwLock<Option<Arc<ProjectionSnapshot>>>>,
    performance: Arc<Mutex<PerformanceMonitor>>,
) {
    loop {
        let Ok(mut stream) = UnixStream::connect(&path).await else {
            performance
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .increment("snapshot_memory_store_connect_errors", 1);
            tokio::time::sleep(Duration::from_millis(250)).await;
            continue;
        };
        performance
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .increment("snapshot_memory_store_connections", 1);
        loop {
            let Ok(Some(snapshot)) = read_snapshot_frame(&mut stream).await else {
                performance
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .increment("snapshot_memory_store_disconnects", 1);
                break;
            };
            cache_snapshot(&cache, &performance, snapshot);
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

fn cache_snapshot(
    cache: &RwLock<Option<Arc<ProjectionSnapshot>>>,
    performance: &Mutex<PerformanceMonitor>,
    snapshot: ProjectionSnapshot,
) {
    let replace = {
        let mut current = cache
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let replace = current
            .as_ref()
            .is_none_or(|active| snapshot.is_newer_than(active));
        if replace {
            *current = Some(Arc::new(snapshot));
        }
        replace
    };
    performance
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .increment(
            if replace {
                "snapshot_transport_generations_received"
            } else {
                "snapshot_transport_obsolete_generations_dropped"
            },
            1,
        );
}

async fn operator_command(
    State(state): State<AppState>,
    Json(input): Json<OperatorCommandInput>,
) -> Response {
    let Some(inbox) = state.operator_inbox.as_deref() else {
        return (
            StatusCode::FORBIDDEN,
            "operator command service is disabled",
        )
            .into_response();
    };
    match queue_operator_command(&state, inbox, input).await {
        Ok(receipt) => (StatusCode::ACCEPTED, Json(receipt)).into_response(),
        Err((status, message)) => (status, message).into_response(),
    }
}

async fn queue_operator_command(
    state: &AppState,
    inbox: &Path,
    input: OperatorCommandInput,
) -> Result<OperatorCommandReceipt, (StatusCode, &'static str)> {
    let reason = input.reason.trim();
    if input.run_id.trim().is_empty()
        || !(4..=500).contains(&reason.len())
        || !operator_command_supported(&input.command)
        || matches!(
            input.command.as_str(),
            "CANCEL_PENDING_ORDER" | "FORCE_CLOSE_POSITION"
        ) && input.target_id.as_deref().is_none_or(str::is_empty)
        || matches!(input.command.as_str(), "SET_SIM_OVERLAY" | "RECORD_LESSON")
            && !overlay_payload_is_object(input.payload.as_ref())
        || input.command == "SUBMIT_SIM_CANDIDATE"
            && (input.target_id.as_deref().is_none_or(str::is_empty)
                || !overlay_payload_is_object(input.payload.as_ref()))
        || input.command == "RETRACT_LESSON" && input.target_id.as_deref().is_none_or(str::is_empty)
    {
        return Err((StatusCode::BAD_REQUEST, "invalid operator command"));
    }
    let Ok(projection) = authoritative_base_value(state).await else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "projection invalid"));
    };
    let active_run_id = projection
        .pointer("/controlPlane/runId")
        .and_then(Value::as_str);
    let authority = projection
        .pointer("/controlPlane/operator/authority")
        .and_then(Value::as_str);
    let supported = projection
        .pointer("/controlPlane/operator/supportedCommands")
        .and_then(Value::as_array)
        .is_some_and(|commands| {
            commands
                .iter()
                .any(|value| value.as_str() == Some(&input.command))
        });
    if active_run_id != Some(input.run_id.as_str())
        || authority != Some("AUDITED_SIM_OPERATIONS")
        || !supported
    {
        return Err((
            StatusCode::CONFLICT,
            "operator authority changed; refresh the view",
        ));
    }
    let issued_at = Utc::now();
    let mut hasher = Sha256::new();
    hasher.update(input.run_id.as_bytes());
    hasher.update(input.command.as_bytes());
    hasher.update(input.target_id.as_deref().unwrap_or_default().as_bytes());
    hasher.update(reason.as_bytes());
    if let Some(payload) = &input.payload {
        hasher.update(payload.to_string().as_bytes());
    }
    hasher.update(
        issued_at
            .timestamp_nanos_opt()
            .unwrap_or_default()
            .to_le_bytes(),
    );
    let command_id = hex::encode(hasher.finalize())[..32].to_owned();
    let body = serde_json::to_vec_pretty(&serde_json::json!({
        "schemaVersion": 1,
        "commandId": command_id,
        "issuedAt": issued_at,
        "runId": input.run_id,
        "command": input.command,
        "targetId": input.target_id,
        "reason": reason,
        "payload": input.payload,
    }))
    .expect("operator command JSON must serialize");
    let final_path = inbox.join(format!("{command_id}.json"));
    let partial_path = inbox.join(format!(".{command_id}.partial"));
    if tokio::fs::write(&partial_path, body).await.is_err()
        || tokio::fs::rename(&partial_path, &final_path).await.is_err()
    {
        let _ = tokio::fs::remove_file(&partial_path).await;
        return Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            "could not queue operator command",
        ));
    }
    Ok(OperatorCommandReceipt {
        status: "QUEUED",
        command_id,
        issued_at,
        authority: "AUDITED_SIM_OPERATIONS",
    })
}

fn operator_command_supported(command: &str) -> bool {
    matches!(
        command,
        "PAUSE_NEW_ENTRIES"
            | "RESUME_NEW_ENTRIES"
            | "CANCEL_PENDING_ORDER"
            | "FORCE_CLOSE_POSITION"
            | "SET_SIM_OVERLAY"
            | "CLEAR_SIM_OVERLAY"
            | "RECORD_LESSON"
            | "RETRACT_LESSON"
            | "SUBMIT_SIM_CANDIDATE"
    )
}

fn overlay_payload_is_object(payload: Option<&Value>) -> bool {
    payload.is_some_and(|value| value.as_object().is_some_and(|object| !object.is_empty()))
}

async fn health(State(state): State<AppState>) -> impl IntoResponse {
    let cached = cached_snapshot(&state);
    axum::Json(HealthResponse {
        status: "HEALTHY",
        authority: "READ_ONLY_PROJECTION",
        interval_ms: state.interval.as_millis(),
        transport: if cached.is_some() {
            "UNIX_SOCKET_MEMORY"
        } else if !state.file_fallback_enabled {
            "MEMORY_UNAVAILABLE_FAIL_CLOSED"
        } else if state.snapshot_socket_enabled {
            "FILE_FALLBACK_AWAITING_SOCKET"
        } else {
            "FILE_FALLBACK_ONLY"
        },
        cached_generation: cached.as_ref().map(|snapshot| snapshot.generation),
        cache_age_ms: cached.as_ref().map(|snapshot| {
            (Utc::now() - snapshot.generated_at)
                .num_milliseconds()
                .max(0)
        }),
    })
}

async fn performance(State(state): State<AppState>) -> Json<PerformanceSessionReport> {
    let monitor = state
        .performance
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    Json(monitor.report(None, "projection-server", PerformanceMode::Normal))
}

async fn learners(State(state): State<AppState>) -> Response {
    let Some(root) = state.learning_root.as_deref() else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            "learner evidence is disabled",
        )
            .into_response();
    };
    let artifact_path = root.join("trade-multi-learner-shadow.json");
    let Ok(metadata) = tokio::fs::metadata(&artifact_path).await else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            "learner evidence is unavailable",
        )
            .into_response();
    };
    if !metadata.is_file() || metadata.len() > 16 * 1024 * 1024 {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            "learner evidence is invalid",
        )
            .into_response();
    }
    let Ok(bytes) = tokio::fs::read(&artifact_path).await else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            "learner evidence is unavailable",
        )
            .into_response();
    };
    let artifact_sha256 = format!("{:x}", Sha256::digest(&bytes));
    let marker_path = root.join("trade-multi-learner-shadow.marker.json");
    let marker = tokio::fs::read(&marker_path)
        .await
        .ok()
        .filter(|value| value.len() <= 64 * 1024)
        .and_then(|value| serde_json::from_slice::<TradeLearnerArtifactMarker>(&value).ok());
    let Some(marker) = marker else {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            "learner marker is invalid",
        )
            .into_response();
    };
    let Ok(artifact) = serde_json::from_slice::<TradeMultiLearnerArtifact>(&bytes) else {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            "learner evidence is invalid",
        )
            .into_response();
    };
    if artifact.schema_version != TRADE_MULTI_LEARNER_SCHEMA_VERSION
        || artifact.authority != TRADE_MULTI_LEARNER_AUTHORITY
        || marker.schema_version != 1
        || marker.marker_version != TRADE_LEARNER_ARTIFACT_MARKER_VERSION
        || marker.artifact_sha256 != artifact_sha256
        || marker.learner_version != artifact.learner_version
        || marker.authority != artifact.authority
        || marker.generated_at != artifact.generated_at
        || marker.trained_through != artifact.trained_through
        || marker.episode_count != artifact.episode_count
    {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            "learner authority failed closed",
        )
            .into_response();
    }
    let activation_path = root.join("trade-learner-activation.json");
    let Ok(activation) = load_projected_learner_activation(&activation_path).await else {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            "learner activation failed closed",
        )
            .into_response();
    };
    (
        StatusCode::OK,
        [
            ("content-type", "application/json"),
            ("cache-control", "no-store"),
        ],
        serde_json::to_vec(&serde_json::json!({
            "schemaVersion": 1,
            "authority": "READ_ONLY_LEARNER_EVIDENCE",
            "artifactSha256": artifact_sha256,
            "artifact": artifact,
            "activation": activation,
        }))
        .expect("learner view must serialize"),
    )
        .into_response()
}

async fn volatility(
    State(state): State<AppState>,
    Query(query): Query<VolatilityQuery>,
) -> Response {
    let pipeline_status = match state.volatility_status.as_deref() {
        Some(path) => match load_volatility_pipeline_status(path).await {
            Ok(status) => Some(status),
            Err(error) => return error.into_response(),
        },
        None => None,
    };
    if let Some(status) = pipeline_status.as_ref()
        && status.published == 0
    {
        return (
            StatusCode::TOO_EARLY,
            [
                ("content-type", "application/json"),
                ("cache-control", "no-store"),
            ],
            serde_json::to_vec(&serde_json::json!({
                "schemaVersion": 1,
                "authority": "READ_ONLY_VOLATILITY_PIPELINE_NO_EXECUTION_AUTHORITY",
                "pipelineStatus": status,
            }))
            .expect("volatility pipeline status must serialize"),
        )
            .into_response();
    }
    let Some(path) = state.volatility_report.as_deref() else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            "volatility evidence is disabled",
        )
            .into_response();
    };
    let Ok(metadata) = tokio::fs::metadata(path).await else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            "volatility evidence is unavailable",
        )
            .into_response();
    };
    if !metadata.is_file() || metadata.len() > 16 * 1024 * 1024 {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            "volatility evidence is invalid",
        )
            .into_response();
    }
    let Ok(bytes) = tokio::fs::read(path).await else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            "volatility evidence is unavailable",
        )
            .into_response();
    };
    let Ok(mut report) = serde_json::from_slice::<Value>(&bytes) else {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            "volatility evidence is invalid",
        )
            .into_response();
    };
    let observed_at = match validate_volatility_report(&report, &query) {
        Ok(value) => value,
        Err(error) => return error.into_response(),
    };
    let age_seconds = (Utc::now() - observed_at).num_seconds().max(0);
    let Some(object) = report.as_object_mut() else {
        return ProjectionError::Invalid.into_response();
    };
    object.insert(
        "projectionStatus".to_owned(),
        serde_json::json!({
            "servedAt": Utc::now(),
            "ageSeconds": age_seconds,
            "stale": age_seconds > 120,
            "authority": "READ_ONLY_VOLATILITY_PROJECTION_NO_EXECUTION_AUTHORITY"
        }),
    );
    if let Some(status) = pipeline_status {
        object.insert(
            "pipelineStatus".to_owned(),
            serde_json::to_value(status).expect("validated volatility status must serialize"),
        );
    }
    (
        StatusCode::OK,
        [
            ("content-type", "application/json"),
            ("cache-control", "no-store"),
        ],
        serde_json::to_vec(&report).expect("validated volatility report must serialize"),
    )
        .into_response()
}

async fn load_volatility_pipeline_status(
    path: &Path,
) -> Result<VolatilityPipelineStatus, ProjectionError> {
    let metadata = tokio::fs::metadata(path)
        .await
        .map_err(|_| ProjectionError::Unavailable)?;
    if !metadata.is_file() || metadata.len() > 64 * 1024 {
        return Err(ProjectionError::Invalid);
    }
    let bytes = tokio::fs::read(path)
        .await
        .map_err(|_| ProjectionError::Unavailable)?;
    let status: VolatilityPipelineStatus =
        serde_json::from_slice(&bytes).map_err(|_| ProjectionError::Invalid)?;
    validate_volatility_pipeline_status(&status)?;
    Ok(status)
}

fn validate_volatility_pipeline_status(
    status: &VolatilityPipelineStatus,
) -> Result<(), ProjectionError> {
    if status.schema_version != 1
        || !matches!(status.status.as_str(), "WARMING" | "PUBLISHED")
        || status.detail.is_empty()
        || status.session.is_empty()
        || status.attempts == 0
        || status.published > status.attempts
        || status.authority != "REPLAY_SHADOW_SIM_ONLY_NO_BROKER_WRITE_AUTHORITY"
        || status.broker_write_capability != "NONE"
    {
        return Err(ProjectionError::Invalid);
    }
    Ok(())
}

fn validate_volatility_report(
    report: &Value,
    query: &VolatilityQuery,
) -> Result<DateTime<Utc>, ProjectionError> {
    if report.get("schemaVersion").and_then(Value::as_u64) != Some(1)
        || report.get("authority").and_then(Value::as_str)
            != Some("REPLAY_SHADOW_SIM_ONLY_NO_BROKER_WRITE_AUTHORITY")
    {
        return Err(ProjectionError::Invalid);
    }
    let surface = report
        .get("surface")
        .and_then(Value::as_object)
        .ok_or(ProjectionError::Invalid)?;
    let underlying = surface
        .get("underlying_symbol")
        .and_then(Value::as_str)
        .ok_or(ProjectionError::Invalid)?;
    if let Some(requested) = query.symbol.as_deref()
        && normalize_symbol_query(requested)? != underlying.to_ascii_uppercase()
    {
        return Err(ProjectionError::Unavailable);
    }
    if !matches!(
        surface.get("authority").and_then(Value::as_str),
        Some("HEALTHY_RESEARCH" | "DEGRADED_RESEARCH" | "UNAVAILABLE")
    ) {
        return Err(ProjectionError::Invalid);
    }
    let volatility = report
        .get("volatilityState")
        .and_then(Value::as_object)
        .ok_or(ProjectionError::Invalid)?;
    let permission = report
        .get("variancePermission")
        .and_then(Value::as_object)
        .ok_or(ProjectionError::Invalid)?;
    let vrp_star = volatility
        .get("vrp_star")
        .and_then(Value::as_f64)
        .ok_or(ProjectionError::Invalid)?;
    if !vrp_star.is_finite()
        || volatility.get("underlying_symbol").and_then(Value::as_str) != Some(underlying)
        || permission
            .get("allow_short_variance")
            .and_then(Value::as_bool)
            .is_none()
        || permission
            .get("allow_long_variance")
            .and_then(Value::as_bool)
            .is_none()
    {
        return Err(ProjectionError::Invalid);
    }
    surface
        .get("observed_at")
        .and_then(Value::as_str)
        .and_then(|value| DateTime::parse_from_rfc3339(value).ok())
        .map(|value| value.with_timezone(&Utc))
        .ok_or(ProjectionError::Invalid)
}

async fn load_projected_learner_activation(
    path: &Path,
) -> Result<Option<TradeLearnerActivation>, ()> {
    if !path.is_file() {
        return Ok(None);
    }
    let bytes = tokio::fs::read(path).await.map_err(|_| ())?;
    if bytes.len() > 1024 * 1024 {
        return Err(());
    }
    let activation = serde_json::from_slice::<TradeLearnerActivation>(&bytes).map_err(|_| ())?;
    validate_trade_learner_activation(&activation).map_err(|_| ())?;
    Ok(Some(activation))
}

async fn heart(State(state): State<AppState>) -> Response {
    let path = state.projection_root.join("heart.json");
    match tokio::fs::read(&path).await {
        Ok(bytes) if !bytes.is_empty() && bytes.len() <= 256 * 1024 => (
            StatusCode::OK,
            [
                ("content-type", "application/json"),
                ("cache-control", "no-store"),
            ],
            bytes,
        )
            .into_response(),
        Ok(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            "heart snapshot is invalid",
        )
            .into_response(),
        Err(_) => (
            StatusCode::SERVICE_UNAVAILABLE,
            "heart snapshot is unavailable",
        )
            .into_response(),
    }
}

async fn view(State(state): State<AppState>, Query(query): Query<ProjectionQuery>) -> Response {
    let started = Instant::now();
    match load_projection(&state, &query).await {
        Ok((_, bytes)) => {
            let mut monitor = state
                .performance
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            monitor.record("rest_projection_delivery", started.elapsed());
            monitor.increment("rest_projection_responses", 1);
            (
                StatusCode::OK,
                [
                    ("content-type", "application/json"),
                    ("cache-control", "no-store"),
                ],
                bytes,
            )
                .into_response()
        }
        Err(error) => error.into_response(),
    }
}

async fn projection_stream(
    State(state): State<AppState>,
    Query(query): Query<ProjectionQuery>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let cursor = StreamCursor {
        state,
        query,
        last_digest: None,
        has_polled: false,
        consecutive_errors: 0,
    };
    let output = stream::unfold(cursor, |mut cursor| async move {
        if cursor.has_polled {
            tokio::time::sleep(stream_poll_delay(
                cursor.state.interval,
                cursor.consecutive_errors,
            ))
            .await;
        }
        cursor.has_polled = true;
        let delivery_started = Instant::now();
        let event = match load_projection(&cursor.state, &cursor.query).await {
            Ok((digest, bytes)) if cursor.last_digest.as_deref() != Some(&digest) => {
                cursor.consecutive_errors = 0;
                cursor.last_digest = Some(digest.clone());
                let mut monitor = cursor
                    .state
                    .performance
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                monitor.increment("sse_changed_events", 1);
                monitor.record("sse_projection_emit_prepare", delivery_started.elapsed());
                let payload = String::from_utf8_lossy(&bytes);
                Event::default()
                    .event("projection")
                    .id(digest)
                    .data(payload.as_ref())
            }
            Ok(_) => {
                cursor.consecutive_errors = 0;
                cursor
                    .state
                    .performance
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .increment("sse_unchanged_checks", 1);
                Event::default().comment("unchanged")
            }
            Err(error) => {
                cursor.consecutive_errors = cursor.consecutive_errors.saturating_add(1);
                cursor
                    .state
                    .performance
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .increment("sse_authority_errors", 1);
                Event::default()
                    .event("authority-error")
                    .data(error.public_message())
            }
        };
        Some((Ok(event), cursor))
    });
    Sse::new(output).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(10))
            .text("tasty6-projection"),
    )
}

async fn load_projection(
    state: &AppState,
    query: &ProjectionQuery,
) -> Result<(String, Vec<u8>), ProjectionError> {
    let started = Instant::now();
    validate_query(query)?;
    let (value, transport) = if let Some(snapshot) = cached_snapshot(state) {
        (projection_from_snapshot(&snapshot, query)?, "memory")
    } else if !state.file_fallback_enabled {
        return Err(ProjectionError::Unavailable);
    } else {
        (projection_from_files(state, query).await?, "file")
    };
    validate_context(&value, query)?;
    let bytes = serde_json::to_vec(&value).map_err(|_| ProjectionError::Invalid)?;
    let digest = hex::encode(Sha256::digest(&bytes));
    let mut monitor = state
        .performance
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    monitor.record(
        if transport == "memory" {
            "projection_memory_load_validate"
        } else {
            "projection_file_load_validate"
        },
        started.elapsed(),
    );
    monitor.increment(
        "projection_bytes_served",
        u64::try_from(bytes.len()).unwrap_or(u64::MAX),
    );
    Ok((digest, bytes))
}

fn cached_snapshot(state: &AppState) -> Option<Arc<ProjectionSnapshot>> {
    state
        .snapshot_cache
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

async fn authoritative_base_value(state: &AppState) -> Result<Value, ProjectionError> {
    if let Some(snapshot) = cached_snapshot(state) {
        return Ok(snapshot.base.clone());
    }
    if !state.file_fallback_enabled {
        return Err(ProjectionError::Unavailable);
    }
    let bytes = tokio::fs::read(state.projection_root.join("replay-view.json"))
        .await
        .map_err(|_| ProjectionError::Unavailable)?;
    serde_json::from_slice(&bytes).map_err(|_| ProjectionError::Invalid)
}

fn projection_from_snapshot(
    snapshot: &ProjectionSnapshot,
    query: &ProjectionQuery,
) -> Result<Value, ProjectionError> {
    let Some(symbol) = query.symbol.as_deref() else {
        return Ok(snapshot.base.clone());
    };
    let symbol = normalize_symbol_query(symbol)?;
    let mut local = snapshot
        .views
        .get(&symbol)
        .cloned()
        .ok_or(ProjectionError::Unavailable)?;
    let active = active_entry_from_projection(&symbol, &local)?;
    validate_active_view(&local, &active)?;
    merge_global_projection_fields(&mut local, &snapshot.base)?;
    refresh_symbol_authority(&mut local, &snapshot.base, &active, Utc::now())?;
    Ok(local)
}

async fn projection_from_files(
    state: &AppState,
    query: &ProjectionQuery,
) -> Result<Value, ProjectionError> {
    let path = projection_path(state.projection_root.as_ref(), query)?;
    let active_entry = if let Some(symbol) = query.symbol.as_deref() {
        let bytes = tokio::fs::read(state.projection_root.join("active-views.json"))
            .await
            .map_err(|_| ProjectionError::Unavailable)?;
        let manifest: ActiveViewManifest =
            serde_json::from_slice(&bytes).map_err(|_| ProjectionError::Invalid)?;
        if manifest.schema_version != 1 {
            return Err(ProjectionError::Invalid);
        }
        let normalized = symbol.trim().to_ascii_uppercase();
        Some(
            manifest
                .views
                .into_iter()
                .find(|entry| entry.symbol == normalized)
                .ok_or(ProjectionError::Unavailable)?,
        )
    } else {
        None
    };
    let local_bytes = tokio::fs::read(&path)
        .await
        .map_err(|_| ProjectionError::Unavailable)?;
    let mut value: Value =
        serde_json::from_slice(&local_bytes).map_err(|_| ProjectionError::Invalid)?;
    if let Some(active_entry) = active_entry.as_ref() {
        validate_active_view(&value, active_entry)?;
        let base_bytes = tokio::fs::read(state.projection_root.join("replay-view.json"))
            .await
            .map_err(|_| ProjectionError::Unavailable)?;
        let base: Value =
            serde_json::from_slice(&base_bytes).map_err(|_| ProjectionError::Invalid)?;
        merge_global_projection_fields(&mut value, &base)?;
        refresh_symbol_authority(&mut value, &base, active_entry, Utc::now())?;
    }
    Ok(value)
}

fn active_entry_from_projection(
    symbol: &str,
    projection: &Value,
) -> Result<ActiveViewEntry, ProjectionError> {
    let snapshot_id = projection
        .get("snapshotId")
        .and_then(Value::as_str)
        .ok_or(ProjectionError::Invalid)?
        .to_owned();
    let decision_timestamp = projection
        .get("decisionTimestamp")
        .and_then(Value::as_str)
        .and_then(|value| DateTime::parse_from_rfc3339(value).ok())
        .map(|value| value.with_timezone(&Utc))
        .ok_or(ProjectionError::Invalid)?;
    Ok(ActiveViewEntry {
        symbol: symbol.to_owned(),
        snapshot_id,
        decision_timestamp,
    })
}

fn validate_active_view(
    projection: &Value,
    active: &ActiveViewEntry,
) -> Result<(), ProjectionError> {
    let symbol = projection
        .get("symbol")
        .and_then(Value::as_str)
        .ok_or(ProjectionError::Invalid)?;
    let snapshot_id = projection
        .get("snapshotId")
        .and_then(Value::as_str)
        .ok_or(ProjectionError::Invalid)?;
    let decision = projection
        .get("decisionTimestamp")
        .and_then(Value::as_str)
        .and_then(|value| DateTime::parse_from_rfc3339(value).ok())
        .map(|value| value.with_timezone(&Utc))
        .ok_or(ProjectionError::Invalid)?;
    if symbol != active.symbol
        || snapshot_id != active.snapshot_id
        || decision != active.decision_timestamp
    {
        return Err(ProjectionError::Invalid);
    }
    Ok(())
}

fn refresh_symbol_authority(
    projection: &mut Value,
    base: &Value,
    active: &ActiveViewEntry,
    now: DateTime<Utc>,
) -> Result<(), ProjectionError> {
    let age_ms = (now - active.decision_timestamp).num_milliseconds().max(0);
    // One-second buckets keep the freshness honest without turning an otherwise unchanged SSE
    // projection into a four-events-per-second clock stream.
    let freshness_ms = u64::try_from(age_ms / 1_000)
        .unwrap_or(u64::MAX)
        .saturating_mul(1_000);
    let base_connected = base
        .pointer("/operatingContext/connectionState")
        .and_then(Value::as_str)
        == Some("CONNECTED");
    let base_simulation_active = base
        .pointer("/availability/simulation")
        .and_then(Value::as_str)
        == Some("ACTIVE_SIMULATION_EXECUTION");
    let symbol_connected = base_connected && freshness_ms <= 30_000;
    let symbol_simulation_active =
        symbol_connected && freshness_ms <= 5_000 && base_simulation_active;
    let object = projection.as_object_mut().ok_or(ProjectionError::Invalid)?;
    object.insert("freshnessMs".to_owned(), Value::from(freshness_ms));
    let provenance = object
        .get_mut("provenance")
        .and_then(Value::as_object_mut)
        .ok_or(ProjectionError::Invalid)?;
    provenance.insert(
        "dataState".to_owned(),
        Value::String(
            if symbol_connected {
                "HYBRID_READ_ONLY"
            } else {
                "STALE"
            }
            .to_owned(),
        ),
    );
    provenance.insert(
        "label".to_owned(),
        Value::String(
            if symbol_simulation_active {
                "Live tastytrade market data · SIM execution active · broker write locked"
            } else if symbol_connected {
                "Live tastytrade market data · SIM execution paused · broker write locked"
            } else {
                "Symbol projection stale · SIM execution paused · broker write locked"
            }
            .to_owned(),
        ),
    );
    let operating = object
        .get_mut("operatingContext")
        .and_then(Value::as_object_mut)
        .ok_or(ProjectionError::Invalid)?;
    operating.insert(
        "connectionState".to_owned(),
        Value::String(
            if symbol_connected {
                "CONNECTED"
            } else if base_connected {
                "RECONNECTING"
            } else {
                "DISCONNECTED"
            }
            .to_owned(),
        ),
    );
    let availability = object
        .get_mut("availability")
        .and_then(Value::as_object_mut)
        .ok_or(ProjectionError::Invalid)?;
    if !symbol_simulation_active {
        availability.insert(
            "simulation".to_owned(),
            Value::String("SIMULATION_PAUSED_SOURCE_STALE".to_owned()),
        );
    }
    if !symbol_connected {
        availability.insert(
            "options".to_owned(),
            Value::String("NO_FRESH_SCENARIO_EVALUATION".to_owned()),
        );
        availability.insert(
            "spreads".to_owned(),
            Value::String("NO_FRESH_SCENARIO_EVALUATION".to_owned()),
        );
        for key in ["contracts", "spreads", "strategyOpportunities"] {
            object.insert(key.to_owned(), Value::Array(Vec::new()));
        }
        object.remove("forecastCompatibility");
        object.remove("waveTrader");
    }
    Ok(())
}

fn merge_global_projection_fields(local: &mut Value, base: &Value) -> Result<(), ProjectionError> {
    let local = local.as_object_mut().ok_or(ProjectionError::Invalid)?;
    let base = base.as_object().ok_or(ProjectionError::Invalid)?;
    for key in ["movers", "positions", "research"] {
        let value = base.get(key).cloned().ok_or(ProjectionError::Invalid)?;
        local.insert(key.to_owned(), value);
    }
    if let Some(value) = base.get("controlPlane") {
        local.insert("controlPlane".to_owned(), value.clone());
    }
    if let Some(value) = base.get("discoveryUniverse") {
        local.insert("discoveryUniverse".to_owned(), value.clone());
    }
    Ok(())
}

fn projection_path(root: &Path, query: &ProjectionQuery) -> Result<PathBuf, ProjectionError> {
    let Some(symbol) = query.symbol.as_deref() else {
        return Ok(root.join("replay-view.json"));
    };
    let symbol = normalize_symbol_query(symbol)?;
    let candidate = root.join("views").join(format!("{symbol}.json"));
    if !candidate.is_file() {
        return Err(ProjectionError::Unavailable);
    }
    Ok(candidate)
}

fn normalize_symbol_query(symbol: &str) -> Result<String, ProjectionError> {
    let symbol = symbol.trim().to_ascii_uppercase();
    if symbol.is_empty()
        || symbol.len() > 16
        || !symbol
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'/'))
        || symbol.contains('/')
    {
        return Err(ProjectionError::InvalidQuery);
    }
    Ok(symbol)
}

fn validate_query(query: &ProjectionQuery) -> Result<(), ProjectionError> {
    if query
        .market_hours
        .as_deref()
        .is_some_and(|value| !matches!(value, "NORMAL" | "EXTENDED"))
        || query
            .execution_mode
            .as_deref()
            .is_some_and(|value| !matches!(value, "SIM" | "LIVE"))
        || query
            .broker_environment
            .as_deref()
            .is_some_and(|value| !matches!(value, "PROD" | "CERT"))
    {
        return Err(ProjectionError::InvalidQuery);
    }
    Ok(())
}

fn validate_context(value: &Value, query: &ProjectionQuery) -> Result<(), ProjectionError> {
    let context = value
        .get("operatingContext")
        .and_then(Value::as_object)
        .ok_or(ProjectionError::Invalid)?;
    for (requested, key) in [
        (query.market_hours.as_deref(), "marketHours"),
        (query.execution_mode.as_deref(), "executionMode"),
        (query.broker_environment.as_deref(), "brokerEnvironment"),
    ] {
        if requested
            .is_some_and(|requested| context.get(key).and_then(Value::as_str) != Some(requested))
        {
            return Err(ProjectionError::ContextNotActive);
        }
    }
    Ok(())
}

#[derive(Debug)]
enum ProjectionError {
    InvalidQuery,
    ContextNotActive,
    Unavailable,
    Invalid,
}

impl ProjectionError {
    const fn status(&self) -> StatusCode {
        match self {
            Self::InvalidQuery => StatusCode::BAD_REQUEST,
            Self::ContextNotActive => StatusCode::CONFLICT,
            Self::Unavailable => StatusCode::NOT_FOUND,
            Self::Invalid => StatusCode::UNPROCESSABLE_ENTITY,
        }
    }

    const fn public_message(&self) -> &'static str {
        match self {
            Self::InvalidQuery => "invalid projection request",
            Self::ContextNotActive => "requested operating context is not active",
            Self::Unavailable => "authoritative projection is unavailable",
            Self::Invalid => "authoritative projection is invalid",
        }
    }

    fn into_response(self) -> Response {
        (self.status(), self.public_message()).into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn stream_errors_back_off_without_delaying_the_initial_poll() {
        let interval = Duration::from_millis(250);
        assert_eq!(stream_poll_delay(interval, 0), interval);
        assert_eq!(stream_poll_delay(interval, 1), Duration::from_millis(500));
        assert_eq!(stream_poll_delay(interval, 4), Duration::from_secs(4));
        assert_eq!(stream_poll_delay(interval, 20), Duration::from_secs(4));
    }

    #[test]
    fn projection_path_rejects_traversal_and_unknown_symbols() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("views")).unwrap();
        let traversal = ProjectionQuery {
            symbol: Some("../secret".to_owned()),
            ..ProjectionQuery::default()
        };
        assert!(matches!(
            projection_path(root.path(), &traversal),
            Err(ProjectionError::InvalidQuery)
        ));
        let unknown = ProjectionQuery {
            symbol: Some("AMD".to_owned()),
            ..ProjectionQuery::default()
        };
        assert!(matches!(
            projection_path(root.path(), &unknown),
            Err(ProjectionError::Unavailable)
        ));
    }

    #[test]
    fn operator_overlay_commands_require_a_nonempty_object_payload() {
        assert!(operator_command_supported("SET_SIM_OVERLAY"));
        assert!(operator_command_supported("CLEAR_SIM_OVERLAY"));
        assert!(operator_command_supported("RECORD_LESSON"));
        assert!(operator_command_supported("RETRACT_LESSON"));
        assert!(operator_command_supported("SUBMIT_SIM_CANDIDATE"));
        assert!(!operator_command_supported("ARM_LIVE"));
        assert!(overlay_payload_is_object(Some(&serde_json::json!({
            "minimumReturnOnRisk": 0.05
        }))));
        assert!(!overlay_payload_is_object(Some(&serde_json::json!({}))));
        assert!(!overlay_payload_is_object(Some(&serde_json::json!([]))));
        assert!(!overlay_payload_is_object(None));
    }

    #[test]
    fn context_must_be_echo_confirmed_by_projection() {
        let value = serde_json::json!({
            "operatingContext": {
                "marketHours": "NORMAL",
                "executionMode": "SIM",
                "brokerEnvironment": "PROD"
            }
        });
        let matching = ProjectionQuery {
            market_hours: Some("NORMAL".to_owned()),
            execution_mode: Some("SIM".to_owned()),
            broker_environment: Some("PROD".to_owned()),
            ..ProjectionQuery::default()
        };
        assert!(validate_context(&value, &matching).is_ok());
        let rejected = ProjectionQuery {
            execution_mode: Some("LIVE".to_owned()),
            ..matching
        };
        assert!(matches!(
            validate_context(&value, &rejected),
            Err(ProjectionError::ContextNotActive)
        ));
    }

    #[test]
    fn volatility_projection_validates_authority_symbol_and_permission() {
        let report = serde_json::json!({
            "schemaVersion": 1,
            "authority": "REPLAY_SHADOW_SIM_ONLY_NO_BROKER_WRITE_AUTHORITY",
            "surface": {
                "underlying_symbol": "SPY",
                "observed_at": "2026-09-29T15:00:00Z",
                "authority": "HEALTHY_RESEARCH"
            },
            "volatilityState": {
                "underlying_symbol": "SPY",
                "vrp_star": 0.0125
            },
            "variancePermission": {
                "allow_short_variance": true,
                "allow_long_variance": false
            }
        });
        let matching = VolatilityQuery {
            symbol: Some("spy".to_owned()),
        };
        assert!(validate_volatility_report(&report, &matching).is_ok());
        let wrong_symbol = VolatilityQuery {
            symbol: Some("QQQ".to_owned()),
        };
        assert!(matches!(
            validate_volatility_report(&report, &wrong_symbol),
            Err(ProjectionError::Unavailable)
        ));
        let mut wrong_authority = report;
        wrong_authority["authority"] = serde_json::json!("LIVE");
        assert!(matches!(
            validate_volatility_report(&wrong_authority, &matching),
            Err(ProjectionError::Invalid)
        ));
    }

    #[test]
    fn volatility_pipeline_status_cannot_claim_broker_write_authority() {
        let mut status = VolatilityPipelineStatus {
            schema_version: 1,
            status: "WARMING".to_owned(),
            detail: "collecting fixed-contract observations".to_owned(),
            session: "volatility-shadow-test-SPY".to_owned(),
            checked_at: Utc::now(),
            attempts: 3,
            published: 0,
            authority: "REPLAY_SHADOW_SIM_ONLY_NO_BROKER_WRITE_AUTHORITY".to_owned(),
            broker_write_capability: "NONE".to_owned(),
        };
        assert!(validate_volatility_pipeline_status(&status).is_ok());
        status.broker_write_capability = "LIVE".to_owned();
        assert!(matches!(
            validate_volatility_pipeline_status(&status),
            Err(ProjectionError::Invalid)
        ));
    }

    #[test]
    fn symbol_projection_uses_global_collections_from_authoritative_base() {
        let mut local = serde_json::json!({
            "symbol": "AMD",
            "movers": [],
            "positions": [],
            "research": null
        });
        let base = serde_json::json!({
            "symbol": "SPY",
            "movers": [{"symbol":"AMD"}],
            "positions": [{"positionId":"SIM/1"}],
            "research": {"observations": 7}
        });

        merge_global_projection_fields(&mut local, &base).unwrap();

        assert_eq!(local["symbol"], "AMD");
        assert_eq!(local["movers"], base["movers"]);
        assert_eq!(local["positions"], base["positions"]);
        assert_eq!(local["research"], base["research"]);
    }

    #[test]
    fn active_manifest_identity_must_match_the_local_projection() {
        let decision = Utc.with_ymd_and_hms(2026, 9, 18, 15, 0, 0).unwrap();
        let active = ActiveViewEntry {
            symbol: "AMD".to_owned(),
            snapshot_id: "snapshot-current".to_owned(),
            decision_timestamp: decision,
        };
        let current = serde_json::json!({
            "symbol": "AMD",
            "snapshotId": "snapshot-current",
            "decisionTimestamp": decision,
        });
        let stale = serde_json::json!({
            "symbol": "AMD",
            "snapshotId": "snapshot-old",
            "decisionTimestamp": decision,
        });

        assert!(validate_active_view(&current, &active).is_ok());
        assert!(matches!(
            validate_active_view(&stale, &active),
            Err(ProjectionError::Invalid)
        ));
    }

    #[test]
    fn memory_snapshot_is_atomic_and_merges_shared_state() {
        let decision = Utc.with_ymd_and_hms(2026, 9, 18, 15, 0, 0).unwrap();
        let snapshot = ProjectionSnapshot::new(
            9,
            "run-current".to_owned(),
            decision,
            serde_json::json!({
                "symbol":"SPY",
                "movers":[{"symbol":"AMD"}],
                "positions":[{"positionId":"SIM/1"}],
                "research":{"observations":7},
                "operatingContext":{"connectionState":"CONNECTED"},
                "availability":{"simulation":"ACTIVE_SIMULATION_EXECUTION"}
            }),
            std::collections::BTreeMap::from([(
                "AMD".to_owned(),
                serde_json::json!({
                    "symbol":"AMD",
                    "snapshotId":"snapshot-current",
                    "decisionTimestamp":decision,
                    "freshnessMs":0,
                    "provenance":{"dataState":"HYBRID_READ_ONLY","label":"live"},
                    "operatingContext":{"connectionState":"CONNECTED"},
                    "availability":{
                        "simulation":"ACTIVE_SIMULATION_EXECUTION",
                        "options":"SCENARIO_EVALUATED_UNCALIBRATED",
                        "spreads":"SCENARIO_EVALUATED_UNCALIBRATED"
                    },
                    "movers":[],
                    "positions":[],
                    "research":null
                }),
            )]),
        );
        let query = ProjectionQuery {
            symbol: Some("amd".to_owned()),
            ..ProjectionQuery::default()
        };

        let projected = projection_from_snapshot(&snapshot, &query).unwrap();

        assert_eq!(projected["symbol"], "AMD");
        assert_eq!(projected["movers"], snapshot.base["movers"]);
        assert_eq!(projected["positions"], snapshot.base["positions"]);
        assert_eq!(projected["research"], snapshot.base["research"]);
    }

    #[test]
    fn stale_symbol_authority_clears_trade_evidence_and_pauses_simulation() {
        let decision = Utc.with_ymd_and_hms(2026, 9, 18, 15, 0, 0).unwrap();
        let active = ActiveViewEntry {
            symbol: "AMD".to_owned(),
            snapshot_id: "snapshot-current".to_owned(),
            decision_timestamp: decision,
        };
        let mut local = serde_json::json!({
            "freshnessMs": 0,
            "provenance": {"dataState":"HYBRID_READ_ONLY","label":"live"},
            "operatingContext": {"connectionState":"CONNECTED"},
            "availability": {
                "simulation":"ACTIVE_SIMULATION_EXECUTION",
                "options":"SCENARIO_EVALUATED_UNCALIBRATED",
                "spreads":"SCENARIO_EVALUATED_UNCALIBRATED"
            },
            "contracts": [{"candidateId":"old"}],
            "spreads": [{"candidateId":"old"}],
            "strategyOpportunities": [{"opportunityId":"old"}],
            "forecastCompatibility": {"observations":1},
            "waveTrader": {"authority":"SIM_RESEARCH_ONLY_NO_BROKER_WRITE_AUTHORITY"}
        });
        let base = serde_json::json!({
            "operatingContext": {"connectionState":"CONNECTED"},
            "availability": {"simulation":"ACTIVE_SIMULATION_EXECUTION"}
        });

        refresh_symbol_authority(
            &mut local,
            &base,
            &active,
            decision + chrono::Duration::seconds(31),
        )
        .unwrap();

        assert_eq!(local["provenance"]["dataState"], "STALE");
        assert_eq!(
            local["availability"]["simulation"],
            "SIMULATION_PAUSED_SOURCE_STALE"
        );
        assert_eq!(local["contracts"].as_array().unwrap().len(), 0);
        assert!(local.get("forecastCompatibility").is_none());
        assert!(local.get("waveTrader").is_none());
    }
}
