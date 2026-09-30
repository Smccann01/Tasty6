use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use clap::{Parser, Subcommand};
use journal::{JournalReader, JournalRecord, JournalWriter, SegmentManifest};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::time::Instant;
use tasty6_core::{
    CURRENT_SCHEMA_VERSION, ConfigHash, DerivedOrigin, EventEnvelope, EventId, Origin,
    canonical_json,
};
use tasty6_options::{CandidateRunOutput, LegSide, OptionRight, SpreadCandidate, SpreadLeg};
use tasty6_positions::{
    ManagedPosition, ManagerAction, MarkHealth, PositionManager, PositionMark, PositionPolicy,
    PositionSource, PositionStatus, PositionUpdate, simulated_position_from_fill,
};
use tasty6_simulation::ReconstructedExecution;

const UPDATE_BUCKET_SECONDS: i64 = 5;
const MAX_PERSISTED_UPDATES_PER_POSITION: usize = 120;

#[derive(Parser, Debug)]
#[command(name = "tasty6-positions")]
#[command(about = "Deterministic Tasty 6 position exit-policy evaluator")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    Evaluate {
        input: PathBuf,
        #[arg(long)]
        output: PathBuf,
    },
    Handoff {
        input: PathBuf,
        #[arg(long)]
        output: PathBuf,
    },
    /// Convert every completely filled Build 7 execution into an independently managed Build 8
    /// position and an immutable recovery journal.
    ImportSimulation {
        #[arg(long)]
        candidate_output: PathBuf,
        #[arg(long)]
        simulation_dir: PathBuf,
        #[arg(long)]
        output_dir: PathBuf,
    },
    /// Replay authoritative quote events through every open position's exit policy.
    ManageReplay {
        positions_dir: PathBuf,
        market_journal: PathBuf,
        #[arg(long)]
        output_dir: PathBuf,
        /// Minimum deterministic interval between HOLD-path evaluations for one position.
        #[arg(long, default_value_t = 1_000)]
        evaluation_interval_ms: u64,
    },
    /// Measured bounded-capacity soak for the highest-priority position manager path.
    Soak {
        #[arg(long)]
        output: PathBuf,
        #[arg(long, default_value_t = 500)]
        positions: u32,
        #[arg(long, default_value_t = 100)]
        iterations: u32,
    },
}

#[derive(Debug, Deserialize)]
struct EvaluationInput {
    position: ManagedPosition,
    policy: PositionPolicy,
    mark: PositionMark,
}

#[derive(Debug, Serialize)]
struct EvaluationOutput {
    schema_version: u16,
    update: tasty6_positions::PositionUpdate,
}

#[derive(Debug, Deserialize)]
struct HandoffInput {
    candidate: SpreadCandidate,
    execution: ReconstructedExecution,
    opened_at: DateTime<Utc>,
    policy: PositionPolicy,
    marks: Vec<PositionMark>,
}

#[derive(Debug, Serialize)]
struct HandoffOutput {
    schema_version: u16,
    initial_position: ManagedPosition,
    updates: Vec<tasty6_positions::PositionUpdate>,
}

#[derive(Debug, Deserialize)]
struct SimulationReport {
    reconstructions: Vec<ReconstructedExecution>,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct PositionOpenedEvidence {
    position: ManagedPosition,
    policy: PositionPolicy,
}

#[derive(Debug, Serialize)]
struct ImportReport {
    schema_version: u16,
    status: &'static str,
    candidate_count: u64,
    filled_execution_count: u64,
    opened_position_count: u64,
    recovery_verified: bool,
}

#[derive(Clone, Copy)]
struct ObservedQuote {
    bid_micros: i64,
    ask_micros: i64,
    observed_at: DateTime<Utc>,
}

#[derive(Debug, Serialize)]
struct ManagementReport {
    schema_version: u16,
    status: &'static str,
    position_count: u64,
    update_count: u64,
    persisted_update_count: u64,
    evaluation_interval_ms: u64,
    hold_count: u64,
    exit_count: u64,
    blocked_count: u64,
    closed_position_count: u64,
}

#[derive(Debug, Serialize)]
struct SoakReport {
    schema_version: u16,
    status: &'static str,
    positions: u32,
    iterations: u32,
    updates: u64,
    per_position_p50_ms: f64,
    per_position_p95_ms: f64,
    per_position_p99_ms: f64,
    target_p95_ms: f64,
    passed: bool,
}

struct PendingPersistedUpdate {
    update: PositionUpdate,
    session_id: tasty6_core::SessionId,
    causation_id: EventId,
    decision_timestamp: DateTime<Utc>,
    config_hash: ConfigHash,
    producer_sequence: u64,
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Command::Evaluate { input, output } => evaluate(&input, &output),
        Command::Handoff { input, output } => handoff(&input, &output),
        Command::ImportSimulation {
            candidate_output,
            simulation_dir,
            output_dir,
        } => import_simulation(&candidate_output, &simulation_dir, &output_dir),
        Command::ManageReplay {
            positions_dir,
            market_journal,
            output_dir,
            evaluation_interval_ms,
        } => manage_replay(
            &positions_dir,
            &market_journal,
            &output_dir,
            evaluation_interval_ms,
        ),
        Command::Soak {
            output,
            positions,
            iterations,
        } => soak(&output, positions, iterations),
    }
}

