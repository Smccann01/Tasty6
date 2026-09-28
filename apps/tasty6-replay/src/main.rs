use anyhow::{Context, Result, bail};
use chrono::Utc;
use clap::{Args, Parser, Subcommand, ValueEnum};
use journal::{JournalReader, JournalRecord, JournalWriter, SegmentManifest};
use std::env;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::thread;
use tasty6_core::{
    CURRENT_SCHEMA_VERSION, ConfigHash, DerivedOrigin, EventEnvelope, EventId, OperatingMode,
    Origin, SystemConfig, canonical_json, hash_config,
};
use tasty6_replay::{
    DelayFault, FaultPlan, GoldenReplayReport, JournalNormalizedSource, JournalRawSource,
    MarketSnapshot, NormalizedReplayOptions, NormalizedReplayReport, RawReplayOptions,
    ReorderFault, ReplayError, ReplayOutput, ReplaySpeed, ReplayUiProjectionBuilder,
    SnapshotBuilder, is_downstream_event, normalized_config_hash, replay_normalized_streaming,
    replay_raw_streaming, replay_raw_with_delivery, restore_snapshot, restore_snapshot_fast,
    snapshot_evidence,
};

const BUILTIN_MOVER_UNIVERSE: &str = include_str!("../../../config/mover-universe.txt");

#[derive(Parser, Debug)]
#[command(name = "tasty6-replay")]
#[command(about = "Deterministic Tasty 6 market replay; contains no broker capability")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Rebuild canonical events and snapshots from raw broker records.
    Raw(RawArguments),
    /// Build snapshots directly from canonical normalized events.
    Normalized(NormalizedArguments),
    /// Compare lineage-neutral downstream snapshots from two replay output directories.
    Compare(CompareArguments),
    /// Export a replay-only, read-only browser projection from replay journals.
    ProjectUi(ProjectUiArguments),
}

#[derive(Args, Debug)]
struct CompareArguments {
    left: PathBuf,
    right: PathBuf,
}

#[derive(Args, Debug)]
struct ProjectUiArguments {
    replay_dir: PathBuf,
    #[arg(long, default_value = "SPY")]
    symbol: String,
    #[arg(long)]
    output: PathBuf,
    /// Optional Build 3 mover observation journal.
    #[arg(long)]
    movers_journal: Option<PathBuf>,
    /// Optional immutable Build 4 observation/prediction journal.
    #[arg(long)]
    predictions_journal: Option<PathBuf>,
    #[arg(long, default_value = "FIXED_LOGISTIC_DIRECTION_V1")]
    prediction_model_version: String,
    #[arg(long, default_value_t = 300)]
    prediction_horizon_seconds: u32,
    /// Optional authoritative Build 6 `contracts[]` projection.
    #[arg(long)]
    contracts_json: Option<PathBuf>,
    /// Optional authoritative Build 6 `spreads[]` projection.
    #[arg(long)]
    spreads_json: Option<PathBuf>,
    /// Optional Build 6 option-model report used only to publish its explicit authority state.
    #[arg(long)]
    option_model_report: Option<PathBuf>,
    /// Optional immutable Build 8 position-update journal.
    #[arg(long)]
    positions_journal: Option<PathBuf>,
    /// Optional reproducible Build 10 research report, attached only to the primary projection.
    #[arg(long)]
    research_report: Option<PathBuf>,
    /// Optional daily tracking-roster projection; symbols are exported in the same replay pass.
    #[arg(long)]
    tracking_roster: Option<PathBuf>,
    /// Output directory for roster symbol projections. Requires `--tracking-roster`.
    #[arg(long)]
    views_dir: Option<PathBuf>,
}

#[derive(Args, Debug)]
struct RawArguments {
    /// Build 1 raw journal segment.
    source: PathBuf,
    #[arg(long)]
    output_dir: PathBuf,
    #[arg(long, default_value = "SPY")]
    symbol: String,
    #[arg(long, default_value_t = 12)]
    max_contracts: usize,
    #[arg(long, value_delimiter = ',')]
    mover_symbols: Option<Vec<String>>,
    #[arg(long, value_enum, default_value_t = SpeedArgument::Max)]
    speed: SpeedArgument,
    #[arg(long)]
    duplicate_event: Option<u64>,
    #[arg(long)]
    drop_event: Option<u64>,
    /// Transport sequence and delay milliseconds, e.g. 200:750.
    #[arg(long, value_parser = parse_delay)]
    delay_event: Option<DelayFault>,
    /// Two transport sequences to swap, e.g. 200:201.
    #[arg(long, value_parser = parse_reorder)]
    reorder_events: Option<ReorderFault>,
    #[arg(long)]
    disconnect: Option<u64>,
    #[arg(long)]
    corrupt_segment: bool,
    #[arg(long)]
    restart_at: Option<u64>,
}

#[derive(Args, Debug)]
struct NormalizedArguments {
    /// Build 1 normalized canonical journal segment.
    source: PathBuf,
    #[arg(long)]
    output_dir: PathBuf,
    #[arg(long, value_enum, default_value_t = SpeedArgument::Max)]
    speed: SpeedArgument,
    /// Raw replay report whose downstream snapshot hash must match.
    #[arg(long)]
    raw_report: Option<PathBuf>,
}

const MAX_POSITION_MARK_HISTORY: usize = 120;
const POSITION_MARK_BUCKET_SECONDS: i64 = 5;

