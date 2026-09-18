use anyhow::{Context, Result, bail};
use axum::{
    Json, Router,
    extract::State,
    http::StatusCode,
    routing::{get, post},
};
use chrono::{Duration, Utc};
use clap::{Parser, Subcommand, ValueEnum};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tasty6_core::{LIVE_ARM_CONFIRMATION, LiveArmLease, OperatingMode, PermissionSet};
use tasty6_market::{
    BrokerPositionSnapshot, BrokerReconciliation, TastyBrokerWriteClient, TastyEnvironment,
    load_tasty_credentials,
};
use tasty6_platform::{
    AutomationApproval, BrokerSubmissionReceipt, BrokerWriteAdapter, DryRunResult, GateDecision,
    GatewayHealth, LiveOrderIntent, OperationalApproval, PlatformError, RiskApproval,
    submit_confirmed_live, validate_automation_approval,
};

#[derive(Debug, Parser)]
#[command(
    name = "tasty6-live-gateway",
    about = "Isolated, ARM-protected live gateway"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Exercise the complete gateway chain against a non-routing broker double.
    VerifySafety {
        input: PathBuf,
        #[arg(long)]
        output: PathBuf,
        #[arg(long)]
        confirmation: String,
    },
    /// Submit one fully authorized order through the isolated broker-write adapter.
    SubmitBroker {
        input: PathBuf,
        #[arg(long)]
        output: PathBuf,
        #[arg(long)]
        audit_log: PathBuf,
        #[arg(long, value_enum)]
        environment: EnvironmentArgument,
        #[arg(long)]
        confirmation: String,
        #[arg(long)]
        final_order_fingerprint: String,
        #[arg(long)]
        final_ticket_confirmed: bool,
        #[arg(long)]
        enable_broker_write: bool,
        /// Additional exact phrase required in production; ignored in certification.
        #[arg(long)]
        production_approval: Option<String>,
    },
    /// Capture read-only broker truth hashes for a later exact startup reconciliation.
    ReconcileBroker {
        #[arg(long)]
        output: PathBuf,
        #[arg(long, value_enum)]
        environment: EnvironmentArgument,
    },
    /// Attach reconciled, read-only broker positions to an existing recorded-market projection.
    ProjectLivePositions {
        base_projection: PathBuf,
        #[arg(long)]
        output: PathBuf,
        #[arg(long, value_enum)]
        environment: EnvironmentArgument,
    },
    /// Validate Build 16 rollout evidence. This never enables automation by itself.
    AutomationCheck {
        input: PathBuf,
        #[arg(long)]
        output: PathBuf,
    },
    /// Serve the memory-only ARM API consumed by the operating UI.
    ServeArm {
        context: PathBuf,
        #[arg(long, default_value = "127.0.0.1:4174")]
        bind: String,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, ValueEnum)]
enum EnvironmentArgument {
    Cert,
    Prod,
}