fn import_simulation(
    candidate_output: &Path,
    simulation_dir: &Path,
    output_dir: &Path,
) -> Result<()> {
    if output_dir.exists() {
        bail!("refusing to overwrite position-import output directory")
    }
    let candidate_runs = candidate_runs(candidate_output)?;
    let simulation: SimulationReport = serde_json::from_reader(BufReader::new(fs::File::open(
        simulation_dir.join("sim-exchange-report.json"),
    )?))?;
    let execution_path = simulation_dir.join("execution.t6j");
    let (session_id, opened_at) = fill_times(&execution_path)?;
    let by_candidate = candidate_runs
        .iter()
        .flat_map(|run| &run.generation.candidates)
        .map(|candidate| (candidate.candidate_id, candidate))
        .collect::<std::collections::BTreeMap<_, _>>();
    fs::create_dir_all(output_dir)?;
    let journal_path = output_dir.join("positions.t6j");
    let mut writer = JournalWriter::open_append_only(&journal_path)?;
    let mut opened = Vec::new();
    for (sequence, execution) in simulation
        .reconstructions
        .iter()
        .filter(|execution| execution.state == tasty6_core::OrderState::Filled)
        .enumerate()
    {
        let candidate = by_candidate
            .get(&execution.candidate_id)
            .context("filled execution references an unknown candidate")?;
        let at = *opened_at
            .get(&execution.order_id.to_string())
            .context("filled execution has no persisted fill timestamp")?;
        let policy = PositionPolicy {
            policy_version: "target30_stop20_v1".to_owned(),
            profit_target_return_on_risk: Some(0.30),
            stop_loss_return_on_risk: Some(-0.20),
            stop_return_reference: tasty6_positions::ReturnReference::TotalAfterCost,
            absolute_stop_loss_return_on_risk: None,
            invalidation: None,
            time_exit_at: None,
            expiration_exit_at: None,
            maximum_mark_age_ms: 2_000,
        };
        let position =
            simulated_position_from_fill(execution, candidate, at, &policy.policy_version)?;
        let evidence = PositionOpenedEvidence { position, policy };
        let policy_hash = ConfigHash(format!(
            "{:x}",
            Sha256::digest(canonical_json(&evidence.policy)?)
        ));
        let event_id = EventId::derived(&format!(
            "position-opened/{}",
            evidence.position.position_id
        ));
        let event = EventEnvelope {
            event_id,
            event_type: "SIMULATION_POSITION_OPENED".to_owned(),
            schema_version: CURRENT_SCHEMA_VERSION,
            session_id,
            causation_id: execution.fill_event_ids.last().copied(),
            correlation_id: event_id,
            origin: Origin::Derived(DerivedOrigin {
                producer_component: "tasty6-positions-build8".to_owned(),
                producer_sequence: u64::try_from(sequence + 1).unwrap_or(u64::MAX),
            }),
            decision_timestamp: at,
            config_hash: policy_hash,
            code_version: env!("CARGO_PKG_VERSION").to_owned(),
            payload: serde_json::to_value(&evidence)?,
        };
        writer.append(&JournalRecord::from_event(&event)?)?;
        opened.push(evidence);
    }
    drop(writer);
    SegmentManifest::build(&journal_path, Utc::now())?
        .write(output_dir.join("positions.manifest.json"))?;
    let recovered = recover_positions(&journal_path)?;
    if recovered != opened {
        bail!("position recovery did not reproduce the persisted open state")
    }
    let filled = simulation
        .reconstructions
        .iter()
        .filter(|execution| execution.state == tasty6_core::OrderState::Filled)
        .count();
    let report = ImportReport {
        schema_version: 1,
        status: "BUILD_8_SIMULATION_HANDOFF_COMPLETE",
        candidate_count: u64::try_from(by_candidate.len()).unwrap_or(u64::MAX),
        filled_execution_count: u64::try_from(filled).unwrap_or(u64::MAX),
        opened_position_count: u64::try_from(opened.len()).unwrap_or(u64::MAX),
        recovery_verified: true,
    };
    atomic_write(
        &output_dir.join("position-import-report.json"),
        &serde_json::to_vec_pretty(&report)?,
    )?;
    println!("PASS: Build 7 fills imported into recoverable Build 8 positions");
    println!("OPENED_POSITIONS {}", report.opened_position_count);
    Ok(())
}

