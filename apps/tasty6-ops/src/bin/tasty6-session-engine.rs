#![allow(clippy::too_many_lines)]

use anyhow::{Context, Result, bail};
use chrono::{DateTime, Duration as ChronoDuration, Timelike, Utc};
use clap::{Parser, ValueEnum};
use journal::{JournalReader, JournalRecord, JournalWriter};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::env;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tasty6_core::{
    CURRENT_SCHEMA_VERSION, ConfigHash, DerivedOrigin, EventEnvelope, EventId, MoverObservationId,
    OrderState, Origin, PredictionDisposition, PredictionId, ScenarioSetId, SessionId,
    SimulationOrderId, SnapshotId, hash_config,
};
use tasty6_movers::{DailyMoverTracker, DailyTrackingConfig, MoverConfig, MoverEngine};
use tasty6_ops::projection_transport::{ProjectionSnapshot, SnapshotPublisher};
use tasty6_options::{
    CandidateInputAuthority, CompatibilityBarrierEvidence, CompatibilityDisposition,
    CompatibilityGateMode, CompatibilityObjective, ContractProjectionInput, ContractUiProjection,
    ExitPolicy, ForecastCompatibilityActivation, ForecastCompatibilityPolicy,
    ForecastCompatibilitySummary, ForecastFit, GreekExposure, GreekScenario, LegSide,
    ModelAuthority, OptionAnalyticsSnapshot, OptionModelPolicy, OptionQuote, OptionRight,
    PriceEffect, ScenarioPath, ScenarioSet, ScenarioStep, SpreadCandidate, SpreadEvaluation,
    SpreadGenerationConfig, SpreadKind, StrategyOpportunityUiView, TradeDirection,
    TradeQualificationInput, TradeQualificationPolicy, apply_barrier_calibration,
    assess_forecast_compatibility, evaluate_spreads, generate_spreads, model_option_scenario,
    project_contracts_for_ui, project_strategy_opportunities, project_uncalibrated_spreads_for_ui,
    qualify_trade, score_shadow_hierarchy,
};
use tasty6_platform::{PerformanceMode, PerformanceMonitor};
use tasty6_positions::{
    ExecutionInstruction, ExitTrigger, ManagedPosition, ManagerAction, MarkHealth, PositionManager,
    PositionMark, PositionPolicy, PositionStatus, PositionUpdate, simulated_position_from_fill,
};
use tasty6_prediction::{
    BaselineModel, BaselinePrediction, PredictionConfig, PriceSample, evaluate_baselines,
};
use tasty6_replay::{
    MarketSnapshot, ReplayUiProjection, ReplayUiProjectionBuilder, SnapshotBuilder, UiPosition,
    UiPositionLeg, UiPositionMark,
};
use tasty6_simulation::{
    SimExchange, SimExecutionEvent, SimFillPolicy, SimMarketQuote, reconstruct_execution,
    spread_order_request,
};
use tasty6_tastycast::{TastyCastForecast, assess_forecast};

const BUILTIN_MOVER_UNIVERSE: &str = include_str!("../../../../config/mover-universe.txt");
const PRICE_HISTORY_SECONDS: i64 = 900;
const MAX_RECORDS_PER_PROCESSING_SLICE: u64 = 2_000;
const MAX_PROCESSING_SLICE: Duration = Duration::from_millis(100);
const WARM_CHECKPOINT_MAGIC: &[u8; 8] = b"T6WARM01";
const WARM_CHECKPOINT_SCHEMA_VERSION: u16 = 1;
const MAX_WARM_CHECKPOINT_BYTES: usize = 256 * 1024 * 1024;
const RESEARCH_TRADE_ARCHIVE_SCHEMA_VERSION: u16 = 1;
const RESEARCH_TRADE_ARCHIVE_LIMIT: usize = 50_000;
const MAX_RESEARCH_TRADE_ARCHIVE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_STRIKE_EVIDENCE_REPORT_BYTES: u64 = 8 * 1024 * 1024;
const MAX_COUNTERFACTUAL_CANDIDATES_PER_FORECAST: usize = 2;
const MAX_COUNTERFACTUAL_OPEN_OR_PENDING: usize = 8;
const MAX_COUNTERFACTUAL_SEEN: usize = 5_000;
const COUNTERFACTUAL_POLICY_VERSION: &str = "TASTY6_COMPATIBILITY_COUNTERFACTUAL_V1";
const COUNTERFACTUAL_AUTHORITY: &str = "RESEARCH_ONLY_NO_EXECUTION_AUTHORITY";
const STRIKE_CAMPAIGN_ID: &str = "TASTYCAST_V3_1_CAMPAIGN_001";
const COUNTERFACTUAL_SAMPLING_POLICY_VERSION: &str = "TASTY6_COUNTERFACTUAL_STRATIFIED_HASH_V2";

#[derive(Clone, Copy, Debug, ValueEnum)]
enum ModelArgument {
    Prior,
    Momentum,
    MeanReversion,
    Logistic,
    ReturnRegression,
}

impl From<ModelArgument> for BaselineModel {
    fn from(value: ModelArgument) -> Self {
        match value {
            ModelArgument::Prior => Self::Prior,
            ModelArgument::Momentum => Self::Momentum,
            ModelArgument::MeanReversion => Self::MeanReversion,
            ModelArgument::Logistic => Self::Logistic,
            ModelArgument::ReturnRegression => Self::ReturnRegression,
        }
    }
}

#[derive(Debug, Parser)]
#[command(
    name = "tasty6-session-engine",
    about = "Continuously project a growing read-only Tasty 6 market journal into SIM-only UI views"
)]
struct Arguments {
    /// Growing normalized journal written by `tasty6-recorder`.
    normalized_journal: PathBuf,
    /// Durable derived journals and status for this engine run.
    #[arg(long)]
    state_dir: PathBuf,
    /// Atomic projection destination watched by `tasty6-projection-server`.
    #[arg(long, default_value = "ui/public")]
    projection_root: PathBuf,
    /// Optional bounded latest-state socket consumed by `tasty6-projection-server`.
    #[arg(long)]
    projection_socket: Option<PathBuf>,
    #[arg(long, default_value = "SPY")]
    primary_symbol: String,
    #[arg(long)]
    mover_universe_file: Option<PathBuf>,
    #[arg(long, default_value_t = 100)]
    max_mover_symbols: usize,
    #[arg(long, value_enum, default_value_t = ModelArgument::Momentum)]
    active_model: ModelArgument,
    #[arg(long, default_value_t = 300)]
    active_horizon_seconds: u32,
    #[arg(long, default_value_t = 30)]
    decision_interval_seconds: u32,
    #[arg(long, default_value_t = 30)]
    mover_interval_seconds: u64,
    #[arg(long, default_value_t = 250)]
    poll_interval_ms: u64,
    #[arg(long, default_value_t = 1_000)]
    publish_interval_ms: u64,
    /// Compact verified runtime checkpoint cadence. Zero disables warm checkpoints.
    #[arg(long, default_value_t = 180)]
    checkpoint_interval_seconds: u64,
    /// Optional shared pin file. Open SIM/LIVE position symbols remain in the focused roster.
    #[arg(long)]
    position_pins_file: Option<PathBuf>,
    /// Optional research-only pin publication. These symbols never enter operating position pins.
    #[arg(long)]
    research_pins_file: Option<PathBuf>,
    /// Optional state directory published by the read-only `TastyCast` sidecar.
    #[arg(long)]
    tastycast_state_dir: Option<PathBuf>,
    /// Optional shared, bounded archive of completed SIM trades used for cross-session research.
    #[arg(long)]
    research_trade_ledger_file: Option<PathBuf>,
    /// Optional immutable V3.1 analytical-versus-challenger evidence report. It is displayed as
    /// research evidence only and cannot grant execution or promotion authority.
    #[arg(long)]
    strike_model_evidence_file: Option<PathBuf>,
    /// Optional qualified compatibility activation. Missing or invalid artifacts fail closed to
    /// shadow-only observation.
    #[arg(long)]
    forecast_compatibility_activation: Option<PathBuf>,
    /// Optional loopback operator-command inbox. When absent, the control plane is read-only.
    #[arg(long)]
    operator_inbox: Option<PathBuf>,
    /// Zero runs until interrupted. A finite value is useful for controlled smoke tests.
    #[arg(long, default_value_t = 0)]
    duration_seconds: u64,
}

const LIVE_OPTION_HISTORY_LIMIT: usize = 96;
const LIVE_OPTION_SLIPPAGE_PER_SHARE: f64 = 0.01;
const LIVE_OPTION_ENTRY_FEE_MICROS: i64 = 1_000_000;
const LIVE_OPTION_EXIT_FEE_MICROS: i64 = 1_000_000;
const SIM_POSITION_HISTORY_LIMIT: usize = 72;
const SIM_POSITION_MARK_BUCKET_SECONDS: i64 = 5;
const SIM_ENTRY_COMMISSION_MICROS_PER_CONTRACT: i64 = 650_000;
const SIM_ENTRY_FIXED_ORDER_FEE_MICROS: i64 = 100_000;
const LIVE_TAIL_THRESHOLD_SECONDS: i64 = 5;
const RECOVERY_PREDICTION_WARMUP_SECONDS: i64 = 60;
const UI_RECOVERY_MOVER_WINDOW_SECONDS: i64 = 600;

const OPERATING_POLICY_BUNDLE_VERSION: &str = "TASTY6_OPERATING_POLICY_BUNDLE_V1";
const SIM_EXECUTION_POLICY_VERSION: &str = "TASTY6_SIM_EXECUTION_POLICY_V1";
const POSITION_POLICY_VERSION: &str = "TASTY6_POSITION_POLICY_FIXED_CONTROL_V1";
const OPTION_AUTHORITY_POLICY_VERSION: &str = "TASTY6_OPTION_AUTHORITY_STRICT_V1";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct SimExecutionPolicy {
    policy_version: String,
    minimum_modeled_probability_profit: f64,
    minimum_expected_pnl_micros: f64,
    minimum_return_on_risk: f64,
    minimum_liquidity_score: f64,
    maximum_fill_uncertainty_bps: i64,
    maximum_candidate_loss_micros: i64,
    maximum_total_defined_risk_micros: i64,
    maximum_open_positions: usize,
    maximum_daily_selected_orders: u64,
    maximum_daily_loss_micros: i64,
    symbol_cooldown_seconds: i64,
    minimum_liquidation_buffer_return_on_risk: f64,
}