#[derive(Deserialize, Serialize)]
struct GatewayRequest {
    order: LiveOrderIntent,
    health: GatewayHealth,
    gate: GateDecision,
    operational_approval: OperationalApproval,
    risk: RiskApproval,
    expected_reconciliation: BrokerReconciliation,
    final_ticket_confirmed: bool,
    submission_attempt_id: String,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ArmContext {
    session_id: tasty6_core::SessionId,
    snapshot_id: String,
    prediction_id: String,
    gate_decision_id: tasty6_core::GateDecisionId,
    order_fingerprint: String,
    gateway_ready: bool,
    maximum_ttl_seconds: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ArmRequest {
    typed_confirmation: String,
    snapshot_id: String,
    prediction_id: String,
    gate_decision_id: tasty6_core::GateDecisionId,
    order_fingerprint: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DisarmRequest {
    lease_id: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ArmResponse {
    lease_id: String,
    expires_at: chrono::DateTime<Utc>,
}

#[derive(Clone)]
struct ArmState {
    context: ArmContext,
    leases: Arc<Mutex<BTreeMap<String, LiveArmLease>>>,
}

#[derive(Serialize)]
struct SafetyReport {
    schema_version: u16,
    status: &'static str,
    routed_to_broker: bool,
    safety_chain_completed: bool,
    result: tasty6_platform::LiveSubmissionResult,
}

#[derive(Serialize)]
struct BrokerSubmissionReport {
    schema_version: u16,
    status: &'static str,
    environment: &'static str,
    reconciliation_healthy: bool,
    result: tasty6_platform::LiveSubmissionResult,
    simulated_twin_created_from_pre_live_state: bool,
}

struct NonRoutingBroker {
    submissions: u32,
}

impl BrokerWriteAdapter for NonRoutingBroker {
    fn dry_run(&mut self, order: &LiveOrderIntent) -> Result<DryRunResult, PlatformError> {
        Ok(DryRunResult {
            accepted: true,
            exact_order_fingerprint: order.fingerprint()?,
            reason: Some("NON_ROUTING_SAFETY_VERIFICATION".to_owned()),
        })
    }

    fn submit(
        &mut self,
        _order: &LiveOrderIntent,
        submission_attempt_id: &str,
    ) -> Result<BrokerSubmissionReceipt, PlatformError> {
        self.submissions = self.submissions.saturating_add(1);
        Ok(BrokerSubmissionReceipt {
            broker_order_id: format!("NON_ROUTING/{submission_attempt_id}"),
            accepted_at: Utc::now(),
        })
    }
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Command::VerifySafety {
            input,
            output,
            confirmation,
        } => verify_safety(&input, &output, &confirmation),
        Command::SubmitBroker {
            input,
            output,
            audit_log,
            environment,
            confirmation,
            final_order_fingerprint,
            final_ticket_confirmed,
            enable_broker_write,
            production_approval,
        } => submit_broker(
            &input,
            &output,
            &audit_log,
            environment,
            &confirmation,
            &final_order_fingerprint,
            final_ticket_confirmed,
            enable_broker_write,
            production_approval.as_deref(),
        ),
        Command::ReconcileBroker {
            output,
            environment,
        } => reconcile_broker(&output, environment),
        Command::ProjectLivePositions {
            base_projection,
            output,
            environment,
        } => project_live_positions(&base_projection, &output, environment),
        Command::AutomationCheck { input, output } => automation_check(&input, &output),
        Command::ServeArm { context, bind } => serve_arm(&context, &bind),
    }
}

fn project_live_positions(
    base_projection: &Path,
    output: &Path,
    environment: EnvironmentArgument,
) -> Result<()> {
    if output.exists() {
        bail!("refusing to overwrite live-position projection")
    }
    let mut projection: serde_json::Value = serde_json::from_slice(&fs::read(base_projection)?)?;
    if projection.pointer("/liveControl/brokerWriteCapability")
        != Some(&serde_json::Value::String("NONE".to_owned()))
    {
        bail!("base projection must have broker-write capability NONE")
    }
    let broker_environment = match environment {
        EnvironmentArgument::Cert => TastyEnvironment::Certification,
        EnvironmentArgument::Prod => TastyEnvironment::Production,
    };
    let measured_from = std::time::Instant::now();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let credentials = runtime.block_on(load_tasty_credentials(broker_environment))?;
    drop(runtime);
    let broker = TastyBrokerWriteClient::authenticate(broker_environment, &credentials)?;
    let reconciliation = broker.reconcile()?;
    let positions = broker.positions()?;
    if !reconciliation.healthy()
        || reconciliation.position_count != u64::try_from(positions.len()).unwrap_or(u64::MAX)
    {
        bail!("broker position population changed during reconciliation")
    }
    let measured_at = Utc::now();
    let latency_ms = measured_from.elapsed().as_secs_f64() * 1_000.0;
    let published = positions
        .iter()
        .map(|position| broker_position_projection(position, measured_at))
        .collect::<Result<Vec<_>>>()?;
    let projection_positions = projection
        .get_mut("positions")
        .and_then(serde_json::Value::as_array_mut)
        .context("base projection positions contract missing")?;
    projection_positions.retain(|position| {
        position.get("source").and_then(serde_json::Value::as_str) != Some("LIVE")
    });
    projection_positions.extend(published);
    projection["provenance"]["dataState"] = serde_json::json!("HYBRID_READ_ONLY");
    projection["provenance"]["label"] =
        serde_json::json!("RECORDED MARKET + RECONCILED LIVE BROKER ACCOUNT · READ ONLY");
    projection["provenance"]["generatedAt"] = serde_json::json!(measured_at);
    projection["availability"]["positions"] =
        serde_json::json!(format!("RECONCILED_LIVE_UNMANAGED_{}", positions.len()));
    projection["operatingContext"]["executionMode"] = serde_json::json!("SIM");
    projection["operatingContext"]["brokerEnvironment"] = serde_json::json!(match environment {
        EnvironmentArgument::Cert => "CERT",
        EnvironmentArgument::Prod => "PROD",
    });
    projection["operatingContext"]["connectionState"] = serde_json::json!("CONNECTED");
    projection["operatingContext"]["latencyMs"] = serde_json::json!(latency_ms);
    projection["operatingContext"]["latencySource"] = serde_json::json!("BROKER_ROUND_TRIP");
    projection["operatingContext"]["measuredAt"] = serde_json::json!(measured_at);
    atomic_write(output, &serde_json::to_vec_pretty(&projection)?)?;
    println!("PASS: reconciled broker positions projected without order capability");
    println!("LIVE_POSITIONS {}", positions.len());
    println!("BROKER_WRITE false");
    Ok(())
}

fn broker_position_projection(
    position: &BrokerPositionSnapshot,
    measured_at: chrono::DateTime<Utc>,
) -> Result<serde_json::Value> {
    if position.quantity == 0.0
        || !position.quantity.is_finite()
        || position.multiplier <= 0.0
        || !position.multiplier.is_finite()
        || position.average_open_price < 0.0
        || !position.average_open_price.is_finite()
    {
        bail!("broker position failed numeric safety validation")
    }
    let short = position.quantity_direction.eq_ignore_ascii_case("short");
    let long = position.quantity_direction.eq_ignore_ascii_case("long");
    if !short && !long {
        bail!("broker position direction is unsupported")
    }
    let signed_quantity = if short {
        -position.quantity.abs()
    } else {
        position.quantity.abs()
    };
    let units = position.quantity.abs() * position.multiplier;
    let entry_value = position.average_open_price * units;
    let mark_value = position.mark_price.map(|mark| mark * units);
    let unrealized_pnl = mark_value.map(|mark| {
        if short {
            entry_value - mark
        } else {
            mark - entry_value
        }
    });
    let identity = format!(
        "{}/{}/{}/{}/{}",
        position.instrument_type,
        position.symbol,
        position.quantity_direction,
        position.opened_at,
        position.quantity
    );
    let position_id = format!("broker/{:x}", Sha256::digest(identity.as_bytes()));
    let freshness_ms = measured_at
        .signed_duration_since(position.updated_at)
        .num_milliseconds()
        .max(0);
    Ok(serde_json::json!({
        "positionId": position_id,
        "source": "LIVE",
        "symbol": position.symbol,
        "structure": format!("BROKER {} · POLICY UNASSIGNED", position.instrument_type),
        "quantity": signed_quantity,
        "openedAt": position.opened_at,
        "entryValue": entry_value,
        "markValue": mark_value,
        "unrealizedPnl": unrealized_pnl,
        "maxLoss": null,
        "targetValue": null,
        "stopValue": null,
        "exitDeadline": null,
        "freshnessMs": u64::try_from(freshness_ms).unwrap_or(u64::MAX),
        "status": "OPEN_UNMANAGED",
        "managerAction": "MANAGEMENT_BLOCKED",
        "exitTrigger": null,
        "executionInstruction": "ASSIGN_LINEAGE_AND_EXIT_POLICY_BEFORE_MANAGEMENT",
        "returnOnRisk": null,
        "policyVersion": "UNASSIGNED_EXTERNAL_POSITION",
        "decisionAt": measured_at,
        "reasonCodes": ["UNMANAGED_EXTERNAL_POSITION", "NO_TASTY6_LINEAGE", "NO_EXIT_POLICY"],
        "predictionId": "BROKER_EXTERNAL_UNATTRIBUTED",
        "candidateId": "BROKER_EXTERNAL_UNATTRIBUTED"
    }))
}

fn reconcile_broker(output: &Path, environment: EnvironmentArgument) -> Result<()> {
    if output.exists() {
        bail!("refusing to overwrite broker reconciliation evidence")
    }
    let broker_environment = match environment {
        EnvironmentArgument::Cert => TastyEnvironment::Certification,
        EnvironmentArgument::Prod => TastyEnvironment::Production,
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let credentials = runtime.block_on(load_tasty_credentials(broker_environment))?;
    drop(runtime);
    let broker = TastyBrokerWriteClient::authenticate(broker_environment, &credentials)?;
    let reconciliation = broker.reconcile()?;
    if !reconciliation.healthy() {
        bail!("broker reconciliation did not establish complete account truth")
    }
    atomic_write(output, &serde_json::to_vec_pretty(&reconciliation)?)?;
    println!("PASS: read-only broker reconciliation evidence captured");
    println!("BROKER_WRITE false");
    Ok(())
}

fn serve_arm(context_path: &Path, bind: &str) -> Result<()> {
    let context: ArmContext = serde_json::from_slice(&fs::read(context_path)?)?;
    if !context.gateway_ready
        || context.maximum_ttl_seconds <= 0
        || context.maximum_ttl_seconds > tasty6_core::MAX_LIVE_ARM_TTL_SECONDS
        || context.order_fingerprint.len() != 64
        || !context
            .order_fingerprint
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit())
    {
        bail!("ARM server context is not safe to activate")
    }
    let state = ArmState {
        context,
        leases: Arc::new(Mutex::new(BTreeMap::new())),
    };
    let app = Router::new()
        .route("/api/health", get(arm_health))
        .route("/api/live/arm", post(issue_arm).delete(revoke_arm))
        .with_state(state);
    let address: std::net::SocketAddr = bind.parse().context("invalid ARM bind address")?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    println!("ARM API listening on http://{address}");
    println!("BROKER SUBMISSION ENDPOINT DISABLED");
    runtime.block_on(async move {
        let listener = tokio::net::TcpListener::bind(address).await?;
        axum::serve(listener, app).await
    })?;
    Ok(())
}

async fn arm_health(State(state): State<ArmState>) -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "status": if state.context.gateway_ready { "READY" } else { "LOCKED" },
        "brokerSubmissionEndpoint": false,
        "armTtlSeconds": state.context.maximum_ttl_seconds,
    }))
}