struct PositionProjectionAccumulator {
    latest: tasty6_positions::PositionUpdate,
    marks: std::collections::VecDeque<tasty6_replay::UiPositionMark>,
    last_bucket: i64,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum SpeedArgument {
    One,
    Five,
    Ten,
    Fifty,
    Max,
    Step,
}

impl From<SpeedArgument> for ReplaySpeed {
    fn from(value: SpeedArgument) -> Self {
        match value {
            SpeedArgument::One => Self::One,
            SpeedArgument::Five => Self::Five,
            SpeedArgument::Ten => Self::Ten,
            SpeedArgument::Fifty => Self::Fifty,
            SpeedArgument::Max => Self::Max,
            SpeedArgument::Step => Self::Step,
        }
    }
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Command::Raw(arguments) => run_raw(&arguments),
        Command::Normalized(arguments) => run_normalized(&arguments),
        Command::Compare(arguments) => compare_outputs(&arguments),
        Command::ProjectUi(arguments) => project_ui(&arguments),
    }
}

#[allow(clippy::too_many_lines)]
fn project_ui(arguments: &ProjectUiArguments) -> Result<()> {
    let mut events = JournalReader::open_streaming(arguments.replay_dir.join("canonical.t6j"))?;
    let mut snapshots = JournalReader::open_streaming(arguments.replay_dir.join("snapshots.t6j"))?;
    let projection_symbols = projection_symbols(arguments)?;
    let mut builders = projection_symbols
        .iter()
        .map(|symbol| {
            ReplayUiProjectionBuilder::new(symbol).with_prediction_selection(
                &arguments.prediction_model_version,
                arguments.prediction_horizon_seconds,
            )
        })
        .collect::<Vec<_>>();
    let mut snapshot_builder = SnapshotBuilder::for_symbols(projection_symbols.clone());
    loop {
        let event = events
            .read_next()?
            .map(|record| record.to_event())
            .transpose()?;
        let snapshot = snapshots
            .read_next()?
            .map(|record| record.to_event())
            .transpose()?;
        match (event, snapshot) {
            (None, None) => break,
            (Some(event), Some(snapshot_event)) => {
                let snapshot =
                    restore_snapshot_fast(&mut snapshot_builder, &event, snapshot_event.payload)?;
                for builder in &mut builders {
                    builder.apply(&event, &snapshot);
                }
            }
            _ => bail!("canonical and snapshot journals have different lengths"),
        }
    }
    if let Some(path) = &arguments.movers_journal {
        let mut movers = JournalReader::open_streaming(path)?;
        while let Some(record) = movers.read_next()? {
            let event = record.to_event()?;
            for builder in &mut builders {
                builder.apply_mover(&event);
            }
        }
    }
    if let Some(path) = &arguments.predictions_journal {
        let mut predictions = JournalReader::open_streaming(path)?;
        while let Some(record) = predictions.read_next()? {
            let event = record.to_event()?;
            for builder in &mut builders {
                builder.apply_prediction(&event);
            }
        }
    }
    let positions = arguments
        .positions_journal
        .as_ref()
        .map(|path| position_projection(path))
        .transpose()?
        .unwrap_or_default();
    let primary = arguments.symbol.to_ascii_uppercase();
    let navigable_symbols = projection_symbols
        .iter()
        .cloned()
        .collect::<std::collections::BTreeSet<_>>();
    let mut primary_projection = None;
    for (symbol, builder) in projection_symbols.into_iter().zip(builders) {
        let mut projection = builder.finish()?;
        retain_navigable_movers(
            &mut projection,
            arguments.tracking_roster.is_some(),
            &navigable_symbols,
        );
        projection.positions = positions
            .iter()
            .filter(|position| position.symbol.eq_ignore_ascii_case(&symbol))
            .cloned()
            .collect();
        if arguments.positions_journal.is_some() {
            projection.availability.positions = if projection.positions.is_empty() {
                "NO_OPEN_OR_MANAGED_POSITIONS".to_owned()
            } else {
                "AVAILABLE_SIMULATION_POSITIONS".to_owned()
            };
            "REPLAY_SIMULATION_EVIDENCE".clone_into(&mut projection.availability.simulation);
        }
        if symbol == primary {
            attach_primary_option_evidence(&mut projection, arguments)?;
            primary_projection = Some(projection);
        } else if let Some(directory) = &arguments.views_dir {
            fs::create_dir_all(directory)?;
            atomic_write(
                &directory.join(format!("{symbol}.json")),
                &serde_json::to_vec_pretty(&projection)?,
            )?;
        }
    }
    let projection = primary_projection.context("primary UI projection was not built")?;
    atomic_write(&arguments.output, &serde_json::to_vec_pretty(&projection)?)?;
    println!(
        "PASS: wrote replay UI projection {}",
        arguments.output.display()
    );
    Ok(())
}

fn retain_navigable_movers(
    projection: &mut tasty6_replay::ReplayUiProjection,
    roster_attached: bool,
    navigable_symbols: &std::collections::BTreeSet<String>,
) {
    if roster_attached {
        projection
            .movers
            .retain(|mover| navigable_symbols.contains(&mover.symbol));
    }
}