fn candidate_runs(path: &Path) -> Result<Vec<CandidateRunOutput>> {
    if path
        .extension()
        .is_some_and(|extension| extension == "jsonl")
    {
        return BufReader::new(fs::File::open(path)?)
            .lines()
            .filter_map(|line| match line {
                Ok(value) if value.trim().is_empty() => None,
                other => Some(other),
            })
            .map(|line| -> Result<CandidateRunOutput> { Ok(serde_json::from_str(&line?)?) })
            .collect::<Result<Vec<_>, _>>();
    }
    let bytes = fs::read(path)?;
    Ok(vec![serde_json::from_slice(&bytes)?])
}

fn fill_times(
    path: &Path,
) -> Result<(
    tasty6_core::SessionId,
    std::collections::BTreeMap<String, DateTime<Utc>>,
)> {
    let mut reader = JournalReader::open_streaming(path)?;
    let mut session_id = None;
    let mut times = std::collections::BTreeMap::new();
    while let Some(record) = reader.read_next()? {
        let event = record.to_event()?;
        session_id.get_or_insert(event.session_id);
        if event.event_type == "SIMULATION_FILL" {
            let execution: tasty6_simulation::SimExecutionEvent =
                serde_json::from_value(event.payload)?;
            times.insert(execution.order_id.to_string(), execution.occurred_at);
        }
    }
    Ok((session_id.context("execution journal is empty")?, times))
}

fn recover_positions(path: &Path) -> Result<Vec<PositionOpenedEvidence>> {
    let mut reader = JournalReader::open_streaming(path)?;
    let mut positions = Vec::new();
    while let Some(record) = reader.read_next()? {
        let event = record.to_event()?;
        if event.event_type == "SIMULATION_POSITION_OPENED" {
            positions.push(serde_json::from_value(event.payload)?);
        }
    }
    Ok(positions)
}