impl Default for SimExecutionPolicy {
    fn default() -> Self {
        Self {
            policy_version: SIM_EXECUTION_POLICY_VERSION.to_owned(),
            minimum_modeled_probability_profit: 0.55,
            minimum_expected_pnl_micros: 0.0,
            minimum_return_on_risk: 0.05,
            minimum_liquidity_score: 40.0,
            maximum_fill_uncertainty_bps: 1_500,
            maximum_candidate_loss_micros: 500_000_000,
            maximum_total_defined_risk_micros: 2_000_000_000,
            maximum_open_positions: 5,
            maximum_daily_selected_orders: 12,
            maximum_daily_loss_micros: 500_000_000,
            symbol_cooldown_seconds: 900,
            minimum_liquidation_buffer_return_on_risk: -0.15,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
struct OperatingPolicyBundle {
    bundle_version: &'static str,
    forecast_acceptance_version: &'static str,
    option_authority_version: &'static str,
    compatibility_version: String,
    qualification_version: &'static str,
    sim_execution: SimExecutionPolicy,
    fill_version: &'static str,
    position_version: &'static str,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct OperatorCommand {
    schema_version: u16,
    command_id: String,
    issued_at: DateTime<Utc>,
    run_id: String,
    command: String,
    target_id: Option<String>,
    reason: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct OperatorCommandAudit {
    command: OperatorCommand,
    processed_at: DateTime<Utc>,
    disposition: String,
    detail: String,
    broker_write_capability: &'static str,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct LiveSelectedContract {
    underlying_symbol: String,
    expiration: String,
    days_to_expiration: i32,
    right: OptionRight,
    strike: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct LiveTimedFields {
    received_at: DateTime<Utc>,
    source_at: Option<DateTime<Utc>>,
    timestamp_basis: String,
    fields: Value,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct LiveContractHistory {
    quotes: VecDeque<LiveTimedFields>,
    greeks: VecDeque<LiveTimedFields>,
}

struct LiveOptionProjection {
    contracts: ContractUiProjection,
    spreads: tasty6_options::SpreadUiProjection,
    strategy_opportunities: Vec<tasty6_options::StrategyOpportunityUiView>,
    simulation_spread_evaluations: Vec<SpreadEvaluation>,
    counterfactual_spread_evaluations: Vec<CounterfactualCandidate>,
    forecast_compatibility: Option<ForecastCompatibilitySummary>,
    timings: OptionPassTimings,
}

#[derive(Clone, Debug)]
struct CounterfactualCandidate {
    compatibility_id: String,
    candidate: SpreadCandidate,
    sampling: CounterfactualSamplingMetadata,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CounterfactualSamplingMetadata {
    campaign_id: String,
    eligible_rejected_count: u64,
    eligible_stratum_count: u64,
    sampled_count: u64,
    inclusion_probability: f64,
    sampling_policy_version: String,
    sampling_hash: String,
    structure_family: String,
    barrier_distance_bucket: String,
    objective: String,
}

fn counterfactual_objective_name(objective: CompatibilityObjective) -> &'static str {
    match objective {
        CompatibilityObjective::ReachEconomicBreakeven => "REACH_ECONOMIC_BREAKEVEN",
        CompatibilityObjective::DefendEconomicBreakeven => "DEFEND_ECONOMIC_BREAKEVEN",
    }
}

fn counterfactual_distance_bucket(distance: Option<f64>) -> String {
    let Some(distance) = distance else {
        return "UNAVAILABLE".to_owned();
    };
    format!("{:.1}SIGMA", (distance * 2.0).round() / 2.0)
}

/// Selects a reproducible bounded research population without relying on candidate-ID ordering.
/// When both economic objectives are present, each receives one slot. Otherwise the two lowest
/// campaign-keyed hashes are retained from the available objective stratum.
#[allow(clippy::cast_precision_loss)]
fn select_counterfactual_samples(
    summary: &ForecastCompatibilitySummary,
) -> BTreeMap<String, CounterfactualSamplingMetadata> {
    let eligible = summary
        .evidence
        .iter()
        .filter(|item| {
            item.research_eligible
                && !matches!(item.structure_kind.as_str(), "LONG_CALL" | "LONG_PUT")
                && matches!(
                    item.disposition,
                    CompatibilityDisposition::ShadowReject | CompatibilityDisposition::Reject
                )
        })
        .collect::<Vec<_>>();
    let eligible_count = u64::try_from(eligible.len()).unwrap_or(u64::MAX);
    let mut strata = BTreeMap::<&'static str, Vec<_>>::new();
    for item in eligible {
        strata
            .entry(counterfactual_objective_name(item.objective))
            .or_default()
            .push(item);
    }
    for items in strata.values_mut() {
        items.sort_by_key(|item| {
            let input = format!(
                "{STRIKE_CAMPAIGN_ID}|{}|{}|{COUNTERFACTUAL_SAMPLING_POLICY_VERSION}",
                item.forecast_id, item.compatibility_id
            );
            hex::encode(Sha256::digest(input.as_bytes()))
        });
    }
    let slots_per_stratum = if strata.len() > 1 { 1 } else { 2 };
    let sampled_count = strata
        .values()
        .map(|items| items.len().min(slots_per_stratum))
        .sum::<usize>()
        .min(MAX_COUNTERFACTUAL_CANDIDATES_PER_FORECAST);
    let mut selected = BTreeMap::new();
    for (objective, items) in strata {
        let stratum_count = items.len();
        let take = stratum_count
            .min(slots_per_stratum)
            .min(MAX_COUNTERFACTUAL_CANDIDATES_PER_FORECAST.saturating_sub(selected.len()));
        for item in items.into_iter().take(take) {
            let hash_input = format!(
                "{STRIKE_CAMPAIGN_ID}|{}|{}|{COUNTERFACTUAL_SAMPLING_POLICY_VERSION}",
                item.forecast_id, item.compatibility_id
            );
            let sampling_hash = hex::encode(Sha256::digest(hash_input.as_bytes()));
            selected.insert(
                item.candidate_id.clone(),
                CounterfactualSamplingMetadata {
                    campaign_id: STRIKE_CAMPAIGN_ID.to_owned(),
                    eligible_rejected_count: eligible_count,
                    eligible_stratum_count: u64::try_from(stratum_count).unwrap_or(u64::MAX),
                    sampled_count: u64::try_from(sampled_count).unwrap_or(u64::MAX),
                    inclusion_probability: take as f64 / stratum_count as f64,
                    sampling_policy_version: COUNTERFACTUAL_SAMPLING_POLICY_VERSION.to_owned(),
                    sampling_hash,
                    structure_family: item.structure_kind.clone(),
                    barrier_distance_bucket: counterfactual_distance_bucket(
                        item.primary_barrier
                            .as_ref()
                            .map(|barrier| barrier.normalized_distance),
                    ),
                    objective: objective.to_owned(),
                },
            );
        }
    }
    selected
}

struct SimulationEvidence {
    symbol: String,
    probability_up: Option<f64>,
    evaluations: Vec<SpreadEvaluation>,
    counterfactuals: Vec<CounterfactualCandidate>,
    forecast_accepted: bool,
}

#[derive(Clone, Copy, Debug, Default)]
struct OptionPassTimings {
    surface_prepare: Duration,
    scenario_set: Duration,
    contract_projection: Duration,
    spread_generation: Duration,
    spread_evaluation: Duration,
    strategy_projection: Duration,
}

#[derive(Default)]
struct ProjectionWriter {
    digests: BTreeMap<PathBuf, [u8; 32]>,
    files_written: u64,
    unchanged_skipped: u64,
    bytes_written: u64,
}

#[derive(Serialize)]
struct RuntimeCheckpointRef<'a> {
    schema_version: u16,
    code_version: &'a str,
    runtime_config_hash: &'a ConfigHash,
    source_journal: &'a str,
    source_device: u64,
    source_inode: u64,
    source_offset: u64,
    checkpointed_at: DateTime<Utc>,
    primary_symbol: &'a str,
    snapshot_builder: &'a SnapshotBuilder,
    latest_snapshot: &'a Option<MarketSnapshot>,
    option_surfaces: &'a LiveOptionSurfaces,
    simulation: &'a LiveSimulationRuntime,
    mover_engine: &'a MoverEngine,
    tracker: &'a DailyMoverTracker,
    builders: &'a BTreeMap<String, ReplayUiProjectionBuilder>,
    prices: &'a BTreeMap<String, VecDeque<PriceSample>>,
    prediction_ticks: &'a BTreeMap<String, i64>,
    last_prediction_frames: &'a BTreeMap<(String, String, u32), DateTime<Utc>>,
    focused_symbols: &'a BTreeSet<String>,
    visible_mover_symbols: &'a BTreeSet<String>,
    derived_sequence: u64,
    source_records: u64,
    mover_observations: u64,
    prediction_dispositions: u64,
    predictions: u64,
    simulation_events: u64,
    position_updates: u64,
    compatibility_observations: u64,
    last_compatibility_forecasts: &'a BTreeMap<String, String>,
    last_snapshot_at: Option<DateTime<Utc>>,
    last_session_id: Option<SessionId>,
    recovering_from_source_history: bool,
    recovery_mover_events_suppressed: u64,
    recovery_prediction_events_suppressed: u64,
    recovery_source_events_skipped: u64,
    recovery_tick_buckets: &'a BTreeMap<(String, String), i64>,
}

#[derive(Deserialize)]
struct RuntimeCheckpoint {
    schema_version: u16,
    code_version: String,
    runtime_config_hash: ConfigHash,
    source_journal: String,
    source_device: u64,
    source_inode: u64,
    source_offset: u64,
    checkpointed_at: DateTime<Utc>,
    primary_symbol: String,
    snapshot_builder: SnapshotBuilder,
    latest_snapshot: Option<MarketSnapshot>,
    option_surfaces: LiveOptionSurfaces,
    simulation: LiveSimulationRuntime,
    mover_engine: MoverEngine,
    tracker: DailyMoverTracker,
    builders: BTreeMap<String, ReplayUiProjectionBuilder>,
    prices: BTreeMap<String, VecDeque<PriceSample>>,
    prediction_ticks: BTreeMap<String, i64>,
    last_prediction_frames: BTreeMap<(String, String, u32), DateTime<Utc>>,
    focused_symbols: BTreeSet<String>,
    visible_mover_symbols: BTreeSet<String>,
    derived_sequence: u64,
    source_records: u64,
    mover_observations: u64,
    prediction_dispositions: u64,
    predictions: u64,
    simulation_events: u64,
    position_updates: u64,
    compatibility_observations: u64,
    last_compatibility_forecasts: BTreeMap<String, String>,
    last_snapshot_at: Option<DateTime<Utc>>,
    last_session_id: Option<SessionId>,
    recovering_from_source_history: bool,
    recovery_mover_events_suppressed: u64,
    recovery_prediction_events_suppressed: u64,
    recovery_source_events_skipped: u64,
    recovery_tick_buckets: BTreeMap<(String, String), i64>,
}

impl ProjectionWriter {
    fn write_json(&mut self, path: &Path, value: &impl Serialize) -> Result<()> {
        // Projection files are a machine transport, not an audit ledger. Compact encoding reduces
        // serialization time, disk amplification, and SSE bytes without changing the contract.
        let bytes = serde_json::to_vec(value)?;
        let digest: [u8; 32] = Sha256::digest(&bytes).into();
        if self.digests.get(path) == Some(&digest) {
            self.unchanged_skipped = self.unchanged_skipped.saturating_add(1);
            return Ok(());
        }
        let parent = path.parent().context("output path has no parent")?;
        fs::create_dir_all(parent)?;
        let partial = path.with_extension("partial");
        fs::write(&partial, &bytes)?;
        fs::rename(partial, path)?;
        self.digests.insert(path.to_owned(), digest);
        self.files_written = self.files_written.saturating_add(1);
        self.bytes_written = self
            .bytes_written
            .saturating_add(u64::try_from(bytes.len()).unwrap_or(u64::MAX));
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct RuntimeOrderEvidence {
    symbol: String,
    candidate: SpreadCandidate,
    evaluation: SpreadEvaluation,
    events: Vec<SimExecutionEvent>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct RuntimePositionEvidence {
    position: ManagedPosition,
    policy: PositionPolicy,
    latest: Option<PositionUpdate>,
    history: VecDeque<UiPositionMark>,
    entry_probability_profit: f64,
    current_probability_profit: f64,
    probability_target: f64,
    probability_stop: f64,
    probability_updated_at: DateTime<Utc>,
    last_manager_second: Option<i64>,
    management_blocked_since: Option<DateTime<Utc>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct ResearchTradeLeg {
    contract_id: String,
    action: String,
    side: String,
    strike_micros: i64,
    quantity: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct ResearchTradeProjection {
    trade_id: String,
    trading_date: String,
    symbol: String,
    structure: String,
    status: String,
    result: String,
    quantity: i32,
    opened_at: DateTime<Utc>,
    closed_at: Option<DateTime<Utc>>,
    duration_seconds: Option<i64>,
    entry_cash_flow_micros: i64,
    exit_cash_flow_micros: Option<i64>,
    pnl_micros: Option<i64>,
    maximum_loss_micros: i64,
    return_on_defined_risk: Option<f64>,
    entry_probability_profit: f64,
    exit_probability_profit: Option<f64>,
    exit_trigger: Option<String>,
    fees_micros: Option<i64>,
    prediction_id: String,
    candidate_id: String,
    policy_version: String,
    legs: Vec<ResearchTradeLeg>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct ResearchTradeArchive {
    schema_version: u16,
    trades: Vec<ResearchTradeProjection>,
}

#[derive(Clone, Debug, Serialize)]
struct ResearchDailySummary {
    trading_date: String,
    filled_trades: u64,
    completed_trades: u64,
    open_trades: u64,
    wins: u64,
    losses: u64,
    win_rate: Option<f64>,
    realized_pnl_micros: i64,
    expectancy_micros: Option<f64>,
    maximum_drawdown_micros: i64,
    total_fees_micros: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct CounterfactualOrderEvidence {
    compatibility_id: String,
    candidate: SpreadCandidate,
    #[serde(default)]
    sampling: CounterfactualSamplingMetadata,
    events: Vec<SimExecutionEvent>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct CounterfactualPositionEvidence {
    compatibility_id: String,
    position: ManagedPosition,
    #[serde(default)]
    sampling: CounterfactualSamplingMetadata,
    last_manager_second: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CounterfactualTradeOutcome {
    schema_version: u16,
    counterfactual_id: String,
    compatibility_id: String,
    candidate_id: String,
    prediction_id: String,
    symbol: String,
    structure: String,
    opened_at: DateTime<Utc>,
    closed_at: DateTime<Utc>,
    realized_pnl_micros: i64,
    return_on_risk: f64,
    result: String,
    censored: bool,
    censor_reason: Option<String>,
    exit_trigger: Option<ExitTrigger>,
    maximum_loss_micros: i64,
    policy_version: String,
    sampling_policy: String,
    sampling: CounterfactualSamplingMetadata,
    authority: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct CounterfactualRuntime {
    exchange: SimExchange,
    manager: PositionManager,
    orders: BTreeMap<SimulationOrderId, CounterfactualOrderEvidence>,
    positions: BTreeMap<String, CounterfactualPositionEvidence>,
    opened_orders: BTreeSet<SimulationOrderId>,
    seen_compatibility_ids: BTreeSet<String>,
    pending_outcomes: Vec<CounterfactualTradeOutcome>,
    submitted: u64,
    filled: u64,
    completed: u64,
    #[serde(default)]
    censored: u64,
}

fn simulation_fill_policy(policy_version: &str) -> SimFillPolicy {
    SimFillPolicy {
        policy_version: policy_version.to_owned(),
        acknowledgement_latency_ms: 10,
        minimum_fill_latency_ms: 25,
        maximum_quote_age_ms: 2_000,
        slippage_micros_per_leg: 5_000,
        commission_micros_per_contract: 650_000,
        fixed_order_fee_micros: 100_000,
        liquidity_participation_bps: 1_000,
        maximum_units_per_quote: 2,
        maximum_order_quantity: 2,
    }
}

fn default_counterfactual_runtime() -> CounterfactualRuntime {
    CounterfactualRuntime {
        exchange: SimExchange::new(simulation_fill_policy(
            "counterfactual_conservative_natural_side_v1",
        ))
        .expect("built-in counterfactual fill policy is valid"),
        manager: PositionManager::default(),
        orders: BTreeMap::new(),
        positions: BTreeMap::new(),
        opened_orders: BTreeSet::new(),
        seen_compatibility_ids: BTreeSet::new(),
        pending_outcomes: Vec::new(),
        submitted: 0,
        filled: 0,
        completed: 0,
        censored: 0,
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct LiveSimulationRuntime {
    #[serde(default)]
    execution_policy: SimExecutionPolicy,
    #[serde(default)]
    new_entries_paused: bool,
    #[serde(default)]
    funnel_counts: BTreeMap<String, u64>,
    #[serde(default)]
    forced_position_ids: BTreeSet<String>,
    exchange: SimExchange,
    manager: PositionManager,
    quotes: BTreeMap<String, SimMarketQuote>,
    underlying_prices: BTreeMap<String, i64>,
    orders: BTreeMap<SimulationOrderId, RuntimeOrderEvidence>,
    positions: BTreeMap<String, RuntimePositionEvidence>,
    pending_symbols: BTreeSet<String>,
    last_selected_at: BTreeMap<String, DateTime<Utc>>,
    opened_orders: BTreeSet<SimulationOrderId>,
    last_market_at: Option<DateTime<Utc>>,
    selected_orders: u64,
    filled_orders: u64,
    #[serde(default)]
    selection_rejections: BTreeMap<String, u64>,
    closed_pnls: Vec<i64>,
    total_fees_micros: i64,
    pending_execution_events: Vec<SimExecutionEvent>,
    pending_position_updates: Vec<PositionUpdate>,
    #[serde(default = "default_counterfactual_runtime")]
    counterfactual: CounterfactualRuntime,
}

impl LiveSimulationRuntime {
    fn new(execution_policy: SimExecutionPolicy) -> Result<Self> {
        Ok(Self {
            execution_policy,
            new_entries_paused: false,
            funnel_counts: BTreeMap::new(),
            forced_position_ids: BTreeSet::new(),
            exchange: SimExchange::new(simulation_fill_policy(
                "conservative_natural_side_live_sim_v1",
            ))?,
            manager: PositionManager::default(),
            quotes: BTreeMap::new(),
            underlying_prices: BTreeMap::new(),
            orders: BTreeMap::new(),
            positions: BTreeMap::new(),
            pending_symbols: BTreeSet::new(),
            last_selected_at: BTreeMap::new(),
            opened_orders: BTreeSet::new(),
            last_market_at: None,
            selected_orders: 0,
            filled_orders: 0,
            selection_rejections: BTreeMap::new(),
            closed_pnls: Vec::new(),
            total_fees_micros: 0,
            pending_execution_events: Vec::new(),
            pending_position_updates: Vec::new(),
            counterfactual: default_counterfactual_runtime(),
        })
    }

    fn observe_market_event(&mut self, event: &EventEnvelope) -> Result<()> {
        if self
            .last_market_at
            .is_some_and(|prior| event.decision_timestamp < prior)
        {
            return Ok(());
        }
        self.last_market_at = Some(event.decision_timestamp);
        if event.event_type == "OPTION_SUBSCRIPTION_CHANGED" {
            if event.payload.get("state").and_then(Value::as_str) == Some("UNSUBSCRIBED")
                && let Some(underlying) = event
                    .payload
                    .get("underlying_symbol")
                    .and_then(Value::as_str)
            {
                self.censor_counterfactual_symbol(
                    &underlying.to_ascii_uppercase(),
                    event.decision_timestamp,
                );
            }
            let protected = self
                .positions
                .values()
                .filter(|state| state.position.status != PositionStatus::Closed)
                .flat_map(|state| state.position.legs.iter().map(|leg| leg.symbol.as_str()))
                .collect::<BTreeSet<_>>();
            if let Some(removed) = event.payload.get("remove").and_then(Value::as_array) {
                for symbol in removed.iter().filter_map(Value::as_str) {
                    if !protected.contains(symbol) {
                        self.quotes.remove(symbol);
                    }
                }
            }
        }
        if matches!(event.event_type.as_str(), "MARKET_QUOTE" | "MARKET_TRADE")
            && let Some(symbol) = event.payload.get("symbol").and_then(Value::as_str)
            && let Some(price) = market_price(event)
        {
            self.underlying_prices
                .insert(symbol.to_ascii_uppercase(), dollars_to_micros(price)?);
        }
        let (events, counterfactual_events) = if let Some(quote) = sim_market_quote(event)? {
            self.quotes.insert(quote.symbol.clone(), quote.clone());
            (
                self.exchange.on_quote(quote.clone())?,
                self.counterfactual.exchange.on_quote(quote)?,
            )
        } else {
            (
                self.exchange.advance_time(event.decision_timestamp)?,
                self.counterfactual
                    .exchange
                    .advance_time(event.decision_timestamp)?,
            )
        };
        self.consume_execution_events(events)?;
        self.consume_counterfactual_events(counterfactual_events)?;
        self.mark_open_positions(event.decision_timestamp)?;
        self.mark_counterfactual_positions(event.decision_timestamp)?;
        Ok(())
    }

    fn consider(
        &mut self,
        symbol: &str,
        probability_up: Option<f64>,
        evaluations: &[SpreadEvaluation],
        forecast_accepted: bool,
    ) -> Result<()> {
        self.refresh_position_probabilities(evaluations);
        if self.new_entries_paused {
            self.record_selection_rejection("OPERATOR_PAUSED_NEW_ENTRIES");
            return Ok(());
        }
        if !forecast_accepted {
            self.increment_funnel("FORECAST_REJECTED", 1);
            self.record_selection_rejection("FORECAST_NOT_ACCEPTED");
            return Ok(());
        }
        self.increment_funnel("FORECAST_ACCEPTED", 1);
        self.increment_funnel(
            "OPTION_EVALUATIONS",
            u64::try_from(evaluations.len()).unwrap_or(u64::MAX),
        );
        if self.pending_symbols.contains(symbol)
            || self.positions.values().any(|state| {
                state.position.symbol == symbol && state.position.status != PositionStatus::Closed
            })
        {
            self.record_selection_rejection("SYMBOL_ALREADY_PENDING_OR_OPEN");
            return Ok(());
        }
        let Some(at) = self.last_market_at else {
            return Ok(());
        };
        let open_positions = self
            .positions
            .values()
            .filter(|state| state.position.status != PositionStatus::Closed)
            .collect::<Vec<_>>();
        if open_positions.len() >= self.execution_policy.maximum_open_positions {
            self.record_selection_rejection("MAXIMUM_OPEN_POSITIONS_REACHED");
            return Ok(());
        }
        if self.selected_orders >= self.execution_policy.maximum_daily_selected_orders {
            self.record_selection_rejection("DAILY_ORDER_LIMIT_REACHED");
            return Ok(());
        }
        if self.closed_pnls.iter().copied().sum::<i64>()
            <= -self.execution_policy.maximum_daily_loss_micros
        {
            self.record_selection_rejection("DAILY_LOSS_LIMIT_REACHED");
            return Ok(());
        }
        let current_defined_risk = open_positions
            .iter()
            .map(|state| state.position.maximum_loss_micros)
            .sum::<i64>();
        if self.last_selected_at.get(symbol).is_some_and(|prior| {
            at - *prior < ChronoDuration::seconds(self.execution_policy.symbol_cooldown_seconds)
        }) {
            self.record_selection_rejection("SYMBOL_COOLDOWN_ACTIVE");
            return Ok(());
        }
        let Some(probability_up) = probability_up else {
            self.record_selection_rejection("DIRECTION_PROBABILITY_UNAVAILABLE");
            return Ok(());
        };
        let bullish = probability_up >= 0.5;
        let direction_matches = |kind: SpreadKind| {
            matches!(kind, SpreadKind::BullCallDebit | SpreadKind::BullPutCredit) == bullish
        };
        let score = |evaluation: &SpreadEvaluation| {
            evaluation.probability_profit + evaluation.probability_target
                - evaluation.probability_stop
                + evaluation.expected_return_on_risk.clamp(-1.0, 1.0)
                + evaluation.candidate.liquidity_score / 100.0
        };
        let mut eligible = Vec::new();
        for evaluation in evaluations {
            let reason = if !direction_matches(evaluation.candidate.kind) {
                Some("FORECAST_DIRECTION_MISMATCH")
            } else if evaluation.expected_pnl_micros
                <= self.execution_policy.minimum_expected_pnl_micros
            {
                Some("NON_POSITIVE_EXPECTED_PNL")
            } else if evaluation.probability_profit
                < self.execution_policy.minimum_modeled_probability_profit
            {
                Some("MODELED_POP_BELOW_LIMIT")
            } else if evaluation.expected_return_on_risk
                < self.execution_policy.minimum_return_on_risk
            {
                Some("EXPECTED_RETURN_ON_RISK_BELOW_LIMIT")
            } else if evaluation.candidate.max_loss_micros
                > self.execution_policy.maximum_candidate_loss_micros
            {
                Some("CANDIDATE_MAXIMUM_LOSS_ABOVE_LIMIT")
            } else if current_defined_risk.saturating_add(evaluation.candidate.max_loss_micros)
                > self.execution_policy.maximum_total_defined_risk_micros
            {
                Some("PORTFOLIO_DEFINED_RISK_LIMIT_REACHED")
            } else if evaluation.candidate.liquidity_score
                < self.execution_policy.minimum_liquidity_score
            {
                Some("LIQUIDITY_BELOW_LIMIT")
            } else if evaluation
                .candidate
                .fill_uncertainty_micros
                .saturating_mul(10_000)
                > evaluation
                    .candidate
                    .max_loss_micros
                    .saturating_mul(self.execution_policy.maximum_fill_uncertainty_bps)
            {
                Some("FILL_UNCERTAINTY_ABOVE_LIMIT")
            } else {
                None
            };
            if let Some(reason) = reason {
                self.record_selection_rejection(reason);
            } else {
                eligible.push(evaluation);
            }
        }
        let Some(selected) = eligible
            .into_iter()
            .max_by(|left, right| score(left).total_cmp(&score(right)))
            .cloned()
        else {
            self.record_selection_rejection("NO_ELIGIBLE_CANDIDATE");
            return Ok(());
        };
        let slippage = 10_000_i64;
        let limit = match selected.candidate.price_effect {
            PriceEffect::Debit => selected
                .candidate
                .entry_price_micros
                .saturating_add(slippage),
            PriceEffect::Credit => selected
                .candidate
                .entry_price_micros
                .saturating_sub(slippage),
        };
        if limit <= 0 {
            self.record_selection_rejection("NON_POSITIVE_LIMIT_PRICE");
            return Ok(());
        }
        let Some(immediate_return_on_risk) = conservative_entry_liquidation_return_on_risk(
            &selected.candidate,
            &self.quotes,
            limit,
            at,
        ) else {
            self.record_selection_rejection("ENTRY_LIQUIDATION_MARK_UNAVAILABLE");
            return Ok(());
        };
        if immediate_return_on_risk
            <= self
                .execution_policy
                .minimum_liquidation_buffer_return_on_risk
        {
            self.record_selection_rejection("ENTRY_LIQUIDATION_TOO_CLOSE_TO_STOP");
            return Ok(());
        }
        let request = spread_order_request(
            &selected.candidate,
            MoverObservationId::derived(&format!("live-sim/{symbol}/{at}")),
            at,
            1,
            limit,
            5_000,
            "conservative_natural_side_live_sim_v1",
        );
        let order_id = request.order_id;
        let events = self.exchange.submit(request)?;
        self.orders.insert(
            order_id,
            RuntimeOrderEvidence {
                symbol: symbol.to_owned(),
                candidate: selected.candidate.clone(),
                evaluation: selected,
                events: Vec::new(),
            },
        );
        self.pending_symbols.insert(symbol.to_owned());
        self.last_selected_at.insert(symbol.to_owned(), at);
        self.selected_orders = self.selected_orders.saturating_add(1);
        self.increment_funnel("SELECTED", 1);
        self.consume_execution_events(events)?;
        Ok(())
    }

    fn increment_funnel(&mut self, stage: &str, amount: u64) {
        let count = self.funnel_counts.entry(stage.to_owned()).or_default();
        *count = count.saturating_add(amount);
    }

    fn consider_counterfactuals(&mut self, candidates: &[CounterfactualCandidate]) -> Result<()> {
        let Some(at) = self.last_market_at else {
            return Ok(());
        };
        for item in candidates {
            let pending_orders = self
                .counterfactual
                .orders
                .keys()
                .filter(|order_id| !self.counterfactual.opened_orders.contains(order_id))
                .count();
            if self.counterfactual.seen_compatibility_ids.len() >= MAX_COUNTERFACTUAL_SEEN
                || pending_orders + self.counterfactual.positions.len()
                    >= MAX_COUNTERFACTUAL_OPEN_OR_PENDING
                || !self
                    .counterfactual
                    .seen_compatibility_ids
                    .insert(item.compatibility_id.clone())
            {
                continue;
            }
            let candidate = &item.candidate;
            let limit = match candidate.price_effect {
                PriceEffect::Debit => candidate.entry_price_micros.saturating_add(10_000),
                PriceEffect::Credit => candidate.entry_price_micros.saturating_sub(10_000),
            };
            if limit <= 0 {
                continue;
            }
            let request = spread_order_request(
                candidate,
                MoverObservationId::derived(&format!(
                    "compatibility-counterfactual/{}/{}",
                    item.compatibility_id, at
                )),
                at,
                1,
                limit,
                5_000,
                "counterfactual_conservative_natural_side_v1",
            );
            let order_id = request.order_id;
            let events = self.counterfactual.exchange.submit(request)?;
            self.counterfactual.orders.insert(
                order_id,
                CounterfactualOrderEvidence {
                    compatibility_id: item.compatibility_id.clone(),
                    candidate: candidate.clone(),
                    sampling: item.sampling.clone(),
                    events: Vec::new(),
                },
            );
            self.counterfactual.submitted = self.counterfactual.submitted.saturating_add(1);
            self.consume_counterfactual_events(events)?;
        }
        Ok(())
    }

    fn consume_counterfactual_events(&mut self, events: Vec<SimExecutionEvent>) -> Result<()> {
        let order_ids = events
            .iter()
            .map(|event| event.order_id)
            .collect::<BTreeSet<_>>();
        for event in events {
            if let Some(order) = self.counterfactual.orders.get_mut(&event.order_id) {
                order.events.push(event);
            }
        }
        for order_id in order_ids {
            let Some(order) = self.counterfactual.orders.get(&order_id) else {
                continue;
            };
            let execution = reconstruct_execution(&order.events)?;
            if matches!(
                execution.state,
                OrderState::Rejected | OrderState::Cancelled | OrderState::Expired
            ) {
                self.counterfactual.orders.remove(&order_id);
                continue;
            }
            if execution.state != OrderState::Filled
                || !self.counterfactual.opened_orders.insert(order_id)
            {
                continue;
            }
            let opened_at = order
                .events
                .last()
                .map_or_else(Utc::now, |event| event.occurred_at);
            let policy = PositionPolicy {
                policy_version: COUNTERFACTUAL_POLICY_VERSION.to_owned(),
                profit_target_return_on_risk: Some(0.30),
                stop_loss_return_on_risk: Some(-0.20),
                invalidation: None,
                time_exit_at: Some(opened_at + ChronoDuration::minutes(15)),
                expiration_exit_at: None,
                maximum_mark_age_ms: 2_000,
            };
            let position = simulated_position_from_fill(
                &execution,
                &order.candidate,
                opened_at,
                &policy.policy_version,
            )?;
            self.counterfactual.manager.open(position.clone(), policy)?;
            self.counterfactual.positions.insert(
                position.position_id.clone(),
                CounterfactualPositionEvidence {
                    compatibility_id: order.compatibility_id.clone(),
                    position,
                    sampling: order.sampling.clone(),
                    last_manager_second: None,
                },
            );
            self.counterfactual.filled = self.counterfactual.filled.saturating_add(1);
        }
        Ok(())
    }

    fn mark_counterfactual_positions(&mut self, at: DateTime<Utc>) -> Result<()> {
        let open_ids = self
            .counterfactual
            .positions
            .iter()
            .filter(|(_, state)| state.position.status != PositionStatus::Closed)
            .map(|(position_id, _)| position_id.clone())
            .collect::<Vec<_>>();
        for position_id in open_ids {
            let Some(state) = self.counterfactual.positions.get(&position_id) else {
                continue;
            };
            if state.last_manager_second == Some(at.timestamp()) {
                continue;
            }
            let Some((close_cash_flow_micros, source_timestamp)) =
                position_close_cash_flow(&state.position, &self.quotes)
            else {
                continue;
            };
            let underlying_price_micros = self
                .underlying_prices
                .get(&state.position.symbol)
                .copied()
                .unwrap_or_default();
            if underlying_price_micros <= 0 {
                continue;
            }
            let age_ms = (at - source_timestamp).num_milliseconds();
            let health = if (0..=2_000).contains(&age_ms) {
                MarkHealth::Healthy
            } else {
                MarkHealth::Stale
            };
            let update = self.counterfactual.manager.apply_mark(PositionMark {
                position_id: position_id.clone(),
                snapshot_id: SnapshotId::derived(&format!(
                    "counterfactual-position-mark/{position_id}/{at}"
                )),
                marked_at: at,
                source_timestamp,
                close_cash_flow_micros,
                exit_fees_micros: state.position.exit_fees_micros,
                underlying_price_micros,
                health,
                signal_valid: None,
                portfolio_risk_exit: false,
            })?;
            let state = self
                .counterfactual
                .positions
                .get_mut(&position_id)
                .context("counterfactual position disappeared during mark")?;
            state.position = update.position.clone();
            state.last_manager_second = Some(at.timestamp());
            if state.position.status == PositionStatus::Closed {
                let pnl = update.decision.after_cost_pnl_micros;
                self.counterfactual
                    .pending_outcomes
                    .push(CounterfactualTradeOutcome {
                        schema_version: 1,
                        counterfactual_id: format!(
                            "COUNTERFACTUAL/{}/{}",
                            state.compatibility_id, position_id
                        ),
                        compatibility_id: state.compatibility_id.clone(),
                        candidate_id: state.position.candidate_id.to_string(),
                        prediction_id: state.position.prediction_id.to_string(),
                        symbol: state.position.symbol.clone(),
                        structure: state.position.structure.clone(),
                        opened_at: state.position.opened_at,
                        closed_at: update.decision.decided_at,
                        realized_pnl_micros: pnl,
                        return_on_risk: update.decision.return_on_risk,
                        result: match pnl.cmp(&0) {
                            std::cmp::Ordering::Greater => "WIN",
                            std::cmp::Ordering::Less => "LOSS",
                            std::cmp::Ordering::Equal => "BREAKEVEN",
                        }
                        .to_owned(),
                        censored: false,
                        censor_reason: None,
                        exit_trigger: update.decision.trigger,
                        maximum_loss_micros: state.position.maximum_loss_micros,
                        policy_version: COUNTERFACTUAL_POLICY_VERSION.to_owned(),
                        sampling_policy: COUNTERFACTUAL_SAMPLING_POLICY_VERSION.to_owned(),
                        sampling: state.sampling.clone(),
                        authority: COUNTERFACTUAL_AUTHORITY.to_owned(),
                    });
                self.counterfactual.completed = self.counterfactual.completed.saturating_add(1);
            }
        }
        let closed = self
            .counterfactual
            .positions
            .iter()
            .filter(|(_, state)| state.position.status == PositionStatus::Closed)
            .map(|(position_id, state)| (position_id.clone(), state.position.candidate_id))
            .collect::<Vec<_>>();
        for (position_id, candidate_id) in closed {
            self.counterfactual.positions.remove(&position_id);
            if let Some(order_id) = self
                .counterfactual
                .orders
                .iter()
                .find(|(_, order)| order.candidate.candidate_id == candidate_id)
                .map(|(order_id, _)| *order_id)
            {
                self.counterfactual.orders.remove(&order_id);
                self.counterfactual.opened_orders.remove(&order_id);
            }
        }
        Ok(())
    }

    fn censor_counterfactual_symbol(&mut self, symbol: &str, at: DateTime<Utc>) {
        let censored = self
            .counterfactual
            .positions
            .iter()
            .filter(|(_, state)| {
                state.position.status != PositionStatus::Closed && state.position.symbol == symbol
            })
            .map(|(position_id, _)| position_id.clone())
            .collect::<Vec<_>>();
        for position_id in censored {
            let Some(state) = self.counterfactual.positions.remove(&position_id) else {
                continue;
            };
            self.counterfactual
                .pending_outcomes
                .push(CounterfactualTradeOutcome {
                    schema_version: 1,
                    counterfactual_id: format!(
                        "COUNTERFACTUAL/{}/{}",
                        state.compatibility_id, position_id
                    ),
                    compatibility_id: state.compatibility_id,
                    candidate_id: state.position.candidate_id.to_string(),
                    prediction_id: state.position.prediction_id.to_string(),
                    symbol: state.position.symbol,
                    structure: state.position.structure,
                    opened_at: state.position.opened_at,
                    closed_at: at,
                    realized_pnl_micros: 0,
                    return_on_risk: 0.0,
                    result: "CENSORED".to_owned(),
                    censored: true,
                    censor_reason: Some("RESEARCH_DATA_WITHDRAWN_ROSTER_EXIT".to_owned()),
                    exit_trigger: None,
                    maximum_loss_micros: state.position.maximum_loss_micros,
                    policy_version: COUNTERFACTUAL_POLICY_VERSION.to_owned(),
                    sampling_policy: COUNTERFACTUAL_SAMPLING_POLICY_VERSION.to_owned(),
                    sampling: state.sampling,
                    authority: COUNTERFACTUAL_AUTHORITY.to_owned(),
                });
            self.counterfactual.censored = self.counterfactual.censored.saturating_add(1);
            if let Some(order_id) = self
                .counterfactual
                .orders
                .iter()
                .find(|(_, order)| order.candidate.candidate_id == state.position.candidate_id)
                .map(|(order_id, _)| *order_id)
            {
                self.counterfactual.orders.remove(&order_id);
                self.counterfactual.opened_orders.remove(&order_id);
            }
        }
    }

    fn record_selection_rejection(&mut self, reason: &str) {
        let count = self
            .selection_rejections
            .entry(reason.to_owned())
            .or_default();
        *count = count.saturating_add(1);
    }

    fn cancel_pending_order(&mut self, target_id: &str, at: DateTime<Utc>) -> Result<String> {
        let order_id = self
            .orders
            .keys()
            .find(|order_id| order_id.to_string() == target_id)
            .copied()
            .with_context(|| format!("unknown SIM order {target_id}"))?;
        let events = self.exchange.cancel(order_id, at)?;
        self.consume_execution_events(events)?;
        Ok(format!(
            "cancelled unfilled remainder of SIM order {target_id}"
        ))
    }

    fn force_close_position(&mut self, target_id: &str, at: DateTime<Utc>) -> Result<String> {
        let state = self
            .positions
            .get(target_id)
            .with_context(|| format!("unknown SIM position {target_id}"))?;
        if state.position.status == PositionStatus::Closed {
            bail!("SIM position {target_id} is already closed")
        }
        self.forced_position_ids.insert(target_id.to_owned());
        self.mark_open_positions(at)?;
        if self
            .positions
            .get(target_id)
            .is_some_and(|state| state.position.status == PositionStatus::Closed)
        {
            self.forced_position_ids.remove(target_id);
            Ok(format!("force-closed SIM position {target_id}"))
        } else {
            self.forced_position_ids.remove(target_id);
            bail!("SIM position {target_id} could not close from a fresh authoritative mark")
        }
    }

    fn prune_archived_closed_positions(&mut self) -> usize {
        let closed = self
            .positions
            .iter()
            .filter(|(_, state)| state.position.status == PositionStatus::Closed)
            .map(|(position_id, state)| (position_id.clone(), state.position.candidate_id))
            .collect::<Vec<_>>();
        let closed_candidates = closed
            .iter()
            .map(|(_, candidate_id)| *candidate_id)
            .collect::<BTreeSet<_>>();
        for (position_id, _) in &closed {
            self.positions.remove(position_id);
        }
        let closed_orders = self
            .orders
            .iter()
            .filter(|(_, order)| closed_candidates.contains(&order.candidate.candidate_id))
            .map(|(order_id, _)| *order_id)
            .collect::<Vec<_>>();
        for order_id in closed_orders {
            self.orders.remove(&order_id);
            self.opened_orders.remove(&order_id);
        }
        closed.len()
    }

    fn consume_execution_events(&mut self, events: Vec<SimExecutionEvent>) -> Result<()> {
        let order_ids = events
            .iter()
            .map(|event| event.order_id)
            .collect::<BTreeSet<_>>();
        for event in events {
            self.pending_execution_events.push(event.clone());
            if let Some(order) = self.orders.get_mut(&event.order_id) {
                order.events.push(event);
            }
        }
        for order_id in order_ids {
            let Some(order) = self.orders.get(&order_id) else {
                continue;
            };
            let execution = reconstruct_execution(&order.events)?;
            if matches!(
                execution.state,
                OrderState::Rejected | OrderState::Cancelled | OrderState::Expired
            ) {
                self.pending_symbols.remove(&order.symbol);
                continue;
            }
            if execution.state != OrderState::Filled || !self.opened_orders.insert(order_id) {
                continue;
            }
            let opened_at = order
                .events
                .last()
                .map_or_else(Utc::now, |event| event.occurred_at);
            let policy = PositionPolicy {
                policy_version: POSITION_POLICY_VERSION.to_owned(),
                profit_target_return_on_risk: Some(0.30),
                stop_loss_return_on_risk: Some(-0.20),
                invalidation: None,
                time_exit_at: Some(opened_at + ChronoDuration::minutes(15)),
                expiration_exit_at: None,
                maximum_mark_age_ms: 2_000,
            };
            let position = simulated_position_from_fill(
                &execution,
                &order.candidate,
                opened_at,
                &policy.policy_version,
            )?;
            self.manager.open(position.clone(), policy.clone())?;
            self.total_fees_micros = self
                .total_fees_micros
                .saturating_add(execution.commission_and_fees_micros);
            self.positions.insert(
                position.position_id.clone(),
                RuntimePositionEvidence {
                    position,
                    policy,
                    latest: None,
                    history: VecDeque::new(),
                    entry_probability_profit: order.evaluation.probability_profit,
                    current_probability_profit: order.evaluation.probability_profit,
                    probability_target: order.evaluation.probability_target,
                    probability_stop: order.evaluation.probability_stop,
                    probability_updated_at: opened_at,
                    last_manager_second: None,
                    management_blocked_since: None,
                },
            );
            self.pending_symbols.remove(&order.symbol);
            self.filled_orders = self.filled_orders.saturating_add(1);
            self.increment_funnel("FILLED", 1);
        }
        Ok(())
    }

    fn mark_open_positions(&mut self, at: DateTime<Utc>) -> Result<()> {
        let open_ids = self
            .positions
            .iter()
            .filter(|(_, state)| state.position.status != PositionStatus::Closed)
            .map(|(position_id, _)| position_id.clone())
            .collect::<Vec<_>>();
        for position_id in open_ids {
            let force_close = self.forced_position_ids.contains(&position_id);
            let Some(state) = self.positions.get(&position_id) else {
                continue;
            };
            // Position decisions need prompt marks, but evaluating on every market event creates
            // no additional decision quality and amplifies both CPU and evidence storage. One
            // authoritative decision per position/second is sufficient for this SIM policy.
            if !force_close && state.last_manager_second == Some(at.timestamp()) {
                continue;
            }
            let Some((close_cash_flow_micros, source_timestamp)) =
                position_close_cash_flow(&state.position, &self.quotes)
            else {
                continue;
            };
            let underlying_price_micros = self
                .underlying_prices
                .get(&state.position.symbol)
                .copied()
                .unwrap_or_default();
            if underlying_price_micros <= 0 {
                continue;
            }
            let age_ms = (at - source_timestamp).num_milliseconds();
            let health = if (0..=2_000).contains(&age_ms) {
                MarkHealth::Healthy
            } else {
                MarkHealth::Stale
            };
            let mark = PositionMark {
                position_id: position_id.clone(),
                snapshot_id: SnapshotId::derived(&format!("position-mark/{position_id}/{at}")),
                marked_at: at,
                source_timestamp,
                close_cash_flow_micros,
                exit_fees_micros: state.position.exit_fees_micros,
                underlying_price_micros,
                health,
                signal_valid: None,
                portfolio_risk_exit: force_close,
            };
            let update = self.manager.apply_mark(mark)?;
            let was_open = state.position.status != PositionStatus::Closed;
            let prior_status = state.position.status;
            let prior_action = state.latest.as_ref().map(|prior| prior.decision.action);
            let ui_mark = position_mark_ui(&update, Some(state.current_probability_profit));
            let state = self
                .positions
                .get_mut(&position_id)
                .context("runtime position disappeared during mark")?;
            let bucket = update.decision.decided_at.timestamp() / SIM_POSITION_MARK_BUCKET_SECONDS;
            let same_history_bucket = state.history.back().is_some_and(|mark| {
                mark.at.timestamp() / SIM_POSITION_MARK_BUCKET_SECONDS == bucket
            });
            if same_history_bucket {
                state.history.pop_back();
            }
            state.history.push_back(ui_mark);
            while state.history.len() > SIM_POSITION_HISTORY_LIMIT {
                state.history.pop_front();
            }
            state.position = update.position.clone();
            if update.decision.action == ManagerAction::ManagementBlocked {
                state.management_blocked_since.get_or_insert(at);
            } else {
                state.management_blocked_since = None;
            }
            state.latest = Some(update.clone());
            state.last_manager_second = Some(at.timestamp());
            let lifecycle_transition = prior_status != update.position.status
                || prior_action != Some(update.decision.action);
            // The UI retains the latest mark inside each five-second bucket. The durable journal
            // records one representative mark per bucket plus every management/status transition.
            // This keeps evidence useful without recreating the former tick-for-tick data leak.
            if !same_history_bucket || lifecycle_transition {
                self.pending_position_updates.push(update.clone());
            }
            if was_open && state.position.status == PositionStatus::Closed {
                self.closed_pnls.push(update.decision.after_cost_pnl_micros);
                self.increment_funnel("CLOSED", 1);
            }
        }
        Ok(())
    }

    fn refresh_position_probabilities(&mut self, evaluations: &[SpreadEvaluation]) {
        for state in self
            .positions
            .values_mut()
            .filter(|state| state.position.status != PositionStatus::Closed)
        {
            if let Some(evaluation) = evaluations.iter().find(|evaluation| {
                evaluation.candidate.underlying_symbol == state.position.symbol
                    && same_spread_legs(&evaluation.candidate, &state.position)
            }) {
                state.current_probability_profit = evaluation.probability_profit;
                state.probability_target = evaluation.probability_target;
                state.probability_stop = evaluation.probability_stop;
                state.probability_updated_at = evaluation
                    .outcomes
                    .first()
                    .map_or_else(Utc::now, |_| self.last_market_at.unwrap_or_else(Utc::now));
            }
        }
    }

    fn open_symbols(&self) -> BTreeSet<String> {
        self.positions
            .values()
            .filter(|state| state.position.status != PositionStatus::Closed)
            .map(|state| state.position.symbol.clone())
            .collect()
    }

    fn counterfactual_open_symbols(&self) -> BTreeSet<String> {
        self.counterfactual
            .positions
            .values()
            .filter(|state| state.position.status != PositionStatus::Closed)
            .map(|state| state.position.symbol.clone())
            .collect()
    }

    fn drain_execution_events(&mut self) -> Vec<SimExecutionEvent> {
        std::mem::take(&mut self.pending_execution_events)
    }

    fn drain_position_updates(&mut self) -> Vec<PositionUpdate> {
        std::mem::take(&mut self.pending_position_updates)
    }

    fn drain_counterfactual_outcomes(&mut self) -> Vec<CounterfactualTradeOutcome> {
        std::mem::take(&mut self.counterfactual.pending_outcomes)
    }

    fn ui_positions(&self) -> Vec<UiPosition> {
        self.positions
            .values()
            .filter(|state| state.position.status != PositionStatus::Closed)
            .filter_map(runtime_position_ui)
            .collect()
    }

    fn research_trades(&self) -> Result<Vec<ResearchTradeProjection>> {
        let mut trades = self
            .positions
            .values()
            .map(|state| {
                let position = &state.position;
                let latest = state.latest.as_ref();
                let closed = position.status == PositionStatus::Closed;
                let pnl = latest.map(|update| update.decision.after_cost_pnl_micros);
                let order = self
                    .orders
                    .values()
                    .find(|order| order.candidate.candidate_id == position.candidate_id);
                let entry_fees = order
                    .map(|order| reconstruct_execution(&order.events))
                    .transpose()?
                    .map(|execution| execution.commission_and_fees_micros);
                let fees = entry_fees.map(|entry| {
                    if closed {
                        entry.saturating_add(position.exit_fees_micros)
                    } else {
                        entry
                    }
                });
                let closed_at = closed
                    .then(|| latest.map(|update| update.decision.decided_at))
                    .flatten();
                let duration_seconds = closed_at.map(|at| {
                    at.signed_duration_since(position.opened_at)
                        .num_seconds()
                        .max(0)
                });
                let result = if !closed {
                    "OPEN"
                } else if pnl.is_some_and(|value| value > 0) {
                    "WIN"
                } else if pnl == Some(0) {
                    "BREAKEVEN"
                } else {
                    "LOSS"
                };
                let structure = order.map_or_else(
                    || position.structure.clone(),
                    |order| spread_kind_label(order.candidate.kind).to_owned(),
                );
                Ok(ResearchTradeProjection {
                    trade_id: position.position_id.clone(),
                    trading_date: position.opened_at.date_naive().to_string(),
                    symbol: position.symbol.clone(),
                    structure,
                    status: position_status_label(position.status).to_owned(),
                    result: result.to_owned(),
                    quantity: position.quantity,
                    opened_at: position.opened_at,
                    closed_at,
                    duration_seconds,
                    entry_cash_flow_micros: position.entry_cash_flow_micros,
                    exit_cash_flow_micros: closed
                        .then(|| latest.map(|update| update.mark.close_cash_flow_micros))
                        .flatten(),
                    pnl_micros: pnl,
                    maximum_loss_micros: position.maximum_loss_micros,
                    return_on_defined_risk: latest.map(|update| update.decision.return_on_risk),
                    entry_probability_profit: state.entry_probability_profit,
                    exit_probability_profit: latest.map(|_| state.current_probability_profit),
                    exit_trigger: latest
                        .and_then(|update| update.decision.trigger)
                        .map(exit_trigger_label)
                        .map(str::to_owned),
                    fees_micros: fees,
                    prediction_id: position.prediction_id.to_string(),
                    candidate_id: position.candidate_id.to_string(),
                    policy_version: position.exit_policy_version.clone(),
                    legs: position
                        .legs
                        .iter()
                        .map(|leg| ResearchTradeLeg {
                            contract_id: leg.symbol.clone(),
                            action: match leg.side {
                                LegSide::Long => "BUY",
                                LegSide::Short => "SELL",
                            }
                            .to_owned(),
                            side: match leg.right {
                                OptionRight::Call => "CALL",
                                OptionRight::Put => "PUT",
                            }
                            .to_owned(),
                            strike_micros: leg.strike_micros,
                            quantity: leg.quantity,
                        })
                        .collect(),
                })
            })
            .collect::<Result<Vec<_>>>()?;
        trades.sort_by(|left, right| {
            right
                .opened_at
                .cmp(&left.opened_at)
                .then_with(|| left.trade_id.cmp(&right.trade_id))
        });
        Ok(trades)
    }

    #[allow(clippy::cast_precision_loss)]
    fn daily_research_summaries(trades: &[ResearchTradeProjection]) -> Vec<ResearchDailySummary> {
        let mut grouped = BTreeMap::<String, Vec<&ResearchTradeProjection>>::new();
        for trade in trades {
            grouped
                .entry(trade.trading_date.clone())
                .or_default()
                .push(trade);
        }
        let mut summaries = grouped
            .into_iter()
            .map(|(trading_date, mut trades)| {
                trades.sort_by_key(|trade| trade.closed_at.unwrap_or(trade.opened_at));
                let closed_pnls = trades
                    .iter()
                    .filter(|trade| trade.status == "CLOSED")
                    .filter_map(|trade| trade.pnl_micros)
                    .collect::<Vec<_>>();
                let completed_trades = u64::try_from(closed_pnls.len()).unwrap_or(u64::MAX);
                let filled_trades = u64::try_from(trades.len()).unwrap_or(u64::MAX);
                let wins = u64::try_from(closed_pnls.iter().filter(|pnl| **pnl > 0).count())
                    .unwrap_or(u64::MAX);
                let losses = completed_trades.saturating_sub(wins);
                let realized_pnl_micros = closed_pnls.iter().sum();
                ResearchDailySummary {
                    trading_date,
                    filled_trades,
                    completed_trades,
                    open_trades: filled_trades.saturating_sub(completed_trades),
                    wins,
                    losses,
                    win_rate: (completed_trades > 0).then(|| wins as f64 / completed_trades as f64),
                    realized_pnl_micros,
                    expectancy_micros: (completed_trades > 0)
                        .then(|| realized_pnl_micros as f64 / completed_trades as f64),
                    maximum_drawdown_micros: maximum_drawdown(&closed_pnls),
                    total_fees_micros: trades.iter().filter_map(|trade| trade.fees_micros).sum(),
                }
            })
            .collect::<Vec<_>>();
        summaries.sort_by(|left, right| right.trading_date.cmp(&left.trading_date));
        summaries
    }

    #[allow(clippy::cast_precision_loss)]
    fn research_projection(
        &self,
        code_version: &str,
        run_id: &str,
        trades: &[ResearchTradeProjection],
        strike_model_evidence: Option<&Value>,
    ) -> Result<Value> {
        let daily_summaries = Self::daily_research_summaries(trades);
        let filled_trades = u64::try_from(trades.len()).unwrap_or(u64::MAX);
        // The visible research report is a trade ledger, so its population count must use the
        // same durable merged trades as the daily summaries and trade rows. Process-local
        // `selected_orders` resets on restart and can be smaller than the archived completed
        // population, which violates the UI contract and misstates the denominator.
        let research_observations = filled_trades;
        // The trade ledger is the durable, cross-run research population. Runtime counters only
        // describe the current process and previously caused the headline metrics to disagree with
        // the dated trade list after a restart.
        let mut completed_trades = trades
            .iter()
            .filter(|trade| trade.status == "CLOSED")
            .filter_map(|trade| {
                trade.pnl_micros.map(|pnl| {
                    (
                        trade.closed_at.unwrap_or(trade.opened_at),
                        trade.trade_id.as_str(),
                        pnl,
                    )
                })
            })
            .collect::<Vec<_>>();
        completed_trades
            .sort_by(|left, right| left.0.cmp(&right.0).then_with(|| left.1.cmp(right.1)));
        let closed_pnls = completed_trades
            .into_iter()
            .map(|(_, _, pnl)| pnl)
            .collect::<Vec<_>>();
        let completed = u64::try_from(closed_pnls.len()).unwrap_or(u64::MAX);
        let wins =
            u64::try_from(closed_pnls.iter().filter(|pnl| **pnl > 0).count()).unwrap_or(u64::MAX);
        let losses =
            u64::try_from(closed_pnls.iter().filter(|pnl| **pnl <= 0).count()).unwrap_or(u64::MAX);
        let total = closed_pnls.iter().copied().sum::<i64>();
        let expectancy = (completed > 0).then(|| total as f64 / completed as f64);
        let average_win = mean_matching(&closed_pnls, |value| value > 0);
        let average_loss = mean_matching(&closed_pnls, |value| value <= 0);
        let maximum_drawdown = maximum_drawdown(&closed_pnls);
        let total_fees_micros = trades
            .iter()
            .filter_map(|trade| trade.fees_micros)
            .sum::<i64>();
        let total_defined_risk_micros = trades
            .iter()
            .map(|trade| trade.maximum_loss_micros)
            .sum::<i64>();
        let source_hash =
            hash_config(&json!({"run_id": run_id, "selected": self.selected_orders}))?;
        let config_hash = hash_config(&json!({
            "selector": "positive_ev_pop55_ror5_liquidity40_entry_liquidation_guard_v2",
            "fill": "conservative_natural_side_live_sim_v1",
            "position": "target30_stop20_time15_live_sim_v1"
        }))?;
        Ok(json!({
            "schema_version": 1,
            "status": "LIVE_SESSION_RESEARCH_UNVALIDATED",
            "experiment_name": "Continuous causal SIM session · unvalidated",
            "source_sha256": source_hash.0,
            "code_version": code_version,
            "config_hash": config_hash.0,
            "cost_model_version": "live_read_only_quote_costs_v1",
            "fill_policy_version": "conservative_natural_side_live_sim_v1",
            "observations": research_observations,
            "filled_trades": filled_trades,
            "daily_summaries": daily_summaries,
            "trades": trades,
            "strike_model_evidence": strike_model_evidence,
            "metrics": [{
                "population": "SIMULATION_SELECTED",
                "observations": research_observations,
                "completed_trades": completed,
                "wins": wins,
                "losses": losses,
                "win_rate": (completed > 0).then(|| wins as f64 / completed as f64),
                "average_win_micros": average_win,
                "average_loss_micros": average_loss,
                "expectancy_micros": expectancy,
                "expectancy_standard_error_micros": Value::Null,
                "expectancy_ci95_lower_micros": Value::Null,
                "expectancy_ci95_upper_micros": Value::Null,
                "pnl_p05_micros": quantile_i64(&closed_pnls, 0.05),
                "pnl_p25_micros": quantile_i64(&closed_pnls, 0.25),
                "pnl_median_micros": quantile_i64(&closed_pnls, 0.50),
                "pnl_p75_micros": quantile_i64(&closed_pnls, 0.75),
                "pnl_p95_micros": quantile_i64(&closed_pnls, 0.95),
                "expected_shortfall_5_micros": expected_shortfall_i64(&closed_pnls, 0.05),
                "total_pnl_micros": total,
                "total_defined_risk_micros": total_defined_risk_micros,
                "return_on_defined_risk": Value::Null,
                "maximum_drawdown_micros": maximum_drawdown,
                "total_slippage_micros": 0,
                "total_fees_micros": total_fees_micros
            }]
        }))
    }
}

/// Bounded, read-only option state for the operating projection. It retains just enough causal
/// quote/Greek history to select the last observation at or before an immutable forecast time.
/// It has no order, account, or broker-write capability.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct LiveOptionSurfaces {
    selected_by_underlying: BTreeMap<String, BTreeMap<String, LiveSelectedContract>>,
    contract_underlying: BTreeMap<String, String>,
    histories: BTreeMap<String, LiveContractHistory>,
}

impl LiveOptionSurfaces {
    fn apply(&mut self, event: &EventEnvelope) {
        if event.event_type == "BOUNDED_OPTION_CHAIN_SELECTED" {
            self.apply_chain(event);
            return;
        }
        if event.event_type == "OPTION_SUBSCRIPTION_CHANGED"
            && event.payload.get("state").and_then(Value::as_str) == Some("UNSUBSCRIBED")
        {
            if let Some(underlying) = event
                .payload
                .get("underlying_symbol")
                .and_then(Value::as_str)
                .map(str::to_ascii_uppercase)
            {
                self.release(&underlying);
            }
            return;
        }
        if !matches!(event.event_type.as_str(), "MARKET_QUOTE" | "MARKET_GREEKS") {
            return;
        }
        let Some(symbol) = event.payload.get("symbol").and_then(Value::as_str) else {
            return;
        };
        if !self.contract_underlying.contains_key(symbol) {
            return;
        }
        let sample = LiveTimedFields {
            received_at: event.decision_timestamp,
            source_at: provider_source(event),
            timestamp_basis: event
                .payload
                .get("timestamp_basis")
                .and_then(Value::as_str)
                .unwrap_or("UNKNOWN")
                .to_owned(),
            fields: event.payload.get("fields").cloned().unwrap_or(Value::Null),
        };
        let history = self.histories.entry(symbol.to_owned()).or_default();
        let target = if event.event_type == "MARKET_QUOTE" {
            &mut history.quotes
        } else {
            &mut history.greeks
        };
        target.push_back(sample);
        while target.len() > LIVE_OPTION_HISTORY_LIMIT {
            target.pop_front();
        }
    }

    fn apply_chain(&mut self, event: &EventEnvelope) {
        let Some(underlying) = event
            .payload
            .get("underlying")
            .and_then(Value::as_str)
            .map(str::to_ascii_uppercase)
        else {
            return;
        };
        let Some(contracts) = event.payload.get("contracts").and_then(Value::as_array) else {
            return;
        };
        if let Some(previous) = self.selected_by_underlying.remove(&underlying) {
            for symbol in previous.keys() {
                self.contract_underlying.remove(symbol);
            }
        }
        let selected = contracts
            .iter()
            .filter_map(|contract| live_selected_contract(contract, &underlying))
            .collect::<BTreeMap<_, _>>();
        for symbol in selected.keys() {
            self.contract_underlying
                .insert(symbol.clone(), underlying.clone());
        }
        self.selected_by_underlying.insert(underlying, selected);
        self.histories
            .retain(|symbol, _| self.contract_underlying.contains_key(symbol));
    }

    fn release(&mut self, underlying: &str) {
        if let Some(previous) = self.selected_by_underlying.remove(underlying) {
            for symbol in previous.keys() {
                self.contract_underlying.remove(symbol);
            }
        }
        self.histories
            .retain(|symbol, _| self.contract_underlying.contains_key(symbol));
    }

    fn project(
        &self,
        projection: &ReplayUiProjection,
        compatibility_policy: ForecastCompatibilityPolicy,
        compatibility_activation: Option<&ForecastCompatibilityActivation>,
    ) -> Result<LiveOptionProjection> {
        let surface_started = Instant::now();
        let prediction_id = projection
            .prediction_id
            .as_deref()
            .context("live option projection has no prediction id")
            .and_then(parse_prediction_id)?;
        let snapshot_id = parse_snapshot_id(&projection.snapshot_id)?;
        let selected = self
            .selected_by_underlying
            .get(&projection.symbol)
            .context("no selected option surface for projection symbol")?;
        let decision = projection.decision_timestamp;
        let mut snapshots = BTreeMap::new();
        let mut quotes = Vec::new();
        let policy = OptionModelPolicy::strict();
        for (symbol, contract) in selected {
            let Some(history) = self.histories.get(symbol) else {
                continue;
            };
            let Some(quote) = causal_sample(&history.quotes, decision) else {
                continue;
            };
            let Some(greeks) = causal_sample(&history.greeks, decision) else {
                continue;
            };
            let Some(snapshot) = live_analytics_snapshot(symbol, contract, quote, greeks) else {
                continue;
            };
            let freshness = model_option_scenario(
                &snapshot,
                &GreekScenario {
                    underlying_move: 0.0,
                    iv_change_points: 0.0,
                    elapsed_seconds: 0,
                    exit_slippage_per_share: LIVE_OPTION_SLIPPAGE_PER_SHARE,
                    round_trip_fees_per_contract: 2.0,
                },
                decision,
                &policy,
            );
            if freshness.authority != ModelAuthority::Fresh {
                continue;
            }
            let Some(bid) = number(&quote.fields, "bidPrice") else {
                continue;
            };
            let Some(ask) = number(&quote.fields, "askPrice") else {
                continue;
            };
            quotes.push(OptionQuote {
                symbol: symbol.clone(),
                underlying_symbol: contract.underlying_symbol.clone(),
                expiration: contract.expiration.clone(),
                right: contract.right,
                strike_micros: dollars_to_micros(contract.strike)?,
                bid_micros: dollars_to_micros(bid)?,
                ask_micros: dollars_to_micros(ask)?,
                multiplier: 100,
                liquidity_score: live_liquidity_score(bid, ask),
            });
            snapshots.insert(symbol.clone(), snapshot);
        }
        if !quotes.iter().any(|quote| quote.right == OptionRight::Call)
            || !quotes.iter().any(|quote| quote.right == OptionRight::Put)
        {
            bail!("fresh option surface does not contain both a call and a put")
        }
        let surface_prepare = surface_started.elapsed();
        let scenario_started = Instant::now();
        let scenario_set = live_scenario_set(projection, prediction_id, snapshot_id, &snapshots)?;
        let scenario_set_duration = scenario_started.elapsed();
        let exit_policy = ExitPolicy {
            profit_target_return_on_risk: Some(0.30),
            stop_loss_return_on_risk: Some(0.20),
            invalidation: None,
            time_stop_minutes: projection.horizon_minutes.unwrap_or(5).max(1),
            policy_version: "target30_stop20_horizon_v1".to_owned(),
        };
        let contract_started = Instant::now();
        let contracts = project_contracts_for_ui(&ContractProjectionInput {
            authority: CandidateInputAuthority::Fresh,
            underlying_price_micros: dollars_to_micros(projection.underlying_price)?,
            quotes: &quotes,
            snapshots: &snapshots,
            scenario_set: &scenario_set,
            exit_policy: &exit_policy,
            entry_fee_micros_per_contract: LIVE_OPTION_ENTRY_FEE_MICROS,
            exit_fee_micros_per_contract: LIVE_OPTION_EXIT_FEE_MICROS,
            cost_policy_version: "live_read_only_quote_costs_v1",
        })
        .context("fresh option surface failed contract projection")?;
        let contract_projection = contract_started.elapsed();

        let generation_started = Instant::now();
        let generated = generate_spreads(
            prediction_id,
            snapshot_id,
            &quotes,
            &SpreadGenerationConfig {
                enabled_kinds: vec![
                    SpreadKind::BullCallDebit,
                    SpreadKind::BullPutCredit,
                    SpreadKind::BearPutDebit,
                    SpreadKind::BearCallCredit,
                ],
                maximum_width_micros: 10_000_000,
                maximum_loss_micros: 1_000_000_000,
                maximum_leg_quote_width_micros: 2_000_000,
                minimum_liquidity_score: 20.0,
                entry_fee_micros_per_leg: LIVE_OPTION_ENTRY_FEE_MICROS,
                exit_fee_micros_per_leg: LIVE_OPTION_EXIT_FEE_MICROS,
                maximum_candidates: 128,
                generator_version: "live_vertical_generator_v1".to_owned(),
                cost_policy_version: "live_read_only_quote_costs_v1".to_owned(),
            },
        )
        .context("fresh option surface failed spread generation")?;
        let spread_generation = generation_started.elapsed();
        let forecast_compatibility = forecast_compatibility_summary(
            projection,
            &contracts.contracts,
            &generated.candidates,
            compatibility_policy,
            compatibility_activation,
        );
        let rejected = forecast_compatibility
            .as_ref()
            .map(|summary| {
                summary
                    .evidence
                    .iter()
                    .filter(|item| {
                        item.gate_eligible
                            && !matches!(item.structure_kind.as_str(), "LONG_CALL" | "LONG_PUT")
                            && matches!(
                                item.disposition,
                                CompatibilityDisposition::ShadowReject
                                    | CompatibilityDisposition::Reject
                            )
                    })
                    .map(|item| item.candidate_id.clone())
                    .collect::<BTreeSet<_>>()
            })
            .unwrap_or_default();
        let counterfactual_samples = forecast_compatibility
            .as_ref()
            .map(select_counterfactual_samples)
            .unwrap_or_default();
        let candidates_to_evaluate = if compatibility_policy.mode == CompatibilityGateMode::Hard {
            generated
                .candidates
                .iter()
                .filter(|candidate| !rejected.contains(&candidate.candidate_id.to_string()))
                .cloned()
                .collect::<Vec<_>>()
        } else {
            generated.candidates.clone()
        };
        let evaluation_started = Instant::now();
        let spread_evaluations =
            evaluate_spreads(&candidates_to_evaluate, &scenario_set, &exit_policy, None)
                .context("fresh option surface failed spread evaluation")?;
        let separately_evaluated_counterfactuals =
            if compatibility_policy.mode == CompatibilityGateMode::Hard {
                let candidates = generated
                    .candidates
                    .iter()
                    .filter(|candidate| {
                        counterfactual_samples.contains_key(&candidate.candidate_id.to_string())
                    })
                    .cloned()
                    .collect::<Vec<_>>();
                evaluate_spreads(&candidates, &scenario_set, &exit_policy, None)
                    .context("counterfactual compatibility sample failed spread evaluation")?
            } else {
                Vec::new()
            };
        let spread_evaluation = evaluation_started.elapsed();
        let counterfactual_source = if compatibility_policy.mode == CompatibilityGateMode::Hard {
            &separately_evaluated_counterfactuals
        } else {
            &spread_evaluations
        };
        let counterfactual_spread_evaluations = counterfactual_source
            .iter()
            .filter_map(|evaluation| {
                counterfactual_samples
                    .get(&evaluation.candidate.candidate_id.to_string())
                    .and_then(|sampling| {
                        let compatibility_id = forecast_compatibility
                            .as_ref()?
                            .evidence
                            .iter()
                            .find(|item| {
                                item.candidate_id == evaluation.candidate.candidate_id.to_string()
                            })?
                            .compatibility_id
                            .clone();
                        Some(CounterfactualCandidate {
                            compatibility_id,
                            candidate: evaluation.candidate.clone(),
                            sampling: sampling.clone(),
                        })
                    })
            })
            .collect();
        let simulation_spread_evaluations =
            if compatibility_policy.mode == CompatibilityGateMode::Soft {
                spread_evaluations
                    .iter()
                    .filter(|evaluation| {
                        !rejected.contains(&evaluation.candidate.candidate_id.to_string())
                    })
                    .cloned()
                    .collect()
            } else {
                spread_evaluations.clone()
            };
        let strategy_started = Instant::now();
        let forecast_accepted = forecast_is_accepted(projection);
        let acceptance_id =
            forecast_acceptance_id(projection).unwrap_or("RESEARCH_CONTROL_NO_ACCEPTED_FORECAST");
        let mut strategy_opportunities = if forecast_accepted {
            project_strategy_opportunities(&contracts.contracts, &spread_evaluations, acceptance_id)
        } else {
            Vec::new()
        };
        if let Some(summary) = &forecast_compatibility {
            let evidence = summary
                .evidence
                .iter()
                .map(|item| (item.candidate_id.as_str(), item))
                .collect::<BTreeMap<_, _>>();
            for opportunity in &mut strategy_opportunities {
                opportunity.forecast_compatibility = evidence
                    .get(opportunity.candidate_id.as_str())
                    .map(|item| (*item).clone());
            }
        }
        let probability_up = projection.model_up_probability.unwrap_or(0.5);
        let expected_underlying_move = projection
            .forecast
            .last()
            .and_then(|point| point.get("p50"))
            .and_then(Value::as_f64)
            .map_or(0.0, |price| price - projection.underlying_price);
        let forecast_quality = projection
            .forecast_acceptance
            .as_ref()
            .and_then(|acceptance| acceptance.get("overallScore"))
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        for opportunity in &mut strategy_opportunities {
            let input = trade_qualification_input(
                opportunity,
                &snapshots,
                decision,
                probability_up,
                expected_underlying_move,
            );
            opportunity.trade_qualification_input = Some(input.clone());
            opportunity.trade_qualification =
                Some(qualify_trade(&input, TradeQualificationPolicy::shadow_v1()));
            opportunity.shadow_hierarchical_score =
                Some(score_shadow_hierarchy(opportunity, forecast_quality));
        }
        let spreads = if forecast_accepted {
            project_uncalibrated_spreads_for_ui(
                prediction_id,
                snapshot_id,
                &spread_evaluations,
                acceptance_id,
            )
        } else {
            project_uncalibrated_spreads_for_ui(
                prediction_id,
                snapshot_id,
                &[],
                "RESEARCH_CONTROL_NO_ACCEPTED_FORECAST",
            )
        };
        let strategy_projection = strategy_started.elapsed();
        Ok(LiveOptionProjection {
            contracts,
            spreads,
            strategy_opportunities,
            simulation_spread_evaluations,
            counterfactual_spread_evaluations,
            forecast_compatibility,
            timings: OptionPassTimings {
                surface_prepare,
                scenario_set: scenario_set_duration,
                contract_projection,
                spread_generation,
                spread_evaluation,
                strategy_projection,
            },
        })
    }
}

fn trade_qualification_input(
    opportunity: &StrategyOpportunityUiView,
    snapshots: &BTreeMap<String, OptionAnalyticsSnapshot>,
    decision: DateTime<Utc>,
    probability_up: f64,
    expected_underlying_move: f64,
) -> TradeQualificationInput {
    let direction = match opportunity.kind {
        "LONG_CALL" | "BULL_CALL_DEBIT" | "BULL_PUT_CREDIT" => TradeDirection::Bullish,
        _ => TradeDirection::Bearish,
    };
    let mut net_delta = 0.0;
    let mut net_gamma = 0.0;
    let mut net_theta = 0.0;
    let mut net_vega = 0.0;
    let mut quote_ages = Vec::new();
    let mut greek_ages = Vec::new();
    let mut complete = true;
    for leg in &opportunity.legs {
        let Some(snapshot) = snapshots.get(&leg.contract_id) else {
            complete = false;
            continue;
        };
        let sign = if leg.action == "BUY" { 1.0 } else { -1.0 };
        let quantity = f64::from(leg.quantity);
        net_delta += sign * quantity * snapshot.delta;
        net_gamma += sign * quantity * snapshot.gamma;
        net_theta += sign * quantity * snapshot.theta_per_day;
        net_vega += sign * quantity * snapshot.vega_per_iv_point;
        quote_ages.push(
            snapshot
                .quote_source_at
                .map(|at| (decision - at).num_seconds().max(0)),
        );
        greek_ages.push(
            snapshot
                .greeks_source_at
                .map(|at| (decision - at).num_seconds().max(0)),
        );
    }
    let expected_directional_pnl = 100.0
        * (net_delta * expected_underlying_move
            + 0.5 * net_gamma * expected_underlying_move.powi(2));
    let greek_exposure = complete.then_some(GreekExposure {
        net_delta,
        net_gamma,
        net_theta_per_day: net_theta,
        net_vega_per_iv_point: net_vega,
        expected_directional_pnl,
    });
    let compatibility_fit = opportunity.forecast_compatibility.as_ref().map(|evidence| {
        match evidence.fit {
            ForecastFit::High => "HIGH",
            ForecastFit::Medium => "MEDIUM",
            ForecastFit::Low => "LOW",
            ForecastFit::Indeterminate => "INDETERMINATE",
        }
        .to_owned()
    });
    let compatibility_disposition = opportunity
        .forecast_compatibility
        .as_ref()
        .map(|evidence| match evidence.disposition {
            CompatibilityDisposition::Pass => "PASS",
            CompatibilityDisposition::ShadowReject => "SHADOW_REJECT",
            CompatibilityDisposition::Reject => "REJECT",
            CompatibilityDisposition::Indeterminate => "INDETERMINATE",
        })
        .map(str::to_owned);
    TradeQualificationInput {
        opportunity_id: opportunity.opportunity_id.clone(),
        candidate_id: opportunity.candidate_id.clone(),
        forecast_acceptance_id: opportunity.forecast_acceptance_id.clone(),
        scenario_set_id: opportunity.scenario_set_id.clone(),
        direction,
        probability_up,
        expected_underlying_move,
        modeled_probability_profit: opportunity.modeled_probability_profit,
        probability_target: opportunity.probability_target,
        probability_stop: opportunity.probability_stop,
        expected_pnl: opportunity.expected_pnl,
        expected_return_on_risk: opportunity.expected_return_on_risk,
        expected_shortfall_05: opportunity.expected_shortfall05,
        max_loss: opportunity.max_loss,
        liquidity_score: opportunity.liquidity_score,
        fill_uncertainty: opportunity.fill_uncertainty,
        quote_age_seconds: max_complete_age(&quote_ages),
        greeks_age_seconds: max_complete_age(&greek_ages),
        compatibility_fit,
        compatibility_disposition,
        greek_exposure,
    }
}

fn max_complete_age(ages: &[Option<i64>]) -> Option<i64> {
    ages.iter()
        .copied()
        .collect::<Option<Vec<_>>>()?
        .into_iter()
        .max()
}

struct SessionEngine {
    code_version: String,
    runtime_config_hash: ConfigHash,
    policy_bundle: OperatingPolicyBundle,
    policy_bundle_hash: ConfigHash,
    active_model: BaselineModel,
    active_horizon_seconds: u32,
    prediction_config_template: PredictionConfig,
    snapshot_builder: SnapshotBuilder,
    latest_snapshot: Option<MarketSnapshot>,
    option_surfaces: LiveOptionSurfaces,
    simulation: LiveSimulationRuntime,
    mover_engine: MoverEngine,
    tracker: DailyMoverTracker,
    builders: BTreeMap<String, ReplayUiProjectionBuilder>,
    prices: BTreeMap<String, VecDeque<PriceSample>>,
    prediction_ticks: BTreeMap<String, i64>,
    last_prediction_frames: BTreeMap<(String, String, u32), DateTime<Utc>>,
    focused_symbols: BTreeSet<String>,
    visible_mover_symbols: BTreeSet<String>,
    primary_symbol: String,
    position_pins_file: Option<PathBuf>,
    research_pins_file: Option<PathBuf>,
    tastycast_state_dir: Option<PathBuf>,
    research_trade_ledger_file: Option<PathBuf>,
    strike_model_evidence: Option<Value>,
    archived_research_trades: BTreeMap<String, ResearchTradeProjection>,
    compatibility_policy: ForecastCompatibilityPolicy,
    compatibility_activation: Option<ForecastCompatibilityActivation>,
    last_compatibility_forecasts: BTreeMap<String, String>,
    mover_journal: JournalWriter,
    tracking_journal: JournalWriter,
    prediction_journal: JournalWriter,
    simulation_journal: JournalWriter,
    position_journal: JournalWriter,
    counterfactual_journal: JournalWriter,
    compatibility_journal: JournalWriter,
    operator_journal: JournalWriter,
    operator_inbox: Option<PathBuf>,
    operator_commands: u64,
    derived_sequence: u64,
    source_records: u64,
    mover_observations: u64,
    prediction_dispositions: u64,
    predictions: u64,
    simulation_events: u64,
    position_updates: u64,
    counterfactual_outcomes: u64,
    compatibility_observations: u64,
    last_snapshot_at: Option<DateTime<Utc>>,
    last_session_id: Option<SessionId>,
    run_id: String,
    journal_dir: PathBuf,
    running: bool,
    last_published_connected: Option<bool>,
    last_published_simulation_active: Option<bool>,
    recovering_from_source_history: bool,
    recovery_mover_events_suppressed: u64,
    recovery_prediction_events_suppressed: u64,
    recovery_source_events_skipped: u64,
    recovery_tick_buckets: BTreeMap<(String, String), i64>,
    performance: PerformanceMonitor,
    projection_writer: ProjectionWriter,
    projection_generation: u64,
    dirty: bool,
}

impl SessionEngine {
    fn new(arguments: &Arguments, symbols: &[String], code_version: String) -> Result<Self> {
        fs::create_dir_all(&arguments.state_dir)?;
        if let Some(inbox) = arguments.operator_inbox.as_deref() {
            fs::create_dir_all(inbox)?;
            fs::create_dir_all(inbox.join("processed"))?;
        }
        let run_id = format!(
            "{}-{}",
            Utc::now().format("%Y%m%dT%H%M%S%.3fZ"),
            std::process::id()
        );
        let journal_dir = arguments.state_dir.join("runs").join(&run_id);
        fs::create_dir_all(&journal_dir)?;
        let primary_symbol = normalize_symbol(&arguments.primary_symbol)?;
        let mut mover_config = MoverConfig::vertical_slice(&primary_symbol);
        mover_config.symbols = symbols.to_vec();
        mover_config.benchmark_symbol = symbols.iter().find(|symbol| *symbol == "SPY").cloned();
        mover_config.decision_interval_ms = arguments.mover_interval_seconds.saturating_mul(1_000);
        let mover_engine = MoverEngine::new(mover_config, code_version.clone())?;
        let active_model = BaselineModel::from(arguments.active_model);
        let builders = symbols
            .iter()
            .map(|symbol| {
                (
                    symbol.clone(),
                    ReplayUiProjectionBuilder::new(symbol).with_prediction_selection(
                        active_model.version(),
                        arguments.active_horizon_seconds,
                    ),
                )
            })
            .collect();
        let mut prediction_config_template =
            PredictionConfig::after_hours_baselines(&primary_symbol);
        prediction_config_template.decision_interval_seconds = arguments.decision_interval_seconds;
        prediction_config_template.horizons_seconds = vec![60, 300];
        if !prediction_config_template
            .horizons_seconds
            .contains(&arguments.active_horizon_seconds)
        {
            bail!("active horizon must be one of 60 or 300 seconds")
        }
        prediction_config_template.validate()?;
        let compatibility_activation =
            load_compatibility_activation(arguments.forecast_compatibility_activation.as_deref())?;
        let compatibility_policy = compatibility_activation
            .as_ref()
            .map(ForecastCompatibilityPolicy::from_activation)
            .transpose()
            .map_err(anyhow::Error::msg)?
            .unwrap_or_else(ForecastCompatibilityPolicy::shadow_v1);
        let policy_bundle = OperatingPolicyBundle {
            bundle_version: OPERATING_POLICY_BUNDLE_VERSION,
            forecast_acceptance_version: "TASTYCAST_FORECAST_ACCEPTANCE_V1",
            option_authority_version: OPTION_AUTHORITY_POLICY_VERSION,
            compatibility_version: compatibility_policy.policy_version.to_owned(),
            qualification_version: "TASTY6_TRADE_QUALIFICATION_SHADOW_V1",
            sim_execution: SimExecutionPolicy::default(),
            fill_version: "conservative_natural_side_live_sim_v1",
            position_version: POSITION_POLICY_VERSION,
        };
        let policy_bundle_hash = hash_config(&policy_bundle)?;
        let runtime_config_hash = hash_config(&json!({
            "primary_symbol": primary_symbol,
            "symbols": symbols,
            "active_model": active_model.version(),
            "active_horizon_seconds": arguments.active_horizon_seconds,
            "decision_interval_seconds": arguments.decision_interval_seconds,
            "mover_interval_seconds": arguments.mover_interval_seconds,
            "price_history_seconds": PRICE_HISTORY_SECONDS,
            "option_history_limit": LIVE_OPTION_HISTORY_LIMIT,
            "operating_policy_bundle": policy_bundle,
            "forecast_compatibility_policy": compatibility_policy.policy_version,
            "forecast_compatibility_activation": compatibility_activation,
        }))?;
        let mut focused_symbols = BTreeSet::new();
        focused_symbols.insert(primary_symbol.clone());
        let archived_research_trades = arguments
            .research_trade_ledger_file
            .as_deref()
            .map(load_research_trade_archive)
            .transpose()?
            .unwrap_or_default();
        let strike_model_evidence = arguments
            .strike_model_evidence_file
            .as_deref()
            .map(load_strike_model_evidence)
            .transpose()?;
        Ok(Self {
            code_version,
            runtime_config_hash,
            simulation: LiveSimulationRuntime::new(policy_bundle.sim_execution.clone())?,
            policy_bundle,
            policy_bundle_hash,
            active_model,
            active_horizon_seconds: arguments.active_horizon_seconds,
            prediction_config_template,
            snapshot_builder: SnapshotBuilder::default(),
            latest_snapshot: None,
            option_surfaces: LiveOptionSurfaces::default(),
            mover_engine,
            tracker: DailyMoverTracker::new(DailyTrackingConfig::default()),
            builders,
            prices: BTreeMap::new(),
            prediction_ticks: BTreeMap::new(),
            last_prediction_frames: BTreeMap::new(),
            focused_symbols,
            visible_mover_symbols: BTreeSet::new(),
            primary_symbol,
            position_pins_file: arguments.position_pins_file.clone(),
            research_pins_file: arguments.research_pins_file.clone(),
            tastycast_state_dir: arguments.tastycast_state_dir.clone(),
            research_trade_ledger_file: arguments.research_trade_ledger_file.clone(),
            strike_model_evidence,
            archived_research_trades,
            compatibility_policy,
            compatibility_activation,
            last_compatibility_forecasts: BTreeMap::new(),
            mover_journal: JournalWriter::open_append_only(journal_dir.join("movers.t6j"))?,
            tracking_journal: JournalWriter::open_append_only(journal_dir.join("tracking.t6j"))?,
            prediction_journal: JournalWriter::open_append_only(
                journal_dir.join("predictions.t6j"),
            )?,
            simulation_journal: JournalWriter::open_append_only(
                journal_dir.join("simulation-execution.t6j"),
            )?,
            position_journal: JournalWriter::open_append_only(
                journal_dir.join("position-updates.t6j"),
            )?,
            counterfactual_journal: JournalWriter::open_append_only(
                journal_dir.join("compatibility-counterfactuals.t6j"),
            )?,
            compatibility_journal: JournalWriter::open_append_only(
                journal_dir.join("forecast-compatibility.t6j"),
            )?,
            operator_journal: JournalWriter::open_append_only(
                journal_dir.join("operator-commands.t6j"),
            )?,
            operator_inbox: arguments.operator_inbox.clone(),
            operator_commands: 0,
            derived_sequence: 0,
            source_records: 0,
            mover_observations: 0,
            prediction_dispositions: 0,
            predictions: 0,
            simulation_events: 0,
            position_updates: 0,
            counterfactual_outcomes: 0,
            compatibility_observations: 0,
            last_snapshot_at: None,
            last_session_id: None,
            run_id,
            journal_dir,
            running: true,
            last_published_connected: None,
            last_published_simulation_active: None,
            recovering_from_source_history: true,
            recovery_mover_events_suppressed: 0,
            recovery_prediction_events_suppressed: 0,
            recovery_source_events_skipped: 0,
            recovery_tick_buckets: BTreeMap::new(),
            performance: PerformanceMonitor::default(),
            projection_writer: ProjectionWriter::default(),
            projection_generation: 0,
            dirty: false,
        })
    }

    fn effective_publish_interval(&self, configured_ms: u64, now: DateTime<Utc>) -> Duration {
        let source_age_ms = self.last_snapshot_at.map_or(i64::MAX, |at| {
            now.signed_duration_since(at).num_milliseconds().max(0)
        });
        let minimum_ms = if self.recovering_from_source_history || source_age_ms > 5_000 {
            2_500
        } else if source_age_ms > 1_000 {
            1_500
        } else {
            configured_ms
        };
        Duration::from_millis(configured_ms.max(minimum_ms))
    }

    fn merged_research_trades(&mut self) -> Result<Vec<ResearchTradeProjection>> {
        let current = self.simulation.research_trades()?;
        let mut archive = self.archived_research_trades.clone();
        for trade in current.iter().filter(|trade| trade.status == "CLOSED") {
            archive.insert(trade.trade_id.clone(), trade.clone());
        }
        if archive.len() > RESEARCH_TRADE_ARCHIVE_LIMIT {
            let mut oldest = archive
                .values()
                .map(|trade| (trade.opened_at, trade.trade_id.clone()))
                .collect::<Vec<_>>();
            oldest.sort();
            let remove_count = archive.len() - RESEARCH_TRADE_ARCHIVE_LIMIT;
            for (_, trade_id) in oldest.into_iter().take(remove_count) {
                archive.remove(&trade_id);
            }
        }
        if archive != self.archived_research_trades {
            if let Some(path) = self.research_trade_ledger_file.as_deref() {
                self.projection_writer.write_json(
                    path,
                    &ResearchTradeArchive {
                        schema_version: RESEARCH_TRADE_ARCHIVE_SCHEMA_VERSION,
                        trades: archive.values().cloned().collect(),
                    },
                )?;
            }
            self.archived_research_trades = archive.clone();
        }

        for trade in current {
            archive.insert(trade.trade_id.clone(), trade);
        }
        let mut merged = archive.into_values().collect::<Vec<_>>();
        merged.sort_by(|left, right| {
            right
                .opened_at
                .cmp(&left.opened_at)
                .then_with(|| left.trade_id.cmp(&right.trade_id))
        });
        Ok(merged)
    }

    fn write_warm_checkpoint(
        &mut self,
        state_dir: &Path,
        source_journal: &str,
        source_device: u64,
        source_inode: u64,
        source_offset: u64,
    ) -> Result<()> {
        if !self.simulation.pending_execution_events.is_empty()
            || !self.simulation.pending_position_updates.is_empty()
        {
            bail!("warm checkpoint refused while durable simulation evidence is pending")
        }
        let started = Instant::now();
        let checkpointed_at = Utc::now();
        let checkpoint = RuntimeCheckpointRef {
            schema_version: WARM_CHECKPOINT_SCHEMA_VERSION,
            code_version: &self.code_version,
            runtime_config_hash: &self.runtime_config_hash,
            source_journal,
            source_device,
            source_inode,
            source_offset,
            checkpointed_at,
            primary_symbol: &self.primary_symbol,
            snapshot_builder: &self.snapshot_builder,
            latest_snapshot: &self.latest_snapshot,
            option_surfaces: &self.option_surfaces,
            simulation: &self.simulation,
            mover_engine: &self.mover_engine,
            tracker: &self.tracker,
            builders: &self.builders,
            prices: &self.prices,
            prediction_ticks: &self.prediction_ticks,
            last_prediction_frames: &self.last_prediction_frames,
            focused_symbols: &self.focused_symbols,
            visible_mover_symbols: &self.visible_mover_symbols,
            derived_sequence: self.derived_sequence,
            source_records: self.source_records,
            mover_observations: self.mover_observations,
            prediction_dispositions: self.prediction_dispositions,
            predictions: self.predictions,
            simulation_events: self.simulation_events,
            position_updates: self.position_updates,
            compatibility_observations: self.compatibility_observations,
            last_compatibility_forecasts: &self.last_compatibility_forecasts,
            last_snapshot_at: self.last_snapshot_at,
            last_session_id: self.last_session_id,
            recovering_from_source_history: self.recovering_from_source_history,
            recovery_mover_events_suppressed: self.recovery_mover_events_suppressed,
            recovery_prediction_events_suppressed: self.recovery_prediction_events_suppressed,
            recovery_source_events_skipped: self.recovery_source_events_skipped,
            recovery_tick_buckets: &self.recovery_tick_buckets,
        };
        let mut payload = Vec::new();
        serde_cbor::to_writer(&mut payload, &checkpoint)
            .context("could not encode warm runtime checkpoint")?;
        if payload.len() > MAX_WARM_CHECKPOINT_BYTES {
            bail!("warm runtime checkpoint exceeds {MAX_WARM_CHECKPOINT_BYTES} byte bound")
        }
        let payload_len = u64::try_from(payload.len()).context("checkpoint length overflow")?;
        let digest: [u8; 32] = Sha256::digest(&payload).into();
        let mut bytes = Vec::with_capacity(18 + payload.len() + digest.len());
        bytes.extend_from_slice(WARM_CHECKPOINT_MAGIC);
        bytes.extend_from_slice(&WARM_CHECKPOINT_SCHEMA_VERSION.to_le_bytes());
        bytes.extend_from_slice(&payload_len.to_le_bytes());
        bytes.extend_from_slice(&payload);
        bytes.extend_from_slice(&digest);
        atomic_write_bytes(&state_dir.join("runtime-checkpoint.bin"), &bytes)?;
        self.projection_writer.write_json(
            &state_dir.join("runtime-checkpoint-status.json"),
            &json!({
                "schemaVersion": WARM_CHECKPOINT_SCHEMA_VERSION,
                "checkpointedAt": checkpointed_at,
                "sourceJournal": source_journal,
                "sourceDevice": source_device,
                "sourceInode": source_inode,
                "sourceOffset": source_offset,
                "sourceRecords": self.source_records,
                "payloadBytes": payload.len(),
                "sha256": hex::encode(digest),
                "codeVersion": self.code_version,
                "runtimeConfigHash": self.runtime_config_hash,
                "brokerWriteCapability": "NONE",
            }),
        )?;
        self.performance
            .record("warm_checkpoint_write", started.elapsed());
        self.performance.increment("warm_checkpoints_written", 1);
        self.performance.gauge(
            "warm_checkpoint_payload_bytes",
            i64::try_from(payload.len()).unwrap_or(i64::MAX),
        );
        Ok(())
    }

    fn restore_warm_checkpoint(
        &mut self,
        state_dir: &Path,
        source_journal: &str,
        source_device: u64,
        source_inode: u64,
    ) -> Result<Option<u64>> {
        let path = state_dir.join("runtime-checkpoint.bin");
        if !path.is_file() {
            return Ok(None);
        }
        let started = Instant::now();
        let bytes = fs::read(&path)
            .with_context(|| format!("could not read warm checkpoint {}", path.display()))?;
        let minimum = WARM_CHECKPOINT_MAGIC.len() + 2 + 8 + 32;
        if bytes.len() < minimum || &bytes[..8] != WARM_CHECKPOINT_MAGIC {
            bail!("warm checkpoint header is invalid")
        }
        let schema = u16::from_le_bytes([bytes[8], bytes[9]]);
        if schema != WARM_CHECKPOINT_SCHEMA_VERSION {
            bail!("unsupported warm checkpoint schema {schema}")
        }
        let payload_len = u64::from_le_bytes(
            bytes[10..18]
                .try_into()
                .context("warm checkpoint length is truncated")?,
        );
        let payload_len = usize::try_from(payload_len).context("checkpoint length overflow")?;
        if payload_len > MAX_WARM_CHECKPOINT_BYTES
            || bytes.len() != 18_usize.saturating_add(payload_len).saturating_add(32)
        {
            bail!("warm checkpoint payload length is invalid")
        }
        let payload = &bytes[18..18 + payload_len];
        let expected = &bytes[18 + payload_len..];
        if Sha256::digest(payload).as_slice() != expected {
            bail!("warm checkpoint checksum mismatch")
        }
        let checkpoint: RuntimeCheckpoint =
            serde_cbor::from_slice(payload).context("could not decode warm runtime checkpoint")?;
        if checkpoint.schema_version != WARM_CHECKPOINT_SCHEMA_VERSION {
            bail!("warm checkpoint contains mismatched data")
        }
        if checkpoint.code_version != self.code_version
            || checkpoint.runtime_config_hash != self.runtime_config_hash
            || checkpoint.source_journal != source_journal
            || checkpoint.source_device != source_device
            || checkpoint.source_inode != source_inode
            || checkpoint.primary_symbol != self.primary_symbol
        {
            self.performance
                .increment("warm_checkpoint_incompatible", 1);
            return Ok(None);
        }
        self.snapshot_builder = checkpoint.snapshot_builder;
        self.latest_snapshot = checkpoint.latest_snapshot;
        self.option_surfaces = checkpoint.option_surfaces;
        self.simulation = checkpoint.simulation;
        self.mover_engine = checkpoint.mover_engine;
        self.tracker = checkpoint.tracker;
        self.builders = checkpoint.builders;
        self.prices = checkpoint.prices;
        self.prediction_ticks = checkpoint.prediction_ticks;
        self.last_prediction_frames = checkpoint.last_prediction_frames;
        self.focused_symbols = checkpoint.focused_symbols;
        self.visible_mover_symbols = checkpoint.visible_mover_symbols;
        self.derived_sequence = checkpoint.derived_sequence;
        self.source_records = checkpoint.source_records;
        self.mover_observations = checkpoint.mover_observations;
        self.prediction_dispositions = checkpoint.prediction_dispositions;
        self.predictions = checkpoint.predictions;
        self.simulation_events = checkpoint.simulation_events;
        self.position_updates = checkpoint.position_updates;
        self.compatibility_observations = checkpoint.compatibility_observations;
        self.last_compatibility_forecasts = checkpoint.last_compatibility_forecasts;
        self.last_snapshot_at = checkpoint.last_snapshot_at;
        self.last_session_id = checkpoint.last_session_id;
        self.recovering_from_source_history = checkpoint.recovering_from_source_history;
        self.recovery_mover_events_suppressed = checkpoint.recovery_mover_events_suppressed;
        self.recovery_prediction_events_suppressed =
            checkpoint.recovery_prediction_events_suppressed;
        self.recovery_source_events_skipped = checkpoint.recovery_source_events_skipped;
        self.recovery_tick_buckets = checkpoint.recovery_tick_buckets;
        self.last_published_connected = None;
        self.last_published_simulation_active = None;
        self.dirty = true;
        self.performance
            .record("warm_checkpoint_restore", started.elapsed());
        self.performance.increment("warm_checkpoints_restored", 1);
        self.performance.gauge(
            "warm_checkpoint_age_seconds",
            (Utc::now() - checkpoint.checkpointed_at)
                .num_seconds()
                .max(0),
        );
        Ok(Some(checkpoint.source_offset))
    }

    fn apply(&mut self, event: &EventEnvelope) -> Result<()> {
        let apply_started = Instant::now();
        self.source_records = self.source_records.saturating_add(1);
        let source_age_seconds = (Utc::now() - event.decision_timestamp).num_seconds();
        self.recovering_from_source_history = source_age_seconds > LIVE_TAIL_THRESHOLD_SECONDS;
        self.last_snapshot_at = Some(event.decision_timestamp);
        self.last_session_id = Some(event.session_id);
        // Release the prior read snapshot before mutating SnapshotBuilder. Otherwise its shared
        // Arc keeps the previous map aliased and Arc::make_mut must clone the full market state
        // for every incoming tick. Projection builders also retain a read alias after publication,
        // so release those caches before the mutation and reattach the authoritative snapshot only
        // when applying a matching event or publishing a view.
        self.latest_snapshot = None;
        for builder in self.builders.values_mut() {
            builder.release_snapshot();
        }
        let option_surface_started = Instant::now();
        self.option_surfaces.apply(event);
        self.performance
            .record("option_surface_update", option_surface_started.elapsed());
        let simulation_started = Instant::now();
        self.simulation.observe_market_event(event)?;
        self.performance
            .record("simulation_market_update", simulation_started.elapsed());
        let simulation_commit_started = Instant::now();
        self.persist_simulation_evidence(event.session_id)?;
        self.performance.record(
            "simulation_evidence_commit",
            simulation_commit_started.elapsed(),
        );
        let snapshot_started = Instant::now();
        let snapshot = self.snapshot_builder.apply(event)?;
        self.performance
            .record("snapshot_update", snapshot_started.elapsed());
        if let Some(symbol) = projection_event_symbol(event)
            && let Some(builder) = self.builders.get_mut(&symbol)
        {
            builder.apply(event, &snapshot);
        }
        self.capture_price(event, &snapshot);
        let mover_started = Instant::now();
        let observations = self.mover_engine.apply(event, &snapshot)?;
        self.performance
            .record("mover_update", mover_started.elapsed());
        if !observations.is_empty() {
            for observation in &observations {
                let envelope = self.derived_event(
                    event.session_id,
                    "MOVER_OBSERVATION",
                    observation.decision_timestamp,
                    observation.config_hash.clone(),
                    observation,
                )?;
                if self.recovering_from_source_history {
                    self.recovery_mover_events_suppressed =
                        self.recovery_mover_events_suppressed.saturating_add(1);
                } else {
                    self.mover_journal
                        .append(&JournalRecord::from_event(&envelope)?)?;
                }
                if source_age_seconds <= UI_RECOVERY_MOVER_WINDOW_SECONDS
                    && let Some(builder) = self.builders.get_mut(&self.primary_symbol)
                {
                    builder.apply_mover(&envelope);
                }
                self.mover_observations = self.mover_observations.saturating_add(1);
            }
            let first = &observations[0];
            let pins = load_position_pins(self.position_pins_file.as_deref())?;
            let tracking = self.tracker.update(
                &first.trading_session_date,
                first.decision_timestamp,
                &observations,
                &pins,
            );
            self.focused_symbols = tracking
                .roster
                .iter()
                .map(|item| item.symbol.to_ascii_uppercase())
                .collect();
            self.focused_symbols.insert(self.primary_symbol.clone());
            self.focused_symbols.extend(pins);
            let tracking_event = self.derived_event(
                event.session_id,
                "TRACKING_UPDATE",
                first.decision_timestamp,
                self.mover_engine.config_hash().clone(),
                &tracking,
            )?;
            if !self.recovering_from_source_history {
                self.tracking_journal
                    .append(&JournalRecord::from_event(&tracking_event)?)?;
            }
        }
        // Price samples are rebuilt across the complete retained feature window, but historical
        // predictions are immutable outputs rather than future model inputs. Recomputing every
        // obsolete decision frame only delays recovery. Warm the selected baseline during the last
        // minute and persist new prediction evidence only after reaching the live tail.
        let prediction_started = Instant::now();
        if source_age_seconds <= RECOVERY_PREDICTION_WARMUP_SECONDS {
            self.emit_predictions(event.session_id, !self.recovering_from_source_history)?;
        } else {
            self.recovery_prediction_events_suppressed =
                self.recovery_prediction_events_suppressed.saturating_add(1);
        }
        self.performance
            .record("baseline_prediction_update", prediction_started.elapsed());
        self.latest_snapshot = Some(snapshot);
        self.dirty = true;
        self.performance
            .record("event_apply", apply_started.elapsed());
        Ok(())
    }

    fn skip_obsolete_recovery_tick(&mut self, event: &EventEnvelope) {
        self.source_records = self.source_records.saturating_add(1);
        self.last_snapshot_at = Some(event.decision_timestamp);
        self.last_session_id = Some(event.session_id);
        self.recovering_from_source_history = true;
        self.recovery_source_events_skipped = self.recovery_source_events_skipped.saturating_add(1);
        self.dirty = true;
    }

    fn should_skip_recovery_tick(&mut self, event: &EventEnvelope, now: DateTime<Utc>) -> bool {
        if !matches!(
            event.event_type.as_str(),
            "MARKET_QUOTE" | "MARKET_TRADE" | "MARKET_GREEKS"
        ) {
            return false;
        }
        let age_seconds = (now - event.decision_timestamp).num_seconds();
        if obsolete_high_frequency_recovery_tick(event, now) {
            return true;
        }
        if age_seconds <= LIVE_TAIL_THRESHOLD_SECONDS {
            return false;
        }
        let Some(symbol) = event.payload.get("symbol").and_then(Value::as_str) else {
            return false;
        };
        let key = (event.event_type.clone(), symbol.to_owned());
        let bucket = event.decision_timestamp.timestamp();
        if self.recovery_tick_buckets.get(&key) == Some(&bucket) {
            return true;
        }
        self.recovery_tick_buckets.insert(key, bucket);
        false
    }

    fn capture_price(&mut self, event: &EventEnvelope, snapshot: &tasty6_replay::MarketSnapshot) {
        if !matches!(event.event_type.as_str(), "MARKET_QUOTE" | "MARKET_TRADE") {
            return;
        }
        let Some(symbol) = event.payload.get("symbol").and_then(Value::as_str) else {
            return;
        };
        let symbol = symbol.to_ascii_uppercase();
        if !self.builders.contains_key(&symbol) {
            return;
        }
        let Some(price) = market_price(event) else {
            return;
        };
        let Some(timestamp) = event.decision_timestamp.with_nanosecond(0) else {
            return;
        };
        let samples = self.prices.entry(symbol).or_default();
        let sample = PriceSample {
            timestamp,
            price,
            snapshot_id: snapshot.snapshot_id,
        };
        if samples
            .back()
            .is_some_and(|prior| prior.timestamp == timestamp)
        {
            let _ = samples.pop_back();
        } else if samples
            .back()
            .is_some_and(|prior| prior.timestamp > timestamp)
        {
            return;
        }
        samples.push_back(sample);
        let retain_after = timestamp - ChronoDuration::seconds(PRICE_HISTORY_SECONDS);
        while samples
            .front()
            .is_some_and(|sample| sample.timestamp < retain_after)
        {
            let _ = samples.pop_front();
        }
    }

    fn emit_predictions(&mut self, session_id: SessionId, persist: bool) -> Result<()> {
        let symbols = self.focused_symbols.iter().cloned().collect::<Vec<_>>();
        for symbol in symbols {
            let Some(samples) = self.prices.get(&symbol) else {
                continue;
            };
            if samples.len() < 2 {
                continue;
            }
            let Some(latest) = samples.back() else {
                continue;
            };
            let prediction_tick = latest.timestamp.timestamp()
                / i64::from(self.prediction_config_template.decision_interval_seconds);
            if self
                .prediction_ticks
                .get(&symbol)
                .is_some_and(|prior| *prior >= prediction_tick)
            {
                continue;
            }
            let mut config = self.prediction_config_template.clone();
            config.symbol.clone_from(&symbol);
            let sample_window = samples.iter().cloned().collect::<Vec<_>>();
            let predictions = evaluate_baselines(&config, &sample_window)?;
            for prediction in predictions {
                let key = (
                    symbol.clone(),
                    prediction.model_version.clone(),
                    prediction.horizon_seconds,
                );
                if self
                    .last_prediction_frames
                    .get(&key)
                    .is_some_and(|prior| *prior >= prediction.decision_timestamp)
                {
                    continue;
                }
                self.last_prediction_frames
                    .insert(key, prediction.decision_timestamp);
                self.persist_prediction(session_id, &config, &prediction, persist)?;
            }
            self.prediction_ticks.insert(symbol, prediction_tick);
        }
        Ok(())
    }

    fn persist_prediction(
        &mut self,
        session_id: SessionId,
        config: &PredictionConfig,
        prediction: &BaselinePrediction,
        persist: bool,
    ) -> Result<()> {
        let config_hash = config.config_hash()?;
        let disposition_payload = json!({
            "prediction_id": prediction.prediction_id,
            "symbol": prediction.symbol,
            "decision_timestamp": prediction.decision_timestamp,
            "horizon_seconds": prediction.horizon_seconds,
            "model_version": prediction.model_version,
            "disposition": prediction.prediction_disposition,
            "reason_code": prediction.prediction_reason,
            "snapshot_id": prediction.source_snapshot_id,
            "validation_status": "UNVALIDATED_BASELINE",
        });
        let disposition = self.derived_event(
            session_id,
            "PREDICTION_DISPOSITION",
            prediction.decision_timestamp,
            config_hash.clone(),
            &disposition_payload,
        )?;
        if persist {
            self.prediction_journal
                .append(&JournalRecord::from_event(&disposition)?)?;
        } else {
            self.recovery_prediction_events_suppressed =
                self.recovery_prediction_events_suppressed.saturating_add(1);
        }
        if let Some(builder) = self.builders.get_mut(&prediction.symbol) {
            builder.apply_prediction(&disposition);
        }
        self.prediction_dispositions = self.prediction_dispositions.saturating_add(1);
        if prediction.prediction_disposition != PredictionDisposition::Predicted {
            return Ok(());
        }
        let payload = prediction_payload(prediction, config)?;
        let prediction_event = self.derived_event(
            session_id,
            "PREDICTION",
            prediction.decision_timestamp,
            config_hash,
            &payload,
        )?;
        if persist {
            self.prediction_journal
                .append(&JournalRecord::from_event(&prediction_event)?)?;
        } else {
            self.recovery_prediction_events_suppressed =
                self.recovery_prediction_events_suppressed.saturating_add(1);
        }
        if prediction.model == self.active_model
            && prediction.horizon_seconds == self.active_horizon_seconds
            && let Some(builder) = self.builders.get_mut(&prediction.symbol)
        {
            builder.apply_prediction(&prediction_event);
        }
        self.predictions = self.predictions.saturating_add(1);
        Ok(())
    }

    fn persist_compatibility_projection(
        &mut self,
        projection: &ReplayUiProjection,
        timings: OptionPassTimings,
    ) -> Result<()> {
        if self.recovering_from_source_history {
            return Ok(());
        }
        let Some(summary) = projection.forecast_compatibility.as_ref() else {
            return Ok(());
        };
        let Some(forecast_id) = summary
            .get("evidence")
            .and_then(Value::as_array)
            .and_then(|evidence| evidence.first())
            .and_then(|evidence| evidence.get("forecastId"))
            .and_then(Value::as_str)
            .map(str::to_owned)
        else {
            return Ok(());
        };
        if self
            .last_compatibility_forecasts
            .get(&projection.symbol)
            .is_some_and(|prior| prior == &forecast_id)
        {
            return Ok(());
        }
        let Some(session_id) = self.last_session_id else {
            return Ok(());
        };
        let evaluations = projection
            .strategy_opportunities
            .iter()
            .map(|opportunity| {
                json!({
                    "candidateId": opportunity.get("candidateId"),
                    "kind": opportunity.get("kind"),
                    "modeledProbabilityProfit": opportunity.get("modeledProbabilityProfit"),
                    "expectedPnl": opportunity.get("expectedPnl"),
                    "expectedReturnOnRisk": opportunity.get("expectedReturnOnRisk"),
                    "maxLoss": opportunity.get("maxLoss"),
                    "tradeQualification": opportunity.get("tradeQualification"),
                    "shadowHierarchicalScore": opportunity.get("shadowHierarchicalScore"),
                })
            })
            .collect::<Vec<_>>();
        let payload = json!({
            "symbol": projection.symbol,
            "decisionTimestamp": projection.decision_timestamp,
            "sourcePrice": projection.underlying_price,
            "horizonSeconds": projection.horizon_minutes.unwrap_or(5).saturating_mul(60),
            "summary": summary,
            "evaluations": evaluations,
            "performance": {
                "spreadEvaluationMicros": u64::try_from(timings.spread_evaluation.as_micros()).unwrap_or(u64::MAX),
                "evaluatedCandidates": projection.spreads.len(),
            },
        });
        let envelope = self.derived_event(
            session_id,
            "FORECAST_COMPATIBILITY_OBSERVATION",
            projection.decision_timestamp,
            self.runtime_config_hash.clone(),
            &payload,
        )?;
        self.compatibility_journal
            .append(&JournalRecord::from_event(&envelope)?)?;
        self.last_compatibility_forecasts
            .insert(projection.symbol.clone(), forecast_id);
        self.compatibility_observations = self.compatibility_observations.saturating_add(
            summary
                .get("observations")
                .and_then(Value::as_u64)
                .unwrap_or_default(),
        );
        Ok(())
    }

    fn derived_event<T: Serialize>(
        &mut self,
        session_id: SessionId,
        event_type: &str,
        decision_timestamp: DateTime<Utc>,
        config_hash: ConfigHash,
        payload: &T,
    ) -> Result<EventEnvelope> {
        self.derived_sequence = self.derived_sequence.saturating_add(1);
        let event_id = EventId::derived(&format!(
            "session-engine/{session_id}/{event_type}/{decision_timestamp}/{}",
            self.derived_sequence
        ));
        Ok(EventEnvelope {
            event_id,
            event_type: event_type.to_owned(),
            schema_version: CURRENT_SCHEMA_VERSION,
            session_id,
            causation_id: None,
            correlation_id: event_id,
            origin: Origin::Derived(DerivedOrigin {
                producer_component: "tasty6-session-engine".to_owned(),
                producer_sequence: self.derived_sequence,
            }),
            decision_timestamp,
            config_hash,
            code_version: self.code_version.clone(),
            payload: serde_json::to_value(payload)?,
        })
    }

    fn persist_simulation_evidence(&mut self, session_id: SessionId) -> Result<()> {
        let config_hash = hash_config(&json!({
            "fill_policy": self.policy_bundle.fill_version,
            "position_policy": self.policy_bundle.position_version,
            "sim_execution_policy": self.policy_bundle.sim_execution.policy_version,
            "counterfactual_policy": COUNTERFACTUAL_POLICY_VERSION,
        }))?;
        for execution in self.simulation.drain_execution_events() {
            let envelope = self.derived_event(
                session_id,
                "SIMULATION_EXECUTION_EVENT",
                execution.occurred_at,
                config_hash.clone(),
                &execution,
            )?;
            self.simulation_journal
                .append(&JournalRecord::from_event(&envelope)?)?;
            self.simulation_events = self.simulation_events.saturating_add(1);
        }
        for update in self.simulation.drain_position_updates() {
            let envelope = self.derived_event(
                session_id,
                "SIMULATION_POSITION_UPDATE",
                update.decision.decided_at,
                config_hash.clone(),
                &update,
            )?;
            self.position_journal
                .append(&JournalRecord::from_event(&envelope)?)?;
            self.position_updates = self.position_updates.saturating_add(1);
        }
        for outcome in self.simulation.drain_counterfactual_outcomes() {
            let envelope = self.derived_event(
                session_id,
                "COUNTERFACTUAL_COMPATIBILITY_TRADE_OUTCOME",
                outcome.closed_at,
                config_hash.clone(),
                &outcome,
            )?;
            self.counterfactual_journal
                .append(&JournalRecord::from_event(&envelope)?)?;
            self.counterfactual_outcomes = self.counterfactual_outcomes.saturating_add(1);
        }
        Ok(())
    }

    fn publish(
        &mut self,
        projection_root: &Path,
        state_dir: &Path,
        snapshot_publisher: Option<&SnapshotPublisher>,
    ) -> Result<()> {
        let publish_started = Instant::now();
        let now = Utc::now();
        let freshness_ms = self.last_snapshot_at.map_or(u64::MAX, |at| {
            u64::try_from((now - at).num_milliseconds().max(0)).unwrap_or(u64::MAX)
        });
        let connected = self.running && freshness_ms <= 30_000;
        let simulation_active = connected
            && freshness_ms <= u64::try_from(LIVE_TAIL_THRESHOLD_SECONDS * 1_000).unwrap_or(5_000)
            && !self.recovering_from_source_history;
        let performance_mode = PerformanceMode::from_source_state(
            self.recovering_from_source_history,
            freshness_ms,
            false,
        );
        if !self.dirty
            && self.last_published_connected == Some(connected)
            && self.last_published_simulation_active == Some(simulation_active)
        {
            return Ok(());
        }
        fs::create_dir_all(projection_root.join("views"))?;
        if let (Some(snapshot), Some(primary)) = (
            self.latest_snapshot.as_ref(),
            self.builders.get_mut(&self.primary_symbol),
        ) {
            primary.sync_snapshot(snapshot);
        }
        let primary_mover_projection = self
            .builders
            .get(&self.primary_symbol)
            .and_then(|builder| builder.clone().finish().ok());
        let shared_movers = primary_mover_projection
            .as_ref()
            .map_or_else(Vec::new, |projection| projection.movers.clone());
        let mover_availability = primary_mover_projection.as_ref().map_or_else(
            || "AWAITING_BUILD_3".to_owned(),
            |projection| projection.availability.movers.clone(),
        );
        self.visible_mover_symbols = shared_movers
            .iter()
            .map(|mover| mover.symbol.to_ascii_uppercase())
            .collect();
        // Only publish the option-authority roster. The mover rail is restricted to this same
        // set below, so serializing forecast-only discovery symbols just creates stale selectable
        // files and multiplies projection I/O without adding a usable view.
        let mut publish_symbols = self.focused_symbols.clone();
        publish_symbols.insert(self.primary_symbol.clone());
        publish_symbols.extend(self.simulation.open_symbols());
        let predictive_focus = bounded_predictive_symbols(&shared_movers, &self.primary_symbol);
        let predictive_movers = shared_movers
            .iter()
            .filter(|mover| predictive_focus.contains(&mover.symbol.to_ascii_uppercase()))
            .cloned()
            .collect::<Vec<_>>();
        if let Some(root) = self.tastycast_state_dir.as_deref() {
            self.projection_writer.write_json(
                &root.join("focus.json"),
                &json!({
                    "schemaVersion": 2,
                    "symbols": predictive_focus,
                    "movers": predictive_movers,
                    "generatedAt": now
                }),
            )?;
        }
        let mut published = BTreeMap::new();
        let mut simulation_evidence = Vec::new();
        for symbol in &publish_symbols {
            let Some(builder) = self.builders.get_mut(symbol) else {
                continue;
            };
            if let Some(snapshot) = self.latest_snapshot.as_ref() {
                builder.sync_snapshot(snapshot);
            }
            let Ok(mut projection) = builder.clone().finish() else {
                continue;
            };
            projection.movers.clone_from(&shared_movers);
            projection
                .availability
                .movers
                .clone_from(&mover_availability);
            attach_tastycast(
                &mut projection,
                self.tastycast_state_dir.as_deref(),
                symbol,
                now,
                self.last_snapshot_at,
            )?;
            apply_strike_gate_acceptance_authority(
                &mut projection,
                self.compatibility_policy,
                self.compatibility_activation.as_ref(),
            );
            let symbol_freshness_ms = u64::try_from(
                (now - projection.decision_timestamp)
                    .num_milliseconds()
                    .max(0),
            )
            .unwrap_or(u64::MAX);
            let symbol_connected = connected && symbol_freshness_ms <= 30_000;
            make_live_read_only(
                &mut projection,
                now,
                symbol_freshness_ms,
                self.running,
                symbol_connected,
            );
            if let Some((evaluations, counterfactuals, timings)) = attach_live_option_contracts(
                &mut projection,
                &self.option_surfaces,
                self.compatibility_policy,
                self.compatibility_activation.as_ref(),
            ) {
                self.performance
                    .record("option_surface_prepare", timings.surface_prepare);
                self.performance
                    .record("scenario_set_build", timings.scenario_set);
                self.performance
                    .record("contract_projection", timings.contract_projection);
                self.performance
                    .record("spread_generation", timings.spread_generation);
                self.performance
                    .record("spread_evaluation", timings.spread_evaluation);
                self.performance
                    .record("strategy_projection", timings.strategy_projection);
                self.persist_compatibility_projection(&projection, timings)?;
                simulation_evidence.push(SimulationEvidence {
                    symbol: symbol.clone(),
                    probability_up: projection.model_up_probability,
                    evaluations,
                    counterfactuals,
                    forecast_accepted: forecast_is_accepted(&projection),
                });
            }
            published.insert(symbol.clone(), projection);
        }
        if simulation_active {
            let selection_started = Instant::now();
            for evidence in &simulation_evidence {
                self.simulation.consider(
                    &evidence.symbol,
                    evidence.probability_up,
                    &evidence.evaluations,
                    evidence.forecast_accepted,
                )?;
                if evidence.forecast_accepted {
                    self.simulation
                        .consider_counterfactuals(&evidence.counterfactuals)?;
                }
            }
            self.performance
                .record("candidate_selection", selection_started.elapsed());
        }
        if let Some(session_id) = self.last_session_id {
            self.persist_simulation_evidence(session_id)?;
        }
        let position_pins = self.simulation.open_symbols();
        if let Some(path) = self.position_pins_file.as_deref() {
            self.projection_writer.write_json(
                path,
                &json!({"symbols": position_pins, "authority": "SESSION_ENGINE_OPEN_MANAGED_POSITIONS"}),
            )?;
        }
        if let Some(path) = self.research_pins_file.as_deref() {
            self.projection_writer.write_json(
                path,
                &json!({
                    "symbols": self.simulation.counterfactual_open_symbols(),
                    "authority": "COUNTERFACTUAL_RESEARCH_ONLY_NO_OPERATING_PRIORITY"
                }),
            )?;
        }
        let research_trades = self.merged_research_trades()?;
        if self.research_trade_ledger_file.is_some() {
            let pruned = self.simulation.prune_archived_closed_positions();
            self.performance
                .increment("archived_closed_positions_pruned", pruned as u64);
        }
        let research = self.simulation.research_projection(
            &self.code_version,
            &self.run_id,
            &research_trades,
            self.strike_model_evidence.as_ref(),
        )?;
        let portfolio_positions = self.simulation.ui_positions();
        let control_plane = self.control_plane_projection(
            now,
            freshness_ms,
            performance_mode,
            &simulation_evidence,
        );
        for projection in published.values_mut() {
            projection.positions.clone_from(&portfolio_positions);
            projection.research = Some(research.clone());
            projection.control_plane = Some(control_plane.clone());
            if projection.positions.is_empty() {
                "NO_OPEN_OR_MANAGED_POSITIONS".clone_into(&mut projection.availability.positions);
            } else {
                "SIM_POSITION_MANAGER_ACTIVE".clone_into(&mut projection.availability.positions);
            }
            apply_simulation_projection_state(projection, simulation_active, connected);
        }
        // A selectable mover must belong to the same persistence/hysteresis roster that drives
        // dynamic option subscriptions. TastyCast may forecast the wider discovery population,
        // but exposing a forecast-only symbol as actionable made its reference-only chart look
        // like a missing visualization. Position pins and the primary symbol are already part of
        // `focused_symbols`; the rail additionally requires a published underlying forecast.
        restrict_mover_rail_to_option_focused_roster(&mut published, &self.focused_symbols);
        let projection_write_started = Instant::now();
        let primary = published
            .get(&self.primary_symbol)
            .or_else(|| published.values().next())
            .context("no focused symbol has enough market state for a projection")?
            .clone();
        // Keep one complete authoritative base view. Per-symbol files contain symbol-local state;
        // the read-only projection server merges these global collections from the base. This
        // removes the largest source of write amplification without changing the browser schema.
        self.projection_writer
            .write_json(&projection_root.join("replay-view.json"), &primary)?;
        let active_views = published
            .values()
            .map(|projection| {
                json!({
                    "symbol": projection.symbol,
                    "snapshotId": projection.snapshot_id,
                    "decisionTimestamp": projection.decision_timestamp,
                })
            })
            .collect::<Vec<_>>();
        // This manifest is the authority boundary for both the projection server and independent
        // shadow sidecars. Old view files may remain on disk, but they cannot be served or scored.
        self.projection_writer.write_json(
            &projection_root.join("active-views.json"),
            &json!({
                "schemaVersion": 1,
                "runId": self.run_id,
                "sourceSessionId": self.last_session_id,
                "generatedAt": now,
                "views": active_views,
            }),
        )?;
        let mut transport_views = BTreeMap::new();
        for (symbol, projection) in &mut published {
            projection.movers.clear();
            projection.positions.clear();
            projection.research = None;
            projection.control_plane = None;
            // Per-symbol files persist evidence, not a wall clock. The projection server derives
            // current freshness from the manifest decision timestamp when serving the view. Using
            // `now` here previously rewrote every focused symbol on every publish even when none
            // of its market, forecast, or option evidence had changed.
            projection.provenance.generated_at = projection.decision_timestamp;
            projection.freshness_ms = 0;
            if snapshot_publisher.is_some() {
                transport_views.insert(symbol.clone(), serde_json::to_value(&*projection)?);
            }
            self.projection_writer.write_json(
                &projection_root.join("views").join(format!("{symbol}.json")),
                projection,
            )?;
        }
        if let Some(publisher) = snapshot_publisher {
            self.projection_generation = self.projection_generation.saturating_add(1);
            publisher.publish(std::sync::Arc::new(ProjectionSnapshot::new(
                self.projection_generation,
                self.run_id.clone(),
                now,
                serde_json::to_value(&primary)?,
                transport_views,
            )));
        }
        self.performance.record(
            "projection_serialize_write",
            projection_write_started.elapsed(),
        );
        let pins = self.simulation.open_symbols();
        self.projection_writer.write_json(
            &state_dir.join("engine-status.json"),
            &json!({
                "schema_version": 1,
                "status": if connected { "LIVE_READ_ONLY_HEALTHY" } else if self.running { "LIVE_READ_ONLY_STALE" } else { "LIVE_READ_ONLY_STOPPED" },
                "authority": "REAL_TASTYTRADE_MARKET_DATA_SIMULATION_ONLY_NO_BROKER_WRITE",
                "source_records": self.source_records,
                "mover_observations": self.mover_observations,
                "prediction_dispositions": self.prediction_dispositions,
                "predictions": self.predictions,
                "focused_symbols": self.focused_symbols,
                "visible_mover_symbols": self.visible_mover_symbols,
                "position_pins": pins,
                "sim_selected_orders": self.simulation.selected_orders,
                "sim_filled_orders": self.simulation.filled_orders,
                "sim_closed_positions": self.simulation.closed_pnls.len(),
                "sim_selection_rejections": self.simulation.selection_rejections,
                "simulation_events": self.simulation_events,
                "position_updates": self.position_updates,
                "compatibility_observations": self.compatibility_observations,
                "operator_commands": self.operator_commands,
                "new_sim_entries_paused": self.simulation.new_entries_paused,
                "compatibility_gate_mode": self.compatibility_policy.mode,
                "compatibility_policy_version": self.compatibility_policy.policy_version,
                "recovering_from_source_history": self.recovering_from_source_history,
                "performance_mode": performance_mode,
                "simulation_active": simulation_active,
                "recovery_mover_events_suppressed": self.recovery_mover_events_suppressed,
                "recovery_prediction_events_suppressed": self.recovery_prediction_events_suppressed,
                "recovery_source_events_skipped": self.recovery_source_events_skipped,
                "published_symbols": published.keys().collect::<Vec<_>>(),
                "projection_transport": snapshot_publisher.map(SnapshotPublisher::stats),
                "last_source_timestamp": self.last_snapshot_at,
                "source_session_id": self.last_session_id,
                "run_id": self.run_id,
                "journal_directory": self.journal_dir,
                "generated_at": now,
                "broker_write_capability": "NONE",
            }),
        )?;
        self.performance.gauge(
            "source_age_ms",
            i64::try_from(freshness_ms).unwrap_or(i64::MAX),
        );
        self.performance.gauge(
            "focused_symbols",
            i64::try_from(self.focused_symbols.len()).unwrap_or(i64::MAX),
        );
        self.performance.gauge(
            "open_positions",
            i64::try_from(pins.len()).unwrap_or(i64::MAX),
        );
        let blocked = self
            .simulation
            .positions
            .values()
            .filter(|state| {
                state.position.status != PositionStatus::Closed
                    && state.latest.as_ref().is_some_and(|update| {
                        update.decision.action == ManagerAction::ManagementBlocked
                    })
            })
            .collect::<Vec<_>>();
        self.performance.gauge(
            "position_management_blocked",
            i64::try_from(blocked.len()).unwrap_or(i64::MAX),
        );
        let blocked_seconds = blocked
            .iter()
            .filter_map(|state| state.management_blocked_since)
            .map(|since| (now - since).num_seconds().max(0))
            .fold(0_i64, i64::saturating_add);
        self.performance.gauge(
            "position_management_blocked_duration_seconds",
            blocked_seconds,
        );
        let mut blocked_reasons = BTreeMap::<String, i64>::new();
        for reason in blocked.iter().filter_map(|state| {
            state
                .latest
                .as_ref()
                .and_then(|update| update.decision.reason_codes.first())
        }) {
            let count = blocked_reasons.entry(reason.clone()).or_default();
            *count = count.saturating_add(1);
        }
        for (reason, count) in blocked_reasons {
            self.performance.gauge(
                format!("position_management_blocked_reason.{reason}"),
                count,
            );
        }
        self.performance.gauge(
            "projection_files_written_total",
            i64::try_from(self.projection_writer.files_written).unwrap_or(i64::MAX),
        );
        self.performance.gauge(
            "projection_unchanged_skipped_total",
            i64::try_from(self.projection_writer.unchanged_skipped).unwrap_or(i64::MAX),
        );
        self.performance.gauge(
            "projection_bytes_written_total",
            i64::try_from(self.projection_writer.bytes_written).unwrap_or(i64::MAX),
        );
        self.performance
            .record("projection_publish", publish_started.elapsed());
        let performance_report = self.performance.report(
            self.last_session_id.map(|session| session.to_string()),
            &self.run_id,
            performance_mode,
        );
        self.projection_writer.write_json(
            &state_dir.join("performance-session-report.json"),
            &performance_report,
        )?;
        self.last_published_connected = Some(connected);
        self.last_published_simulation_active = Some(simulation_active);
        self.dirty = false;
        Ok(())
    }

    #[allow(clippy::cast_precision_loss)]
    fn control_plane_projection(
        &self,
        now: DateTime<Utc>,
        freshness_ms: u64,
        performance_mode: PerformanceMode,
        evidence: &[SimulationEvidence],
    ) -> Value {
        let open = self
            .simulation
            .positions
            .values()
            .filter(|state| state.position.status != PositionStatus::Closed)
            .count();
        let eligible_for = |minimum_pop: f64, minimum_ror: f64| {
            evidence
                .iter()
                .flat_map(|item| &item.evaluations)
                .filter(|evaluation| {
                    evaluation.probability_profit >= minimum_pop
                        && evaluation.expected_return_on_risk >= minimum_ror
                        && evaluation.expected_pnl_micros > 0.0
                        && evaluation.candidate.liquidity_score
                            >= self.simulation.execution_policy.minimum_liquidity_score
                })
                .count()
        };
        let management_shadow = self
            .simulation
            .positions
            .values()
            .filter(|state| state.position.status != PositionStatus::Closed)
            .map(|state| {
                let change = state.current_probability_profit - state.entry_probability_profit;
                let disposition = if !change.is_finite() {
                    "INSUFFICIENT_EVIDENCE"
                } else if state.current_probability_profit < 0.45 || change <= -0.25 {
                    "FORECAST_INVALIDATED"
                } else if change <= -0.10 {
                    "FORECAST_DECAY"
                } else {
                    "HOLD"
                };
                json!({
                    "positionId": state.position.position_id,
                    "disposition": disposition,
                    "entryProbabilityProfit": state.entry_probability_profit,
                    "currentProbabilityProfit": state.current_probability_profit,
                    "probabilityChange": change,
                })
            })
            .collect::<Vec<_>>();
        let pending_orders = self
            .simulation
            .orders
            .iter()
            .filter_map(|(order_id, order)| {
                let state = order.events.last()?.state;
                matches!(
                    state,
                    OrderState::Submitted | OrderState::Acknowledged | OrderState::PartiallyFilled
                )
                .then(|| {
                    json!({
                        "orderId": order_id.to_string(),
                        "symbol": order.symbol,
                        "state": match state {
                            OrderState::Submitted => "SUBMITTED",
                            OrderState::Acknowledged => "ACKNOWLEDGED",
                            OrderState::PartiallyFilled => "PARTIALLY_FILLED",
                            _ => unreachable!(),
                        },
                    })
                })
            })
            .collect::<Vec<_>>();
        json!({
            "schemaVersion": 1,
            "runId": self.run_id,
            "generatedAt": now,
            "engine": {
                "state": if !self.running { "STOPPED" } else if self.recovering_from_source_history { "RECOVERING" } else if self.simulation.new_entries_paused { "PAUSED" } else { "ACTIVE" },
                "sourceLagMs": freshness_ms,
                "recovery": self.recovering_from_source_history,
                "performanceMode": match performance_mode { PerformanceMode::Normal => "NORMAL", PerformanceMode::Degraded => "DEGRADED", PerformanceMode::Overload => "OVERLOAD" },
                "newEntriesPaused": self.simulation.new_entries_paused,
                "brokerWriteCapability": "NONE",
            },
            "policy": {
                "bundleVersion": self.policy_bundle.bundle_version,
                "bundleHash": self.policy_bundle_hash.0,
                "forecastAcceptanceVersion": self.policy_bundle.forecast_acceptance_version,
                "optionAuthorityVersion": self.policy_bundle.option_authority_version,
                "compatibilityVersion": self.policy_bundle.compatibility_version,
                "qualificationVersion": self.policy_bundle.qualification_version,
                "simExecutionVersion": self.policy_bundle.sim_execution.policy_version,
                "fillVersion": self.policy_bundle.fill_version,
                "positionVersion": self.policy_bundle.position_version,
                "simExecution": {
                    "minimumModeledProbabilityProfit": self.policy_bundle.sim_execution.minimum_modeled_probability_profit,
                    "minimumReturnOnRisk": self.policy_bundle.sim_execution.minimum_return_on_risk,
                    "minimumLiquidityScore": self.policy_bundle.sim_execution.minimum_liquidity_score,
                    "maximumFillUncertaintyBps": self.policy_bundle.sim_execution.maximum_fill_uncertainty_bps,
                    "maximumCandidateLoss": self.policy_bundle.sim_execution.maximum_candidate_loss_micros as f64 / 1_000_000.0,
                    "maximumTotalDefinedRisk": self.policy_bundle.sim_execution.maximum_total_defined_risk_micros as f64 / 1_000_000.0,
                    "maximumOpenPositions": self.policy_bundle.sim_execution.maximum_open_positions,
                    "maximumDailySelectedOrders": self.policy_bundle.sim_execution.maximum_daily_selected_orders,
                    "maximumDailyLoss": self.policy_bundle.sim_execution.maximum_daily_loss_micros as f64 / 1_000_000.0,
                    "symbolCooldownSeconds": self.policy_bundle.sim_execution.symbol_cooldown_seconds,
                }
            },
            "funnel": {
                "forecastAccepted": self.simulation.funnel_counts.get("FORECAST_ACCEPTED").copied().unwrap_or(0),
                "forecastRejected": self.simulation.funnel_counts.get("FORECAST_REJECTED").copied().unwrap_or(0),
                "optionEvaluations": self.simulation.funnel_counts.get("OPTION_EVALUATIONS").copied().unwrap_or(0),
                "selected": self.simulation.selected_orders,
                "filled": self.simulation.filled_orders,
                "open": open,
                "closed": self.simulation.closed_pnls.len(),
                "rejectionReasons": self.simulation.selection_rejections,
            },
            "counterfactuals": [
                {"policy": "POP55_ROR5", "minimumPop": 0.55, "minimumReturnOnRisk": 0.05, "eligibleNow": eligible_for(0.55, 0.05)},
                {"policy": "POP60_ROR5", "minimumPop": 0.60, "minimumReturnOnRisk": 0.05, "eligibleNow": eligible_for(0.60, 0.05)},
                {"policy": "POP65_ROR8", "minimumPop": 0.65, "minimumReturnOnRisk": 0.08, "eligibleNow": eligible_for(0.65, 0.08)},
            ],
            "compatibilityCounterfactualPopulation": {
                "authority": COUNTERFACTUAL_AUTHORITY,
                "policyVersion": COUNTERFACTUAL_POLICY_VERSION,
                "samplingPolicy": "BOUNDED_STABLE_ID_SAMPLE_MAX_2_PER_FORECAST",
                "submitted": self.simulation.counterfactual.submitted,
                "filled": self.simulation.counterfactual.filled,
                "completed": self.simulation.counterfactual.completed,
                "open": self.simulation.counterfactual.positions.len(),
                "pending": self.simulation.counterfactual.orders.keys().filter(|order_id| !self.simulation.counterfactual.opened_orders.contains(order_id)).count(),
            },
            "managementShadow": management_shadow,
            "pendingOrders": pending_orders,
            "operator": {
                "authority": if self.operator_inbox.is_some() { "AUDITED_SIM_OPERATIONS" } else { "READ_ONLY" },
                "endpoint": self.operator_inbox.as_ref().map(|_| "/operator-api/commands"),
                "supportedCommands": if self.operator_inbox.is_some() { vec!["PAUSE_NEW_ENTRIES", "RESUME_NEW_ENTRIES", "CANCEL_PENDING_ORDER", "FORCE_CLOSE_POSITION"] } else { Vec::<&str>::new() },
            }
        })
    }

    fn process_operator_commands(&mut self) -> Result<()> {
        let Some(inbox) = self.operator_inbox.clone() else {
            return Ok(());
        };
        let mut paths = fs::read_dir(&inbox)?
            .filter_map(std::result::Result::ok)
            .filter_map(|entry| {
                let path = entry.path();
                (path.extension().and_then(|value| value.to_str()) == Some("json")).then_some(path)
            })
            .collect::<Vec<_>>();
        paths.sort();
        for path in paths.into_iter().take(32) {
            let bytes = fs::read(&path)?;
            if bytes.len() > 16 * 1024 {
                move_invalid_operator_command(&path, &inbox, "oversize")?;
                continue;
            }
            let Ok(command) = serde_json::from_slice::<OperatorCommand>(&bytes) else {
                move_invalid_operator_command(&path, &inbox, "invalid-json")?;
                continue;
            };
            let processed_at = Utc::now();
            let (disposition, detail) = match self.apply_operator_command(&command, processed_at) {
                Ok(detail) => ("APPLIED", detail),
                Err(error) => ("REJECTED", format!("{error:#}")),
            };
            let audit = OperatorCommandAudit {
                command: command.clone(),
                processed_at,
                disposition: disposition.to_owned(),
                detail,
                broker_write_capability: "NONE",
            };
            let session_id = self
                .last_session_id
                .unwrap_or_else(|| SessionId::derived(&format!("operator/{}", self.run_id)));
            let envelope = self.derived_event(
                session_id,
                "SIM_OPERATOR_COMMAND",
                processed_at,
                self.policy_bundle_hash.clone(),
                &audit,
            )?;
            self.operator_journal
                .append(&JournalRecord::from_event(&envelope)?)?;
            let safe_id = command
                .command_id
                .chars()
                .filter(char::is_ascii_alphanumeric)
                .take(64)
                .collect::<String>();
            let result_path = inbox
                .join("processed")
                .join(format!("{safe_id}-{disposition}.json"));
            atomic_write_bytes(&result_path, &serde_json::to_vec_pretty(&audit)?)?;
            fs::remove_file(&path)?;
            self.operator_commands = self.operator_commands.saturating_add(1);
            self.performance.increment(
                if disposition == "APPLIED" {
                    "operator_commands_applied"
                } else {
                    "operator_commands_rejected"
                },
                1,
            );
            self.dirty = true;
        }
        if let Some(session_id) = self.last_session_id {
            self.persist_simulation_evidence(session_id)?;
        }
        Ok(())
    }

    fn apply_operator_command(
        &mut self,
        command: &OperatorCommand,
        processed_at: DateTime<Utc>,
    ) -> Result<String> {
        if command.schema_version != 1
            || command.run_id != self.run_id
            || command.reason.trim().len() < 4
            || command.reason.len() > 500
            || command.issued_at > processed_at + ChronoDuration::seconds(30)
            || processed_at - command.issued_at > ChronoDuration::minutes(5)
        {
            bail!("operator command failed authority, reason, or freshness validation")
        }
        match command.command.as_str() {
            "PAUSE_NEW_ENTRIES" => {
                self.simulation.new_entries_paused = true;
                Ok("new SIM entries paused; marking and exits remain active".to_owned())
            }
            "RESUME_NEW_ENTRIES" => {
                self.simulation.new_entries_paused = false;
                Ok("new SIM entries resumed under the published policy bundle".to_owned())
            }
            "CANCEL_PENDING_ORDER" => self.simulation.cancel_pending_order(
                command
                    .target_id
                    .as_deref()
                    .context("cancel command requires a SIM order id")?,
                processed_at,
            ),
            "FORCE_CLOSE_POSITION" => self.simulation.force_close_position(
                command
                    .target_id
                    .as_deref()
                    .context("force-close command requires a SIM position id")?,
                processed_at,
            ),
            _ => bail!("unsupported operator command"),
        }
    }
}

fn move_invalid_operator_command(path: &Path, inbox: &Path, suffix: &str) -> Result<()> {
    let file_name = path
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("unknown")
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .take(64)
        .collect::<String>();
    fs::rename(
        path,
        inbox
            .join("processed")
            .join(format!("{file_name}-REJECTED-{suffix}.json")),
    )?;
    Ok(())
}

fn bounded_predictive_symbols(
    movers: &[tasty6_replay::UiMover],
    primary: &str,
) -> BTreeSet<String> {
    let mut symbols = BTreeSet::from([primary.to_owned()]);
    for direction in ["UP", "DOWN"] {
        let mut candidates = movers
            .iter()
            .filter(|mover| mover.direction == direction)
            .collect::<Vec<_>>();
        candidates.sort_by(|left, right| {
            left.rank
                .cmp(&right.rank)
                .then_with(|| left.symbol.cmp(&right.symbol))
        });
        symbols.extend(
            candidates
                .into_iter()
                .take(10)
                .map(|mover| mover.symbol.clone()),
        );
    }
    symbols
}

fn restrict_mover_rail_to_option_focused_roster(
    projections: &mut BTreeMap<String, ReplayUiProjection>,
    focused_symbols: &BTreeSet<String>,
) {
    let probabilities = projections
        .iter()
        .map(|(symbol, projection)| (symbol.clone(), projection.model_up_probability))
        .collect::<BTreeMap<_, _>>();
    for projection in projections.values_mut() {
        projection.movers.retain(|mover| {
            focused_symbols.contains(&mover.symbol)
                && probabilities
                    .get(&mover.symbol)
                    .is_some_and(Option::is_some)
        });
        for mover in &mut projection.movers {
            mover.model_up_probability = probabilities.get(&mover.symbol).copied().flatten();
        }
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let arguments = Arguments::parse();
    validate_arguments(&arguments)?;
    let symbols = load_symbols(
        arguments.mover_universe_file.as_deref(),
        &arguments.primary_symbol,
        arguments.max_mover_symbols,
    )?;
    let code_version = executable_code_version()?;
    let mut engine = SessionEngine::new(&arguments, &symbols, code_version)?;
    let snapshot_publisher = arguments
        .projection_socket
        .as_ref()
        .map(|path| SnapshotPublisher::spawn(path.clone()));
    let source_journal = arguments
        .normalized_journal
        .canonicalize()
        .with_context(|| {
            format!(
                "could not canonicalize {}",
                arguments.normalized_journal.display()
            )
        })?
        .to_string_lossy()
        .into_owned();
    let source_metadata = fs::metadata(&arguments.normalized_journal)?;
    let source_device = source_metadata.dev();
    let source_inode = source_metadata.ino();
    let mut reader = JournalReader::open_streaming(&arguments.normalized_journal)
        .with_context(|| format!("could not open {}", arguments.normalized_journal.display()))?;
    if let Some(offset) = engine.restore_warm_checkpoint(
        &arguments.state_dir,
        &source_journal,
        source_device,
        source_inode,
    )? {
        reader.seek_to_checkpoint(offset)?;
        println!("WARM_CHECKPOINT  RESTORED @ {offset}");
    } else {
        println!("WARM_CHECKPOINT  COLD_START");
    }
    let started = Instant::now();
    let recovery_started = Instant::now();
    let mut recovery_complete_recorded = false;
    let mut last_checkpoint = Instant::now();
    let mut last_publish = Instant::now()
        .checked_sub(Duration::from_millis(arguments.publish_interval_ms))
        .unwrap_or_else(Instant::now);
    println!("SESSION_ENGINE   LIVE_READ_ONLY_SIMULATION");
    println!(
        "SOURCE           {}",
        arguments.normalized_journal.display()
    );
    println!("PROJECTION_ROOT  {}", arguments.projection_root.display());
    println!(
        "PROJECTION_SOCKET {}",
        arguments
            .projection_socket
            .as_ref()
            .map_or_else(|| "DISABLED".to_owned(), |path| path.display().to_string())
    );
    println!("BROKER_WRITE     NONE");
    let shutdown = tokio::signal::ctrl_c();
    tokio::pin!(shutdown);
    loop {
        let mut consumed = 0_u64;
        let processing_slice_started = Instant::now();
        while consumed < MAX_RECORDS_PER_PROCESSING_SLICE
            && processing_slice_started.elapsed() < MAX_PROCESSING_SLICE
            && let Some(record) = reader.read_next_available()?
        {
            let event = record.to_event()?;
            if engine.should_skip_recovery_tick(&event, Utc::now()) {
                engine.skip_obsolete_recovery_tick(&event);
            } else {
                engine.apply(&event)?;
            }
            consumed = consumed.saturating_add(1);
        }
        let slice_elapsed = processing_slice_started.elapsed();
        engine
            .performance
            .record("journal_tail_processing_slice", slice_elapsed);
        engine
            .performance
            .increment("journal_records_consumed", consumed);
        if consumed >= MAX_RECORDS_PER_PROCESSING_SLICE || slice_elapsed >= MAX_PROCESSING_SLICE {
            engine
                .performance
                .increment("processing_slice_budget_exhausted", 1);
        }
        engine.process_operator_commands()?;
        if last_publish.elapsed()
            >= engine.effective_publish_interval(arguments.publish_interval_ms, Utc::now())
        {
            if let Err(error) = engine.publish(
                &arguments.projection_root,
                &arguments.state_dir,
                snapshot_publisher.as_ref(),
            ) && engine.source_records > 0
            {
                return Err(error);
            }
            last_publish = Instant::now();
        }
        if !recovery_complete_recorded && !engine.recovering_from_source_history {
            engine
                .performance
                .record("source_tail_catch_up", recovery_started.elapsed());
            recovery_complete_recorded = true;
        }
        if arguments.checkpoint_interval_seconds > 0
            && last_checkpoint.elapsed()
                >= Duration::from_secs(arguments.checkpoint_interval_seconds)
        {
            let source_offset = reader.stream_position()?;
            engine.write_warm_checkpoint(
                &arguments.state_dir,
                &source_journal,
                source_device,
                source_inode,
                source_offset,
            )?;
            last_checkpoint = Instant::now();
        }
        if arguments.duration_seconds > 0
            && started.elapsed() >= Duration::from_secs(arguments.duration_seconds)
        {
            break;
        }
        if consumed == 0 {
            tokio::select! {
                result = &mut shutdown => {
                    result.context("could not install or receive shutdown signal")?;
                    break;
                }
                () = tokio::time::sleep(Duration::from_millis(arguments.poll_interval_ms)) => {}
            }
        }
    }
    engine.running = false;
    if arguments.checkpoint_interval_seconds > 0 {
        engine.write_warm_checkpoint(
            &arguments.state_dir,
            &source_journal,
            source_device,
            source_inode,
            reader.stream_position()?,
        )?;
    }
    engine.dirty = true;
    engine.publish(
        &arguments.projection_root,
        &arguments.state_dir,
        snapshot_publisher.as_ref(),
    )?;
    println!("SESSION_ENGINE_STOPPED CLEANLY");
    Ok(())
}

fn obsolete_high_frequency_recovery_tick(event: &EventEnvelope, now: DateTime<Utc>) -> bool {
    matches!(
        event.event_type.as_str(),
        "MARKET_QUOTE" | "MARKET_TRADE" | "MARKET_GREEKS"
    ) && (now - event.decision_timestamp).num_seconds() > PRICE_HISTORY_SECONDS
}

fn projection_event_symbol(event: &EventEnvelope) -> Option<String> {
    let symbol = match event.event_type.as_str() {
        "MARKET_QUOTE" | "MARKET_TRADE" => event.payload.get("symbol"),
        "BOUNDED_OPTION_CHAIN_SELECTED" => event.payload.get("underlying"),
        _ => None,
    }?
    .as_str()?;
    Some(symbol.to_ascii_uppercase())
}

fn validate_arguments(arguments: &Arguments) -> Result<()> {
    if !(1..=100).contains(&arguments.max_mover_symbols)
        || arguments.decision_interval_seconds == 0
        || arguments.mover_interval_seconds == 0
        || !(50..=5_000).contains(&arguments.poll_interval_ms)
        || !(250..=30_000).contains(&arguments.publish_interval_ms)
        || arguments.checkpoint_interval_seconds > 3_600
    {
        bail!("invalid bounded session-engine configuration")
    }
    if !arguments.normalized_journal.is_file() {
        bail!("normalized journal does not exist")
    }
    Ok(())
}

fn load_symbols(path: Option<&Path>, primary: &str, maximum: usize) -> Result<Vec<String>> {
    let contents = path.map_or_else(
        || Ok(BUILTIN_MOVER_UNIVERSE.to_owned()),
        |path| {
            fs::read_to_string(path).with_context(|| format!("could not read {}", path.display()))
        },
    )?;
    let primary = normalize_symbol(primary)?;
    let mut symbols = vec![primary.clone()];
    let mut seen = BTreeSet::from([primary]);
    for line in contents.lines() {
        let content = line.split_once('#').map_or(line, |(before, _)| before);
        for token in content.split_whitespace() {
            let symbol = normalize_symbol(token)?;
            if seen.insert(symbol.clone()) {
                symbols.push(symbol);
            }
            if symbols.len() == maximum {
                return Ok(symbols);
            }
        }
    }
    Ok(symbols)
}

fn load_position_pins(path: Option<&Path>) -> Result<BTreeSet<String>> {
    let Some(path) = path else {
        return Ok(BTreeSet::new());
    };
    let value: Value = serde_json::from_slice(
        &fs::read(path).with_context(|| format!("could not read {}", path.display()))?,
    )?;
    let symbols = value
        .get("symbols")
        .and_then(Value::as_array)
        .context("position-pin file must contain symbols[]")?;
    symbols
        .iter()
        .map(|value| {
            value
                .as_str()
                .context("position-pin entries must be strings")
                .and_then(normalize_symbol)
        })
        .collect()
}

fn normalize_symbol(raw: &str) -> Result<String> {
    let symbol = raw.trim().to_ascii_uppercase();
    if symbol.is_empty()
        || symbol.len() > 16
        || !symbol
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'/' | b'-'))
    {
        bail!("invalid symbol {raw:?}")
    }
    Ok(symbol)
}

fn market_price(event: &EventEnvelope) -> Option<f64> {
    let fields = event.payload.get("fields")?;
    let price = if event.event_type == "MARKET_QUOTE" {
        let bid = number(fields, "bidPrice");
        let ask = number(fields, "askPrice");
        bid.zip(ask)
            .filter(|(bid, ask)| *bid > 0.0 && ask >= bid)
            .map(|(bid, ask)| f64::midpoint(bid, ask))
            .or(ask)
            .or(bid)
    } else {
        number(fields, "price")
    }?;
    (price.is_finite() && price > 0.0).then_some(price)
}

fn number(value: &Value, key: &str) -> Option<f64> {
    value.get(key).and_then(|item| {
        item.as_f64()
            .or_else(|| item.as_str().and_then(|text| text.parse().ok()))
    })
}

fn live_selected_contract(
    contract: &Value,
    underlying: &str,
) -> Option<(String, LiveSelectedContract)> {
    let symbol = contract.get("streamer-symbol")?.as_str()?.to_owned();
    let contract_underlying = contract
        .get("underlying-symbol")?
        .as_str()?
        .to_ascii_uppercase();
    if contract_underlying != underlying {
        return None;
    }
    let right = match contract.get("option-type")?.as_str()? {
        "C" => OptionRight::Call,
        "P" => OptionRight::Put,
        _ => return None,
    };
    Some((
        symbol,
        LiveSelectedContract {
            underlying_symbol: contract_underlying,
            expiration: contract.get("expiration-date")?.as_str()?.to_owned(),
            days_to_expiration: i32::try_from(contract.get("days-to-expiration")?.as_i64()?)
                .ok()?,
            right,
            strike: contract.get("strike-price")?.as_str()?.parse().ok()?,
        },
    ))
}

fn provider_source(event: &EventEnvelope) -> Option<DateTime<Utc>> {
    let basis = event
        .payload
        .get("timestamp_basis")
        .and_then(Value::as_str)?;
    if basis == "RECEIVE_TIME_NO_VALID_PROVIDER_TIMESTAMP" {
        return Some(event.decision_timestamp);
    }
    if !basis.starts_with("PROVIDER_") {
        return None;
    }
    match &event.origin {
        Origin::Market(origin) => Some(origin.source_timestamp),
        Origin::Derived(_) => None,
    }
}

fn causal_sample(
    samples: &VecDeque<LiveTimedFields>,
    decision: DateTime<Utc>,
) -> Option<&LiveTimedFields> {
    samples.iter().rev().find(|sample| {
        sample.received_at <= decision && sample.source_at.is_some_and(|at| at <= decision)
    })
}

fn live_analytics_snapshot(
    symbol: &str,
    contract: &LiveSelectedContract,
    quote: &LiveTimedFields,
    greeks: &LiveTimedFields,
) -> Option<OptionAnalyticsSnapshot> {
    Some(OptionAnalyticsSnapshot {
        symbol: symbol.to_owned(),
        days_to_expiration: contract.days_to_expiration,
        quote_received_at: quote.received_at,
        quote_source_at: quote.source_at,
        quote_timestamp_basis: quote.timestamp_basis.clone(),
        greeks_received_at: greeks.received_at,
        greeks_source_at: greeks.source_at,
        greeks_timestamp_basis: greeks.timestamp_basis.clone(),
        bid: number(&quote.fields, "bidPrice")?,
        ask: number(&quote.fields, "askPrice")?,
        implied_volatility: number(&greeks.fields, "volatility")?,
        delta: number(&greeks.fields, "delta")?,
        gamma: number(&greeks.fields, "gamma")?,
        theta_per_day: number(&greeks.fields, "theta")?,
        vega_per_iv_point: number(&greeks.fields, "vega")?,
        multiplier: 100,
    })
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn live_scenario_set(
    projection: &ReplayUiProjection,
    prediction_id: PredictionId,
    snapshot_id: SnapshotId,
    snapshots: &BTreeMap<String, OptionAnalyticsSnapshot>,
) -> Result<ScenarioSet> {
    // Stratify the published quantile distribution instead of treating five displayed quantiles
    // as five atomic outcomes. This removes the old 17.5/20/25% POP stair-steps while remaining
    // explicit that the paths are interpolated from TastyCast—not newly inferred in the browser.
    const STRATIFIED_PATHS: u32 = 20;
    let mut paths = Vec::with_capacity(STRATIFIED_PATHS as usize);
    for index in 0..STRATIFIED_PATHS {
        let quantile = (f64::from(index) + 0.5) / f64::from(STRATIFIED_PATHS);
        let mut steps = Vec::new();
        for point in &projection.forecast {
            let Some(raw_minute) = point.get("minute").and_then(Value::as_f64) else {
                continue;
            };
            if raw_minute <= 0.0 {
                continue;
            }
            let minute = raw_minute.round().clamp(1.0, f64::from(u32::MAX)) as u32;
            let underlying_price = interpolated_forecast_price(point, quantile)?;
            let underlying_move = underlying_price - projection.underlying_price;
            let elapsed_seconds = minute.saturating_mul(60);
            let mut sell_fills = BTreeMap::new();
            let mut buy_fills = BTreeMap::new();
            for (symbol, snapshot) in snapshots {
                let delta_change = snapshot.delta * underlying_move;
                let gamma_change = 0.5 * snapshot.gamma * underlying_move.powi(2);
                let theta_change = snapshot.theta_per_day * f64::from(elapsed_seconds) / 86_400.0;
                let modeled_change = delta_change + gamma_change + theta_change;
                let sell =
                    (snapshot.bid + modeled_change - LIVE_OPTION_SLIPPAGE_PER_SHARE).max(0.0);
                let buy = (snapshot.ask + modeled_change + LIVE_OPTION_SLIPPAGE_PER_SHARE).max(0.0);
                sell_fills.insert(symbol.clone(), dollars_to_micros(sell)?);
                buy_fills.insert(symbol.clone(), dollars_to_micros(buy)?);
            }
            steps.push(ScenarioStep {
                elapsed_minutes: minute,
                underlying_price_micros: dollars_to_micros(underlying_price)?,
                iv_change: 0.0,
                skew_change: 0.0,
                liquidity_regime: "LIVE_RECORDED_BASELINE".to_owned(),
                leg_sell_fill_micros: sell_fills,
                leg_buy_fill_micros: buy_fills,
            });
        }
        if steps.is_empty() {
            bail!("TastyCast forecast has no future scenario steps")
        }
        paths.push(ScenarioPath {
            scenario_id: format!("tastycast-q{:04}", (quantile * 10_000.0).round()),
            probability: 1.0 / f64::from(STRATIFIED_PATHS),
            steps,
        });
    }
    let underlying_model_version = projection
        .model_version
        .clone()
        .unwrap_or_else(|| "UNKNOWN_UNDERLYING_MODEL".to_owned());
    let volatility_model_version = "tastycast_quantile_width_v1".to_owned();
    let repricer_version = "anchored_delta_gamma_theta_v1".to_owned();
    let fill_model_version = "side_aware_bid_ask_slippage_v1".to_owned();
    let scenario_set_version = "tastycast_stratified_quantile_paths_v2".to_owned();
    let config_hash = hash_config(&json!({
        "symbol": projection.symbol,
        "decision_timestamp": projection.decision_timestamp,
        "prediction_id": prediction_id,
        "snapshot_id": snapshot_id,
        "underlying_model_version": underlying_model_version,
        "volatility_model_version": volatility_model_version,
        "repricer_version": repricer_version,
        "fill_model_version": fill_model_version,
        "scenario_set_version": scenario_set_version,
        "paths": paths,
    }))?;
    let scenario_set_id = ScenarioSetId::derived(&format!(
        "scenario-set/{prediction_id}/{snapshot_id}/{}",
        config_hash.0
    ));
    Ok(ScenarioSet {
        scenario_set_id,
        prediction_id,
        snapshot_id,
        underlying_symbol: projection.symbol.clone(),
        decision_timestamp: projection.decision_timestamp,
        horizon_seconds: projection.horizon_minutes.unwrap_or(5).saturating_mul(60),
        config_hash,
        generated_at: projection.decision_timestamp,
        underlying_model_version,
        volatility_model_version,
        repricer_version,
        fill_model_version,
        scenario_set_version,
        paths,
    })
}

fn interpolated_forecast_price(point: &Value, quantile: f64) -> Result<f64> {
    const KNOTS: [(f64, &str); 5] = [
        (0.10, "p10"),
        (0.25, "p25"),
        (0.50, "p50"),
        (0.75, "p75"),
        (0.90, "p90"),
    ];
    let values = KNOTS
        .iter()
        .map(|(probability, field)| {
            point
                .get(*field)
                .and_then(Value::as_f64)
                .filter(|value| value.is_finite() && *value > 0.0)
                .map(|value| (*probability, value))
                .with_context(|| format!("TastyCast forecast quantile {field} is missing"))
        })
        .collect::<Result<Vec<_>>>()?;
    let (left, right) = if quantile <= values[0].0 {
        (values[0], values[1])
    } else if quantile >= values[values.len() - 1].0 {
        (values[values.len() - 2], values[values.len() - 1])
    } else {
        values
            .windows(2)
            .find(|pair| quantile >= pair[0].0 && quantile <= pair[1].0)
            .map(|pair| (pair[0], pair[1]))
            .context("TastyCast quantile interpolation bracket is missing")?
    };
    let fraction = (quantile - left.0) / (right.0 - left.0);
    Ok((left.1 + fraction * (right.1 - left.1)).max(f64::EPSILON))
}

fn attach_live_option_contracts(
    projection: &mut ReplayUiProjection,
    surfaces: &LiveOptionSurfaces,
    compatibility_policy: ForecastCompatibilityPolicy,
    compatibility_activation: Option<&ForecastCompatibilityActivation>,
) -> Option<(
    Vec<SpreadEvaluation>,
    Vec<CounterfactualCandidate>,
    OptionPassTimings,
)> {
    let Ok(option_projection) =
        surfaces.project(projection, compatibility_policy, compatibility_activation)
    else {
        return None;
    };
    projection.contracts = option_projection
        .contracts
        .contracts
        .into_iter()
        .filter_map(|contract| serde_json::to_value(contract).ok())
        .collect();
    projection.strategy_opportunities = option_projection
        .strategy_opportunities
        .into_iter()
        .filter_map(|strategy| serde_json::to_value(strategy).ok())
        .collect();
    projection.forecast_compatibility = option_projection
        .forecast_compatibility
        .and_then(|summary| serde_json::to_value(summary).ok());
    projection.spreads = option_projection
        .spreads
        .spreads
        .into_iter()
        .filter_map(|spread| serde_json::to_value(spread).ok())
        .collect();
    if !projection.contracts.is_empty() {
        "SCENARIO_EVALUATED_UNCALIBRATED".clone_into(&mut projection.availability.options);
    }
    if !projection.spreads.is_empty() {
        "SCENARIO_EVALUATED_UNCALIBRATED".clone_into(&mut projection.availability.spreads);
    } else if projection.forecast_acceptance.is_some() && !forecast_is_accepted(projection) {
        "FORECAST_ABSTAINED".clone_into(&mut projection.availability.spreads);
    }
    Some((
        option_projection.simulation_spread_evaluations,
        option_projection.counterfactual_spread_evaluations,
        option_projection.timings,
    ))
}

#[allow(clippy::cast_precision_loss)]
fn forecast_compatibility_summary(
    projection: &ReplayUiProjection,
    contracts: &[tasty6_options::ContractUiView],
    spreads: &[SpreadCandidate],
    policy: ForecastCompatibilityPolicy,
    activation: Option<&ForecastCompatibilityActivation>,
) -> Option<ForecastCompatibilitySummary> {
    let forecast: TastyCastForecast =
        serde_json::from_value(projection.tastycast.as_ref()?.clone()).ok()?;
    let horizon_seconds = projection.horizon_minutes?.saturating_mul(60);
    let forecast_id = forecast.forecast_id.to_string();
    let snapshot_id = projection.snapshot_id.as_str();
    let mut evidence = Vec::with_capacity(contracts.len() + spreads.len());

    for contract in contracts {
        let upside = contract.side == "CALL";
        evidence.push(assess_forecast_compatibility(
            &forecast_id,
            snapshot_id,
            &contract.candidate_id.to_string(),
            if upside { "LONG_CALL" } else { "LONG_PUT" },
            CompatibilityObjective::ReachEconomicBreakeven,
            compatibility_barrier(
                &forecast,
                contract.breakeven,
                horizon_seconds,
                upside,
                "ECONOMIC_BREAKEVEN",
                activation,
            ),
            compatibility_barrier(
                &forecast,
                contract.strike,
                horizon_seconds,
                upside,
                "STRIKE",
                activation,
            ),
            policy,
        ));
    }
    for spread in spreads {
        let (kind, upside) = match spread.kind {
            SpreadKind::BullCallDebit => ("BULL_CALL_DEBIT", true),
            SpreadKind::BullPutCredit => ("BULL_PUT_CREDIT", false),
            SpreadKind::BearPutDebit => ("BEAR_PUT_DEBIT", false),
            SpreadKind::BearCallCredit => ("BEAR_CALL_CREDIT", true),
        };
        let objective = if spread.price_effect == PriceEffect::Credit {
            CompatibilityObjective::DefendEconomicBreakeven
        } else {
            CompatibilityObjective::ReachEconomicBreakeven
        };
        evidence.push(assess_forecast_compatibility(
            &forecast_id,
            snapshot_id,
            &spread.candidate_id.to_string(),
            kind,
            objective,
            compatibility_barrier(
                &forecast,
                spread.breakeven_micros as f64 / 1_000_000.0,
                horizon_seconds,
                upside,
                "ECONOMIC_BREAKEVEN",
                activation,
            ),
            compatibility_barrier(
                &forecast,
                spread.short_leg.strike_micros as f64 / 1_000_000.0,
                horizon_seconds,
                upside,
                "SHORT_STRIKE",
                activation,
            ),
            policy,
        ));
    }
    Some(ForecastCompatibilitySummary::from_evidence(evidence))
}

fn compatibility_barrier(
    forecast: &TastyCastForecast,
    price: f64,
    horizon_seconds: u32,
    upside: bool,
    level: &'static str,
    activation: Option<&ForecastCompatibilityActivation>,
) -> Option<CompatibilityBarrierEvidence> {
    let surface = forecast.barrier_surface.as_ref()?;
    let already_reached = if upside {
        price <= forecast.source_price
    } else {
        price >= forecast.source_price
    };
    if already_reached {
        let barrier = CompatibilityBarrierEvidence {
            level,
            side: if upside { "UPSIDE" } else { "DOWNSIDE" },
            price,
            normalized_distance: 0.0,
            horizon_seconds,
            raw_probability_touch: 1.0,
            probability_touch: 1.0,
            probability_terminal_cross: 1.0,
            touch_time_p50_seconds: Some(0.0),
            confidence_lower: Some(1.0),
            confidence_upper: Some(1.0),
            authority: "OBSERVED_AT_DECISION".to_owned(),
            model_version: surface.version.clone(),
            challenger_probability_touch: Some(1.0),
            challenger_touch_time_p50_seconds: Some(0.0),
            challenger_authority: surface
                .barriers
                .iter()
                .find_map(|barrier| barrier.challenger.as_ref())
                .map(|challenger| challenger.authority.clone()),
            challenger_model_version: surface
                .barriers
                .iter()
                .find_map(|barrier| barrier.challenger.as_ref())
                .map(|challenger| challenger.model_version.clone()),
        };
        return Some(activation.map_or(barrier.clone(), |artifact| {
            apply_barrier_calibration(barrier, artifact)
        }));
    }
    let crossing = forecast.crossing_forecast(price)?;
    let horizon = crossing
        .probabilities
        .iter()
        .find(|item| item.horizon_seconds == horizon_seconds)?;
    let challenger_horizon = crossing.challenger.as_ref().and_then(|challenger| {
        challenger
            .probabilities
            .iter()
            .find(|item| item.horizon_seconds == horizon_seconds)
            .map(|probability| (challenger, probability))
    });
    let barrier = CompatibilityBarrierEvidence {
        level,
        side: if upside { "UPSIDE" } else { "DOWNSIDE" },
        price,
        normalized_distance: crossing.normalized_distance,
        horizon_seconds,
        raw_probability_touch: horizon.probability_touch,
        probability_touch: horizon.probability_touch,
        probability_terminal_cross: horizon.probability_terminal_cross,
        touch_time_p50_seconds: crossing.touch_time_p50_seconds,
        confidence_lower: None,
        confidence_upper: None,
        authority: crossing.authority,
        model_version: crossing.model_version,
        challenger_probability_touch: challenger_horizon
            .map(|(_, probability)| probability.probability_touch),
        challenger_touch_time_p50_seconds: challenger_horizon
            .and_then(|(challenger, _)| challenger.touch_time_p50_seconds),
        challenger_authority: challenger_horizon
            .map(|(challenger, _)| challenger.authority.clone()),
        challenger_model_version: challenger_horizon
            .map(|(challenger, _)| challenger.model_version.clone()),
    };
    Some(activation.map_or(barrier.clone(), |artifact| {
        apply_barrier_calibration(barrier, artifact)
    }))
}

fn sim_market_quote(event: &EventEnvelope) -> Result<Option<SimMarketQuote>> {
    if event.event_type != "MARKET_QUOTE" {
        return Ok(None);
    }
    let Some(symbol) = event.payload.get("symbol").and_then(Value::as_str) else {
        return Ok(None);
    };
    let Some(fields) = event.payload.get("fields") else {
        return Ok(None);
    };
    let (Some(bid), Some(ask), Some(bid_size), Some(ask_size), Some(source_timestamp)) = (
        number(fields, "bidPrice"),
        number(fields, "askPrice"),
        quote_size(fields, "bidSize"),
        quote_size(fields, "askSize"),
        provider_source(event),
    ) else {
        return Ok(None);
    };
    if bid <= 0.0 || ask < bid {
        return Ok(None);
    }
    Ok(Some(SimMarketQuote {
        symbol: symbol.to_owned(),
        bid_micros: dollars_to_micros(bid)?,
        ask_micros: dollars_to_micros(ask)?,
        bid_size,
        ask_size,
        source_timestamp,
        received_at: event.decision_timestamp,
        authority: "AUTHORITATIVE".to_owned(),
        timestamp_basis: event
            .payload
            .get("timestamp_basis")
            .and_then(Value::as_str)
            .unwrap_or("UNKNOWN")
            .to_owned(),
    }))
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn quote_size(fields: &Value, key: &str) -> Option<u32> {
    let value = number(fields, key)?;
    (value.is_finite() && value >= 1.0 && value <= f64::from(u32::MAX))
        .then(|| value.floor() as u32)
}

fn position_close_cash_flow(
    position: &ManagedPosition,
    quotes: &BTreeMap<String, SimMarketQuote>,
) -> Option<(i64, DateTime<Utc>)> {
    let mut per_share = 0_i64;
    let mut source_timestamp = None;
    for leg in &position.legs {
        let quote = quotes.get(&leg.symbol)?;
        let price = match leg.side {
            LegSide::Long => quote.bid_micros,
            LegSide::Short => quote.ask_micros.checked_neg()?,
        };
        per_share = per_share.checked_add(price.checked_mul(i64::from(leg.quantity))?)?;
        source_timestamp = Some(source_timestamp.map_or(quote.source_timestamp, |current| {
            std::cmp::min(current, quote.source_timestamp)
        }));
    }
    let quantity = i64::from(position.quantity.unsigned_abs());
    Some((
        per_share
            .checked_mul(i64::from(position.multiplier))?
            .checked_mul(quantity)?,
        source_timestamp?,
    ))
}

/// Estimates the return that would be realized if a newly selected spread filled at its limit and
/// was immediately liquidated at the current conservative natural-side quotes. This deliberately
/// includes entry commissions and modeled exit fees. Candidates born at or near their stop are
/// rejected before an order can exist; delaying management would only conceal the bad economics.
#[allow(clippy::cast_precision_loss)]
fn conservative_entry_liquidation_return_on_risk(
    candidate: &SpreadCandidate,
    quotes: &BTreeMap<String, SimMarketQuote>,
    limit_price_micros: i64,
    at: DateTime<Utc>,
) -> Option<f64> {
    if limit_price_micros <= 0 || candidate.max_loss_micros <= 0 {
        return None;
    }
    let long_quote = quotes.get(&candidate.long_leg.symbol)?;
    let short_quote = quotes.get(&candidate.short_leg.symbol)?;
    for quote in [long_quote, short_quote] {
        let age_ms = (at - quote.source_timestamp).num_milliseconds();
        if !(0..=2_000).contains(&age_ms) {
            return None;
        }
    }
    let close_per_share = long_quote
        .bid_micros
        .checked_mul(i64::from(candidate.long_leg.quantity))?
        .checked_sub(
            short_quote
                .ask_micros
                .checked_mul(i64::from(candidate.short_leg.quantity))?,
        )?;
    let multiplier = i64::from(candidate.multiplier);
    let closing_cash = close_per_share.checked_mul(multiplier)?;
    let contracts = i64::from(candidate.long_leg.quantity)
        .checked_add(i64::from(candidate.short_leg.quantity))?;
    let entry_commission = contracts
        .checked_mul(SIM_ENTRY_COMMISSION_MICROS_PER_CONTRACT)?
        .checked_add(SIM_ENTRY_FIXED_ORDER_FEE_MICROS)?;
    let gross_entry = limit_price_micros.checked_mul(multiplier)?;
    let opening_cash = match candidate.price_effect {
        PriceEffect::Debit => gross_entry.checked_neg()?.checked_sub(entry_commission)?,
        PriceEffect::Credit => gross_entry.checked_sub(entry_commission)?,
    };
    let pnl = opening_cash
        .checked_add(closing_cash)?
        .checked_sub(candidate.exit_fees_micros)?;
    Some(pnl as f64 / candidate.max_loss_micros as f64)
}

fn same_spread_legs(candidate: &SpreadCandidate, position: &ManagedPosition) -> bool {
    position.legs.len() == 2
        && position.legs.iter().any(|leg| {
            leg.symbol == candidate.long_leg.symbol && leg.side == candidate.long_leg.side
        })
        && position.legs.iter().any(|leg| {
            leg.symbol == candidate.short_leg.symbol && leg.side == candidate.short_leg.side
        })
}

#[allow(clippy::cast_precision_loss)]
fn runtime_position_ui(state: &RuntimePositionEvidence) -> Option<UiPosition> {
    let update = state.latest.as_ref()?;
    let maximum_loss = update.position.maximum_loss_micros as f64 / 1_000_000.0;
    let target_value = state
        .policy
        .profit_target_return_on_risk
        .map(|threshold| threshold * maximum_loss);
    let stop_value = state
        .policy
        .stop_loss_return_on_risk
        .map(|threshold| threshold * maximum_loss);
    Some(UiPosition {
        position_id: update.position.position_id.clone(),
        source: "SIM".to_owned(),
        symbol: update.position.symbol.clone(),
        structure: update.position.structure.clone(),
        quantity: f64::from(update.position.quantity),
        opened_at: update.position.opened_at,
        entry_value: update.position.entry_cash_flow_micros.unsigned_abs() as f64 / 1_000_000.0,
        mark_value: Some(update.mark.close_cash_flow_micros.unsigned_abs() as f64 / 1_000_000.0),
        unrealized_pnl: Some(update.decision.after_cost_pnl_micros as f64 / 1_000_000.0),
        max_loss: Some(maximum_loss),
        target_value,
        stop_value,
        exit_deadline: state.policy.time_exit_at,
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
        policy_version: update.decision.policy_version.clone(),
        decision_at: Some(update.decision.decided_at),
        reason_codes: update.decision.reason_codes.clone(),
        prediction_id: update.position.prediction_id.to_string(),
        candidate_id: update.position.candidate_id.to_string(),
        legs: update
            .position
            .legs
            .iter()
            .map(|leg| UiPositionLeg {
                contract_id: leg.symbol.clone(),
                action: match leg.side {
                    LegSide::Long => "BUY",
                    LegSide::Short => "SELL",
                }
                .to_owned(),
                side: match leg.right {
                    OptionRight::Call => "CALL",
                    OptionRight::Put => "PUT",
                }
                .to_owned(),
                strike: leg.strike_micros as f64 / 1_000_000.0,
                quantity: leg.quantity,
            })
            .collect(),
        mark_history: state.history.iter().cloned().collect(),
        entry_probability_profit: Some(state.entry_probability_profit),
        current_probability_profit: Some(state.current_probability_profit),
        probability_target_before_stop: Some(state.probability_target),
        probability_stop_before_target: Some(state.probability_stop),
        probability_authority_level: Some("SCENARIO_EVALUATED".to_owned()),
        probability_updated_at: Some(state.probability_updated_at),
    })
}

#[allow(clippy::cast_precision_loss)]
fn position_mark_ui(update: &PositionUpdate, probability_profit: Option<f64>) -> UiPositionMark {
    UiPositionMark {
        at: update.decision.decided_at,
        mark_value: Some(update.mark.close_cash_flow_micros.unsigned_abs() as f64 / 1_000_000.0),
        unrealized_pnl: Some(update.decision.after_cost_pnl_micros as f64 / 1_000_000.0),
        return_on_risk: Some(update.decision.return_on_risk),
        underlying_price: Some(update.mark.underlying_price_micros as f64 / 1_000_000.0),
        probability_profit,
    }
}

const fn position_status_label(value: PositionStatus) -> &'static str {
    match value {
        PositionStatus::Open => "OPEN",
        PositionStatus::ExitPending => "EXIT_PENDING",
        PositionStatus::Closed => "CLOSED",
    }
}

const fn spread_kind_label(value: SpreadKind) -> &'static str {
    match value {
        SpreadKind::BullCallDebit => "BULL_CALL_DEBIT",
        SpreadKind::BullPutCredit => "BULL_PUT_CREDIT",
        SpreadKind::BearPutDebit => "BEAR_PUT_DEBIT",
        SpreadKind::BearCallCredit => "BEAR_CALL_CREDIT",
    }
}

const fn manager_action_label(value: ManagerAction) -> &'static str {
    match value {
        ManagerAction::Hold => "HOLD",
        ManagerAction::ExitRequired => "EXIT_REQUIRED",
        ManagerAction::ManagementBlocked => "MANAGEMENT_BLOCKED",
        ManagerAction::Closed => "CLOSED",
    }
}

const fn exit_trigger_label(value: ExitTrigger) -> &'static str {
    match value {
        ExitTrigger::ProfitTarget => "PROFIT_TARGET",
        ExitTrigger::StopLoss => "STOP_LOSS",
        ExitTrigger::SignalInvalidation => "SIGNAL_INVALIDATION",
        ExitTrigger::TimeExit => "TIME_EXIT",
        ExitTrigger::ExpirationRisk => "EXPIRATION_RISK",
        ExitTrigger::PortfolioRisk => "PORTFOLIO_RISK",
        ExitTrigger::DataUnhealthy => "DATA_UNHEALTHY",
        ExitTrigger::AlreadyClosed => "ALREADY_CLOSED",
    }
}

const fn execution_instruction_label(value: ExecutionInstruction) -> &'static str {
    match value {
        ExecutionInstruction::None => "NONE",
        ExecutionInstruction::AutoExitSimulation => "AUTO_EXIT_SIMULATION",
        ExecutionInstruction::ProposeLiveExitRequiresArm => "PROPOSE_LIVE_EXIT_REQUIRES_ARM",
        ExecutionInstruction::AwaitHealthyMark => "AWAIT_HEALTHY_MARK",
    }
}

#[allow(clippy::cast_precision_loss)]
fn mean_matching(values: &[i64], predicate: impl Fn(i64) -> bool) -> Option<f64> {
    let selected = values
        .iter()
        .copied()
        .filter(|value| predicate(*value))
        .collect::<Vec<_>>();
    (!selected.is_empty())
        .then(|| selected.iter().copied().sum::<i64>() as f64 / selected.len() as f64)
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]
fn quantile_i64(values: &[i64], probability: f64) -> Option<i64> {
    if values.is_empty() {
        return None;
    }
    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    let index = ((sorted.len() - 1) as f64 * probability)
        .round()
        .clamp(0.0, (sorted.len() - 1) as f64) as usize;
    sorted.get(index).copied()
}

fn expected_shortfall_i64(values: &[i64], probability: f64) -> Option<f64> {
    let threshold = quantile_i64(values, probability)?;
    mean_matching(values, |value| value <= threshold)
}

fn maximum_drawdown(values: &[i64]) -> i64 {
    let mut equity = 0_i64;
    let mut peak = 0_i64;
    let mut drawdown = 0_i64;
    for value in values {
        equity = equity.saturating_add(*value);
        peak = peak.max(equity);
        drawdown = drawdown.max(peak.saturating_sub(equity));
    }
    drawdown
}

fn parse_prediction_id(value: &str) -> Result<PredictionId> {
    serde_json::from_value(Value::String(value.to_owned())).context("invalid prediction id")
}

fn parse_snapshot_id(value: &str) -> Result<SnapshotId> {
    serde_json::from_value(Value::String(value.to_owned())).context("invalid snapshot id")
}

#[allow(clippy::cast_possible_truncation)]
fn dollars_to_micros(value: f64) -> Result<i64> {
    let scaled = value * 1_000_000.0;
    if !scaled.is_finite() || !(0.0..=9_000_000_000_000_000_000.0).contains(&scaled) {
        bail!("invalid nonnegative monetary value")
    }
    Ok(scaled.round() as i64)
}

fn live_liquidity_score(bid: f64, ask: f64) -> f64 {
    if !bid.is_finite() || !ask.is_finite() || bid < 0.0 || ask <= 0.0 || ask < bid {
        return 0.0;
    }
    let midpoint = f64::midpoint(bid, ask).max(0.01);
    (100.0 * (1.0 - (ask - bid) / midpoint)).clamp(0.0, 100.0)
}

fn attach_tastycast(
    projection: &mut ReplayUiProjection,
    state_dir: Option<&Path>,
    symbol: &str,
    now: DateTime<Utc>,
    engine_source_at: Option<DateTime<Utc>>,
) -> Result<()> {
    let Some(state_dir) = state_dir else {
        return Ok(());
    };
    let path = state_dir.join("latest").join(format!("{symbol}.json"));
    let Ok(bytes) = fs::read(&path) else {
        return Ok(());
    };
    let mut evidence: Value = serde_json::from_slice(&bytes)
        .with_context(|| format!("invalid TastyCast projection {}", path.display()))?;
    if evidence.get("symbol").and_then(Value::as_str) != Some(symbol) {
        bail!("TastyCast symbol mismatch for {symbol}")
    }
    let decision = evidence
        .get("decisionTimestamp")
        .and_then(Value::as_str)
        .and_then(|value| DateTime::parse_from_rfc3339(value).ok())
        .map(|value| value.with_timezone(&Utc))
        .context("TastyCast decision timestamp missing")?;
    let age_ms = (now - decision).num_milliseconds().max(0);
    if age_ms > 30_000 {
        return Ok(());
    }
    let forecast: TastyCastForecast = serde_json::from_value(evidence.clone())
        .context("TastyCast forecast contract is invalid")?;
    // The forecast sidecar and session engine consume the same source journal independently. A
    // forecast that is ahead of this engine's consumed source tail must not be attached to an
    // older underlying snapshot; doing so creates a plausible-looking but impossible lineage.
    let Some(engine_source_at) = engine_source_at else {
        return Ok(());
    };
    let lineage_tolerance = chrono::Duration::seconds(1);
    if forecast.decision_timestamp > engine_source_at + lineage_tolerance
        || forecast.source_price_timestamp > engine_source_at + lineage_tolerance
    {
        return Ok(());
    }
    let horizon = evidence
        .get("horizons")
        .and_then(Value::as_array)
        .and_then(|items| {
            items
                .iter()
                .find(|item| item.get("horizonSeconds").and_then(Value::as_u64) == Some(300))
        })
        .context("TastyCast 300-second horizon missing")?;
    let path_points = horizon
        .get("path")
        .and_then(Value::as_array)
        .context("TastyCast path missing")?;
    if path_points.is_empty() {
        bail!("TastyCast path is empty")
    }
    projection.prediction_id = evidence
        .get("forecastId")
        .and_then(Value::as_str)
        .map(str::to_owned);
    align_actual_history_to_forecast(projection, decision, forecast.source_price);
    projection.decision_timestamp = decision;
    projection.horizon_minutes = Some(5);
    projection.snapshot_id = evidence
        .get("sourceSnapshotId")
        .and_then(Value::as_str)
        .unwrap_or(&projection.snapshot_id)
        .to_owned();
    projection.underlying_price = forecast.source_price;
    projection.model_up_probability = horizon.get("probabilityUp").and_then(Value::as_f64);
    projection.confidence = horizon.get("directionAgreement").and_then(Value::as_f64);
    projection.calibration_version = evidence
        .get("calibrationVersion")
        .and_then(Value::as_str)
        .map(str::to_owned);
    projection.model_version = evidence
        .get("ensembleVersion")
        .and_then(Value::as_str)
        .map(str::to_owned);
    projection.forecast.clone_from(path_points);
    "AVAILABLE_UNVALIDATED_ENSEMBLE".clone_into(&mut projection.availability.prediction);
    projection.forecast_acceptance = assess_forecast(&forecast, 300)
        .map(serde_json::to_value)
        .transpose()?;
    let mut strikes = projection
        .option_chain
        .iter()
        .map(|reference| reference.strike)
        .filter(|strike| strike.is_finite() && *strike > 0.0)
        .collect::<Vec<_>>();
    strikes.sort_by(f64::total_cmp);
    strikes.dedup_by(|left, right| (*left - *right).abs() <= 1e-9);
    let strike_map = strikes
        .into_iter()
        .filter_map(|strike| forecast.crossing_forecast(strike))
        .collect::<Vec<_>>();
    if let Some(object) = evidence.as_object_mut() {
        object.insert("strikeMap".to_owned(), serde_json::to_value(strike_map)?);
    }
    projection.tastycast = Some(evidence);
    Ok(())
}

#[allow(clippy::cast_precision_loss)]
fn align_actual_history_to_forecast(
    projection: &mut ReplayUiProjection,
    forecast_decision: DateTime<Utc>,
    source_price: f64,
) {
    let offset_minutes =
        (projection.decision_timestamp - forecast_decision).num_milliseconds() as f64 / 60_000.0;
    for point in &mut projection.actual {
        point.minute += offset_minutes;
    }
    projection.actual.retain(|point| point.minute <= 0.0);
    if let Some(last) = projection.actual.last_mut()
        && last.minute.abs() <= 1e-9
    {
        last.price = source_price;
    } else {
        projection.actual.push(tasty6_replay::UiPricePoint {
            minute: 0.0,
            price: source_price,
        });
    }
}

fn forecast_is_accepted(projection: &ReplayUiProjection) -> bool {
    let accepted = projection
        .forecast_acceptance
        .as_ref()
        .and_then(|value| value.get("disposition"))
        .and_then(Value::as_str)
        .is_some_and(|value| matches!(value, "ACCEPTED_CALIBRATED" | "ACCEPTED_UNCALIBRATED"));
    accepted && forecast_acceptance_id(projection).is_some()
}

fn apply_strike_gate_acceptance_authority(
    projection: &mut ReplayUiProjection,
    policy: ForecastCompatibilityPolicy,
    activation: Option<&ForecastCompatibilityActivation>,
) {
    let eligible = policy.mode == CompatibilityGateMode::Hard
        && activation
            .and_then(|artifact| ForecastCompatibilityPolicy::from_activation(artifact).ok())
            .is_some_and(|qualified| qualified.mode == CompatibilityGateMode::Hard)
        && forecast_is_accepted(projection);
    let Some(acceptance) = projection
        .forecast_acceptance
        .as_mut()
        .and_then(Value::as_object_mut)
    else {
        return;
    };
    acceptance.insert("strikeGateEligible".to_owned(), Value::Bool(eligible));
    acceptance.insert(
        "researchEligible".to_owned(),
        Value::Bool(
            acceptance
                .get("disposition")
                .and_then(Value::as_str)
                .is_some_and(|value| value != "ABSTAIN"),
        ),
    );
    if eligible {
        acceptance.insert(
            "authority".to_owned(),
            Value::String("STRIKE_GATE_ELIGIBLE".to_owned()),
        );
    }
}

fn forecast_acceptance_id(projection: &ReplayUiProjection) -> Option<&str> {
    projection
        .forecast_acceptance
        .as_ref()
        .and_then(|value| value.get("acceptanceId"))
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
}

fn prediction_payload(prediction: &BaselinePrediction, config: &PredictionConfig) -> Result<Value> {
    let source_price = prediction
        .source_price
        .context("prediction has no source price")?;
    let probability_up = prediction
        .probability_up
        .context("prediction has no probability")?;
    let expected_return = prediction
        .expected_return
        .context("prediction has no expected return")?;
    let snapshot_id = prediction
        .source_snapshot_id
        .context("prediction has no snapshot")?;
    let sigma = prediction
        .lookback_return
        .map_or(config.probability_scale_return, f64::abs)
        .max(config.probability_scale_return * 0.5)
        * (f64::from(prediction.horizon_seconds) / f64::from(config.lookback_seconds)).sqrt();
    let confidence = ((probability_up - 0.5).abs() * 2.0).clamp(0.0, 1.0);
    let forecast = [0.0_f64, 0.25, 0.5, 0.75, 1.0]
        .into_iter()
        .map(|fraction| {
            let mean = expected_return * fraction;
            let scaled_sigma = sigma * fraction.sqrt();
            let projected = |deviation: f64| (source_price * (1.0 + deviation)).max(f64::EPSILON);
            json!({
                "minute": f64::from(prediction.horizon_seconds) * fraction / 60.0,
                "price": projected(mean),
                "p10": projected(mean - 1.281_551_565_544_600_4 * scaled_sigma),
                "p25": projected(mean - 0.674_489_750_196_081_7 * scaled_sigma),
                "p50": projected(mean),
                "p75": projected(mean + 0.674_489_750_196_081_7 * scaled_sigma),
                "p90": projected(mean + 1.281_551_565_544_600_4 * scaled_sigma),
            })
        })
        .collect::<Vec<_>>();
    Ok(json!({
        "prediction_id": prediction.prediction_id,
        "symbol": prediction.symbol,
        "decision_timestamp": prediction.decision_timestamp,
        "horizon_seconds": prediction.horizon_seconds,
        "probability_up": probability_up,
        "probability_down": 1.0 - probability_up,
        "expected_return": expected_return,
        "confidence": confidence,
        "uncertainty": 1.0 - confidence,
        "snapshot_id": snapshot_id,
        "model_version": prediction.model_version,
        "calibration_version": "UNCALIBRATED_BUILD4_BASELINE_V1",
        "validation_status": "UNVALIDATED_BASELINE",
        "forecast": forecast,
    }))
}

fn make_live_read_only(
    projection: &mut ReplayUiProjection,
    generated_at: DateTime<Utc>,
    freshness_ms: u64,
    running: bool,
    connected: bool,
) {
    (if connected {
        "HYBRID_READ_ONLY"
    } else {
        "STALE"
    })
    .clone_into(&mut projection.provenance.data_state);
    (if connected {
        "Live tastytrade market data · forecast observation · simulated execution offline"
    } else {
        "Live market projection stale · simulation paused"
    })
    .clone_into(&mut projection.provenance.label);
    projection.provenance.generated_at = generated_at;
    (if connected {
        "CONNECTED"
    } else if running {
        "RECONNECTING"
    } else {
        "DISCONNECTED"
    })
    .clone_into(&mut projection.operating_context.connection_state);
    "SIM".clone_into(&mut projection.operating_context.execution_mode);
    "PROD".clone_into(&mut projection.operating_context.broker_environment);
    projection.operating_context.latency_ms = None;
    projection.operating_context.latency_source = None;
    projection.operating_context.measured_at = None;
    "NONE".clone_into(&mut projection.live_control.broker_write_capability);
    "UNAVAILABLE".clone_into(&mut projection.live_control.gateway_state);
    projection.live_control.arm_endpoint = None;
    projection.live_control.gate_decision_id = None;
    projection.live_control.order_fingerprint = None;
    projection.freshness_ms = freshness_ms;
    "NO_FRESH_SCENARIO_EVALUATION".clone_into(&mut projection.availability.spreads);
    "NO_OPEN_OR_MANAGED_POSITIONS".clone_into(&mut projection.availability.positions);
    "OBSERVATION_ONLY_NO_ORDER_LOOP".clone_into(&mut projection.availability.simulation);
}

fn apply_simulation_projection_state(
    projection: &mut ReplayUiProjection,
    simulation_active: bool,
    connected: bool,
) {
    (if simulation_active {
        "ACTIVE_SIMULATION_EXECUTION"
    } else {
        "SIMULATION_PAUSED_SOURCE_STALE"
    })
    .clone_into(&mut projection.availability.simulation);
    projection.provenance.label = if simulation_active {
        "Live tastytrade market data · SIM execution active · broker write locked".to_owned()
    } else if connected {
        "Live tastytrade market data · SIM execution paused · broker write locked".to_owned()
    } else {
        "Live market projection stale · SIM execution paused · broker write locked".to_owned()
    };
}

fn atomic_write_bytes(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().context("output path has no parent")?;
    fs::create_dir_all(parent)?;
    let partial = path.with_extension("partial");
    fs::write(&partial, bytes)?;
    fs::rename(partial, path)?;
    Ok(())
}

fn load_research_trade_archive(path: &Path) -> Result<BTreeMap<String, ResearchTradeProjection>> {
    if !path.exists() {
        return Ok(BTreeMap::new());
    }
    let metadata = fs::metadata(path)?;
    if metadata.len() > MAX_RESEARCH_TRADE_ARCHIVE_BYTES {
        bail!(
            "research trade archive {} exceeds {} bytes",
            path.display(),
            MAX_RESEARCH_TRADE_ARCHIVE_BYTES
        )
    }
    let archive: ResearchTradeArchive = serde_json::from_slice(&fs::read(path)?)
        .with_context(|| format!("could not decode research trade archive {}", path.display()))?;
    if archive.schema_version != RESEARCH_TRADE_ARCHIVE_SCHEMA_VERSION {
        bail!(
            "research trade archive {} has unsupported schema {}",
            path.display(),
            archive.schema_version
        )
    }
    if archive.trades.len() > RESEARCH_TRADE_ARCHIVE_LIMIT {
        bail!(
            "research trade archive {} exceeds the {} trade bound",
            path.display(),
            RESEARCH_TRADE_ARCHIVE_LIMIT
        )
    }
    let mut trades = BTreeMap::new();
    for trade in archive.trades {
        if trade.status != "CLOSED" || trade.pnl_micros.is_none() || trade.closed_at.is_none() {
            bail!(
                "research trade archive {} contains a non-final trade",
                path.display()
            )
        }
        if trades.insert(trade.trade_id.clone(), trade).is_some() {
            bail!(
                "research trade archive {} contains duplicate trade ids",
                path.display()
            )
        }
    }
    Ok(trades)
}

fn load_strike_model_evidence(path: &Path) -> Result<Value> {
    let metadata = fs::metadata(path)
        .with_context(|| format!("strike-model evidence {} is unavailable", path.display()))?;
    if !metadata.is_file() || metadata.len() > MAX_STRIKE_EVIDENCE_REPORT_BYTES {
        bail!("strike-model evidence must be a bounded regular file")
    }
    let value: Value = serde_json::from_slice(&fs::read(path)?)?;
    if value.get("schemaVersion").and_then(Value::as_u64) != Some(1)
        || value.get("status").and_then(Value::as_str) != Some("V3_1_SHADOW_EVIDENCE")
        || value.get("authority").and_then(Value::as_str) != Some("NO_PROMOTION_AUTHORITY")
    {
        bail!("strike-model evidence failed its read-only runtime contract")
    }
    Ok(value)
}

fn executable_code_version() -> Result<String> {
    let executable = env::current_exe().context("could not locate session-engine binary")?;
    Ok(format!(
        "{}+sha256:{}",
        env!("CARGO_PKG_VERSION"),
        tasty6_core::sha256_file(&executable)?
    ))
}

fn load_compatibility_activation(
    path: Option<&Path>,
) -> Result<Option<ForecastCompatibilityActivation>> {
    let Some(path) = path else {
        return Ok(None);
    };
    let metadata = fs::metadata(path).with_context(|| {
        format!(
            "forecast compatibility activation {} is unavailable",
            path.display()
        )
    })?;
    if !metadata.is_file() || metadata.len() > 16 * 1024 * 1024 {
        bail!("forecast compatibility activation must be a bounded regular file")
    }
    let activation: ForecastCompatibilityActivation = serde_json::from_slice(&fs::read(path)?)?;
    ForecastCompatibilityPolicy::from_activation(&activation).map_err(anyhow::Error::msg)?;
    Ok(Some(activation))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn compatibility_barrier(probability: f64) -> CompatibilityBarrierEvidence {
        CompatibilityBarrierEvidence {
            level: "ECONOMIC_BREAKEVEN",
            side: "UPSIDE",
            price: 190.0,
            normalized_distance: 1.0,
            horizon_seconds: 300,
            raw_probability_touch: probability,
            probability_touch: probability,
            probability_terminal_cross: probability / 2.0,
            touch_time_p50_seconds: Some(180.0),
            confidence_lower: None,
            confidence_upper: None,
            authority: "ANALYTICAL_BASELINE_UNCALIBRATED".to_owned(),
            model_version: "barrier-v1".to_owned(),
            challenger_probability_touch: None,
            challenger_touch_time_p50_seconds: None,
            challenger_authority: None,
            challenger_model_version: None,
        }
    }

    #[test]
    fn shadow_rejections_enter_stratified_research_without_gate_authority() {
        let evidence = vec![
            assess_forecast_compatibility(
                "forecast",
                "snapshot",
                "debit",
                "BULL_CALL_DEBIT",
                CompatibilityObjective::ReachEconomicBreakeven,
                Some(compatibility_barrier(0.01)),
                None,
                ForecastCompatibilityPolicy::shadow_v1(),
            ),
            assess_forecast_compatibility(
                "forecast",
                "snapshot",
                "credit",
                "BEAR_CALL_CREDIT",
                CompatibilityObjective::DefendEconomicBreakeven,
                Some(compatibility_barrier(0.90)),
                None,
                ForecastCompatibilityPolicy::shadow_v1(),
            ),
        ];
        assert!(evidence.iter().all(|item| !item.gate_eligible));
        assert!(evidence.iter().all(|item| item.research_eligible));
        let selected =
            select_counterfactual_samples(&ForecastCompatibilitySummary::from_evidence(evidence));
        assert_eq!(selected.len(), 2);
        assert!(selected.contains_key("debit"));
        assert!(selected.contains_key("credit"));
        assert!(selected.values().all(|item| {
            item.sampled_count == 2
                && item.eligible_rejected_count == 2
                && (item.inclusion_probability - 1.0).abs() < f64::EPSILON
                && item.sampling_hash.len() == 64
        }));
    }

    #[test]
    fn market_quote_mid_is_preferred() {
        let event = test_event(
            "MARKET_QUOTE",
            json!({"symbol":"AMD","fields":{"bidPrice":100.0,"askPrice":102.0}}),
        );
        assert_eq!(market_price(&event), Some(101.0));
    }

    #[test]
    fn entry_liquidation_gate_rejects_a_spread_born_inside_its_stop() {
        let at = Utc.with_ymd_and_hms(2026, 9, 18, 15, 0, 0).unwrap();
        let candidate = spread_candidate_for_entry_gate();
        let quotes = BTreeMap::from([
            (
                candidate.long_leg.symbol.clone(),
                sim_quote_for_entry_gate(&candidate.long_leg.symbol, 1_900_000, 2_000_000, at),
            ),
            (
                candidate.short_leg.symbol.clone(),
                sim_quote_for_entry_gate(&candidate.short_leg.symbol, 1_000_000, 1_100_000, at),
            ),
        ]);

        let return_on_risk =
            conservative_entry_liquidation_return_on_risk(&candidate, &quotes, 1_010_000, at)
                .unwrap();

        assert!(
            return_on_risk
                <= SimExecutionPolicy::default().minimum_liquidation_buffer_return_on_risk
        );
    }

    #[test]
    fn entry_liquidation_gate_allows_a_tight_mark_with_stop_buffer() {
        let at = Utc.with_ymd_and_hms(2026, 9, 18, 15, 0, 0).unwrap();
        let candidate = spread_candidate_for_entry_gate();
        let quotes = BTreeMap::from([
            (
                candidate.long_leg.symbol.clone(),
                sim_quote_for_entry_gate(&candidate.long_leg.symbol, 1_990_000, 2_000_000, at),
            ),
            (
                candidate.short_leg.symbol.clone(),
                sim_quote_for_entry_gate(&candidate.short_leg.symbol, 1_000_000, 1_010_000, at),
            ),
        ]);

        let return_on_risk =
            conservative_entry_liquidation_return_on_risk(&candidate, &quotes, 1_010_000, at)
                .unwrap();

        assert!(
            return_on_risk
                > SimExecutionPolicy::default().minimum_liquidation_buffer_return_on_risk
        );
    }

    #[test]
    fn compatibility_counterfactual_isolatedly_fills_and_records_realized_outcome() {
        let opened_at = Utc.with_ymd_and_hms(2026, 9, 18, 15, 0, 0).unwrap();
        let mut runtime = LiveSimulationRuntime::new(SimExecutionPolicy::default()).unwrap();
        let candidate = spread_candidate_for_entry_gate();
        runtime.last_market_at = Some(opened_at);
        runtime
            .underlying_prices
            .insert("AMD".to_owned(), 187_000_000);
        for quote in [
            sim_quote_for_entry_gate(&candidate.long_leg.symbol, 1_990_000, 2_000_000, opened_at),
            sim_quote_for_entry_gate(&candidate.short_leg.symbol, 1_000_000, 1_010_000, opened_at),
        ] {
            runtime.quotes.insert(quote.symbol.clone(), quote.clone());
            let events = runtime.counterfactual.exchange.on_quote(quote).unwrap();
            runtime.consume_counterfactual_events(events).unwrap();
        }
        runtime
            .consider_counterfactuals(&[CounterfactualCandidate {
                compatibility_id: "compatibility-test".to_owned(),
                candidate: candidate.clone(),
                sampling: CounterfactualSamplingMetadata::default(),
            }])
            .unwrap();

        let fill_at = opened_at + ChronoDuration::seconds(1);
        for quote in [
            sim_quote_for_entry_gate(&candidate.long_leg.symbol, 1_990_000, 2_000_000, fill_at),
            sim_quote_for_entry_gate(&candidate.short_leg.symbol, 1_000_000, 1_010_000, fill_at),
        ] {
            runtime.quotes.insert(quote.symbol.clone(), quote.clone());
            let events = runtime.counterfactual.exchange.on_quote(quote).unwrap();
            runtime.consume_counterfactual_events(events).unwrap();
        }
        assert_eq!(runtime.counterfactual.positions.len(), 1);
        assert!(runtime.positions.is_empty());
        assert_eq!(runtime.selected_orders, 0);

        let close_at = fill_at + ChronoDuration::seconds(1);
        for quote in [
            sim_quote_for_entry_gate(&candidate.long_leg.symbol, 3_000_000, 3_010_000, close_at),
            sim_quote_for_entry_gate(&candidate.short_leg.symbol, 1_000_000, 1_010_000, close_at),
        ] {
            runtime.quotes.insert(quote.symbol.clone(), quote);
        }
        runtime.mark_counterfactual_positions(close_at).unwrap();
        let outcomes = runtime.drain_counterfactual_outcomes();
        assert_eq!(outcomes.len(), 1);
        assert_eq!(outcomes[0].compatibility_id, "compatibility-test");
        assert_eq!(outcomes[0].authority, COUNTERFACTUAL_AUTHORITY);
        assert_eq!(outcomes[0].result, "WIN");
        assert!(runtime.positions.is_empty());
    }

    #[test]
    fn counterfactual_is_censored_when_research_market_data_is_withdrawn() {
        let opened_at = Utc.with_ymd_and_hms(2026, 9, 18, 15, 0, 0).unwrap();
        let mut runtime = LiveSimulationRuntime::new(SimExecutionPolicy::default()).unwrap();
        let candidate = spread_candidate_for_entry_gate();
        runtime.last_market_at = Some(opened_at);
        runtime
            .underlying_prices
            .insert("AMD".to_owned(), 187_000_000);
        runtime
            .consider_counterfactuals(&[CounterfactualCandidate {
                compatibility_id: "compatibility-censor-test".to_owned(),
                candidate: candidate.clone(),
                sampling: CounterfactualSamplingMetadata::default(),
            }])
            .unwrap();
        let fill_at = opened_at + ChronoDuration::seconds(1);
        for quote in [
            sim_quote_for_entry_gate(&candidate.long_leg.symbol, 1_990_000, 2_000_000, fill_at),
            sim_quote_for_entry_gate(&candidate.short_leg.symbol, 1_000_000, 1_010_000, fill_at),
        ] {
            runtime.quotes.insert(quote.symbol.clone(), quote.clone());
            let events = runtime.counterfactual.exchange.on_quote(quote).unwrap();
            runtime.consume_counterfactual_events(events).unwrap();
        }
        assert_eq!(runtime.counterfactual.positions.len(), 1);

        let mut event = test_event(
            "OPTION_SUBSCRIPTION_CHANGED",
            json!({
                "underlying_symbol":"AMD",
                "generation":2,
                "add":[],
                "remove":[candidate.long_leg.symbol, candidate.short_leg.symbol],
                "state":"UNSUBSCRIBED",
                "reason":"RESEARCH_CAPACITY_RECLAIMED"
            }),
        );
        event.decision_timestamp = fill_at + ChronoDuration::seconds(1);
        runtime.observe_market_event(&event).unwrap();

        assert!(runtime.counterfactual.positions.is_empty());
        let outcomes = runtime.drain_counterfactual_outcomes();
        assert_eq!(outcomes.len(), 1);
        assert!(outcomes[0].censored);
        assert_eq!(outcomes[0].result, "CENSORED");
        assert_eq!(
            outcomes[0].censor_reason.as_deref(),
            Some("RESEARCH_DATA_WITHDRAWN_ROSTER_EXIT")
        );
    }

    #[test]
    fn simulation_quote_cache_releases_unsubscribed_contracts() {
        let at = Utc.with_ymd_and_hms(2026, 9, 18, 15, 0, 0).unwrap();
        let symbol = ".AMD260918C185";
        let mut runtime = LiveSimulationRuntime::new(SimExecutionPolicy::default()).unwrap();
        runtime.quotes.insert(
            symbol.to_owned(),
            sim_quote_for_entry_gate(symbol, 1_000_000, 1_100_000, at),
        );
        let mut event = test_event(
            "OPTION_SUBSCRIPTION_CHANGED",
            json!({
                "underlying_symbol":"AMD",
                "generation":2,
                "add":[],
                "remove":[symbol],
                "state":"UNSUBSCRIBED",
                "reason":"TEST"
            }),
        );
        event.decision_timestamp = at;

        runtime.observe_market_event(&event).unwrap();

        assert!(!runtime.quotes.contains_key(symbol));
    }

    #[test]
    fn cold_recovery_skips_only_obsolete_high_frequency_market_ticks() {
        let now = Utc.with_ymd_and_hms(2026, 9, 16, 16, 0, 1).unwrap();
        let old_quote = test_event(
            "MARKET_QUOTE",
            json!({"symbol":"AMD","fields":{"bidPrice":100.0,"askPrice":102.0}}),
        );
        let old_summary = test_event(
            "MARKET_SUMMARY",
            json!({"symbol":"AMD","fields":{"prevDayClosePrice":99.0}}),
        );
        let recent_now = Utc.with_ymd_and_hms(2026, 9, 16, 15, 14, 59).unwrap();

        assert!(obsolete_high_frequency_recovery_tick(&old_quote, now));
        assert!(!obsolete_high_frequency_recovery_tick(&old_summary, now));
        assert!(!obsolete_high_frequency_recovery_tick(
            &old_quote, recent_now
        ));
    }

    #[test]
    fn projection_events_route_only_to_their_owning_underlying() {
        let quote = test_event(
            "MARKET_QUOTE",
            json!({"symbol":"amd","fields":{"bidPrice":100.0,"askPrice":102.0}}),
        );
        let chain = test_event(
            "BOUNDED_OPTION_CHAIN_SELECTED",
            json!({"underlying":"spy","contracts":[]}),
        );
        let option_quote = test_event(
            "OPTION_QUOTE",
            json!({"symbol":".AMD260918C100","fields":{"bidPrice":1.0,"askPrice":1.1}}),
        );

        assert_eq!(projection_event_symbol(&quote).as_deref(), Some("AMD"));
        assert_eq!(projection_event_symbol(&chain).as_deref(), Some("SPY"));
        assert_eq!(projection_event_symbol(&option_quote), None);
    }

    #[test]
    fn predictive_focus_is_primary_plus_at_most_ten_each_direction() {
        let movers = (0..14)
            .flat_map(|index| {
                ["UP", "DOWN"].map(|direction| tasty6_replay::UiMover {
                    symbol: format!("{direction}{index:02}"),
                    direction: direction.to_owned(),
                    rank: index + 1,
                    previous_rank: index + 1,
                    price: 100.0,
                    change_percent: if direction == "UP" { 1.0 } else { -1.0 },
                    model_up_probability: None,
                    freshness_ms: 1,
                    sparkline: vec![1.0, 1.0],
                    status: "MOVER".to_owned(),
                    window_seconds: 23_400,
                    rank_velocity: None,
                    rank_persistence: 0,
                    spread_quality: None,
                    volume_ratio: None,
                    realized_volatility_change: None,
                })
            })
            .collect::<Vec<_>>();
        let focus = bounded_predictive_symbols(&movers, "SPY");
        assert_eq!(focus.len(), 21);
        assert!(focus.contains("SPY"));
        assert!(!focus.contains("UP10"));
        assert!(!focus.contains("DOWN10"));
    }

    #[test]
    fn live_projection_never_acquires_write_authority() {
        let source = serde_json::from_slice::<ReplayUiProjection>(include_bytes!(
            "../../../../ui/public/replay-view.json"
        ))
        .unwrap();
        let mut projection = source;
        make_live_read_only(&mut projection, Utc::now(), 5, true, true);
        assert_eq!(projection.provenance.data_state, "HYBRID_READ_ONLY");
        assert_eq!(projection.operating_context.connection_state, "CONNECTED");
        assert_eq!(projection.live_control.broker_write_capability, "NONE");
        assert!(projection.live_control.arm_endpoint.is_none());
    }

    #[test]
    fn structured_simulation_state_and_operator_label_share_one_source() {
        let source: ReplayUiProjection =
            serde_json::from_slice(include_bytes!("../../../../ui/public/replay-view.json"))
                .unwrap();
        let mut projection = source;
        apply_simulation_projection_state(&mut projection, true, true);
        assert_eq!(
            projection.availability.simulation,
            "ACTIVE_SIMULATION_EXECUTION"
        );
        assert!(projection.provenance.label.contains("SIM execution active"));
        assert!(!projection.provenance.label.contains("offline"));
    }

    #[test]
    fn projection_writer_skips_identical_content() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("view.json");
        let mut writer = ProjectionWriter::default();
        writer.write_json(&path, &json!({"value": 1})).unwrap();
        let first = fs::read(&path).unwrap();
        writer.write_json(&path, &json!({"value": 1})).unwrap();
        assert_eq!(writer.files_written, 1);
        assert_eq!(writer.unchanged_skipped, 1);
        assert_eq!(fs::read(&path).unwrap(), first);
        writer.write_json(&path, &json!({"value": 2})).unwrap();
        assert_eq!(writer.files_written, 2);
    }

    #[test]
    fn warm_checkpoint_restores_bounded_runtime_and_rejects_corruption() {
        let directory = tempfile::tempdir().unwrap();
        let journal_path = directory.path().join("normalized.t6j");
        drop(JournalWriter::open(&journal_path).unwrap());
        let state_dir = directory.path().join("state");
        let projection_root = directory.path().join("projection");
        let arguments = Arguments {
            normalized_journal: journal_path.clone(),
            state_dir: state_dir.clone(),
            projection_root,
            projection_socket: None,
            primary_symbol: "SPY".to_owned(),
            mover_universe_file: None,
            max_mover_symbols: 1,
            active_model: ModelArgument::Momentum,
            active_horizon_seconds: 300,
            decision_interval_seconds: 5,
            mover_interval_seconds: 30,
            poll_interval_ms: 250,
            publish_interval_ms: 1_000,
            checkpoint_interval_seconds: 60,
            position_pins_file: None,
            research_pins_file: None,
            tastycast_state_dir: None,
            research_trade_ledger_file: None,
            strike_model_evidence_file: None,
            forecast_compatibility_activation: None,
            operator_inbox: None,
            duration_seconds: 0,
        };
        let source = journal_path
            .canonicalize()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let metadata = fs::metadata(&journal_path).unwrap();
        let device = metadata.dev();
        let inode = metadata.ino();
        let symbols = vec!["SPY".to_owned()];
        let mut original =
            SessionEngine::new(&arguments, &symbols, "checkpoint-code-v1".to_owned()).unwrap();
        original.source_records = 42;
        original.derived_sequence = 17;
        original
            .write_warm_checkpoint(&state_dir, &source, device, inode, 16)
            .unwrap();

        let mut restored =
            SessionEngine::new(&arguments, &symbols, "checkpoint-code-v1".to_owned()).unwrap();
        assert_eq!(
            restored
                .restore_warm_checkpoint(&state_dir, &source, device, inode)
                .unwrap(),
            Some(16)
        );
        assert_eq!(restored.source_records, 42);
        assert_eq!(restored.derived_sequence, 17);

        let path = state_dir.join("runtime-checkpoint.bin");
        let mut bytes = fs::read(&path).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 0xff;
        fs::write(&path, bytes).unwrap();
        let mut corrupted =
            SessionEngine::new(&arguments, &symbols, "checkpoint-code-v1".to_owned()).unwrap();
        assert!(
            corrupted
                .restore_warm_checkpoint(&state_dir, &source, device, inode)
                .is_err()
        );
    }

    #[test]
    fn operator_commands_are_run_scoped_fresh_and_sim_only() {
        let directory = tempfile::tempdir().unwrap();
        let journal_path = directory.path().join("normalized.t6j");
        drop(JournalWriter::open(&journal_path).unwrap());
        let inbox = directory.path().join("operator-inbox");
        let arguments = Arguments {
            normalized_journal: journal_path,
            state_dir: directory.path().join("state"),
            projection_root: directory.path().join("projection"),
            projection_socket: None,
            primary_symbol: "SPY".to_owned(),
            mover_universe_file: None,
            max_mover_symbols: 1,
            active_model: ModelArgument::Momentum,
            active_horizon_seconds: 300,
            decision_interval_seconds: 5,
            mover_interval_seconds: 30,
            poll_interval_ms: 250,
            publish_interval_ms: 1_000,
            checkpoint_interval_seconds: 60,
            position_pins_file: None,
            research_pins_file: None,
            tastycast_state_dir: None,
            research_trade_ledger_file: None,
            strike_model_evidence_file: None,
            forecast_compatibility_activation: None,
            operator_inbox: Some(inbox),
            duration_seconds: 0,
        };
        let mut engine = SessionEngine::new(
            &arguments,
            &["SPY".to_owned()],
            "operator-test-code".to_owned(),
        )
        .unwrap();
        let now = Utc::now();
        let command = OperatorCommand {
            schema_version: 1,
            command_id: "pause-1".to_owned(),
            issued_at: now,
            run_id: engine.run_id.clone(),
            command: "PAUSE_NEW_ENTRIES".to_owned(),
            target_id: None,
            reason: "controlled operator test".to_owned(),
        };
        engine.apply_operator_command(&command, now).unwrap();
        assert!(engine.simulation.new_entries_paused);
        let wrong_run = OperatorCommand {
            command_id: "resume-wrong-run".to_owned(),
            run_id: "stale-run".to_owned(),
            command: "RESUME_NEW_ENTRIES".to_owned(),
            ..command
        };
        assert!(engine.apply_operator_command(&wrong_run, now).is_err());
        assert!(engine.simulation.new_entries_paused);
    }

    #[test]
    fn stopped_projection_is_stale_disconnected_and_write_locked() {
        let source = serde_json::from_slice::<ReplayUiProjection>(include_bytes!(
            "../../../../ui/public/replay-view.json"
        ))
        .unwrap();
        let mut projection = source;
        make_live_read_only(&mut projection, Utc::now(), 31_000, false, false);
        assert_eq!(projection.provenance.data_state, "STALE");
        assert_eq!(
            projection.operating_context.connection_state,
            "DISCONNECTED"
        );
        assert_eq!(projection.live_control.broker_write_capability, "NONE");
        assert_eq!(projection.live_control.gateway_state, "UNAVAILABLE");
        assert!(projection.live_control.arm_endpoint.is_none());
    }

    #[test]
    fn live_option_projection_requires_and_preserves_one_shared_scenario_set() {
        let mut surfaces = LiveOptionSurfaces::default();
        surfaces.apply(&test_event(
            "BOUNDED_OPTION_CHAIN_SELECTED",
            json!({
                "underlying":"AMD",
                "contracts":[
                    {"streamer-symbol":".AMD260918C185","underlying-symbol":"AMD","expiration-date":"2026-09-18","days-to-expiration":1,"option-type":"C","strike-price":"185"},
                    {"streamer-symbol":".AMD260918P180","underlying-symbol":"AMD","expiration-date":"2026-09-18","days-to-expiration":1,"option-type":"P","strike-price":"180"}
                ]
            }),
        ));
        for symbol in [".AMD260918C185", ".AMD260918P180"] {
            surfaces.apply(&test_event(
                "MARKET_QUOTE",
                json!({"symbol":symbol,"timestamp_basis":"RECEIVE_TIME_NO_VALID_PROVIDER_TIMESTAMP","fields":{"bidPrice":2.0,"askPrice":2.1}}),
            ));
            surfaces.apply(&test_event(
                "MARKET_GREEKS",
                json!({"symbol":symbol,"timestamp_basis":"RECEIVE_TIME_NO_VALID_PROVIDER_TIMESTAMP","fields":{"volatility":0.35,"delta":if symbol.contains('C') {0.55} else {-0.35},"gamma":0.04,"theta":-0.25,"vega":0.08}}),
            ));
        }
        let mut projection = serde_json::from_slice::<ReplayUiProjection>(include_bytes!(
            "../../../../ui/public/replay-view.json"
        ))
        .unwrap();
        projection.symbol = "AMD".to_owned();
        projection.underlying_price = 184.0;
        projection.decision_timestamp = Utc.with_ymd_and_hms(2026, 9, 16, 15, 0, 0).unwrap();
        projection.prediction_id = Some(PredictionId::derived("live-option-test").to_string());
        projection.snapshot_id = SnapshotId::derived("live-option-test").to_string();
        projection.horizon_minutes = Some(5);
        projection.model_version = Some("TASTYCAST_TEST".to_owned());
        projection.forecast_acceptance = Some(json!({
            "acceptanceId":"forecast-acceptance-test",
            "forecastId":projection.prediction_id,
            "horizonSeconds":300,
            "policyVersion":"TASTYCAST_FORECAST_ACCEPTANCE_V1",
            "disposition":"ACCEPTED_UNCALIBRATED",
            "archetype":"MODERATE_BULLISH",
            "overallScore":0.63,
            "minimumScore":0.60,
            "components":{"directionEdge":0.4,"calibration":0.4,"modelConsensus":0.8,"regimeConfidence":0.8,"dataQuality":1.0},
            "reasonCodes":["ACCEPTED_FOR_SIM_RESEARCH_UNCALIBRATED"]
        }));
        projection.forecast = (0..=5)
            .map(|minute| {
                let minute = f64::from(minute);
                json!({
                    "minute":minute,
                    "price":184.0 + minute * 0.2,
                    "p10":184.0 - minute * 0.3,
                    "p25":184.0 - minute * 0.1,
                    "p50":184.0 + minute * 0.2,
                    "p75":184.0 + minute * 0.4,
                    "p90":184.0 + minute * 0.7
                })
            })
            .collect();

        let options = surfaces
            .project(&projection, ForecastCompatibilityPolicy::shadow_v1(), None)
            .unwrap();
        let contracts = &options.contracts;

        assert_eq!(contracts.contracts.len(), 2);
        assert!(
            options
                .strategy_opportunities
                .iter()
                .all(|item| item.forecast_acceptance_id == "forecast-acceptance-test")
        );
        assert!(
            options
                .spreads
                .spreads
                .iter()
                .all(|item| item.forecast_acceptance_id == "forecast-acceptance-test")
        );
        assert!(
            contracts
                .contracts
                .iter()
                .all(|contract| contract.scenario_set_id == contracts.scenario_set_id)
        );
        assert!(
            contracts
                .contracts
                .iter()
                .all(|contract| contract.authority_level == "SCENARIO_EVALUATED")
        );
        assert!(
            contracts
                .contracts
                .iter()
                .all(|contract| contract.pnl_forecast.len() == 6)
        );
        assert_eq!(options.strategy_opportunities.len(), 2);
        let compatibility = options.forecast_compatibility.as_ref().unwrap();
        assert_eq!(compatibility.observations, 2);
        assert_eq!(
            compatibility.passes + compatibility.shadow_rejections + compatibility.indeterminate,
            compatibility.observations
        );
        assert!(!compatibility.gate_eligible);
        assert_eq!(compatibility.authority, "SHADOW_ONLY_UNCALIBRATED");
        assert!(
            options
                .strategy_opportunities
                .iter()
                .all(|strategy| strategy.forecast_compatibility.is_some())
        );
        assert!(options.strategy_opportunities.iter().all(|strategy| {
            strategy.trade_qualification_input.is_some()
                && strategy.trade_qualification.as_ref().is_some_and(|result| {
                    result.authority == "SHADOW_ONLY_UNVALIDATED"
                        && result.opportunity_id == strategy.opportunity_id
                        && result.checks.len() == 6
                })
        }));
        assert!(
            options
                .strategy_opportunities
                .iter()
                .all(|strategy| strategy.calibrated_probability_profit.is_none())
        );

        projection.forecast_acceptance.as_mut().unwrap()["disposition"] = json!("ABSTAIN");
        let abstained = surfaces
            .project(&projection, ForecastCompatibilityPolicy::shadow_v1(), None)
            .unwrap();
        assert!(abstained.strategy_opportunities.is_empty());
        assert!(abstained.spreads.spreads.is_empty());
        assert_eq!(abstained.contracts.contracts.len(), 2);
    }

    #[test]
    fn research_daily_summaries_separate_trades_by_date() {
        let trades = vec![
            research_trade_for_test("win", 16, Some(40_000_000)),
            research_trade_for_test("loss", 16, Some(-10_000_000)),
            research_trade_for_test("open", 16, None),
            research_trade_for_test("prior-loss", 15, Some(-25_000_000)),
        ];

        let summaries = LiveSimulationRuntime::daily_research_summaries(&trades);

        assert_eq!(summaries.len(), 2);
        assert_eq!(summaries[0].trading_date, "2026-09-16");
        assert_eq!(summaries[0].filled_trades, 3);
        assert_eq!(summaries[0].completed_trades, 2);
        assert_eq!(summaries[0].open_trades, 1);
        assert_eq!(summaries[0].wins, 1);
        assert_eq!(summaries[0].losses, 1);
        assert!((summaries[0].win_rate.unwrap() - 0.5).abs() < f64::EPSILON);
        assert_eq!(summaries[0].realized_pnl_micros, 30_000_000);
        assert_eq!(summaries[0].maximum_drawdown_micros, 10_000_000);
        assert_eq!(summaries[0].total_fees_micros, 6_000_000);
        assert_eq!(summaries[1].trading_date, "2026-09-15");
        assert_eq!(summaries[1].realized_pnl_micros, -25_000_000);
        assert_eq!(summaries[1].maximum_drawdown_micros, 25_000_000);
    }

    #[test]
    fn research_headline_metrics_use_the_durable_merged_trade_population() {
        let trades = vec![
            research_trade_for_test("win", 16, Some(40_000_000)),
            research_trade_for_test("loss", 15, Some(-10_000_000)),
        ];
        let mut runtime = LiveSimulationRuntime::new(SimExecutionPolicy::default()).unwrap();
        runtime.closed_pnls = vec![-999_000_000];
        runtime.selected_orders = 1;

        let projection = runtime
            .research_projection("test-code", "test-run", &trades, None)
            .unwrap();
        let metric = &projection["metrics"][0];

        assert_eq!(metric["completed_trades"], 2);
        assert_eq!(projection["observations"], 2);
        assert_eq!(metric["observations"], 2);
        assert_eq!(metric["wins"], 1);
        assert_eq!(metric["losses"], 1);
        assert_eq!(metric["total_pnl_micros"], 30_000_000);
    }

    #[test]
    fn forecast_quantile_interpolation_is_monotone_and_supports_tail_strata() {
        let point = json!({
            "p10": 90.0,
            "p25": 95.0,
            "p50": 100.0,
            "p75": 105.0,
            "p90": 110.0
        });
        let values = [0.025, 0.10, 0.50, 0.90, 0.975]
            .map(|quantile| interpolated_forecast_price(&point, quantile).unwrap());

        assert!(values.windows(2).all(|pair| pair[0] <= pair[1]));
        assert!(values[0] < 90.0);
        assert!((values[2] - 100.0).abs() < f64::EPSILON);
        assert!(values[4] > 110.0);
    }

    #[test]
    fn actual_history_is_rebased_and_trimmed_to_the_forecast_boundary() {
        let mut projection = serde_json::from_slice::<ReplayUiProjection>(include_bytes!(
            "../../../../ui/public/replay-view.json"
        ))
        .unwrap();
        let projection_decision = Utc.with_ymd_and_hms(2026, 9, 18, 15, 0, 15).unwrap();
        let forecast_decision = Utc.with_ymd_and_hms(2026, 9, 18, 15, 0, 0).unwrap();
        projection.decision_timestamp = projection_decision;
        projection.actual = vec![
            tasty6_replay::UiPricePoint {
                minute: -0.5,
                price: 99.0,
            },
            tasty6_replay::UiPricePoint {
                minute: -0.2,
                price: 101.0,
            },
            tasty6_replay::UiPricePoint {
                minute: 0.0,
                price: 102.0,
            },
        ];

        align_actual_history_to_forecast(&mut projection, forecast_decision, 100.0);

        assert_eq!(projection.actual.len(), 2);
        assert!((projection.actual[0].minute + 0.25).abs() < 1e-9);
        assert!(projection.actual[1].minute.abs() < f64::EPSILON);
        assert!((projection.actual[1].price - 100.0).abs() < f64::EPSILON);
    }

    #[test]
    fn research_trade_archive_accepts_only_unique_completed_trades() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("research-trades.json");
        let mut writer = ProjectionWriter::default();
        let closed = research_trade_for_test("closed", 16, Some(40_000_000));
        writer
            .write_json(
                &path,
                &ResearchTradeArchive {
                    schema_version: RESEARCH_TRADE_ARCHIVE_SCHEMA_VERSION,
                    trades: vec![closed],
                },
            )
            .unwrap();

        let loaded = load_research_trade_archive(&path).unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded["closed"].pnl_micros, Some(40_000_000));

        writer
            .write_json(
                &path,
                &ResearchTradeArchive {
                    schema_version: RESEARCH_TRADE_ARCHIVE_SCHEMA_VERSION,
                    trades: vec![research_trade_for_test("open", 16, None)],
                },
            )
            .unwrap();
        assert!(load_research_trade_archive(&path).is_err());
    }

    fn spread_candidate_for_entry_gate() -> SpreadCandidate {
        SpreadCandidate {
            candidate_id: tasty6_core::CandidateId::derived("entry-gate-candidate"),
            prediction_id: PredictionId::derived("entry-gate-prediction"),
            snapshot_id: SnapshotId::derived("entry-gate-snapshot"),
            kind: SpreadKind::BullCallDebit,
            underlying_symbol: "AMD".to_owned(),
            expiration: "2026-09-18".to_owned(),
            multiplier: 100,
            long_leg: tasty6_options::SpreadLeg {
                symbol: ".AMD260918C185".to_owned(),
                side: LegSide::Long,
                right: OptionRight::Call,
                strike_micros: 185_000_000,
                quantity: 1,
            },
            short_leg: tasty6_options::SpreadLeg {
                symbol: ".AMD260918C190".to_owned(),
                side: LegSide::Short,
                right: OptionRight::Call,
                strike_micros: 190_000_000,
                quantity: 1,
            },
            price_effect: PriceEffect::Debit,
            entry_price_micros: 1_000_000,
            opening_cash_per_share_micros: -1_000_000,
            width_micros: 5_000_000,
            breakeven_micros: 186_000_000,
            max_loss_micros: 102_000_000,
            max_profit_micros: 398_000_000,
            entry_fees_micros: 2_000_000,
            exit_fees_micros: 2_000_000,
            fill_uncertainty_micros: 10_000_000,
            liquidity_score: 80.0,
            generator_version: "test".to_owned(),
            cost_policy_version: "test".to_owned(),
        }
    }

    fn sim_quote_for_entry_gate(
        symbol: &str,
        bid_micros: i64,
        ask_micros: i64,
        at: DateTime<Utc>,
    ) -> SimMarketQuote {
        SimMarketQuote {
            symbol: symbol.to_owned(),
            bid_micros,
            ask_micros,
            bid_size: 10,
            ask_size: 10,
            source_timestamp: at,
            received_at: at,
            authority: "AUTHORITATIVE".to_owned(),
            timestamp_basis: "TEST".to_owned(),
        }
    }

    #[allow(clippy::cast_precision_loss)]
    fn research_trade_for_test(
        id: &str,
        day: u32,
        pnl_micros: Option<i64>,
    ) -> ResearchTradeProjection {
        let opened_at = Utc.with_ymd_and_hms(2026, 9, day, 14, 30, 0).unwrap();
        let closed_at = pnl_micros.map(|_| Utc.with_ymd_and_hms(2026, 9, day, 14, 42, 0).unwrap());
        ResearchTradeProjection {
            trade_id: id.to_owned(),
            trading_date: opened_at.date_naive().to_string(),
            symbol: "AMD".to_owned(),
            structure: "BULL_CALL_DEBIT".to_owned(),
            status: if pnl_micros.is_some() {
                "CLOSED"
            } else {
                "OPEN"
            }
            .to_owned(),
            result: match pnl_micros {
                Some(value) if value > 0 => "WIN",
                Some(0) => "BREAKEVEN",
                Some(_) => "LOSS",
                None => "OPEN",
            }
            .to_owned(),
            quantity: 1,
            opened_at,
            closed_at,
            duration_seconds: closed_at.map(|at| at.signed_duration_since(opened_at).num_seconds()),
            entry_cash_flow_micros: -200_000_000,
            exit_cash_flow_micros: pnl_micros.map(|pnl| 200_000_000 + pnl),
            pnl_micros,
            maximum_loss_micros: 200_000_000,
            return_on_defined_risk: pnl_micros.map(|pnl| pnl as f64 / 200_000_000.0),
            entry_probability_profit: 0.64,
            exit_probability_profit: pnl_micros.map(|_| 0.71),
            exit_trigger: pnl_micros.map(|pnl| {
                if pnl > 0 {
                    "PROFIT_TARGET"
                } else {
                    "STOP_LOSS"
                }
                .to_owned()
            }),
            fees_micros: Some(2_000_000),
            prediction_id: format!("prediction-{id}"),
            candidate_id: format!("candidate-{id}"),
            policy_version: "test-policy-v1".to_owned(),
            legs: vec![
                ResearchTradeLeg {
                    contract_id: format!("{id}-long"),
                    action: "BUY".to_owned(),
                    side: "CALL".to_owned(),
                    strike_micros: 100_000_000,
                    quantity: 1,
                },
                ResearchTradeLeg {
                    contract_id: format!("{id}-short"),
                    action: "SELL".to_owned(),
                    side: "CALL".to_owned(),
                    strike_micros: 105_000_000,
                    quantity: 1,
                },
            ],
        }
    }

    fn test_event(event_type: &str, payload: Value) -> EventEnvelope {
        let at = Utc.with_ymd_and_hms(2026, 9, 16, 15, 0, 0).unwrap();
        let event_id = EventId::derived("session-engine-test");
        EventEnvelope {
            event_id,
            event_type: event_type.to_owned(),
            schema_version: CURRENT_SCHEMA_VERSION,
            session_id: SessionId::derived("session-engine-test"),
            causation_id: None,
            correlation_id: event_id,
            origin: Origin::Derived(DerivedOrigin {
                producer_component: "test".to_owned(),
                producer_sequence: 1,
            }),
            decision_timestamp: at,
            config_hash: ConfigHash("a".repeat(64)),
            code_version: "test".to_owned(),
            payload,
        }
    }
}