fn projection_symbols(arguments: &ProjectUiArguments) -> Result<Vec<String>> {
    if arguments.views_dir.is_some() && arguments.tracking_roster.is_none() {
        bail!("--views-dir requires --tracking-roster")
    }
    let primary = arguments.symbol.to_ascii_uppercase();
    let mut symbols = vec![primary.clone()];
    if let Some(path) = &arguments.tracking_roster {
        let value: serde_json::Value = serde_json::from_slice(&fs::read(path)?)?;
        let roster = value
            .get("roster")
            .and_then(serde_json::Value::as_array)
            .context("tracking roster must contain roster[]")?;
        for row in roster {
            let symbol = row
                .get("symbol")
                .and_then(serde_json::Value::as_str)
                .context("tracking roster entry is missing symbol")?
                .to_ascii_uppercase();
            if !symbols.contains(&symbol) {
                symbols.push(symbol);
            }
        }
    }
    if symbols.len() > 20 {
        bail!("tracking roster projection is bounded to 20 symbols")
    }
    Ok(symbols)
}

fn attach_primary_option_evidence(
    projection: &mut tasty6_replay::ReplayUiProjection,
    arguments: &ProjectUiArguments,
) -> Result<()> {
    if let Some(path) = &arguments.research_report {
        let report: serde_json::Value = serde_json::from_slice(&fs::read(path)?)?;
        if report.get("status").and_then(serde_json::Value::as_str)
            != Some("BUILD_10_RESEARCH_COMPLETE")
            || !report
                .get("metrics")
                .is_some_and(serde_json::Value::is_array)
        {
            bail!("research report is not a completed Build 10 artifact")
        }
        projection.research = Some(report);
    }
    if let Some(path) = &arguments.option_model_report {
        let report: serde_json::Value = serde_json::from_slice(&fs::read(path)?)?;
        let status = report
            .get("status")
            .and_then(serde_json::Value::as_str)
            .context("option-model report status is missing")?;
        let fresh = report
            .get("fresh_projections")
            .and_then(serde_json::Value::as_u64)
            .context("option-model report fresh_projections is missing")?;
        let research_only = report
            .get("research_only_stale_projections")
            .and_then(serde_json::Value::as_u64)
            .context("option-model report research_only_stale_projections is missing")?;
        projection.availability.options = if fresh > 0 {
            "AVAILABLE".to_owned()
        } else if research_only > 0 {
            "AVAILABLE_RESEARCH_ONLY_STALE".to_owned()
        } else {
            status.to_owned()
        };
    }
    if let Some(path) = &arguments.contracts_json {
        let value: serde_json::Value = serde_json::from_slice(&fs::read(path)?)?;
        let object = value
            .as_object()
            .context("contract UI projection must be an object")?;
        let prediction_id = object
            .get("predictionId")
            .and_then(serde_json::Value::as_str)
            .context("contract UI projection predictionId is missing")?;
        let snapshot_id = object
            .get("snapshotId")
            .and_then(serde_json::Value::as_str)
            .context("contract UI projection snapshotId is missing")?;
        if projection.prediction_id.as_deref() != Some(prediction_id)
            || projection.snapshot_id != snapshot_id
        {
            bail!("contract UI projection lineage does not match the selected UI prediction")
        }
        projection.contracts = object
            .get("contracts")
            .and_then(serde_json::Value::as_array)
            .cloned()
            .context("contract UI projection contracts[] is missing")?;
        projection.availability.options = if projection.contracts.is_empty() {
            "NO_SCENARIO_EVALUATED_CONTRACTS".to_owned()
        } else {
            "AVAILABLE".to_owned()
        };
    }
    if let Some(path) = &arguments.spreads_json {
        let value: serde_json::Value = serde_json::from_slice(&fs::read(path)?)?;
        projection.spreads = match value {
            serde_json::Value::Array(spreads) => spreads,
            serde_json::Value::Object(mut object) => object
                .remove("spreads")
                .and_then(|spreads| spreads.as_array().cloned())
                .context("spread UI projection object must contain a spreads array")?,
            _ => bail!("spread UI projection must be an array or an object with spreads[]"),
        };
        projection.availability.spreads = if projection.spreads.is_empty() {
            "NO_DEFINED_RISK_CANDIDATES".to_owned()
        } else {
            "AVAILABLE_UNVALIDATED_SIMULATION_EVIDENCE".to_owned()
        };
    }
    Ok(())
}

#[allow(clippy::cast_precision_loss)]
fn position_projection(path: &Path) -> Result<Vec<tasty6_replay::UiPosition>> {
    let mut reader = JournalReader::open_streaming(path)?;
    let mut positions = std::collections::BTreeMap::<String, PositionProjectionAccumulator>::new();
    while let Some(record) = reader.read_next()? {
        let event = record.to_event()?;
        if event.event_type != "SIMULATION_POSITION_UPDATE" {
            continue;
        }
        let update: tasty6_positions::PositionUpdate = serde_json::from_value(event.payload)?;
        let mark = position_mark_projection(&update);
        let bucket = update.decision.decided_at.timestamp() / POSITION_MARK_BUCKET_SECONDS;
        match positions.entry(update.position.position_id.clone()) {
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(PositionProjectionAccumulator {
                    latest: update,
                    marks: std::collections::VecDeque::from([mark]),
                    last_bucket: bucket,
                });
            }
            std::collections::btree_map::Entry::Occupied(mut entry) => {
                let accumulator = entry.get_mut();
                if accumulator.last_bucket == bucket {
                    let _ = accumulator.marks.pop_back();
                }
                accumulator.marks.push_back(mark);
                while accumulator.marks.len() > MAX_POSITION_MARK_HISTORY {
                    let _ = accumulator.marks.pop_front();
                }
                accumulator.last_bucket = bucket;
                accumulator.latest = update;
            }
        }
    }
    Ok(positions
        .into_values()
        .map(position_ui_projection)
        .collect())
}