fn soak(output: &Path, position_count: u32, iterations: u32) -> Result<()> {
    if output.exists() {
        bail!("refusing to overwrite position soak report")
    }
    if position_count == 0 || iterations == 0 {
        bail!("soak requires positive position and iteration counts")
    }
    let opened_at = DateTime::from_timestamp(1_800_000_000, 0).context("invalid soak time")?;
    let mut manager = PositionManager::default();
    let mut ids = Vec::new();
    for index in 0..position_count {
        let position_id = format!("SOAK/{index}");
        manager.open(soak_position(index, opened_at), soak_policy())?;
        ids.push(position_id);
    }
    let mut samples = Vec::new();
    for iteration in 0..iterations {
        let marked_at = opened_at + chrono::Duration::seconds(i64::from(iteration) + 1);
        let started = Instant::now();
        for (index, position_id) in ids.iter().enumerate() {
            let update = manager.apply_mark(PositionMark {
                position_id: position_id.clone(),
                snapshot_id: tasty6_core::SnapshotId::derived(&format!(
                    "soak-mark-{iteration}-{index}"
                )),
                marked_at,
                source_timestamp: marked_at,
                close_cash_flow_micros: 250_000_000,
                exit_fees_micros: 2_000_000,
                underlying_price_micros: 752_000_000,
                health: MarkHealth::Healthy,
                signal_valid: Some(true),
                portfolio_risk_exit: false,
                protection_exit: None,
                confirm_stop: true,
                legs: Vec::new(),
                continuation_intact: false,
                split_capacity_available: false,
                intel_wave: None,
                long_strike_micros: None,
                short_strike_micros: None,
                wave_risk_exit: false,
            })?;
            if update.decision.action != ManagerAction::Hold {
                bail!("soak position unexpectedly left HOLD state")
            }
        }
        samples.push(started.elapsed().as_secs_f64() * 1_000.0 / f64::from(position_count));
    }
    samples.sort_by(f64::total_cmp);
    let percentile = |percent: usize| {
        let index = samples
            .len()
            .saturating_mul(percent)
            .div_ceil(100)
            .saturating_sub(1);
        samples.get(index).copied().unwrap_or(f64::INFINITY)
    };
    let p95 = percentile(95);
    let report = SoakReport {
        schema_version: 1,
        status: "BUILD_12_POSITION_MANAGER_SOAK_COMPLETE",
        positions: position_count,
        iterations,
        updates: u64::from(position_count).saturating_mul(u64::from(iterations)),
        per_position_p50_ms: percentile(50),
        per_position_p95_ms: p95,
        per_position_p99_ms: percentile(99),
        target_p95_ms: 20.0,
        passed: position_count >= 500 && p95 < 20.0,
    };
    atomic_write(output, &serde_json::to_vec_pretty(&report)?)?;
    println!(
        "{}: position manager soak",
        if report.passed { "PASS" } else { "FAIL" }
    );
    println!("POSITIONS {}", report.positions);
    println!("P95_MS {:.6}", report.per_position_p95_ms);
    if !report.passed {
        bail!("position manager soak did not meet Build 12 target")
    }
    Ok(())
}

fn soak_position(index: u32, opened_at: DateTime<Utc>) -> ManagedPosition {
    ManagedPosition {
        position_id: format!("SOAK/{index}"),
        source: PositionSource::Simulation,
        symbol: "SPY".to_owned(),
        structure: "CALL_DEBIT_SPREAD".to_owned(),
        legs: vec![
            SpreadLeg {
                symbol: format!("SPY-C-LONG-{index}"),
                side: LegSide::Long,
                right: OptionRight::Call,
                strike_micros: 750_000_000,
                quantity: 1,
            },
            SpreadLeg {
                symbol: format!("SPY-C-SHORT-{index}"),
                side: LegSide::Short,
                right: OptionRight::Call,
                strike_micros: 755_000_000,
                quantity: 1,
            },
        ],
        quantity: 1,
        multiplier: 100,
        opened_at,
        entry_cash_flow_micros: -248_000_000,
        entry_liquidation_pnl_micros: None,
        maximum_loss_micros: 252_000_000,
        exit_fees_micros: 2_000_000,
        prediction_id: tasty6_core::PredictionId::derived(&format!("soak-prediction-{index}")),
        candidate_id: tasty6_core::CandidateId::derived(&format!("soak-candidate-{index}")),
        mover_observation_id: tasty6_core::MoverObservationId::derived(&format!(
            "soak-mover-{index}"
        )),
        entry_snapshot_id: tasty6_core::SnapshotId::derived(&format!("soak-entry-{index}")),
        fill_event_ids: vec![EventId::derived(&format!("soak-fill-{index}"))],
        exit_policy_version: "soak-policy-v1".to_owned(),
        status: PositionStatus::Open,
        leg_phase: tasty6_positions::LegPhase::Vertical,
        root_maximum_loss_micros: 252_000_000,
        split_attempted: false,
        residual_long_mark_at_split_micros: None,
        template_id: None,
    }
}

fn soak_policy() -> PositionPolicy {
    PositionPolicy {
        policy_version: "soak-policy-v1".to_owned(),
        profit_target_return_on_risk: Some(0.30),
        stop_loss_return_on_risk: Some(-0.20),
        stop_return_reference: tasty6_positions::ReturnReference::TotalAfterCost,
        absolute_stop_loss_return_on_risk: None,
        invalidation: None,
        time_exit_at: None,
        expiration_exit_at: None,
        maximum_mark_age_ms: 1_000,
    }
}