async fn issue_arm(
    State(state): State<ArmState>,
    Json(request): Json<ArmRequest>,
) -> Result<(StatusCode, Json<ArmResponse>), (StatusCode, Json<serde_json::Value>)> {
    if !state.context.gateway_ready
        || request.snapshot_id != state.context.snapshot_id
        || request.prediction_id != state.context.prediction_id
        || request.gate_decision_id != state.context.gate_decision_id
        || request.order_fingerprint != state.context.order_fingerprint
    {
        return Err(api_error(StatusCode::CONFLICT, "ARM_INTENT_MISMATCH"));
    }
    let now = Utc::now();
    let lease = LiveArmLease::issue(
        &request.typed_confirmation,
        state.context.session_id,
        state.context.gate_decision_id,
        &state.context.order_fingerprint,
        now,
        Duration::seconds(state.context.maximum_ttl_seconds),
    )
    .map_err(|_| api_error(StatusCode::FORBIDDEN, "ARM_CONFIRMATION_REJECTED"))?;
    let response = ArmResponse {
        lease_id: lease.lease_id.to_string(),
        expires_at: lease.expires_at,
    };
    let mut leases = state
        .leases
        .lock()
        .map_err(|_| api_error(StatusCode::SERVICE_UNAVAILABLE, "ARM_STATE_UNAVAILABLE"))?;
    leases.retain(|_, existing| existing.is_active(now));
    if leases.len() >= 1_024 {
        return Err(api_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "ARM_CAPACITY_EXHAUSTED",
        ));
    }
    leases.insert(response.lease_id.clone(), lease);
    Ok((StatusCode::CREATED, Json(response)))
}