#[allow(clippy::cast_precision_loss)]
fn position_ui_projection(accumulator: PositionProjectionAccumulator) -> tasty6_replay::UiPosition {
    let update = accumulator.latest;
    let maximum_loss = update.position.maximum_loss_micros as f64 / 1_000_000.0;
    let target_value = update
        .policy
        .as_ref()
        .and_then(|policy| policy.profit_target_return_on_risk)
        .map(|threshold| threshold * maximum_loss);
    let stop_value = update
        .policy
        .as_ref()
        .and_then(|policy| policy.stop_loss_return_on_risk)
        .map(|threshold| threshold * maximum_loss);
    let exit_deadline = update.policy.as_ref().and_then(|policy| {
        match (policy.time_exit_at, policy.expiration_exit_at) {
            (Some(time), Some(expiration)) => Some(time.min(expiration)),
            (Some(time), None) => Some(time),
            (None, Some(expiration)) => Some(expiration),
            (None, None) => None,
        }
    });
    tasty6_replay::UiPosition {
        position_id: update.position.position_id,
        source: match update.position.source {
            tasty6_positions::PositionSource::Simulation => "SIM",
            tasty6_positions::PositionSource::Live => "LIVE",
        }
        .to_owned(),
        symbol: update.position.symbol,
        structure: update.position.structure,
        quantity: f64::from(update.position.quantity),
        opened_at: update.position.opened_at,
        entry_value: update.position.entry_cash_flow_micros.unsigned_abs() as f64 / 1_000_000.0,
        mark_value: Some(update.mark.close_cash_flow_micros.unsigned_abs() as f64 / 1_000_000.0),
        unrealized_pnl: Some(update.decision.after_cost_pnl_micros as f64 / 1_000_000.0),
        max_loss: Some(maximum_loss),
        target_value,
        stop_value,
        exit_deadline,
        freshness_ms: Some(update.decision.mark_age_ms),
        status: position_status_label(update.position.status).to_owned(),
        manager_action: manager_action_label(update.decision.action).to_owned(),
        exit_trigger: update
            .decision
            .trigger
            .map(exit_trigger_label)
            .map(str::to_owned),
        execution_instruction: execution_instruction_label(update.decision.execution_instruction)
            .to_owned(),
        return_on_risk: Some(update.decision.return_on_risk),
        policy_version: update.decision.policy_version,
        decision_at: Some(update.decision.decided_at),
        reason_codes: update.decision.reason_codes,
        prediction_id: update.position.prediction_id.to_string(),
        candidate_id: update.position.candidate_id.to_string(),
        legs: update
            .position
            .legs
            .into_iter()
            .map(position_leg_projection)
            .collect(),
        mark_history: accumulator.marks.into_iter().collect(),
        probability_target_before_stop: None,
        probability_stop_before_target: None,
        probability_authority_level: None,
        probability_updated_at: None,
        loss_protection: None,
    }
}

#[allow(clippy::cast_precision_loss)]
fn position_mark_projection(
    update: &tasty6_positions::PositionUpdate,
) -> tasty6_replay::UiPositionMark {
    tasty6_replay::UiPositionMark {
        at: update.decision.decided_at,
        mark_value: Some(update.mark.close_cash_flow_micros.unsigned_abs() as f64 / 1_000_000.0),
        unrealized_pnl: Some(update.decision.after_cost_pnl_micros as f64 / 1_000_000.0),
        return_on_risk: Some(update.decision.return_on_risk),
        underlying_price: Some(update.mark.underlying_price_micros as f64 / 1_000_000.0),
    }
}

#[allow(clippy::cast_precision_loss)]
fn position_leg_projection(leg: tasty6_options::SpreadLeg) -> tasty6_replay::UiPositionLeg {
    tasty6_replay::UiPositionLeg {
        contract_id: leg.symbol,
        action: match leg.side {
            tasty6_options::LegSide::Long => "BUY",
            tasty6_options::LegSide::Short => "SELL",
        }
        .to_owned(),
        side: match leg.right {
            tasty6_options::OptionRight::Call => "CALL",
            tasty6_options::OptionRight::Put => "PUT",
        }
        .to_owned(),
        strike: leg.strike_micros as f64 / 1_000_000.0,
        quantity: leg.quantity,
        liquidation_value: None,
    }
}

const fn position_status_label(status: tasty6_positions::PositionStatus) -> &'static str {
    match status {
        tasty6_positions::PositionStatus::Open => "OPEN",
        tasty6_positions::PositionStatus::ExitPending => "EXIT_PENDING",
        tasty6_positions::PositionStatus::Closed => "CLOSED",
    }
}

const fn manager_action_label(action: tasty6_positions::ManagerAction) -> &'static str {
    match action {
        tasty6_positions::ManagerAction::Hold => "HOLD",
        tasty6_positions::ManagerAction::ExitRequired => "EXIT_REQUIRED",
        tasty6_positions::ManagerAction::CloseShortKeepLong => "CLOSE_SHORT_KEEP_LONG",
        tasty6_positions::ManagerAction::CloseResidualLong => "CLOSE_RESIDUAL_LONG",
        tasty6_positions::ManagerAction::ManagementBlocked => "MANAGEMENT_BLOCKED",
        tasty6_positions::ManagerAction::Closed => "CLOSED",
    }
}