#[allow(clippy::too_many_lines)]
fn manage_replay(
    positions_dir: &Path,
    market_journal: &Path,
    output_dir: &Path,
    evaluation_interval_ms: u64,
) -> Result<()> {
    if output_dir.exists() {
        bail!("refusing to overwrite position-management output directory")
    }
    if !(1..=60_000).contains(&evaluation_interval_ms) {
        bail!("--evaluation-interval-ms must be between 1 and 60000")
    }
    let opened = recover_positions(&positions_dir.join("positions.t6j"))?;
    let mut manager = PositionManager::default();
    let mut positions = BTreeMap::new();
    let mut leg_symbols = BTreeSet::new();
    let mut positions_by_leg = BTreeMap::<String, BTreeSet<String>>::new();
    for evidence in &opened {
        manager.open(evidence.position.clone(), evidence.policy.clone())?;
        for leg in &evidence.position.legs {
            leg_symbols.insert(leg.symbol.clone());
            positions_by_leg
                .entry(leg.symbol.clone())
                .or_default()
                .insert(evidence.position.position_id.clone());
        }
        positions.insert(
            evidence.position.position_id.clone(),
            evidence.position.clone(),
        );
    }
    fs::create_dir_all(output_dir)?;
    let output_path = output_dir.join("position-updates.t6j");
    let mut writer = JournalWriter::open_append_only(&output_path)?;
    let mut market = JournalReader::open_streaming(market_journal)?;
    let mut quotes = BTreeMap::<String, ObservedQuote>::new();
    let mut underlying = BTreeMap::<String, i64>::new();
    let mut closed = BTreeSet::new();
    let mut update_count = 0_u64;
    let mut hold_count = 0_u64;
    let mut exit_count = 0_u64;
    let mut blocked_count = 0_u64;
    // Preserve a compact maturity trail rather than every market tick. Five-second coalescing and
    // a 120-observation cap provide ten minutes of chart evidence per position with bounded memory
    // and storage. A final exit decision replaces the current bucket and is therefore never lost.
    let mut persisted_updates =
        BTreeMap::<String, std::collections::VecDeque<PendingPersistedUpdate>>::new();
    let mut last_evaluated_at = BTreeMap::<String, DateTime<Utc>>::new();
    while let Some(record) = market.read_next()? {
        let event = record.to_event()?;
        if !matches!(event.event_type.as_str(), "MARKET_QUOTE" | "MARKET_TRADE") {
            continue;
        }
        let Some(symbol) = event
            .payload
            .get("symbol")
            .and_then(serde_json::Value::as_str)
        else {
            continue;
        };
        let fields = event
            .payload
            .get("fields")
            .unwrap_or(&serde_json::Value::Null);
        if event.event_type == "MARKET_QUOTE" {
            if let (Some(bid), Some(ask)) = (
                value_micros(fields.get("bidPrice")),
                value_micros(fields.get("askPrice")),
            ) && ask >= bid
            {
                if leg_symbols.contains(symbol) {
                    quotes.insert(
                        symbol.to_owned(),
                        ObservedQuote {
                            bid_micros: bid,
                            ask_micros: ask,
                            observed_at: event.decision_timestamp,
                        },
                    );
                }
                underlying.insert(symbol.to_ascii_uppercase(), bid.midpoint(ask));
            }
        } else if let Some(price) = value_micros(fields.get("price")) {
            underlying.insert(symbol.to_ascii_uppercase(), price);
        }
        if !leg_symbols.contains(symbol) {
            continue;
        }
        let affected_positions = positions_by_leg.get(symbol).cloned().unwrap_or_default();
        for position_id in &affected_positions {
            let position = positions
                .get(position_id)
                .expect("indexed position must exist in recovered position state");
            if closed.contains(&position.position_id)
                || event.decision_timestamp < position.opened_at
            {
                continue;
            }
            let Some((close_cash_flow, source_timestamp)) = close_cash_flow(position, &quotes)
            else {
                continue;
            };
            let Some(underlying_price_micros) = underlying.get(&position.symbol).copied() else {
                continue;
            };
            if last_evaluated_at
                .get(&position.position_id)
                .is_some_and(|last| {
                    (event.decision_timestamp - *last).num_milliseconds()
                        < i64::try_from(evaluation_interval_ms).unwrap_or(i64::MAX)
                })
            {
                continue;
            }
            let update = manager.apply_mark(PositionMark {
                position_id: position.position_id.clone(),
                snapshot_id: tasty6_core::SnapshotId::derived(&format!(
                    "position-mark/{}",
                    event.event_id
                )),
                marked_at: event.decision_timestamp,
                source_timestamp,
                close_cash_flow_micros: close_cash_flow,
                exit_fees_micros: position.exit_fees_micros,
                underlying_price_micros,
                health: MarkHealth::Healthy,
                signal_valid: None,
                portfolio_risk_exit: false,
                protection_exit: None,
                confirm_stop: true,
                legs: Vec::new(),
                continuation_intact: false,
                split_capacity_available: false,
                intel_wave: None,
                long_strike_micros: None,
                short_strike_micros: None,
                wave_risk_exit: false,
            })?;
            last_evaluated_at.insert(position.position_id.clone(), event.decision_timestamp);
            update_count = update_count.saturating_add(1);
            let action = update.decision.action;
            match action {
                ManagerAction::Hold | ManagerAction::CloseShortKeepLong => {
                    hold_count = hold_count.saturating_add(1);
                }
                ManagerAction::ExitRequired | ManagerAction::CloseResidualLong => {
                    exit_count = exit_count.saturating_add(1);
                    closed.insert(position.position_id.clone());
                }
                ManagerAction::ManagementBlocked => {
                    blocked_count = blocked_count.saturating_add(1);
                }
                ManagerAction::Closed => {
                    closed.insert(position.position_id.clone());
                }
            }
            let position_updates = persisted_updates
                .entry(position.position_id.clone())
                .or_default();
            let pending = PendingPersistedUpdate {
                update,
                session_id: event.session_id,
                causation_id: event.event_id,
                decision_timestamp: event.decision_timestamp,
                config_hash: event.config_hash.clone(),
                producer_sequence: update_count,
            };
            let bucket = pending.decision_timestamp.timestamp() / UPDATE_BUCKET_SECONDS;
            if position_updates.back().is_some_and(|previous| {
                previous.decision_timestamp.timestamp() / UPDATE_BUCKET_SECONDS == bucket
            }) {
                let _ = position_updates.pop_back();
            }
            position_updates.push_back(pending);
            while position_updates.len() > MAX_PERSISTED_UPDATES_PER_POSITION {
                let _ = position_updates.pop_front();
            }
            if matches!(
                action,
                ManagerAction::ExitRequired
                    | ManagerAction::CloseResidualLong
                    | ManagerAction::Closed
            ) {
                for leg in &position.legs {
                    if let Some(index) = positions_by_leg.get_mut(&leg.symbol) {
                        index.remove(&position.position_id);
                    }
                }
            }
        }
    }
    let persisted_update_count = persisted_updates
        .values()
        .map(std::collections::VecDeque::len)
        .sum::<usize>();
    let persisted_update_count = u64::try_from(persisted_update_count).unwrap_or(u64::MAX);
    let mut persisted_updates = persisted_updates
        .into_values()
        .flatten()
        .collect::<Vec<_>>();
    persisted_updates.sort_by_key(|pending| {
        (
            pending.decision_timestamp,
            pending.update.position.position_id.clone(),
            pending.producer_sequence,
        )
    });
    for pending in persisted_updates {
        let position_id = &pending.update.position.position_id;
        let event_id = EventId::derived(&format!(
            "position-update/{position_id}/{}",
            pending.producer_sequence
        ));
        let envelope = EventEnvelope {
            event_id,
            event_type: "SIMULATION_POSITION_UPDATE".to_owned(),
            schema_version: CURRENT_SCHEMA_VERSION,
            session_id: pending.session_id,
            causation_id: Some(pending.causation_id),
            correlation_id: EventId::derived(&format!("position/{position_id}")),
            origin: Origin::Derived(DerivedOrigin {
                producer_component: "tasty6-position-manager-build8".to_owned(),
                producer_sequence: pending.producer_sequence,
            }),
            decision_timestamp: pending.decision_timestamp,
            config_hash: pending.config_hash,
            code_version: env!("CARGO_PKG_VERSION").to_owned(),
            payload: serde_json::to_value(&pending.update)?,
        };
        writer.append(&JournalRecord::from_event(&envelope)?)?;
    }
    drop(writer);
    SegmentManifest::build(&output_path, Utc::now())?
        .write(output_dir.join("position-updates.manifest.json"))?;
    let report = ManagementReport {
        schema_version: 1,
        status: "BUILD_8_POSITION_MANAGEMENT_COMPLETE",
        position_count: u64::try_from(positions.len()).unwrap_or(u64::MAX),
        update_count,
        persisted_update_count,
        evaluation_interval_ms,
        hold_count,
        exit_count,
        blocked_count,
        closed_position_count: u64::try_from(closed.len()).unwrap_or(u64::MAX),
    };
    atomic_write(
        &output_dir.join("position-management-report.json"),
        &serde_json::to_vec_pretty(&report)?,
    )?;
    println!("PASS: replay position management completed");
    println!("UPDATES {}", report.update_count);
    println!("EXITS {}", report.exit_count);
    Ok(())
}