async fn revoke_arm(
    State(state): State<ArmState>,
    Json(request): Json<DisarmRequest>,
) -> Result<StatusCode, (StatusCode, Json<serde_json::Value>)> {
    let mut leases = state
        .leases
        .lock()
        .map_err(|_| api_error(StatusCode::SERVICE_UNAVAILABLE, "ARM_STATE_UNAVAILABLE"))?;
    let lease = leases
        .get_mut(&request.lease_id)
        .ok_or_else(|| api_error(StatusCode::NOT_FOUND, "ARM_LEASE_NOT_FOUND"))?;
    lease.revoke(Utc::now());
    Ok(StatusCode::NO_CONTENT)
}

fn api_error(status: StatusCode, code: &str) -> (StatusCode, Json<serde_json::Value>) {
    (status, Json(serde_json::json!({"error": code})))
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn submit_broker(
    input: &Path,
    output: &Path,
    audit_log: &Path,
    environment: EnvironmentArgument,
    confirmation: &str,
    final_order_fingerprint: &str,
    final_ticket_confirmed: bool,
    enable_broker_write: bool,
    production_approval: Option<&str>,
) -> Result<()> {
    if output.exists() {
        bail!("refusing to overwrite broker submission report")
    }
    if !enable_broker_write {
        bail!("broker write remains disabled without --enable-broker-write")
    }
    if confirmation != LIVE_ARM_CONFIRMATION {
        bail!("live ARM confirmation mismatch")
    }
    if !final_ticket_confirmed {
        bail!("final ticket confirmation is required")
    }
    if environment == EnvironmentArgument::Prod && production_approval != Some("PRODUCTION CAPITAL")
    {
        bail!("production requires the exact additional approval phrase")
    }
    let permissions = PermissionSet::baseline(OperatingMode::LiveConfirmed);
    permissions.validate()?;
    let mut request: GatewayRequest = serde_json::from_slice(&fs::read(input)?)?;
    let fingerprint = request.order.fingerprint()?;
    request.order.validate()?;
    if final_order_fingerprint != fingerprint {
        bail!("final order fingerprint does not match the exact submitted ticket")
    }
    if request.submission_attempt_id
        != request
            .order
            .order_body
            .get("external-identifier")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
    {
        bail!("external-identifier must exactly match the unique submission attempt ID")
    }
    append_audit(
        audit_log,
        &serde_json::json!({
            "eventType": "LIVE_SUBMISSION_INTENT_READY",
            "occurredAt": Utc::now(),
            "sessionId": request.order.session_id,
            "gateDecisionId": request.order.gate_decision_id,
            "submissionAttemptId": request.submission_attempt_id,
            "orderFingerprint": fingerprint,
            "environment": format!("{environment:?}").to_ascii_uppercase(),
        }),
    )?;
    let broker_environment = match environment {
        EnvironmentArgument::Cert => TastyEnvironment::Certification,
        EnvironmentArgument::Prod => TastyEnvironment::Production,
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let credentials = runtime.block_on(load_tasty_credentials(broker_environment))?;
    drop(runtime);
    let mut broker = TastyBrokerWriteClient::authenticate(broker_environment, &credentials)?;
    let reconciliation = broker.reconcile()?;
    let expected_age = Utc::now()
        .signed_duration_since(request.expected_reconciliation.captured_at)
        .num_seconds();
    if !reconciliation.healthy()
        || !(0..=30).contains(&expected_age)
        || !reconciliation.same_account_state(&request.expected_reconciliation)
    {
        bail!("broker reconciliation did not exactly match fresh expected account truth")
    }
    let now = Utc::now();
    let simulated_twin =
        request
            .order
            .simulated_twin_seed(&request.submission_attempt_id, &fingerprint, now);
    append_audit(
        audit_log,
        &serde_json::json!({
            "eventType": "SIMULATED_TWIN_SEEDED_PRE_LIVE",
            "occurredAt": now,
            "submissionAttemptId": request.submission_attempt_id,
            "simulatedTwin": simulated_twin,
        }),
    )?;
    request.health.reconciled = true;
    request.health.broker_connected = true;
    request.health.reconciliation_deadline = now + Duration::seconds(30);
    let mut lease = LiveArmLease::issue(
        confirmation,
        request.order.session_id,
        request.order.gate_decision_id,
        &fingerprint,
        now,
        Duration::seconds(120),
    )?;
    let result = submit_confirmed_live(
        &mut broker,
        &request.order,
        &request.health,
        &request.gate,
        &mut lease,
        &request.operational_approval,
        &request.risk,
        true,
        now,
        &request.submission_attempt_id,
    );
    let result = match result {
        Ok(result) => result,
        Err(error) => {
            append_audit(
                audit_log,
                &serde_json::json!({
                    "eventType": "LIVE_SUBMISSION_FAILED_OR_UNCERTAIN",
                    "occurredAt": Utc::now(),
                    "submissionAttemptId": request.submission_attempt_id,
                    "orderFingerprint": fingerprint,
                    "reason": error.to_string(),
                    "retryAllowed": false,
                    "requiredAction": "RECONCILE_BY_EXTERNAL_IDENTIFIER",
                }),
            )?;
            return Err(error.into());
        }
    };
    append_audit(
        audit_log,
        &serde_json::json!({
            "eventType": "LIVE_SUBMISSION_ACCEPTED",
            "occurredAt": result.receipt.accepted_at,
            "liveOrderId": result.live_order_id,
            "brokerOrderId": result.receipt.broker_order_id,
            "submissionAttemptId": result.submission_attempt_id,
            "simulatedTwinId": result.simulated_twin_id,
        }),
    )?;
    let report = BrokerSubmissionReport {
        schema_version: 1,
        status: "BUILD_14_BROKER_SUBMISSION_ACCEPTED",
        environment: match environment {
            EnvironmentArgument::Cert => "CERTIFICATION",
            EnvironmentArgument::Prod => "PRODUCTION",
        },
        reconciliation_healthy: true,
        result,
        simulated_twin_created_from_pre_live_state: true,
    };
    atomic_write(output, &serde_json::to_vec_pretty(&report)?)?;
    println!("PASS: one ARM-bound broker submission was accepted");
    println!("ENVIRONMENT {}", report.environment);
    Ok(())
}

fn append_audit(path: &Path, value: &serde_json::Value) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    file.write_all(&serde_json::to_vec(value)?)?;
    file.write_all(b"\n")?;
    file.sync_data()?;
    Ok(())
}

fn verify_safety(input: &Path, output: &Path, confirmation: &str) -> Result<()> {
    if output.exists() {
        bail!("refusing to overwrite gateway safety report")
    }
    let permissions = PermissionSet::baseline(OperatingMode::LiveConfirmed);
    permissions.validate()?;
    let request: GatewayRequest = serde_json::from_slice(&fs::read(input)?)?;
    request.order.validate()?;
    let fingerprint = request.order.fingerprint()?;
    let now = Utc::now();
    let mut lease = LiveArmLease::issue(
        confirmation,
        request.order.session_id,
        request.order.gate_decision_id,
        &fingerprint,
        now,
        Duration::seconds(120),
    )?;
    let mut broker = NonRoutingBroker { submissions: 0 };
    let result = submit_confirmed_live(
        &mut broker,
        &request.order,
        &request.health,
        &request.gate,
        &mut lease,
        &request.operational_approval,
        &request.risk,
        request.final_ticket_confirmed,
        now,
        &request.submission_attempt_id,
    )?;
    let report = SafetyReport {
        schema_version: 1,
        status: "BUILD_14_NON_ROUTING_SAFETY_CHAIN_COMPLETE",
        routed_to_broker: false,
        safety_chain_completed: broker.submissions == 1,
        result,
    };
    atomic_write(output, &serde_json::to_vec_pretty(&report)?)?;
    println!("PASS: isolated live-gateway safety chain completed without routing an order");
    println!("CONFIRMATION_REQUIRED {LIVE_ARM_CONFIRMATION}");
    println!("ROUTED_TO_BROKER false");
    Ok(())
}

fn automation_check(input: &Path, output: &Path) -> Result<()> {
    if output.exists() {
        bail!("refusing to overwrite automation approval report")
    }
    let approval: AutomationApproval = serde_json::from_slice(&fs::read(input)?)?;
    validate_automation_approval(&approval)?;
    atomic_write(output, &serde_json::to_vec_pretty(&approval)?)?;
    println!("PASS: Build 16 automation preconditions validated");
    println!("AUTOMATION_ENABLED false");
    Ok(())
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().context("output path has no parent")?;
    fs::create_dir_all(parent)?;
    let partial = path.with_extension("partial");
    fs::write(&partial, bytes)?;
    fs::rename(partial, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> ArmState {
        ArmState {
            context: ArmContext {
                session_id: tasty6_core::SessionId::derived("arm-api-session"),
                snapshot_id: "snapshot-1".to_owned(),
                prediction_id: "prediction-1".to_owned(),
                gate_decision_id: tasty6_core::GateDecisionId::derived("arm-api-gate"),
                order_fingerprint: "a".repeat(64),
                gateway_ready: true,
                maximum_ttl_seconds: 120,
            },
            leases: Arc::new(Mutex::new(BTreeMap::new())),
        }
    }

    fn request(state: &ArmState, confirmation: &str) -> ArmRequest {
        ArmRequest {
            typed_confirmation: confirmation.to_owned(),
            snapshot_id: state.context.snapshot_id.clone(),
            prediction_id: state.context.prediction_id.clone(),
            gate_decision_id: state.context.gate_decision_id,
            order_fingerprint: state.context.order_fingerprint.clone(),
        }
    }

    #[tokio::test]
    async fn arm_api_requires_exact_phrase_and_revokes_the_issued_lease() {
        let state = state();
        let rejected = issue_arm(State(state.clone()), Json(request(&state, "trade-"))).await;
        assert_eq!(rejected.unwrap_err().0, StatusCode::FORBIDDEN);

        let (_, Json(response)) = issue_arm(
            State(state.clone()),
            Json(request(&state, LIVE_ARM_CONFIRMATION)),
        )
        .await
        .unwrap();
        assert!(
            state
                .leases
                .lock()
                .unwrap()
                .contains_key(&response.lease_id)
        );
        let status = revoke_arm(
            State(state.clone()),
            Json(DisarmRequest {
                lease_id: response.lease_id.clone(),
            }),
        )
        .await
        .unwrap();
        assert_eq!(status, StatusCode::NO_CONTENT);
        assert!(!state.leases.lock().unwrap()[&response.lease_id].is_active(Utc::now()));
    }

    #[tokio::test]
    async fn arm_api_rejects_any_changed_order_intent() {
        let state = state();
        let mut changed = request(&state, LIVE_ARM_CONFIRMATION);
        changed.snapshot_id = "different-snapshot".to_owned();
        let rejected = issue_arm(State(state), Json(changed)).await;
        assert_eq!(rejected.unwrap_err().0, StatusCode::CONFLICT);
    }

    #[test]
    fn non_routing_gateway_exercises_the_complete_safety_chain() {
        let now = Utc::now();
        let session_id = tasty6_core::SessionId::derived("gateway-safety-session");
        let gate_decision_id = tasty6_core::GateDecisionId::derived("gateway-safety-gate");
        let order = LiveOrderIntent {
            session_id,
            gate_decision_id,
            candidate_id: "candidate-1".to_owned(),
            prediction_id: "prediction-1".to_owned(),
            pre_live_snapshot_id: "snapshot-1".to_owned(),
            account_hash: "account-hash".to_owned(),
            symbol: "SPY".to_owned(),
            order_body: serde_json::json!({
                "defined-risk": true,
                "external-identifier": "attempt-1",
                "quantity": 1
            }),
            defined_risk: true,
            quantity: 1,
            maximum_authorized_quantity: 1,
            maximum_loss_micros: 100_000_000,
            exit_policy_version: "exit-v1".to_owned(),
            exit_owner: "TASTY6_LIVE_GATEWAY".to_owned(),
            protective_order_policy_version: "protect-v1".to_owned(),
            signal_expires_at: now + Duration::minutes(5),
        };
        let fingerprint = order.fingerprint().unwrap();
        let request = GatewayRequest {
            order,
            health: GatewayHealth {
                reconciled: true,
                reconciliation_deadline: now + Duration::minutes(5),
                broker_connected: true,
                market_data_fresh: true,
                risk_state_healthy: true,
                kill_switch: tasty6_platform::KillSwitchMode::Inactive,
            },
            gate: GateDecision {
                gate_decision_id,
                disposition: tasty6_core::GateDisposition::Promoted,
                setup_id: tasty6_core::ValidatedSetupId::derived("setup-1"),
                setup_version: 1,
                candidate_id: "candidate-1".to_owned(),
                prediction_id: "prediction-1".to_owned(),
                evaluated_at: now,
                reason_codes: Vec::new(),
            },
            operational_approval: OperationalApproval {
                approval_id: "go-no-go-1".to_owned(),
                approved: true,
                exact_order_fingerprint: fingerprint.clone(),
                approved_at: now,
                expires_at: now + Duration::minutes(2),
                approval_provenance: "test-operator".to_owned(),
            },
            risk: RiskApproval {
                approved: true,
                exact_order_fingerprint: fingerprint,
                reason: None,
            },
            expected_reconciliation: BrokerReconciliation {
                open_orders_known: true,
                positions_known: true,
                balances_known: true,
                open_orders_sha256: "a".repeat(64),
                positions_sha256: "b".repeat(64),
                balances_sha256: "c".repeat(64),
                live_order_count: 0,
                position_count: 0,
                captured_at: now,
            },
            final_ticket_confirmed: true,
            submission_attempt_id: "attempt-1".to_owned(),
        };
        let temporary = tempfile::tempdir().unwrap();
        let input = temporary.path().join("request.json");
        let output = temporary.path().join("report.json");
        fs::write(&input, serde_json::to_vec(&request).unwrap()).unwrap();

        assert!(verify_safety(&input, &output, "trade-").is_err());
        assert!(!output.exists());
        verify_safety(&input, &output, LIVE_ARM_CONFIRMATION).unwrap();
        let report: serde_json::Value = serde_json::from_slice(&fs::read(output).unwrap()).unwrap();
        assert_eq!(report["routed_to_broker"], false);
        assert_eq!(report["safety_chain_completed"], true);
        assert_eq!(
            report["result"]["simulated_twin"]["seeded_from_actual_live_fill"],
            false
        );
    }
}