const fn exit_trigger_label(trigger: tasty6_positions::ExitTrigger) -> &'static str {
    match trigger {
        tasty6_positions::ExitTrigger::ProfitTarget => "PROFIT_TARGET",
        tasty6_positions::ExitTrigger::StopLoss => "STOP_LOSS",
        tasty6_positions::ExitTrigger::SignalInvalidation => "SIGNAL_INVALIDATION",
        tasty6_positions::ExitTrigger::TimeExit => "TIME_EXIT",
        tasty6_positions::ExitTrigger::ExpirationRisk => "EXPIRATION_RISK",
        tasty6_positions::ExitTrigger::PortfolioRisk => "PORTFOLIO_RISK",
        tasty6_positions::ExitTrigger::LossProtection => "LOSS_PROTECTION",
        tasty6_positions::ExitTrigger::ProtectionRecovery => "PROTECTION_RECOVERY",
        tasty6_positions::ExitTrigger::ShortLiftRunner => "SHORT_LIFT_RUNNER",
        tasty6_positions::ExitTrigger::ShortLiftDefense => "SHORT_LIFT_DEFENSE",
        tasty6_positions::ExitTrigger::ResidualRunnerTarget => "RESIDUAL_RUNNER_TARGET",
        tasty6_positions::ExitTrigger::ResidualStop => "RESIDUAL_STOP",
        tasty6_positions::ExitTrigger::IntelFlatten => "INTEL_FLATTEN",
        tasty6_positions::ExitTrigger::DataUnhealthy => "DATA_UNHEALTHY",
        tasty6_positions::ExitTrigger::AlreadyClosed => "ALREADY_CLOSED",
    }
}

const fn execution_instruction_label(
    instruction: tasty6_positions::ExecutionInstruction,
) -> &'static str {
    match instruction {
        tasty6_positions::ExecutionInstruction::None => "NONE",
        tasty6_positions::ExecutionInstruction::AutoExitSimulation => "AUTO_EXIT_SIMULATION",
        tasty6_positions::ExecutionInstruction::ProposeLiveExitRequiresArm => {
            "PROPOSE_LIVE_EXIT_REQUIRES_ARM"
        }
        tasty6_positions::ExecutionInstruction::AwaitHealthyMark => "AWAIT_HEALTHY_MARK",
    }
}

fn compare_outputs(arguments: &CompareArguments) -> Result<()> {
    let mut left_events = JournalReader::open_streaming(arguments.left.join("canonical.t6j"))?;
    let mut left_snapshots = JournalReader::open_streaming(arguments.left.join("snapshots.t6j"))?;
    let mut right_events = JournalReader::open_streaming(arguments.right.join("canonical.t6j"))?;
    let mut right_snapshots = JournalReader::open_streaming(arguments.right.join("snapshots.t6j"))?;
    let mut left_builder = SnapshotBuilder::default();
    let mut right_builder = SnapshotBuilder::default();
    let mut downstream_index = 0_u64;
    loop {
        let left = next_downstream(&mut left_events, &mut left_snapshots, &mut left_builder)?;
        let right = next_downstream(&mut right_events, &mut right_snapshots, &mut right_builder)?;
        match (left, right) {
            (None, None) => {
                println!("PASS: {downstream_index} downstream snapshots are equivalent");
                return Ok(());
            }
            (Some((left_type, left)), Some((right_type, right))) => {
                downstream_index = downstream_index.saturating_add(1);
                if canonical_json(&left)? != canonical_json(&right)? {
                    println!("MISMATCH_INDEX {downstream_index}");
                    println!("LEFT_TYPE     {left_type}");
                    println!("RIGHT_TYPE    {right_type}");
                    println!("LEFT          {}", serde_json::to_string(&left)?);
                    println!("RIGHT         {}", serde_json::to_string(&right)?);
                    bail!("downstream snapshots diverged");
                }
            }
            (None, Some(_)) => bail!("left replay ended before right replay"),
            (Some(_), None) => bail!("right replay ended before left replay"),
        }
    }
}

fn next_downstream(
    events: &mut JournalReader,
    snapshots: &mut JournalReader,
    builder: &mut SnapshotBuilder,
) -> Result<Option<(String, tasty6_replay::DownstreamSnapshot)>> {
    loop {
        let event = events
            .read_next()?
            .map(|record| record.to_event())
            .transpose()?;
        let snapshot = snapshots
            .read_next()?
            .map(|record| record.to_event())
            .transpose()?;
        match (event, snapshot) {
            (None, None) => return Ok(None),
            (Some(event), Some(snapshot_event)) => {
                let snapshot = restore_snapshot(builder, &event, snapshot_event.payload)?;
                if is_downstream_event(&event.event_type) {
                    return Ok(Some((event.event_type, snapshot.downstream_projection())));
                }
            }
            _ => bail!("canonical and snapshot journals have different lengths"),
        }
    }
}