fn close_cash_flow(
    position: &ManagedPosition,
    quotes: &BTreeMap<String, ObservedQuote>,
) -> Option<(i64, DateTime<Utc>)> {
    let mut per_share = 0_i64;
    let mut source_timestamp = None;
    for leg in &position.legs {
        let quote = quotes.get(&leg.symbol)?;
        let price = match leg.side {
            LegSide::Long => quote.bid_micros,
            LegSide::Short => -quote.ask_micros,
        };
        per_share = per_share.checked_add(price.checked_mul(i64::from(leg.quantity))?)?;
        source_timestamp = Some(source_timestamp.map_or(quote.observed_at, |current| {
            std::cmp::min(current, quote.observed_at)
        }));
    }
    let quantity = i64::from(position.quantity.unsigned_abs());
    let cash_flow = per_share
        .checked_mul(i64::from(position.multiplier))?
        .checked_mul(quantity)?;
    Some((cash_flow, source_timestamp?))
}

#[allow(clippy::cast_possible_truncation)]
fn value_micros(value: Option<&serde_json::Value>) -> Option<i64> {
    let value = value.and_then(|value| {
        value
            .as_f64()
            .or_else(|| value.as_str().and_then(|text| text.parse().ok()))
    })?;
    let scaled = value * 1_000_000.0;
    (scaled.is_finite() && (0.0..=9_000_000_000_000_000_000.0).contains(&scaled))
        .then(|| scaled.round() as i64)
}

fn handoff(input: &Path, output: &Path) -> Result<()> {
    if output.exists() {
        bail!("refusing to overwrite position handoff output")
    }
    let request: HandoffInput = serde_json::from_slice(
        &fs::read(input).with_context(|| format!("could not read {}", input.display()))?,
    )?;
    let position = simulated_position_from_fill(
        &request.execution,
        &request.candidate,
        request.opened_at,
        &request.policy.policy_version,
    )?;
    let mut manager = PositionManager::default();
    manager.open(position.clone(), request.policy)?;
    let updates = request
        .marks
        .into_iter()
        .map(|mark| manager.apply_mark(mark))
        .collect::<Result<Vec<_>, _>>()?;
    let report = HandoffOutput {
        schema_version: 1,
        initial_position: position,
        updates,
    };
    atomic_write(output, &serde_json::to_vec_pretty(&report)?)?;
    println!("PASS: Build 7 fill handed to Build 8 position manager");
    println!("UPDATES {}", report.updates.len());
    Ok(())
}

fn evaluate(input: &Path, output: &Path) -> Result<()> {
    if output.exists() {
        bail!("refusing to overwrite position evaluation output")
    }
    let request: EvaluationInput = serde_json::from_slice(
        &fs::read(input).with_context(|| format!("could not read {}", input.display()))?,
    )?;
    let mut manager = PositionManager::default();
    manager.open(request.position, request.policy)?;
    let report = EvaluationOutput {
        schema_version: 1,
        update: manager.apply_mark(request.mark)?,
    };
    atomic_write(output, &serde_json::to_vec_pretty(&report)?)?;
    println!("PASS: position decision written to {}", output.display());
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