fn run_normalized(arguments: &NormalizedArguments) -> Result<()> {
    let speed = ReplaySpeed::from(arguments.speed);
    let expected = arguments
        .raw_report
        .as_ref()
        .map(|path| -> Result<String> {
            let report: GoldenReplayReport = serde_json::from_slice(&fs::read(path)?)
                .with_context(|| format!("invalid raw replay report {}", path.display()))?;
            Ok(report.hashes.downstream_snapshots_sha256)
        })
        .transpose()?;
    let options = NormalizedReplayOptions {
        source_sha256: hash_file(&arguments.source)?,
        code_version: executable_code_version()?,
        speed,
        expected_downstream_snapshots_sha256: expected,
    };
    ensure_normalized_output_compatible(&arguments.output_dir, &options)?;
    fs::create_dir_all(&arguments.output_dir)
        .with_context(|| format!("could not create {}", arguments.output_dir.display()))?;
    let source = JournalNormalizedSource::new(&arguments.source);
    let mut sink = ReplayJournalSink::open_with_config(
        &arguments.output_dir,
        normalized_config_hash(&options)?,
        &options.code_version,
    )?;
    let mut pace = |delay: std::time::Duration, sequence: u64| {
        if speed == ReplaySpeed::Step {
            print!("STEP event={sequence}; press Enter to deliver > ");
            io::stdout()
                .flush()
                .map_err(|error| ReplayError::Delivery(error.to_string()))?;
            let mut line = String::new();
            io::stdin()
                .read_line(&mut line)
                .map_err(|error| ReplayError::Delivery(error.to_string()))?;
        } else if !delay.is_zero() {
            thread::sleep(delay);
        }
        Ok(())
    };
    let report =
        replay_normalized_streaming(source.stream()?, &options, &mut pace, |event, snapshot| {
            sink.push(event, snapshot)
        })?;
    sink.finish()?;
    persist_normalized_report_and_manifests(&arguments.output_dir, &report)?;
    print_normalized_report(&report);
    if report.downstream_equivalent == Some(false) {
        bail!("normalized downstream snapshot hash does not match raw replay");
    }
    Ok(())
}

fn run_raw(arguments: &RawArguments) -> Result<()> {
    if arguments.max_contracts == 0 {
        bail!("--max-contracts must be greater than zero");
    }
    let speed = ReplaySpeed::from(arguments.speed);
    let mover_symbols = arguments.mover_symbols.as_ref().map_or_else(
        || default_mover_symbols(&arguments.symbol),
        |symbols| {
            symbols
                .iter()
                .map(|symbol| symbol.to_ascii_uppercase())
                .collect()
        },
    );
    let options = RawReplayOptions {
        source_sha256: hash_file(&arguments.source)?,
        symbol: arguments.symbol.to_ascii_uppercase(),
        max_contracts: arguments.max_contracts,
        mover_symbols,
        code_version: executable_code_version()?,
        speed,
        faults: FaultPlan {
            duplicate_event: arguments.duplicate_event,
            drop_event: arguments.drop_event,
            delay_event: arguments.delay_event.clone(),
            reorder_events: arguments.reorder_events.clone(),
            disconnect: arguments.disconnect,
            corrupt_segment: arguments.corrupt_segment,
            restart_at: arguments.restart_at,
        },
    };
    ensure_output_compatible(&arguments.output_dir, &options)?;
    fs::create_dir_all(&arguments.output_dir)
        .with_context(|| format!("could not create {}", arguments.output_dir.display()))?;
    let source = JournalRawSource::new(&arguments.source);
    let mut pace = |delay: std::time::Duration, sequence: u64| {
        if speed == ReplaySpeed::Step {
            print!("STEP sequence={sequence}; press Enter to deliver > ");
            io::stdout()
                .flush()
                .map_err(|error| ReplayError::Delivery(error.to_string()))?;
            let mut line = String::new();
            io::stdin()
                .read_line(&mut line)
                .map_err(|error| ReplayError::Delivery(error.to_string()))?;
        } else if !delay.is_zero() {
            thread::sleep(delay);
        }
        Ok(())
    };

    let report = if options.faults.reorder_events.is_some() {
        let output = replay_raw_with_delivery(&source, &options, &mut pace)?;
        persist_buffered_output(&arguments.output_dir, &output)?;
        output.report
    } else {
        let mut sink = ReplayJournalSink::open(&arguments.output_dir, &options)?;
        let report =
            replay_raw_streaming(source.stream()?, &options, &mut pace, |event, snapshot| {
                sink.push(event, snapshot)
            })?;
        sink.finish()?;
        report
    };
    persist_report_and_manifests(&arguments.output_dir, &report)?;
    print_report(&report);
    Ok(())
}

fn default_mover_symbols(primary_symbol: &str) -> Vec<String> {
    let mut symbols = vec![primary_symbol.to_ascii_uppercase()];
    for line in BUILTIN_MOVER_UNIVERSE.lines() {
        let content = line.split_once('#').map_or(line, |(before, _)| before);
        for token in content.split_whitespace() {
            let symbol = token.to_ascii_uppercase();
            if !symbols.contains(&symbol) && symbols.len() < 100 {
                symbols.push(symbol);
            }
        }
    }
    symbols
}

fn persist_buffered_output(directory: &Path, output: &ReplayOutput) -> Result<()> {
    let mut events = JournalWriter::open(directory.join("canonical.t6j"))?;
    let records = output
        .events
        .iter()
        .map(JournalRecord::from_event)
        .collect::<Result<Vec<_>, _>>()?;
    events.append_batch(&records)?;
    let mut snapshots = JournalWriter::open(directory.join("snapshots.t6j"))?;
    let records = output
        .snapshots
        .iter()
        .map(|snapshot| {
            snapshot_record(
                snapshot,
                &output.report.config_hash,
                &output.report.code_version,
            )
        })
        .collect::<Result<Vec<_>>>()?;
    snapshots.append_batch(&records)?;
    Ok(())
}

struct ReplayJournalSink {
    events: JournalWriter,
    snapshots: JournalWriter,
    event_batch: Vec<JournalRecord>,
    snapshot_batch: Vec<JournalRecord>,
    config_hash: ConfigHash,
    code_version: String,
}

impl ReplayJournalSink {
    fn open(directory: &Path, options: &RawReplayOptions) -> Result<Self> {
        Self::open_with_config(
            directory,
            replay_config_hash(options)?,
            &options.code_version,
        )
    }

    fn open_with_config(
        directory: &Path,
        config_hash: ConfigHash,
        code_version: &str,
    ) -> Result<Self> {
        Ok(Self {
            events: JournalWriter::open(directory.join("canonical.t6j"))?,
            snapshots: JournalWriter::open(directory.join("snapshots.t6j"))?,
            event_batch: Vec::with_capacity(512),
            snapshot_batch: Vec::with_capacity(512),
            config_hash,
            code_version: code_version.to_owned(),
        })
    }

    fn push(
        &mut self,
        event: &EventEnvelope,
        snapshot: &MarketSnapshot,
    ) -> Result<(), ReplayError> {
        self.event_batch.push(
            JournalRecord::from_event(event)
                .map_err(|error| ReplayError::Output(error.to_string()))?,
        );
        self.snapshot_batch.push(
            snapshot_record(snapshot, &self.config_hash, &self.code_version)
                .map_err(|error| ReplayError::Output(error.to_string()))?,
        );
        if self.event_batch.len() >= 512 {
            self.flush()
                .map_err(|error| ReplayError::Output(error.to_string()))?;
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<()> {
        if !self.event_batch.is_empty() {
            self.events.append_batch(&self.event_batch)?;
            self.snapshots.append_batch(&self.snapshot_batch)?;
            self.event_batch.clear();
            self.snapshot_batch.clear();
        }
        Ok(())
    }

    fn finish(mut self) -> Result<()> {
        self.flush()
    }
}

fn replay_config_hash(options: &RawReplayOptions) -> Result<ConfigHash> {
    let mut config = SystemConfig::baseline(OperatingMode::Replay);
    config
        .settings
        .insert("replay_mode".to_owned(), serde_json::json!("RAW"));
    config.settings.insert(
        "source_sha256".to_owned(),
        serde_json::json!(options.source_sha256),
    );
    config
        .settings
        .insert("symbol".to_owned(), serde_json::json!(options.symbol));
    config.settings.insert(
        "max_contracts".to_owned(),
        serde_json::json!(options.max_contracts),
    );
    config.settings.insert(
        "mover_symbols".to_owned(),
        serde_json::json!(options.mover_symbols),
    );
    config
        .settings
        .insert("faults".to_owned(), serde_json::json!(options.faults));
    Ok(hash_config(&config)?)
}

fn snapshot_record(
    snapshot: &MarketSnapshot,
    config_hash: &ConfigHash,
    code_version: &str,
) -> Result<JournalRecord> {
    let event_id = EventId::derived(&format!("snapshot-event/{}", snapshot.snapshot_id));
    let event = EventEnvelope {
        event_id,
        event_type: "MARKET_SNAPSHOT".to_owned(),
        schema_version: CURRENT_SCHEMA_VERSION,
        session_id: snapshot.session_id,
        causation_id: Some(snapshot.triggering_event_id),
        correlation_id: snapshot.triggering_event_id,
        origin: Origin::Derived(DerivedOrigin {
            producer_component: "tasty6-replay-snapshot-builder".to_owned(),
            producer_sequence: snapshot.snapshot_sequence,
        }),
        decision_timestamp: snapshot.as_of,
        config_hash: config_hash.clone(),
        code_version: code_version.to_owned(),
        payload: serde_json::to_value(snapshot_evidence(snapshot)?)?,
    };
    Ok(JournalRecord::from_event(&event)?)
}

fn persist_report_and_manifests(directory: &Path, report: &GoldenReplayReport) -> Result<()> {
    atomic_write(
        &directory.join("replay-report.json"),
        &serde_json::to_vec_pretty(report)?,
    )?;
    for name in ["canonical", "snapshots"] {
        let segment = directory.join(format!("{name}.t6j"));
        let manifest = SegmentManifest::build(&segment, Utc::now())?;
        manifest.write(directory.join(format!("{name}.manifest.json")))?;
    }
    Ok(())
}

fn persist_normalized_report_and_manifests(
    directory: &Path,
    report: &NormalizedReplayReport,
) -> Result<()> {
    atomic_write(
        &directory.join("normalized-replay-report.json"),
        &serde_json::to_vec_pretty(report)?,
    )?;
    write_output_manifests(directory)
}

fn write_output_manifests(directory: &Path) -> Result<()> {
    for name in ["canonical", "snapshots"] {
        let segment = directory.join(format!("{name}.t6j"));
        let manifest = SegmentManifest::build(&segment, Utc::now())?;
        manifest.write(directory.join(format!("{name}.manifest.json")))?;
    }
    Ok(())
}

fn ensure_output_compatible(directory: &Path, options: &RawReplayOptions) -> Result<()> {
    let report_path = directory.join("replay-report.json");
    if report_path.exists() {
        let previous: GoldenReplayReport = serde_json::from_slice(&fs::read(&report_path)?)
            .context("existing replay report is invalid")?;
        if previous.source_sha256 != options.source_sha256
            || previous.code_version != options.code_version
            || previous.symbol != options.symbol
            || previous.max_contracts != options.max_contracts
            || previous.mover_symbols != options.mover_symbols
            || previous.speed != options.speed
            || previous.requested_faults != options.faults
        {
            bail!("output directory belongs to a different replay configuration");
        }
    } else if directory.join("canonical.t6j").exists() || directory.join("snapshots.t6j").exists() {
        bail!("output directory contains an incomplete replay without a final report");
    }
    Ok(())
}

fn ensure_normalized_output_compatible(
    directory: &Path,
    options: &NormalizedReplayOptions,
) -> Result<()> {
    let report_path = directory.join("normalized-replay-report.json");
    if report_path.exists() {
        let previous: NormalizedReplayReport = serde_json::from_slice(&fs::read(&report_path)?)
            .context("existing normalized replay report is invalid")?;
        if previous.source_sha256 != options.source_sha256
            || previous.code_version != options.code_version
            || previous.speed != options.speed
            || previous.expected_downstream_snapshots_sha256
                != options.expected_downstream_snapshots_sha256
        {
            bail!("output directory belongs to a different normalized replay configuration");
        }
    } else if directory.join("canonical.t6j").exists() || directory.join("snapshots.t6j").exists() {
        bail!("output directory contains an incomplete replay without a final report");
    }
    Ok(())
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .context("output report path has no file name")?;
    let temporary = path.with_file_name(format!(".{file_name}.tmp-{}", std::process::id()));
    fs::write(&temporary, bytes)
        .with_context(|| format!("could not write {}", temporary.display()))?;
    fs::rename(&temporary, path)
        .with_context(|| format!("could not publish {}", path.display()))?;
    Ok(())
}

fn executable_code_version() -> Result<String> {
    let executable = env::current_exe().context("could not locate replay executable")?;
    Ok(format!(
        "{}+sha256:{}",
        env!("CARGO_PKG_VERSION"),
        tasty6_core::sha256_file(&executable)
            .with_context(|| format!("could not fingerprint {}", executable.display()))?
    ))
}

fn hash_file(path: &Path) -> Result<String> {
    tasty6_core::sha256_file(path).with_context(|| format!("could not hash {}", path.display()))
}

fn print_report(report: &GoldenReplayReport) {
    println!("MODE            {}", report.replay_mode);
    println!("SESSION         {}", report.session_id);
    println!("INPUT_RECORDS   {}", report.counts.input_records);
    println!("DELIVERED       {}", report.counts.delivered_records);
    println!("NORMALIZED      {}", report.counts.normalized_events);
    println!("SNAPSHOTS       {}", report.counts.snapshots);
    println!("HEALTH_EVENTS   {}", report.counts.data_health_transitions);
    println!("EVENT_HASH      {}", report.hashes.normalized_events_sha256);
    println!("SNAPSHOT_HASH   {}", report.hashes.snapshots_sha256);
    println!(
        "DOWNSTREAM_HASH {}",
        report.hashes.downstream_snapshots_sha256
    );
    println!(
        "HEALTH_HASH     {}",
        report.hashes.data_health_transitions_sha256
    );
}

fn print_normalized_report(report: &NormalizedReplayReport) {
    println!("MODE            {}", report.replay_mode);
    println!("INPUT_EVENTS    {}", report.counts.input_records);
    println!("SNAPSHOTS       {}", report.counts.snapshots);
    println!("DOWNSTREAM      {}", report.counts.downstream_snapshots);
    println!(
        "DOWNSTREAM_HASH {}",
        report.hashes.downstream_snapshots_sha256
    );
    if let Some(equivalent) = report.downstream_equivalent {
        println!(
            "RAW_EQUIVALENT  {}",
            if equivalent { "PASS" } else { "FAIL" }
        );
    }
}

fn parse_delay(value: &str) -> Result<DelayFault, String> {
    let (sequence, milliseconds) = split_pair(value)?;
    Ok(DelayFault {
        sequence,
        milliseconds: i64::try_from(milliseconds)
            .map_err(|_| "delay milliseconds exceed i64".to_owned())?,
    })
}

fn parse_reorder(value: &str) -> Result<ReorderFault, String> {
    let (first_sequence, second_sequence) = split_pair(value)?;
    Ok(ReorderFault {
        first_sequence,
        second_sequence,
    })
}

fn split_pair(value: &str) -> Result<(u64, u64), String> {
    let (first, second) = value
        .split_once(':')
        .ok_or_else(|| "expected SEQUENCE:VALUE".to_owned())?;
    let first = first
        .parse::<u64>()
        .map_err(|_| "first value must be an unsigned integer".to_owned())?;
    let second = second
        .parse::<u64>()
        .map_err(|_| "second value must be an unsigned integer".to_owned())?;
    Ok((first, second))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn position_wire_labels_are_stable_and_not_debug_formatting() {
        assert_eq!(
            position_status_label(tasty6_positions::PositionStatus::ExitPending),
            "EXIT_PENDING"
        );
        assert_eq!(
            manager_action_label(tasty6_positions::ManagerAction::ExitRequired),
            "EXIT_REQUIRED"
        );
        assert_eq!(
            manager_action_label(tasty6_positions::ManagerAction::ManagementBlocked),
            "MANAGEMENT_BLOCKED"
        );
        assert_eq!(
            exit_trigger_label(tasty6_positions::ExitTrigger::SignalInvalidation),
            "SIGNAL_INVALIDATION"
        );
        assert_eq!(
            execution_instruction_label(
                tasty6_positions::ExecutionInstruction::ProposeLiveExitRequiresArm
            ),
            "PROPOSE_LIVE_EXIT_REQUIRES_ARM"
        );
    }
}
