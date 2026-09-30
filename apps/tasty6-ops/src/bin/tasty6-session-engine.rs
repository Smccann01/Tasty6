#![allow(clippy::too_many_lines)]
#![recursion_limit = "256"]

use anyhow::{Context, Result, bail};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use chrono::{DateTime, Duration as ChronoDuration, NaiveDate, Timelike, Utc};
use clap::{ArgAction, Parser, ValueEnum};
use journal::{JournalReader, JournalRecord, JournalWriter};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::env;
use std::fs;
use std::io::{BufWriter, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tasty6_control::{
    ActuatorSetpoints, ControlAuthority, ControlInput, ControlSupervisor, EntryStyle,
    OperatorIntent, StrategyFamily, SupervisorPolicy, VolatilityControlInput,
};
use tasty6_core::{
    ActionSnapshotId, CURRENT_SCHEMA_VERSION, ConfigHash, DerivedOrigin, EventEnvelope, EventId,
    GateDecisionId, MagazineGenerationId, MoverObservationId, OrderState, Origin,
    PredictionDisposition, PredictionId, ScenarioSetId, SessionId, SimulationOrderId, SnapshotId,
    WaveId, hash_config,
};
use tasty6_movers::{DailyMoverTracker, DailyTrackingConfig, MoverConfig, MoverEngine};
use tasty6_ops::projection_transport::{ProjectionSnapshot, SnapshotPublisher};
use tasty6_options::{
    CandidateGenerationResult, CandidateInputAuthority, CompatibilityBarrierEvidence,
    CompatibilityDisposition, CompatibilityGateMode, CompatibilityObjective,
    ContractProjectionInput, ContractUiProjection, DailyBarCache, EconomicCalendar, EvidenceTag,
    ExitPolicy, ForecastCompatibilityActivation, ForecastCompatibilityPolicy,
    ForecastCompatibilitySummary, ForecastFit, GreekExposure, GreekScenario, LegSide,
    MarketMatchSnapshot, MatchArchetype, MatchIvRegime, MatchRun, MatchTrigger, ModelAuthority,
    OptionAnalyticsSnapshot, OptionModelPolicy, OptionQuote, OptionRight, PriceEffect,
    STRATEGY_PLAYBOOK, ScenarioPath, ScenarioSet, ScenarioStep, SensorCache, SensorEvidence,
    SensorHysteresis, SensorInputs, SimLearningOpportunityDecision, SpreadCandidate,
    SpreadEvaluation, SpreadGenerationConfig, SpreadKind, StrategyOpportunityUiView,
    TradeDirection, TradeQualificationInput, TradeQualificationPolicy, apply_barrier_calibration,
    apply_forecast_cycle, assess_forecast_compatibility, compute_daily_trend,
    earnings_inside_window, evaluate_spreads, generate_spreads, index_agreement_score,
    iv_5d_change_to_acceleration_z, load_daily_bar_cache, load_economic_calendar,
    load_sensor_cache, model_option_scenario, observe_sensor, project_contracts_for_ui,
    project_scenario_spreads_for_ui, project_strategy_opportunities, qualify_trade,
    score_shadow_hierarchy, select_strategy, upsert_daily_bar,
};
use tasty6_platform::{
    PerformanceMode, PerformanceMonitor, format_accelerator_status, probe_accelerator_maybe_skipped,
};
use tasty6_positions::{
    ExecutionInstruction, ExitTrigger, IntelWave, LegMark, LegPhase, ManagedPosition,
    ManagerAction, MarkHealth, PositionManager, PositionMark, PositionPolicy, PositionStatus,
    PositionUpdate, ProtectionExitReason, ReturnReference, simulated_position_from_fill,
};
use tasty6_prediction::{
    BaselineModel, BaselinePrediction, PredictionConfig, PriceSample, evaluate_baselines,
};
use tasty6_replay::{
    MarketSnapshot, ReplayUiProjection, ReplayUiProjectionBuilder, SnapshotBuilder,
    UiLossProtection, UiPosition, UiPositionLeg, UiPositionMark,
};
use tasty6_simulation::{
    SimExchange, SimExecutionEvent, SimFillPolicy, SimMarketQuote, reconstruct_execution,
    spread_order_request,
};
use tasty6_tastycast::structure_advice::{advise_structure_v3, v4_structure_notes};
use tasty6_tastycast::v4::frozen_v3_controls;
use tasty6_tastycast::v4_campaign::{V4_CAMPAIGN_STATE_AUTHORITY, V4CampaignState};
use tasty6_tastycast::v4_skill::{
    SKILL_MATRIX_AUTHORITY, SkillHierarchyLevel, SkillMatrixArtifact,
};
use tasty6_tastycast::{
    BarrierSide, ForecastAcceptance, RunDirection, RunState, TastyCastForecast, assess_forecast,
    detect_run,
};
use tasty6_wave::{
    ActionHunterPolicy, ActionScore, ActionSnapshot, ArmBlockReason, ArmResult, ArmedTicket,
    AttackDisposition as WaveAttackDisposition, CachedVeto, ConsiderSnapshot, ContractLegRef,
    DECISION_TRACE_POLICY_VERSION, DecisionBlockerClass, DecisionCandidateTrace,
    DecisionTraceBlocker, DecisionTraceFact, DecisionTraceLane, DecisionTraceReducer,
    DecisionTraceStage, DecisionTraceStageView, DecisionTraceStatus, DecisionTraceView,
    Direction as WaveDirection, DynamicFireState, FAST_WAVE_AUTHORITY, FIRE_POLICY_VERSION,
    FastEntryLatencyMetrics, FastWaveActivation, FireDecision, FireDisposition, FireGatePolicy,
    FlowPersistence, FocusAllocation, FocusPolicy, HOT_TRIGGER_VERSION, HotFeatureSample,
    HotTrigger, HotTriggerAction, HotTriggerEngine, HotTriggerPolicy, LearnerRecommendationAction,
    MAGAZINE_POLICY_VERSION, MagazineFreshnessPolicy, MagazineSnapshot, OiLandscape,
    OiLandscapePolicy, OiStrike, OptionFlowFeatures, RemainingExcursionCurve, StagedCandidate,
    TRADE_MULTI_LEARNER_AUTHORITY, TRADE_MULTI_LEARNER_SCHEMA_VERSION, TRADE_MULTI_LEARNER_VERSION,
    TradeLearnerActivation, TradeLearnerKind, TradeMultiLearnerArtifact, UnderlyingFeatures,
    WAVE_AUTHORITY, WaveActivation, WaveEvaluation, WaveForecast, WaveHealth, WaveManagerInput,
    WaveManagerPolicy, action_snapshot_id, activation_blocks_structure, allocate_focus,
    arm_candidate, build_oi_landscape, decide_fire, manage_wave_position, score_action,
    validate_fast_wave_activation, validate_trade_learner_activation, validate_wave_activation,
};

const BUILTIN_MOVER_UNIVERSE: &str = include_str!("../../../../config/mover-universe.txt");
const PRICE_HISTORY_SECONDS: i64 = 900;
const MAX_RECORDS_PER_PROCESSING_SLICE: u64 = 2_000;
const MAX_PROCESSING_SLICE: Duration = Duration::from_millis(100);
const FAST_SCANNER_WORKERS: usize = 4;
const WARM_CHECKPOINT_MAGIC: &[u8; 8] = b"T6WARM01";
const WARM_CHECKPOINT_SCHEMA_VERSION: u16 = 1;
const MAX_WARM_CHECKPOINT_BYTES: usize = 256 * 1024 * 1024;
const RESEARCH_TRADE_ARCHIVE_SCHEMA_VERSION: u16 = 3;
const RESEARCH_TRADE_ARCHIVE_LIMIT: usize = 50_000;
const MAX_RESEARCH_TRADE_ARCHIVE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_STRIKE_EVIDENCE_REPORT_BYTES: u64 = 8 * 1024 * 1024;
const MAX_COUNTERFACTUAL_CANDIDATES_PER_FORECAST: usize = 2;
const MAX_COUNTERFACTUAL_OPEN_OR_PENDING: usize = 8;
/// The motion laboratory is deliberately much wider than the portfolio simulator. These are
/// independent, one-lot, broker-disabled experiments held only in RAM; they do not consume the
/// portfolio's order, position, or risk budgets.
const MAX_ADMISSION_EXPLORATION_OPEN_OR_PENDING: usize = 128;
const MAX_ADMISSION_EXPLORATION_CANDIDATES_PER_FRAME: usize = 10;
const MAX_ADMISSION_EXPLORATION_PAIRS_PER_FRAME: usize =
    MAX_ADMISSION_EXPLORATION_CANDIDATES_PER_FRAME / 2;
const MIRROR_CHECKPOINT_HORIZONS_SECONDS: [u32; 4] = [15, 30, 60, 180];
const MIRROR_FINAL_HORIZON_SECONDS: u32 = 180;
const MAX_HIERARCHICAL_EXPLORATION_CELLS: usize = 512;
const MAX_ADMISSION_EXPLORATION_SEEN: usize = 50_000;
const MAX_COUNTERFACTUAL_SEEN: usize = 5_000;
const COUNTERFACTUAL_POLICY_VERSION: &str = "TASTY6_COMPATIBILITY_COUNTERFACTUAL_V1";
const COUNTERFACTUAL_AUTHORITY: &str = "RESEARCH_ONLY_NO_EXECUTION_AUTHORITY";
const STRIKE_CAMPAIGN_ID: &str = "TASTYCAST_V3_1_CAMPAIGN_001";
const COUNTERFACTUAL_SAMPLING_POLICY_VERSION: &str = "TASTY6_COUNTERFACTUAL_STRATIFIED_HASH_V2";
const ADMISSION_EXPLORATION_POLICY_VERSION: &str =
    "TASTY6_FAST_HIERARCHICAL_MIRROR_EXPLORATION_V2_RAM_ONLY";
const ADMISSION_EXPLORATION_SAMPLING_POLICY_VERSION: &str =
    "TASTY6_EVIDENCE_WEIGHTED_MULTI_HORIZON_V2";
const FAST_WAVE_RUNTIME_VERSION: &str = "FAST_WAVE_RUNTIME_V4_ONE_SHOT_LOSS_PROTECTION";
const CONTROL_CONFIRMATION_FRAMES: u8 = 5;
const CONTROL_MINIMUM_DWELL_SECONDS: i64 = 120;
const FAST_WAVE_DECISION_HISTORY_LIMIT: usize = 256;
const FAST_BREAKOUT_HARD_OPPOSITION_PROBABILITY: f64 = 0.65;
const FAST_WAVE_PENDING_AUDIT_LIMIT: usize = 4_096;
const FAST_WAVE_TRACE_SYMBOL_LIMIT: usize = 32;
const FAST_MAGAZINE_EVIDENCE_SCHEMA_VERSION: u16 = 1;
const FAST_MAGAZINE_EVIDENCE_CODEC: &str = "ZSTD_JSON_BASE64_V1";

fn cached_breakout_veto_accepts(probability_up: Option<f64>, direction: WaveDirection) -> bool {
    probability_up.is_some_and(|probability_up| match direction {
        WaveDirection::Up => probability_up >= 1.0 - FAST_BREAKOUT_HARD_OPPOSITION_PROBABILITY,
        WaveDirection::Down => probability_up <= FAST_BREAKOUT_HARD_OPPOSITION_PROBABILITY,
        WaveDirection::None => false,
    })
}

const fn arm_block_reason_code(reason: &ArmBlockReason) -> &'static str {
    match reason {
        ArmBlockReason::DirectionMissing => "DIRECTION_MISSING",
        ArmBlockReason::EmptyLegs => "EMPTY_LEGS",
        ArmBlockReason::ConsiderRejected => "CONSIDER_REJECTED",
        ArmBlockReason::CachedVetoClosed => "CACHED_VETO_CLOSED",
        ArmBlockReason::RemainingExcursionInvalid => "REMAINING_EXCURSION_INVALID",
        ArmBlockReason::FutureTimestamp => "FUTURE_TIMESTAMP",
        ArmBlockReason::QuoteStale => "QUOTE_STALE",
        ArmBlockReason::GreeksStale => "GREEKS_STALE",
        ArmBlockReason::ConsiderStale => "CONSIDER_STALE",
    }
}

fn decision_blocker_class(code: &str) -> DecisionBlockerClass {
    if matches!(
        code,
        "SOURCE_STALE"
            | "ENGINE_RECOVERING"
            | "NEW_SIM_ENTRIES_PAUSED"
            | "FLY_BY_WIRE_MANAGE_ONLY"
            | "FAST_AUDIT_QUEUE_OVERFLOW"
    ) {
        DecisionBlockerClass::System
    } else if matches!(
        code,
        "QUOTE_STALE"
            | "GREEKS_STALE"
            | "CONSIDER_STALE"
            | "ENTRY_MARKETABILITY_UNAVAILABLE"
            | "ENTRY_LIMIT_NOT_MARKETABLE"
            | "CONTROL_FILL_PROBABILITY_BELOW_LIMIT"
            | "FUTURE_TIMESTAMP"
            | "TASTYCAST_VETO_STALE"
            | "TASTYCAST_ABSTAIN_OR_DATA_FAIL"
    ) {
        DecisionBlockerClass::Data
    } else if matches!(
        code,
        "NOT_IN_WATCH_LANE" | "NOT_IN_HOT_LANE" | "NOT_IN_ATTACK_LANE"
    ) {
        DecisionBlockerClass::Attention
    } else if matches!(
        code,
        "MAGAZINE_BUILD_IN_FLIGHT"
            | "NO_CANDIDATE_BUILT"
            | "NO_FRESH_ARMED_TICKET"
            | "TICKET_EXPIRED"
            | "EMPTY_LEGS"
            | "DIRECTION_MISSING"
    ) {
        DecisionBlockerClass::Warm
    } else if matches!(
        code,
        "PERSISTENCE_NOT_MET" | "TRIGGER_HOLD" | "NO_ACTIVE_WAVE"
    ) {
        DecisionBlockerClass::Trigger
    } else if matches!(
        code,
        "RISK_CLOSED"
            | "CONSIDER_RECHECK_FAILED"
            | "MAXIMUM_OPEN_POSITIONS_REACHED"
            | "DAILY_ORDER_LIMIT_REACHED"
            | "DAILY_LOSS_LIMIT_REACHED"
            | "SYMBOL_COOLDOWN_ACTIVE"
            | "SYMBOL_ALREADY_PENDING_OR_OPEN"
            | "PORTFOLIO_DEFINED_RISK_LIMIT_REACHED"
            | "CANDIDATE_MAXIMUM_LOSS_ABOVE_LIMIT"
    ) {
        DecisionBlockerClass::Risk
    } else if matches!(
        code,
        "LATE_WAVE_NO_TRADE"
            | "REMAINING_EXCURSION_INSUFFICIENT"
            | "TICKET_TRIGGER_MISMATCH"
            | "WAVE_ALREADY_FIRED"
    ) {
        DecisionBlockerClass::Fire
    } else if matches!(
        code,
        "FINAL_CONSIDER_REJECTED" | "ORDER_REJECTED" | "ORDER_CANCELLED" | "ORDER_EXPIRED"
    ) {
        DecisionBlockerClass::Execution
    } else {
        DecisionBlockerClass::Policy
    }
}

const fn blocker_priority(class: DecisionBlockerClass) -> u8 {
    match class {
        DecisionBlockerClass::System => 0,
        DecisionBlockerClass::Data => 1,
        DecisionBlockerClass::Attention => 2,
        DecisionBlockerClass::Warm => 3,
        DecisionBlockerClass::Policy => 4,
        DecisionBlockerClass::Trigger => 5,
        DecisionBlockerClass::Fire => 6,
        DecisionBlockerClass::Risk => 7,
        DecisionBlockerClass::Execution => 8,
    }
}

fn retry_condition(code: &str) -> Option<String> {
    let condition = match code {
        "SOURCE_STALE" | "ENGINE_RECOVERING" => "WAIT_FOR_LIVE_SOURCE",
        "QUOTE_STALE" => "WAIT_FOR_FRESH_QUOTE",
        "GREEKS_STALE" => "WAIT_FOR_PROVIDER_GREEKS",
        "CONSIDER_STALE" => "WAIT_FOR_WARM_PRECLEAR",
        "ENTRY_MARKETABILITY_UNAVAILABLE" | "ENTRY_LIMIT_NOT_MARKETABLE" | "ORDER_EXPIRED" => {
            "WAIT_FOR_FRESH_MARKETABLE_TICKET"
        }
        "CACHED_VETO_CLOSED" | "TASTYCAST_ABSTAIN_OR_DATA_FAIL" => {
            "WAIT_FOR_HEALTHY_CACHED_ACCEPTANCE"
        }
        "NOT_IN_WATCH_LANE" | "NOT_IN_HOT_LANE" | "NOT_IN_ATTACK_LANE" => "WAIT_FOR_ACTION_SCORE",
        "MAGAZINE_BUILD_IN_FLIGHT" | "NO_CANDIDATE_BUILT" => "WAIT_FOR_WARM_BUILD",
        "NO_FRESH_ARMED_TICKET" | "TICKET_EXPIRED" => "WAIT_FOR_FRESH_ARMED_TICKET",
        "PERSISTENCE_NOT_MET" | "TRIGGER_HOLD" | "NO_ACTIVE_WAVE" => "WAIT_FOR_PERSISTENT_IGNITION",
        "LATE_WAVE_NO_TRADE" => "WAIT_FOR_NEXT_WAVE",
        "REMAINING_EXCURSION_INSUFFICIENT" => "WAIT_FOR_SUFFICIENT_REMAINING_MOVE",
        "SYMBOL_COOLDOWN_ACTIVE" => "WAIT_FOR_SYMBOL_COOLDOWN",
        "SYMBOL_ALREADY_PENDING_OR_OPEN" => "WAIT_FOR_SYMBOL_TO_CLEAR",
        "MAXIMUM_OPEN_POSITIONS_REACHED" => "WAIT_FOR_POSITION_SLOT",
        "DAILY_ORDER_LIMIT_REACHED" | "DAILY_LOSS_LIMIT_REACHED" => "WAIT_FOR_NEXT_SESSION",
        _ => return None,
    };
    Some(condition.to_owned())
}

fn decision_blocker(
    code: impl Into<String>,
    lane: DecisionTraceLane,
    stage: DecisionTraceStage,
    facts: Vec<DecisionTraceFact>,
    source_id: Option<String>,
    policy_version: impl Into<String>,
) -> DecisionTraceBlocker {
    let code = code.into();
    DecisionTraceBlocker {
        class: decision_blocker_class(&code),
        retry_condition: retry_condition(&code),
        code,
        lane,
        stage,
        facts,
        source_id,
        policy_version: policy_version.into(),
    }
}

fn primary_blocker(blockers: &[DecisionTraceBlocker]) -> Option<DecisionTraceBlocker> {
    blockers
        .iter()
        .min_by_key(|blocker| {
            let generic_penalty = u8::from(matches!(
                blocker.code.as_str(),
                "CONSIDER_RECHECK_FAILED"
                    | "RISK_CLOSED"
                    | "FINAL_CONSIDER_REJECTED"
                    | "NO_ELIGIBLE_CANDIDATE"
            ));
            (
                blocker_priority(blocker.class),
                generic_penalty,
                blocker.code.clone(),
            )
        })
        .cloned()
}

fn trace_u64(value: u64) -> f64 {
    f64::from(u32::try_from(value).unwrap_or(u32::MAX))
}

fn trace_i64(value: i64) -> f64 {
    f64::from(i32::try_from(value).unwrap_or(if value < 0 { i32::MIN } else { i32::MAX }))
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum ModelArgument {
    Prior,
    Momentum,
    MeanReversion,
    Logistic,
    ReturnRegression,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum ControlAuthorityArgument {
    Advisory,
    BoundedSim,
}

impl From<ControlAuthorityArgument> for ControlAuthority {
    fn from(value: ControlAuthorityArgument) -> Self {
        match value {
            ControlAuthorityArgument::Advisory => Self::Advisory,
            ControlAuthorityArgument::BoundedSim => Self::BoundedSim,
        }
    }
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum ControlIntentArgument {
    CapitalPreservation,
    Balanced,
    OpportunityCapture,
    Research,
}

impl From<ControlIntentArgument> for OperatorIntent {
    fn from(value: ControlIntentArgument) -> Self {
        match value {
            ControlIntentArgument::CapitalPreservation => Self::CapitalPreservation,
            ControlIntentArgument::Balanced => Self::Balanced,
            ControlIntentArgument::OpportunityCapture => Self::OpportunityCapture,
            ControlIntentArgument::Research => Self::Research,
        }
    }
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
#[allow(clippy::struct_excessive_bools)]
#[command(
    name = "tasty6-session-engine",
    about = "Continuously project a growing read-only Tasty 6 market journal into SIM-only UI views"
)]
struct Arguments {
    /// Growing normalized journal written by `tasty6-recorder`.
    normalized_journal: PathBuf,
    /// Authoritative exchange-local trading date supplied by the session launcher.
    #[arg(long)]
    trading_date: NaiveDate,
    /// Durable derived journals and status for this engine run.
    #[arg(long)]
    state_dir: PathBuf,
    /// Atomic projection destination watched by `tasty6-projection-server`.
    #[arg(long, default_value = "ui/public")]
    projection_root: PathBuf,
    /// Optional bounded latest-state socket consumed by `tasty6-projection-server`.
    #[arg(long)]
    projection_socket: Option<PathBuf>,
    /// Persist browser projection JSON files in addition to publishing the bounded RAM snapshot.
    /// The online session disables this once the in-memory state service is available.
    #[arg(long, default_value_t = true, action = ArgAction::Set)]
    persist_projection_files: bool,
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
    #[arg(long, default_value_t = 50)]
    poll_interval_ms: u64,
    #[arg(long, default_value_t = 1_000)]
    publish_interval_ms: u64,
    /// Compact verified runtime checkpoint cadence. Zero disables warm checkpoints.
    #[arg(long, default_value_t = 180)]
    checkpoint_interval_seconds: u64,
    /// Retain high-frequency mover/prediction/challenger audit journals. Disable for the online
    /// RAM-first session; safety-critical execution, position, operator, and control journals stay.
    #[arg(long, default_value_t = true, action = ArgAction::Set)]
    persist_research_evidence: bool,
    /// Optional shared pin file. Open SIM/LIVE position symbols remain in the focused roster.
    #[arg(long)]
    position_pins_file: Option<PathBuf>,
    /// Optional research-only pin publication. These symbols never enter operating position pins.
    #[arg(long)]
    research_pins_file: Option<PathBuf>,
    /// Optional state directory published by the read-only `TastyCast` sidecar.
    #[arg(long)]
    tastycast_state_dir: Option<PathBuf>,
    /// Optional state directory published by the SIM/research-only Wave Trader sidecar.
    #[arg(long)]
    wave_state_dir: Option<PathBuf>,
    /// Optional governed Wave activation. Without it Wave executes only in the bounded SIM
    /// learning lane and can never reach a broker.
    #[arg(long)]
    wave_activation: Option<PathBuf>,
    /// Separately-qualified activation promoting prebuilt fast entries from SIM learning to the
    /// qualified SIM operating lane. Neither state grants broker-write capability.
    #[arg(long)]
    fast_wave_activation: Option<PathBuf>,
    /// Optional human-reviewed learner policy. Its authority is limited to blocking qualified
    /// harmful structures in SIM and it must not contain same-day evidence.
    #[arg(long)]
    trade_learner_activation: Option<PathBuf>,
    /// Prior-day recommendations used only by the baseline-versus-enhanced SIM comparison lane.
    #[arg(long)]
    trade_learner_shadow: Option<PathBuf>,
    /// Compact cross-session mirror-policy statistics. Written once at clean shutdown; contains
    /// sufficient statistics only, never quotes, orders, or individual outcomes.
    #[arg(long)]
    exploration_policy_file: Option<PathBuf>,
    /// Optional shared, bounded archive of completed SIM trades used for cross-session research.
    #[arg(long)]
    research_trade_ledger_file: Option<PathBuf>,
    /// Optional immutable V3.1 analytical-versus-challenger evidence report. It is displayed as
    /// research evidence only and cannot grant execution or promotion authority.
    #[arg(long)]
    strike_model_evidence_file: Option<PathBuf>,
    /// Optional prior-day V4 skill matrix. Research display only.
    #[arg(long)]
    skill_matrix_file: Option<PathBuf>,
    /// Optional V4 campaign state. Research display only; cannot self-promote.
    #[arg(long)]
    v4_campaign_state_file: Option<PathBuf>,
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
    /// Skip Vulkan/wgpu probe. Default true until the weekday runner has exercised GPU startup.
    #[arg(long, default_value_t = true)]
    skip_gpu_probe: bool,
    /// Compact JSONL of two-clock heart transitions. Observation only; no fire or broker authority.
    #[arg(long)]
    debug_heart: Option<PathBuf>,
    /// Treat each journal event timestamp as "now" so a recorded regular-session tape can
    /// exercise magazine, hot, and SIM without wall-clock staleness. Do not use on a live session.
    #[arg(long, default_value_t = false)]
    debug_event_clock: bool,
    /// Timestamped tastytrade market-metrics + VIX cache written by the recorder.
    #[arg(long, default_value = "data/operations/sensor-cache.json")]
    sensor_cache_file: PathBuf,
    /// Rolling daily OHLC used for pre-open 20/50 SMA and 10-day ATR.
    #[arg(long, default_value = "data/operations/daily-bars.json")]
    daily_bars_file: PathBuf,
    /// FOMC/CPI/jobs calendar. Expired files fail closed to MISSING macro evidence.
    #[arg(long, default_value = "config/economic-calendar.json")]
    economic_calendar_file: PathBuf,
    /// Fly-by-wire authority. Bounded SIM may choose reviewed profiles but can never write to a
    /// broker or weaken the immutable execution/risk envelope.
    #[arg(long, value_enum, default_value_t = ControlAuthorityArgument::BoundedSim)]
    control_authority: ControlAuthorityArgument,
    /// High-level operator objective consumed by the supervisory controller.
    #[arg(long, value_enum, default_value_t = ControlIntentArgument::Balanced)]
    control_intent: ControlIntentArgument,
    /// Latest read-only volatility report. Missing evidence disables volatility-specific modes.
    #[arg(long, default_value = "data/operations/volatility-report.json")]
    volatility_report_file: PathBuf,
}

const LIVE_OPTION_HISTORY_LIMIT: usize = 512;
const LIVE_OPTION_HISTORY_FLOOR_SECONDS: i64 = 30;
const LIVE_OPTION_SLIPPAGE_PER_SHARE: f64 = 0.01;
const LIVE_OPTION_ENTRY_FEE_MICROS: i64 = 1_000_000;
const LIVE_OPTION_EXIT_FEE_MICROS: i64 = 1_000_000;
const SIM_POSITION_HISTORY_LIMIT: usize = 72;

fn utc_trading_date() -> NaiveDate {
    Utc::now().date_naive()
}
const SIM_POSITION_MARK_BUCKET_SECONDS: i64 = 5;
const SIM_ENTRY_COMMISSION_MICROS_PER_CONTRACT: i64 = 650_000;
const SIM_ENTRY_FIXED_ORDER_FEE_MICROS: i64 = 100_000;
const SIM_SLIPPAGE_MICROS_PER_LEG: i64 = 5_000;
const MAX_EXACT_MONEY_MICROS: u64 = 9_007_199_254_740_992;
const LIVE_TAIL_THRESHOLD_SECONDS: i64 = 5;
const RECOVERY_PREDICTION_WARMUP_SECONDS: i64 = 60;
const UI_RECOVERY_MOVER_WINDOW_SECONDS: i64 = 600;

const OPERATING_POLICY_BUNDLE_VERSION: &str =
    "TASTY6_OPERATING_POLICY_BUNDLE_V5_ONE_SHOT_LOSS_PROTECTION";
const SIM_EXECUTION_POLICY_VERSION: &str = "TASTY6_SIM_FAST_DIRECTIONAL_POLICY_V6_SESSION_UNCAPPED";
const SIM_MAXIMUM_DAILY_SELECTED_ORDERS: u64 = 10_000;
const POSITION_POLICY_VERSION: &str = "TASTY6_POSITION_POLICY_LOSS_PROTECTION_V3";
const FORECAST_TRADE_POLICY_VERSION: &str =
    "TASTY6_FORECAST_TRADE_POLICY_V4_ONE_SHOT_LOSS_PROTECTION";
const FORECAST_HOLD_FLOOR_SECONDS: i64 = 180;
const FORECAST_HOLD_CEILING_SECONDS: i64 = 900;
const FORECAST_INVALIDATION_MARKS: u8 = 2;
const FORECAST_INVALIDATION_GRACE_SECONDS: i64 = 90;
const FORECAST_PROFIT_TARGET_RETURN_ON_RISK: f64 = 0.30;
const FORECAST_STOP_LOSS_RETURN_ON_RISK: f64 = -0.20;
const FORECAST_ABSOLUTE_STOP_LOSS_RETURN_ON_RISK: f64 = -0.40;
const LOSS_PROTECTION_WATCH_RETURN_ON_RISK: f64 = -0.06;
const LOSS_PROTECTION_TRIGGER_RETURN_ON_RISK: f64 = -0.10;
const LOSS_PROTECTION_RELEASE_RETURN_ON_RISK: f64 = -0.06;
const LOSS_PROTECTION_CONFIRM_MARKS: u8 = 2;
const LOSS_PROTECTION_MAX_REVERSALS: u8 = 1;
const LOSS_PROTECTION_RECOVERY_TARGET_RETURN_ON_ROOT_RISK: f64 = 0.02;
const LOSS_PROTECTION_POLICY_VERSION: &str = "TASTY6_ONE_SHOT_LOSS_PROTECTION_V1";
const LIVE_EXIT_POLICY_VERSION: &str = "target30_stop20_entry_ref_abs40_confirm2_v2";
const RANKING_WEIGHT_EXPECTED_VALUE: f64 = 0.45;
const RANKING_WEIGHT_DIRECTIONAL_EDGE: f64 = 0.20;
const RANKING_WEIGHT_RETURN_ON_RISK: f64 = 0.25;
const RANKING_WEIGHT_LIQUIDITY: f64 = 0.10;
const SIM_OVERLAY_AUTHORITY: &str = "SESSION_SCOPED_SIM_OVERLAY_V1";
const SIM_TEACHER_VERSION: &str = "TASTY6_SIM_TEACHER_V1";
const OPTION_AUTHORITY_POLICY_VERSION: &str = "TASTY6_OPTION_AUTHORITY_STRICT_V1";
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct SimExecutionPolicy {
    policy_version: String,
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
    #[serde(default = "default_entry_stop_headroom_return_on_risk")]
    minimum_entry_stop_headroom_return_on_risk: f64,
}

const fn default_entry_stop_headroom_return_on_risk() -> f64 {
    0.05
}

impl Default for SimExecutionPolicy {
    fn default() -> Self {
        Self {
            policy_version: SIM_EXECUTION_POLICY_VERSION.to_owned(),
            minimum_expected_pnl_micros: 0.0,
            minimum_return_on_risk: 0.05,
            minimum_liquidity_score: 40.0,
            maximum_fill_uncertainty_bps: 1_500,
            maximum_candidate_loss_micros: 500_000_000,
            maximum_total_defined_risk_micros: 10_000_000_000,
            maximum_open_positions: 20,
            maximum_daily_selected_orders: SIM_MAXIMUM_DAILY_SELECTED_ORDERS,
            maximum_daily_loss_micros: 10_000_000_000,
            symbol_cooldown_seconds: 900,
            minimum_entry_stop_headroom_return_on_risk: default_entry_stop_headroom_return_on_risk(
            ),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct ForecastTradePolicy {
    policy_version: String,
    profit_target_return_on_risk: f64,
    stop_loss_return_on_risk: f64,
    hold_floor_seconds: i64,
    hold_ceiling_seconds: i64,
    invalidation_marks: u8,
    #[serde(default = "default_forecast_invalidation_grace_seconds")]
    invalidation_grace_seconds: i64,
    ranking_expected_value: f64,
    ranking_directional_edge: f64,
    ranking_return_on_risk: f64,
    ranking_liquidity: f64,
}

const fn default_forecast_invalidation_grace_seconds() -> i64 {
    FORECAST_INVALIDATION_GRACE_SECONDS
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SimTeacherLesson {
    lesson_id: String,
    issued_at: DateTime<Utc>,
    issuer: String,
    reason: String,
    active: bool,
    kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    symbol: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    structure: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    prefer_credit: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    min_target_edge: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    seek_weight: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    until: Option<DateTime<Utc>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SimTeacherState {
    version: String,
    lessons: Vec<SimTeacherLesson>,
}

impl Default for SimTeacherState {
    fn default() -> Self {
        Self {
            version: SIM_TEACHER_VERSION.to_owned(),
            lessons: Vec::new(),
        }
    }
}

impl SimTeacherState {
    fn avoids_symbol(&self, symbol: &str, now: DateTime<Utc>) -> bool {
        self.lessons.iter().any(|lesson| {
            teacher_lesson_live(lesson, now)
                && lesson.kind == "AVOID_SYMBOL"
                && lesson.symbol.as_deref() == Some(symbol)
        })
    }

    fn avoids_structure(&self, symbol: &str, kind: SpreadKind, now: DateTime<Utc>) -> bool {
        self.lessons.iter().any(|lesson| {
            teacher_lesson_live(lesson, now)
                && lesson.kind == "AVOID_STRUCTURE"
                && structure_token_matches(lesson.structure.as_deref(), kind)
                && lesson.symbol.as_deref().is_none_or(|bound| bound == symbol)
        })
    }

    fn prefer_credit(&self, now: DateTime<Utc>) -> bool {
        self.lessons.iter().any(|lesson| {
            teacher_lesson_live(lesson, now)
                && lesson.kind == "PREFER_CREDIT"
                && lesson.prefer_credit == Some(true)
        })
    }

    fn min_target_edge(&self, now: DateTime<Utc>) -> Option<f64> {
        self.lessons
            .iter()
            .filter(|lesson| teacher_lesson_live(lesson, now) && lesson.kind == "MIN_TARGET_EDGE")
            .filter_map(|lesson| lesson.min_target_edge)
            .max_by(f64::total_cmp)
    }

    fn preferred_structures(&self, symbol: &str, now: DateTime<Utc>) -> Vec<&str> {
        self.lessons
            .iter()
            .filter(|lesson| {
                teacher_lesson_live(lesson, now)
                    && lesson.kind == "PREFER_STRUCTURE"
                    && lesson.symbol.as_deref().is_none_or(|bound| bound == symbol)
            })
            .filter_map(|lesson| lesson.structure.as_deref())
            .collect()
    }

    fn prefers_kind(&self, symbol: &str, kind: SpreadKind, now: DateTime<Utc>) -> bool {
        self.preferred_structures(symbol, now)
            .iter()
            .any(|token| structure_token_matches(Some(token), kind))
    }

    fn seek_bonus(&self, symbol: &str, item: &SpreadEvaluation, now: DateTime<Utc>) -> f64 {
        self.lessons
            .iter()
            .filter(|lesson| teacher_lesson_live(lesson, now))
            .filter_map(|lesson| {
                let weight = lesson.seek_weight.unwrap_or(match lesson.kind.as_str() {
                    "SEEK_STRUCTURE" => 0.5,
                    "SEEK_SYMBOL" => 0.3,
                    _ => 0.0,
                });
                match lesson.kind.as_str() {
                    "SEEK_STRUCTURE"
                        if structure_token_matches(
                            lesson.structure.as_deref(),
                            item.candidate.kind,
                        ) && lesson.symbol.as_deref().is_none_or(|bound| bound == symbol) =>
                    {
                        Some(weight.clamp(0.1, 1.0))
                    }
                    "SEEK_SYMBOL" if lesson.symbol.as_deref() == Some(symbol) => {
                        Some(weight.clamp(0.1, 1.0))
                    }
                    _ => None,
                }
            })
            .max_by(f64::total_cmp)
            .unwrap_or(0.0)
    }
}

fn teacher_lesson_live(lesson: &SimTeacherLesson, now: DateTime<Utc>) -> bool {
    lesson.active && lesson.until.is_none_or(|until| until > now)
}

const fn credit_structure(kind: SpreadKind) -> bool {
    kind.is_credit()
}

const fn control_strategy_family(kind: SpreadKind) -> StrategyFamily {
    match kind {
        SpreadKind::BullCallDebit | SpreadKind::BearPutDebit => StrategyFamily::DirectionalDebit,
        SpreadKind::BullPutCredit | SpreadKind::BearCallCredit => StrategyFamily::DirectionalCredit,
        SpreadKind::CallCalendarDebit | SpreadKind::PutCalendarDebit => StrategyFamily::Calendar,
        SpreadKind::IronCondor | SpreadKind::IronButterfly => StrategyFamily::DefinedRiskVariance,
        SpreadKind::CallButterfly | SpreadKind::PutButterfly => StrategyFamily::LongConvexity,
    }
}

#[allow(clippy::cast_precision_loss)]
fn estimated_fill_probability(candidate: &SpreadCandidate) -> f64 {
    if candidate.max_loss_micros <= 0 {
        return 0.0;
    }
    let uncertainty_fraction =
        candidate.fill_uncertainty_micros as f64 / candidate.max_loss_micros as f64;
    let uncertainty_quality = (1.0 - uncertainty_fraction.clamp(0.0, 1.0)).sqrt();
    let liquidity_quality = (candidate.liquidity_score / 100.0).clamp(0.0, 1.0);
    (0.65 * liquidity_quality + 0.35 * uncertainty_quality).clamp(0.0, 1.0)
}

fn live_enabled_spread_kinds() -> Vec<SpreadKind> {
    vec![
        SpreadKind::BullCallDebit,
        SpreadKind::BullPutCredit,
        SpreadKind::BearPutDebit,
        SpreadKind::BearCallCredit,
        SpreadKind::CallCalendarDebit,
        SpreadKind::PutCalendarDebit,
        SpreadKind::IronCondor,
        SpreadKind::IronButterfly,
        SpreadKind::CallButterfly,
        SpreadKind::PutButterfly,
    ]
}

impl Default for ForecastTradePolicy {
    fn default() -> Self {
        Self {
            policy_version: FORECAST_TRADE_POLICY_VERSION.to_owned(),
            profit_target_return_on_risk: FORECAST_PROFIT_TARGET_RETURN_ON_RISK,
            stop_loss_return_on_risk: FORECAST_STOP_LOSS_RETURN_ON_RISK,
            hold_floor_seconds: FORECAST_HOLD_FLOOR_SECONDS,
            hold_ceiling_seconds: FORECAST_HOLD_CEILING_SECONDS,
            invalidation_marks: FORECAST_INVALIDATION_MARKS,
            invalidation_grace_seconds: FORECAST_INVALIDATION_GRACE_SECONDS,
            ranking_expected_value: RANKING_WEIGHT_EXPECTED_VALUE,
            ranking_directional_edge: RANKING_WEIGHT_DIRECTIONAL_EDGE,
            ranking_return_on_risk: RANKING_WEIGHT_RETURN_ON_RISK,
            ranking_liquidity: RANKING_WEIGHT_LIQUIDITY,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    payload: Option<Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SimOperatorOverlay {
    applied_at: DateTime<Utc>,
    command_id: String,
    reason: String,
    fields: Value,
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
    #[serde(default)]
    summaries: VecDeque<LiveTimedFields>,
}

struct LiveOptionProjection {
    contracts: ContractUiProjection,
    spreads: tasty6_options::SpreadUiProjection,
    strategy_opportunities: Vec<tasty6_options::StrategyOpportunityUiView>,
    simulation_spread_evaluations: Vec<SpreadEvaluation>,
    fast_spread_evaluations: Vec<SpreadEvaluation>,
    counterfactual_spread_evaluations: Vec<CounterfactualCandidate>,
    forecast_compatibility: Option<ForecastCompatibilitySummary>,
    timings: OptionPassTimings,
}

#[derive(Clone, Debug)]
struct CounterfactualCandidate {
    compatibility_id: String,
    candidate: SpreadCandidate,
    sampling: CounterfactualSamplingMetadata,
    lane: CounterfactualLane,
    entry_evidence: CounterfactualEntryEvidence,
    mirror: Option<MirrorPairMetadata>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum MirrorPairRole {
    Primary,
    Mirror,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MirrorPairMetadata {
    pair_id: String,
    role: MirrorPairRole,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum CounterfactualLane {
    #[default]
    Compatibility,
    AdmissionExploration,
}

impl CounterfactualLane {
    const fn label(self) -> &'static str {
        match self {
            Self::Compatibility => "COMPATIBILITY",
            Self::AdmissionExploration => "ADMISSION_EXPLORATION",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CounterfactualEntryEvidence {
    modeled_expected_pnl_micros: f64,
    stressed_expected_pnl_micros: Option<f64>,
    expected_return_on_risk: f64,
    liquidity_score: f64,
    fill_uncertainty_micros: i64,
    horizon_seconds: u32,
    regime: String,
    #[serde(default)]
    profile: String,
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

fn counterfactual_regime(projection: &ReplayUiProjection) -> String {
    projection
        .tastycast
        .as_ref()
        .and_then(|forecast| forecast.get("regime"))
        .and_then(Value::as_str)
        .unwrap_or("UNKNOWN")
        .to_owned()
}

#[allow(clippy::cast_precision_loss)]
fn counterfactual_entry_evidence(
    evaluation: &SpreadEvaluation,
    opportunity: Option<&StrategyOpportunityUiView>,
    horizon_seconds: u32,
    regime: &str,
) -> CounterfactualEntryEvidence {
    CounterfactualEntryEvidence {
        modeled_expected_pnl_micros: evaluation.expected_pnl_micros,
        stressed_expected_pnl_micros: opportunity
            .and_then(|item| item.trade_qualification.as_ref())
            .and_then(|qualification| dollars_to_micros(qualification.stressed_expected_pnl).ok())
            .map(|value| value as f64),
        expected_return_on_risk: evaluation.expected_return_on_risk,
        liquidity_score: opportunity.map_or(0.0, |item| item.liquidity_score),
        fill_uncertainty_micros: opportunity
            .and_then(|item| dollars_to_micros(item.fill_uncertainty).ok())
            .unwrap_or(i64::MAX),
        horizon_seconds,
        regime: regime.to_owned(),
        profile: exploration_profile(&evaluation.candidate),
    }
}

fn exploration_profile(candidate: &SpreadCandidate) -> String {
    let width_dollars = candidate.width_micros.div_euclid(1_000_000).max(0);
    let liquidity_band = (candidate.liquidity_score / 10.0).floor().clamp(0.0, 10.0);
    format!(
        "{}|{}|WIDTH_{width_dollars}|LIQ_{liquidity_band:.0}",
        candidate.kind.as_label(),
        match candidate.price_effect {
            PriceEffect::Debit => "DEBIT",
            PriceEffect::Credit => "CREDIT",
        }
    )
}

fn exploration_cell_key(symbol: &str, regime: &str, profile: &str, structure: &str) -> String {
    let profile = if profile.is_empty() {
        structure
    } else {
        profile
    };
    format!("{symbol}|{regime}|{profile}")
}

const fn vertical_mirror_kind(kind: SpreadKind) -> Option<SpreadKind> {
    match kind {
        SpreadKind::BullCallDebit => Some(SpreadKind::BearCallCredit),
        SpreadKind::BearCallCredit => Some(SpreadKind::BullCallDebit),
        SpreadKind::BearPutDebit => Some(SpreadKind::BullPutCredit),
        SpreadKind::BullPutCredit => Some(SpreadKind::BearPutDebit),
        SpreadKind::CallCalendarDebit
        | SpreadKind::PutCalendarDebit
        | SpreadKind::IronCondor
        | SpreadKind::IronButterfly
        | SpreadKind::CallButterfly
        | SpreadKind::PutButterfly => None,
    }
}

/// Builds the executable inverse of a vertical from the same contracts and quote snapshot.
/// The inverse is independently priced at the natural side; it is not a fabricated negation of
/// the primary arm's P&L. Wide markets can therefore make both arms unattractive or losing.
fn build_vertical_mirror_candidate(
    primary: &SpreadCandidate,
    quotes: &BTreeMap<String, SimMarketQuote>,
) -> Option<SpreadCandidate> {
    let kind = vertical_mirror_kind(primary.kind)?;
    if primary.legs.len() != 2 || !primary.kind.is_vertical() {
        return None;
    }
    let legs = primary
        .legs
        .iter()
        .map(|leg| tasty6_options::SpreadLeg {
            symbol: leg.symbol.clone(),
            side: match leg.side {
                LegSide::Long => LegSide::Short,
                LegSide::Short => LegSide::Long,
            },
            right: leg.right,
            strike_micros: leg.strike_micros,
            quantity: leg.quantity,
        })
        .collect::<Vec<_>>();
    let signed_natural_entry = legs.iter().try_fold(0_i64, |total, leg| {
        let quote = quotes.get(&leg.symbol)?;
        let unit = match leg.side {
            LegSide::Long => quote.ask_micros,
            LegSide::Short => quote.bid_micros.checked_neg()?,
        };
        total.checked_add(unit.checked_mul(i64::from(leg.quantity))?)
    })?;
    if signed_natural_entry == 0 {
        return None;
    }
    let price_effect = if signed_natural_entry > 0 {
        PriceEffect::Debit
    } else {
        PriceEffect::Credit
    };
    if (price_effect == PriceEffect::Credit) != kind.is_credit() {
        return None;
    }
    let entry_price_micros = signed_natural_entry.checked_abs()?;
    if entry_price_micros >= primary.width_micros {
        return None;
    }
    let total_fees = primary
        .entry_fees_micros
        .checked_add(primary.exit_fees_micros)?;
    let multiplier = i64::from(primary.multiplier);
    let debit_risk = entry_price_micros.checked_mul(multiplier)?;
    let credit_risk = primary
        .width_micros
        .checked_sub(entry_price_micros)?
        .checked_mul(multiplier)?;
    let (max_loss_micros, max_profit_micros) = match price_effect {
        PriceEffect::Debit => (
            debit_risk.checked_add(total_fees)?,
            credit_risk.checked_sub(total_fees)?,
        ),
        PriceEffect::Credit => (
            credit_risk.checked_add(total_fees)?,
            debit_risk.checked_sub(total_fees)?,
        ),
    };
    if max_loss_micros <= 0 || max_profit_micros <= 0 {
        return None;
    }
    let lower_strike = legs.iter().map(|leg| leg.strike_micros).min()?;
    let higher_strike = legs.iter().map(|leg| leg.strike_micros).max()?;
    let breakeven_micros = match kind {
        SpreadKind::BullCallDebit | SpreadKind::BearCallCredit => {
            lower_strike.checked_add(entry_price_micros)?
        }
        SpreadKind::BearPutDebit | SpreadKind::BullPutCredit => {
            higher_strike.checked_sub(entry_price_micros)?
        }
        _ => return None,
    };
    let candidate_id = tasty6_core::CandidateId::derived(&format!(
        "paired-mirror-v1/{}/{kind:?}/{entry_price_micros}",
        primary.candidate_id
    ));
    Some(SpreadCandidate {
        candidate_id,
        prediction_id: primary.prediction_id,
        snapshot_id: primary.snapshot_id,
        kind,
        underlying_symbol: primary.underlying_symbol.clone(),
        expiration: primary.expiration.clone(),
        multiplier: primary.multiplier,
        legs,
        price_effect,
        entry_price_micros,
        opening_cash_per_share_micros: match price_effect {
            PriceEffect::Debit => -entry_price_micros,
            PriceEffect::Credit => entry_price_micros,
        },
        width_micros: primary.width_micros,
        breakeven_micros,
        max_loss_micros,
        max_profit_micros,
        entry_fees_micros: primary.entry_fees_micros,
        exit_fees_micros: primary.exit_fees_micros,
        fill_uncertainty_micros: primary.fill_uncertainty_micros,
        liquidity_score: primary.liquidity_score,
        generator_version: format!("{}/paired-mirror-v1", primary.generator_version),
        cost_policy_version: primary.cost_policy_version.clone(),
    })
}

/// Builds broker-disabled, paired vertical experiments for a moving option root. Every primary
/// arm is accompanied by the exact reversed-leg mirror from the same quotes. Both arms are judged
/// after the same fixed horizon, so direction can be separated from execution friction.
#[allow(clippy::cast_precision_loss)]
fn select_motion_exploration_candidates(
    evidence: &SimulationEvidence,
    generation_id: MagazineGenerationId,
    learner: &OnlineExplorationLearner,
    quotes: &BTreeMap<String, SimMarketQuote>,
) -> Vec<CounterfactualCandidate> {
    let eligible_count = evidence.fast_evaluations.len();
    let mut pairs = evidence
        .fast_evaluations
        .iter()
        .filter(|evaluation| {
            matches!(
                evaluation.candidate.kind,
                SpreadKind::BullCallDebit | SpreadKind::BearPutDebit
            )
        })
        .filter_map(|evaluation| {
            build_vertical_mirror_candidate(&evaluation.candidate, quotes)
                .map(|mirror| (evaluation, mirror))
        })
        .collect::<Vec<_>>();
    pairs.sort_by(|(left, left_mirror), (right, right_mirror)| {
        let score = |evaluation: &SpreadEvaluation, mirror: &SpreadCandidate| {
            learner.pair_selection_score(
                &evidence.symbol,
                &evidence.regime,
                &exploration_profile(&evaluation.candidate),
                &exploration_profile(mirror),
            )
        };
        score(right, right_mirror)
            .total_cmp(&score(left, left_mirror))
            .then_with(|| {
                right
                    .candidate
                    .liquidity_score
                    .total_cmp(&left.candidate.liquidity_score)
            })
            .then_with(|| {
                left.candidate
                    .candidate_id
                    .cmp(&right.candidate.candidate_id)
            })
    });

    let pair_count = pairs.len().min(MAX_ADMISSION_EXPLORATION_PAIRS_PER_FRAME);
    let mut selected = Vec::with_capacity(pair_count.saturating_mul(2));
    for (evaluation, mirror_candidate) in pairs.into_iter().take(pair_count) {
        let pair_id = format!(
            "motion-pair/{generation_id}/{}/{}",
            evidence.symbol, evaluation.candidate.candidate_id
        );
        for (role, candidate, modeled_pnl, expected_return) in [
            (
                MirrorPairRole::Primary,
                evaluation.candidate.clone(),
                evaluation.expected_pnl_micros,
                evaluation.expected_return_on_risk,
            ),
            (MirrorPairRole::Mirror, mirror_candidate, 0.0, 0.0),
        ] {
            let role_label = match role {
                MirrorPairRole::Primary => "PRIMARY",
                MirrorPairRole::Mirror => "MIRROR",
            };
            let experiment_id = format!("{pair_id}/{role_label}");
            let sampling_hash = hex::encode(Sha256::digest(experiment_id.as_bytes()));
            let profile = exploration_profile(&candidate);
            selected.push(CounterfactualCandidate {
                compatibility_id: experiment_id,
                sampling: CounterfactualSamplingMetadata {
                    campaign_id: "ONLINE_PAIRED_MIRROR_LAB".to_owned(),
                    eligible_rejected_count: 0,
                    eligible_stratum_count: u64::try_from(eligible_count).unwrap_or(u64::MAX),
                    sampled_count: u64::try_from(pair_count.saturating_mul(2)).unwrap_or(u64::MAX),
                    inclusion_probability: if eligible_count == 0 {
                        0.0
                    } else {
                        (pair_count.saturating_mul(2)) as f64 / eligible_count as f64
                    },
                    sampling_policy_version: ADMISSION_EXPLORATION_SAMPLING_POLICY_VERSION
                        .to_owned(),
                    sampling_hash,
                    structure_family: candidate.kind.as_label().to_owned(),
                    barrier_distance_bucket: "MOTION_FRAME".to_owned(),
                    objective: "PAIRED_FIXED_HORIZON_AFTER_COST".to_owned(),
                },
                lane: CounterfactualLane::AdmissionExploration,
                entry_evidence: CounterfactualEntryEvidence {
                    modeled_expected_pnl_micros: modeled_pnl,
                    stressed_expected_pnl_micros: None,
                    expected_return_on_risk: expected_return,
                    liquidity_score: candidate.liquidity_score,
                    fill_uncertainty_micros: candidate.fill_uncertainty_micros,
                    horizon_seconds: evidence.horizon_seconds.clamp(30, 300),
                    regime: evidence.regime.clone(),
                    profile,
                },
                candidate,
                mirror: Some(MirrorPairMetadata {
                    pair_id: pair_id.clone(),
                    role,
                }),
            });
        }
    }
    debug_assert!(selected.len() <= MAX_ADMISSION_EXPLORATION_CANDIDATES_PER_FRAME);
    selected
}

#[derive(Clone)]
struct SimulationEvidence {
    symbol: String,
    probability_up: Option<f64>,
    evaluations: Vec<SpreadEvaluation>,
    fast_evaluations: Vec<SpreadEvaluation>,
    counterfactuals: Vec<CounterfactualCandidate>,
    forecast_accepted: bool,
    advised_kinds: Vec<SpreadKind>,
    horizon_seconds: u32,
    run_state: RunDirection,
    forecast_observed_at: DateTime<Utc>,
    predicted_move_bps: f64,
    regime: String,
}

#[derive(Clone)]
struct FastMagazineEntry {
    ticket: ArmedTicket,
    evaluation: SpreadEvaluation,
    probability_up: Option<f64>,
    horizon_seconds: u32,
    veto: CachedVeto,
}

struct FastWarmInput {
    generation_id: MagazineGenerationId,
    projections: Vec<ReplayUiProjection>,
    simulation: LiveSimulationRuntime,
    option_surfaces: LiveOptionSurfaces,
    compatibility_policy: ForecastCompatibilityPolicy,
    compatibility_activation: Option<ForecastCompatibilityActivation>,
    forecast_trade_policy: ForecastTradePolicy,
    wave_activation: Option<WaveActivation>,
    runtime_config_hash: ConfigHash,
    consider_policy_version: String,
    built_at: DateTime<Utc>,
}

#[derive(Clone)]
struct FastWarmProjection {
    projection: ReplayUiProjection,
    timings: OptionPassTimings,
}

struct FastWarmJob {
    symbols: BTreeSet<String>,
    handle: std::thread::JoinHandle<Result<FastWarmOutput>>,
}

struct FastWarmOutput {
    magazine: MagazineSnapshot,
    entries: BTreeMap<String, FastMagazineEntry>,
    protection_entries: BTreeMap<String, FastMagazineEntry>,
    evidence: Vec<SimulationEvidence>,
    projections: BTreeMap<String, FastWarmProjection>,
    oi_landscapes: BTreeMap<String, OiLandscape>,
}

#[derive(Clone, Copy, Debug, Default)]
struct ForecastSensorState {
    probability_up: Option<f64>,
    quality_low: bool,
}

#[derive(Clone, Debug, Default)]
struct FastFlowBucket {
    bucket: i64,
    underlying_volume: f64,
    option_volume: f64,
    option_trades: u64,
    delta_flow: f64,
    iv_sum: f64,
    iv_count: u64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct FastRuntimeDecision {
    trigger: HotTrigger,
    fire: Option<FireDecision>,
    runtime_disposition: String,
    runtime_reasons: Vec<String>,
    submitted: bool,
    raw_crossing_to_qualified_ms: u64,
    ingest_to_decision_ms: u64,
    hot_evaluation_micros: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct CompressedFastMagazineEvidence {
    schema_version: u16,
    codec: String,
    generation_id: MagazineGenerationId,
    built_at: DateTime<Utc>,
    published_at: DateTime<Utc>,
    armed_count: usize,
    staged_count: usize,
    blocked_count: usize,
    policy_version: String,
    authority: String,
    uncompressed_bytes: u64,
    compressed_bytes: u64,
    uncompressed_sha256: String,
    payload_base64: String,
}

fn compress_fast_magazine_evidence(
    magazine: &MagazineSnapshot,
) -> Result<CompressedFastMagazineEvidence> {
    let bytes = serde_json::to_vec(magazine)?;
    let compressed = zstd::bulk::compress(&bytes, 3)?;
    Ok(CompressedFastMagazineEvidence {
        schema_version: FAST_MAGAZINE_EVIDENCE_SCHEMA_VERSION,
        codec: FAST_MAGAZINE_EVIDENCE_CODEC.to_owned(),
        generation_id: magazine.generation_id,
        built_at: magazine.built_at,
        published_at: magazine.published_at,
        armed_count: magazine.tickets.len(),
        staged_count: magazine.staged.len(),
        blocked_count: magazine.blocked.len(),
        policy_version: magazine.policy_version.clone(),
        authority: magazine.authority.clone(),
        uncompressed_bytes: u64::try_from(bytes.len()).unwrap_or(u64::MAX),
        compressed_bytes: u64::try_from(compressed.len()).unwrap_or(u64::MAX),
        uncompressed_sha256: hex::encode(Sha256::digest(&bytes)),
        payload_base64: STANDARD.encode(compressed),
    })
}

#[cfg(test)]
fn decompress_fast_magazine_evidence(
    evidence: &CompressedFastMagazineEvidence,
) -> Result<MagazineSnapshot> {
    if evidence.schema_version != FAST_MAGAZINE_EVIDENCE_SCHEMA_VERSION
        || evidence.codec != FAST_MAGAZINE_EVIDENCE_CODEC
    {
        bail!("unsupported fast magazine evidence encoding")
    }
    let compressed = STANDARD.decode(&evidence.payload_base64)?;
    if u64::try_from(compressed.len()).unwrap_or(u64::MAX) != evidence.compressed_bytes {
        bail!("compressed fast magazine evidence length mismatch")
    }
    let maximum_size = usize::try_from(evidence.uncompressed_bytes)
        .context("fast magazine evidence exceeds platform limits")?;
    let bytes = zstd::bulk::decompress(&compressed, maximum_size)?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) != evidence.uncompressed_bytes
        || hex::encode(Sha256::digest(&bytes)) != evidence.uncompressed_sha256
    {
        bail!("fast magazine evidence integrity check failed")
    }
    Ok(serde_json::from_slice(&bytes)?)
}

#[derive(Clone, Debug)]
struct LossProtectionClosure {
    parent_position_id: String,
    protection: RuntimeLossProtection,
    original_realized_pnl_micros: i64,
}

fn candidate_decision_trace(
    candidate: &StagedCandidate,
    armed_ticket_id: Option<String>,
    state: &str,
    reasons: &[ArmBlockReason],
    now: DateTime<Utc>,
) -> DecisionCandidateTrace {
    let mut codes = Vec::new();
    for reason in reasons {
        if *reason == ArmBlockReason::ConsiderRejected
            && !candidate.consider.reason_codes.is_empty()
        {
            codes.extend(candidate.consider.reason_codes.iter().cloned());
        } else {
            codes.push(arm_block_reason_code(reason).to_owned());
        }
    }
    if state == "EXPIRED" {
        codes.push("TICKET_EXPIRED".to_owned());
    }
    codes.sort();
    codes.dedup();
    let source_id = Some(candidate.staged_candidate_id.to_string());
    let blockers = codes
        .into_iter()
        .map(|code| {
            decision_blocker(
                code,
                DecisionTraceLane::Warm,
                DecisionTraceStage::Armed,
                Vec::new(),
                source_id.clone(),
                candidate.policy_version.clone(),
            )
        })
        .collect::<Vec<_>>();
    let quote_age_ms = candidate
        .legs
        .iter()
        .map(|leg| (now - leg.quote_observed_at).num_milliseconds())
        .max();
    let greeks_age_ms = candidate
        .legs
        .iter()
        .map(|leg| (now - leg.greeks_observed_at).num_milliseconds())
        .max();
    DecisionCandidateTrace {
        staged_candidate_id: candidate.staged_candidate_id.to_string(),
        armed_ticket_id,
        direction: format!("{:?}", candidate.direction).to_ascii_uppercase(),
        structure: candidate.structure.clone(),
        state: state.to_owned(),
        quote_age_ms,
        greeks_age_ms,
        consider_age_ms: (now - candidate.consider.evaluated_at).num_milliseconds(),
        expected_net_edge: candidate.expected_net_edge,
        primary_blocker: primary_blocker(&blockers),
        blockers,
    }
}

fn decision_trace_signature(trace: &DecisionTraceView) -> Result<[u8; 32]> {
    let stable = json!({
        "symbol": trace.symbol,
        "disposition": trace.disposition,
        "primaryBlocker": trace.primary_blocker.as_ref().map(|blocker| &blocker.code),
        "nextCondition": trace.next_condition,
        "stages": trace.stages.iter().map(|stage| (
            stage.lane,
            stage.stage,
            stage.status,
            &stage.reason_codes,
        )).collect::<Vec<_>>(),
        "candidates": trace.candidates.iter().map(|candidate| (
            &candidate.direction,
            &candidate.structure,
            &candidate.state,
            candidate.primary_blocker.as_ref().map(|blocker| &blocker.code),
        )).collect::<Vec<_>>(),
        "lineage": {
            "waveId": &trace.lineage.wave_id,
            "fireDecisionId": &trace.lineage.fire_decision_id,
            "orderId": &trace.lineage.order_id,
            "positionId": &trace.lineage.position_id,
        },
        "complete": trace.trace_complete,
    });
    Ok(Sha256::digest(serde_json::to_vec(&stable)?).into())
}

struct FastEntryRuntime {
    generation: u64,
    magazine: Option<MagazineSnapshot>,
    entries: BTreeMap<String, FastMagazineEntry>,
    protection_entries: BTreeMap<String, FastMagazineEntry>,
    trigger: HotTriggerEngine,
    latest_triggers: BTreeMap<String, HotTrigger>,
    prices: BTreeMap<String, VecDeque<PriceSample>>,
    flows: BTreeMap<String, VecDeque<FastFlowBucket>>,
    decisions: VecDeque<FastRuntimeDecision>,
    fired_waves: BTreeSet<String>,
    last_range_attempt: BTreeMap<String, DateTime<Utc>>,
    fire_decisions: u64,
    sim_submissions: u64,
    shadow_eligible: u64,
    last_decision_latency_ms: Option<i64>,
    latency: FastEntryLatencyMetrics,
    warm_jobs: Vec<FastWarmJob>,
    warm_failures: u64,
    latest_evidence: Vec<SimulationEvidence>,
    warm_projections: BTreeMap<String, FastWarmProjection>,
    warm_audit_pending: bool,
    control_generation_processed: Option<MagazineGenerationId>,
    pending_decisions: VecDeque<(SessionId, FastRuntimeDecision)>,
    audit_overflows: u64,
    action_scores: BTreeMap<String, ActionScore>,
    focus: Option<FocusAllocation>,
    oi_landscapes: BTreeMap<String, OiLandscape>,
    sensor_memory: BTreeMap<String, SensorHysteresis>,
    decision_trace_reducer: DecisionTraceReducer,
    decision_traces: Vec<DecisionTraceView>,
    decision_trace_signatures: BTreeMap<String, [u8; 32]>,
    pending_trace_audits: VecDeque<(SessionId, DecisionTraceView)>,
    trace_audit_overflows: u64,
}

impl Default for FastEntryRuntime {
    fn default() -> Self {
        Self {
            generation: 0,
            magazine: None,
            entries: BTreeMap::new(),
            protection_entries: BTreeMap::new(),
            trigger: HotTriggerEngine::new(HotTriggerPolicy::default()),
            latest_triggers: BTreeMap::new(),
            prices: BTreeMap::new(),
            flows: BTreeMap::new(),
            decisions: VecDeque::with_capacity(FAST_WAVE_DECISION_HISTORY_LIMIT),
            fired_waves: BTreeSet::new(),
            last_range_attempt: BTreeMap::new(),
            fire_decisions: 0,
            sim_submissions: 0,
            shadow_eligible: 0,
            last_decision_latency_ms: None,
            latency: FastEntryLatencyMetrics::default(),
            warm_jobs: Vec::new(),
            warm_failures: 0,
            latest_evidence: Vec::new(),
            warm_projections: BTreeMap::new(),
            warm_audit_pending: false,
            control_generation_processed: None,
            pending_decisions: VecDeque::new(),
            audit_overflows: 0,
            action_scores: BTreeMap::new(),
            focus: None,
            oi_landscapes: BTreeMap::new(),
            sensor_memory: BTreeMap::new(),
            decision_trace_reducer: DecisionTraceReducer::default(),
            decision_traces: Vec::new(),
            decision_trace_signatures: BTreeMap::new(),
            pending_trace_audits: VecDeque::new(),
            trace_audit_overflows: 0,
        }
    }
}

fn prune_expired_fast_tickets(runtime: &mut FastEntryRuntime, now: DateTime<Utc>) -> bool {
    let prior_tickets = runtime
        .magazine
        .as_ref()
        .map_or(0, |magazine| magazine.tickets.len());
    if let Some(magazine) = runtime.magazine.as_mut() {
        magazine.tickets.retain(|ticket| now <= ticket.armed_until);
    }
    runtime
        .entries
        .retain(|_, entry| now <= entry.ticket.armed_until);
    runtime
        .protection_entries
        .retain(|_, entry| now <= entry.ticket.armed_until);
    runtime
        .magazine
        .as_ref()
        .is_some_and(|magazine| magazine.tickets.len() != prior_tickets)
}

impl FastEntryRuntime {
    fn release_option_root(&mut self, symbol: &str) {
        let symbol = symbol.to_ascii_uppercase();
        if let Some(magazine) = self.magazine.as_mut() {
            magazine
                .tickets
                .retain(|ticket| ticket.candidate.symbol != symbol);
            magazine
                .staged
                .retain(|ticket| ticket.candidate.symbol != symbol);
            magazine
                .blocked
                .retain(|ticket| ticket.candidate.symbol != symbol);
        }
        self.entries
            .retain(|_, entry| entry.ticket.candidate.symbol != symbol);
        self.protection_entries
            .retain(|_, entry| entry.ticket.candidate.symbol != symbol);
        self.latest_evidence.retain(|item| item.symbol != symbol);
        self.warm_projections.remove(&symbol);
        self.oi_landscapes.remove(&symbol);
        self.decision_traces.retain(|trace| trace.symbol != symbol);
        self.decision_trace_signatures.remove(&symbol);
    }

    fn record(&mut self, decision: FastRuntimeDecision) {
        if self.decisions.len() == FAST_WAVE_DECISION_HISTORY_LIMIT {
            let _ = self.decisions.pop_front();
        }
        if let Some(fire) = &decision.fire {
            self.fire_decisions = self.fire_decisions.saturating_add(1);
            self.last_decision_latency_ms = Some(fire.decision_latency_ms);
            self.latency.record_decision(
                decision.raw_crossing_to_qualified_ms,
                decision.ingest_to_decision_ms,
                decision.hot_evaluation_micros,
            );
            if fire.disposition == FireDisposition::FireSim && !decision.submitted {
                self.shadow_eligible = self.shadow_eligible.saturating_add(1);
            }
        }
        if decision.submitted {
            self.sim_submissions = self.sim_submissions.saturating_add(1);
        }
        self.decisions.push_back(decision);
    }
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
    horizon_seconds: u32,
    #[serde(default)]
    teacher_seek_bonus: f64,
    #[serde(default)]
    wave_id: Option<WaveId>,
    #[serde(default)]
    trade_learning_context: Option<RuntimeTradeLearningContext>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    loss_protection: Option<RuntimeLossProtection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    template_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct RuntimeTradeLearningContext {
    trigger_score: f64,
    trigger_persistence_ms: i64,
    wave_age_ms: i64,
    remaining_move_bps: f64,
    decision_latency_ms: i64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum LossProtectionState {
    Primed,
    LossWatch,
    Eligible,
    ReversalRequested,
    Reversed,
    Recovered,
    Flattened,
    Exhausted,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct RuntimeLossProtection {
    policy_version: String,
    reversal_chain_id: String,
    root_position_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    parent_position_id: Option<String>,
    generation: u8,
    maximum_reversals: u8,
    reversals_used: u8,
    opposite_direction: WaveDirection,
    primed_candidate_id: String,
    primed_at: DateTime<Utc>,
    state: LossProtectionState,
    loss_marks: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    latest_adverse_excursion_return_on_risk: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    activated_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    activated_loss_return_on_risk: Option<f64>,
    root_maximum_loss_micros: i64,
    original_realized_pnl_micros: i64,
    recovery_target_pnl_micros: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct RuntimePositionEvidence {
    position: ManagedPosition,
    policy: PositionPolicy,
    latest: Option<PositionUpdate>,
    history: VecDeque<UiPositionMark>,
    probability_target: f64,
    probability_stop: f64,
    scenario_updated_at: DateTime<Utc>,
    last_manager_second: Option<i64>,
    management_blocked_since: Option<DateTime<Utc>>,
    #[serde(default)]
    structure_kind: Option<SpreadKind>,
    #[serde(default)]
    invalid_forecast_marks: u8,
    #[serde(default)]
    forecast_valid_seen: bool,
    #[serde(default)]
    stop_loss_marks: u8,
    #[serde(default)]
    wave_id: Option<WaveId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    exit_spread_cost_micros: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    loss_protection: Option<RuntimeLossProtection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    intel_wave: Option<IntelWave>,
    #[serde(default)]
    wave_risk_exit: bool,
    #[serde(default)]
    package_breach_marks: u8,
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
    exit_trigger: Option<String>,
    fees_micros: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    entry_fees_micros: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    exit_fees_micros: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    entry_slippage_micros: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    entry_round_trip_spread_cost_micros: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    exit_spread_cost_micros: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    entry_liquidation_pnl_micros: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    entry_liquidation_return_on_risk: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stop_loss_return_on_risk: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    loss_protection: Option<RuntimeLossProtection>,
    prediction_id: String,
    candidate_id: String,
    policy_version: String,
    legs: Vec<ResearchTradeLeg>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    wave_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    trigger_score: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    trigger_persistence_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    wave_age_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    remaining_move_bps: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    decision_latency_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    expected_pnl_micros: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    expected_return_on_risk: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    liquidity_score: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fill_uncertainty_micros: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    option_mfe_micros: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    option_mae_micros: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    maximum_available_option_pnl_micros: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    capture_ratio: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    exit_mark_age_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source_lag_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    template_id: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct ResearchTradeArchive {
    schema_version: u16,
    trades: Vec<ResearchTradeProjection>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct DailySimState {
    schema_version: u32,
    trading_date: NaiveDate,
    selected_orders: u64,
    filled_orders: u64,
    closed_pnls: Vec<i64>,
    updated_at: DateTime<Utc>,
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
    #[serde(default)]
    lane: CounterfactualLane,
    #[serde(default)]
    entry_evidence: CounterfactualEntryEvidence,
    #[serde(default)]
    mirror: Option<MirrorPairMetadata>,
    #[serde(default)]
    fixed_exit_at: Option<DateTime<Utc>>,
    #[serde(default)]
    mirror_started_at: Option<DateTime<Utc>>,
    events: Vec<SimExecutionEvent>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct CounterfactualPositionEvidence {
    compatibility_id: String,
    position: ManagedPosition,
    #[serde(default)]
    sampling: CounterfactualSamplingMetadata,
    #[serde(default)]
    lane: CounterfactualLane,
    #[serde(default)]
    entry_evidence: CounterfactualEntryEvidence,
    #[serde(default)]
    mirror: Option<MirrorPairMetadata>,
    #[serde(default)]
    mirror_started_at: Option<DateTime<Utc>>,
    #[serde(default)]
    observed_mirror_horizons: BTreeSet<u32>,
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
    #[serde(default)]
    lane: CounterfactualLane,
    #[serde(default)]
    entry_evidence: CounterfactualEntryEvidence,
    #[serde(default)]
    mirror: Option<MirrorPairMetadata>,
    authority: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OnlineExplorationCell {
    completed: u64,
    wins: u64,
    losses: u64,
    breakeven: u64,
    realized_pnl_micros: i64,
    realized_return_on_risk_sum: f64,
}

impl OnlineExplorationCell {
    fn observe(&mut self, pnl_micros: i64, return_on_risk: f64) {
        self.completed = self.completed.saturating_add(1);
        match pnl_micros.cmp(&0) {
            std::cmp::Ordering::Greater => self.wins = self.wins.saturating_add(1),
            std::cmp::Ordering::Less => self.losses = self.losses.saturating_add(1),
            std::cmp::Ordering::Equal => self.breakeven = self.breakeven.saturating_add(1),
        }
        self.realized_pnl_micros = self.realized_pnl_micros.saturating_add(pnl_micros);
        if return_on_risk.is_finite() {
            self.realized_return_on_risk_sum += return_on_risk;
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OnlineMirrorPairCell {
    completed: u64,
    primary_profitable: u64,
    mirror_profitable: u64,
    both_profitable: u64,
    both_lost: u64,
    neither_profitable: u64,
    primary_relative_wins: u64,
    mirror_relative_wins: u64,
    relative_ties: u64,
    primary_realized_pnl_micros: i64,
    mirror_realized_pnl_micros: i64,
    pair_net_pnl_micros: i64,
    primary_realized_return_on_risk_sum: f64,
    mirror_realized_return_on_risk_sum: f64,
}

impl OnlineMirrorPairCell {
    fn observe(
        &mut self,
        primary_pnl_micros: i64,
        primary_return_on_risk: f64,
        mirror_pnl_micros: i64,
        mirror_return_on_risk: f64,
    ) {
        self.completed = self.completed.saturating_add(1);
        let primary_profitable = primary_pnl_micros > 0;
        let mirror_profitable = mirror_pnl_micros > 0;
        if primary_profitable {
            self.primary_profitable = self.primary_profitable.saturating_add(1);
        }
        if mirror_profitable {
            self.mirror_profitable = self.mirror_profitable.saturating_add(1);
        }
        if primary_profitable && mirror_profitable {
            self.both_profitable = self.both_profitable.saturating_add(1);
        }
        if primary_pnl_micros < 0 && mirror_pnl_micros < 0 {
            self.both_lost = self.both_lost.saturating_add(1);
        }
        if !primary_profitable && !mirror_profitable {
            self.neither_profitable = self.neither_profitable.saturating_add(1);
        }
        match primary_pnl_micros.cmp(&mirror_pnl_micros) {
            std::cmp::Ordering::Greater => {
                self.primary_relative_wins = self.primary_relative_wins.saturating_add(1);
            }
            std::cmp::Ordering::Less => {
                self.mirror_relative_wins = self.mirror_relative_wins.saturating_add(1);
            }
            std::cmp::Ordering::Equal => {
                self.relative_ties = self.relative_ties.saturating_add(1);
            }
        }
        self.primary_realized_pnl_micros = self
            .primary_realized_pnl_micros
            .saturating_add(primary_pnl_micros);
        self.mirror_realized_pnl_micros = self
            .mirror_realized_pnl_micros
            .saturating_add(mirror_pnl_micros);
        self.pair_net_pnl_micros = self
            .pair_net_pnl_micros
            .saturating_add(primary_pnl_micros.saturating_add(mirror_pnl_micros));
        if primary_return_on_risk.is_finite() {
            self.primary_realized_return_on_risk_sum += primary_return_on_risk;
        }
        if mirror_return_on_risk.is_finite() {
            self.mirror_realized_return_on_risk_sum += mirror_return_on_risk;
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct PendingMirrorArmOutcome {
    symbol: String,
    regime: String,
    profile: String,
    realized_pnl_micros: i64,
    realized_return_on_risk: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct PendingMirrorPairOutcome {
    primary: Option<PendingMirrorArmOutcome>,
    mirror: Option<PendingMirrorArmOutcome>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OnlineExplorationLearner {
    schema_version: u16,
    policy_version: String,
    authority: String,
    raw_outcomes_discarded: u64,
    cells: BTreeMap<String, OnlineExplorationCell>,
    #[serde(default)]
    pairs_completed: u64,
    #[serde(default)]
    primary_profitable: u64,
    #[serde(default)]
    mirror_profitable: u64,
    #[serde(default)]
    both_profitable: u64,
    #[serde(default)]
    both_lost: u64,
    #[serde(default)]
    neither_profitable: u64,
    #[serde(default)]
    primary_relative_wins: u64,
    #[serde(default)]
    mirror_relative_wins: u64,
    #[serde(default)]
    relative_ties: u64,
    #[serde(default)]
    pair_cells: BTreeMap<String, OnlineMirrorPairCell>,
    #[serde(default)]
    pair_checkpoints_completed: u64,
    #[serde(default)]
    checkpoint_outcomes_discarded: u64,
    #[serde(default)]
    hierarchical_cells: BTreeMap<String, OnlineMirrorPairCell>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OnlineExplorationPolicyArtifact {
    schema_version: u16,
    authority: String,
    policy_version: String,
    trained_through: NaiveDate,
    updated_at: DateTime<Utc>,
    learner: OnlineExplorationLearner,
}

impl Default for OnlineExplorationLearner {
    fn default() -> Self {
        Self {
            schema_version: 3,
            policy_version: ADMISSION_EXPLORATION_POLICY_VERSION.to_owned(),
            authority: "RESEARCH_ONLY_NO_EXECUTION_AUTHORITY".to_owned(),
            raw_outcomes_discarded: 0,
            cells: BTreeMap::new(),
            pairs_completed: 0,
            primary_profitable: 0,
            mirror_profitable: 0,
            both_profitable: 0,
            both_lost: 0,
            neither_profitable: 0,
            primary_relative_wins: 0,
            mirror_relative_wins: 0,
            relative_ties: 0,
            pair_cells: BTreeMap::new(),
            pair_checkpoints_completed: 0,
            checkpoint_outcomes_discarded: 0,
            hierarchical_cells: BTreeMap::new(),
        }
    }
}

impl OnlineExplorationLearner {
    fn observe(&mut self, outcome: &CounterfactualTradeOutcome) {
        let key = exploration_cell_key(
            &outcome.symbol,
            &outcome.entry_evidence.regime,
            &outcome.entry_evidence.profile,
            &outcome.structure,
        );
        if self.cells.contains_key(&key) || self.cells.len() < MAX_HIERARCHICAL_EXPLORATION_CELLS {
            self.cells
                .entry(key)
                .or_default()
                .observe(outcome.realized_pnl_micros, outcome.return_on_risk);
        }
        self.raw_outcomes_discarded = self.raw_outcomes_discarded.saturating_add(1);
    }

    fn observe_pair_checkpoint(
        &mut self,
        primary: &PendingMirrorArmOutcome,
        mirror: &PendingMirrorArmOutcome,
        horizon_seconds: u32,
    ) {
        let key = format!(
            "{}|{}|HORIZON_{horizon_seconds}|{}<>{}",
            primary.symbol, primary.regime, primary.profile, mirror.profile
        );
        let observe = |cell: &mut OnlineMirrorPairCell| {
            cell.observe(
                primary.realized_pnl_micros,
                primary.realized_return_on_risk,
                mirror.realized_pnl_micros,
                mirror.realized_return_on_risk,
            );
        };
        if self.pair_cells.contains_key(&key)
            || self.pair_cells.len() < MAX_HIERARCHICAL_EXPLORATION_CELLS
        {
            observe(self.pair_cells.entry(key).or_default());
        }
        self.pair_checkpoints_completed = self.pair_checkpoints_completed.saturating_add(1);
        self.checkpoint_outcomes_discarded = self.checkpoint_outcomes_discarded.saturating_add(2);

        let primary_structure = primary.profile.split('|').next().unwrap_or("UNKNOWN");
        let mirror_structure = mirror.profile.split('|').next().unwrap_or("UNKNOWN");
        let family = format!("{primary_structure}<>{mirror_structure}");
        let hierarchy_keys = [
            format!("GLOBAL|HORIZON_{horizon_seconds}"),
            format!("STRUCTURE|{family}|HORIZON_{horizon_seconds}"),
            format!(
                "CONTEXT|{family}|HORIZON_{horizon_seconds}|{}|{}<>{}",
                primary.regime, primary.profile, mirror.profile
            ),
            format!(
                "SYMBOL|{}|{family}|HORIZON_{horizon_seconds}|{}|{}<>{}",
                primary.symbol, primary.regime, primary.profile, mirror.profile
            ),
        ];
        for hierarchy_key in hierarchy_keys {
            if self.hierarchical_cells.contains_key(&hierarchy_key)
                || self.hierarchical_cells.len() < MAX_HIERARCHICAL_EXPLORATION_CELLS
            {
                observe(self.hierarchical_cells.entry(hierarchy_key).or_default());
            }
        }

        if horizon_seconds != MIRROR_FINAL_HORIZON_SECONDS {
            return;
        }
        self.pairs_completed = self.pairs_completed.saturating_add(1);
        let mut final_totals = OnlineMirrorPairCell::default();
        final_totals.observe(
            primary.realized_pnl_micros,
            primary.realized_return_on_risk,
            mirror.realized_pnl_micros,
            mirror.realized_return_on_risk,
        );
        self.primary_profitable = self
            .primary_profitable
            .saturating_add(final_totals.primary_profitable);
        self.mirror_profitable = self
            .mirror_profitable
            .saturating_add(final_totals.mirror_profitable);
        self.both_profitable = self
            .both_profitable
            .saturating_add(final_totals.both_profitable);
        self.both_lost = self.both_lost.saturating_add(final_totals.both_lost);
        self.neither_profitable = self
            .neither_profitable
            .saturating_add(final_totals.neither_profitable);
        self.primary_relative_wins = self
            .primary_relative_wins
            .saturating_add(final_totals.primary_relative_wins);
        self.mirror_relative_wins = self
            .mirror_relative_wins
            .saturating_add(final_totals.mirror_relative_wins);
        self.relative_ties = self
            .relative_ties
            .saturating_add(final_totals.relative_ties);
    }

    #[allow(clippy::cast_precision_loss)]
    fn pair_selection_score(
        &self,
        symbol: &str,
        regime: &str,
        primary_profile: &str,
        mirror_profile: &str,
    ) -> f64 {
        let primary_structure = primary_profile.split('|').next().unwrap_or("UNKNOWN");
        let mirror_structure = mirror_profile.split('|').next().unwrap_or("UNKNOWN");
        let family = format!("{primary_structure}<>{mirror_structure}");
        let keys = [
            format!(
                "SYMBOL|{symbol}|{family}|HORIZON_30|{regime}|{primary_profile}<>{mirror_profile}"
            ),
            format!("CONTEXT|{family}|HORIZON_30|{regime}|{primary_profile}<>{mirror_profile}"),
            format!("STRUCTURE|{family}|HORIZON_30"),
            "GLOBAL|HORIZON_30".to_owned(),
            format!("STRUCTURE|{family}|HORIZON_15"),
            "GLOBAL|HORIZON_15".to_owned(),
        ];
        keys.into_iter()
            .find_map(|key| self.hierarchical_cells.get(&key))
            .map_or(f64::INFINITY, |cell| {
                let observations = cell.completed.max(1) as f64;
                let primary_mean = cell.primary_realized_return_on_risk_sum / observations;
                let mirror_mean = cell.mirror_realized_return_on_risk_sum / observations;
                let total = self.pair_checkpoints_completed.max(1) as f64;
                primary_mean.max(mirror_mean) + (2.0 * total.ln() / observations).sqrt()
            })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct CounterfactualRuntime {
    exchange: SimExchange,
    manager: PositionManager,
    orders: BTreeMap<SimulationOrderId, CounterfactualOrderEvidence>,
    positions: BTreeMap<String, CounterfactualPositionEvidence>,
    opened_orders: BTreeSet<SimulationOrderId>,
    seen_compatibility_ids: BTreeSet<String>,
    #[serde(default)]
    seen_admission_exploration_ids: BTreeSet<String>,
    pending_outcomes: Vec<CounterfactualTradeOutcome>,
    submitted: u64,
    filled: u64,
    completed: u64,
    #[serde(default)]
    censored: u64,
    #[serde(default)]
    admission_exploration_submitted: u64,
    #[serde(default)]
    admission_exploration_filled: u64,
    #[serde(default)]
    admission_exploration_completed: u64,
    #[serde(default)]
    admission_exploration_censored: u64,
    #[serde(default)]
    admission_exploration_pairs_submitted: u64,
    #[serde(default)]
    admission_exploration_pairs_filled: u64,
    #[serde(default)]
    filled_mirror_pair_ids: BTreeSet<String>,
    #[serde(default, skip)]
    pending_mirror_checkpoints: BTreeMap<String, PendingMirrorPairOutcome>,
    #[serde(default)]
    online_exploration_learner: OnlineExplorationLearner,
}

fn simulation_fill_policy(policy_version: &str) -> SimFillPolicy {
    SimFillPolicy {
        policy_version: policy_version.to_owned(),
        acknowledgement_latency_ms: 10,
        minimum_fill_latency_ms: 25,
        maximum_quote_age_ms: 2_000,
        slippage_micros_per_leg: SIM_SLIPPAGE_MICROS_PER_LEG,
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
        seen_admission_exploration_ids: BTreeSet::new(),
        pending_outcomes: Vec::new(),
        submitted: 0,
        filled: 0,
        completed: 0,
        censored: 0,
        admission_exploration_submitted: 0,
        admission_exploration_filled: 0,
        admission_exploration_completed: 0,
        admission_exploration_censored: 0,
        admission_exploration_pairs_submitted: 0,
        admission_exploration_pairs_filled: 0,
        filled_mirror_pair_ids: BTreeSet::new(),
        pending_mirror_checkpoints: BTreeMap::new(),
        online_exploration_learner: OnlineExplorationLearner::default(),
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct SimProposalSnapshot {
    probability_up: Option<f64>,
    evaluations: Vec<SpreadEvaluation>,
    forecast_accepted: bool,
    advised_kinds: Vec<SpreadKind>,
    horizon_seconds: u32,
    #[serde(default)]
    run_state: RunDirection,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[allow(clippy::struct_excessive_bools)]
struct LiveSimulationRuntime {
    #[serde(default)]
    execution_policy: SimExecutionPolicy,
    #[serde(default = "utc_trading_date")]
    trading_date: NaiveDate,
    #[serde(default)]
    forecast_trade_policy: ForecastTradePolicy,
    #[serde(default)]
    new_entries_paused: bool,
    #[serde(default)]
    audit_backpressure_paused: bool,
    #[serde(default)]
    funnel_counts: BTreeMap<String, u64>,
    #[serde(default)]
    forced_position_ids: BTreeSet<String>,
    #[serde(default, skip_serializing)]
    forced_protection_exits: BTreeMap<String, ProtectionExitReason>,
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
    forecast_gates: BTreeMap<String, (bool, Vec<SpreadKind>)>,
    #[serde(default)]
    execution_overlay: Option<SimOperatorOverlay>,
    #[serde(default)]
    teacher: SimTeacherState,
    #[serde(default)]
    trade_learner_activation: Option<TradeLearnerActivation>,
    #[serde(default, skip_serializing)]
    trade_learner_shadow: Option<TradeMultiLearnerArtifact>,
    #[serde(default)]
    proposal_book: BTreeMap<String, SimProposalSnapshot>,
    #[serde(default, skip_serializing)]
    forced_candidate_id: Option<String>,
    #[serde(default, skip_serializing)]
    forced_wave_id: Option<WaveId>,
    #[serde(default, skip_serializing)]
    forced_trade_learning_context: Option<RuntimeTradeLearningContext>,
    #[serde(default, skip_serializing)]
    forced_loss_protection: Option<RuntimeLossProtection>,
    /// An eligible one-shot loss-protection chain may replace its closed root on the same tick.
    /// This only suppresses the symbol cooldown; every other execution and risk gate remains.
    #[serde(default, skip_serializing)]
    forced_reversal: bool,
    #[serde(default, skip_serializing)]
    forced_range_condor: bool,
    #[serde(default, skip_serializing)]
    last_rejection: Option<String>,
    #[serde(default)]
    sensor_size_mult: BTreeMap<String, f64>,
    #[serde(default)]
    control_setpoints: Option<ActuatorSetpoints>,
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
    fn entries_paused(&self) -> bool {
        self.new_entries_paused
            || self.audit_backpressure_paused
            || self.control_setpoints.as_ref().is_some_and(|setpoints| {
                setpoints.entry_style == EntryStyle::Disabled || setpoints.size_multiplier <= 0.0
            })
    }

    fn control_entries_allowed(&self) -> bool {
        self.control_setpoints.as_ref().is_none_or(|setpoints| {
            setpoints.entry_style != EntryStyle::Disabled && setpoints.size_multiplier > 0.0
        })
    }

    fn control_allows_kind(&self, kind: SpreadKind) -> bool {
        self.control_setpoints.as_ref().is_none_or(|setpoints| {
            let family = control_strategy_family(kind);
            setpoints.allowed_strategy_families.contains(&family)
        })
    }

    fn control_minimum_expected_pnl_micros(&self) -> f64 {
        self.control_setpoints.as_ref().map_or(0.0, |setpoints| {
            setpoints.minimum_expected_pnl * 1_000_000.0
        })
    }

    fn control_minimum_return_on_risk(&self) -> f64 {
        self.control_setpoints
            .as_ref()
            .map_or(0.0, |setpoints| setpoints.minimum_return_on_risk)
    }

    fn control_minimum_fill_probability(&self) -> f64 {
        self.control_setpoints
            .as_ref()
            .map_or(0.0, |setpoints| setpoints.minimum_fill_probability)
    }

    fn control_entry_style(&self) -> EntryStyle {
        self.control_setpoints
            .as_ref()
            .map_or(EntryStyle::BoundedMarketableLimit, |setpoints| {
                setpoints.entry_style
            })
    }

    fn control_order_ttl_ms(&self) -> u64 {
        self.control_setpoints.as_ref().map_or(15_000, |setpoints| {
            u64::from(setpoints.order_ttl_seconds).saturating_mul(1_000)
        })
    }

    fn sized_max_loss(&self, symbol: &str) -> i64 {
        let mult = self
            .sensor_size_mult
            .get(symbol)
            .copied()
            .unwrap_or(1.0)
            .clamp(0.25, 1.0);
        scale_loss_micros(self.execution_policy.maximum_candidate_loss_micros, mult)
    }

    fn reserved_loss_protection_orders(&self) -> u64 {
        u64::try_from(
            self.positions
                .values()
                .filter(|state| {
                    state.position.status != PositionStatus::Closed
                        && state.loss_protection.as_ref().is_some_and(|protection| {
                            protection.generation == 0
                                && protection.reversals_used < protection.maximum_reversals
                        })
                })
                .count(),
        )
        .unwrap_or(u64::MAX)
    }

    fn new(execution_policy: SimExecutionPolicy) -> Result<Self> {
        Ok(Self {
            execution_policy,
            trading_date: utc_trading_date(),
            forecast_trade_policy: ForecastTradePolicy::default(),
            new_entries_paused: false,
            audit_backpressure_paused: false,
            funnel_counts: BTreeMap::new(),
            forced_position_ids: BTreeSet::new(),
            forced_protection_exits: BTreeMap::new(),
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
            forecast_gates: BTreeMap::new(),
            execution_overlay: None,
            teacher: SimTeacherState::default(),
            trade_learner_activation: None,
            trade_learner_shadow: None,
            proposal_book: BTreeMap::new(),
            forced_candidate_id: None,
            forced_wave_id: None,
            forced_trade_learning_context: None,
            forced_loss_protection: None,
            forced_reversal: false,
            forced_range_condor: false,
            last_rejection: None,
            sensor_size_mult: BTreeMap::new(),
            control_setpoints: None,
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

    #[allow(clippy::too_many_arguments)]
    fn consider(
        &mut self,
        symbol: &str,
        probability_up: Option<f64>,
        evaluations: &[SpreadEvaluation],
        forecast_accepted: bool,
        advised_kinds: &[SpreadKind],
        horizon_seconds: u32,
        run_state: RunDirection,
    ) -> Result<()> {
        self.consider_with_wave(
            symbol,
            probability_up,
            evaluations,
            forecast_accepted,
            advised_kinds,
            horizon_seconds,
            run_state,
            false,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn consider_with_wave(
        &mut self,
        symbol: &str,
        probability_up: Option<f64>,
        evaluations: &[SpreadEvaluation],
        forecast_accepted: bool,
        advised_kinds: &[SpreadKind],
        horizon_seconds: u32,
        run_state: RunDirection,
        wave_activation_required: bool,
        wave_candidate_key: Option<&str>,
    ) -> Result<()> {
        self.refresh_position_scenarios(evaluations);
        self.proposal_book.insert(
            symbol.to_owned(),
            SimProposalSnapshot {
                probability_up,
                evaluations: evaluations.to_vec(),
                forecast_accepted,
                advised_kinds: advised_kinds.to_vec(),
                horizon_seconds,
                run_state,
            },
        );
        if self.new_entries_paused {
            self.record_selection_rejection("OPERATOR_PAUSED_NEW_ENTRIES");
            return Ok(());
        }
        if self.audit_backpressure_paused {
            self.record_selection_rejection("AUDIT_BACKPRESSURE_PAUSED_NEW_ENTRIES");
            return Ok(());
        }
        if !self.control_entries_allowed() {
            self.record_selection_rejection("FLY_BY_WIRE_MANAGE_ONLY");
            return Ok(());
        }
        if self.forced_reversal
            && !self
                .forced_loss_protection
                .as_ref()
                .is_some_and(|protection| {
                    protection.policy_version == LOSS_PROTECTION_POLICY_VERSION
                        && protection.generation == 1
                        && protection.maximum_reversals == LOSS_PROTECTION_MAX_REVERSALS
                        && protection.reversals_used == protection.maximum_reversals
                        && protection.parent_position_id.is_some()
                        && !protection.root_position_id.is_empty()
                })
        {
            self.record_selection_rejection("LOSS_PROTECTION_CHAIN_AUTHORITY_MISSING");
            return Ok(());
        }
        if !forecast_accepted {
            self.increment_funnel("FORECAST_REJECTED", 1);
            self.record_selection_rejection("FORECAST_NOT_ACCEPTED");
            return Ok(());
        }
        if wave_activation_required && wave_candidate_key.is_none() {
            self.record_selection_rejection("QUALIFIED_WAVE_GATE_REJECTED");
            return Ok(());
        }
        self.increment_funnel("FORECAST_ACCEPTED", 1);
        if !run_state.armed() && evaluations.is_empty() {
            self.increment_funnel("RUN_NOT_ARMED", 1);
            self.record_selection_rejection("RUN_NOT_ARMED");
            return Ok(());
        }
        if run_state.armed() {
            self.increment_funnel("RUN_ARMED", 1);
        }
        self.increment_funnel(
            "OPTION_EVALUATIONS",
            u64::try_from(evaluations.len()).unwrap_or(u64::MAX),
        );
        let open_on_symbol = self
            .positions
            .values()
            .filter(|state| {
                state.position.symbol == symbol && state.position.status != PositionStatus::Closed
            })
            .collect::<Vec<_>>();
        if !self.forced_range_condor
            && (self.pending_symbols.contains(symbol) || !open_on_symbol.is_empty())
        {
            self.record_selection_rejection("SYMBOL_ALREADY_PENDING_OR_OPEN");
            return Ok(());
        }
        if self.forced_range_condor {
            let incoming = evaluations.first().map(|item| item.candidate.kind);
            let already_same = incoming.is_some_and(|kind| {
                let want = format!("{kind:?}").to_ascii_uppercase().replace('_', "");
                open_on_symbol
                    .iter()
                    .any(|state| state.position.structure.replace('_', "") == want)
            });
            if already_same {
                self.record_selection_rejection("SYMBOL_ALREADY_PENDING_OR_OPEN");
                return Ok(());
            }
        }
        let Some(at) = self.last_market_at else {
            self.record_selection_rejection("MARKET_TIME_UNAVAILABLE");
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
        let required_order_capacity = if self.forced_reversal { 1 } else { 2 };
        if self
            .selected_orders
            .saturating_add(self.reserved_loss_protection_orders())
            .saturating_add(required_order_capacity)
            > self.execution_policy.maximum_daily_selected_orders
        {
            self.record_selection_rejection(if self.forced_reversal {
                "DAILY_ORDER_LIMIT_REACHED"
            } else {
                "PROTECTION_ORDER_CAPACITY_UNAVAILABLE"
            });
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
        if !self.forced_reversal
            && !self.forced_range_condor
            && self.last_selected_at.get(symbol).is_some_and(|prior| {
                at - *prior < ChronoDuration::seconds(self.execution_policy.symbol_cooldown_seconds)
            })
        {
            self.record_selection_rejection("SYMBOL_COOLDOWN_ACTIVE");
            return Ok(());
        }
        if self.teacher.avoids_symbol(symbol, at) {
            self.record_selection_rejection("TEACHER_SYMBOL_AVOIDED");
            return Ok(());
        }
        let Some(probability_up) = probability_up else {
            self.record_selection_rejection("DIRECTION_PROBABILITY_UNAVAILABLE");
            return Ok(());
        };
        let bullish = probability_up >= 0.5;
        let direction_matches = |kind: SpreadKind| match run_state {
            RunDirection::RunUp => kind == SpreadKind::BullCallDebit,
            RunDirection::RunDown => kind == SpreadKind::BearPutDebit,
            RunDirection::None => {
                if advised_kinds.is_empty() {
                    matches!(kind, SpreadKind::BullCallDebit | SpreadKind::BullPutCredit) == bullish
                } else {
                    advised_kinds.contains(&kind)
                }
            }
        };
        let mut eligible = Vec::new();
        for evaluation in evaluations {
            let reason = if wave_candidate_key
                .is_some_and(|candidate| evaluation.candidate.candidate_id.to_string() != candidate)
            {
                Some("WAVE_CANDIDATE_MISMATCH")
            } else if !direction_matches(evaluation.candidate.kind) {
                Some(if advised_kinds.is_empty() && !run_state.armed() {
                    "FORECAST_DIRECTION_MISMATCH"
                } else {
                    "FORECAST_FAMILY_MISMATCH"
                })
            } else if !self.control_allows_kind(evaluation.candidate.kind) {
                Some("FLY_BY_WIRE_STRATEGY_FAMILY_BLOCKED")
            } else if self
                .teacher
                .avoids_structure(symbol, evaluation.candidate.kind, at)
            {
                Some("TEACHER_STRUCTURE_AVOIDED")
            } else if activation_blocks_structure(
                self.trade_learner_activation.as_ref(),
                spread_kind_label(evaluation.candidate.kind),
            ) {
                Some("QUALIFIED_LEARNER_STRUCTURE_BLOCKED")
            } else if self.teacher.min_target_edge(at).is_some_and(|edge| {
                evaluation.probability_target - evaluation.probability_stop < edge
            }) {
                Some("TEACHER_TARGET_EDGE_BELOW")
            } else if evaluation.expected_pnl_micros
                <= self
                    .execution_policy
                    .minimum_expected_pnl_micros
                    .max(self.control_minimum_expected_pnl_micros())
            {
                Some("NON_POSITIVE_EXPECTED_PNL")
            } else if evaluation.expected_return_on_risk
                < self
                    .execution_policy
                    .minimum_return_on_risk
                    .max(self.control_minimum_return_on_risk())
            {
                Some("EXPECTED_RETURN_ON_RISK_BELOW_LIMIT")
            } else if estimated_fill_probability(&evaluation.candidate)
                < self.control_minimum_fill_probability()
            {
                Some("CONTROL_FILL_PROBABILITY_BELOW_LIMIT")
            } else if evaluation.candidate.max_loss_micros > self.sized_max_loss(symbol) {
                Some("CANDIDATE_MAXIMUM_LOSS_ABOVE_LIMIT")
            } else if current_defined_risk.saturating_add(evaluation.candidate.max_loss_micros)
                > self.execution_policy.maximum_total_defined_risk_micros
            {
                Some("PORTFOLIO_DEFINED_RISK_LIMIT_REACHED")
            } else if credit_fraction_below_template(&evaluation.candidate) {
                Some("CREDIT_FRACTION_BELOW_TEMPLATE")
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
        if self.teacher.prefer_credit(at)
            && eligible
                .iter()
                .any(|item| credit_structure(item.candidate.kind))
        {
            let before = eligible.len();
            eligible.retain(|item| credit_structure(item.candidate.kind));
            for _ in 0..before.saturating_sub(eligible.len()) {
                self.record_selection_rejection("TEACHER_PREFER_CREDIT");
            }
        }
        if !self.teacher.preferred_structures(symbol, at).is_empty()
            && eligible
                .iter()
                .any(|item| self.teacher.prefers_kind(symbol, item.candidate.kind, at))
        {
            let before = eligible.len();
            eligible.retain(|item| self.teacher.prefers_kind(symbol, item.candidate.kind, at));
            for _ in 0..before.saturating_sub(eligible.len()) {
                self.record_selection_rejection("TEACHER_PREFER_STRUCTURE");
            }
        }
        let Some(selected) = (if let Some(forced) = self.forced_candidate_id.as_deref() {
            eligible
                .iter()
                .find(|evaluation| evaluation.candidate.candidate_id.to_string() == forced)
                .copied()
        } else {
            eligible
                .iter()
                .max_by(|left, right| {
                    let score = |item: &SpreadEvaluation| {
                        teacher_selection_score(
                            &self.forecast_trade_policy,
                            &self.teacher,
                            symbol,
                            &eligible,
                            item,
                            at,
                        )
                    };
                    score(left).total_cmp(&score(right))
                })
                .copied()
        })
        .cloned() else {
            self.record_selection_rejection("NO_ELIGIBLE_CANDIDATE");
            return Ok(());
        };
        let seek_bonus = if self.forced_candidate_id.is_some() {
            0.0
        } else {
            self.teacher.seek_bonus(symbol, &selected, at)
        };
        let fill_policy = simulation_fill_policy("conservative_natural_side_live_sim_v1");
        let Some(slippage) = candidate_entry_slippage_budget_micros(
            &selected.candidate,
            fill_policy.slippage_micros_per_leg,
        ) else {
            self.record_selection_rejection("ENTRY_MARKETABILITY_UNAVAILABLE");
            return Ok(());
        };
        let entry_style = self.control_entry_style();
        let limit = match (entry_style, selected.candidate.price_effect) {
            (EntryStyle::RestingLimit, _) => selected.candidate.entry_price_micros,
            (_, PriceEffect::Debit) => selected
                .candidate
                .entry_price_micros
                .saturating_add(slippage),
            (_, PriceEffect::Credit) => selected
                .candidate
                .entry_price_micros
                .saturating_sub(slippage),
        };
        if limit <= 0 {
            self.record_selection_rejection("NON_POSITIVE_LIMIT_PRICE");
            return Ok(());
        }
        let Some(modeled_entry_price) =
            modeled_entry_fill_price_micros(&selected.candidate, &self.quotes, at, &fill_policy)
        else {
            self.record_selection_rejection("ENTRY_MARKETABILITY_UNAVAILABLE");
            return Ok(());
        };
        let marketable = match selected.candidate.price_effect {
            PriceEffect::Debit => modeled_entry_price <= limit,
            PriceEffect::Credit => modeled_entry_price >= limit,
        };
        if entry_style == EntryStyle::BoundedMarketableLimit && !marketable {
            self.record_selection_rejection("ENTRY_LIMIT_NOT_MARKETABLE");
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
        let required_entry_return_on_risk = self.forecast_trade_policy.stop_loss_return_on_risk
            + self
                .execution_policy
                .minimum_entry_stop_headroom_return_on_risk;
        if immediate_return_on_risk <= required_entry_return_on_risk {
            self.record_selection_rejection("ENTRY_STOP_HEADROOM_BELOW_LIMIT");
            return Ok(());
        }
        let request = spread_order_request(
            &selected.candidate,
            MoverObservationId::derived(&format!("live-sim/{symbol}/{at}")),
            at,
            1,
            limit,
            self.control_order_ttl_ms(),
            "conservative_natural_side_live_sim_v1",
        );
        let order_id = request.order_id;
        let mut loss_protection = self.forced_loss_protection.clone();
        if let Some(protection) = loss_protection.as_mut()
            && protection.generation == 0
            && protection.root_position_id.is_empty()
        {
            protection.root_position_id = format!("SIM/{order_id}");
        }
        let events = self.exchange.submit(request)?;
        self.orders.insert(
            order_id,
            RuntimeOrderEvidence {
                symbol: symbol.to_owned(),
                candidate: selected.candidate.clone(),
                template_id: playbook_template_id(selected.candidate.kind),
                evaluation: selected,
                events: Vec::new(),
                horizon_seconds,
                teacher_seek_bonus: seek_bonus,
                wave_id: self.forced_wave_id,
                trade_learning_context: self.forced_trade_learning_context.clone(),
                loss_protection,
            },
        );
        self.pending_symbols.insert(symbol.to_owned());
        self.last_selected_at.insert(symbol.to_owned(), at);
        self.selected_orders = self.selected_orders.saturating_add(1);
        self.increment_funnel("SELECTED", 1);
        if seek_bonus > 0.0 {
            self.increment_funnel("TEACHER_SEEK_APPLIED", 1);
        }
        self.consume_execution_events(events)?;
        Ok(())
    }

    fn preflight_candidate(
        &self,
        evidence: &SimulationEvidence,
        evaluation: &SpreadEvaluation,
    ) -> Result<(bool, Vec<String>)> {
        let mut probe = self.clone();
        probe.last_rejection = None;
        probe.forced_wave_id = None;
        probe.forced_candidate_id = Some(evaluation.candidate.candidate_id.to_string());
        // Range structures may use their own forecast-family routing, but warm preflight must run
        // the same economic and entry-liquidation gates as final submission. Range authority can
        // never waive positive expectancy, minimum return, or stop headroom.
        probe.forced_range_condor =
            spread_wave_direction(evaluation.candidate.kind) == WaveDirection::None;
        let selected_before = probe.selected_orders;
        let rejections_before = probe.selection_rejections.clone();
        probe.consider_with_wave(
            &evidence.symbol,
            evidence.probability_up,
            std::slice::from_ref(evaluation),
            evidence.forecast_accepted,
            &evidence.advised_kinds,
            evidence.horizon_seconds,
            evidence.run_state,
            false,
            None,
        )?;
        let passed = probe.selected_orders > selected_before;
        let reasons = if passed {
            vec!["CONSIDER_GREEN".to_owned()]
        } else {
            // The aggregate marker is recorded after the candidate-specific rejection. Returning
            // only `last_rejection` used to erase the useful cause from every magazine ticket.
            let mut concrete = probe
                .selection_rejections
                .iter()
                .filter(|(reason, count)| {
                    reason.as_str() != "NO_ELIGIBLE_CANDIDATE"
                        && **count > rejections_before.get(*reason).copied().unwrap_or_default()
                })
                .map(|(reason, _)| reason.clone())
                .collect::<Vec<_>>();
            concrete.sort();
            concrete.dedup();
            if concrete.is_empty() {
                concrete.push(
                    probe
                        .last_rejection
                        .unwrap_or_else(|| "CONSIDER_FAILED_CLOSED".to_owned()),
                );
            }
            concrete
        };
        Ok((passed, reasons))
    }

    fn dynamic_candidate_gate(
        &self,
        symbol: &str,
        evaluation: &SpreadEvaluation,
        at: DateTime<Utc>,
        allow_reversal_cooldown_bypass: bool,
    ) -> (bool, Vec<String>) {
        let open_positions = self
            .positions
            .values()
            .filter(|state| state.position.status != PositionStatus::Closed)
            .collect::<Vec<_>>();
        let current_defined_risk = open_positions
            .iter()
            .map(|state| state.position.maximum_loss_micros)
            .sum::<i64>();
        let mut reasons = Vec::new();
        if self.new_entries_paused {
            reasons.push("OPERATOR_PAUSED_NEW_ENTRIES".to_owned());
        }
        if self.audit_backpressure_paused {
            reasons.push("AUDIT_BACKPRESSURE_PAUSED_NEW_ENTRIES".to_owned());
        }
        if !self.control_entries_allowed() {
            reasons.push("FLY_BY_WIRE_MANAGE_ONLY".to_owned());
        }
        if !self.control_allows_kind(evaluation.candidate.kind) {
            reasons.push("FLY_BY_WIRE_STRATEGY_FAMILY_BLOCKED".to_owned());
        }
        if !self.forced_range_condor
            && (self.pending_symbols.contains(symbol)
                || open_positions
                    .iter()
                    .any(|state| state.position.symbol == symbol))
        {
            reasons.push("SYMBOL_ALREADY_PENDING_OR_OPEN".to_owned());
        }
        if open_positions.len() >= self.execution_policy.maximum_open_positions {
            reasons.push("MAXIMUM_OPEN_POSITIONS_REACHED".to_owned());
        }
        let required_order_capacity = if allow_reversal_cooldown_bypass { 1 } else { 2 };
        if self
            .selected_orders
            .saturating_add(self.reserved_loss_protection_orders())
            .saturating_add(required_order_capacity)
            > self.execution_policy.maximum_daily_selected_orders
        {
            reasons.push(
                if allow_reversal_cooldown_bypass {
                    "DAILY_ORDER_LIMIT_REACHED"
                } else {
                    "PROTECTION_ORDER_CAPACITY_UNAVAILABLE"
                }
                .to_owned(),
            );
        }
        if self.closed_pnls.iter().copied().sum::<i64>()
            <= -self.execution_policy.maximum_daily_loss_micros
        {
            reasons.push("DAILY_LOSS_LIMIT_REACHED".to_owned());
        }
        if !allow_reversal_cooldown_bypass
            && self.last_selected_at.get(symbol).is_some_and(|prior| {
                at - *prior < ChronoDuration::seconds(self.execution_policy.symbol_cooldown_seconds)
            })
        {
            reasons.push("SYMBOL_COOLDOWN_ACTIVE".to_owned());
        }
        if current_defined_risk.saturating_add(evaluation.candidate.max_loss_micros)
            > self.execution_policy.maximum_total_defined_risk_micros
        {
            reasons.push("PORTFOLIO_DEFINED_RISK_LIMIT_REACHED".to_owned());
        }
        if evaluation.candidate.max_loss_micros > self.sized_max_loss(symbol) {
            reasons.push("CANDIDATE_MAXIMUM_LOSS_ABOVE_LIMIT".to_owned());
        }
        if activation_blocks_structure(
            self.trade_learner_activation.as_ref(),
            spread_kind_label(evaluation.candidate.kind),
        ) {
            reasons.push("QUALIFIED_LEARNER_STRUCTURE_BLOCKED".to_owned());
        }
        if evaluation.candidate.liquidity_score < self.execution_policy.minimum_liquidity_score {
            reasons.push("LIQUIDITY_BELOW_LIMIT".to_owned());
        }
        if evaluation.expected_pnl_micros
            <= self
                .execution_policy
                .minimum_expected_pnl_micros
                .max(self.control_minimum_expected_pnl_micros())
        {
            reasons.push("NON_POSITIVE_EXPECTED_PNL".to_owned());
        }
        if evaluation.expected_return_on_risk
            < self
                .execution_policy
                .minimum_return_on_risk
                .max(self.control_minimum_return_on_risk())
        {
            reasons.push("EXPECTED_RETURN_ON_RISK_BELOW_LIMIT".to_owned());
        }
        if estimated_fill_probability(&evaluation.candidate)
            < self.control_minimum_fill_probability()
        {
            reasons.push("CONTROL_FILL_PROBABILITY_BELOW_LIMIT".to_owned());
        }
        if evaluation
            .candidate
            .fill_uncertainty_micros
            .saturating_mul(10_000)
            > evaluation
                .candidate
                .max_loss_micros
                .saturating_mul(self.execution_policy.maximum_fill_uncertainty_bps)
        {
            reasons.push("FILL_UNCERTAINTY_ABOVE_LIMIT".to_owned());
        }
        (reasons.is_empty(), reasons)
    }

    fn increment_funnel(&mut self, stage: &str, amount: u64) {
        let count = self.funnel_counts.entry(stage.to_owned()).or_default();
        *count = count.saturating_add(amount);
    }

    fn consider_counterfactuals(&mut self, candidates: &[CounterfactualCandidate]) -> Result<()> {
        let Some(at) = self.last_market_at else {
            return Ok(());
        };
        let mut pair_members = BTreeMap::<String, Vec<&CounterfactualCandidate>>::new();
        for item in candidates {
            if let Some(mirror) = item.mirror.as_ref() {
                pair_members
                    .entry(mirror.pair_id.clone())
                    .or_default()
                    .push(item);
            }
        }
        let pair_is_valid = |members: &[&CounterfactualCandidate]| {
            members.len() == 2
                && members.iter().all(|item| {
                    let candidate = &item.candidate;
                    item.lane == CounterfactualLane::AdmissionExploration
                        && candidate.max_loss_micros > 0
                        && item.entry_evidence.liquidity_score.is_finite()
                        && item.entry_evidence.liquidity_score >= 0.0
                        && item.entry_evidence.fill_uncertainty_micros >= 0
                        && match candidate.price_effect {
                            PriceEffect::Debit => {
                                candidate.entry_price_micros.saturating_add(10_000) > 0
                            }
                            PriceEffect::Credit => {
                                candidate.entry_price_micros.saturating_sub(10_000) > 0
                            }
                        }
                })
                && members.iter().any(|item| {
                    item.mirror.as_ref().map(|mirror| mirror.role) == Some(MirrorPairRole::Primary)
                })
                && members.iter().any(|item| {
                    item.mirror.as_ref().map(|mirror| mirror.role) == Some(MirrorPairRole::Mirror)
                })
        };
        let mut admitted_pairs = BTreeSet::new();
        let mut rejected_pairs = BTreeSet::new();
        for item in candidates {
            let lane_pending_orders = self
                .counterfactual
                .orders
                .iter()
                .filter(|(order_id, order)| {
                    order.lane == item.lane && !self.counterfactual.opened_orders.contains(order_id)
                })
                .count();
            let lane_open_positions = self
                .counterfactual
                .positions
                .values()
                .filter(|position| position.lane == item.lane)
                .count();
            let (seen_count, already_seen, lane_capacity) = match item.lane {
                CounterfactualLane::Compatibility => (
                    self.counterfactual.seen_compatibility_ids.len(),
                    self.counterfactual
                        .seen_compatibility_ids
                        .contains(&item.compatibility_id),
                    MAX_COUNTERFACTUAL_OPEN_OR_PENDING,
                ),
                CounterfactualLane::AdmissionExploration => (
                    self.counterfactual.seen_admission_exploration_ids.len(),
                    self.counterfactual
                        .seen_admission_exploration_ids
                        .contains(&item.compatibility_id),
                    MAX_ADMISSION_EXPLORATION_OPEN_OR_PENDING,
                ),
            };
            let seen_limit = match item.lane {
                CounterfactualLane::Compatibility => MAX_COUNTERFACTUAL_SEEN,
                CounterfactualLane::AdmissionExploration => MAX_ADMISSION_EXPLORATION_SEEN,
            };
            let candidate = &item.candidate;
            if let Some(mirror) = item.mirror.as_ref() {
                if rejected_pairs.contains(&mirror.pair_id) {
                    continue;
                }
                if !admitted_pairs.contains(&mirror.pair_id) {
                    let members = pair_members
                        .get(&mirror.pair_id)
                        .map(Vec::as_slice)
                        .unwrap_or_default();
                    let pair_seen = members.iter().any(|member| {
                        self.counterfactual
                            .seen_admission_exploration_ids
                            .contains(&member.compatibility_id)
                    });
                    if !pair_is_valid(members)
                        || pair_seen
                        || seen_count.saturating_add(members.len()) > seen_limit
                        || lane_pending_orders
                            .saturating_add(lane_open_positions)
                            .saturating_add(members.len())
                            > lane_capacity
                    {
                        rejected_pairs.insert(mirror.pair_id.clone());
                        continue;
                    }
                    admitted_pairs.insert(mirror.pair_id.clone());
                    self.counterfactual.admission_exploration_pairs_submitted = self
                        .counterfactual
                        .admission_exploration_pairs_submitted
                        .saturating_add(1);
                }
            } else {
                if seen_count >= seen_limit
                    || lane_pending_orders + lane_open_positions >= lane_capacity
                    || already_seen
                {
                    continue;
                }
                if item.lane == CounterfactualLane::AdmissionExploration
                    && (candidate.max_loss_micros <= 0
                        || !item.entry_evidence.liquidity_score.is_finite()
                        || item.entry_evidence.liquidity_score < 0.0
                        || item.entry_evidence.fill_uncertainty_micros < 0)
                {
                    continue;
                }
            }
            match item.lane {
                CounterfactualLane::Compatibility => {
                    self.counterfactual
                        .seen_compatibility_ids
                        .insert(item.compatibility_id.clone());
                }
                CounterfactualLane::AdmissionExploration => {
                    self.counterfactual
                        .seen_admission_exploration_ids
                        .insert(item.compatibility_id.clone());
                }
            }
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
                    "research-counterfactual/{}/{}/{}",
                    item.lane.label(),
                    item.compatibility_id,
                    at
                )),
                at,
                1,
                limit,
                15_000,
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
                    lane: item.lane,
                    entry_evidence: item.entry_evidence.clone(),
                    mirror: item.mirror.clone(),
                    fixed_exit_at: item.mirror.as_ref().map(|_| {
                        at + ChronoDuration::seconds(i64::from(MIRROR_FINAL_HORIZON_SECONDS))
                    }),
                    mirror_started_at: item.mirror.as_ref().map(|_| at),
                    events: Vec::new(),
                },
            );
            match item.lane {
                CounterfactualLane::Compatibility => {
                    self.counterfactual.submitted = self.counterfactual.submitted.saturating_add(1);
                }
                CounterfactualLane::AdmissionExploration => {
                    self.counterfactual.admission_exploration_submitted = self
                        .counterfactual
                        .admission_exploration_submitted
                        .saturating_add(1);
                }
            }
            self.consume_counterfactual_events(events)?;
        }
        Ok(())
    }

    fn abort_incomplete_mirror_pair(&mut self, pair_id: &str) {
        let order_ids = self
            .counterfactual
            .orders
            .iter()
            .filter(|(_, order)| {
                order
                    .mirror
                    .as_ref()
                    .is_some_and(|mirror| mirror.pair_id == pair_id)
            })
            .map(|(order_id, _)| *order_id)
            .collect::<Vec<_>>();
        let position_ids = self
            .counterfactual
            .positions
            .iter()
            .filter(|(_, state)| {
                state
                    .mirror
                    .as_ref()
                    .is_some_and(|mirror| mirror.pair_id == pair_id)
            })
            .map(|(position_id, _)| position_id.clone())
            .collect::<Vec<_>>();
        for position_id in position_ids {
            self.counterfactual.positions.remove(&position_id);
            let _ = self.counterfactual.manager.forget(&position_id);
        }
        let censored_arms = order_ids.len();
        for order_id in order_ids {
            self.counterfactual.orders.remove(&order_id);
            self.counterfactual.opened_orders.remove(&order_id);
        }
        self.counterfactual
            .pending_mirror_checkpoints
            .retain(|key, _| !key.starts_with(&format!("{pair_id}|")));
        self.counterfactual.filled_mirror_pair_ids.remove(pair_id);
        self.counterfactual.admission_exploration_censored = self
            .counterfactual
            .admission_exploration_censored
            .saturating_add(u64::try_from(censored_arms).unwrap_or(u64::MAX));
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
                if let Some(pair_id) = order.mirror.as_ref().map(|mirror| mirror.pair_id.clone()) {
                    self.abort_incomplete_mirror_pair(&pair_id);
                } else {
                    self.counterfactual.orders.remove(&order_id);
                }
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
            let policy_version = match order.lane {
                CounterfactualLane::Compatibility => COUNTERFACTUAL_POLICY_VERSION,
                CounterfactualLane::AdmissionExploration => ADMISSION_EXPLORATION_POLICY_VERSION,
            };
            let paired_mirror = order.mirror.is_some();
            let policy = PositionPolicy {
                policy_version: policy_version.to_owned(),
                profit_target_return_on_risk: (!paired_mirror).then_some(0.30),
                stop_loss_return_on_risk: (!paired_mirror).then_some(-0.20),
                stop_return_reference: ReturnReference::TotalAfterCost,
                absolute_stop_loss_return_on_risk: None,
                invalidation: None,
                time_exit_at: (!paired_mirror).then_some(
                    opened_at
                        + match order.lane {
                            CounterfactualLane::Compatibility => ChronoDuration::minutes(15),
                            CounterfactualLane::AdmissionExploration => ChronoDuration::seconds(
                                i64::from(order.entry_evidence.horizon_seconds.clamp(30, 300)),
                            ),
                        },
                ),
                // The position manager's unconditional deadline is used for the paired lab so
                // both arms close from the first common mark at or after the shared horizon.
                expiration_exit_at: order.fixed_exit_at,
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
                    lane: order.lane,
                    entry_evidence: order.entry_evidence.clone(),
                    mirror: order.mirror.clone(),
                    mirror_started_at: order.mirror_started_at,
                    observed_mirror_horizons: BTreeSet::new(),
                    last_manager_second: None,
                },
            );
            if let Some(mirror) = order.mirror.as_ref() {
                let filled_arms = self
                    .counterfactual
                    .positions
                    .values()
                    .filter(|state| {
                        state
                            .mirror
                            .as_ref()
                            .is_some_and(|item| item.pair_id == mirror.pair_id)
                    })
                    .count();
                if filled_arms == 2
                    && self
                        .counterfactual
                        .filled_mirror_pair_ids
                        .insert(mirror.pair_id.clone())
                {
                    self.counterfactual.admission_exploration_pairs_filled = self
                        .counterfactual
                        .admission_exploration_pairs_filled
                        .saturating_add(1);
                }
            }
            match order.lane {
                CounterfactualLane::Compatibility => {
                    self.counterfactual.filled = self.counterfactual.filled.saturating_add(1);
                }
                CounterfactualLane::AdmissionExploration => {
                    self.counterfactual.admission_exploration_filled = self
                        .counterfactual
                        .admission_exploration_filled
                        .saturating_add(1);
                }
            }
        }
        Ok(())
    }

    fn observe_mirror_checkpoint_arm(
        &mut self,
        mirror: &MirrorPairMetadata,
        horizon_seconds: u32,
        arm: PendingMirrorArmOutcome,
    ) {
        let checkpoint_key = format!("{}|{horizon_seconds}", mirror.pair_id);
        let pending = self
            .counterfactual
            .pending_mirror_checkpoints
            .entry(checkpoint_key.clone())
            .or_default();
        match mirror.role {
            MirrorPairRole::Primary => pending.primary = Some(arm),
            MirrorPairRole::Mirror => pending.mirror = Some(arm),
        }
        if pending.primary.is_some() && pending.mirror.is_some() {
            let completed_pair = self
                .counterfactual
                .pending_mirror_checkpoints
                .remove(&checkpoint_key)
                .expect("completed mirror checkpoint remains present");
            self.counterfactual
                .online_exploration_learner
                .observe_pair_checkpoint(
                    completed_pair
                        .primary
                        .as_ref()
                        .expect("completed checkpoint has primary arm"),
                    completed_pair
                        .mirror
                        .as_ref()
                        .expect("completed checkpoint has mirror arm"),
                    horizon_seconds,
                );
        }
    }

    #[allow(clippy::cast_precision_loss)]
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
            let health = if (0..=8_000).contains(&age_ms) {
                MarkHealth::Healthy
            } else {
                MarkHealth::Stale
            };
            let due_mirror_checkpoints = if health == MarkHealth::Healthy {
                state
                    .mirror
                    .as_ref()
                    .zip(state.mirror_started_at)
                    .map_or_else(Vec::new, |(mirror, started_at)| {
                        let elapsed_seconds = (at - started_at).num_seconds().max(0);
                        let pnl_micros = state
                            .position
                            .entry_cash_flow_micros
                            .saturating_add(close_cash_flow_micros)
                            .saturating_sub(state.position.exit_fees_micros);
                        let return_on_risk = pnl_micros as f64
                            / state.position.root_maximum_loss_micros.max(1) as f64;
                        MIRROR_CHECKPOINT_HORIZONS_SECONDS
                            .into_iter()
                            .filter(|horizon| {
                                elapsed_seconds >= i64::from(*horizon)
                                    && !state.observed_mirror_horizons.contains(horizon)
                            })
                            .map(|horizon| {
                                (
                                    horizon,
                                    mirror.clone(),
                                    PendingMirrorArmOutcome {
                                        symbol: state.position.symbol.clone(),
                                        regime: state.entry_evidence.regime.clone(),
                                        profile: state.entry_evidence.profile.clone(),
                                        realized_pnl_micros: pnl_micros,
                                        realized_return_on_risk: return_on_risk,
                                    },
                                )
                            })
                            .collect()
                    })
            } else {
                Vec::new()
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
            {
                let state = self
                    .counterfactual
                    .positions
                    .get_mut(&position_id)
                    .context("counterfactual position disappeared during mark")?;
                state.position = update.position.clone();
                state.last_manager_second = Some(at.timestamp());
                for (horizon, _, _) in &due_mirror_checkpoints {
                    state.observed_mirror_horizons.insert(*horizon);
                }
            }
            for (horizon, mirror, arm) in due_mirror_checkpoints {
                self.observe_mirror_checkpoint_arm(&mirror, horizon, arm);
            }
            let state = self
                .counterfactual
                .positions
                .get_mut(&position_id)
                .context("counterfactual position disappeared after mirror checkpoint")?;
            if state.position.status == PositionStatus::Closed {
                let pnl = update.decision.after_cost_pnl_micros;
                let lane = state.lane;
                let outcome = CounterfactualTradeOutcome {
                    schema_version: 2,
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
                    policy_version: match lane {
                        CounterfactualLane::Compatibility => COUNTERFACTUAL_POLICY_VERSION,
                        CounterfactualLane::AdmissionExploration => {
                            ADMISSION_EXPLORATION_POLICY_VERSION
                        }
                    }
                    .to_owned(),
                    sampling_policy: state.sampling.sampling_policy_version.clone(),
                    sampling: state.sampling.clone(),
                    lane,
                    entry_evidence: state.entry_evidence.clone(),
                    mirror: state.mirror.clone(),
                    authority: COUNTERFACTUAL_AUTHORITY.to_owned(),
                };
                match lane {
                    CounterfactualLane::Compatibility => {
                        self.counterfactual.pending_outcomes.push(outcome);
                        self.counterfactual.completed =
                            self.counterfactual.completed.saturating_add(1);
                    }
                    CounterfactualLane::AdmissionExploration => {
                        // The terminal arm lesson is incorporated immediately into compact RAM
                        // statistics. Pair comparisons are already learned at synchronized
                        // checkpoints above, so the raw terminal outcome is never retained.
                        self.counterfactual
                            .online_exploration_learner
                            .observe(&outcome);
                        self.counterfactual.admission_exploration_completed = self
                            .counterfactual
                            .admission_exploration_completed
                            .saturating_add(1);
                    }
                }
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
            let _ = self.counterfactual.manager.forget(&position_id);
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
            let _ = self.counterfactual.manager.forget(&position_id);
            let outcome = CounterfactualTradeOutcome {
                schema_version: 2,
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
                policy_version: match state.lane {
                    CounterfactualLane::Compatibility => COUNTERFACTUAL_POLICY_VERSION,
                    CounterfactualLane::AdmissionExploration => {
                        ADMISSION_EXPLORATION_POLICY_VERSION
                    }
                }
                .to_owned(),
                sampling_policy: state.sampling.sampling_policy_version.clone(),
                sampling: state.sampling,
                lane: state.lane,
                entry_evidence: state.entry_evidence,
                mirror: state.mirror,
                authority: COUNTERFACTUAL_AUTHORITY.to_owned(),
            };
            match state.lane {
                CounterfactualLane::Compatibility => {
                    self.counterfactual.pending_outcomes.push(outcome);
                    self.counterfactual.censored = self.counterfactual.censored.saturating_add(1);
                }
                CounterfactualLane::AdmissionExploration => {
                    if let Some(mirror) = outcome.mirror.as_ref() {
                        self.counterfactual
                            .pending_mirror_checkpoints
                            .retain(|key, _| !key.starts_with(&format!("{}|", mirror.pair_id)));
                        self.counterfactual
                            .filled_mirror_pair_ids
                            .remove(&mirror.pair_id);
                    }
                    self.counterfactual
                        .online_exploration_learner
                        .raw_outcomes_discarded = self
                        .counterfactual
                        .online_exploration_learner
                        .raw_outcomes_discarded
                        .saturating_add(1);
                    self.counterfactual.admission_exploration_censored = self
                        .counterfactual
                        .admission_exploration_censored
                        .saturating_add(1);
                }
            }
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
        self.last_rejection = Some(reason.to_owned());
        let count = self
            .selection_rejections
            .entry(reason.to_owned())
            .or_default();
        *count = count.saturating_add(1);
    }

    fn submit_published_candidate(&mut self, symbol: &str, candidate_id: &str) -> Result<String> {
        let snapshot = self
            .proposal_book
            .get(symbol)
            .cloned()
            .context("NO_PUBLISHED_SIM_PROPOSAL")?;
        if !snapshot
            .evaluations
            .iter()
            .any(|evaluation| evaluation.candidate.candidate_id.to_string() == candidate_id)
        {
            bail!("UNKNOWN_CANDIDATE");
        }
        let selected_before = self.selected_orders;
        self.last_rejection = None;
        self.forced_candidate_id = Some(candidate_id.to_owned());
        let result = self.consider(
            symbol,
            snapshot.probability_up,
            &snapshot.evaluations,
            snapshot.forecast_accepted,
            &snapshot.advised_kinds,
            snapshot.horizon_seconds,
            snapshot.run_state,
        );
        self.forced_candidate_id = None;
        result?;
        if self.selected_orders == selected_before {
            bail!(
                "{}",
                self.last_rejection
                    .as_deref()
                    .unwrap_or("CANDIDATE_NOT_ELIGIBLE")
            );
        }
        Ok(format!(
            "SIM candidate {candidate_id} submitted for {symbol}; broker write stays NONE"
        ))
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

    fn apply_fast_wave_management(
        &mut self,
        trigger: &HotTrigger,
        forecast: Option<&WaveForecast>,
    ) -> Result<Vec<String>> {
        // TRIGGER_RELEASED only resets the ignition detector. Open SIM positions stay
        // under the position manager, one-shot loss protection, and compiled stops.
        let mut position_ids = Vec::new();
        if let Some(forecast) = forecast {
            let continuation = forecast.continuation_at(30).unwrap_or_default();
            let reversal = WaveForecast::probability_at(&forecast.reversal, 30).unwrap_or_default();
            let exhaustion =
                WaveForecast::probability_at(&forecast.exhaustion, 30).unwrap_or_default();
            let mut intel_updates = Vec::new();
            for (position_id, state) in &self.positions {
                let Some(wave_id) = state.wave_id else {
                    continue;
                };
                if state.position.status == PositionStatus::Closed
                    || state.position.symbol != trigger.symbol
                    || position_ids.contains(position_id)
                {
                    continue;
                }
                let health = WaveHealth {
                    wave_id,
                    observed_at: trigger.observed_at,
                    wave_strength: (forecast.confidence * 100.0).clamp(0.0, 100.0),
                    continuation_probability: continuation,
                    remaining_mfe_bps: forecast.expected_remaining_mfe_bps,
                    reversal_probability: reversal,
                    flow_persistence: if trigger.score.abs() >= 1.0 {
                        FlowPersistence::High
                    } else if trigger.score.abs() >= 0.35 {
                        FlowPersistence::Stable
                    } else {
                        FlowPersistence::Falling
                    },
                    exhaustion_probability: exhaustion,
                    regime_intact: !matches!(
                        forecast.state,
                        tasty6_wave::WaveState::ExhaustionUp
                            | tasty6_wave::WaveState::ExhaustionDown
                            | tasty6_wave::WaveState::ReversalUp
                            | tasty6_wave::WaveState::ReversalDown
                            | tasty6_wave::WaveState::Terminated
                    ),
                    source_forecast_version: forecast.forecast_version.clone(),
                };
                let decision = manage_wave_position(
                    &WaveManagerInput {
                        opened_at: state.position.opened_at,
                        now: trigger.observed_at,
                        health: &health,
                        risk_conditions: &[],
                    },
                    &WaveManagerPolicy::default(),
                )?;
                intel_updates.push((
                    position_id.clone(),
                    IntelWave {
                        continuation,
                        remaining_mfe_bps: forecast.expected_remaining_mfe_bps,
                        reversal,
                        exhaustion,
                        regime_intact: health.regime_intact,
                        risk_exit: decision.risk_exit,
                    },
                    decision.risk_exit,
                ));
                if decision.risk_exit {
                    position_ids.push(position_id.clone());
                }
            }
            for (position_id, intel_wave, risk_exit) in intel_updates {
                if let Some(runtime) = self.positions.get_mut(&position_id) {
                    runtime.intel_wave = Some(intel_wave);
                    runtime.wave_risk_exit = risk_exit;
                }
            }
        }
        for position_id in &position_ids {
            self.forced_position_ids.insert(position_id.clone());
        }
        if !position_ids.is_empty() || forecast.is_some() {
            self.mark_open_positions(trigger.observed_at)?;
            self.forced_position_ids.retain(|position_id| {
                self.positions
                    .get(position_id)
                    .is_some_and(|state| state.position.status != PositionStatus::Closed)
            });
        }
        Ok(position_ids)
    }

    fn apply_loss_protection(
        &mut self,
        trigger: &HotTrigger,
    ) -> Result<Option<LossProtectionClosure>> {
        let direction = trigger.action.direction();
        if direction == WaveDirection::None {
            return Ok(None);
        }
        let candidate = self
            .positions
            .iter()
            .find(|(_, state)| {
                state.position.status != PositionStatus::Closed
                    && state.position.leg_phase != LegPhase::ResidualLong
                    && state.position.symbol == trigger.symbol
                    && state
                        .structure_kind
                        .is_some_and(|kind| spread_wave_direction(kind) != direction)
                    && state.loss_protection.as_ref().is_some_and(|protection| {
                        protection.generation == 0
                            && protection.reversals_used < protection.maximum_reversals
                            && protection.state == LossProtectionState::Eligible
                    })
            })
            .map(|(position_id, state)| {
                (
                    position_id.clone(),
                    state.loss_protection.clone().expect("filtered protection"),
                )
            });
        let Some((position_id, mut protection)) = candidate else {
            return Ok(None);
        };
        self.forced_position_ids.insert(position_id.clone());
        self.forced_protection_exits
            .insert(position_id.clone(), ProtectionExitReason::LossReversal);
        self.mark_open_positions(trigger.observed_at)?;
        self.forced_position_ids.remove(&position_id);
        self.forced_protection_exits.remove(&position_id);
        let Some(state) = self.positions.get_mut(&position_id) else {
            return Ok(None);
        };
        if state.position.status != PositionStatus::Closed {
            return Ok(None);
        }
        let original_realized_pnl_micros = state
            .latest
            .as_ref()
            .map_or(0, |update| update.decision.after_cost_pnl_micros);
        protection.state = LossProtectionState::ReversalRequested;
        protection.original_realized_pnl_micros = original_realized_pnl_micros;
        protection.recovery_target_pnl_micros =
            loss_protection_recovery_target(protection.root_maximum_loss_micros);
        state.loss_protection = Some(protection.clone());
        Ok(Some(LossProtectionClosure {
            parent_position_id: position_id,
            protection,
            original_realized_pnl_micros,
        }))
    }

    fn finalize_loss_protection_attempt(
        &mut self,
        closure: &LossProtectionClosure,
        submitted: bool,
    ) -> Option<LossProtectionState> {
        if let Some(state) = self.positions.get_mut(&closure.parent_position_id)
            && let Some(protection) = state.loss_protection.as_mut()
        {
            protection.reversals_used = protection.maximum_reversals;
            if !submitted {
                protection.state = LossProtectionState::Flattened;
            } else if !matches!(
                protection.state,
                LossProtectionState::Reversed | LossProtectionState::Flattened
            ) {
                // Submission is not a fill. Keep the closed root pending until execution evidence
                // proves that the replacement filled or terminated without a fill.
                protection.state = LossProtectionState::ReversalRequested;
            }
            return Some(protection.state);
        }
        None
    }

    fn settle_loss_protection_reversal(&mut self, reversal: &RuntimeLossProtection, filled: bool) {
        if reversal.generation != 1 {
            return;
        }
        let Some(parent_position_id) = reversal.parent_position_id.as_deref() else {
            return;
        };
        let Some(parent) = self.positions.get_mut(parent_position_id) else {
            return;
        };
        let Some(protection) = parent.loss_protection.as_mut() else {
            return;
        };
        if protection.reversal_chain_id != reversal.reversal_chain_id
            || protection.root_position_id != reversal.root_position_id
        {
            return;
        }
        protection.reversals_used = protection.maximum_reversals;
        protection.state = if filled {
            LossProtectionState::Reversed
        } else {
            LossProtectionState::Flattened
        };
    }

    fn prune_archived_closed_positions(&mut self) -> usize {
        let closed = self
            .positions
            .iter()
            .filter(|(_, state)| {
                state.position.status == PositionStatus::Closed
                    && !state.loss_protection.as_ref().is_some_and(|protection| {
                        protection.state == LossProtectionState::ReversalRequested
                    })
            })
            .map(|(position_id, state)| (position_id.clone(), state.position.candidate_id))
            .collect::<Vec<_>>();
        let closed_candidates = closed
            .iter()
            .map(|(_, candidate_id)| *candidate_id)
            .collect::<BTreeSet<_>>();
        for (position_id, _) in &closed {
            self.positions.remove(position_id);
            let _ = self.manager.forget(position_id);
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
                let loss_protection = order.loss_protection.clone();
                let symbol = order.symbol.clone();
                self.pending_symbols.remove(&symbol);
                self.last_selected_at.remove(&symbol);
                if execution.filled_quantity == 0 {
                    self.selected_orders = self.selected_orders.saturating_sub(1);
                }
                if let Some(protection) = loss_protection.as_ref() {
                    self.settle_loss_protection_reversal(protection, false);
                }
                continue;
            }
            if execution.state != OrderState::Filled || !self.opened_orders.insert(order_id) {
                continue;
            }
            let opened_at = order
                .events
                .last()
                .map_or_else(Utc::now, |event| event.occurred_at);
            let trade = &self.forecast_trade_policy;
            let hold = if order.loss_protection.is_some() {
                forecast_hold_seconds(order.horizon_seconds, trade).max(600)
            } else if order.wave_id.is_some() {
                forecast_hold_seconds(order.horizon_seconds, trade).min(600)
            } else {
                forecast_hold_seconds(order.horizon_seconds, trade)
            };
            let policy = position_policy_for_candidate(trade, &order.candidate, opened_at, hold);
            let mut position = simulated_position_from_fill(
                &execution,
                &order.candidate,
                opened_at,
                &policy.policy_version,
            )?;
            if let Some(template_id) = order.template_id.clone() {
                position.template_id = Some(template_id);
            }
            let (initial_close_cash_flow, _) = position_close_cash_flow(&position, &self.quotes)
                .context("filled SIM position has no conservative entry-liquidation mark")?;
            let initial_pnl = position
                .entry_cash_flow_micros
                .checked_add(initial_close_cash_flow)
                .and_then(|value| value.checked_sub(position.exit_fees_micros))
                .context("entry-liquidation baseline overflowed")?;
            position.entry_liquidation_pnl_micros = Some(initial_pnl);
            self.manager.open(position.clone(), policy.clone())?;
            self.total_fees_micros = self
                .total_fees_micros
                .saturating_add(execution.commission_and_fees_micros);
            let mut filled_loss_protection = order.loss_protection.clone();
            if let Some(protection) = filled_loss_protection.as_mut()
                && protection.generation == 1
            {
                protection.state = LossProtectionState::Reversed;
            }
            let reversal_to_settle = filled_loss_protection
                .as_ref()
                .filter(|protection| protection.generation == 1)
                .cloned();
            self.positions.insert(
                position.position_id.clone(),
                RuntimePositionEvidence {
                    position,
                    policy,
                    latest: None,
                    history: VecDeque::new(),
                    probability_target: order.evaluation.probability_target,
                    probability_stop: order.evaluation.probability_stop,
                    scenario_updated_at: opened_at,
                    last_manager_second: None,
                    management_blocked_since: None,
                    structure_kind: Some(order.candidate.kind),
                    invalid_forecast_marks: 0,
                    forecast_valid_seen: false,
                    stop_loss_marks: 0,
                    wave_id: order.wave_id,
                    exit_spread_cost_micros: None,
                    loss_protection: filled_loss_protection,
                    intel_wave: None,
                    wave_risk_exit: false,
                    package_breach_marks: 0,
                },
            );
            self.pending_symbols.remove(&order.symbol);
            self.filled_orders = self.filled_orders.saturating_add(1);
            self.increment_funnel("FILLED", 1);
            if let Some(protection) = reversal_to_settle.as_ref() {
                self.settle_loss_protection_reversal(protection, true);
            }
        }
        Ok(())
    }

    #[allow(clippy::cast_precision_loss)]
    fn mark_open_positions(&mut self, at: DateTime<Utc>) -> Result<()> {
        let open_ids = self
            .positions
            .iter()
            .filter(|(_, state)| state.position.status != PositionStatus::Closed)
            .map(|(position_id, _)| position_id.clone())
            .collect::<Vec<_>>();
        for position_id in open_ids {
            let externally_forced = self.forced_position_ids.contains(&position_id);
            let requested_protection_exit = self.forced_protection_exits.get(&position_id).copied();
            let snapshot = {
                let Some(state) = self.positions.get(&position_id) else {
                    continue;
                };
                (
                    state.last_manager_second,
                    state.position.clone(),
                    state.structure_kind,
                    state.latest.as_ref().map(|prior| prior.decision.action),
                )
            };
            let (last_manager_second, position, structure_kind, prior_action) = snapshot;
            // Position decisions need prompt marks, but evaluating on every market event creates
            // no additional decision quality and amplifies both CPU and evidence storage. One
            // authoritative decision per position/second is sufficient for this SIM policy.
            if !externally_forced && last_manager_second == Some(at.timestamp()) {
                continue;
            }
            let Some((close_cash_flow_micros, source_timestamp)) =
                position_close_cash_flow(&position, &self.quotes)
            else {
                continue;
            };
            let close_spread_cost_micros =
                position_close_spread_cost_micros(&position, &self.quotes);
            let underlying_price_micros = self
                .underlying_prices
                .get(&position.symbol)
                .copied()
                .unwrap_or_default();
            if underlying_price_micros <= 0 {
                continue;
            }
            let age_ms = (at - source_timestamp).num_milliseconds();
            let health = if (0..=8_000).contains(&age_ms) {
                MarkHealth::Healthy
            } else {
                MarkHealth::Stale
            };
            let forecast_invalid = match self.forecast_gates.get(&position.symbol) {
                Some((false, _)) => true,
                Some((true, kinds)) => {
                    structure_kind.is_some_and(|kind| !kinds.is_empty() && !kinds.contains(&kind))
                }
                None => false,
            };
            let grace_seconds = self.forecast_trade_policy.invalidation_grace_seconds;
            let marks_needed = self.forecast_trade_policy.invalidation_marks;
            let in_invalidation_grace = (at - position.opened_at).num_seconds() < grace_seconds;
            let pnl_micros = position
                .entry_cash_flow_micros
                .saturating_add(close_cash_flow_micros)
                .saturating_sub(position.exit_fees_micros);
            let return_on_risk = pnl_micros as f64 / position.maximum_loss_micros.max(1) as f64;
            let (signal_valid, confirm_stop) = {
                let state = self
                    .positions
                    .get_mut(&position_id)
                    .context("runtime position disappeared during mark")?;
                let protection_owns_exit =
                    state.loss_protection.as_ref().is_some_and(|protection| {
                        protection.generation == 0
                            && protection.reversals_used < protection.maximum_reversals
                            && matches!(
                                protection.state,
                                LossProtectionState::Primed
                                    | LossProtectionState::LossWatch
                                    | LossProtectionState::Eligible
                            )
                    });
                let signal_valid = if !forecast_invalid {
                    state.forecast_valid_seen = true;
                    state.invalid_forecast_marks = 0;
                    Some(true)
                } else if in_invalidation_grace
                    || !state.forecast_valid_seen
                    || protection_owns_exit
                {
                    // Grace, a never-reconfirmed forecast, and a primed one-shot reversal leave
                    // the thesis to stop / reversal / time. Invalidation only arms after a
                    // post-fill valid mark, then a later flip, when protection is not in charge.
                    state.invalid_forecast_marks = 0;
                    Some(true)
                } else {
                    state.invalid_forecast_marks = state.invalid_forecast_marks.saturating_add(1);
                    if state.invalid_forecast_marks >= marks_needed {
                        Some(false)
                    } else {
                        Some(true)
                    }
                };
                let package_breach = package_short_breached(
                    &state.position,
                    state.structure_kind,
                    underlying_price_micros,
                );
                if health == MarkHealth::Healthy && package_breach {
                    state.package_breach_marks = state.package_breach_marks.saturating_add(1);
                } else if !package_breach {
                    state.package_breach_marks = 0;
                }
                let signal_valid = if state.package_breach_marks >= 2 {
                    Some(false)
                } else {
                    signal_valid
                };
                let stop_return_on_risk = match state.policy.stop_return_reference {
                    ReturnReference::TotalAfterCost => Some(return_on_risk),
                    ReturnReference::EntryLiquidation => state
                        .position
                        .entry_liquidation_pnl_micros
                        .map(|reference_pnl| {
                            return_on_risk
                                - reference_pnl as f64
                                    / state.position.maximum_loss_micros.max(1) as f64
                        }),
                };
                if health == MarkHealth::Healthy
                    && let Some(protection) = state.loss_protection.as_mut()
                    && protection.generation == 0
                    && protection.reversals_used < protection.maximum_reversals
                    && matches!(
                        protection.state,
                        LossProtectionState::Primed
                            | LossProtectionState::LossWatch
                            | LossProtectionState::Eligible
                    )
                    && let Some(adverse_return) = stop_return_on_risk
                {
                    protection.latest_adverse_excursion_return_on_risk = Some(adverse_return);
                    if adverse_return <= LOSS_PROTECTION_TRIGGER_RETURN_ON_RISK {
                        protection.loss_marks = protection.loss_marks.saturating_add(1);
                        if protection.loss_marks >= LOSS_PROTECTION_CONFIRM_MARKS {
                            protection.state = LossProtectionState::Eligible;
                            protection.activated_at.get_or_insert(at);
                            protection
                                .activated_loss_return_on_risk
                                .get_or_insert(adverse_return);
                        } else {
                            protection.state = LossProtectionState::LossWatch;
                        }
                    } else if adverse_return > LOSS_PROTECTION_RELEASE_RETURN_ON_RISK {
                        protection.loss_marks = 0;
                        protection.state = LossProtectionState::Primed;
                        protection.activated_at = None;
                        protection.activated_loss_return_on_risk = None;
                    } else if adverse_return <= LOSS_PROTECTION_WATCH_RETURN_ON_RISK {
                        protection.loss_marks = 0;
                        protection.state = LossProtectionState::LossWatch;
                    }
                }
                // Entry friction is captured in the immutable post-fill baseline, so ordinary
                // adverse movement no longer needs the 90-second forecast-invalidation grace.
                // Two consecutive one-second marks still suppress single-tick quote noise.
                let confirm_stop = if state
                    .policy
                    .stop_loss_return_on_risk
                    .zip(stop_return_on_risk)
                    .is_some_and(|(threshold, observed)| observed <= threshold)
                {
                    state.stop_loss_marks = state.stop_loss_marks.saturating_add(1);
                    state.stop_loss_marks >= 2
                } else {
                    state.stop_loss_marks = 0;
                    false
                };
                (signal_valid, confirm_stop)
            };
            let recovery_exit = self.positions.get(&position_id).is_some_and(|state| {
                state.loss_protection.as_ref().is_some_and(|protection| {
                    protection.generation == 1
                        && protection
                            .original_realized_pnl_micros
                            .saturating_add(pnl_micros)
                            >= protection.recovery_target_pnl_micros
                })
            });
            let protection_exit = requested_protection_exit
                .or(recovery_exit.then_some(ProtectionExitReason::ChainRecovery));
            let force_close = externally_forced || recovery_exit;
            let split_capacity_available = self
                .selected_orders
                .saturating_add(self.reserved_loss_protection_orders())
                .saturating_add(2)
                <= self.execution_policy.maximum_daily_selected_orders
                && position.leg_phase == LegPhase::Vertical
                && position.legs.len() == 2
                && !position.split_attempted;
            let continuation_intact = self
                .positions
                .get(&position_id)
                .is_some_and(|state| state.wave_id.is_some() && !externally_forced);
            let legs = position_leg_marks(&position, &self.quotes, at).unwrap_or_default();
            let mark = PositionMark {
                position_id: position_id.clone(),
                snapshot_id: SnapshotId::derived(&format!("position-mark/{position_id}/{at}")),
                marked_at: at,
                source_timestamp,
                close_cash_flow_micros,
                exit_fees_micros: position.exit_fees_micros,
                underlying_price_micros,
                health,
                signal_valid,
                portfolio_risk_exit: force_close && protection_exit.is_none(),
                protection_exit,
                confirm_stop,
                legs,
                continuation_intact,
                split_capacity_available,
                intel_wave: self
                    .positions
                    .get(&position_id)
                    .and_then(|state| state.intel_wave.clone()),
                long_strike_micros: position
                    .legs
                    .iter()
                    .find(|leg| leg.side == LegSide::Long)
                    .map(|leg| leg.strike_micros),
                short_strike_micros: position
                    .legs
                    .iter()
                    .find(|leg| leg.side == LegSide::Short)
                    .map(|leg| leg.strike_micros),
                wave_risk_exit: self
                    .positions
                    .get(&position_id)
                    .is_some_and(|state| state.wave_risk_exit),
            };
            let mut update = self.manager.apply_mark(mark.clone())?;
            if update.decision.action == ManagerAction::CloseShortKeepLong {
                let long_mark = update
                    .mark
                    .legs
                    .iter()
                    .find(|leg| leg.side == LegSide::Long)
                    .map(|leg| leg.liquidation_value_micros);
                let short_close_cash = update
                    .mark
                    .legs
                    .iter()
                    .find(|leg| leg.side == LegSide::Short)
                    .map(|leg| leg.liquidation_value_micros);
                if let (Some(long_mark), Some(short_close_cash)) = (long_mark, short_close_cash)
                    && let Ok(residual) = self.manager.lift_short_to_residual(
                        &position_id,
                        short_close_cash,
                        long_mark,
                    )
                {
                    update.position = residual;
                    self.selected_orders = self.selected_orders.saturating_add(1);
                    self.increment_funnel("SHORT_LIFT_RESIDUAL_LONG", 1);
                    if let Some(state) = self.positions.get_mut(&position_id) {
                        state.loss_protection = None;
                        state.structure_kind = None;
                    }
                }
            }
            let was_open = position.status != PositionStatus::Closed;
            let prior_status = position.status;
            let ui_mark = position_mark_ui(&update);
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
            let closed_transition = was_open && state.position.status == PositionStatus::Closed;
            if closed_transition {
                state.exit_spread_cost_micros = close_spread_cost_micros;
                if let Some(protection) = state.loss_protection.as_mut() {
                    if protection_exit == Some(ProtectionExitReason::ChainRecovery) {
                        protection.state = LossProtectionState::Recovered;
                    } else if protection_exit == Some(ProtectionExitReason::LossReversal)
                        && protection.state != LossProtectionState::ReversalRequested
                    {
                        protection.state = LossProtectionState::Flattened;
                    } else if protection.generation == 1 {
                        protection.state = LossProtectionState::Exhausted;
                    }
                }
                self.closed_pnls.push(update.decision.after_cost_pnl_micros);
            }
            let is_closed = state.position.status == PositionStatus::Closed;
            if closed_transition {
                self.increment_funnel("CLOSED", 1);
            }
            if is_closed {
                self.forced_protection_exits.remove(&position_id);
            }
        }
        Ok(())
    }

    fn refresh_position_scenarios(&mut self, evaluations: &[SpreadEvaluation]) {
        for state in self
            .positions
            .values_mut()
            .filter(|state| state.position.status != PositionStatus::Closed)
        {
            if let Some(evaluation) = evaluations.iter().find(|evaluation| {
                evaluation.candidate.underlying_symbol == state.position.symbol
                    && same_spread_legs(&evaluation.candidate, &state.position)
            }) {
                state.probability_target = evaluation.probability_target;
                state.probability_stop = evaluation.probability_stop;
                state.scenario_updated_at = evaluation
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

    #[allow(clippy::cast_precision_loss, clippy::similar_names)]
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
                let entry_slippage = order
                    .is_some()
                    .then(|| position_entry_slippage_micros(position))
                    .flatten();
                let entry_liquidation_pnl = position.entry_liquidation_pnl_micros;
                let entry_round_trip_spread_cost = entry_liquidation_pnl.and_then(|baseline| {
                    let known_costs = entry_fees?
                        .checked_add(position.exit_fees_micros)?
                        .checked_add(entry_slippage?)?;
                    Some(baseline.saturating_neg().saturating_sub(known_costs).max(0))
                });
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
                let option_pnls = state
                    .history
                    .iter()
                    .filter_map(|mark| mark.unrealized_pnl)
                    .filter_map(optional_dollars_to_micros)
                    .collect::<Vec<_>>();
                let option_mfe_micros = option_pnls.iter().copied().max();
                let option_mae_micros = option_pnls.iter().copied().min();
                let maximum_available_option_pnl_micros =
                    option_mfe_micros.filter(|value| *value > 0);
                let capture_ratio = pnl
                    .zip(maximum_available_option_pnl_micros)
                    .map(|(realized, maximum)| realized as f64 / maximum as f64);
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
                let template_id = position
                    .template_id
                    .clone()
                    .or_else(|| order.and_then(|item| item.template_id.clone()));
                Ok(ResearchTradeProjection {
                    trade_id: position.position_id.clone(),
                    trading_date: self.trading_date.to_string(),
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
                    exit_trigger: latest
                        .and_then(|update| update.decision.trigger)
                        .map(exit_trigger_label)
                        .map(str::to_owned),
                    fees_micros: fees,
                    entry_fees_micros: entry_fees,
                    exit_fees_micros: closed.then_some(position.exit_fees_micros),
                    entry_slippage_micros: entry_slippage,
                    entry_round_trip_spread_cost_micros: entry_round_trip_spread_cost,
                    exit_spread_cost_micros: closed
                        .then_some(state.exit_spread_cost_micros)
                        .flatten(),
                    entry_liquidation_pnl_micros: entry_liquidation_pnl,
                    entry_liquidation_return_on_risk: entry_liquidation_pnl
                        .map(|pnl| pnl as f64 / position.maximum_loss_micros.max(1) as f64),
                    stop_loss_return_on_risk: state.policy.stop_loss_return_on_risk,
                    loss_protection: state.loss_protection.clone(),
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
                    wave_id: state
                        .wave_id
                        .or_else(|| order.and_then(|value| value.wave_id))
                        .map(|value| value.to_string()),
                    trigger_score: order
                        .and_then(|value| value.trade_learning_context.as_ref())
                        .map(|context| context.trigger_score),
                    trigger_persistence_ms: order
                        .and_then(|value| value.trade_learning_context.as_ref())
                        .map(|context| context.trigger_persistence_ms),
                    wave_age_ms: order
                        .and_then(|value| value.trade_learning_context.as_ref())
                        .map(|context| context.wave_age_ms),
                    remaining_move_bps: order
                        .and_then(|value| value.trade_learning_context.as_ref())
                        .map(|context| context.remaining_move_bps),
                    decision_latency_ms: order
                        .and_then(|value| value.trade_learning_context.as_ref())
                        .map(|context| context.decision_latency_ms),
                    expected_pnl_micros: order.map(|value| value.evaluation.expected_pnl_micros),
                    expected_return_on_risk: order
                        .map(|value| value.evaluation.expected_return_on_risk),
                    liquidity_score: order.map(|value| value.candidate.liquidity_score),
                    fill_uncertainty_micros: order
                        .map(|value| value.candidate.fill_uncertainty_micros),
                    option_mfe_micros,
                    option_mae_micros,
                    maximum_available_option_pnl_micros,
                    capture_ratio,
                    exit_mark_age_ms: latest
                        .and_then(|update| i64::try_from(update.decision.mark_age_ms).ok()),
                    source_lag_ms: latest.map(|update| {
                        (update.decision.decided_at - update.mark.source_timestamp)
                            .num_milliseconds()
                            .max(0)
                    }),
                    template_id,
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

    fn research_failure_attribution(trades: &[ResearchTradeProjection]) -> Value {
        let closed = trades
            .iter()
            .filter(|trade| trade.status == "CLOSED")
            .collect::<Vec<_>>();
        let mut exit_causes = BTreeMap::<String, (u64, i64)>::new();
        let mut templates = BTreeMap::<String, (u64, i64)>::new();
        let mut friction_buckets = BTreeMap::<&'static str, (u64, i64)>::new();
        let mut friction_available = 0_u64;
        for trade in &closed {
            let pnl = trade.pnl_micros.unwrap_or_default();
            let cause = trade
                .exit_trigger
                .as_deref()
                .unwrap_or("UNKNOWN")
                .to_owned();
            let cause_entry = exit_causes.entry(cause).or_default();
            cause_entry.0 = cause_entry.0.saturating_add(1);
            cause_entry.1 = cause_entry.1.saturating_add(pnl);
            let template_key = trade
                .template_id
                .clone()
                .unwrap_or_else(|| trade.structure.clone());
            let template_entry = templates.entry(template_key).or_default();
            template_entry.0 = template_entry.0.saturating_add(1);
            template_entry.1 = template_entry.1.saturating_add(pnl);
            if let Some(friction) = trade.entry_liquidation_return_on_risk {
                friction_available = friction_available.saturating_add(1);
                let bucket = if friction <= -0.20 {
                    "AT_OR_BELOW_NEGATIVE_20"
                } else if friction <= -0.10 {
                    "NEGATIVE_20_TO_10"
                } else if friction < 0.0 {
                    "NEGATIVE_10_TO_ZERO"
                } else {
                    "NON_NEGATIVE"
                };
                let bucket_entry = friction_buckets.entry(bucket).or_default();
                bucket_entry.0 = bucket_entry.0.saturating_add(1);
                bucket_entry.1 = bucket_entry.1.saturating_add(pnl);
            }
        }
        let completed = u64::try_from(closed.len()).unwrap_or(u64::MAX);
        let missing_friction = completed.saturating_sub(friction_available);
        let exit_causes = exit_causes
            .into_iter()
            .map(|(cause, (trades, pnl))| {
                json!({"exitCause": cause, "trades": trades, "totalPnlMicros": pnl})
            })
            .collect::<Vec<_>>();
        let friction_buckets = [
            "AT_OR_BELOW_NEGATIVE_20",
            "NEGATIVE_20_TO_10",
            "NEGATIVE_10_TO_ZERO",
            "NON_NEGATIVE",
        ]
        .into_iter()
        .map(|bucket| {
            let (trades, pnl) = friction_buckets.get(bucket).copied().unwrap_or_default();
            json!({"bucket": bucket, "trades": trades, "totalPnlMicros": pnl})
        })
        .collect::<Vec<_>>();
        let sum_optional = |field: fn(&ResearchTradeProjection) -> Option<i64>| {
            trades.iter().filter_map(field).sum::<i64>()
        };
        let count_optional = |field: fn(&ResearchTradeProjection) -> Option<i64>| {
            u64::try_from(trades.iter().filter_map(field).count()).unwrap_or(u64::MAX)
        };
        let protected = trades
            .iter()
            .filter(|trade| trade.loss_protection.is_some())
            .collect::<Vec<_>>();
        let mut protection_chains = BTreeMap::<String, Vec<&ResearchTradeProjection>>::new();
        for &trade in &protected {
            let protection = trade.loss_protection.as_ref().expect("filtered protection");
            protection_chains
                .entry(protection.reversal_chain_id.clone())
                .or_default()
                .push(trade);
        }
        let chain_rows = protection_chains
            .iter()
            .map(|(chain_id, chain)| {
                let pnl = chain
                    .iter()
                    .filter_map(|trade| trade.pnl_micros)
                    .sum::<i64>();
                let reversed = chain.iter().any(|trade| {
                    trade
                        .loss_protection
                        .as_ref()
                        .is_some_and(|protection| protection.generation == 1)
                });
                let recovered = chain.iter().any(|trade| {
                    trade.loss_protection.as_ref().is_some_and(|protection| {
                        protection.generation == 1
                            && protection.state == LossProtectionState::Recovered
                    })
                });
                json!({
                    "chainId": chain_id,
                    "trades": chain.len(),
                    "reversed": reversed,
                    "recovered": recovered,
                    "totalPnlMicros": pnl,
                    "profitable": pnl > 0,
                })
            })
            .collect::<Vec<_>>();
        let reversed_chains = chain_rows
            .iter()
            .filter(|row| row["reversed"] == true)
            .count();
        let recovered_chains = chain_rows
            .iter()
            .filter(|row| row["recovered"] == true)
            .count();
        let profitable_chains = chain_rows
            .iter()
            .filter(|row| row["profitable"] == true)
            .count();
        json!({
            "authority": "OBSERVED_SIM_TRADE_EVIDENCE",
            "completedTrades": completed,
            "byExitCause": exit_causes,
            "byTemplate": templates
                .into_iter()
                .map(|(template_id, (trades, pnl))| {
                    json!({"templateId": template_id, "trades": trades, "totalPnlMicros": pnl})
                })
                .collect::<Vec<_>>(),
            "entryFriction": {
                "availableTrades": friction_available,
                "missingTrades": missing_friction,
                "buckets": friction_buckets,
                "historicalCoverageCaveat": (missing_friction > 0)
                    .then_some("HISTORICAL_ENTRY_FRICTION_NOT_RECORDED")
            },
            "transactionCosts": {
                "entryFeesMicros": sum_optional(|trade| trade.entry_fees_micros),
                "entryFeeObservations": count_optional(|trade| trade.entry_fees_micros),
                "exitFeesMicros": sum_optional(|trade| trade.exit_fees_micros),
                "exitFeeObservations": count_optional(|trade| trade.exit_fees_micros),
                "entrySlippageMicros": sum_optional(|trade| trade.entry_slippage_micros),
                "entrySlippageObservations": count_optional(|trade| trade.entry_slippage_micros),
                "entryRoundTripSpreadCostMicros": sum_optional(|trade| trade.entry_round_trip_spread_cost_micros),
                "entryRoundTripSpreadCostObservations": count_optional(|trade| trade.entry_round_trip_spread_cost_micros),
                "exitSpreadCostMicros": sum_optional(|trade| trade.exit_spread_cost_micros),
                "exitSpreadCostObservations": count_optional(|trade| trade.exit_spread_cost_micros)
            },
            "lossProtection": {
                "policyVersion": LOSS_PROTECTION_POLICY_VERSION,
                "protectedTradeRecords": protected.len(),
                "chains": chain_rows.len(),
                "reversedChains": reversed_chains,
                "recoveredChains": recovered_chains,
                "profitableChains": profitable_chains,
                "chainEvidence": chain_rows,
            }
        })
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
        let total_slippage_micros = trades
            .iter()
            .filter_map(|trade| trade.entry_slippage_micros)
            .sum::<i64>();
        let slippage_observations = trades
            .iter()
            .filter(|trade| trade.entry_slippage_micros.is_some())
            .count();
        let failure_attribution = Self::research_failure_attribution(trades);
        let total_defined_risk_micros = trades
            .iter()
            .map(|trade| trade.maximum_loss_micros)
            .sum::<i64>();
        let source_hash =
            hash_config(&json!({"run_id": run_id, "selected": self.selected_orders}))?;
        let config_hash = hash_config(&json!({
            "selector": "positive_ev_directional_ror5_liquidity40_stop_plus_headroom5_v4",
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
            "failure_attribution": failure_attribution,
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
                "total_slippage_micros": total_slippage_micros,
                "slippage_observations": slippage_observations,
                "total_fees_micros": total_fees_micros
            }]
        }))
    }
}

#[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
fn optional_dollars_to_micros(value: f64) -> Option<i64> {
    let scaled = value * 1_000_000.0;
    (scaled.is_finite() && scaled >= i64::MIN as f64 && scaled <= i64::MAX as f64)
        .then(|| scaled.round() as i64)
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
        if !matches!(
            event.event_type.as_str(),
            "MARKET_QUOTE" | "MARKET_GREEKS" | "MARKET_SUMMARY"
        ) {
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
        let target = match event.event_type.as_str() {
            "MARKET_QUOTE" => &mut history.quotes,
            "MARKET_GREEKS" => &mut history.greeks,
            "MARKET_SUMMARY" => &mut history.summaries,
            _ => return,
        };
        target.push_back(sample);
        trim_live_option_history(target, event.decision_timestamp);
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
        trade: &ForecastTradePolicy,
        trade_learner_shadow: Option<&TradeMultiLearnerArtifact>,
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
        let policy = OptionModelPolicy::live_sim();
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
            if !matches!(
                freshness.authority,
                ModelAuthority::Fresh | ModelAuthority::ResearchOnlyStale
            ) {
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
                days_to_expiration: contract.days_to_expiration,
                right: contract.right,
                strike_micros: dollars_to_micros(contract.strike)?,
                bid_micros: dollars_to_micros(bid)?,
                ask_micros: dollars_to_micros(ask)?,
                multiplier: 100,
                liquidity_score: live_liquidity_score(bid, ask),
                delta: Some(snapshot.delta).filter(|value| value.is_finite()),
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
        let exit_policy = live_sim_exit_policy(projection, trade);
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
        let forecast_accepted = forecast_is_accepted(projection);
        let advised_kinds = structure_advice_spread_kinds(projection);
        let generation_started = Instant::now();
        let generated = if forecast_accepted && !advised_kinds.is_empty() {
            generate_spreads(
                prediction_id,
                snapshot_id,
                &quotes,
                &SpreadGenerationConfig {
                    enabled_kinds: advised_kinds,
                    maximum_width_micros: 10_000_000,
                    maximum_loss_micros: 1_000_000_000,
                    maximum_leg_quote_width_micros: 2_000_000,
                    minimum_liquidity_score: 20.0,
                    entry_fee_micros_per_leg: LIVE_OPTION_ENTRY_FEE_MICROS,
                    exit_fee_micros_per_leg: LIVE_OPTION_EXIT_FEE_MICROS,
                    maximum_candidates: 128,
                    generator_version: "live_structure_generator_v2".to_owned(),
                    cost_policy_version: "live_read_only_quote_costs_v1".to_owned(),
                    underlying_price_micros: dollars_to_micros(projection.underlying_price).ok(),
                },
            )
            .unwrap_or_else(|_| CandidateGenerationResult {
                candidates: Vec::new(),
                rejections: Vec::new(),
                truncated: false,
            })
        } else {
            CandidateGenerationResult {
                candidates: Vec::new(),
                rejections: Vec::new(),
                truncated: false,
            }
        };
        let fast_generated = generate_spreads(
            prediction_id,
            snapshot_id,
            &quotes,
            &SpreadGenerationConfig {
                enabled_kinds: live_enabled_spread_kinds(),
                maximum_width_micros: 10_000_000,
                maximum_loss_micros: 1_000_000_000,
                maximum_leg_quote_width_micros: 2_000_000,
                minimum_liquidity_score: 20.0,
                entry_fee_micros_per_leg: LIVE_OPTION_ENTRY_FEE_MICROS,
                exit_fee_micros_per_leg: LIVE_OPTION_EXIT_FEE_MICROS,
                maximum_candidates: 128,
                generator_version: "live_structure_generator_v2".to_owned(),
                cost_policy_version: "live_read_only_quote_costs_v1".to_owned(),
                underlying_price_micros: dollars_to_micros(projection.underlying_price).ok(),
            },
        )
        .unwrap_or_else(|_| CandidateGenerationResult {
            candidates: Vec::new(),
            rejections: Vec::new(),
            truncated: false,
        });
        let spread_generation = generation_started.elapsed();
        let forecast_compatibility = forecast_compatibility_summary(
            projection,
            &contracts.contracts,
            &fast_generated.candidates,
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
        let fast_candidates_to_evaluate =
            if compatibility_policy.mode == CompatibilityGateMode::Hard {
                fast_generated
                    .candidates
                    .iter()
                    .filter(|candidate| !rejected.contains(&candidate.candidate_id.to_string()))
                    .cloned()
                    .collect::<Vec<_>>()
            } else {
                fast_generated.candidates.clone()
            };
        let evaluation_started = Instant::now();
        let spread_evaluations = if forecast_accepted {
            evaluate_spreads(&candidates_to_evaluate, &scenario_set, &exit_policy)
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        // The warm magazine prices each side against the event it is intended to trade: a
        // confirmed directional breakout. It must not reuse a neutral unconditional TastyCast
        // distribution for both shelves, because that structurally makes one side look bad before
        // the hot trigger exists. TastyCast still supplies magnitude and remains the cached hard
        // veto; these conditional sets only rank SIM expressions inside each directional shelf.
        let fast_up_scenario_set = directional_breakout_scenario_set(
            projection,
            prediction_id,
            snapshot_id,
            &snapshots,
            WaveDirection::Up,
        )?;
        let fast_down_scenario_set = directional_breakout_scenario_set(
            projection,
            prediction_id,
            snapshot_id,
            &snapshots,
            WaveDirection::Down,
        )?;
        let fast_range_scenario_set =
            range_quiet_scenario_set(projection, prediction_id, snapshot_id, &snapshots)?;
        let fast_up_candidates = fast_candidates_to_evaluate
            .iter()
            .filter(|candidate| spread_wave_direction(candidate.kind) == WaveDirection::Up)
            .cloned()
            .collect::<Vec<_>>();
        let fast_down_candidates = fast_candidates_to_evaluate
            .iter()
            .filter(|candidate| spread_wave_direction(candidate.kind) == WaveDirection::Down)
            .cloned()
            .collect::<Vec<_>>();
        let fast_range_candidates = fast_candidates_to_evaluate
            .iter()
            .filter(|candidate| spread_wave_direction(candidate.kind) == WaveDirection::None)
            .cloned()
            .collect::<Vec<_>>();
        let magazine_exit_policy = fast_magazine_exit_policy(projection);
        let mut fast_spread_evaluations = evaluate_spreads(
            &fast_up_candidates,
            &fast_up_scenario_set,
            &magazine_exit_policy,
        )
        .unwrap_or_else(|error| {
            eprintln!("FAST_UP_SPREAD_EVALUATION_FAILED: {error}");
            Vec::new()
        });
        fast_spread_evaluations.extend(
            evaluate_spreads(
                &fast_down_candidates,
                &fast_down_scenario_set,
                &magazine_exit_policy,
            )
            .unwrap_or_else(|error| {
                eprintln!("FAST_DOWN_SPREAD_EVALUATION_FAILED: {error}");
                Vec::new()
            }),
        );
        fast_spread_evaluations.extend(
            evaluate_spreads(
                &fast_range_candidates,
                &fast_range_scenario_set,
                &magazine_exit_policy,
            )
            .unwrap_or_else(|error| {
                eprintln!("FAST_RANGE_SPREAD_EVALUATION_FAILED: {error}");
                Vec::new()
            }),
        );
        let separately_evaluated_counterfactuals =
            if forecast_accepted && compatibility_policy.mode == CompatibilityGateMode::Hard {
                let candidates = generated
                    .candidates
                    .iter()
                    .filter(|candidate| {
                        counterfactual_samples.contains_key(&candidate.candidate_id.to_string())
                    })
                    .cloned()
                    .collect::<Vec<_>>();
                evaluate_spreads(&candidates, &scenario_set, &exit_policy).unwrap_or_default()
            } else {
                Vec::new()
            };
        let spread_evaluation = evaluation_started.elapsed();
        let counterfactual_source = if compatibility_policy.mode == CompatibilityGateMode::Hard {
            &separately_evaluated_counterfactuals
        } else {
            &spread_evaluations
        };
        let horizon_seconds = projection.horizon_minutes.unwrap_or(5).saturating_mul(60);
        let regime = counterfactual_regime(projection);
        let counterfactual_spread_evaluations: Vec<CounterfactualCandidate> = counterfactual_source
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
                            lane: CounterfactualLane::Compatibility,
                            entry_evidence: counterfactual_entry_evidence(
                                evaluation,
                                None,
                                horizon_seconds,
                                &regime,
                            ),
                            mirror: None,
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
        let acceptance_id =
            forecast_acceptance_id(projection).unwrap_or("RESEARCH_CONTROL_NO_ACCEPTED_FORECAST");
        let mut strategy_opportunities = if forecast_accepted {
            let projected = project_strategy_opportunities(
                &contracts.contracts,
                &spread_evaluations,
                acceptance_id,
            );
            let (advised, alternate) = structure_advice_kinds(projection);
            let (p10, p50, p90) = forecast_cone(projection);
            apply_forecast_cycle(projected, advised, alternate, p10, p50, p90)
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
            opportunity.sim_learning =
                sim_learning_opportunity_decision(projection, opportunity, trade_learner_shadow);
        }
        let spreads = if forecast_accepted {
            project_scenario_spreads_for_ui(
                prediction_id,
                snapshot_id,
                &spread_evaluations,
                acceptance_id,
            )
        } else {
            project_scenario_spreads_for_ui(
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
            fast_spread_evaluations,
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

fn sim_learning_opportunity_decision(
    projection: &ReplayUiProjection,
    opportunity: &StrategyOpportunityUiView,
    trade_learner_shadow: Option<&TradeMultiLearnerArtifact>,
) -> Option<SimLearningOpportunityDecision> {
    let forecast: TastyCastForecast = serde_json::from_value(projection.tastycast.clone()?).ok()?;
    let decision = forecast.sim_learning?;
    let structure = trade_learner_shadow.and_then(|artifact| {
        artifact.recommendations.iter().find(|recommendation| {
            recommendation.learner == TradeLearnerKind::Structure
                && recommendation.action == LearnerRecommendationAction::BlockProfile
                && recommendation
                    .segment
                    .eq_ignore_ascii_case(opportunity.kind)
        })
    });
    let mut reason_codes = decision.reason_codes;
    let mut enhanced_lane_eligible = decision.enhanced_lane_allowed;
    let mut disposition = enum_label(&decision.disposition);
    let (structure_recommendation_id, structure_evidence_state) =
        structure.map_or((None, None), |recommendation| {
            enhanced_lane_eligible = false;
            "REJECT_STRUCTURE_PROFILE".clone_into(&mut disposition);
            reason_codes.push(format!(
                "STRUCTURE_SHADOW_RECOMMENDATION:{}",
                recommendation.recommendation_id
            ));
            (
                Some(recommendation.recommendation_id.clone()),
                Some(enum_label(&recommendation.qualification.disposition)),
            )
        });
    if structure_recommendation_id.is_none() && enhanced_lane_eligible {
        if opportunity
            .probability_target
            .zip(opportunity.probability_stop)
            .is_some_and(|(target, stop)| target <= stop)
        {
            enhanced_lane_eligible = false;
            "REJECT_TARGET_UNREACHABLE".clone_into(&mut disposition);
            reason_codes.push("TARGET_PROBABILITY_NOT_ABOVE_STOP".to_owned());
        } else if opportunity.expected_pnl <= 0.0 || opportunity.expected_return_on_risk <= 0.0 {
            enhanced_lane_eligible = false;
            "REJECT_AFTER_COST_EDGE".clone_into(&mut disposition);
            reason_codes.push("AFTER_COST_EDGE_NOT_POSITIVE".to_owned());
        }
    }
    Some(SimLearningOpportunityDecision {
        policy_version: decision.policy_version,
        authority: decision.authority,
        baseline_eligible: true,
        enhanced_lane_eligible,
        disposition,
        reason_codes,
        structure_recommendation_id,
        structure_evidence_state,
    })
}

fn enum_label<T: Serialize>(value: &T) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_else(|| "UNKNOWN".to_owned())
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

fn load_volatility_control_input(
    path: &Path,
    symbol: &str,
    now: DateTime<Utc>,
) -> VolatilityControlInput {
    let unavailable = VolatilityControlInput::default();
    let Ok(metadata) = fs::metadata(path) else {
        return unavailable;
    };
    if !metadata.is_file() || metadata.len() > 16 * 1024 * 1024 {
        return unavailable;
    }
    let Ok(bytes) = fs::read(path) else {
        return unavailable;
    };
    let Ok(report) = serde_json::from_slice::<Value>(&bytes) else {
        return unavailable;
    };
    if report.get("schemaVersion").and_then(Value::as_u64) != Some(1)
        || report.get("authority").and_then(Value::as_str)
            != Some("REPLAY_SHADOW_SIM_ONLY_NO_BROKER_WRITE_AUTHORITY")
        || report
            .pointer("/surface/underlying_symbol")
            .and_then(Value::as_str)
            .is_none_or(|underlying| !underlying.eq_ignore_ascii_case(symbol))
    {
        return unavailable;
    }
    let Some(observed_at) = report
        .pointer("/surface/observed_at")
        .and_then(Value::as_str)
        .and_then(|value| DateTime::parse_from_rfc3339(value).ok())
        .map(|value| value.with_timezone(&Utc))
    else {
        return unavailable;
    };
    let age_seconds = (now - observed_at).num_seconds();
    let stale = !(-30..=120).contains(&age_seconds);
    let surface_authority = report
        .pointer("/surface/authority")
        .and_then(Value::as_str)
        .unwrap_or("UNAVAILABLE");
    let permission_surface_healthy = report
        .pointer("/variancePermission/surface_healthy")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let vrp_star = report
        .pointer("/volatilityState/vrp_star")
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite());
    if vrp_star.is_none() {
        return unavailable;
    }
    VolatilityControlInput {
        available: true,
        stale,
        surface_healthy: surface_authority == "HEALTHY_RESEARCH" && permission_surface_healthy,
        stress: report
            .pointer("/variancePermission/stress")
            .and_then(Value::as_bool)
            .unwrap_or(true),
        allow_short_variance: report
            .pointer("/variancePermission/allow_short_variance")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        allow_long_variance: report
            .pointer("/variancePermission/allow_long_variance")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        vrp_star,
        regime: report
            .pointer("/variancePermission/regime")
            .and_then(Value::as_str)
            .map(str::to_owned),
    }
}

#[allow(clippy::struct_excessive_bools)]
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
    discovery_universe: Vec<String>,
    position_pins_file: Option<PathBuf>,
    research_pins_file: Option<PathBuf>,
    tastycast_state_dir: Option<PathBuf>,
    wave_state_dir: Option<PathBuf>,
    wave_activation: Option<WaveActivation>,
    fast_wave_activation: Option<FastWaveActivation>,
    fast_entry: FastEntryRuntime,
    research_trade_ledger_file: Option<PathBuf>,
    teacher_lessons_path: Option<PathBuf>,
    strike_model_evidence: Option<Value>,
    skill_matrix: Option<SkillMatrixArtifact>,
    v4_campaign_state: Option<V4CampaignState>,
    archived_research_trades: BTreeMap<String, ResearchTradeProjection>,
    daily_sim_state_file: Option<PathBuf>,
    last_daily_sim_state_hash: Option<ConfigHash>,
    compatibility_policy: ForecastCompatibilityPolicy,
    compatibility_activation: Option<ForecastCompatibilityActivation>,
    last_compatibility_forecasts: BTreeMap<String, String>,
    mover_journal: Option<JournalWriter>,
    tracking_journal: Option<JournalWriter>,
    prediction_journal: Option<JournalWriter>,
    simulation_journal: JournalWriter,
    position_journal: JournalWriter,
    counterfactual_journal: JournalWriter,
    compatibility_journal: Option<JournalWriter>,
    fast_entry_journal: Option<JournalWriter>,
    operator_journal: JournalWriter,
    control_journal: JournalWriter,
    operator_inbox: Option<PathBuf>,
    operator_commands: u64,
    control_events: u64,
    derived_sequence: u64,
    source_records: u64,
    mover_observations: u64,
    prediction_dispositions: u64,
    predictions: u64,
    simulation_events: u64,
    position_updates: u64,
    counterfactual_outcomes: u64,
    compatibility_observations: u64,
    fast_entry_events: u64,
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
    persist_projection_files: bool,
    projection_generation: u64,
    dirty: bool,
    debug_event_clock: bool,
    heart_jsonl: Option<BufWriter<fs::File>>,
    last_heart_signature: Option<[u8; 32]>,
    sensor_cache_file: PathBuf,
    daily_bars_file: PathBuf,
    sensor_cache: SensorCache,
    daily_bars: DailyBarCache,
    economic_calendar: EconomicCalendar,
    forecast_sensor_state: BTreeMap<String, ForecastSensorState>,
    control_supervisor: ControlSupervisor,
    volatility_report_file: PathBuf,
}

impl SessionEngine {
    #[allow(clippy::cast_precision_loss)]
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
        let wave_activation = load_wave_activation(arguments.wave_activation.as_deref())?;
        let fast_wave_activation =
            load_fast_wave_activation(arguments.fast_wave_activation.as_deref())?;
        let trade_learner_activation =
            load_trade_learner_activation(arguments.trade_learner_activation.as_deref())?;
        let trade_learner_shadow = load_trade_learner_shadow(
            arguments.trade_learner_shadow.as_deref(),
            arguments.trading_date,
        )?;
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
            "persist_research_evidence": arguments.persist_research_evidence,
            "price_history_seconds": PRICE_HISTORY_SECONDS,
            "option_history_limit": LIVE_OPTION_HISTORY_LIMIT,
            "operating_policy_bundle": policy_bundle,
            "forecast_compatibility_policy": compatibility_policy.policy_version,
            "forecast_compatibility_activation": compatibility_activation,
            "wave_activation": wave_activation,
            "fast_wave_activation": fast_wave_activation,
            "trade_learner_activation": trade_learner_activation,
            "trade_learner_shadow": trade_learner_shadow.as_ref().map(|artifact| json!({
                "learnerVersion": artifact.learner_version,
                "trainedThrough": artifact.trained_through,
                "episodeCount": artifact.episode_count,
                "recommendationCount": artifact.recommendations.len(),
                "authority": artifact.authority,
            })),
            "fast_wave_runtime_version": FAST_WAVE_RUNTIME_VERSION,
            "control_authority": format!("{:?}", arguments.control_authority),
            "control_intent": format!("{:?}", arguments.control_intent),
            "control_confirmation_frames": CONTROL_CONFIRMATION_FRAMES,
            "control_minimum_dwell_seconds": CONTROL_MINIMUM_DWELL_SECONDS,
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
        let skill_matrix = arguments
            .skill_matrix_file
            .as_deref()
            .map(load_skill_matrix_artifact)
            .transpose()?;
        let v4_campaign_state = arguments
            .v4_campaign_state_file
            .as_deref()
            .map(load_v4_campaign_state)
            .transpose()?;
        let teacher_lessons_path = arguments
            .research_trade_ledger_file
            .as_ref()
            .and_then(|path| {
                path.parent()
                    .map(|parent| parent.join("sim-teacher-lessons.json"))
            });
        let daily_sim_state_file = arguments
            .research_trade_ledger_file
            .as_ref()
            .and_then(|path| {
                path.parent()
                    .map(|parent| parent.join("daily-sim-state.json"))
            });
        let mut simulation = LiveSimulationRuntime::new(policy_bundle.sim_execution.clone())?;
        simulation.trading_date = arguments.trading_date;
        simulation.trade_learner_activation = trade_learner_activation;
        simulation.trade_learner_shadow = trade_learner_shadow;
        seed_daily_sim_caps(
            &mut simulation,
            &archived_research_trades,
            arguments.trading_date,
        );
        if let Some(state) = daily_sim_state_file
            .as_deref()
            .map(|path| load_daily_sim_state(path, arguments.trading_date))
            .transpose()?
            .flatten()
        {
            simulation.selected_orders = simulation.selected_orders.max(state.selected_orders);
            simulation.filled_orders = simulation.filled_orders.max(state.filled_orders);
            if state.closed_pnls.len() >= simulation.closed_pnls.len() {
                simulation.closed_pnls = state.closed_pnls;
            }
        }
        if let Some(path) = teacher_lessons_path.as_deref() {
            simulation.teacher = load_teacher_state(path);
        }
        let control_supervisor = ControlSupervisor::new(
            arguments.control_authority.into(),
            arguments.control_intent.into(),
        )
        .with_policy(SupervisorPolicy {
            maximum_session_loss: policy_bundle.sim_execution.maximum_daily_loss_micros as f64
                / 1_000_000.0,
            confirmation_frames: CONTROL_CONFIRMATION_FRAMES,
            minimum_dwell_seconds: CONTROL_MINIMUM_DWELL_SECONDS,
            ..SupervisorPolicy::default()
        });
        Ok(Self {
            code_version,
            runtime_config_hash,
            simulation,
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
            discovery_universe: symbols.to_vec(),
            position_pins_file: arguments.position_pins_file.clone(),
            research_pins_file: arguments.research_pins_file.clone(),
            tastycast_state_dir: arguments.tastycast_state_dir.clone(),
            wave_state_dir: arguments.wave_state_dir.clone(),
            wave_activation,
            fast_wave_activation,
            fast_entry: FastEntryRuntime::default(),
            research_trade_ledger_file: arguments.research_trade_ledger_file.clone(),
            teacher_lessons_path,
            strike_model_evidence,
            skill_matrix,
            v4_campaign_state,
            archived_research_trades,
            daily_sim_state_file,
            last_daily_sim_state_hash: None,
            compatibility_policy,
            compatibility_activation,
            last_compatibility_forecasts: BTreeMap::new(),
            mover_journal: arguments
                .persist_research_evidence
                .then(|| JournalWriter::open_append_only(journal_dir.join("movers.t6j")))
                .transpose()?,
            tracking_journal: arguments
                .persist_research_evidence
                .then(|| JournalWriter::open_append_only(journal_dir.join("tracking.t6j")))
                .transpose()?,
            prediction_journal: arguments
                .persist_research_evidence
                .then(|| JournalWriter::open_append_only(journal_dir.join("predictions.t6j")))
                .transpose()?,
            simulation_journal: JournalWriter::open_append_only(
                journal_dir.join("simulation-execution.t6j"),
            )?,
            position_journal: JournalWriter::open_append_only(
                journal_dir.join("position-updates.t6j"),
            )?,
            counterfactual_journal: JournalWriter::open_append_only(
                journal_dir.join("compatibility-counterfactuals.t6j"),
            )?,
            compatibility_journal: arguments
                .persist_research_evidence
                .then(|| {
                    JournalWriter::open_append_only(journal_dir.join("forecast-compatibility.t6j"))
                })
                .transpose()?,
            fast_entry_journal: arguments
                .persist_research_evidence
                .then(|| JournalWriter::open_append_only(journal_dir.join("fast-entry.t6j")))
                .transpose()?,
            operator_journal: JournalWriter::open_append_only(
                journal_dir.join("operator-commands.t6j"),
            )?,
            control_journal: JournalWriter::open_append_only(
                journal_dir.join("fly-by-wire-control.t6j"),
            )?,
            operator_inbox: arguments.operator_inbox.clone(),
            operator_commands: 0,
            control_events: 0,
            derived_sequence: 0,
            source_records: 0,
            mover_observations: 0,
            prediction_dispositions: 0,
            predictions: 0,
            simulation_events: 0,
            position_updates: 0,
            counterfactual_outcomes: 0,
            compatibility_observations: 0,
            fast_entry_events: 0,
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
            persist_projection_files: arguments.persist_projection_files,
            projection_generation: 0,
            dirty: false,
            debug_event_clock: arguments.debug_event_clock,
            heart_jsonl: open_heart_jsonl(arguments.debug_heart.as_deref())?,
            last_heart_signature: None,
            sensor_cache_file: arguments.sensor_cache_file.clone(),
            daily_bars_file: arguments.daily_bars_file.clone(),
            sensor_cache: load_sensor_cache(&arguments.sensor_cache_file),
            daily_bars: load_daily_bar_cache(&arguments.daily_bars_file),
            economic_calendar: load_economic_calendar(&arguments.economic_calendar_file),
            forecast_sensor_state: BTreeMap::new(),
            control_supervisor,
            volatility_report_file: arguments.volatility_report_file.clone(),
        })
    }

    fn clock(&self, event_ts: DateTime<Utc>) -> DateTime<Utc> {
        if self.debug_event_clock {
            event_ts
        } else {
            Utc::now()
        }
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
        if checkpoint.source_journal != source_journal
            || checkpoint.source_device != source_device
            || checkpoint.source_inode != source_inode
            || checkpoint.primary_symbol != self.primary_symbol
        {
            self.performance
                .increment("warm_checkpoint_incompatible", 1);
            return Ok(None);
        }
        if checkpoint.code_version != self.code_version
            || checkpoint.runtime_config_hash != self.runtime_config_hash
        {
            eprintln!(
                "WARM_CHECKPOINT_CODE_DRIFT: restoring SIM book across engine binary {} -> {}",
                checkpoint.code_version, self.code_version
            );
            self.performance
                .increment("warm_checkpoint_code_drift_restored", 1);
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

    fn poll_fast_magazine(&mut self, now: DateTime<Utc>) -> Result<()> {
        let jobs = std::mem::take(&mut self.fast_entry.warm_jobs);
        let mut still = Vec::new();
        let mut finished = Vec::new();
        for job in jobs {
            if job.handle.is_finished() {
                finished.push(job);
            } else {
                still.push(job);
            }
        }
        self.fast_entry.warm_jobs = still;
        for job in finished {
            match job
                .handle
                .join()
                .map_err(|_| anyhow::anyhow!("fast magazine worker panicked"))?
            {
                Ok(output) => self.apply_scanner_output(output),
                Err(error) => {
                    self.fast_entry.warm_failures = self.fast_entry.warm_failures.saturating_add(1);
                    self.performance.increment("fast_magazine_build_failed", 1);
                    eprintln!("FAST_MAGAZINE_BUILD_FAILED: {error:#}");
                }
            }
        }
        if prune_expired_fast_tickets(&mut self.fast_entry, now) {
            self.dirty = true;
        }
        Ok(())
    }

    fn apply_scanner_output(&mut self, mut output: FastWarmOutput) {
        // A worker owns a snapshot of the option surface. A root can rotate out while that worker
        // is evaluating it, so discard the completed output unless the root is still subscribed.
        let active_roots = self
            .option_surfaces
            .selected_by_underlying
            .keys()
            .cloned()
            .collect::<BTreeSet<_>>();
        output
            .magazine
            .tickets
            .retain(|ticket| active_roots.contains(&ticket.candidate.symbol));
        output
            .magazine
            .staged
            .retain(|ticket| active_roots.contains(&ticket.candidate.symbol));
        output
            .magazine
            .blocked
            .retain(|ticket| active_roots.contains(&ticket.candidate.symbol));
        output
            .entries
            .retain(|_, entry| active_roots.contains(&entry.ticket.candidate.symbol));
        output
            .protection_entries
            .retain(|_, entry| active_roots.contains(&entry.ticket.candidate.symbol));
        output
            .evidence
            .retain(|item| active_roots.contains(&item.symbol));
        output
            .projections
            .retain(|symbol, _| active_roots.contains(symbol));
        output
            .oi_landscapes
            .retain(|symbol, _| active_roots.contains(symbol));
        let symbols = output.projections.keys().cloned().collect::<BTreeSet<_>>();
        if let Some(magazine) = self.fast_entry.magazine.as_mut() {
            magazine
                .tickets
                .retain(|ticket| !symbols.contains(&ticket.candidate.symbol));
            magazine
                .blocked
                .retain(|ticket| !symbols.contains(&ticket.candidate.symbol));
            magazine
                .staged
                .retain(|ticket| !symbols.contains(&ticket.candidate.symbol));
            magazine.tickets.extend(output.magazine.tickets);
            magazine.blocked.extend(output.magazine.blocked);
            magazine.staged.extend(output.magazine.staged);
            magazine.built_at = output.magazine.built_at;
            magazine.generation_id = output.magazine.generation_id;
            magazine.published_at = output.magazine.published_at;
        } else {
            self.fast_entry.magazine = Some(output.magazine);
        }
        self.fast_entry
            .entries
            .retain(|_, entry| !symbols.contains(&entry.ticket.candidate.symbol));
        self.fast_entry.entries.extend(output.entries);
        self.fast_entry
            .protection_entries
            .retain(|_, entry| !symbols.contains(&entry.ticket.candidate.symbol));
        for (key, entry) in output.protection_entries {
            let cheaper = self
                .fast_entry
                .protection_entries
                .get(&key)
                .is_none_or(|existing| {
                    entry.evaluation.candidate.max_loss_micros
                        < existing.evaluation.candidate.max_loss_micros
                });
            if cheaper {
                self.fast_entry.protection_entries.insert(key, entry);
            }
        }
        self.fast_entry
            .latest_evidence
            .retain(|item| !symbols.contains(&item.symbol));
        for item in &output.evidence {
            self.simulation.forecast_gates.insert(
                item.symbol.clone(),
                (item.forecast_accepted, item.advised_kinds.clone()),
            );
        }
        self.fast_entry.latest_evidence.extend(output.evidence);
        self.fast_entry.warm_projections.extend(output.projections);
        self.fast_entry.oi_landscapes.extend(output.oi_landscapes);
        self.fast_entry.warm_audit_pending = true;
        self.dirty = true;
    }

    fn record_fast_decision(&mut self, session_id: SessionId, decision: FastRuntimeDecision) {
        self.fast_entry.record(decision.clone());
        if self.fast_entry.pending_decisions.len() >= FAST_WAVE_PENDING_AUDIT_LIMIT {
            self.fast_entry.audit_overflows = self.fast_entry.audit_overflows.saturating_add(1);
            self.simulation.audit_backpressure_paused = true;
            self.performance.increment("fast_audit_queue_overflow", 1);
            return;
        }
        self.fast_entry
            .pending_decisions
            .push_back((session_id, decision));
    }

    fn flush_fast_warm_evidence(&mut self) -> Result<()> {
        if self.fast_entry.warm_audit_pending {
            if let (Some(session_id), Some(magazine)) =
                (self.last_session_id, self.fast_entry.magazine.clone())
            {
                let evidence = compress_fast_magazine_evidence(&magazine)?;
                let envelope = self.derived_event(
                    session_id,
                    "FAST_WAVE_MAGAZINE_ZSTD_V1",
                    magazine.published_at,
                    self.runtime_config_hash.clone(),
                    &evidence,
                )?;
                if let Some(journal) = &mut self.fast_entry_journal {
                    journal.append(&JournalRecord::from_event(&envelope)?)?;
                }
                self.fast_entry_events = self.fast_entry_events.saturating_add(1);
            }
            let warmed = self
                .fast_entry
                .warm_projections
                .values()
                .cloned()
                .collect::<Vec<_>>();
            for warmed in warmed {
                self.performance
                    .record("option_surface_prepare", warmed.timings.surface_prepare);
                self.performance
                    .record("scenario_set_build", warmed.timings.scenario_set);
                self.performance
                    .record("contract_projection", warmed.timings.contract_projection);
                self.performance
                    .record("spread_generation", warmed.timings.spread_generation);
                self.performance
                    .record("spread_evaluation", warmed.timings.spread_evaluation);
                self.performance
                    .record("strategy_projection", warmed.timings.strategy_projection);
                self.persist_compatibility_projection(&warmed.projection, warmed.timings)?;
            }
            self.fast_entry.warm_audit_pending = false;
        }
        while let Some((session_id, decision)) = self.fast_entry.pending_decisions.front().cloned()
        {
            let envelope = self.derived_event(
                session_id,
                "FAST_WAVE_DECISION",
                decision.trigger.observed_at,
                self.runtime_config_hash.clone(),
                &decision,
            )?;
            if let Some(journal) = &mut self.fast_entry_journal {
                journal.append(&JournalRecord::from_event(&envelope)?)?;
            }
            let _ = self.fast_entry.pending_decisions.pop_front();
            self.fast_entry_events = self.fast_entry_events.saturating_add(1);
        }
        if self.simulation.audit_backpressure_paused
            && self.fast_entry.pending_decisions.len() < FAST_WAVE_PENDING_AUDIT_LIMIT / 4
        {
            self.simulation.audit_backpressure_paused = false;
            self.performance
                .increment("fast_audit_backpressure_recovered", 1);
        }
        while let Some((session_id, trace)) = self.fast_entry.pending_trace_audits.pop_front() {
            let envelope = self.derived_event(
                session_id,
                "FAST_WAVE_DECISION_TRACE",
                trace.observed_at,
                self.runtime_config_hash.clone(),
                &trace,
            )?;
            if let Some(journal) = &mut self.fast_entry_journal {
                journal.append(&JournalRecord::from_event(&envelope)?)?;
            }
            self.fast_entry_events = self.fast_entry_events.saturating_add(1);
        }
        Ok(())
    }

    fn rebuild_fast_magazine(
        &mut self,
        projections: Vec<ReplayUiProjection>,
        now: DateTime<Utc>,
    ) -> Result<()> {
        self.poll_fast_magazine(now)?;
        let in_flight = self
            .fast_entry
            .warm_jobs
            .iter()
            .flat_map(|job| job.symbols.iter().cloned())
            .collect::<BTreeSet<_>>();
        let waiting = projections
            .into_iter()
            .filter(|projection| !in_flight.contains(&projection.symbol))
            .collect::<Vec<_>>();
        if waiting.is_empty() {
            if !self.fast_entry.warm_jobs.is_empty() {
                self.performance
                    .increment("fast_magazine_build_coalesced", 1);
            }
            return Ok(());
        }
        let slots = FAST_SCANNER_WORKERS.saturating_sub(self.fast_entry.warm_jobs.len());
        if slots == 0 {
            self.performance
                .increment("fast_magazine_build_coalesced", 1);
            return Ok(());
        }
        self.fast_entry.generation = self.fast_entry.generation.saturating_add(1);
        let generation_id = MagazineGenerationId::derived(&format!(
            "{}/{}/{}",
            self.run_id,
            self.fast_entry.generation,
            now.timestamp_millis()
        ));
        let shards = shard_scanner_projections(waiting, slots);
        for shard in shards {
            let symbols = shard
                .iter()
                .map(|projection| projection.symbol.clone())
                .collect::<BTreeSet<_>>();
            let input = FastWarmInput {
                generation_id,
                projections: shard,
                simulation: self.simulation.clone(),
                option_surfaces: self.option_surfaces.clone(),
                compatibility_policy: self.compatibility_policy,
                compatibility_activation: self.compatibility_activation.clone(),
                forecast_trade_policy: self.simulation.forecast_trade_policy.clone(),
                wave_activation: self.wave_activation.clone(),
                runtime_config_hash: self.runtime_config_hash.clone(),
                consider_policy_version: self.policy_bundle.sim_execution.policy_version.clone(),
                built_at: now,
            };
            self.fast_entry.warm_jobs.push(FastWarmJob {
                symbols,
                handle: std::thread::spawn(move || build_fast_magazine(input)),
            });
        }
        Ok(())
    }

    fn update_action_focus(&mut self, sample: &HotFeatureSample) -> Result<()> {
        let snapshot = action_snapshot_from_hot(
            sample,
            &self.runtime_config_hash,
            self.fast_entry.oi_landscapes.get(&sample.symbol).cloned(),
        );
        let score = score_action(&snapshot, &ActionHunterPolicy::default())?;
        self.fast_entry
            .action_scores
            .insert(sample.symbol.clone(), score);
        let cutoff = sample.observed_at - ChronoDuration::seconds(65);
        self.fast_entry
            .action_scores
            .retain(|_, score| score.observed_at >= cutoff);
        let pins = self.simulation.open_symbols();
        let mut focus_policy = FocusPolicy::default();
        if let Some(decision) = self.control_supervisor.decision()
            && decision.applied
        {
            let attention = &decision.active_profile.setpoints.attention;
            focus_policy.watch_capacity = attention.watch_capacity;
            focus_policy.hot_capacity = attention.hot_capacity;
            focus_policy.attack_capacity = attention.attack_capacity;
            focus_policy.watch_minimum_score = attention.watch_minimum_score;
            focus_policy.hot_minimum_score = attention.hot_minimum_score;
            focus_policy.attack_minimum_score = attention.attack_minimum_score;
            focus_policy.allocator_version = format!(
                "{}_{}",
                focus_policy.allocator_version, decision.active_profile.profile_id
            );
        }
        let allocation = allocate_focus(
            &self
                .fast_entry
                .action_scores
                .values()
                .cloned()
                .collect::<Vec<_>>(),
            &pins,
            &focus_policy,
        );
        if !allocation.watch.is_empty() {
            self.focused_symbols = allocation.watch.iter().cloned().collect();
            self.focused_symbols.extend(pins);
            self.focused_symbols.insert(self.primary_symbol.clone());
            if self.builders.contains_key("SPY") {
                self.focused_symbols.insert("SPY".to_owned());
            }
            if self.builders.contains_key("QQQ") {
                self.focused_symbols.insert("QQQ".to_owned());
            }
        }
        self.fast_entry.focus = Some(allocation);
        Ok(())
    }

    fn pick_brave_fast_entry(
        &self,
        symbol: &str,
        direction: WaveDirection,
        now: DateTime<Utc>,
        allowed_kinds: &[SpreadKind],
    ) -> Option<FastMagazineEntry> {
        let magazine = self.fast_entry.magazine.as_ref()?;
        let mut tickets = magazine
            .tickets
            .iter()
            .filter(|ticket| {
                ticket.candidate.symbol == symbol
                    && ticket.candidate.direction == direction
                    && ticket.armed_at <= now
                    && now <= ticket.armed_until
                    && (allowed_kinds.is_empty()
                        || allowed_kinds
                            .iter()
                            .any(|kind| ticket.candidate.structure == spread_kind_label(*kind)))
            })
            .collect::<Vec<_>>();
        tickets.sort_by(|left, right| {
            right
                .candidate
                .expected_net_edge
                .total_cmp(&left.candidate.expected_net_edge)
        });
        let opposite = opposite_wave_direction(direction);
        let primed = |max_loss: i64| {
            self.fast_entry.protection_entries.values().any(|entry| {
                entry.ticket.candidate.symbol == symbol
                    && entry.ticket.candidate.direction == opposite
                    && now <= entry.ticket.armed_until
                    && entry.evaluation.candidate.max_loss_micros <= max_loss
            })
        };
        for ticket in &tickets {
            let Some(entry) = self
                .fast_entry
                .entries
                .get(&ticket.armed_ticket_id.to_string())
            else {
                continue;
            };
            if primed(entry.evaluation.candidate.max_loss_micros) {
                return Some(entry.clone());
            }
        }
        tickets.first().and_then(|ticket| {
            self.fast_entry
                .entries
                .get(&ticket.armed_ticket_id.to_string())
                .cloned()
        })
    }

    fn matched_engine_kinds(
        &mut self,
        symbol: &str,
        action: HotTriggerAction,
        now: DateTime<Utc>,
    ) -> Vec<SpreadKind> {
        let snapshot = self.market_match_snapshot(symbol, action, now);
        let inputs = self.sensor_inputs(symbol, &snapshot, now);
        let prior = self.fast_entry.sensor_memory.get(symbol);
        let (reading, memory) = observe_sensor(&inputs, prior);
        self.fast_entry
            .sensor_memory
            .insert(symbol.to_owned(), memory);
        self.simulation
            .sensor_size_mult
            .insert(symbol.to_owned(), reading.size_mult);
        let choice = select_strategy(&reading, snapshot.two_expiries);
        if choice.no_trade {
            return Vec::new();
        }
        if !choice.engine_kinds.is_empty() {
            return choice.engine_kinds;
        }
        let mut kinds = Vec::new();
        for matched in STRATEGY_PLAYBOOK.match_market(&snapshot) {
            for kind in matched.engine_kinds {
                if !kinds.contains(&kind) {
                    kinds.push(kind);
                }
            }
        }
        kinds
    }

    fn chain_expiry_stats(&self, symbol: &str) -> (u32, bool) {
        let Some(chain) = self.option_surfaces.selected_by_underlying.get(symbol) else {
            return (0, false);
        };
        let expirations = chain
            .values()
            .map(|contract| contract.expiration.as_str())
            .collect::<BTreeSet<_>>();
        let nearest = chain
            .values()
            .map(|contract| u32::try_from(contract.days_to_expiration.max(0)).unwrap_or(0))
            .min()
            .unwrap_or(0);
        (nearest, expirations.len() >= 2)
    }

    fn market_match_snapshot(
        &self,
        symbol: &str,
        action: HotTriggerAction,
        now: DateTime<Utc>,
    ) -> MarketMatchSnapshot {
        let projection = self
            .fast_entry
            .warm_projections
            .get(symbol)
            .map(|warmed| &warmed.projection);
        let probability_up = self.probability_for(symbol).unwrap_or(0.5);
        let archetype = projection
            .and_then(|item| item.forecast_acceptance.as_ref())
            .and_then(|value| value.get("archetype"))
            .and_then(Value::as_str)
            .map_or_else(
                || match_archetype_from_probability(probability_up),
                match_archetype_from_label,
            );
        let iv_regime = projection
            .and_then(|item| item.tastycast.as_ref())
            .and_then(|value| value.get("regime").or_else(|| value.get("marketRegime")))
            .and_then(Value::as_str)
            .map_or(MatchIvRegime::Mid, match_iv_regime_from_label);
        let oi = self.fast_entry.oi_landscapes.get(symbol);
        let run = match projection
            .and_then(|item| item.run_state.as_ref())
            .and_then(|value| value.get("direction").or_else(|| value.get("run")))
            .and_then(Value::as_str)
        {
            Some("UP" | "RUN_UP") => MatchRun::Up,
            Some("DOWN" | "RUN_DOWN") => MatchRun::Down,
            _ => MatchRun::None,
        };
        let (dte_days, two_expiries) = self.chain_expiry_stats(symbol);
        let _ = now;
        MarketMatchSnapshot {
            trigger: match action {
                HotTriggerAction::FireUp => MatchTrigger::FireUp,
                HotTriggerAction::FireDown => MatchTrigger::FireDown,
                HotTriggerAction::FireRange => MatchTrigger::FireRange,
                HotTriggerAction::Hold => MatchTrigger::Hold,
            },
            archetype,
            probability_up,
            iv_regime,
            dte_days,
            put_oi_below: oi.map_or(0, |landscape| landscape.put_oi_below_spot),
            call_oi_above: oi.map_or(0, |landscape| landscape.call_oi_above_spot),
            run,
            two_expiries,
        }
    }

    fn cheapest_primed_protection(
        &self,
        symbol: &str,
        direction: WaveDirection,
        now: DateTime<Utc>,
        max_loss_micros: i64,
    ) -> Option<FastMagazineEntry> {
        self.fast_entry
            .protection_entries
            .values()
            .filter(|entry| {
                entry.ticket.candidate.symbol == symbol
                    && entry.ticket.candidate.direction == direction
                    && now <= entry.ticket.armed_until
                    && entry.evaluation.candidate.max_loss_micros <= max_loss_micros
            })
            .min_by_key(|entry| entry.evaluation.candidate.max_loss_micros)
            .cloned()
    }

    fn armed_credit_entry(
        &self,
        symbol: &str,
        kind: SpreadKind,
        now: DateTime<Utc>,
    ) -> Option<FastMagazineEntry> {
        let magazine = self.fast_entry.magazine.as_ref()?;
        magazine
            .tickets
            .iter()
            .filter(|ticket| {
                ticket.candidate.symbol == symbol
                    && ticket.candidate.structure == spread_kind_label(kind)
                    && ticket.armed_at <= now
                    && now <= ticket.armed_until
            })
            .max_by(|left, right| {
                left.candidate
                    .expected_net_edge
                    .total_cmp(&right.candidate.expected_net_edge)
            })
            .and_then(|ticket| {
                self.fast_entry
                    .entries
                    .get(&ticket.armed_ticket_id.to_string())
                    .cloned()
            })
    }

    fn range_structure_blockers(&self, symbol: &str, kinds: &[SpreadKind]) -> Vec<String> {
        let Some(magazine) = self.fast_entry.magazine.as_ref() else {
            return vec!["RANGE_STRUCTURE_NOT_ARMED".to_owned()];
        };
        let best = magazine
            .blocked
            .iter()
            .filter(|blocked| {
                blocked.candidate.symbol == symbol
                    && kinds
                        .iter()
                        .any(|kind| blocked.candidate.structure == spread_kind_label(*kind))
            })
            .max_by(|left, right| {
                left.candidate
                    .expected_net_edge
                    .total_cmp(&right.candidate.expected_net_edge)
            });
        let mut reasons = best
            .map(|blocked| blocked.candidate.consider.reason_codes.clone())
            .unwrap_or_default();
        if reasons.is_empty() {
            reasons.push("RANGE_STRUCTURE_NOT_ARMED".to_owned());
        }
        reasons
    }

    fn submit_range_wing(
        &mut self,
        event: &EventEnvelope,
        trigger: &HotTrigger,
        symbol: &str,
        entry: &FastMagazineEntry,
        hot_path_started: Instant,
        disposition: &str,
    ) {
        let selected_before = self.simulation.selected_orders;
        self.simulation.forced_candidate_id =
            Some(entry.evaluation.candidate.candidate_id.to_string());
        self.simulation.forced_range_condor = true;
        let family = [entry.evaluation.candidate.kind];
        let _ = self.simulation.consider_with_wave(
            symbol,
            entry.probability_up,
            std::slice::from_ref(&entry.evaluation),
            true,
            &family,
            entry.horizon_seconds,
            RunDirection::None,
            false,
            None,
        );
        self.simulation.forced_candidate_id = None;
        self.simulation.forced_range_condor = false;
        let submitted = self.simulation.selected_orders > selected_before;
        if submitted {
            self.fast_entry.sim_submissions = self.fast_entry.sim_submissions.saturating_add(1);
        }
        self.record_fast_decision(
            event.session_id,
            FastRuntimeDecision {
                trigger: trigger.clone(),
                fire: None,
                runtime_disposition: if submitted {
                    disposition.to_owned()
                } else {
                    "HOLD".to_owned()
                },
                runtime_reasons: vec![if submitted {
                    disposition.to_owned()
                } else {
                    "RANGE_CALENDAR_CONSIDER_REJECTED".to_owned()
                }],
                submitted,
                raw_crossing_to_qualified_ms: u64::try_from(trigger.persistence_ms)
                    .unwrap_or_default(),
                ingest_to_decision_ms: u64::try_from(hot_path_started.elapsed().as_millis())
                    .unwrap_or(u64::MAX),
                hot_evaluation_micros: u64::try_from(hot_path_started.elapsed().as_micros())
                    .unwrap_or(u64::MAX),
            },
        );
    }

    fn submit_range_condor(
        &mut self,
        event: &EventEnvelope,
        trigger: &HotTrigger,
        symbol: &str,
        hot_path_started: Instant,
    ) {
        if self
            .fast_entry
            .last_range_attempt
            .get(symbol)
            .is_some_and(|at| (event.decision_timestamp - *at).num_seconds() < 5)
        {
            return;
        }
        self.fast_entry
            .last_range_attempt
            .insert(symbol.to_owned(), event.decision_timestamp);
        let now = event.decision_timestamp;
        let matched_kinds = self.matched_engine_kinds(symbol, HotTriggerAction::FireRange, now);
        let range_kinds = if matched_kinds.is_empty() {
            vec![
                SpreadKind::IronCondor,
                SpreadKind::IronButterfly,
                SpreadKind::CallButterfly,
                SpreadKind::PutButterfly,
                SpreadKind::CallCalendarDebit,
                SpreadKind::PutCalendarDebit,
            ]
        } else {
            matched_kinds
        };
        let entry = range_kinds
            .iter()
            .find_map(|kind| self.armed_credit_entry(symbol, *kind, now));
        let Some(entry) = entry else {
            let runtime_reasons = self.range_structure_blockers(symbol, &range_kinds);
            self.record_fast_decision(
                event.session_id,
                FastRuntimeDecision {
                    trigger: trigger.clone(),
                    fire: None,
                    runtime_disposition: "HOLD".to_owned(),
                    runtime_reasons,
                    submitted: false,
                    raw_crossing_to_qualified_ms: u64::try_from(trigger.persistence_ms)
                        .unwrap_or_default(),
                    ingest_to_decision_ms: u64::try_from(hot_path_started.elapsed().as_millis())
                        .unwrap_or(u64::MAX),
                    hot_evaluation_micros: u64::try_from(hot_path_started.elapsed().as_micros())
                        .unwrap_or(u64::MAX),
                },
            );
            return;
        };
        self.submit_range_wing(
            event,
            trigger,
            symbol,
            &entry,
            hot_path_started,
            "RANGE_STRUCTURE_SUBMITTED",
        );
    }

    #[allow(clippy::cast_precision_loss)]
    fn run_fast_hot_path(&mut self, event: &EventEnvelope) -> Result<()> {
        let hot_path_started = Instant::now();
        self.poll_fast_magazine(event.decision_timestamp)?;
        if self.recovering_from_source_history {
            return Ok(());
        }
        let Some(symbol) = event
            .payload
            .get("symbol")
            .and_then(Value::as_str)
            .map(str::to_ascii_uppercase)
        else {
            return Ok(());
        };
        self.capture_fast_flow_event(&symbol, event);
        if !matches!(event.event_type.as_str(), "MARKET_QUOTE" | "MARKET_TRADE") {
            return Ok(());
        }
        if !self.builders.contains_key(&symbol) {
            return Ok(());
        }
        let Some(price) = market_price(event) else {
            return Ok(());
        };
        let sample = hot_feature_sample(
            &symbol,
            event.decision_timestamp,
            price,
            SnapshotId::derived(&format!("fast-hot/{}", event.event_id)),
            &mut self.fast_entry.prices,
            self.fast_entry.flows.get(&symbol),
        );
        let Some(sample) = sample else { return Ok(()) };
        self.update_action_focus(&sample)?;
        let open_symbol = self.simulation.open_symbols().contains(&symbol);
        let attack_eligible = self
            .fast_entry
            .focus
            .as_ref()
            .is_some_and(|focus| focus.attack.iter().any(|candidate| candidate == &symbol));
        if !self.fast_entry.magazine.as_ref().is_some_and(|magazine| {
            magazine
                .tickets
                .iter()
                .any(|ticket| ticket.candidate.symbol == symbol)
                || magazine
                    .staged
                    .iter()
                    .any(|candidate| candidate.candidate.symbol == symbol)
                || magazine
                    .blocked
                    .iter()
                    .any(|candidate| candidate.candidate.symbol == symbol)
        }) {
            return Ok(());
        }
        let active_position_direction = self
            .simulation
            .positions
            .values()
            .find(|state| {
                state.position.status != PositionStatus::Closed
                    && state.position.symbol == symbol
                    && state.wave_id.is_some()
            })
            .and_then(|state| state.structure_kind)
            .map_or(WaveDirection::None, spread_wave_direction);
        let trigger_started = Instant::now();
        let trigger = self
            .fast_entry
            .trigger
            .observe_with_position(&sample, active_position_direction);
        self.fast_entry
            .latest_triggers
            .insert(symbol.clone(), trigger.clone());
        self.dirty = true;
        self.performance
            .record("fast_hot_trigger", trigger_started.elapsed());
        // The attention allocator controls routine compute, but a causally confirmed breakout is
        // itself sufficient to enter the attack path. This prevents a slow absolute attention
        // score from suppressing the directional event it was intended to discover.
        if trigger.action == HotTriggerAction::Hold && !attack_eligible && !open_symbol {
            return Ok(());
        }
        let wave_evaluation = self
            .fast_entry
            .warm_projections
            .get(&symbol)
            .and_then(|warmed| warmed.projection.wave_trader.as_ref())
            .and_then(|value| serde_json::from_value::<WaveEvaluation>(value.clone()).ok());
        let wave_forecast = wave_evaluation
            .as_ref()
            .and_then(|evaluation| evaluation.forecast.clone());
        let protection_closure = self.simulation.apply_loss_protection(&trigger)?;
        let managed_positions = self
            .simulation
            .apply_fast_wave_management(&trigger, wave_forecast.as_ref())?;
        let reversal_ready = protection_closure.is_some()
            && !self.simulation.positions.values().any(|state| {
                state.position.status != PositionStatus::Closed && state.position.symbol == symbol
            });
        if trigger.action == HotTriggerAction::FireRange {
            self.submit_range_condor(event, &trigger, &symbol, hot_path_started);
            return Ok(());
        }
        let direction = trigger.action.direction();
        if direction == WaveDirection::None {
            if !managed_positions.is_empty() {
                self.record_fast_decision(
                    event.session_id,
                    FastRuntimeDecision {
                        trigger: trigger.clone(),
                        fire: None,
                        runtime_disposition: "WAVE_EXIT_REQUESTED".to_owned(),
                        runtime_reasons: vec![format!(
                            "TRIGGER_RELEASED_FOR_{}_POSITIONS",
                            managed_positions.len()
                        )],
                        submitted: false,
                        raw_crossing_to_qualified_ms: u64::try_from(trigger.persistence_ms)
                            .unwrap_or_default(),
                        ingest_to_decision_ms: u64::try_from(
                            hot_path_started.elapsed().as_millis(),
                        )
                        .unwrap_or(u64::MAX),
                        hot_evaluation_micros: u64::try_from(
                            hot_path_started.elapsed().as_micros(),
                        )
                        .unwrap_or(u64::MAX),
                    },
                );
            }
            return Ok(());
        }
        let matched_kinds =
            self.matched_engine_kinds(&symbol, trigger.action, event.decision_timestamp);
        let entry = if reversal_ready {
            self.fast_entry
                .protection_entries
                .get(&protection_entry_key(&symbol, direction))
                .filter(|entry| event.decision_timestamp <= entry.ticket.armed_until)
                .cloned()
        } else {
            self.pick_brave_fast_entry(&symbol, direction, event.decision_timestamp, &matched_kinds)
                .or_else(|| {
                    (symbol != self.primary_symbol
                        && !self
                            .simulation
                            .open_symbols()
                            .contains(&self.primary_symbol))
                    .then(|| {
                        self.pick_brave_fast_entry(
                            &self.primary_symbol,
                            direction,
                            event.decision_timestamp,
                            &matched_kinds,
                        )
                    })
                    .flatten()
                })
        };
        let Some(entry) = entry else {
            if let Some(closure) = protection_closure.as_ref() {
                let _ = self
                    .simulation
                    .finalize_loss_protection_attempt(closure, false);
            }
            self.record_fast_decision(
                event.session_id,
                FastRuntimeDecision {
                    trigger: trigger.clone(),
                    fire: None,
                    runtime_disposition: "HOLD".to_owned(),
                    runtime_reasons: vec!["NO_FRESH_ARMED_TICKET".to_owned()],
                    submitted: false,
                    raw_crossing_to_qualified_ms: u64::try_from(trigger.persistence_ms)
                        .unwrap_or_default(),
                    ingest_to_decision_ms: u64::try_from(hot_path_started.elapsed().as_millis())
                        .unwrap_or(u64::MAX),
                    hot_evaluation_micros: u64::try_from(hot_path_started.elapsed().as_micros())
                        .unwrap_or(u64::MAX),
                },
            );
            return Ok(());
        };
        if let Some(closure) = protection_closure.as_ref()
            && entry.evaluation.candidate.max_loss_micros
                > closure.protection.root_maximum_loss_micros
        {
            let _ = self
                .simulation
                .finalize_loss_protection_attempt(closure, false);
            self.record_fast_decision(
                event.session_id,
                FastRuntimeDecision {
                    trigger: trigger.clone(),
                    fire: None,
                    runtime_disposition: "FLAT_PROTECTED".to_owned(),
                    runtime_reasons: vec!["REVERSAL_RISK_EXCEEDS_ROOT_RISK".to_owned()],
                    submitted: false,
                    raw_crossing_to_qualified_ms: u64::try_from(trigger.persistence_ms)
                        .unwrap_or_default(),
                    ingest_to_decision_ms: u64::try_from(hot_path_started.elapsed().as_millis())
                        .unwrap_or(u64::MAX),
                    hot_evaluation_micros: u64::try_from(hot_path_started.elapsed().as_micros())
                        .unwrap_or(u64::MAX),
                },
            );
            return Ok(());
        }
        let entry_direction = entry.ticket.candidate.direction;
        let primed_opposite = (!reversal_ready && !open_symbol)
            .then(|| {
                self.cheapest_primed_protection(
                    &symbol,
                    opposite_wave_direction(entry_direction),
                    event.decision_timestamp,
                    entry.evaluation.candidate.max_loss_micros,
                )
            })
            .flatten();
        if !reversal_ready && !open_symbol && primed_opposite.is_none() {
            self.record_fast_decision(
                event.session_id,
                FastRuntimeDecision {
                    trigger: trigger.clone(),
                    fire: None,
                    runtime_disposition: "HOLD".to_owned(),
                    runtime_reasons: vec!["LOSS_PROTECTION_NOT_PRIMED".to_owned()],
                    submitted: false,
                    raw_crossing_to_qualified_ms: u64::try_from(trigger.persistence_ms)
                        .unwrap_or_default(),
                    ingest_to_decision_ms: u64::try_from(hot_path_started.elapsed().as_millis())
                        .unwrap_or(u64::MAX),
                    hot_evaluation_micros: u64::try_from(hot_path_started.elapsed().as_micros())
                        .unwrap_or(u64::MAX),
                },
            );
            return Ok(());
        }
        let (consider_passed, consider_reasons) = self.simulation.dynamic_candidate_gate(
            &symbol,
            &entry.evaluation,
            event.decision_timestamp,
            reversal_ready,
        );
        let matching_wave = wave_evaluation
            .as_ref()
            .filter(|evaluation| evaluation.wave.direction == direction);
        let wave_started_at = matching_wave
            .and_then(|evaluation| evaluation.wave.wave_started_at)
            .filter(|started_at| *started_at <= event.decision_timestamp)
            .unwrap_or(trigger.ignition_at);
        let wave_id = matching_wave
            .and_then(|evaluation| evaluation.wave.wave_id)
            .unwrap_or_else(|| {
                tasty6_core::WaveId::derived(&format!(
                    "fast-wave/{symbol}/{}/{direction:?}",
                    wave_started_at.timestamp_millis()
                ))
            });
        let wave_key = wave_id.to_string();
        let wave_age_seconds = (event.decision_timestamp - wave_started_at)
            .num_milliseconds()
            .max(0) as f64
            / 1_000.0;
        let predicted_total_seconds = f64::from(entry.horizon_seconds.max(1));
        let remaining = entry
            .ticket
            .candidate
            .remaining_excursion
            .estimate(wave_age_seconds)
            .unwrap_or(tasty6_wave::RemainingExcursionPoint {
                age_seconds: wave_age_seconds,
                conservative_move_bps: 0.0,
                expected_remaining_seconds: 0.0,
            });
        let quote_observed_at = entry
            .ticket
            .candidate
            .legs
            .iter()
            .map(|leg| {
                self.simulation
                    .quotes
                    .get(&leg.contract_key)
                    .map_or(leg.quote_observed_at, |quote| quote.received_at)
            })
            .min()
            .unwrap_or(entry.ticket.armed_at);
        let fire_started = Instant::now();
        let mut fire_trigger = trigger.clone();
        if fire_trigger.symbol != entry.ticket.candidate.symbol {
            fire_trigger
                .symbol
                .clone_from(&entry.ticket.candidate.symbol);
        }
        let decision = decide_fire(
            &fire_trigger,
            &entry.ticket,
            &entry.veto,
            &DynamicFireState {
                now: event.decision_timestamp,
                quote_observed_at,
                risk_open: consider_passed,
                consider_recheck_passed: consider_passed,
                already_fired_for_wave: self.fast_entry.fired_waves.contains(&wave_key),
                wave_id,
                wave_started_at,
                predicted_total_seconds,
                predicted_remaining_seconds: remaining.expected_remaining_seconds,
                remaining_move_bps: remaining.conservative_move_bps,
                processing_latency_ms: i64::try_from(hot_path_started.elapsed().as_millis())
                    .unwrap_or(i64::MAX),
            },
            FireGatePolicy::default(),
        );
        self.performance
            .record("fast_fire_decision", fire_started.elapsed());
        let mut submitted = false;
        let mut runtime_reasons = consider_reasons;
        if !managed_positions.is_empty() {
            runtime_reasons.push(format!(
                "WAVE_MANAGEMENT_EXIT_REQUESTED_FOR_{}_POSITIONS",
                managed_positions.len()
            ));
        }
        if reversal_ready {
            runtime_reasons.push("ONE_SHOT_LOSS_PROTECTION_READY".to_owned());
        }
        if trigger.symbol != entry.ticket.candidate.symbol {
            runtime_reasons.push(format!("PRIMARY_PROXY_FOR_{}_IGNITION", trigger.symbol));
        }
        if decision.disposition == FireDisposition::FireSim {
            let submit_started = Instant::now();
            let selected_before = self.simulation.selected_orders;
            self.simulation.forced_candidate_id =
                Some(entry.evaluation.candidate.candidate_id.to_string());
            self.simulation.forced_wave_id = Some(wave_id);
            self.simulation.forced_trade_learning_context = Some(RuntimeTradeLearningContext {
                trigger_score: trigger.score,
                trigger_persistence_ms: trigger.persistence_ms.max(0),
                wave_age_ms: (event.decision_timestamp - wave_started_at)
                    .num_milliseconds()
                    .max(0),
                remaining_move_bps: remaining.conservative_move_bps,
                decision_latency_ms: decision.decision_latency_ms.max(0),
            });
            self.simulation.forced_reversal = reversal_ready;
            let loss_protection = if let Some(closure) = protection_closure.as_ref() {
                let mut protection = closure.protection.clone();
                protection.parent_position_id = Some(closure.parent_position_id.clone());
                protection.generation = 1;
                protection.reversals_used = protection.maximum_reversals;
                protection.opposite_direction = opposite_wave_direction(entry_direction);
                protection.primed_candidate_id =
                    entry.evaluation.candidate.candidate_id.to_string();
                protection.primed_at = event.decision_timestamp;
                protection.state = LossProtectionState::ReversalRequested;
                protection.original_realized_pnl_micros = closure.original_realized_pnl_micros;
                Some(protection)
            } else {
                primed_opposite.as_ref().map(|protection_entry| {
                    let root_risk = entry.evaluation.candidate.max_loss_micros.max(1);
                    RuntimeLossProtection {
                        policy_version: LOSS_PROTECTION_POLICY_VERSION.to_owned(),
                        reversal_chain_id: format!(
                            "LOSS-PROTECTION/{symbol}/{wave_id}/{}",
                            event.decision_timestamp.timestamp_millis()
                        ),
                        root_position_id: String::new(),
                        parent_position_id: None,
                        generation: 0,
                        maximum_reversals: LOSS_PROTECTION_MAX_REVERSALS,
                        reversals_used: 0,
                        opposite_direction: opposite_wave_direction(entry_direction),
                        primed_candidate_id: protection_entry
                            .evaluation
                            .candidate
                            .candidate_id
                            .to_string(),
                        primed_at: event.decision_timestamp,
                        state: LossProtectionState::Primed,
                        loss_marks: 0,
                        latest_adverse_excursion_return_on_risk: None,
                        activated_at: None,
                        activated_loss_return_on_risk: None,
                        root_maximum_loss_micros: root_risk,
                        original_realized_pnl_micros: 0,
                        recovery_target_pnl_micros: loss_protection_recovery_target(root_risk),
                    }
                })
            };
            self.simulation.forced_loss_protection = loss_protection;
            let breakout_family = [entry.evaluation.candidate.kind];
            let submission = self.simulation.consider_with_wave(
                &symbol,
                entry.probability_up,
                std::slice::from_ref(&entry.evaluation),
                entry.veto.accepted,
                &breakout_family,
                entry.horizon_seconds,
                RunDirection::None,
                false,
                None,
            );
            self.simulation.forced_candidate_id = None;
            self.simulation.forced_wave_id = None;
            self.simulation.forced_trade_learning_context = None;
            self.simulation.forced_reversal = false;
            self.simulation.forced_loss_protection = None;
            if let Err(error) = submission {
                if let Some(closure) = protection_closure.as_ref() {
                    let _ = self
                        .simulation
                        .finalize_loss_protection_attempt(closure, false);
                }
                return Err(error);
            }
            submitted = self.simulation.selected_orders > selected_before;
            if submitted {
                self.fast_entry.latency.record_submit(
                    u64::try_from(submit_started.elapsed().as_millis()).unwrap_or(u64::MAX),
                );
                self.fast_entry.fired_waves.insert(wave_key);
                runtime_reasons.push(if self.fast_wave_activation.is_some() {
                    "FAST_QUALIFIED_SIM_ORDER_SUBMITTED".to_owned()
                } else {
                    "FAST_SIM_LEARNING_ORDER_SUBMITTED".to_owned()
                });
            } else {
                runtime_reasons.push("FINAL_CONSIDER_REJECTED".to_owned());
            }
        }
        if let Some(closure) = protection_closure.as_ref() {
            let protection_state = self
                .simulation
                .finalize_loss_protection_attempt(closure, submitted);
            runtime_reasons.push(
                match protection_state {
                    Some(LossProtectionState::Reversed) => {
                        "ONE_SHOT_LOSS_PROTECTION_REVERSAL_FILLED"
                    }
                    Some(LossProtectionState::ReversalRequested) => {
                        "ONE_SHOT_LOSS_PROTECTION_REVERSAL_PENDING"
                    }
                    _ => "ONE_SHOT_LOSS_PROTECTION_FLAT_NO_REENTRY",
                }
                .to_owned(),
            );
        }
        self.record_fast_decision(
            event.session_id,
            FastRuntimeDecision {
                trigger: trigger.clone(),
                fire: Some(decision),
                runtime_disposition: if submitted {
                    "SIM_SUBMITTED".to_owned()
                } else {
                    "LEARNING_OR_HOLD".to_owned()
                },
                runtime_reasons,
                submitted,
                raw_crossing_to_qualified_ms: u64::try_from(trigger.persistence_ms)
                    .unwrap_or_default(),
                ingest_to_decision_ms: u64::try_from(hot_path_started.elapsed().as_millis())
                    .unwrap_or(u64::MAX),
                hot_evaluation_micros: u64::try_from(hot_path_started.elapsed().as_micros())
                    .unwrap_or(u64::MAX),
            },
        );
        self.dirty = true;
        Ok(())
    }

    fn capture_fast_flow_event(&mut self, symbol: &str, event: &EventEnvelope) {
        let direct_underlying = self.builders.contains_key(symbol);
        let option_underlying = self
            .option_surfaces
            .contract_underlying
            .get(symbol)
            .cloned();
        let Some(underlying) = direct_underlying
            .then(|| symbol.to_owned())
            .or(option_underlying.clone())
        else {
            return;
        };
        let bucket_id = event.decision_timestamp.timestamp_millis().div_euclid(250);
        let buckets = self.fast_entry.flows.entry(underlying.clone()).or_default();
        if buckets
            .back()
            .is_none_or(|bucket| bucket.bucket != bucket_id)
        {
            buckets.push_back(FastFlowBucket {
                bucket: bucket_id,
                ..FastFlowBucket::default()
            });
        }
        let Some(bucket) = buckets.back_mut() else {
            return;
        };
        let fields = event.payload.get("fields").unwrap_or(&Value::Null);
        let volume = number(fields, "size")
            .or_else(|| number(fields, "lastSize"))
            .or_else(|| number(fields, "quantity"))
            .filter(|value| value.is_finite() && *value > 0.0)
            .unwrap_or(1.0);
        if event.event_type == "MARKET_TRADE" {
            if option_underlying.is_some() {
                bucket.option_volume += volume;
                bucket.option_trades = bucket.option_trades.saturating_add(1);
                let contract = self
                    .option_surfaces
                    .selected_by_underlying
                    .get(&underlying)
                    .and_then(|contracts| contracts.get(symbol));
                let side = contract.map_or(0.0, |contract| {
                    if contract.right == OptionRight::Call {
                        1.0
                    } else {
                        -1.0
                    }
                });
                let delta = self
                    .option_surfaces
                    .histories
                    .get(symbol)
                    .and_then(|history| history.greeks.back())
                    .and_then(|greeks| number(&greeks.fields, "delta"))
                    .map_or(1.0, f64::abs);
                bucket.delta_flow += side * delta * volume;
            } else {
                bucket.underlying_volume += volume;
            }
        }
        if event.event_type == "MARKET_GREEKS"
            && let Some(iv) =
                number(fields, "volatility").filter(|value| value.is_finite() && *value >= 0.0)
        {
            bucket.iv_sum += iv;
            bucket.iv_count = bucket.iv_count.saturating_add(1);
        }
        while buckets.len() > 240 {
            let _ = buckets.pop_front();
        }
    }

    fn apply(&mut self, event: &EventEnvelope) -> Result<()> {
        let apply_started = Instant::now();
        self.source_records = self.source_records.saturating_add(1);
        let source_age_seconds =
            (self.clock(event.decision_timestamp) - event.decision_timestamp).num_seconds();
        self.recovering_from_source_history = source_age_seconds > LIVE_TAIL_THRESHOLD_SECONDS;
        // Provider event types can arrive out of timestamp order. Freshness represents progress
        // at the journal tail and must never regress because an older Greek/summary followed a
        // newer quote.
        self.last_snapshot_at = Some(
            self.last_snapshot_at
                .map_or(event.decision_timestamp, |prior| {
                    prior.max(event.decision_timestamp)
                }),
        );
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
        if event.event_type == "OPTION_SUBSCRIPTION_CHANGED"
            && event.payload.get("state").and_then(Value::as_str) == Some("UNSUBSCRIBED")
            && let Some(underlying) = event
                .payload
                .get("underlying_symbol")
                .and_then(Value::as_str)
        {
            let underlying = underlying.to_ascii_uppercase();
            self.fast_entry.release_option_root(&underlying);
            self.simulation.forecast_gates.remove(&underlying);
        }
        self.performance
            .record("option_surface_update", option_surface_started.elapsed());
        let simulation_started = Instant::now();
        self.simulation.observe_market_event(event)?;
        self.performance
            .record("simulation_market_update", simulation_started.elapsed());
        self.run_fast_hot_path(event)?;
        let simulation_commit_started = Instant::now();
        self.persist_simulation_evidence(event.session_id)?;
        self.persist_daily_sim_state()?;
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
                } else if let Some(journal) = &mut self.mover_journal {
                    journal.append(&JournalRecord::from_event(&envelope)?)?;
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
            let mover_focus = tracking
                .roster
                .iter()
                .map(|item| item.symbol.to_ascii_uppercase())
                .collect::<BTreeSet<_>>();
            self.focused_symbols = match self.fast_entry.focus.as_ref() {
                Some(focus) if !focus.watch.is_empty() => focus.watch.iter().cloned().collect(),
                _ => mover_focus,
            };
            self.focused_symbols.insert(self.primary_symbol.clone());
            if self.builders.contains_key("SPY") {
                self.focused_symbols.insert("SPY".to_owned());
            }
            if self.builders.contains_key("QQQ") {
                self.focused_symbols.insert("QQQ".to_owned());
            }
            self.focused_symbols.extend(pins);
            let tracking_event = self.derived_event(
                event.session_id,
                "TRACKING_UPDATE",
                first.decision_timestamp,
                self.mover_engine.config_hash().clone(),
                &tracking,
            )?;
            if !self.recovering_from_source_history
                && let Some(journal) = &mut self.tracking_journal
            {
                journal.append(&JournalRecord::from_event(&tracking_event)?)?;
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
        self.last_snapshot_at = Some(
            self.last_snapshot_at
                .map_or(event.decision_timestamp, |prior| {
                    prior.max(event.decision_timestamp)
                }),
        );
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
            if let Some(journal) = &mut self.prediction_journal {
                journal.append(&JournalRecord::from_event(&disposition)?)?;
            }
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
            if let Some(journal) = &mut self.prediction_journal {
                journal.append(&JournalRecord::from_event(&prediction_event)?)?;
            }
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
                    "probabilityTarget": opportunity.get("probabilityTarget"),
                    "probabilityStop": opportunity.get("probabilityStop"),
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
        if let Some(journal) = &mut self.compatibility_journal {
            journal.append(&JournalRecord::from_event(&envelope)?)?;
        }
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
                "COUNTERFACTUAL_RESEARCH_TRADE_OUTCOME",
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

    fn persist_daily_sim_state(&mut self) -> Result<()> {
        let Some(path) = self.daily_sim_state_file.clone() else {
            return Ok(());
        };
        let state_hash = hash_config(&json!({
            "trading_date": self.simulation.trading_date,
            "selected_orders": self.simulation.selected_orders,
            "filled_orders": self.simulation.filled_orders,
            "closed_pnls": self.simulation.closed_pnls,
        }))?;
        if self.last_daily_sim_state_hash.as_ref() == Some(&state_hash) {
            return Ok(());
        }
        self.projection_writer.write_json(
            &path,
            &DailySimState {
                schema_version: 1,
                trading_date: self.simulation.trading_date,
                selected_orders: self.simulation.selected_orders,
                filled_orders: self.simulation.filled_orders,
                closed_pnls: self.simulation.closed_pnls.clone(),
                updated_at: Utc::now(),
            },
        )?;
        self.last_daily_sim_state_hash = Some(state_hash);
        Ok(())
    }

    fn publish(
        &mut self,
        projection_root: &Path,
        state_dir: &Path,
        snapshot_publisher: Option<&SnapshotPublisher>,
    ) -> Result<()> {
        let publish_started = Instant::now();
        let now = self.clock(self.last_snapshot_at.unwrap_or_else(Utc::now));
        self.poll_fast_magazine(now)?;
        self.flush_fast_warm_evidence()?;
        self.refresh_sensor_feeds();
        self.capture_daily_bars(now);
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
        self.update_control_supervisor(now, freshness_ms, performance_mode)?;
        self.stamp_sensor_size(now);
        if !self.dirty
            && self.last_published_connected == Some(connected)
            && self.last_published_simulation_active == Some(simulation_active)
        {
            return Ok(());
        }
        if self.persist_projection_files {
            fs::create_dir_all(projection_root.join("views"))?;
        }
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
        if let Some(root) = self.wave_state_dir.as_deref() {
            self.projection_writer.write_json(
                &root.join("focus.json"),
                &json!({
                    "schemaVersion": 1,
                    "authority": WAVE_AUTHORITY,
                    "symbols": predictive_focus,
                    "movers": predictive_movers,
                    "generatedAt": now
                }),
            )?;
        }
        let mut published = BTreeMap::new();
        let simulation_evidence = self.fast_entry.latest_evidence.clone();
        let mut warm_projection_inputs = Vec::new();
        let mut accepted_forecast_pins = BTreeSet::new();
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
            self.forecast_sensor_state.insert(
                symbol.to_ascii_uppercase(),
                ForecastSensorState {
                    probability_up: projection.model_up_probability,
                    quality_low: low_or_abstain_forecast_quality(projection.tastycast.as_ref()),
                },
            );
            attach_v4_forecast_center(
                &mut projection,
                self.skill_matrix.as_ref(),
                self.v4_campaign_state.as_ref(),
                now,
            );
            attach_structure_advice(&mut projection)?;
            attach_run_state(&mut projection)?;
            if forecast_is_accepted(&projection) {
                accepted_forecast_pins.insert(symbol.clone());
            }
            projection.discovery_universe = Some(self.discovery_universe.clone());
            attach_wave_trader(
                &mut projection,
                self.wave_state_dir.as_deref(),
                self.wave_activation.as_ref(),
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
            warm_projection_inputs.push(projection.clone());
            if let Some(warmed) = self.fast_entry.warm_projections.get(symbol) {
                apply_warm_option_projection(&mut projection, warmed);
            }
            drop_mismatched_forecast_compatibility(&mut projection);
            attach_wave_chart(&mut projection, self.fast_entry.oi_landscapes.get(symbol))?;
            published.insert(symbol.clone(), projection);
        }
        if connected {
            let magazine_started = Instant::now();
            self.rebuild_fast_magazine(warm_projection_inputs, now)?;
            self.performance
                .record("fast_magazine_build", magazine_started.elapsed());
        }
        let current_generation = self
            .fast_entry
            .magazine
            .as_ref()
            .map(|magazine| magazine.generation_id);
        if let Some(generation_id) = current_generation
            && simulation_active
            && self.fast_entry.control_generation_processed != Some(generation_id)
        {
            let selection_started = Instant::now();
            let moving_symbols = self
                .fast_entry
                .focus
                .as_ref()
                .map_or_else(BTreeSet::new, |focus| {
                    focus.hot.iter().chain(&focus.attack).cloned().collect()
                });
            for evidence in &simulation_evidence {
                let mut research_candidates = Vec::new();
                if evidence.forecast_accepted {
                    research_candidates.extend(evidence.counterfactuals.clone());
                }
                if moving_symbols.contains(&evidence.symbol) {
                    research_candidates.extend(select_motion_exploration_candidates(
                        evidence,
                        generation_id,
                        &self.simulation.counterfactual.online_exploration_learner,
                        &self.simulation.quotes,
                    ));
                }
                self.simulation
                    .consider_counterfactuals(&research_candidates)?;
            }
            self.performance
                .record("counterfactual_selection", selection_started.elapsed());
            self.fast_entry.control_generation_processed = Some(generation_id);
        }
        if let Some(session_id) = self.last_session_id {
            self.persist_simulation_evidence(session_id)?;
        }
        let mut position_pins = self.simulation.open_symbols();
        position_pins.insert(self.primary_symbol.clone());
        if let Some(path) = self.position_pins_file.as_deref() {
            self.projection_writer.write_json(
                path,
                &json!({
                    "symbols": position_pins,
                    "authority": "OPEN_SIM_POSITION_OPTION_PRIORITY"
                }),
            )?;
        }
        if let Some(path) = self.research_pins_file.as_deref() {
            let attack_symbols = self
                .fast_entry
                .focus
                .as_ref()
                .map_or_else(Vec::new, |focus| focus.attack.clone());
            let hot_symbols = self
                .fast_entry
                .focus
                .as_ref()
                .map_or_else(Vec::new, |focus| {
                    focus
                        .hot
                        .iter()
                        .filter(|symbol| !focus.attack.contains(symbol))
                        .cloned()
                        .collect()
                });
            let counterfactual_symbols = self.simulation.counterfactual_open_symbols();
            let mut pins = Vec::new();
            let mut seen = BTreeSet::new();
            for symbol in attack_symbols
                .iter()
                .chain(&hot_symbols)
                .chain(&accepted_forecast_pins)
                .chain(&counterfactual_symbols)
            {
                if seen.insert(symbol.clone()) {
                    pins.push(symbol.clone());
                }
            }
            self.projection_writer.write_json(
                path,
                &json!({
                    "symbols": pins,
                    "attackSymbols": attack_symbols,
                    "hotSymbols": hot_symbols,
                    "authority": "PERSISTENT_DECISION_FOCUS_OPTION_PRIORITY"
                }),
            )?;
        }
        let research_trades = self.merged_research_trades()?;
        self.refresh_decision_traces(now, freshness_ms, connected)?;
        self.flush_fast_warm_evidence()?;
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
        if self.persist_projection_files {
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
            // This manifest is the authority boundary for both the projection server and
            // independent shadow sidecars. Old view files may remain on disk, but they cannot be
            // served or scored.
            self.projection_writer.write_json(
                &projection_root.join("active-views.json"),
                &json!({
                    "schemaVersion": 2,
                    "runId": self.run_id,
                    "sourceSessionId": self.last_session_id,
                    "generatedAt": now,
                    "views": active_views,
                }),
            )?;
        }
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
            if self.persist_projection_files {
                self.projection_writer.write_json(
                    &projection_root.join("views").join(format!("{symbol}.json")),
                    projection,
                )?;
            }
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
        self.projection_writer.write_json(
            &state_dir.join("fast-entry.json"),
            &json!({
                "schemaVersion": 1,
                "runtimeVersion": FAST_WAVE_RUNTIME_VERSION,
                "authority": FAST_WAVE_AUTHORITY,
                "activationState": if self.fast_wave_activation.is_some() { "QUALIFIED_SIM_ACTIVE" } else { "SIM_LEARNING_ACTIVE" },
                "auditMode": if self.fast_entry_journal.is_some() { "RAM_JOURNAL" } else { "DISCARD_AFTER_DECISION" },
                "magazine": self.fast_entry.magazine,
                "protectionShelves": self.fast_entry.protection_entries.len(),
                "actionFocus": self.fast_entry.focus,
                "actionScores": self.fast_entry.action_scores,
                "oiLandscapes": self.fast_entry.oi_landscapes,
                "recentDecisions": self.fast_entry.decisions,
                "decisionTraces": self.fast_entry.decision_traces,
                "fireDecisions": self.fast_entry.fire_decisions,
                "shadowEligible": self.fast_entry.shadow_eligible,
                "simSubmissions": self.fast_entry.sim_submissions,
                "lastDecisionLatencyMs": self.fast_entry.last_decision_latency_ms,
                "medianRawCrossingToQualifiedMs": self.fast_entry.latency.median_raw_crossing_to_qualified_ms(),
                "p95IngestToDecisionMs": self.fast_entry.latency.p95_ingest_to_decision_ms(),
                "p99HotEvaluationMicros": self.fast_entry.latency.p99_hot_evaluation_micros(),
                "p95DecisionToSubmitMs": self.fast_entry.latency.p95_decision_to_submit_ms(),
                "warmBuildInFlight": !self.fast_entry.warm_jobs.is_empty(),
                "warmBuildFailures": self.fast_entry.warm_failures,
                "warmAuditPending": self.fast_entry.warm_audit_pending,
                "pendingDecisionJournals": self.fast_entry.pending_decisions.len(),
                "auditOverflows": self.fast_entry.audit_overflows,
                "pendingTraceAudits": self.fast_entry.pending_trace_audits.len(),
                "traceAuditOverflows": self.fast_entry.trace_audit_overflows,
                "generatedAt": now,
            }),
        )?;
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
                "research_evidence_mode": if self.fast_entry_journal.is_some() { "RAM_JOURNAL" } else { "DISCARD_AFTER_DECISION" },
                "new_sim_entries_paused": self.simulation.entries_paused(),
                "operator_entries_paused": self.simulation.new_entries_paused,
                "audit_backpressure_paused": self.simulation.audit_backpressure_paused,
                "compatibility_gate_mode": self.compatibility_policy.mode,
                "compatibility_policy_version": self.compatibility_policy.policy_version,
                "recovering_from_source_history": self.recovering_from_source_history,
                "performance_mode": performance_mode,
                "simulation_active": simulation_active,
                "fast_wave_activation": if self.fast_wave_activation.is_some() { "QUALIFIED_SIM_ACTIVE" } else { "SIM_LEARNING_ACTIVE" },
                "fast_magazine_armed": self.fast_entry.magazine.as_ref().map_or(0, |magazine| magazine.tickets.iter().filter(|ticket| ticket.armed_at <= now && now <= ticket.armed_until).count()),
                "fast_magazine_expired": self.fast_entry.magazine.as_ref().map_or(0, |magazine| magazine.tickets.iter().filter(|ticket| now > ticket.armed_until).count()),
                "fast_magazine_staged": self.fast_entry.magazine.as_ref().map_or(0, |magazine| magazine.staged.len()),
                "fast_magazine_blocked": self.fast_entry.magazine.as_ref().map_or(0, |magazine| magazine.blocked.len()),
                "fast_fire_decisions": self.fast_entry.fire_decisions,
                "fast_entry_events": self.fast_entry_events,
                "fast_shadow_eligible": self.fast_entry.shadow_eligible,
                "fast_sim_submissions": self.fast_entry.sim_submissions,
                "fast_warm_build_in_flight": !self.fast_entry.warm_jobs.is_empty(),
                "fast_warm_build_failures": self.fast_entry.warm_failures,
                "fast_oi_landscape_symbols": self.fast_entry.oi_landscapes.len(),
                "fast_oi_symbols": self.fast_entry.oi_landscapes.keys().collect::<Vec<_>>(),
                "fast_pending_decision_journals": self.fast_entry.pending_decisions.len(),
                "fast_audit_overflows": self.fast_entry.audit_overflows,
                "fast_pending_trace_audits": self.fast_entry.pending_trace_audits.len(),
                "fast_trace_audit_overflows": self.fast_entry.trace_audit_overflows,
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
        self.publish_heart(
            projection_root,
            state_dir,
            now,
            connected,
            simulation_active,
            performance_mode,
            freshness_ms,
        )?;
        self.last_published_connected = Some(connected);
        self.last_published_simulation_active = Some(simulation_active);
        self.dirty = false;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn publish_heart(
        &mut self,
        projection_root: &Path,
        state_dir: &Path,
        now: DateTime<Utc>,
        connected: bool,
        simulation_active: bool,
        performance_mode: PerformanceMode,
        freshness_ms: u64,
    ) -> Result<()> {
        let snapshot = self.heart_snapshot(
            now,
            connected,
            simulation_active,
            performance_mode,
            freshness_ms,
        );
        self.projection_writer
            .write_json(&state_dir.join("heart.json"), &snapshot)?;
        if self.persist_projection_files {
            self.projection_writer
                .write_json(&projection_root.join("heart.json"), &snapshot)?;
        }
        let bytes = serde_json::to_vec(&snapshot)?;
        let digest: [u8; 32] = Sha256::digest(&bytes).into();
        if self.last_heart_signature.as_ref() == Some(&digest) {
            return Ok(());
        }
        self.last_heart_signature = Some(digest);
        if let Some(writer) = self.heart_jsonl.as_mut() {
            writer.write_all(&bytes)?;
            writer.write_all(b"\n")?;
            writer.flush()?;
        }
        Ok(())
    }

    fn heart_snapshot(
        &self,
        now: DateTime<Utc>,
        connected: bool,
        simulation_active: bool,
        performance_mode: PerformanceMode,
        freshness_ms: u64,
    ) -> Value {
        let magazine = self.fast_entry.magazine.as_ref();
        let mut blocked_reasons = BTreeMap::<String, u64>::new();
        if let Some(magazine) = magazine {
            for blocked in &magazine.blocked {
                for reason in &blocked.reasons {
                    *blocked_reasons
                        .entry(arm_block_reason_code(reason).to_owned())
                        .or_insert(0) += 1;
                }
                for code in &blocked.candidate.consider.reason_codes {
                    *blocked_reasons.entry(code.clone()).or_insert(0) += 1;
                }
            }
        }
        let traces = self
            .fast_entry
            .decision_traces
            .iter()
            .map(|trace| {
                json!({
                    "symbol": trace.symbol,
                    "primary": trace.primary_blocker.as_ref().map(|blocker| blocker.code.clone()),
                    "lane": trace.primary_blocker.as_ref().map(|blocker| blocker.lane),
                    "disposition": trace.disposition,
                })
            })
            .collect::<Vec<_>>();
        let last_decision = self.fast_entry.decisions.back();
        let focus = self.fast_entry.focus.as_ref();
        json!({
            "schemaVersion": 1,
            "authority": "DEBUG_HEART_NO_EXECUTION_AUTHORITY",
            "clock": if self.debug_event_clock { "EVENT" } else { "WALL" },
            "now": now,
            "runId": self.run_id,
            "source": {
                "records": self.source_records,
                "lastEventAt": self.last_snapshot_at,
                "lagMs": freshness_ms,
                "recovering": self.recovering_from_source_history,
                "connected": connected,
                "simulationActive": simulation_active,
                "performanceMode": performance_mode,
            },
            "focus": {
                "watch": focus.map(|item| item.watch.clone()).unwrap_or_default(),
                "hot": focus.map(|item| item.hot.clone()).unwrap_or_default(),
                "attack": focus.map(|item| item.attack.clone()).unwrap_or_default(),
            },
            "magazine": {
                "tickets": magazine.map_or(0, |item| item.tickets.len()),
                "staged": magazine.map_or(0, |item| item.staged.len()),
                "blocked": magazine.map_or(0, |item| item.blocked.len()),
                "blockedReasons": blocked_reasons,
            },
            "hot": {
                "fires": self.fast_entry.fire_decisions,
                "submissions": self.fast_entry.sim_submissions,
                "lastDisposition": last_decision.map(|item| item.runtime_disposition.clone()),
                "lastReasons": last_decision.map(|item| item.runtime_reasons.clone()),
            },
            "traces": traces,
            "sim": {
                "selected": self.simulation.selected_orders,
                "filled": self.simulation.filled_orders,
                "closed": self.simulation.closed_pnls.len(),
                "rejections": self.simulation.selection_rejections,
            },
            "positions": self.simulation
                .positions
                .values()
                .filter(|state| state.position.status != PositionStatus::Closed)
                .map(|state| {
                    let latest = state.latest.as_ref();
                    json!({
                        "id": state.position.position_id,
                        "symbol": state.position.symbol,
                        "structure": state.position.structure,
                        "phase": state.position.leg_phase,
                        "ror": latest.map(|update| update.decision.return_on_risk),
                        "action": latest.map(|update| format!("{:?}", update.decision.action)),
                        "intel": latest.and_then(|update| update.decision.intel.as_ref()).map(|intel| json!({
                            "action": intel.action,
                            "targetContractId": intel.target_contract_id,
                            "evFlatten": intel.ev_flatten,
                            "evHold": intel.ev_hold,
                            "evLift": intel.ev_lift,
                            "reasons": intel.reason_codes,
                        })),
                        "legs": latest.map(|update| {
                            update.mark.legs.iter().map(|leg| json!({
                                "contractId": leg.contract_id,
                                "side": leg.side,
                                "value": leg.liquidation_value_micros,
                            })).collect::<Vec<_>>()
                        }),
                    })
                })
                .collect::<Vec<_>>(),
            "brokerWrite": "NONE",
        })
    }

    fn refresh_decision_traces(
        &mut self,
        now: DateTime<Utc>,
        freshness_ms: u64,
        connected: bool,
    ) -> Result<()> {
        let mut symbols = Vec::new();
        let mut seen = BTreeSet::new();
        let mut push = |symbol: &str| {
            let normalized = symbol.to_ascii_uppercase();
            if seen.insert(normalized.clone()) {
                symbols.push(normalized);
            }
        };
        for state in self
            .simulation
            .positions
            .values()
            .filter(|state| state.position.status != PositionStatus::Closed)
        {
            push(&state.position.symbol);
        }
        push(&self.primary_symbol);
        if let Some(focus) = &self.fast_entry.focus {
            for symbol in focus
                .attack
                .iter()
                .chain(focus.hot.iter())
                .chain(focus.watch.iter())
            {
                push(symbol);
            }
        }
        if let Some(magazine) = &self.fast_entry.magazine {
            for symbol in magazine
                .tickets
                .iter()
                .map(|item| item.candidate.symbol.as_str())
                .chain(
                    magazine
                        .staged
                        .iter()
                        .map(|item| item.candidate.symbol.as_str()),
                )
                .chain(
                    magazine
                        .blocked
                        .iter()
                        .map(|item| item.candidate.symbol.as_str()),
                )
            {
                push(symbol);
            }
        }
        for symbol in self.fast_entry.latest_triggers.keys() {
            push(symbol);
        }
        symbols.truncate(FAST_WAVE_TRACE_SYMBOL_LIMIT);
        let active_symbols = symbols.iter().cloned().collect::<BTreeSet<_>>();
        self.fast_entry
            .latest_triggers
            .retain(|symbol, _| active_symbols.contains(symbol));
        self.fast_entry
            .decision_trace_signatures
            .retain(|symbol, _| active_symbols.contains(symbol));

        let mut reducer = std::mem::take(&mut self.fast_entry.decision_trace_reducer);
        reducer.retain_symbols(&active_symbols);
        let traces = symbols
            .iter()
            .map(|symbol| {
                self.build_decision_trace(symbol, now, freshness_ms, connected, &mut reducer)
            })
            .collect();
        if let Some(session_id) = self.last_session_id {
            for trace in &traces {
                let signature = decision_trace_signature(trace)?;
                if self.fast_entry.decision_trace_signatures.get(&trace.symbol) != Some(&signature)
                {
                    self.fast_entry
                        .decision_trace_signatures
                        .insert(trace.symbol.clone(), signature);
                    if self.fast_entry.pending_trace_audits.len() >= FAST_WAVE_PENDING_AUDIT_LIMIT {
                        let _ = self.fast_entry.pending_trace_audits.pop_front();
                        self.fast_entry.trace_audit_overflows =
                            self.fast_entry.trace_audit_overflows.saturating_add(1);
                        self.performance.increment("fast_trace_audit_overflow", 1);
                    }
                    self.fast_entry
                        .pending_trace_audits
                        .push_back((session_id, trace.clone()));
                }
            }
        }
        self.fast_entry.decision_trace_reducer = reducer;
        self.fast_entry.decision_traces = traces;
        Ok(())
    }

    #[allow(clippy::too_many_lines)]
    fn build_decision_trace(
        &self,
        symbol: &str,
        now: DateTime<Utc>,
        freshness_ms: u64,
        connected: bool,
        reducer: &mut DecisionTraceReducer,
    ) -> DecisionTraceView {
        let mut trace = DecisionTraceView::empty(symbol, now);
        let focus = self.fast_entry.focus.as_ref();
        let watched = focus.is_some_and(|focus| focus.watch.iter().any(|item| item == symbol));
        let hot = focus.is_some_and(|focus| focus.hot.iter().any(|item| item == symbol));
        let attacked = focus.is_some_and(|focus| focus.attack.iter().any(|item| item == symbol));
        let action = self.fast_entry.action_scores.get(symbol);
        let open_symbol = self.simulation.positions.values().any(|state| {
            state.position.symbol == symbol && state.position.status != PositionStatus::Closed
        });
        let attention_at = action.map_or(now, |score| score.observed_at);
        let focus_policy = FocusPolicy::default();

        let mut stages = Vec::new();
        let mut add_stage = |stage: DecisionTraceStageView| {
            stages.push(reducer.reduce_stage(symbol, stage));
        };
        add_stage(DecisionTraceStageView::new(
            DecisionTraceLane::System,
            DecisionTraceStage::SourceHealth,
            if connected && !self.recovering_from_source_history {
                DecisionTraceStatus::Passed
            } else {
                DecisionTraceStatus::Blocked
            },
            self.last_snapshot_at.unwrap_or(now),
            vec![if connected {
                "SOURCE_HEALTHY".to_owned()
            } else {
                "SOURCE_STALE".to_owned()
            }],
            vec![DecisionTraceFact::numeric(
                "sourceAge",
                trace_u64(freshness_ms),
                30_000.0,
                "ms",
            )],
            self.last_session_id
                .map(|session| vec![session.to_string()])
                .unwrap_or_default(),
            "SESSION_SOURCE_HEALTH_V1",
        ));
        add_stage(DecisionTraceStageView::new(
            DecisionTraceLane::Attention,
            DecisionTraceStage::Discovered,
            DecisionTraceStatus::Passed,
            attention_at,
            vec!["SYMBOL_DISCOVERED".to_owned()],
            Vec::new(),
            action
                .map(|score| vec![score.action_snapshot_id.to_string()])
                .unwrap_or_default(),
            action.map_or("ACTION_HUNTER_V1", |score| &score.scoring_version),
        ));
        let action_score = action.map_or(0.0, |score| score.score);
        add_stage(DecisionTraceStageView::new(
            DecisionTraceLane::Attention,
            DecisionTraceStage::Watched,
            if watched || hot || attacked || open_symbol {
                DecisionTraceStatus::Passed
            } else {
                DecisionTraceStatus::Waiting
            },
            attention_at,
            vec![if watched || hot || attacked || open_symbol {
                "WATCH_LANE_REACHED".to_owned()
            } else {
                "NOT_IN_WATCH_LANE".to_owned()
            }],
            vec![DecisionTraceFact::numeric(
                "actionScore",
                action_score,
                focus_policy.watch_minimum_score,
                "score",
            )],
            Vec::new(),
            &focus_policy.allocator_version,
        ));
        add_stage(DecisionTraceStageView::new(
            DecisionTraceLane::Attention,
            DecisionTraceStage::Hot,
            if hot || attacked || open_symbol {
                DecisionTraceStatus::Ready
            } else {
                DecisionTraceStatus::Waiting
            },
            attention_at,
            vec![if hot || attacked || open_symbol {
                "HOT_LANE_REACHED".to_owned()
            } else {
                "NOT_IN_HOT_LANE".to_owned()
            }],
            vec![DecisionTraceFact::numeric(
                "actionScore",
                action_score,
                focus_policy.hot_minimum_score,
                "score",
            )],
            Vec::new(),
            &focus_policy.allocator_version,
        ));
        add_stage(DecisionTraceStageView::new(
            DecisionTraceLane::Attention,
            DecisionTraceStage::Attack,
            if attacked || open_symbol {
                DecisionTraceStatus::Ready
            } else {
                DecisionTraceStatus::Waiting
            },
            attention_at,
            vec![if attacked || open_symbol {
                "ATTACK_LANE_REACHED".to_owned()
            } else {
                "NOT_IN_ATTACK_LANE".to_owned()
            }],
            vec![DecisionTraceFact::numeric(
                "actionScore",
                action_score,
                focus_policy.attack_minimum_score,
                "score",
            )],
            Vec::new(),
            &focus_policy.allocator_version,
        ));

        let mut candidate_traces = Vec::new();
        let mut magazine_at = now;
        let mut generation_id = None;
        if let Some(magazine) = &self.fast_entry.magazine {
            magazine_at = magazine.built_at;
            generation_id = Some(magazine.generation_id.to_string());
            for ticket in magazine
                .tickets
                .iter()
                .filter(|ticket| ticket.candidate.symbol == symbol)
            {
                candidate_traces.push(candidate_decision_trace(
                    &ticket.candidate,
                    Some(ticket.armed_ticket_id.to_string()),
                    if now <= ticket.armed_until {
                        "ARMED"
                    } else {
                        "EXPIRED"
                    },
                    &[],
                    now,
                ));
            }
            for item in magazine
                .staged
                .iter()
                .filter(|item| item.candidate.symbol == symbol)
            {
                candidate_traces.push(candidate_decision_trace(
                    &item.candidate,
                    None,
                    "STAGED",
                    &item.reasons,
                    now,
                ));
            }
            for item in magazine
                .blocked
                .iter()
                .filter(|item| item.candidate.symbol == symbol)
            {
                candidate_traces.push(candidate_decision_trace(
                    &item.candidate,
                    None,
                    "BLOCKED",
                    &item.reasons,
                    now,
                ));
            }
        }
        candidate_traces.sort_by(|left, right| {
            left.state
                .cmp(&right.state)
                .then_with(|| left.direction.cmp(&right.direction))
                .then_with(|| left.structure.cmp(&right.structure))
        });
        let candidate_count = candidate_traces.len();
        let armed_count = candidate_traces
            .iter()
            .filter(|candidate| candidate.state == "ARMED")
            .count();
        add_stage(DecisionTraceStageView::new(
            DecisionTraceLane::Warm,
            DecisionTraceStage::CandidateBuilt,
            if candidate_count > 0 {
                DecisionTraceStatus::Passed
            } else if !self.fast_entry.warm_jobs.is_empty() {
                DecisionTraceStatus::Waiting
            } else {
                DecisionTraceStatus::Blocked
            },
            magazine_at,
            vec![if candidate_count > 0 {
                "CANDIDATES_BUILT".to_owned()
            } else if !self.fast_entry.warm_jobs.is_empty() {
                "MAGAZINE_BUILD_IN_FLIGHT".to_owned()
            } else {
                "NO_CANDIDATE_BUILT".to_owned()
            }],
            vec![DecisionTraceFact::text(
                "candidateCount",
                candidate_count.to_string(),
            )],
            generation_id.iter().cloned().collect(),
            MAGAZINE_POLICY_VERSION,
        ));
        add_stage(DecisionTraceStageView::new(
            DecisionTraceLane::Warm,
            DecisionTraceStage::Staged,
            if candidate_count > 0 {
                DecisionTraceStatus::Passed
            } else {
                DecisionTraceStatus::NotReached
            },
            magazine_at,
            vec![if candidate_count > 0 {
                "CANDIDATE_SHELVES_PRESENT".to_owned()
            } else {
                "NO_CANDIDATE_SHELF".to_owned()
            }],
            Vec::new(),
            generation_id.iter().cloned().collect(),
            MAGAZINE_POLICY_VERSION,
        ));
        add_stage(DecisionTraceStageView::new(
            DecisionTraceLane::Warm,
            DecisionTraceStage::Armed,
            if armed_count > 0 {
                DecisionTraceStatus::Ready
            } else if candidate_count > 0 {
                DecisionTraceStatus::Blocked
            } else {
                DecisionTraceStatus::NotReached
            },
            magazine_at,
            vec![if armed_count > 0 {
                "FRESH_ARMED_TICKET_AVAILABLE".to_owned()
            } else if candidate_count > 0 {
                "NO_FRESH_ARMED_TICKET".to_owned()
            } else {
                "ARMING_NOT_REACHED".to_owned()
            }],
            vec![DecisionTraceFact::text(
                "armedCount",
                armed_count.to_string(),
            )],
            candidate_traces
                .iter()
                .filter_map(|candidate| candidate.armed_ticket_id.clone())
                .collect(),
            MAGAZINE_POLICY_VERSION,
        ));

        let wave_evaluation = self
            .fast_entry
            .warm_projections
            .get(symbol)
            .and_then(|warmed| warmed.projection.wave_trader.as_ref())
            .and_then(|value| serde_json::from_value::<WaveEvaluation>(value.clone()).ok());
        let wave_active = wave_evaluation
            .as_ref()
            .is_some_and(|evaluation| evaluation.wave.state.is_active());
        let wave_at = wave_evaluation
            .as_ref()
            .map_or(now, |evaluation| evaluation.wave.observed_at);
        add_stage(DecisionTraceStageView::new(
            DecisionTraceLane::Wave,
            DecisionTraceStage::WaveDetected,
            if wave_active {
                DecisionTraceStatus::Passed
            } else {
                DecisionTraceStatus::Waiting
            },
            wave_at,
            wave_evaluation.as_ref().map_or_else(
                || vec!["NO_ACTIVE_WAVE".to_owned()],
                |evaluation| evaluation.wave.reason_codes.clone(),
            ),
            wave_evaluation
                .as_ref()
                .map_or_else(Vec::new, |evaluation| {
                    vec![DecisionTraceFact::text(
                        "waveState",
                        format!("{:?}", evaluation.wave.state).to_ascii_uppercase(),
                    )]
                }),
            wave_evaluation
                .as_ref()
                .and_then(|evaluation| evaluation.wave.wave_id)
                .map(|wave_id| vec![wave_id.to_string()])
                .unwrap_or_default(),
            wave_evaluation
                .as_ref()
                .map_or("WAVE_DETECTOR_V1", |evaluation| {
                    evaluation.wave.detector_version.as_str()
                }),
        ));

        let trigger = self.fast_entry.latest_triggers.get(symbol);
        let trigger_policy = HotTriggerPolicy::default();
        let trigger_fired = trigger.is_some_and(|trigger| {
            matches!(
                trigger.action,
                tasty6_wave::HotTriggerAction::FireUp
                    | tasty6_wave::HotTriggerAction::FireDown
                    | tasty6_wave::HotTriggerAction::FireRange
            )
        });
        let trigger_at = trigger.map_or(now, |trigger| trigger.observed_at);
        add_stage(DecisionTraceStageView::new(
            DecisionTraceLane::Wave,
            DecisionTraceStage::Triggered,
            if trigger_fired {
                DecisionTraceStatus::Ready
            } else {
                DecisionTraceStatus::Waiting
            },
            trigger_at,
            trigger.map_or_else(
                || vec!["PERSISTENCE_NOT_MET".to_owned()],
                |trigger| trigger.reason_codes.clone(),
            ),
            vec![
                DecisionTraceFact::numeric(
                    "triggerScore",
                    trigger.map_or(0.0, |trigger| trigger.score.abs()),
                    trigger_policy.fire_score,
                    "score",
                ),
                DecisionTraceFact::numeric(
                    "persistence",
                    trigger.map_or(0.0, |trigger| trace_i64(trigger.persistence_ms.max(0))),
                    trace_i64(trigger_policy.persistence_ms),
                    "ms",
                ),
            ],
            trigger
                .map(|trigger| vec![trigger.hot_trigger_id.to_string()])
                .unwrap_or_default(),
            HOT_TRIGGER_VERSION,
        ));

        let latest_decision = self
            .fast_entry
            .decisions
            .iter()
            .rev()
            .find(|decision| decision.trigger.symbol == symbol);
        let fire = latest_decision.and_then(|decision| decision.fire.as_ref());
        let submitted_by_fast_path = latest_decision.is_some_and(|decision| decision.submitted);
        add_stage(DecisionTraceStageView::new(
            DecisionTraceLane::Fire,
            DecisionTraceStage::FireEligible,
            match fire.map(|decision| decision.disposition) {
                Some(FireDisposition::FireSim)
                    if !latest_decision.is_some_and(|decision| {
                        decision
                            .runtime_reasons
                            .iter()
                            .any(|reason| reason == "FINAL_CONSIDER_REJECTED")
                    }) =>
                {
                    DecisionTraceStatus::Ready
                }
                Some(FireDisposition::FireSim | FireDisposition::Hold) => {
                    DecisionTraceStatus::Blocked
                }
                None => DecisionTraceStatus::NotReached,
            },
            fire.map_or(trigger_at, |decision| decision.decided_at),
            fire.map_or_else(
                || vec!["FIRE_GATE_NOT_REACHED".to_owned()],
                |decision| decision.reason_codes.clone(),
            ),
            fire.map_or_else(Vec::new, |decision| {
                vec![DecisionTraceFact::numeric(
                    "decisionLatency",
                    trace_i64(decision.decision_latency_ms),
                    100.0,
                    "ms",
                )]
            }),
            fire.map(|decision| vec![decision.fire_decision_id.to_string()])
                .unwrap_or_default(),
            FIRE_POLICY_VERSION,
        ));

        let latest_order = self
            .simulation
            .orders
            .iter()
            .filter(|(_, order)| order.symbol == symbol)
            .filter_map(|(order_id, order)| {
                order.events.last().map(|event| (order_id, order, event))
            })
            .max_by_key(|(_, _, event)| event.occurred_at);
        let latest_position = self
            .simulation
            .positions
            .values()
            .filter(|state| state.position.symbol == symbol)
            .max_by_key(|state| state.position.opened_at);
        let submitted = latest_order.is_some() || submitted_by_fast_path;
        let filled = latest_order.is_some_and(|(_, _, event)| event.state == OrderState::Filled)
            || latest_position.is_some();
        let terminal_unfilled = latest_order.is_some_and(|(_, _, event)| {
            matches!(
                event.state,
                OrderState::Rejected | OrderState::Cancelled | OrderState::Expired
            ) && event.cumulative_filled_quantity == 0
        });
        let order_at = latest_order.map_or(now, |(_, _, event)| event.occurred_at);
        add_stage(DecisionTraceStageView::new(
            DecisionTraceLane::Execution,
            DecisionTraceStage::Submitted,
            if submitted {
                DecisionTraceStatus::Passed
            } else if fire.is_some_and(|decision| decision.disposition == FireDisposition::FireSim)
            {
                DecisionTraceStatus::Blocked
            } else {
                DecisionTraceStatus::NotReached
            },
            order_at,
            latest_order.map_or_else(
                || {
                    if submitted_by_fast_path {
                        vec!["FAST_SIM_ORDER_SUBMITTED".to_owned()]
                    } else {
                        vec!["SUBMISSION_NOT_REACHED".to_owned()]
                    }
                },
                |(_, _, event)| event.reason_codes.clone(),
            ),
            Vec::new(),
            latest_order
                .map(|(order_id, _, _)| vec![order_id.to_string()])
                .unwrap_or_default(),
            self.simulation.execution_policy.policy_version.clone(),
        ));
        add_stage(DecisionTraceStageView::new(
            DecisionTraceLane::Execution,
            DecisionTraceStage::Filled,
            if filled {
                DecisionTraceStatus::Passed
            } else if terminal_unfilled {
                DecisionTraceStatus::Blocked
            } else if submitted {
                DecisionTraceStatus::Waiting
            } else {
                DecisionTraceStatus::NotReached
            },
            order_at,
            vec![if filled {
                "SIM_FILL_CONFIRMED".to_owned()
            } else if terminal_unfilled {
                latest_order
                    .and_then(|(_, _, event)| event.reason_codes.first().cloned())
                    .unwrap_or_else(|| "SIM_ORDER_TERMINATED_UNFILLED".to_owned())
            } else if submitted {
                "WAITING_FOR_SIM_FILL".to_owned()
            } else {
                "FILL_NOT_REACHED".to_owned()
            }],
            Vec::new(),
            latest_order
                .map(|(order_id, _, _)| vec![order_id.to_string()])
                .unwrap_or_default(),
            latest_order.map_or("SIM_FILL_POLICY_UNAVAILABLE", |(_, _, event)| {
                event.fill_policy_version.as_str()
            }),
        ));
        let position_status = latest_position.map(|state| state.position.status);
        let position_at = latest_position.map_or(now, |state| {
            state
                .latest
                .as_ref()
                .map_or(state.position.opened_at, |update| {
                    update.decision.decided_at
                })
        });
        add_stage(DecisionTraceStageView::new(
            DecisionTraceLane::Position,
            DecisionTraceStage::Managed,
            match position_status {
                Some(PositionStatus::Open | PositionStatus::ExitPending) => {
                    DecisionTraceStatus::Ready
                }
                Some(PositionStatus::Closed) => DecisionTraceStatus::Passed,
                None => DecisionTraceStatus::NotReached,
            },
            position_at,
            latest_position.map_or_else(
                || vec!["POSITION_NOT_REACHED".to_owned()],
                |state| {
                    state.latest.as_ref().map_or_else(
                        || vec!["POSITION_OPEN".to_owned()],
                        |update| update.decision.reason_codes.clone(),
                    )
                },
            ),
            Vec::new(),
            latest_position
                .map(|state| vec![state.position.position_id.clone()])
                .unwrap_or_default(),
            latest_position.map_or("POSITION_POLICY_UNAVAILABLE", |state| {
                state.policy.policy_version.as_str()
            }),
        ));
        add_stage(DecisionTraceStageView::new(
            DecisionTraceLane::Position,
            DecisionTraceStage::Closed,
            if position_status == Some(PositionStatus::Closed) {
                DecisionTraceStatus::Terminal
            } else {
                DecisionTraceStatus::NotReached
            },
            position_at,
            vec![if position_status == Some(PositionStatus::Closed) {
                "POSITION_CLOSED".to_owned()
            } else {
                "POSITION_OPEN_OR_NOT_REACHED".to_owned()
            }],
            Vec::new(),
            latest_position
                .map(|state| vec![state.position.position_id.clone()])
                .unwrap_or_default(),
            latest_position.map_or("POSITION_POLICY_UNAVAILABLE", |state| {
                state.policy.policy_version.as_str()
            }),
        ));
        let _ = add_stage;

        let mut blockers = Vec::new();
        if !connected {
            blockers.push(decision_blocker(
                "SOURCE_STALE",
                DecisionTraceLane::System,
                DecisionTraceStage::SourceHealth,
                vec![DecisionTraceFact::numeric(
                    "sourceAge",
                    trace_u64(freshness_ms),
                    30_000.0,
                    "ms",
                )],
                self.last_session_id.map(|session| session.to_string()),
                "SESSION_SOURCE_HEALTH_V1",
            ));
        }
        if self.recovering_from_source_history {
            blockers.push(decision_blocker(
                "ENGINE_RECOVERING",
                DecisionTraceLane::System,
                DecisionTraceStage::SourceHealth,
                Vec::new(),
                self.last_session_id.map(|session| session.to_string()),
                "SESSION_SOURCE_HEALTH_V1",
            ));
        }
        if self.simulation.entries_paused() && !open_symbol {
            blockers.push(decision_blocker(
                "NEW_SIM_ENTRIES_PAUSED",
                DecisionTraceLane::System,
                DecisionTraceStage::SourceHealth,
                Vec::new(),
                None,
                self.simulation.execution_policy.policy_version.clone(),
            ));
        }
        if !attacked && !open_symbol && !submitted {
            blockers.push(decision_blocker(
                "NOT_IN_ATTACK_LANE",
                DecisionTraceLane::Attention,
                DecisionTraceStage::Attack,
                vec![DecisionTraceFact::numeric(
                    "actionScore",
                    action_score,
                    focus_policy.attack_minimum_score,
                    "score",
                )],
                action.map(|score| score.action_snapshot_id.to_string()),
                &focus_policy.allocator_version,
            ));
        }
        if armed_count == 0 && !open_symbol && !submitted {
            if candidate_count == 0 {
                blockers.push(decision_blocker(
                    if self.fast_entry.warm_jobs.is_empty() {
                        "NO_CANDIDATE_BUILT"
                    } else {
                        "MAGAZINE_BUILD_IN_FLIGHT"
                    },
                    DecisionTraceLane::Warm,
                    DecisionTraceStage::CandidateBuilt,
                    Vec::new(),
                    generation_id.clone(),
                    MAGAZINE_POLICY_VERSION,
                ));
            } else {
                blockers.extend(
                    candidate_traces
                        .iter()
                        .flat_map(|candidate| candidate.blockers.iter().cloned()),
                );
            }
        }
        if !trigger_fired && !open_symbol && !submitted {
            blockers.push(decision_blocker(
                "PERSISTENCE_NOT_MET",
                DecisionTraceLane::Wave,
                DecisionTraceStage::Triggered,
                vec![DecisionTraceFact::numeric(
                    "persistence",
                    trigger.map_or(0.0, |trigger| trace_i64(trigger.persistence_ms.max(0))),
                    trace_i64(trigger_policy.persistence_ms),
                    "ms",
                )],
                trigger.map(|trigger| trigger.hot_trigger_id.to_string()),
                HOT_TRIGGER_VERSION,
            ));
        }
        if let Some(decision) = latest_decision {
            if let Some(fire) = &decision.fire {
                for code in &fire.reason_codes {
                    if code != "ALL_FAST_FIRE_GATES_PASSED" {
                        blockers.push(decision_blocker(
                            code.clone(),
                            DecisionTraceLane::Fire,
                            DecisionTraceStage::FireEligible,
                            Vec::new(),
                            Some(fire.fire_decision_id.to_string()),
                            fire.policy_version.clone(),
                        ));
                    }
                }
            }
            for code in &decision.runtime_reasons {
                if !matches!(code.as_str(), "FAST_SIM_ORDER_SUBMITTED" | "CONSIDER_GREEN")
                    && !code.starts_with("OPPOSITE_TRIGGER_EXIT_REQUESTED")
                    && !code.starts_with("TRIGGER_RELEASED_FOR")
                {
                    blockers.push(decision_blocker(
                        code.clone(),
                        if code == "FINAL_CONSIDER_REJECTED" {
                            DecisionTraceLane::Execution
                        } else {
                            DecisionTraceLane::Fire
                        },
                        if code == "FINAL_CONSIDER_REJECTED" {
                            DecisionTraceStage::Submitted
                        } else {
                            DecisionTraceStage::FireEligible
                        },
                        Vec::new(),
                        fire.map(|fire| fire.fire_decision_id.to_string()),
                        self.simulation.execution_policy.policy_version.clone(),
                    ));
                }
            }
        }
        if let Some((order_id, _, event)) = latest_order {
            let execution_code = match event.state {
                OrderState::Rejected => Some("ORDER_REJECTED"),
                OrderState::Cancelled => Some("ORDER_CANCELLED"),
                OrderState::Expired => Some("ORDER_EXPIRED"),
                _ => None,
            };
            if let Some(code) = execution_code {
                blockers.push(decision_blocker(
                    code,
                    DecisionTraceLane::Execution,
                    DecisionTraceStage::Submitted,
                    Vec::new(),
                    Some(order_id.to_string()),
                    event.fill_policy_version.clone(),
                ));
            }
        }
        blockers.sort_by(|left, right| {
            blocker_priority(left.class)
                .cmp(&blocker_priority(right.class))
                .then_with(|| left.code.cmp(&right.code))
        });
        blockers.dedup_by(|left, right| left.code == right.code && left.lane == right.lane);

        let disposition = if position_status == Some(PositionStatus::Closed) {
            "CLOSED"
        } else if open_symbol {
            "MANAGED"
        } else if filled {
            "FILLED"
        } else if terminal_unfilled {
            "CANDIDATE_BLOCKED"
        } else if submitted {
            "SUBMITTED"
        } else if fire.is_some_and(|decision| decision.disposition == FireDisposition::FireSim) {
            "FIRE_ELIGIBLE"
        } else if trigger_fired {
            "TRIGGERED"
        } else if armed_count > 0 {
            "ARMED"
        } else if candidate_count > 0 {
            "CANDIDATE_BLOCKED"
        } else if attacked {
            "ATTACK"
        } else if hot {
            "HOT"
        } else if watched {
            "WATCHED"
        } else {
            "WAITING"
        };
        disposition.clone_into(&mut trace.disposition);
        let terminal_execution_blocker = terminal_unfilled
            .then(|| {
                blockers
                    .iter()
                    .find(|blocker| blocker.class == DecisionBlockerClass::Execution)
                    .cloned()
            })
            .flatten();
        trace.primary_blocker = if matches!(trace.disposition.as_str(), "MANAGED" | "CLOSED") {
            None
        } else if terminal_unfilled {
            terminal_execution_blocker
        } else {
            primary_blocker(&blockers)
        };
        trace.next_condition = trace.primary_blocker.as_ref().map_or_else(
            || match trace.disposition.as_str() {
                "SUBMITTED" => "WAIT_FOR_FILL".to_owned(),
                "FILLED" | "MANAGED" => "MANAGE_POSITION".to_owned(),
                "CLOSED" => "TERMINAL".to_owned(),
                "ARMED" => "WAIT_FOR_PERSISTENT_IGNITION".to_owned(),
                "FIRE_ELIGIBLE" => "SUBMIT_PRECLEARED_TICKET".to_owned(),
                _ => "WAIT_FOR_NEXT_TRANSITION".to_owned(),
            },
            |blocker| {
                blocker
                    .retry_condition
                    .clone()
                    .unwrap_or_else(|| format!("RESOLVE_{}", blocker.code))
            },
        );
        trace.trace_complete = action.is_some()
            || candidate_count > 0
            || trigger.is_some()
            || latest_order.is_some()
            || latest_position.is_some();
        trace.stages = stages;
        trace.recent_transitions = reducer.recent_transitions(symbol);
        trace.candidates = candidate_traces;
        trace.blockers = blockers;
        trace.lineage.source_snapshot_id = trigger
            .map(|trigger| trigger.source_snapshot_id.to_string())
            .or_else(|| {
                trace.candidates.first().and_then(|candidate| {
                    self.fast_entry.magazine.as_ref().and_then(|magazine| {
                        magazine
                            .tickets
                            .iter()
                            .map(|item| &item.candidate)
                            .chain(magazine.staged.iter().map(|item| &item.candidate))
                            .chain(magazine.blocked.iter().map(|item| &item.candidate))
                            .find(|item| {
                                item.staged_candidate_id.to_string()
                                    == candidate.staged_candidate_id
                            })
                            .map(|item| item.source_snapshot_id.to_string())
                    })
                })
            });
        trace.lineage.action_snapshot_id = action.map(|score| score.action_snapshot_id.to_string());
        trace.lineage.wave_id = fire
            .map(|decision| decision.wave_id.to_string())
            .or_else(|| {
                wave_evaluation
                    .as_ref()
                    .and_then(|evaluation| evaluation.wave.wave_id)
                    .map(|wave_id| wave_id.to_string())
            });
        trace.lineage.magazine_generation_id = generation_id;
        trace.lineage.staged_candidate_id = trace
            .candidates
            .first()
            .map(|candidate| candidate.staged_candidate_id.clone());
        trace.lineage.armed_ticket_id = trace
            .candidates
            .iter()
            .find_map(|candidate| candidate.armed_ticket_id.clone());
        trace.lineage.hot_trigger_id = trigger.map(|trigger| trigger.hot_trigger_id.to_string());
        trace.lineage.fire_decision_id = fire.map(|decision| decision.fire_decision_id.to_string());
        if let Some((order_id, order, _)) = latest_order {
            trace.lineage.candidate_id = Some(order.candidate.candidate_id.to_string());
            trace.lineage.order_id = Some(order_id.to_string());
        }
        if let Some(position) = latest_position {
            trace.lineage.candidate_id = Some(position.position.candidate_id.to_string());
            trace.lineage.position_id = Some(position.position.position_id.clone());
        }
        trace
            .policy_versions
            .insert("trace".to_owned(), DECISION_TRACE_POLICY_VERSION.to_owned());
        trace
            .policy_versions
            .insert("focus".to_owned(), focus_policy.allocator_version.clone());
        trace
            .policy_versions
            .insert("magazine".to_owned(), MAGAZINE_POLICY_VERSION.to_owned());
        trace
            .policy_versions
            .insert("trigger".to_owned(), HOT_TRIGGER_VERSION.to_owned());
        trace
            .policy_versions
            .insert("fire".to_owned(), FIRE_POLICY_VERSION.to_owned());
        trace.policy_versions.insert(
            "simulation".to_owned(),
            self.simulation.execution_policy.policy_version.clone(),
        );
        trace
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
        let eligible_for = |minimum_directional_edge: f64, minimum_ror: f64| {
            evidence
                .iter()
                .flat_map(|item| &item.evaluations)
                .filter(|evaluation| {
                    evaluation.probability_target - evaluation.probability_stop
                        >= minimum_directional_edge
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
                let directional_edge = state.probability_target - state.probability_stop;
                let disposition = if !directional_edge.is_finite() {
                    "INSUFFICIENT_EVIDENCE"
                } else if directional_edge <= 0.0 {
                    "FORECAST_INVALIDATED"
                } else if directional_edge < 0.10 {
                    "FORECAST_DECAY"
                } else {
                    "HOLD"
                };
                json!({
                    "positionId": state.position.position_id,
                    "disposition": disposition,
                    "probabilityTargetBeforeStop": state.probability_target,
                    "probabilityStopBeforeTarget": state.probability_stop,
                    "directionalEdge": directional_edge,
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
        let mut fast_block_reasons = BTreeMap::<String, u64>::new();
        if let Some(magazine) = self.fast_entry.magazine.as_ref() {
            for (candidate, reasons) in magazine
                .blocked
                .iter()
                .map(|item| (&item.candidate, &item.reasons))
                .chain(
                    magazine
                        .staged
                        .iter()
                        .map(|item| (&item.candidate, &item.reasons)),
                )
            {
                for reason in reasons {
                    if *reason == ArmBlockReason::ConsiderRejected
                        && !candidate.consider.reason_codes.is_empty()
                    {
                        for code in &candidate.consider.reason_codes {
                            *fast_block_reasons.entry(code.clone()).or_default() += 1;
                        }
                    } else {
                        *fast_block_reasons
                            .entry(arm_block_reason_code(reason).to_owned())
                            .or_default() += 1;
                    }
                }
            }
        }
        json!({
            "schemaVersion": 1,
            "runId": self.run_id,
            "generatedAt": now,
            "engine": {
                "state": if !self.running { "STOPPED" } else if self.recovering_from_source_history { "RECOVERING" } else if self.simulation.entries_paused() { "PAUSED" } else { "ACTIVE" },
                "sourceLagMs": freshness_ms,
                "recovery": self.recovering_from_source_history,
                "performanceMode": match performance_mode { PerformanceMode::Normal => "NORMAL", PerformanceMode::Degraded => "DEGRADED", PerformanceMode::Overload => "OVERLOAD" },
                "newEntriesPaused": self.simulation.entries_paused(),
                "operatorPaused": self.simulation.new_entries_paused,
                "auditBackpressurePaused": self.simulation.audit_backpressure_paused,
                "controlPaused": !self.simulation.control_entries_allowed(),
                "brokerWriteCapability": "NONE",
            },
            "flightControl": self.control_supervisor.decision(),
            "policy": {
                "bundleVersion": self.policy_bundle.bundle_version,
                "bundleHash": self.policy_bundle_hash.0,
                "forecastAcceptanceVersion": self.policy_bundle.forecast_acceptance_version,
                "optionAuthorityVersion": self.policy_bundle.option_authority_version,
                "compatibilityVersion": self.policy_bundle.compatibility_version,
                "qualificationVersion": self.policy_bundle.qualification_version,
                "simExecutionVersion": self.simulation.execution_policy.policy_version,
                "fillVersion": self.policy_bundle.fill_version,
                "positionVersion": self.policy_bundle.position_version,
                "forecastTradeVersion": FORECAST_TRADE_POLICY_VERSION,
                "simExecution": sim_execution_control_view(
                    &self.simulation.execution_policy,
                    self.simulation.forecast_trade_policy.stop_loss_return_on_risk,
                ),
                "compiledSimExecution": sim_execution_control_view(
                    &self.policy_bundle.sim_execution,
                    ForecastTradePolicy::default().stop_loss_return_on_risk,
                ),
                "forecastTrade": forecast_trade_control_view(&self.simulation.forecast_trade_policy),
                "compiledForecastTrade": forecast_trade_control_view(&ForecastTradePolicy::default()),
                "lossProtection": {
                    "policyVersion": LOSS_PROTECTION_POLICY_VERSION,
                    "watchReturnOnRisk": LOSS_PROTECTION_WATCH_RETURN_ON_RISK,
                    "triggerReturnOnRisk": LOSS_PROTECTION_TRIGGER_RETURN_ON_RISK,
                    "releaseReturnOnRisk": LOSS_PROTECTION_RELEASE_RETURN_ON_RISK,
                    "confirmationMarks": LOSS_PROTECTION_CONFIRM_MARKS,
                    "oppositeTriggerPersistenceMs": HotTriggerPolicy::default().reversal_persistence_ms,
                    "maximumReversals": LOSS_PROTECTION_MAX_REVERSALS,
                    "recoveryTargetReturnOnRootRisk": LOSS_PROTECTION_RECOVERY_TARGET_RETURN_ON_ROOT_RISK,
                    "executionOrder": ["CLOSE_ROOT", "FINAL_GATE_OPPOSITE", "SUBMIT_REVERSAL"],
                },
                "overlay": overlay_control_view(self.simulation.execution_overlay.as_ref()),
                "tradeLearner": self.simulation.trade_learner_activation.as_ref().map(|activation| json!({
                    "activationId": activation.activation_id,
                    "activationVersion": activation.activation_version,
                    "effectiveTradingDate": activation.effective_trading_date,
                    "trainedThrough": activation.trained_through,
                    "authority": activation.authority,
                    "ruleCount": activation.rules.len(),
                    "rules": activation.rules,
                })),
            },
            "teacher": teacher_control_view(&self.simulation.teacher, now),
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
                {"policy": "EDGE10_ROR2", "minimumDirectionalEdge": 0.10, "minimumReturnOnRisk": 0.02, "eligibleNow": eligible_for(0.10, 0.02)},
                {"policy": "EDGE20_ROR5", "minimumDirectionalEdge": 0.20, "minimumReturnOnRisk": 0.05, "eligibleNow": eligible_for(0.20, 0.05)},
                {"policy": "EDGE30_ROR8", "minimumDirectionalEdge": 0.30, "minimumReturnOnRisk": 0.08, "eligibleNow": eligible_for(0.30, 0.08)},
            ],
            "compatibilityCounterfactualPopulation": {
                "authority": COUNTERFACTUAL_AUTHORITY,
                "policyVersion": COUNTERFACTUAL_POLICY_VERSION,
                "samplingPolicy": "BOUNDED_STABLE_ID_SAMPLE_MAX_2_PER_FORECAST",
                "submitted": self.simulation.counterfactual.submitted,
                "filled": self.simulation.counterfactual.filled,
                "completed": self.simulation.counterfactual.completed,
                "open": self.simulation.counterfactual.positions.values().filter(|state| state.lane == CounterfactualLane::Compatibility).count(),
                "pending": self.simulation.counterfactual.orders.iter().filter(|(order_id, order)| order.lane == CounterfactualLane::Compatibility && !self.simulation.counterfactual.opened_orders.contains(order_id)).count(),
            },
            "admissionExplorationPopulation": {
                "authority": COUNTERFACTUAL_AUTHORITY,
                "policyVersion": ADMISSION_EXPLORATION_POLICY_VERSION,
                "samplingPolicy": ADMISSION_EXPLORATION_SAMPLING_POLICY_VERSION,
                "trigger": "ACTION_HUNTER_HOT_OR_ATTACK",
                "maximumOpenOrPending": MAX_ADMISSION_EXPLORATION_OPEN_OR_PENDING,
                "maximumCandidatesPerFrame": MAX_ADMISSION_EXPLORATION_CANDIDATES_PER_FRAME,
                "maximumPairsPerFrame": MAX_ADMISSION_EXPLORATION_PAIRS_PER_FRAME,
                "maximumCellsPerLayer": MAX_HIERARCHICAL_EXPLORATION_CELLS,
                "checkpointHorizonsSeconds": MIRROR_CHECKPOINT_HORIZONS_SECONDS,
                "pairsSubmitted": self.simulation.counterfactual.admission_exploration_pairs_submitted,
                "pairsFilled": self.simulation.counterfactual.admission_exploration_pairs_filled,
                "pendingPairFragments": self.simulation.counterfactual.pending_mirror_checkpoints.len(),
                "submitted": self.simulation.counterfactual.admission_exploration_submitted,
                "filled": self.simulation.counterfactual.admission_exploration_filled,
                "completed": self.simulation.counterfactual.admission_exploration_completed,
                "censored": self.simulation.counterfactual.admission_exploration_censored,
                "open": self.simulation.counterfactual.positions.values().filter(|state| state.lane == CounterfactualLane::AdmissionExploration).count(),
                "pending": self.simulation.counterfactual.orders.iter().filter(|(order_id, order)| order.lane == CounterfactualLane::AdmissionExploration && !self.simulation.counterfactual.opened_orders.contains(order_id)).count(),
                "rawOutcomesPersisted": 0,
                "onlineLearner": self.simulation.counterfactual.online_exploration_learner,
                "promotionState": "RAM_ONLY_RESEARCH_NO_EXECUTION_AUTHORITY",
            },
            "managementShadow": management_shadow,
            "pendingOrders": pending_orders,
            "fastEntry": {
                "runtimeVersion": FAST_WAVE_RUNTIME_VERSION,
                "activationState": if self.fast_wave_activation.is_some() { "QUALIFIED_SIM_ACTIVE" } else { "SIM_LEARNING_ACTIVE" },
                "auditMode": if self.fast_entry_journal.is_some() { "RAM_JOURNAL" } else { "DISCARD_AFTER_DECISION" },
                "focus": self.fast_entry.focus,
                "actionScores": self.fast_entry.action_scores,
                "oiLandscapeSymbols": self.fast_entry.oi_landscapes.keys().collect::<Vec<_>>(),
                "magazineGeneration": self.fast_entry.magazine.as_ref().map(|magazine| magazine.generation_id),
                "magazineBuiltAt": self.fast_entry.magazine.as_ref().map(|magazine| magazine.built_at),
                "armed": self.fast_entry.magazine.as_ref().map_or(0, |magazine| magazine.tickets.iter().filter(|ticket| ticket.armed_at <= now && now <= ticket.armed_until).count()),
                "protectionShelves": self.fast_entry.protection_entries.len(),
                "staged": self.fast_entry.magazine.as_ref().map_or(0, |magazine| magazine.staged.len()),
                "blocked": self.fast_entry.magazine.as_ref().map_or(0, |magazine| magazine.blocked.len()),
                "blockReasons": fast_block_reasons,
                "decisionTraces": self.fast_entry.decision_traces,
                "warmBuildInFlight": !self.fast_entry.warm_jobs.is_empty(),
                "warmBuildFailures": self.fast_entry.warm_failures,
                "pendingDecisionJournals": self.fast_entry.pending_decisions.len(),
                "auditOverflows": self.fast_entry.audit_overflows,
                "pendingTraceAudits": self.fast_entry.pending_trace_audits.len(),
                "traceAuditOverflows": self.fast_entry.trace_audit_overflows,
                "medianRawCrossingToQualifiedMs": self.fast_entry.latency.median_raw_crossing_to_qualified_ms(),
                "p95IngestToDecisionMs": self.fast_entry.latency.p95_ingest_to_decision_ms(),
                "p99HotEvaluationMicros": self.fast_entry.latency.p99_hot_evaluation_micros(),
                "p95DecisionToSubmitMs": self.fast_entry.latency.p95_decision_to_submit_ms(),
                "fireDecisions": self.fast_entry.fire_decisions,
                "shadowEligible": self.fast_entry.shadow_eligible,
                "simSubmissions": self.fast_entry.sim_submissions,
                "authority": FAST_WAVE_AUTHORITY,
            },
            "sensor": self.sensor_control_view(now),
            "operator": {
                "authority": if self.operator_inbox.is_some() { "AUDITED_SIM_OPERATIONS" } else { "READ_ONLY" },
                "endpoint": self.operator_inbox.as_ref().map(|_| "/operator-api/commands"),
                "supportedCommands": if self.operator_inbox.is_some() {
                    vec![
                        "PAUSE_NEW_ENTRIES",
                        "RESUME_NEW_ENTRIES",
                        "CANCEL_PENDING_ORDER",
                        "FORCE_CLOSE_POSITION",
                        "SET_SIM_OVERLAY",
                        "CLEAR_SIM_OVERLAY",
                        "SET_CONTROL_INTENT",
                        "SET_CONTROL_AUTHORITY",
                        "RECORD_LESSON",
                        "RETRACT_LESSON",
                        "SUBMIT_SIM_CANDIDATE",
                    ]
                } else {
                    Vec::<&str>::new()
                },
            }
        })
    }

    fn refresh_sensor_feeds(&mut self) {
        self.sensor_cache = load_sensor_cache(&self.sensor_cache_file);
        if self.daily_bars.symbols.is_empty() {
            self.daily_bars = load_daily_bar_cache(&self.daily_bars_file);
        }
    }

    fn stamp_sensor_size(&mut self, now: DateTime<Utc>) {
        let symbol = self.primary_symbol.clone();
        let snapshot = self.market_match_snapshot(&symbol, HotTriggerAction::Hold, now);
        let inputs = self.sensor_inputs(&symbol, &snapshot, now);
        let prior = self.fast_entry.sensor_memory.get(&symbol);
        let (reading, _) = observe_sensor(&inputs, prior);
        let control_mult = self
            .control_supervisor
            .decision()
            .filter(|decision| decision.applied)
            .map_or(1.0, |decision| {
                decision.active_profile.setpoints.size_multiplier
            });
        self.simulation
            .sensor_size_mult
            .insert(symbol, reading.size_mult.min(control_mult));
    }

    #[allow(clippy::cast_precision_loss)]
    fn update_control_supervisor(
        &mut self,
        now: DateTime<Utc>,
        freshness_ms: u64,
        performance_mode: PerformanceMode,
    ) -> Result<()> {
        let symbol = self.primary_symbol.clone();
        let snapshot = self.market_match_snapshot(&symbol, HotTriggerAction::Hold, now);
        let inputs = self.sensor_inputs(&symbol, &snapshot, now);
        let prior = self.fast_entry.sensor_memory.get(&symbol);
        let (reading, _) = observe_sensor(&inputs, prior);
        let choice = select_strategy(&reading, snapshot.two_expiries);
        let minimum_pnl = self
            .simulation
            .execution_policy
            .minimum_expected_pnl_micros
            .max(0.0);
        let minimum_ror = self
            .simulation
            .execution_policy
            .minimum_return_on_risk
            .max(0.0);
        let positive_executable_candidates = self
            .fast_entry
            .latest_evidence
            .iter()
            .flat_map(|item| &item.evaluations)
            .filter(|evaluation| {
                evaluation.expected_pnl_micros > minimum_pnl
                    && evaluation.expected_return_on_risk >= minimum_ror
                    && estimated_fill_probability(&evaluation.candidate) >= 0.50
            })
            .count();
        let open_positions = self
            .simulation
            .positions
            .values()
            .filter(|state| state.position.status != PositionStatus::Closed)
            .count();
        let pending_orders = self
            .simulation
            .orders
            .values()
            .filter(|order| {
                order.events.last().is_some_and(|event| {
                    matches!(
                        event.state,
                        OrderState::Submitted
                            | OrderState::Acknowledged
                            | OrderState::PartiallyFilled
                    )
                })
            })
            .count();
        let session_pnl =
            self.simulation.closed_pnls.iter().copied().sum::<i64>() as f64 / 1_000_000.0;
        let volatility = load_volatility_control_input(&self.volatility_report_file, &symbol, now);
        let input = ControlInput {
            observed_at: now,
            engine_running: self.running,
            source_lag_ms: freshness_ms,
            performance_mode: match performance_mode {
                PerformanceMode::Normal => "NORMAL",
                PerformanceMode::Degraded => "DEGRADED",
                PerformanceMode::Overload => "OVERLOAD",
            }
            .to_owned(),
            recovering: self.recovering_from_source_history,
            entries_paused: self.simulation.new_entries_paused,
            audit_backpressure: self.simulation.audit_backpressure_paused,
            metrics_fresh: self.sensor_cache.is_fresh(now),
            tradable: reading.tradable,
            shock: reading.shock,
            event: format!("{:?}", reading.event),
            direction: format!("{:?}", reading.direction),
            direction_score: reading.direction_score,
            vol_level: format!("{:?}", reading.vol_level),
            vol_trend: format!("{:?}", reading.vol_trend),
            sensor_no_trade: choice.no_trade,
            positive_executable_candidates,
            open_positions,
            pending_orders,
            session_pnl,
            volatility,
        };
        let prior_decision = self.control_supervisor.decision().cloned();
        let decision = self
            .control_supervisor
            .observe(&input)
            .map_err(anyhow::Error::msg)?
            .clone();
        let transition_changed = decision.recent_transitions.first().is_some_and(|latest| {
            prior_decision
                .as_ref()
                .and_then(|prior| prior.recent_transitions.first())
                .is_none_or(|prior| prior.transitioned_at != latest.transitioned_at)
        });
        if transition_changed {
            let session_id = self
                .last_session_id
                .unwrap_or_else(|| SessionId::derived(&format!("control/{}", self.run_id)));
            let envelope = self.derived_event(
                session_id,
                "FLY_BY_WIRE_CONTROL_TRANSITION",
                now,
                self.policy_bundle_hash.clone(),
                &decision,
            )?;
            self.control_journal
                .append(&JournalRecord::from_event(&envelope)?)?;
            self.control_events = self.control_events.saturating_add(1);
        }
        self.simulation.control_setpoints = decision
            .applied
            .then(|| decision.active_profile.setpoints.clone());
        if prior_decision.as_ref() != Some(&decision) {
            self.dirty = true;
        }
        Ok(())
    }

    fn capture_daily_bars(&mut self, now: DateTime<Utc>) {
        let date = self.simulation.trading_date;
        let samples = self
            .prices
            .iter()
            .filter_map(|(symbol, series)| {
                series.back().map(|sample| (symbol.clone(), sample.price))
            })
            .collect::<Vec<_>>();
        for (symbol, price) in samples {
            upsert_daily_bar(&mut self.daily_bars, &symbol, date, price);
        }
        if let Ok(bytes) = serde_json::to_vec_pretty(&self.daily_bars) {
            let _ = atomic_write_bytes(&self.daily_bars_file, &bytes);
        }
        let _ = now;
    }

    fn sensor_control_view(&self, now: DateTime<Utc>) -> Value {
        let symbol = &self.primary_symbol;
        let snapshot = self.market_match_snapshot(symbol, HotTriggerAction::Hold, now);
        let inputs = self.sensor_inputs(symbol, &snapshot, now);
        let prior = self.fast_entry.sensor_memory.get(symbol);
        let (reading, _) = observe_sensor(&inputs, prior);
        let choice = select_strategy(&reading, snapshot.two_expiries);
        json!({
            "version": reading.version,
            "selectorVersion": choice.version,
            "symbol": symbol,
            "asOf": now,
            "metricsCachedAt": self.sensor_cache.cached_at,
            "metricsFresh": self.sensor_cache.is_fresh(now),
            "direction": format!("{:?}", reading.direction),
            "directionScore": reading.direction_score,
            "volLevel": format!("{:?}", reading.vol_level),
            "volTrend": format!("{:?}", reading.vol_trend),
            "event": format!("{:?}", reading.event),
            "tradable": reading.tradable,
            "shock": reading.shock,
            "sizeMult": reading.size_mult,
            "noTrade": choice.no_trade,
            "primaryTemplateId": choice.primary_template_id,
            "alternateTemplateId": choice.alternate_template_id,
            "evidence": {
                "ivRank": reading.evidence.iv_rank.as_label(),
                "ivMinusHv": reading.evidence.iv_minus_hv.as_label(),
                "liquidity": reading.evidence.liquidity.as_label(),
                "earnings": reading.evidence.earnings.as_label(),
                "macro": reading.evidence.macro_event.as_label(),
                "dailyTrend": reading.evidence.daily_trend.as_label(),
                "momentumAtr": reading.evidence.momentum_atr.as_label(),
                "indexContext": reading.evidence.index_context.as_label(),
                "vix": reading.evidence.vix.as_label(),
                "tradability": reading.evidence.tradability.as_label(),
            },
            "reasons": choice.reasons,
        })
    }

    fn sensor_inputs(
        &self,
        symbol: &str,
        snapshot: &MarketMatchSnapshot,
        now: DateTime<Utc>,
    ) -> SensorInputs {
        let today = self.simulation.trading_date;
        let mut evidence = SensorEvidence::default();
        let metrics = self.sensor_cache.metric(symbol, now);
        let (iv_rank, iv_rank_tag) = if let Some(rank) = metrics.and_then(|item| item.iv_rank) {
            (Some(rank), EvidenceTag::Real)
        } else {
            (
                match snapshot.iv_regime {
                    MatchIvRegime::High => Some(60.0),
                    MatchIvRegime::Mid => Some(40.0),
                    MatchIvRegime::Low => Some(20.0),
                },
                EvidenceTag::Proxy,
            )
        };
        evidence.iv_rank = iv_rank_tag;
        let iv_acceleration_z = metrics
            .and_then(|item| item.iv_5d_change)
            .map(iv_5d_change_to_acceleration_z);
        let iv_minus_hv = metrics.and_then(|item| item.iv_minus_hv);
        evidence.iv_minus_hv = if iv_minus_hv.is_some() {
            EvidenceTag::Real
        } else {
            EvidenceTag::Missing
        };
        let liquidity_rating = metrics.and_then(|item| item.liquidity_rating);
        evidence.liquidity = if liquidity_rating.is_some() {
            EvidenceTag::Real
        } else {
            EvidenceTag::Missing
        };
        let next_earnings = metrics.and_then(|item| item.next_earnings);
        evidence.earnings = if metrics.is_some() {
            EvidenceTag::Real
        } else {
            EvidenceTag::Missing
        };
        evidence.macro_event = self.economic_calendar.evidence(today);
        let live_price = self
            .prices
            .get(symbol)
            .and_then(|series| series.back())
            .map(|sample| sample.price);
        let daily = live_price
            .and_then(|price| compute_daily_trend(&self.daily_bars, symbol, today, price));
        evidence.daily_trend = if daily.is_some() {
            EvidenceTag::Real
        } else {
            EvidenceTag::Missing
        };
        evidence.momentum_atr = if daily.and_then(|item| item.momentum).is_some() {
            EvidenceTag::Real
        } else {
            EvidenceTag::Missing
        };
        let context = index_agreement_score(&[
            self.probability_for("SPY"),
            self.probability_for("QQQ"),
            self.probability_for("IWM"),
        ]);
        evidence.index_context = if context.is_some() {
            EvidenceTag::Real
        } else {
            EvidenceTag::Missing
        };
        let vix = self.sensor_cache.vix_value(now);
        evidence.vix = if vix.is_some() {
            EvidenceTag::Real
        } else {
            EvidenceTag::Missing
        };
        let quote_width_frac = self.quote_width_frac(symbol);
        evidence.tradability = if liquidity_rating.is_some() {
            EvidenceTag::Real
        } else if quote_width_frac.is_some() {
            EvidenceTag::Proxy
        } else {
            EvidenceTag::Missing
        };
        let regime = match snapshot.iv_regime {
            MatchIvRegime::High => Some("HIGH_VOLATILITY".to_owned()),
            MatchIvRegime::Low => Some("LOW_VOLATILITY".to_owned()),
            MatchIvRegime::Mid => None,
        };
        let regime = match snapshot.archetype {
            MatchArchetype::StrongBullish | MatchArchetype::ModerateBullish => {
                Some("TREND_UP".to_owned())
            }
            MatchArchetype::StrongBearish | MatchArchetype::ModerateBearish => {
                Some("TREND_DOWN".to_owned())
            }
            _ => regime,
        };
        SensorInputs {
            probability_up: Some(snapshot.probability_up),
            forecast_quality_low: self.forecast_quality_is_low(symbol),
            regime,
            iv_rank,
            iv_acceleration_z,
            iv_minus_hv,
            daily_trend_score: daily.map(|item| item.score),
            momentum_atr: daily.and_then(|item| item.momentum),
            context_score: context,
            vix,
            liquidity_rating,
            quote_width_frac,
            earnings_inside_window: earnings_inside_window(next_earnings, today),
            macro_inside_window: self.economic_calendar.macro_on(today),
            two_expiries: snapshot.two_expiries,
            evidence,
        }
    }

    fn probability_for(&self, symbol: &str) -> Option<f64> {
        let key = symbol.to_ascii_uppercase();
        if let Some(current) = self.forecast_sensor_state.get(&key) {
            return current.probability_up;
        }
        self.fast_entry
            .latest_evidence
            .iter()
            .find(|item| item.symbol.eq_ignore_ascii_case(symbol))
            .and_then(|item| item.probability_up)
            .or_else(|| {
                self.fast_entry
                    .warm_projections
                    .iter()
                    .find(|(key, _)| key.eq_ignore_ascii_case(symbol))
                    .map(|(_, warmed)| warmed)
                    .and_then(|warmed| warmed.projection.model_up_probability)
            })
    }

    fn forecast_quality_is_low(&self, symbol: &str) -> bool {
        let key = symbol.to_ascii_uppercase();
        if let Some(current) = self.forecast_sensor_state.get(&key) {
            return current.quality_low;
        }
        self.fast_entry
            .warm_projections
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(symbol))
            .map(|(_, warmed)| warmed)
            .is_some_and(|warmed| {
                low_or_abstain_forecast_quality(warmed.projection.tastycast.as_ref())
            })
    }

    fn quote_width_frac(&self, symbol: &str) -> Option<f64> {
        let chain = self.option_surfaces.selected_by_underlying.get(symbol)?;
        let mut widths = Vec::new();
        for contract_symbol in chain.keys() {
            let Some(history) = self.option_surfaces.histories.get(contract_symbol) else {
                continue;
            };
            let Some(quote) = history.quotes.back() else {
                continue;
            };
            let Some(bid) = number(&quote.fields, "bidPrice") else {
                continue;
            };
            let Some(ask) = number(&quote.fields, "askPrice") else {
                continue;
            };
            if ask > 0.0 && ask >= bid {
                widths.push((ask - bid) / ask);
            }
        }
        if widths.is_empty() {
            None
        } else {
            widths.sort_by(|left, right| {
                left.partial_cmp(right).unwrap_or(std::cmp::Ordering::Equal)
            });
            Some(widths[widths.len() / 2])
        }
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
            "SUBMIT_SIM_CANDIDATE" => {
                let candidate_id = command
                    .target_id
                    .as_deref()
                    .context("SUBMIT_SIM_CANDIDATE requires a candidate id")?;
                let symbol = command
                    .payload
                    .as_ref()
                    .and_then(|payload| payload.get("symbol"))
                    .and_then(Value::as_str)
                    .map(|value| value.trim().to_ascii_uppercase())
                    .filter(|value| !value.is_empty())
                    .context("SUBMIT_SIM_CANDIDATE requires payload.symbol")?;
                self.simulation
                    .submit_published_candidate(&symbol, candidate_id)
            }
            "SET_SIM_OVERLAY" => {
                let payload = command
                    .payload
                    .as_ref()
                    .context("SET_SIM_OVERLAY requires a payload")?;
                let (execution, trade, fields) = merge_session_overlay(
                    &self.policy_bundle.sim_execution,
                    &ForecastTradePolicy::default(),
                    payload,
                )?;
                let field_count = fields.as_object().map_or(0, serde_json::Map::len);
                self.simulation.execution_policy = execution;
                self.simulation.forecast_trade_policy = trade;
                self.simulation.execution_overlay = Some(SimOperatorOverlay {
                    applied_at: processed_at,
                    command_id: command.command_id.clone(),
                    reason: command.reason.clone(),
                    fields,
                });
                Ok(format!(
                    "session SIM overlay applied ({field_count} field(s)); new entries use the effective policy; open positions keep fill-time exits"
                ))
            }
            "CLEAR_SIM_OVERLAY" => {
                self.simulation.execution_policy = self.policy_bundle.sim_execution.clone();
                self.simulation.forecast_trade_policy = ForecastTradePolicy::default();
                self.simulation.execution_overlay = None;
                Ok("session SIM overlay cleared; compiled execution and forecast-trade policy restored for new entries".to_owned())
            }
            "SET_CONTROL_INTENT" => {
                let intent = command
                    .payload
                    .as_ref()
                    .and_then(|payload| payload.get("intent"))
                    .and_then(Value::as_str)
                    .context("SET_CONTROL_INTENT requires payload.intent")?;
                let intent = match intent {
                    "CAPITAL_PRESERVATION" => OperatorIntent::CapitalPreservation,
                    "BALANCED" => OperatorIntent::Balanced,
                    "OPPORTUNITY_CAPTURE" => OperatorIntent::OpportunityCapture,
                    "RESEARCH" => OperatorIntent::Research,
                    _ => bail!("unsupported fly-by-wire operator intent"),
                };
                self.control_supervisor.set_operator_intent(intent);
                Ok(format!(
                    "fly-by-wire operator intent set to {intent:?}; bounded profile transition rules remain active"
                ))
            }
            "SET_CONTROL_AUTHORITY" => {
                let authority = command
                    .payload
                    .as_ref()
                    .and_then(|payload| payload.get("authority"))
                    .and_then(Value::as_str)
                    .context("SET_CONTROL_AUTHORITY requires payload.authority")?;
                let authority = match authority {
                    "ADVISORY" => ControlAuthority::Advisory,
                    "BOUNDED_SIM" => ControlAuthority::BoundedSim,
                    _ => bail!("unsupported fly-by-wire authority"),
                };
                self.control_supervisor.set_authority(authority);
                if authority == ControlAuthority::Advisory {
                    self.simulation.control_setpoints = None;
                }
                Ok(format!(
                    "fly-by-wire authority set to {authority:?}; broker write capability remains NONE"
                ))
            }
            "RECORD_LESSON" => {
                let payload = command
                    .payload
                    .as_ref()
                    .context("RECORD_LESSON requires a payload")?;
                let lesson = parse_teacher_lesson(payload, command, processed_at)?;
                self.simulation
                    .teacher
                    .lessons
                    .retain(|existing| existing.lesson_id != lesson.lesson_id);
                self.simulation.teacher.lessons.push(lesson.clone());
                self.persist_teacher_state()?;
                Ok(format!(
                    "teacher lesson {} recorded ({}); new SIM entries obey it",
                    lesson.lesson_id, lesson.kind
                ))
            }
            "RETRACT_LESSON" => {
                let lesson_id = command
                    .target_id
                    .as_deref()
                    .context("RETRACT_LESSON requires a lesson id")?;
                let lesson = self
                    .simulation
                    .teacher
                    .lessons
                    .iter_mut()
                    .find(|lesson| lesson.lesson_id == lesson_id)
                    .context("unknown teacher lesson")?;
                lesson.active = false;
                self.persist_teacher_state()?;
                Ok(format!("teacher lesson {lesson_id} retracted"))
            }
            _ => bail!("unsupported operator command"),
        }
    }

    fn persist_teacher_state(&mut self) -> Result<()> {
        let Some(path) = self.teacher_lessons_path.as_deref() else {
            return Ok(());
        };
        self.projection_writer
            .write_json(path, &self.simulation.teacher)
            .context("could not persist teacher lessons")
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

fn load_online_exploration_policy(path: &Path) -> Option<OnlineExplorationLearner> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
        Err(error) => {
            eprintln!(
                "ONLINE_EXPLORATION_POLICY  IGNORED_READ_ERROR {}: {error}",
                path.display()
            );
            return None;
        }
    };
    let artifact = match serde_json::from_slice::<OnlineExplorationPolicyArtifact>(&bytes) {
        Ok(artifact) => artifact,
        Err(error) => {
            eprintln!(
                "ONLINE_EXPLORATION_POLICY  IGNORED_PARSE_ERROR {}: {error}",
                path.display()
            );
            return None;
        }
    };
    if artifact.schema_version != 1
        || artifact.authority != COUNTERFACTUAL_AUTHORITY
        || artifact.policy_version != ADMISSION_EXPLORATION_POLICY_VERSION
        || artifact.learner.hierarchical_cells.len() > MAX_HIERARCHICAL_EXPLORATION_CELLS
        || artifact.learner.pair_cells.len() > MAX_HIERARCHICAL_EXPLORATION_CELLS
        || artifact.learner.cells.len() > MAX_HIERARCHICAL_EXPLORATION_CELLS
    {
        eprintln!(
            "ONLINE_EXPLORATION_POLICY  IGNORED_INCOMPATIBLE {}",
            path.display()
        );
        return None;
    }
    Some(artifact.learner)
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
    if let Some(path) = arguments.exploration_policy_file.as_deref()
        && let Some(learner) = load_online_exploration_policy(path)
    {
        engine.simulation.counterfactual.online_exploration_learner = learner;
        println!("ONLINE_EXPLORATION_POLICY  RESTORED {}", path.display());
    }
    let accelerator = probe_accelerator_maybe_skipped(arguments.skip_gpu_probe);
    engine.performance.record_accelerator(&accelerator);
    println!("{}", format_accelerator_status(&accelerator));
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
        "PROJECTION_FILES {}",
        if arguments.persist_projection_files {
            "ENABLED"
        } else {
            "DISABLED_RAM_ONLY"
        }
    );
    println!(
        "PROJECTION_SOCKET {}",
        arguments
            .projection_socket
            .as_ref()
            .map_or_else(|| "DISABLED".to_owned(), |path| path.display().to_string())
    );
    println!("BROKER_WRITE     NONE");
    println!(
        "CLOCK            {}",
        if arguments.debug_event_clock {
            "EVENT"
        } else {
            "WALL"
        }
    );
    println!(
        "HEART            {}",
        arguments.debug_heart.as_ref().map_or_else(
            || "SNAPSHOT_ONLY".to_owned(),
            |path| path.display().to_string()
        )
    );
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
            let clock = engine.clock(event.decision_timestamp);
            if engine.should_skip_recovery_tick(&event, clock) {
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
        let publish_clock = engine.clock(engine.last_snapshot_at.unwrap_or_else(Utc::now));
        if last_publish.elapsed()
            >= engine.effective_publish_interval(arguments.publish_interval_ms, publish_clock)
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
    if let Some(path) = arguments.exploration_policy_file.as_deref() {
        engine.projection_writer.write_json(
            path,
            &OnlineExplorationPolicyArtifact {
                schema_version: 1,
                authority: COUNTERFACTUAL_AUTHORITY.to_owned(),
                policy_version: ADMISSION_EXPLORATION_POLICY_VERSION.to_owned(),
                trained_through: arguments.trading_date,
                updated_at: Utc::now(),
                learner: engine
                    .simulation
                    .counterfactual
                    .online_exploration_learner
                    .clone(),
            },
        )?;
        println!("ONLINE_EXPLORATION_POLICY  COMPACTED {}", path.display());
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
        || !(10..=5_000).contains(&arguments.poll_interval_ms)
        || !(250..=30_000).contains(&arguments.publish_interval_ms)
        || arguments.checkpoint_interval_seconds > 3_600
    {
        bail!("invalid bounded session-engine configuration")
    }
    if !arguments.normalized_journal.is_file() {
        bail!("normalized journal does not exist")
    }
    if !arguments.persist_projection_files && arguments.projection_socket.is_none() {
        bail!("projection files cannot be disabled without a projection socket")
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

fn trim_live_option_history(target: &mut VecDeque<LiveTimedFields>, now: DateTime<Utc>) {
    let floor = now - ChronoDuration::seconds(LIVE_OPTION_HISTORY_FLOOR_SECONDS);
    while target.len() > LIVE_OPTION_HISTORY_LIMIT {
        let Some(front) = target.front() else {
            break;
        };
        if front.received_at >= floor {
            break;
        }
        target.pop_front();
    }
}

fn causal_sample(
    samples: &VecDeque<LiveTimedFields>,
    decision: DateTime<Utc>,
) -> Option<&LiveTimedFields> {
    samples.iter().rev().find(|sample| {
        sample.received_at <= decision && sample.source_at.unwrap_or(sample.received_at) <= decision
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
    // as five atomic outcomes. This removes coarse path-probability steps while remaining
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

/// Builds an explicitly conditional valuation surface for the prebuilt fast shelves. The 65/25/10
/// mixture is a conservative SIM-learning prior, not a served probability forecast: 65% continue
/// in the breakout direction, 25% fail at 65% of the same model-derived magnitude, and 10% stall.
/// The learner can replace this prior only through the existing chronological promotion process.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn directional_breakout_scenario_set(
    projection: &ReplayUiProjection,
    prediction_id: PredictionId,
    snapshot_id: SnapshotId,
    snapshots: &BTreeMap<String, OptionAnalyticsSnapshot>,
    direction: WaveDirection,
) -> Result<ScenarioSet> {
    const STRATIFIED_PATHS: u32 = 20;
    const CONTINUATION_PATHS: u32 = 13;
    const FAILURE_PATHS: u32 = 5;
    const FAILURE_MAGNITUDE: f64 = 0.65;
    if direction == WaveDirection::None {
        bail!("directional breakout scenario requires UP or DOWN")
    }
    let direction_sign = direction.sign();
    let mut paths = Vec::with_capacity(STRATIFIED_PATHS as usize);
    for index in 0..STRATIFIED_PATHS {
        let quantile = (f64::from(index) + 0.5) / f64::from(STRATIFIED_PATHS);
        let (path_sign, magnitude_scale, disposition) = if index < CONTINUATION_PATHS {
            (direction_sign, 1.0, "CONTINUE")
        } else if index < CONTINUATION_PATHS + FAILURE_PATHS {
            (-direction_sign, FAILURE_MAGNITUDE, "FAIL")
        } else {
            (0.0, 0.0, "STALL")
        };
        let mut steps = Vec::new();
        for point in &projection.forecast {
            let Some(raw_minute) = point.get("minute").and_then(Value::as_f64) else {
                continue;
            };
            if raw_minute <= 0.0 {
                continue;
            }
            let minute = raw_minute.round().clamp(1.0, f64::from(u32::MAX)) as u32;
            let model_price = interpolated_forecast_price(point, quantile)?;
            let magnitude = (model_price - projection.underlying_price).abs();
            let underlying_move = path_sign * magnitude_scale * magnitude;
            let underlying_price =
                (projection.underlying_price + underlying_move).max(f64::EPSILON);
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
                liquidity_regime: "DIRECTIONAL_BREAKOUT_CONDITIONAL_SIM_PRIOR".to_owned(),
                leg_sell_fill_micros: sell_fills,
                leg_buy_fill_micros: buy_fills,
            });
        }
        if steps.is_empty() {
            bail!("TastyCast forecast has no future scenario steps")
        }
        paths.push(ScenarioPath {
            scenario_id: format!(
                "breakout-{}-{disposition}-q{:04}",
                if direction == WaveDirection::Up {
                    "up"
                } else {
                    "down"
                },
                (quantile * 10_000.0).round()
            ),
            probability: 1.0 / f64::from(STRATIFIED_PATHS),
            steps,
        });
    }
    let underlying_model_version = projection
        .model_version
        .clone()
        .unwrap_or_else(|| "UNKNOWN_UNDERLYING_MODEL".to_owned());
    let volatility_model_version = "tastycast_quantile_magnitude_v1".to_owned();
    let repricer_version = "anchored_delta_gamma_theta_v1".to_owned();
    let fill_model_version = "side_aware_bid_ask_slippage_v1".to_owned();
    let scenario_set_version = "directional_breakout_conditional_sim_prior_v1".to_owned();
    let config_hash = hash_config(&json!({
        "symbol": projection.symbol,
        "decision_timestamp": projection.decision_timestamp,
        "prediction_id": prediction_id,
        "snapshot_id": snapshot_id,
        "direction": direction,
        "continuation_paths": CONTINUATION_PATHS,
        "failure_paths": FAILURE_PATHS,
        "failure_magnitude": FAILURE_MAGNITUDE,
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

/// Builds the valuation surface used only after the hot path has observed a persistent quiet
/// range. This is a conditional SIM prior, not an unconditional price forecast: 60% of paths stay
/// pinned, 30% remain inside 35% of the model's interquartile half-width, and 10% escape to the
/// model's p10/p90 half-width. Contained and escape paths are exactly direction-symmetric. The
/// repricer deliberately assumes no volatility crush, so a range structure must still overcome
/// its recorded bid/ask friction and fees through its own theta/shape economics.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn range_quiet_scenario_set(
    projection: &ReplayUiProjection,
    prediction_id: PredictionId,
    snapshot_id: SnapshotId,
    snapshots: &BTreeMap<String, OptionAnalyticsSnapshot>,
) -> Result<ScenarioSet> {
    const STRATIFIED_PATHS: u32 = 20;
    const PINNED_PATHS: u32 = 12;
    const CONTAINED_PATHS: u32 = 6;
    const CONTAINED_WIDTH_SCALE: f64 = 0.35;
    let mut paths = Vec::with_capacity(STRATIFIED_PATHS as usize);
    for index in 0..STRATIFIED_PATHS {
        let (path_sign, disposition) = if index < PINNED_PATHS {
            (0.0, "PINNED")
        } else if index < PINNED_PATHS + CONTAINED_PATHS {
            (
                if (index - PINNED_PATHS).is_multiple_of(2) {
                    1.0
                } else {
                    -1.0
                },
                "CONTAINED",
            )
        } else {
            (
                if (index - PINNED_PATHS - CONTAINED_PATHS).is_multiple_of(2) {
                    1.0
                } else {
                    -1.0
                },
                "ESCAPE",
            )
        };
        let mut steps = Vec::new();
        for point in &projection.forecast {
            let Some(raw_minute) = point.get("minute").and_then(Value::as_f64) else {
                continue;
            };
            if raw_minute <= 0.0 {
                continue;
            }
            let minute = raw_minute.round().clamp(1.0, f64::from(u32::MAX)) as u32;
            let contained_half_width = (interpolated_forecast_price(point, 0.75)?
                - interpolated_forecast_price(point, 0.25)?)
            .abs()
                * 0.5
                * CONTAINED_WIDTH_SCALE;
            let escape_half_width = (interpolated_forecast_price(point, 0.90)?
                - interpolated_forecast_price(point, 0.10)?)
            .abs()
                * 0.5;
            let magnitude = match disposition {
                "PINNED" => 0.0,
                "CONTAINED" => contained_half_width,
                _ => escape_half_width,
            };
            let underlying_move = path_sign * magnitude;
            let underlying_price =
                (projection.underlying_price + underlying_move).max(f64::EPSILON);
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
                liquidity_regime: "QUIET_RANGE_CONDITIONAL_SIM_PRIOR".to_owned(),
                leg_sell_fill_micros: sell_fills,
                leg_buy_fill_micros: buy_fills,
            });
        }
        if steps.is_empty() {
            bail!("TastyCast forecast has no future scenario steps")
        }
        paths.push(ScenarioPath {
            scenario_id: format!("range-{disposition}-{:02}", index + 1),
            probability: 1.0 / f64::from(STRATIFIED_PATHS),
            steps,
        });
    }
    let underlying_model_version = projection
        .model_version
        .clone()
        .unwrap_or_else(|| "UNKNOWN_UNDERLYING_MODEL".to_owned());
    let volatility_model_version = "no_assumed_volatility_crush_v1".to_owned();
    let repricer_version = "anchored_delta_gamma_theta_v1".to_owned();
    let fill_model_version = "side_aware_bid_ask_slippage_v1".to_owned();
    let scenario_set_version = "quiet_range_conditional_sim_prior_v1".to_owned();
    let config_hash = hash_config(&json!({
        "symbol": projection.symbol,
        "decision_timestamp": projection.decision_timestamp,
        "prediction_id": prediction_id,
        "snapshot_id": snapshot_id,
        "pinned_paths": PINNED_PATHS,
        "contained_paths": CONTAINED_PATHS,
        "contained_width_scale": CONTAINED_WIDTH_SCALE,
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

fn live_sim_exit_policy(
    projection: &ReplayUiProjection,
    trade: &ForecastTradePolicy,
) -> ExitPolicy {
    ExitPolicy {
        profit_target_return_on_risk: Some(trade.profit_target_return_on_risk),
        stop_loss_return_on_risk: Some(trade.stop_loss_return_on_risk.abs()),
        invalidation: None,
        time_stop_minutes: projection.horizon_minutes.unwrap_or(5).max(1),
        policy_version: LIVE_EXIT_POLICY_VERSION.to_owned(),
        grace_seconds: u32::try_from(trade.invalidation_grace_seconds.max(0)).unwrap_or(0),
        stop_confirmation_steps: u32::from(trade.invalidation_marks.max(1)),
    }
}

/// Ranks a directional shelf under the 65/25/10 SIM prior at the forecast horizon.
///
/// The live 20% stop / 30% target still bind after fill. Using them here clipped
/// continuation paths in the first minutes and made every debit look non-positive.
fn fast_magazine_exit_policy(projection: &ReplayUiProjection) -> ExitPolicy {
    ExitPolicy {
        profit_target_return_on_risk: None,
        stop_loss_return_on_risk: None,
        invalidation: None,
        time_stop_minutes: projection.horizon_minutes.unwrap_or(5).max(1),
        policy_version: "directional_breakout_terminal_horizon_v1".to_owned(),
        grace_seconds: 0,
        stop_confirmation_steps: 1,
    }
}

#[allow(clippy::type_complexity)]
fn attach_live_option_contracts(
    projection: &mut ReplayUiProjection,
    surfaces: &LiveOptionSurfaces,
    compatibility_policy: ForecastCompatibilityPolicy,
    compatibility_activation: Option<&ForecastCompatibilityActivation>,
    trade: &ForecastTradePolicy,
    trade_learner_shadow: Option<&TradeMultiLearnerArtifact>,
) -> Option<(
    Vec<SpreadEvaluation>,
    Vec<SpreadEvaluation>,
    Vec<CounterfactualCandidate>,
    OptionPassTimings,
)> {
    let Ok(option_projection) = surfaces.project(
        projection,
        compatibility_policy,
        compatibility_activation,
        trade,
        trade_learner_shadow,
    ) else {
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
        "SCENARIO_EVALUATED".clone_into(&mut projection.availability.options);
    }
    if !projection.spreads.is_empty() {
        "SCENARIO_EVALUATED".clone_into(&mut projection.availability.spreads);
    } else if projection.forecast_acceptance.is_some() && !forecast_is_accepted(projection) {
        "FORECAST_ABSTAINED".clone_into(&mut projection.availability.spreads);
    }
    Some((
        option_projection.simulation_spread_evaluations,
        option_projection.fast_spread_evaluations,
        option_projection.counterfactual_spread_evaluations,
        option_projection.timings,
    ))
}

fn drop_mismatched_forecast_compatibility(projection: &mut ReplayUiProjection) {
    let Some(prediction_id) = projection.prediction_id.as_deref() else {
        return;
    };
    let matches_prediction = projection
        .forecast_compatibility
        .as_ref()
        .is_none_or(|summary| {
            summary
                .get("evidence")
                .and_then(Value::as_array)
                .is_some_and(|evidence| {
                    evidence.iter().all(|item| {
                        item.get("forecastId").and_then(Value::as_str) == Some(prediction_id)
                    })
                })
        });
    if matches_prediction {
        return;
    }
    projection.forecast_compatibility = None;
    for opportunity in &mut projection.strategy_opportunities {
        if let Some(object) = opportunity.as_object_mut() {
            object.remove("forecastCompatibility");
        }
    }
}

fn apply_warm_option_projection(projection: &mut ReplayUiProjection, warmed: &FastWarmProjection) {
    // The fast worker completes asynchronously. Never attach forecast-bound option evidence to a
    // newer forecast that has already replaced the worker's source forecast.
    if projection.prediction_id.is_none()
        || projection.prediction_id != warmed.projection.prediction_id
    {
        return;
    }
    projection
        .contracts
        .clone_from(&warmed.projection.contracts);
    projection.spreads.clone_from(&warmed.projection.spreads);
    projection
        .strategy_opportunities
        .clone_from(&warmed.projection.strategy_opportunities);
    projection
        .forecast_compatibility
        .clone_from(&warmed.projection.forecast_compatibility);
    projection
        .availability
        .options
        .clone_from(&warmed.projection.availability.options);
    projection
        .availability
        .spreads
        .clone_from(&warmed.projection.availability.spreads);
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
            SpreadKind::CallCalendarDebit | SpreadKind::CallButterfly => {
                (spread.kind.as_label(), true)
            }
            SpreadKind::PutCalendarDebit | SpreadKind::PutButterfly => {
                (spread.kind.as_label(), false)
            }
            SpreadKind::IronCondor | SpreadKind::IronButterfly => (spread.kind.as_label(), true),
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
                spread.short_leg().strike_micros as f64 / 1_000_000.0,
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

fn position_leg_marks(
    position: &ManagedPosition,
    quotes: &BTreeMap<String, SimMarketQuote>,
    at: DateTime<Utc>,
) -> Option<Vec<LegMark>> {
    let quantity = i64::from(position.quantity.unsigned_abs());
    let multiplier = i64::from(position.multiplier);
    position
        .legs
        .iter()
        .map(|leg| {
            let quote = quotes.get(&leg.symbol)?;
            let age_ms = u64::try_from((at - quote.source_timestamp).num_milliseconds().max(0))
                .unwrap_or(u64::MAX);
            let unit = match leg.side {
                LegSide::Long => quote.bid_micros,
                LegSide::Short => quote.ask_micros.checked_neg()?,
            };
            let liquidation_value_micros = unit
                .checked_mul(i64::from(leg.quantity))?
                .checked_mul(multiplier)?
                .checked_mul(quantity)?;
            Some(LegMark {
                contract_id: leg.symbol.clone(),
                side: leg.side,
                bid_micros: quote.bid_micros,
                ask_micros: quote.ask_micros,
                liquidation_value_micros,
                quote_age_ms: age_ms,
            })
        })
        .collect()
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

/// Natural-side close friction versus the same quotes' midpoint. This is captured at the actual
/// closing decision, so later research can separate directional loss from exit spread cost.
fn position_close_spread_cost_micros(
    position: &ManagedPosition,
    quotes: &BTreeMap<String, SimMarketQuote>,
) -> Option<i64> {
    let per_share = position.legs.iter().try_fold(0_i64, |total, leg| {
        let quote = quotes.get(&leg.symbol)?;
        let half_spread = quote
            .ask_micros
            .checked_sub(quote.bid_micros)?
            .checked_div(2)?;
        total.checked_add(half_spread.checked_mul(i64::from(leg.quantity))?)
    })?;
    per_share
        .checked_mul(i64::from(position.multiplier))?
        .checked_mul(i64::from(position.quantity.unsigned_abs()))
}

/// Exact entry slippage for positions filled by the current fixed SIM fill policy.
fn position_entry_slippage_micros(position: &ManagedPosition) -> Option<i64> {
    let contracts_per_unit = position.legs.iter().try_fold(0_i64, |total, leg| {
        total.checked_add(i64::from(leg.quantity))
    })?;
    contracts_per_unit
        .checked_mul(SIM_SLIPPAGE_MICROS_PER_LEG)?
        .checked_mul(i64::from(position.multiplier))?
        .checked_mul(i64::from(position.quantity.unsigned_abs()))
}

fn candidate_entry_slippage_budget_micros(
    candidate: &SpreadCandidate,
    slippage_micros_per_leg: i64,
) -> Option<i64> {
    candidate
        .legs
        .iter()
        .try_fold(0_i64, |total, leg| {
            total.checked_add(i64::from(leg.quantity))
        })?
        .checked_mul(slippage_micros_per_leg)
}

/// Reproduces the SIM exchange's conservative entry price and quote-liquidity checks before an
/// order is submitted. A pre-cleared candidate is never repriced here: if its original limit no
/// longer reaches this price, the runtime waits for a fresh candidate whose risk and expectancy
/// were evaluated at the new market.
fn modeled_entry_fill_price_micros(
    candidate: &SpreadCandidate,
    quotes: &BTreeMap<String, SimMarketQuote>,
    at: DateTime<Utc>,
    policy: &SimFillPolicy,
) -> Option<i64> {
    let mut signed_net = 0_i64;
    let mut capacity = u32::MAX;
    for leg in &candidate.legs {
        let quote = quotes.get(&leg.symbol)?;
        let age_ms = (at - quote.source_timestamp).num_milliseconds();
        if quote.authority != "AUTHORITATIVE"
            || quote.received_at > at
            || quote.source_timestamp > quote.received_at
            || age_ms < 0
            || u64::try_from(age_ms).ok()? > policy.maximum_quote_age_ms
        {
            return None;
        }
        let (base, available, signed) = match leg.side {
            LegSide::Long => (quote.ask_micros, quote.ask_size, 1_i64),
            LegSide::Short => (quote.bid_micros, quote.bid_size, -1_i64),
        };
        let price = match leg.side {
            LegSide::Long => base.checked_add(policy.slippage_micros_per_leg),
            LegSide::Short => base.checked_sub(policy.slippage_micros_per_leg),
        }
        .filter(|price| *price > 0)?;
        let ratio = i64::from(leg.quantity);
        signed_net = signed_net.checked_add(signed.checked_mul(price)?.checked_mul(ratio)?)?;
        let participating = u64::from(available)
            .checked_mul(u64::from(policy.liquidity_participation_bps))?
            / 10_000;
        let leg_capacity = u32::try_from(participating)
            .unwrap_or(u32::MAX)
            .checked_div(leg.quantity)
            .unwrap_or(0);
        capacity = capacity.min(leg_capacity);
    }
    if capacity == 0 {
        return None;
    }
    match candidate.price_effect {
        PriceEffect::Debit if signed_net > 0 => Some(signed_net),
        PriceEffect::Credit if signed_net < 0 => signed_net.checked_neg(),
        _ => None,
    }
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
    let mut close_per_share = 0_i64;
    let mut contracts = 0_i64;
    for leg in &candidate.legs {
        let quote = quotes.get(&leg.symbol)?;
        let age_ms = (at - quote.source_timestamp).num_milliseconds();
        if !(0..=8_000).contains(&age_ms) {
            return None;
        }
        let qty = i64::from(leg.quantity);
        contracts = contracts.checked_add(qty)?;
        let signed = match leg.side {
            LegSide::Long => quote.bid_micros.checked_mul(qty)?,
            LegSide::Short => quote.ask_micros.checked_mul(qty)?.checked_neg()?,
        };
        close_per_share = close_per_share.checked_add(signed)?;
    }
    let multiplier = i64::from(candidate.multiplier);
    let closing_cash = close_per_share.checked_mul(multiplier)?;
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
    if position.legs.len() != candidate.legs.len() {
        return false;
    }
    candidate.legs.iter().all(|leg| {
        position.legs.iter().any(|open| {
            open.symbol == leg.symbol && open.side == leg.side && open.quantity == leg.quantity
        })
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
    let stop_value = state.policy.stop_loss_return_on_risk.map(|threshold| {
        let reference = match state.policy.stop_return_reference {
            ReturnReference::TotalAfterCost => 0.0,
            ReturnReference::EntryLiquidation => update
                .position
                .entry_liquidation_pnl_micros
                .map_or(0.0, |pnl| pnl as f64 / 1_000_000.0),
        };
        reference + threshold * maximum_loss
    });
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
        hard_exit_deadline: state.policy.expiration_exit_at,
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
                liquidation_value: update
                    .mark
                    .legs
                    .iter()
                    .find(|marked| marked.contract_id == leg.symbol)
                    .map(|marked| marked.liquidation_value_micros as f64 / 1_000_000.0),
            })
            .collect(),
        mark_history: state.history.iter().cloned().collect(),
        probability_target_before_stop: Some(state.probability_target),
        probability_stop_before_target: Some(state.probability_stop),
        probability_authority_level: Some("SCENARIO_EVALUATED".to_owned()),
        probability_updated_at: Some(state.scenario_updated_at),
        loss_protection: state
            .loss_protection
            .as_ref()
            .map(|protection| UiLossProtection {
                policy_version: protection.policy_version.clone(),
                reversal_chain_id: protection.reversal_chain_id.clone(),
                generation: protection.generation,
                maximum_reversals: protection.maximum_reversals,
                reversals_used: protection.reversals_used,
                state: loss_protection_state_ui_label(protection.state).to_owned(),
                opposite_direction: wave_direction_label(protection.opposite_direction).to_owned(),
                primed_candidate_id: protection.primed_candidate_id.clone(),
                primed_at: protection.primed_at,
                watch_return_on_risk: LOSS_PROTECTION_WATCH_RETURN_ON_RISK,
                trigger_return_on_risk: LOSS_PROTECTION_TRIGGER_RETURN_ON_RISK,
                latest_adverse_excursion_return_on_risk: protection
                    .latest_adverse_excursion_return_on_risk,
                recovery_target_pnl: protection.recovery_target_pnl_micros as f64 / 1_000_000.0,
            }),
    })
}

#[allow(clippy::cast_precision_loss)]
fn position_mark_ui(update: &PositionUpdate) -> UiPositionMark {
    UiPositionMark {
        at: update.decision.decided_at,
        mark_value: Some(update.mark.close_cash_flow_micros.unsigned_abs() as f64 / 1_000_000.0),
        unrealized_pnl: Some(update.decision.after_cost_pnl_micros as f64 / 1_000_000.0),
        return_on_risk: Some(update.decision.return_on_risk),
        underlying_price: Some(update.mark.underlying_price_micros as f64 / 1_000_000.0),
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
    value.as_label()
}

fn match_archetype_from_label(label: &str) -> MatchArchetype {
    match label {
        "STRONG_BULLISH" => MatchArchetype::StrongBullish,
        "MODERATE_BULLISH" => MatchArchetype::ModerateBullish,
        "NEUTRAL" => MatchArchetype::Neutral,
        "MODERATE_BEARISH" => MatchArchetype::ModerateBearish,
        "STRONG_BEARISH" => MatchArchetype::StrongBearish,
        _ => MatchArchetype::Uncertain,
    }
}

fn match_archetype_from_probability(probability_up: f64) -> MatchArchetype {
    if probability_up >= 0.70 {
        MatchArchetype::StrongBullish
    } else if probability_up >= 0.55 {
        MatchArchetype::ModerateBullish
    } else if probability_up <= 0.30 {
        MatchArchetype::StrongBearish
    } else if probability_up <= 0.45 {
        MatchArchetype::ModerateBearish
    } else {
        MatchArchetype::Neutral
    }
}

fn low_or_abstain_forecast_quality(tastycast: Option<&Value>) -> bool {
    tastycast
        .and_then(|value| value.get("quality"))
        .and_then(Value::as_str)
        .is_some_and(|quality| {
            quality.eq_ignore_ascii_case("LOW") || quality.eq_ignore_ascii_case("ABSTAIN")
        })
}

#[allow(clippy::cast_precision_loss)]
fn credit_fraction_below_template(candidate: &SpreadCandidate) -> bool {
    if !(candidate.generator_version.contains("live_")
        || candidate.generator_version.contains("structure"))
    {
        return false;
    }
    if candidate.price_effect != PriceEffect::Credit || candidate.width_micros <= 0 {
        return false;
    }
    let Some(minimum) = STRATEGY_PLAYBOOK
        .template_for_kind(candidate.kind)
        .and_then(|template| template.entry_spec.as_ref())
        .and_then(|spec| spec.credit_over_width)
    else {
        return false;
    };
    (candidate.entry_price_micros as f64 / candidate.width_micros as f64) < minimum
}

fn scale_loss_micros(value: i64, mult: f64) -> i64 {
    if (mult - 0.5).abs() < 1e-9 {
        value / 2
    } else {
        value
    }
}

fn playbook_template_id(kind: SpreadKind) -> Option<String> {
    STRATEGY_PLAYBOOK
        .template_for_kind(kind)
        .map(|template| template.template_id.clone())
}

fn structure_token_matches(token: Option<&str>, kind: SpreadKind) -> bool {
    let Some(token) = token else {
        return false;
    };
    token == spread_kind_label(kind) || playbook_template_id(kind).as_deref() == Some(token)
}

fn package_short_breached(
    position: &ManagedPosition,
    structure_kind: Option<SpreadKind>,
    spot_micros: i64,
) -> bool {
    if position.legs.len() < 3 {
        return false;
    }
    let mut short_put = None;
    let mut short_call = None;
    for leg in position
        .legs
        .iter()
        .filter(|leg| leg.side == LegSide::Short)
    {
        match leg.right {
            OptionRight::Put => {
                short_put = Some(
                    short_put.map_or(leg.strike_micros, |value: i64| value.max(leg.strike_micros)),
                );
            }
            OptionRight::Call => {
                short_call = Some(
                    short_call.map_or(leg.strike_micros, |value: i64| value.min(leg.strike_micros)),
                );
            }
        }
    }
    range_boundary_breached(structure_kind, short_put, short_call, spot_micros)
}

fn range_boundary_breached(
    structure_kind: Option<SpreadKind>,
    short_put: Option<i64>,
    short_call: Option<i64>,
    spot_micros: i64,
) -> bool {
    // Short-strike boundary invalidation is meaningful for an iron condor's interior range. An
    // iron butterfly has the same short put/call strike, so applying this test to it makes every
    // non-exact spot a breach. Single-sided butterflies likewise need their modeled P&L/stop
    // policy, not directional credit-spread semantics.
    structure_kind == Some(SpreadKind::IronCondor)
        && (short_put.is_some_and(|strike| spot_micros <= strike)
            || short_call.is_some_and(|strike| spot_micros >= strike))
}

fn match_iv_regime_from_label(label: &str) -> MatchIvRegime {
    match label {
        "HIGH_VOLATILITY" | "HIGH" => MatchIvRegime::High,
        "LOW_VOLATILITY" | "LOW" => MatchIvRegime::Low,
        _ => MatchIvRegime::Mid,
    }
}

#[allow(clippy::cast_precision_loss)]
fn position_policy_for_candidate(
    trade: &ForecastTradePolicy,
    candidate: &SpreadCandidate,
    opened_at: DateTime<Utc>,
    hold_seconds: i64,
) -> PositionPolicy {
    let template = STRATEGY_PLAYBOOK.template_for_kind(candidate.kind);
    let spec = template.and_then(|item| item.exit_spec.as_ref());
    let mut profit = trade.profit_target_return_on_risk;
    if let Some(fraction) = spec.and_then(|item| item.profit_target_of_max)
        && candidate.max_loss_micros > 0
    {
        let from_max =
            fraction * candidate.max_profit_micros as f64 / candidate.max_loss_micros as f64;
        if from_max.is_finite() && from_max > 0.0 {
            profit = from_max;
        }
    }
    let mut stop = trade.stop_loss_return_on_risk;
    if let Some(package) = spec.and_then(|item| item.package_stop_ror)
        && package < stop
        && package > FORECAST_ABSOLUTE_STOP_LOSS_RETURN_ON_RISK
    {
        stop = package;
    }
    if candidate.price_effect == PriceEffect::Credit
        && let Some(multiple) = spec.and_then(|item| item.stop_multiple_of_credit)
    {
        let credit = candidate
            .max_profit_micros
            .max(candidate.entry_price_micros) as f64;
        if candidate.max_loss_micros > 0 && credit > 0.0 {
            let credit_stop = -(multiple * credit) / candidate.max_loss_micros as f64;
            if credit_stop.is_finite()
                && credit_stop < stop
                && credit_stop > FORECAST_ABSOLUTE_STOP_LOSS_RETURN_ON_RISK
            {
                stop = credit_stop;
            }
        }
    }
    // A template-derived soft stop must remain inside the hard absolute stop. A deep-credit
    // candidate can otherwise derive a soft stop beyond the absolute floor and make the whole
    // position policy invalid. Retain the compiled soft stop instead of aborting the session.
    if stop <= FORECAST_ABSOLUTE_STOP_LOSS_RETURN_ON_RISK {
        stop = FORECAST_STOP_LOSS_RETURN_ON_RISK;
    }
    if stop > FORECAST_STOP_LOSS_RETURN_ON_RISK {
        stop = FORECAST_STOP_LOSS_RETURN_ON_RISK;
    }
    PositionPolicy {
        policy_version: FORECAST_TRADE_POLICY_VERSION.to_owned(),
        profit_target_return_on_risk: Some(profit),
        stop_loss_return_on_risk: Some(stop),
        stop_return_reference: ReturnReference::EntryLiquidation,
        absolute_stop_loss_return_on_risk: Some(FORECAST_ABSOLUTE_STOP_LOSS_RETURN_ON_RISK),
        invalidation: None,
        time_exit_at: Some(opened_at + ChronoDuration::seconds(hold_seconds)),
        expiration_exit_at: Some(opened_at + ChronoDuration::seconds(trade.hold_ceiling_seconds)),
        maximum_mark_age_ms: 2_000,
    }
}

const fn spread_wave_direction(value: SpreadKind) -> WaveDirection {
    match value {
        SpreadKind::BullCallDebit | SpreadKind::BullPutCredit => WaveDirection::Up,
        SpreadKind::BearPutDebit | SpreadKind::BearCallCredit => WaveDirection::Down,
        SpreadKind::CallCalendarDebit
        | SpreadKind::PutCalendarDebit
        | SpreadKind::IronCondor
        | SpreadKind::IronButterfly
        | SpreadKind::CallButterfly
        | SpreadKind::PutButterfly => WaveDirection::None,
    }
}

fn protection_entry_key(symbol: &str, direction: WaveDirection) -> String {
    format!("{}|{direction:?}", symbol.to_ascii_uppercase())
}

const fn opposite_wave_direction(direction: WaveDirection) -> WaveDirection {
    match direction {
        WaveDirection::Up => WaveDirection::Down,
        WaveDirection::Down => WaveDirection::Up,
        WaveDirection::None => WaveDirection::None,
    }
}

const fn wave_direction_label(direction: WaveDirection) -> &'static str {
    match direction {
        WaveDirection::Up => "UP",
        WaveDirection::Down => "DOWN",
        WaveDirection::None => "NONE",
    }
}

const fn loss_protection_state_ui_label(state: LossProtectionState) -> &'static str {
    match state {
        LossProtectionState::Primed => "Primed",
        LossProtectionState::LossWatch => "LossWatch",
        LossProtectionState::Eligible => "Eligible",
        LossProtectionState::ReversalRequested => "ReversalRequested",
        LossProtectionState::Reversed => "Reversed",
        LossProtectionState::Recovered => "Recovered",
        LossProtectionState::Flattened => "Flattened",
        LossProtectionState::Exhausted => "Exhausted",
    }
}

const fn loss_protection_recovery_target(root_maximum_loss_micros: i64) -> i64 {
    // The V1 policy freezes the recovery objective at exactly 2% of root risk. Integer division
    // keeps fixed-point money deterministic and avoids converting authoritative micros to f64.
    root_maximum_loss_micros / 50
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn live_oi_landscape(
    surfaces: &LiveOptionSurfaces,
    underlying: &str,
    spot_micros: i64,
    observed_at: DateTime<Utc>,
) -> Option<OiLandscape> {
    let contracts = surfaces.selected_by_underlying.get(underlying)?;
    let mut grouped = BTreeMap::<(String, i64), OiStrike>::new();
    for (symbol, contract) in contracts {
        let Some(history) = surfaces.histories.get(symbol) else {
            continue;
        };
        let Some(summary) = history
            .summaries
            .iter()
            .rev()
            .find(|sample| sample.received_at <= observed_at)
        else {
            continue;
        };
        let Some(open_interest) = number(&summary.fields, "openInterest") else {
            continue;
        };
        if !open_interest.is_finite() || !(0.0..=1_000_000_000_000.0).contains(&open_interest) {
            continue;
        }
        let Ok(strike_micros) = dollars_to_micros(contract.strike) else {
            continue;
        };
        let row = grouped
            .entry((contract.expiration.clone(), strike_micros))
            .or_insert_with(|| OiStrike {
                expiration: contract.expiration.clone(),
                strike_micros,
                call_open_interest: 0,
                put_open_interest: 0,
                call_absolute_gamma: 0.0,
                put_absolute_gamma: 0.0,
            });
        let gamma = history
            .greeks
            .iter()
            .rev()
            .find(|sample| sample.received_at <= observed_at)
            .and_then(|sample| number(&sample.fields, "gamma"))
            .filter(|value| value.is_finite())
            .map_or(0.0, f64::abs);
        let open_interest = open_interest.floor() as u64;
        match contract.right {
            OptionRight::Call => {
                row.call_open_interest = open_interest;
                row.call_absolute_gamma = gamma;
            }
            OptionRight::Put => {
                row.put_open_interest = open_interest;
                row.put_absolute_gamma = gamma;
            }
        }
    }
    let rows = grouped.into_values().collect::<Vec<_>>();
    (!rows.is_empty())
        .then(|| build_oi_landscape(spot_micros, &rows, &OiLandscapePolicy::default()).ok())
        .flatten()
}

#[allow(clippy::cast_precision_loss)]
fn build_fast_magazine(input: FastWarmInput) -> Result<FastWarmOutput> {
    let policy = MagazineFreshnessPolicy::default();
    let mut evidence = Vec::new();
    let mut projections = BTreeMap::new();
    let mut oi_landscapes = BTreeMap::new();
    for mut projection in input.projections {
        let Some((evaluations, fast_evaluations, counterfactuals, timings)) =
            attach_live_option_contracts(
                &mut projection,
                &input.option_surfaces,
                input.compatibility_policy,
                input.compatibility_activation.as_ref(),
                &input.forecast_trade_policy,
                input.simulation.trade_learner_shadow.as_ref(),
            )
        else {
            continue;
        };
        let qualified_wave = qualified_wave_candidate(&projection, input.wave_activation.as_ref())?;
        let symbol = projection.symbol.clone();
        if let Some(spot_micros) = input.simulation.underlying_prices.get(&symbol).copied()
            && let Some(landscape) =
                live_oi_landscape(&input.option_surfaces, &symbol, spot_micros, input.built_at)
        {
            oi_landscapes.insert(symbol.clone(), landscape);
        }
        evidence.push(SimulationEvidence {
            symbol: symbol.clone(),
            probability_up: qualified_wave
                .as_ref()
                .map_or(projection.model_up_probability, |(_, probability_up)| {
                    Some(*probability_up)
                }),
            evaluations,
            fast_evaluations,
            counterfactuals,
            forecast_accepted: forecast_is_accepted(&projection),
            advised_kinds: structure_advice_spread_kinds(&projection),
            horizon_seconds: forecast_horizon_seconds(&projection),
            run_state: projection_run_direction(&projection),
            forecast_observed_at: projection.decision_timestamp,
            predicted_move_bps: forecast_predicted_move_bps(&projection),
            regime: counterfactual_regime(&projection),
        });
        projections.insert(
            symbol,
            FastWarmProjection {
                projection,
                timings,
            },
        );
    }
    let mut tickets = Vec::new();
    let mut staged_candidates = Vec::new();
    let mut blocked = Vec::new();
    let mut entries = BTreeMap::<String, FastMagazineEntry>::new();
    let mut protection_entries = BTreeMap::<String, FastMagazineEntry>::new();
    let mut allowed_direction_counts = BTreeMap::<(String, WaveDirection), usize>::new();
    let mut diagnostic_families = BTreeSet::<(String, WaveDirection, StrategyFamily)>::new();
    for item in &evidence {
        let mut ranked = item.fast_evaluations.iter().collect::<Vec<_>>();
        ranked.sort_by(|left, right| {
            input
                .simulation
                .control_allows_kind(right.candidate.kind)
                .cmp(&input.simulation.control_allows_kind(left.candidate.kind))
                .then_with(|| {
                    range_structure_priority(right.candidate.kind)
                        .cmp(&range_structure_priority(left.candidate.kind))
                })
                .then_with(|| {
                    oi_aligned_rank(right, oi_landscapes.get(&item.symbol))
                        .total_cmp(&oi_aligned_rank(left, oi_landscapes.get(&item.symbol)))
                })
        });
        for evaluation in ranked {
            let direction = spread_wave_direction(evaluation.candidate.kind);
            let allowed = input
                .simulation
                .control_allows_kind(evaluation.candidate.kind);
            if !admit_fast_magazine_candidate(
                &item.symbol,
                evaluation.candidate.kind,
                allowed,
                &mut allowed_direction_counts,
                &mut diagnostic_families,
            ) {
                continue;
            }
            let mut static_preflight = item.clone();
            static_preflight.forecast_accepted = true;
            static_preflight.probability_up = Some(match direction {
                WaveDirection::Up => 1.0,
                WaveDirection::Down => 0.0,
                WaveDirection::None => 0.5,
            });
            static_preflight.advised_kinds = vec![evaluation.candidate.kind];
            static_preflight.run_state = RunDirection::None;
            let (consider_passed, consider_reasons) = input
                .simulation
                .preflight_candidate(&static_preflight, evaluation)?;
            let legs = fast_contract_legs(
                &evaluation.candidate,
                &input.simulation.quotes,
                &input.option_surfaces,
            );
            let spot_micros = input
                .simulation
                .underlying_prices
                .get(&item.symbol)
                .copied()
                .unwrap_or_default();
            let remaining_move_required_bps = if direction == WaveDirection::None {
                0.0
            } else if spot_micros > 0 {
                10_000.0
                    * (evaluation.candidate.breakeven_micros - spot_micros).unsigned_abs() as f64
                    / spot_micros as f64
            } else {
                f64::INFINITY
            };
            let remaining_excursion = projections
                .get(&item.symbol)
                .and_then(|warmed| warmed.projection.wave_trader.as_ref())
                .and_then(|value| serde_json::from_value::<WaveEvaluation>(value.clone()).ok())
                .and_then(|evaluation| evaluation.forecast)
                .filter(|forecast| forecast.direction == direction)
                .map_or_else(
                    || {
                        RemainingExcursionCurve::linear(
                            (item.predicted_move_bps * direction.sign()).max(0.0),
                            f64::from(item.horizon_seconds.max(1)),
                        )
                    },
                    |forecast| RemainingExcursionCurve::from_wave_forecast(&forecast),
                );
            // TastyCast remains a hard safety veto for missing data or strong opposition, but an
            // ordinary low-confidence ABSTAIN no longer suppresses a causal breakout SIM trial.
            let cached_veto_accepted = if direction == WaveDirection::None {
                true
            } else {
                cached_breakout_veto_accepts(item.probability_up, direction)
            };
            let staged = StagedCandidate::new(
                input.generation_id,
                evaluation.evaluation_id,
                evaluation.candidate.snapshot_id,
                item.symbol.clone(),
                direction,
                spread_kind_label(evaluation.candidate.kind).to_owned(),
                legs,
                evaluation.candidate.max_loss_micros,
                evaluation.expected_return_on_risk,
                remaining_move_required_bps,
                remaining_excursion,
                cached_veto_accepted,
                ConsiderSnapshot {
                    gate_decision_id: GateDecisionId::derived(&format!(
                        "fast-consider/{}/{}",
                        input.generation_id, evaluation.evaluation_id
                    )),
                    passed: consider_passed,
                    reason_codes: consider_reasons,
                    evaluated_at: input.built_at,
                    policy_version: input.consider_policy_version.clone(),
                    config_hash: input.runtime_config_hash.clone(),
                },
                input.built_at,
            );
            // Loss protection is constructed at the same time as the primary magazine. Once an
            // original position has lost enough to invalidate its premise, the old directional
            // opinion cannot prevent the one permitted protective flip; data health, consider(),
            // freshness, economics, and risk still bind. This shelf is protection-only and cannot
            // authorize an ordinary entry.
            let mut protection_staged = staged.clone();
            protection_staged.cached_veto_accepted = item.probability_up.is_some();
            if let ArmResult::Armed(ticket) =
                arm_candidate(protection_staged, input.built_at, policy)
            {
                let key = protection_entry_key(&item.symbol, direction);
                let next = FastMagazineEntry {
                    ticket,
                    evaluation: evaluation.clone(),
                    probability_up: item.probability_up,
                    horizon_seconds: item.horizon_seconds,
                    veto: CachedVeto {
                        accepted: true,
                        data_healthy: true,
                        observed_at: item.forecast_observed_at,
                        reason_codes: vec![
                            "LOSS_PROTECTION_DIRECTIONAL_VETO_INVALIDATED_DATA_HEALTHY".to_owned(),
                        ],
                    },
                };
                let cheaper = protection_entries.get(&key).is_none_or(|existing| {
                    next.evaluation.candidate.max_loss_micros
                        < existing.evaluation.candidate.max_loss_micros
                });
                if cheaper {
                    protection_entries.insert(key, next);
                }
            }
            match arm_candidate(staged, input.built_at, policy) {
                ArmResult::Armed(ticket) => {
                    entries.insert(
                        ticket.armed_ticket_id.to_string(),
                        FastMagazineEntry {
                            ticket: ticket.clone(),
                            evaluation: evaluation.clone(),
                            probability_up: if direction == WaveDirection::None {
                                Some(0.5)
                            } else {
                                item.probability_up
                            },
                            horizon_seconds: item.horizon_seconds,
                            veto: CachedVeto {
                                accepted: cached_veto_accepted,
                                data_healthy: item.probability_up.is_some(),
                                observed_at: item.forecast_observed_at,
                                reason_codes: if cached_veto_accepted {
                                    vec![
                                        "CACHED_TASTYCAST_NO_HARD_DIRECTIONAL_OPPOSITION"
                                            .to_owned(),
                                    ]
                                } else {
                                    vec!["CACHED_TASTYCAST_HARD_DIRECTIONAL_OPPOSITION".to_owned()]
                                },
                            },
                        },
                    );
                    tickets.push(ticket);
                }
                ArmResult::Staged(candidate) => staged_candidates.push(candidate),
                ArmResult::Blocked(candidate) => blocked.push(candidate),
            }
        }
    }
    Ok(FastWarmOutput {
        magazine: MagazineSnapshot {
            generation_id: input.generation_id,
            built_at: input.built_at,
            published_at: Utc::now(),
            tickets,
            staged: staged_candidates,
            blocked,
            policy_version: MAGAZINE_POLICY_VERSION.to_owned(),
            authority: FAST_WAVE_AUTHORITY.to_owned(),
        },
        entries,
        protection_entries,
        evidence,
        projections,
        oi_landscapes,
    })
}

fn admit_fast_magazine_candidate(
    symbol: &str,
    kind: SpreadKind,
    allowed: bool,
    allowed_direction_counts: &mut BTreeMap<(String, WaveDirection), usize>,
    diagnostic_families: &mut BTreeSet<(String, WaveDirection, StrategyFamily)>,
) -> bool {
    let direction = spread_wave_direction(kind);
    if allowed {
        let count = allowed_direction_counts
            .entry((symbol.to_owned(), direction))
            .or_default();
        let direction_cap = if direction == WaveDirection::None {
            6
        } else {
            4
        };
        if *count >= direction_cap {
            return false;
        }
        *count += 1;
        return true;
    }
    // Retain one bounded diagnostic example per disallowed family/direction, but do not let it
    // consume the active profile's scarce magazine capacity.
    diagnostic_families.insert((symbol.to_owned(), direction, control_strategy_family(kind)))
}

const fn range_structure_priority(kind: SpreadKind) -> u8 {
    match kind {
        SpreadKind::IronCondor => 4,
        SpreadKind::IronButterfly => 3,
        SpreadKind::CallButterfly | SpreadKind::PutButterfly => 2,
        SpreadKind::CallCalendarDebit | SpreadKind::PutCalendarDebit => 1,
        _ => 0,
    }
}

fn shard_scanner_projections(
    projections: Vec<ReplayUiProjection>,
    workers: usize,
) -> Vec<Vec<ReplayUiProjection>> {
    if projections.is_empty() || workers == 0 {
        return Vec::new();
    }
    let n = workers.min(projections.len());
    let mut shards = (0..n).map(|_| Vec::new()).collect::<Vec<_>>();
    for (index, projection) in projections.into_iter().enumerate() {
        shards[index % n].push(projection);
    }
    shards
        .into_iter()
        .filter(|shard| !shard.is_empty())
        .collect()
}

fn oi_aligned_rank(evaluation: &SpreadEvaluation, landscape: Option<&OiLandscape>) -> f64 {
    let ror = evaluation.expected_return_on_risk;
    let Some(oi) = landscape else {
        return ror;
    };
    let direction = spread_wave_direction(evaluation.candidate.kind);
    let put = oi.put_oi_below_spot;
    let call = oi.call_oi_above_spot;
    let aligned = (put > call.saturating_mul(2) && direction == WaveDirection::Down)
        || (call > put.saturating_mul(2) && direction == WaveDirection::Up);
    let tilt = if aligned { 0.20 } else { 0.0 };
    let cluster_bonus = [
        oi.nearest_put_cluster.as_ref(),
        oi.nearest_call_cluster.as_ref(),
    ]
    .into_iter()
    .flatten()
    .map(|cluster| {
        let nearest = evaluation
            .candidate
            .legs
            .iter()
            .map(|leg| (leg.strike_micros - cluster.strike_micros).unsigned_abs())
            .min()
            .unwrap_or(u64::MAX);
        let band = cluster.strike_micros.unsigned_abs() / 200;
        if nearest <= band { 0.10 } else { 0.0 }
    })
    .fold(0.0, f64::max);
    ror + tilt + cluster_bonus
}

fn fast_contract_legs(
    candidate: &SpreadCandidate,
    quotes: &BTreeMap<String, SimMarketQuote>,
    surfaces: &LiveOptionSurfaces,
) -> Vec<ContractLegRef> {
    let legs = candidate
        .legs
        .iter()
        .filter_map(|leg| {
            let quote = quotes.get(&leg.symbol)?;
            let greeks_observed_at = surfaces
                .histories
                .get(&leg.symbol)?
                .greeks
                .back()?
                .received_at;
            let magnitude = i32::try_from(leg.quantity).ok()?;
            Some(ContractLegRef {
                contract_key: leg.symbol.clone(),
                quantity: if leg.side == LegSide::Long {
                    magnitude
                } else {
                    -magnitude
                },
                bid_micros: quote.bid_micros,
                ask_micros: quote.ask_micros,
                quote_observed_at: quote.received_at,
                greeks_observed_at,
            })
        })
        .collect::<Vec<_>>();
    if legs.len() == candidate.legs.len() {
        legs
    } else {
        Vec::new()
    }
}

#[allow(clippy::cast_precision_loss)]
fn action_snapshot_from_hot(
    sample: &HotFeatureSample,
    config_hash: &ConfigHash,
    oi_landscape: Option<OiLandscape>,
) -> ActionSnapshot {
    let mut snapshot = ActionSnapshot {
        action_snapshot_id: ActionSnapshotId::derived("pending"),
        source_snapshot_id: sample.source_snapshot_id,
        symbol: sample.symbol.clone(),
        observed_at: sample.observed_at,
        underlying: UnderlyingFeatures {
            price_velocity_z: sample.price_velocity_z,
            price_acceleration_z: sample.price_acceleration_z,
            short_return_bps: sample.breakout_distance_bps,
            realized_volatility_z: sample.price_velocity_z.abs(),
            realized_volatility_acceleration_z: sample.price_acceleration_z.abs(),
            trade_count_velocity_z: sample.underlying_volume_velocity_z,
            trade_count_acceleration_z: sample.underlying_volume_velocity_z,
            share_volume_velocity_z: sample.underlying_volume_velocity_z,
            share_volume_acceleration_z: sample.underlying_volume_velocity_z,
            relative_volume_z: sample.underlying_volume_velocity_z,
            spread_change_z: 0.0,
            distance_from_vwap_bps: 0.0,
            distance_from_opening_range_bps: sample.breakout_distance_bps,
            market_relative_return_bps: sample.breakout_distance_bps,
            sector_relative_return_bps: 0.0,
            peer_relative_return_bps: 0.0,
        },
        options: OptionFlowFeatures {
            volume_to_open_interest: 0.0,
            trade_count_velocity_z: sample.option_volume_velocity_z,
            volume_velocity_z: sample.option_volume_velocity_z,
            volume_acceleration_z: sample.option_volume_velocity_z,
            premium_flow_velocity_z: sample.delta_flow_imbalance,
            trade_aggression: sample.delta_flow_imbalance.clamp(-1.0, 1.0),
            call_put_imbalance: sample.delta_flow_imbalance.clamp(-1.0, 1.0),
            delta_weighted_flow_z: sample.delta_flow_imbalance,
            gamma_weighted_concentration_z: 0.0,
            iv_change_z: sample.iv_acceleration_z.unwrap_or_default(),
            iv_acceleration_z: sample.iv_acceleration_z.unwrap_or_default(),
            skew_movement_z: 0.0,
            bid_ask_width_bps: 0.0,
            quote_depth_score: 100.0,
            quote_stability_score: 100.0,
        },
        oi_landscape,
        feature_version: "ACTION_HUNTER_DIRECTIONAL_BREAKOUT_FEATURES_V2".to_owned(),
        config_hash: config_hash.clone(),
    };
    snapshot.action_snapshot_id = action_snapshot_id(&snapshot);
    snapshot
}

#[allow(clippy::cast_precision_loss)]
fn hot_feature_sample(
    symbol: &str,
    observed_at: DateTime<Utc>,
    price: f64,
    snapshot_id: SnapshotId,
    prices: &mut BTreeMap<String, VecDeque<PriceSample>>,
    flows: Option<&VecDeque<FastFlowBucket>>,
) -> Option<HotFeatureSample> {
    let samples = prices.entry(symbol.to_owned()).or_default();
    let bucket = observed_at.timestamp_millis().div_euclid(250);
    if samples
        .back()
        .is_some_and(|prior| prior.timestamp.timestamp_millis().div_euclid(250) == bucket)
    {
        let _ = samples.pop_back();
    } else if samples
        .back()
        .is_some_and(|prior| prior.timestamp > observed_at)
    {
        return None;
    }
    samples.push_back(PriceSample {
        timestamp: observed_at,
        price,
        snapshot_id,
    });
    let retain_after = observed_at - ChronoDuration::seconds(60);
    while samples
        .front()
        .is_some_and(|sample| sample.timestamp < retain_after)
    {
        let _ = samples.pop_front();
    }
    if samples.len() < 4 {
        return None;
    }
    // Hold the reference range one persistence window behind the current tick. A breakout can
    // therefore persist for the required second without moving the goalpost on every new high or
    // low, while every reference point still predates the decision.
    let breakout_cutoff = observed_at - ChronoDuration::milliseconds(1_000);
    let reference = samples
        .iter()
        .filter(|sample| sample.timestamp < breakout_cutoff)
        .collect::<Vec<_>>();
    if reference.len() < 3 {
        return None;
    }
    let prior_high = reference
        .iter()
        .map(|sample| sample.price)
        .fold(f64::NEG_INFINITY, f64::max);
    let prior_low = reference
        .iter()
        .map(|sample| sample.price)
        .fold(f64::INFINITY, f64::min);
    let breakout_distance_bps = if price > prior_high && prior_high > 0.0 {
        10_000.0 * (price / prior_high - 1.0)
    } else if price < prior_low && prior_low > 0.0 {
        10_000.0 * (price / prior_low - 1.0)
    } else {
        0.0
    };
    let reference_changes = reference
        .windows(2)
        .filter(|pair| pair[0].price > 0.0)
        .map(|pair| 10_000.0 * (pair[1].price / pair[0].price - 1.0))
        .collect::<Vec<_>>();
    let noise_scale = if reference_changes.is_empty() {
        0.25
    } else {
        (reference_changes
            .iter()
            .map(|change| change.powi(2))
            .sum::<f64>()
            / reference_changes.len() as f64)
            .sqrt()
            .max(0.25)
    };
    let breakout_strength = (breakout_distance_bps / noise_scale).clamp(-8.0, 8.0);
    let velocities = samples
        .iter()
        .collect::<Vec<_>>()
        .windows(2)
        .filter_map(|pair| {
            let seconds =
                (pair[1].timestamp - pair[0].timestamp).num_milliseconds() as f64 / 1_000.0;
            (seconds > 0.0 && pair[0].price > 0.0)
                .then(|| 10_000.0 * (pair[1].price / pair[0].price - 1.0) / seconds)
        })
        .rev()
        .take(60)
        .collect::<Vec<_>>();
    if velocities.len() < 3 {
        return None;
    }
    let latest_velocity = velocities[0];
    let baseline = &velocities[1..];
    let mean = baseline.iter().sum::<f64>() / baseline.len() as f64;
    let variance = baseline
        .iter()
        .map(|value| (value - mean).powi(2))
        .sum::<f64>()
        / baseline.len() as f64;
    let scale = variance.sqrt().max(0.25);
    let velocity_z = ((latest_velocity - mean) / scale).clamp(-8.0, 8.0);
    let acceleration_z = ((latest_velocity - velocities[1]) / scale).clamp(-8.0, 8.0);
    let relevant_flows = flows
        .map(|items| {
            items
                .iter()
                .filter(|item| item.bucket <= bucket)
                .rev()
                .take(60)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let underlying_volume_velocity_z = flow_latest_z(
        &relevant_flows
            .iter()
            .map(|item| item.underlying_volume)
            .collect::<Vec<_>>(),
    );
    let option_volume_z = flow_latest_z(
        &relevant_flows
            .iter()
            .map(|item| item.option_volume)
            .collect::<Vec<_>>(),
    );
    let option_trade_z = flow_latest_z(
        &relevant_flows
            .iter()
            .map(|item| item.option_trades as f64)
            .collect::<Vec<_>>(),
    );
    let option_volume_velocity_z = 0.7 * option_volume_z + 0.3 * option_trade_z;
    let delta_flow_imbalance = relevant_flows.first().map_or(0.0, |item| {
        (item.delta_flow / item.option_volume.max(1.0)).clamp(-1.0, 1.0)
    });
    let iv_values = relevant_flows
        .iter()
        .filter(|item| item.iv_count > 0)
        .map(|item| item.iv_sum / item.iv_count as f64)
        .collect::<Vec<_>>();
    let iv_acceleration_z = (iv_values.len() >= 3).then(|| {
        let changes = iv_values
            .windows(2)
            .map(|pair| pair[0] - pair[1])
            .collect::<Vec<_>>();
        flow_latest_z(&changes)
    });
    Some(HotFeatureSample {
        source_snapshot_id: samples.back()?.snapshot_id,
        symbol: symbol.to_owned(),
        observed_at,
        price_velocity_z: velocity_z,
        price_acceleration_z: acceleration_z,
        breakout_distance_bps,
        breakout_strength,
        underlying_volume_velocity_z,
        option_volume_velocity_z,
        delta_flow_imbalance,
        iv_acceleration_z,
    })
}

#[allow(clippy::cast_precision_loss)]
fn flow_latest_z(values: &[f64]) -> f64 {
    let Some((&latest, baseline)) = values.split_first() else {
        return 0.0;
    };
    if baseline.len() < 2 {
        return 0.0;
    }
    let mean = baseline.iter().sum::<f64>() / baseline.len() as f64;
    let variance = baseline
        .iter()
        .map(|value| (value - mean).powi(2))
        .sum::<f64>()
        / baseline.len() as f64;
    ((latest - mean) / variance.sqrt().max(1.0)).clamp(-8.0, 8.0)
}

fn forecast_predicted_move_bps(projection: &ReplayUiProjection) -> f64 {
    let target = projection
        .forecast
        .last()
        .and_then(|point| point.get("p50"))
        .and_then(Value::as_f64);
    target.map_or(0.0, |target| {
        if projection.underlying_price > 0.0 {
            10_000.0 * (target / projection.underlying_price - 1.0)
        } else {
            0.0
        }
    })
}

const fn manager_action_label(value: ManagerAction) -> &'static str {
    match value {
        ManagerAction::Hold => "HOLD",
        ManagerAction::ExitRequired => "EXIT_REQUIRED",
        ManagerAction::CloseShortKeepLong => "CLOSE_SHORT_KEEP_LONG",
        ManagerAction::CloseResidualLong => "CLOSE_RESIDUAL_LONG",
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
        ExitTrigger::LossProtection => "LOSS_PROTECTION",
        ExitTrigger::ProtectionRecovery => "PROTECTION_RECOVERY",
        ExitTrigger::ShortLiftRunner => "SHORT_LIFT_RUNNER",
        ExitTrigger::ShortLiftDefense => "SHORT_LIFT_DEFENSE",
        ExitTrigger::ResidualRunnerTarget => "RESIDUAL_RUNNER_TARGET",
        ExitTrigger::ResidualStop => "RESIDUAL_STOP",
        ExitTrigger::IntelFlatten => "INTEL_FLATTEN",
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

const FORECAST_CENTER_HORIZON_SECONDS: u32 = 300;

#[allow(clippy::too_many_lines)]
fn attach_v4_forecast_center(
    projection: &mut ReplayUiProjection,
    skill_matrix: Option<&SkillMatrixArtifact>,
    campaign: Option<&V4CampaignState>,
    now: DateTime<Utc>,
) {
    let forecast = projection
        .tastycast
        .as_ref()
        .and_then(|value| serde_json::from_value::<TastyCastForecast>(value.clone()).ok());
    if forecast.is_none() && skill_matrix.is_none() && campaign.is_none() {
        return;
    }
    let barrier = forecast.as_ref().and_then(|item| {
        item.barrier_surface
            .as_ref()?
            .barriers
            .iter()
            .find(|barrier| {
                barrier.side == BarrierSide::Upside
                    && (barrier.normalized_distance - 1.0).abs() <= 1e-9
            })
    });
    let models = frozen_v3_controls()
        .into_iter()
        .map(|control| {
            let probability_touch = match control.model_id {
                "A0" => barrier.and_then(|item| {
                    item.probabilities
                        .iter()
                        .find(|point| point.horizon_seconds == FORECAST_CENTER_HORIZON_SECONDS)
                        .map(|point| point.probability_touch)
                }),
                "A1" => barrier.and_then(|item| {
                    item.challenger.as_ref().and_then(|challenger| {
                        challenger
                            .probabilities
                            .iter()
                            .find(|point| point.horizon_seconds == FORECAST_CENTER_HORIZON_SECONDS)
                            .map(|point| point.probability_touch)
                    })
                }),
                "A2" => barrier.and_then(|item| {
                    item.conditional_challenger.as_ref().and_then(|challenger| {
                        challenger
                            .probabilities
                            .iter()
                            .find(|point| point.horizon_seconds == FORECAST_CENTER_HORIZON_SECONDS)
                            .map(|point| point.probability_touch)
                    })
                }),
                "A3" => barrier.and_then(|item| {
                    item.routed_challenger.as_ref().and_then(|challenger| {
                        challenger
                            .probabilities
                            .iter()
                            .find(|point| point.horizon_seconds == FORECAST_CENTER_HORIZON_SECONDS)
                            .map(|point| point.probability_touch)
                    })
                }),
                "A4" => forecast.as_ref().and_then(|item| {
                    item.competing_risks.iter().find(|risk| {
                        risk.target_side == BarrierSide::Upside
                            && risk.horizon_seconds == FORECAST_CENTER_HORIZON_SECONDS
                            && (risk.normalized_distance - 1.0).abs() <= 1e-9
                    })
                    .map(|risk| risk.probability_target_first)
                }),
                _ => None,
            };
            let available = probability_touch.is_some()
                || (control.model_id == "A5"
                    && forecast.as_ref().is_some_and(|item| {
                        item.joint_price_iv.iter().any(|entry| {
                            entry.horizon_seconds == FORECAST_CENTER_HORIZON_SECONDS
                        })
                    }));
            let skill = skill_matrix.and_then(|matrix| {
                matrix.cells.iter().find(|cell| {
                    cell.model_id == control.model_id
                        && cell.hierarchy_level == SkillHierarchyLevel::Model
                })
            });
            json!({
                "modelId": control.model_id,
                "name": control.name,
                "status": if available { "AVAILABLE" } else { "UNAVAILABLE" },
                "authority": control.authority,
                "probabilityTouch": probability_touch,
                "skillStatus": skill.map(|cell| cell.status),
                "uniqueDays": skill.map(|cell| cell.unique_days),
                "sampleCount": skill.map(|cell| cell.sample_count),
                "meanBrier": skill.map(|cell| cell.mean_brier),
                "brierSkillVsBestIncumbent": skill.and_then(|cell| cell.brier_skill_vs_best_incumbent),
                "bestIncumbentModelId": skill.map(|cell| cell.best_incumbent_model_id.clone()),
            })
        })
        .collect::<Vec<_>>();
    let competing_risk = forecast.as_ref().and_then(|item| {
        item.competing_risks
            .iter()
            .find(|risk| {
                risk.target_side == BarrierSide::Upside
                    && risk.horizon_seconds == FORECAST_CENTER_HORIZON_SECONDS
                    && (risk.normalized_distance - 1.0).abs() <= 1e-9
            })
            .map(|risk| {
                json!({
                    "targetFirst": risk.probability_target_first,
                    "stopFirst": risk.probability_stop_first,
                    "neither": risk.probability_neither,
                })
            })
    });
    let iv_forecast = forecast.as_ref().and_then(|item| {
        item.joint_price_iv
            .iter()
            .find(|entry| entry.horizon_seconds == FORECAST_CENTER_HORIZON_SECONDS)
            .map(|entry| {
                json!({
                    "atmIvChange": entry.expected_iv_change_points,
                    "skewChange": entry.expected_skew_change,
                })
            })
    });
    projection.v4_forecast_center = Some(json!({
        "schemaVersion": 1,
        "status": "RESEARCH_ONLY",
        "authority": SKILL_MATRIX_AUTHORITY,
        "pruningAuthorized": false,
        "liveTradingAuthority": "NONE",
        "generatedAt": now,
        "symbol": forecast.as_ref().map(|item| item.symbol.clone()),
        "decisionTimestamp": forecast.as_ref().map(|item| item.decision_timestamp),
        "parentForecastId": forecast.as_ref().map(|item| item.forecast_id),
        "horizonSeconds": FORECAST_CENTER_HORIZON_SECONDS,
        "models": models,
        "competingRisk": competing_risk,
        "ivForecast": iv_forecast,
        "skill": {
            "trainingCutoffDate": skill_matrix.map(|matrix| matrix.training_cutoff_date.clone()),
            "evidenceDays": skill_matrix.map(|matrix| matrix.evidence_days),
        },
        "campaign": {
            "present": campaign.is_some(),
            "campaignId": campaign.map(|state| state.campaign_id.clone()),
            "assignedLifecycle": campaign.map(|state| state.assigned_lifecycle),
            "eValue": campaign.map(|state| state.evaluation.sequential.e_value),
            "anytimeValidRejectNull": campaign.map(|state| {
                state.evaluation.sequential.anytime_valid_reject_null
            }),
            "brierSkillVsBest": campaign.and_then(|state| {
                state.evaluation.sequential.brier_skill_vs_best
            }),
        },
    }));
}

fn load_skill_matrix_artifact(path: &Path) -> Result<SkillMatrixArtifact> {
    let metadata = fs::metadata(path)
        .with_context(|| format!("skill matrix {} is unavailable", path.display()))?;
    if !metadata.is_file() || metadata.len() > MAX_STRIKE_EVIDENCE_REPORT_BYTES {
        bail!("skill matrix must be a bounded regular file")
    }
    let artifact: SkillMatrixArtifact = serde_json::from_slice(&fs::read(path)?)?;
    if artifact.authority != SKILL_MATRIX_AUTHORITY || artifact.status != "RESEARCH_ONLY" {
        bail!("skill matrix is not research-only")
    }
    Ok(artifact)
}

fn load_v4_campaign_state(path: &Path) -> Result<V4CampaignState> {
    let metadata = fs::metadata(path)
        .with_context(|| format!("V4 campaign state {} is unavailable", path.display()))?;
    if !metadata.is_file() || metadata.len() > MAX_STRIKE_EVIDENCE_REPORT_BYTES {
        bail!("V4 campaign state must be a bounded regular file")
    }
    let state: V4CampaignState = serde_json::from_slice(&fs::read(path)?)?;
    if state.authority != V4_CAMPAIGN_STATE_AUTHORITY || state.live_trading_authority != "NONE" {
        bail!("V4 campaign state claims promotion or live authority")
    }
    Ok(state)
}

fn attach_wave_trader(
    projection: &mut ReplayUiProjection,
    state_dir: Option<&Path>,
    activation: Option<&WaveActivation>,
    symbol: &str,
    now: DateTime<Utc>,
    engine_source_at: Option<DateTime<Utc>>,
) -> Result<()> {
    let Some(state_dir) = state_dir else {
        return Ok(());
    };
    let path = state_dir.join("latest").join(format!("{symbol}.json"));
    let Ok(metadata) = fs::metadata(&path) else {
        return Ok(());
    };
    if metadata.len() > 2 * 1024 * 1024 {
        bail!("Wave Trader latest evidence exceeds the bounded size limit")
    }
    let bytes = fs::read(&path)
        .with_context(|| format!("read Wave Trader projection {}", path.display()))?;
    let evaluation: WaveEvaluation = serde_json::from_slice(&bytes)
        .with_context(|| format!("invalid Wave Trader projection {}", path.display()))?;
    if evaluation.action.symbol != symbol || evaluation.wave.symbol != symbol {
        bail!("Wave Trader symbol mismatch for {symbol}")
    }
    if evaluation.authority != WAVE_AUTHORITY
        || evaluation.action.authority != WAVE_AUTHORITY
        || evaluation.wave.authority != WAVE_AUTHORITY
        || evaluation.attack.authority != WAVE_AUTHORITY
        || evaluation
            .forecast
            .as_ref()
            .is_some_and(|forecast| forecast.authority != WAVE_AUTHORITY)
    {
        bail!("Wave Trader evidence attempted to exceed shadow/SIM authority")
    }
    if let Some(activation) = activation {
        validate_wave_evaluation_activation(&evaluation, activation)?;
    }
    let observed_at = evaluation.action.observed_at;
    if evaluation.wave.observed_at != observed_at || (now - observed_at).num_milliseconds() > 30_000
    {
        return Ok(());
    }
    let Some(engine_source_at) = engine_source_at else {
        return Ok(());
    };
    if observed_at > engine_source_at + ChronoDuration::seconds(1) {
        return Ok(());
    }
    let mut value = serde_json::to_value(evaluation)?;
    if let Some(activation) = activation
        && let Some(object) = value.as_object_mut()
    {
        object.insert(
            "activation".to_owned(),
            json!({
                "activation_id": activation.activation_id,
                "execution_scope": activation.execution_scope,
                "authority": activation.authority,
            }),
        );
    }
    projection.wave_trader = Some(value);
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
    for point in &mut projection.volume_history {
        point.minute += offset_minutes;
    }
    projection
        .volume_history
        .retain(|point| point.minute <= 0.0);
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

const WAVE_CHART_AUTHORITY: &str = "DISPLAY_ONLY_AUTHORITATIVE_EVIDENCE_NO_EXECUTION_AUTHORITY";

#[allow(clippy::cast_precision_loss, clippy::too_many_lines)]
fn attach_wave_chart(
    projection: &mut ReplayUiProjection,
    oi_landscape: Option<&OiLandscape>,
) -> Result<()> {
    let Some(tastycast_value) = projection.tastycast.as_ref() else {
        return Ok(());
    };
    let forecast: TastyCastForecast = serde_json::from_value(tastycast_value.clone())
        .context("Wave Chart requires a valid TastyCast forecast")?;
    if forecast.symbol != projection.symbol {
        bail!("Wave Chart TastyCast symbol mismatch")
    }
    let required_horizons = [60_u32, 300, 900, 1_800];
    if !required_horizons.iter().all(|seconds| {
        forecast
            .horizons
            .iter()
            .any(|horizon| horizon.horizon_seconds == *seconds && !horizon.path.is_empty())
    }) {
        return Ok(());
    }

    let wave_evaluation = projection
        .wave_trader
        .as_ref()
        .and_then(|value| serde_json::from_value::<WaveEvaluation>(value.clone()).ok());
    let wave_forecast = wave_evaluation
        .as_ref()
        .and_then(|evaluation| evaluation.forecast.as_ref());
    let direction = wave_forecast
        .map(|value| value.direction)
        .or_else(|| wave_evaluation.as_ref().map(|value| value.wave.direction))
        .unwrap_or(WaveDirection::None);
    let current_price = forecast.source_price;

    let horizons = required_horizons
        .into_iter()
        .filter_map(|seconds| {
            let horizon = forecast
                .horizons
                .iter()
                .find(|candidate| candidate.horizon_seconds == seconds)?;
            let race = wave_forecast.and_then(|wave| {
                wave.barrier_races
                    .iter()
                    .find(|candidate| candidate.horizon_seconds == seconds)
            });
            let (target_level, adverse_level) = race.map_or((None, None), |race| {
                let target_move = current_price * f64::from(race.target_bps) / 10_000.0;
                let adverse_move = current_price * f64::from(race.adverse_bps) / 10_000.0;
                match direction {
                    WaveDirection::Up => (
                        Some(current_price + target_move),
                        Some(current_price - adverse_move),
                    ),
                    WaveDirection::Down => (
                        Some(current_price - target_move),
                        Some(current_price + adverse_move),
                    ),
                    WaveDirection::None => (None, None),
                }
            });
            let continuation_probability =
                wave_forecast.and_then(|wave| wave.continuation_at(seconds));
            Some(json!({
                "horizonSeconds": seconds,
                "role": match seconds {
                    60 => "IGNITION",
                    300 => "PRIMARY",
                    _ => "CONTEXT",
                },
                "probabilityUp": horizon.probability_up,
                "directionAgreement": horizon.direction_agreement,
                "forecastPath": horizon.path,
                "targetLevel": target_level,
                "adverseLevel": adverse_level,
                "probabilityTargetFirst": race.map(|value| value.probability_target_first),
                "probabilityAdverseFirst": race.map(|value| value.probability_adverse_first),
                "probabilityNeither": race.map(|value| value.probability_neither),
                "continuationProbability": continuation_probability,
            }))
        })
        .collect::<Vec<_>>();

    let wave = wave_evaluation.as_ref().map(|evaluation| {
        let wave_forecast = evaluation.forecast.as_ref();
        let expected_peak_at = wave_forecast.map(|value| {
            value.wave_started_at + ChronoDuration::seconds(i64::from(value.predicted_peak_seconds))
        });
        let expected_peak_price = wave_forecast.and_then(|value| {
            let movement = current_price * value.expected_remaining_mfe_bps / 10_000.0;
            match value.direction {
                WaveDirection::Up => Some(current_price + movement),
                WaveDirection::Down => Some(current_price - movement),
                WaveDirection::None => None,
            }
        });
        let expected_peak_minute = wave_forecast.map(|value| {
            f64::from(
                value
                    .predicted_peak_seconds
                    .saturating_sub(value.wave_age_seconds),
            ) / 60.0
        });
        json!({
            "waveId": evaluation.wave.wave_id,
            "state": evaluation.wave.state,
            "direction": evaluation.wave.direction,
            "condition": evaluation.wave.condition,
            "waveAgeSeconds": wave_forecast.map(|value| value.wave_age_seconds),
            "confidence": wave_forecast.map(|value| value.confidence),
            "expectedRemainingMfeBps": wave_forecast.map(|value| value.expected_remaining_mfe_bps),
            "expectedRemainingMaeBps": wave_forecast.map(|value| value.expected_remaining_mae_bps),
            "predictedPeakSeconds": wave_forecast.map(|value| value.predicted_peak_seconds),
            "expectedRemainingSeconds": wave_forecast.map(|value| value.expected_remaining_seconds),
            "expectedPeakAt": expected_peak_at,
            "expectedPeakMinute": expected_peak_minute,
            "expectedPeakPrice": expected_peak_price,
            "quality": wave_forecast.map(|value| value.quality),
            "reasonCodes": wave_forecast.map_or_else(
                || evaluation.wave.reason_codes.clone(),
                |value| value.reason_codes.clone(),
            ),
        })
    });

    let oi_zones = oi_landscape
        .into_iter()
        .flat_map(|landscape| {
            [
                ("CALL", landscape.nearest_call_cluster.as_ref()),
                ("PUT", landscape.nearest_put_cluster.as_ref()),
            ]
        })
        .filter_map(|(side, cluster)| {
            let cluster = cluster?;
            let price = cluster.strike_micros as f64 / 1_000_000.0;
            let half_width = (forecast.source_price * 0.000_5).max(0.01);
            Some(json!({
                "side": side,
                "lowerPrice": price - half_width,
                "upperPrice": price + half_width,
                "openInterest": cluster.open_interest,
                "expiration": cluster.expiration,
                "label": format!("{side} OI · {}", cluster.open_interest),
            }))
        })
        .collect::<Vec<_>>();

    let selected_attack = projection
        .strategy_opportunities
        .iter()
        .find(|value| value.get("forecastFit").and_then(Value::as_str) == Some("MATCH"))
        .or_else(|| projection.strategy_opportunities.first())
        .cloned();
    projection.wave_chart = Some(json!({
        "schemaVersion": 2,
        "contractVersion": "WAVE_CHART_V2",
        "authority": WAVE_CHART_AUTHORITY,
        "symbol": projection.symbol,
        "currentPrice": current_price,
        "observedAt": forecast.decision_timestamp,
        "defaultHorizonSeconds": 300,
        "maximumWaveHoldSeconds": 600,
        "actualHistory": projection.actual,
        "volumeHistory": projection.volume_history,
        "horizons": horizons,
        "wave": wave,
        "oiZones": oi_zones,
        "selectedAttack": selected_attack,
    }));
    Ok(())
}

fn structure_advice_kinds(projection: &ReplayUiProjection) -> (Option<&str>, Option<&str>) {
    let Some(advice) = projection.structure_advice.as_ref() else {
        return (None, None);
    };
    (
        advice
            .get("advisedKind")
            .and_then(Value::as_str)
            .filter(|kind| *kind != "NONE"),
        advice.get("alternateKind").and_then(Value::as_str),
    )
}

fn structure_advice_spread_kinds(projection: &ReplayUiProjection) -> Vec<SpreadKind> {
    let (advised, alternate) = structure_advice_kinds(projection);
    [advised, alternate]
        .into_iter()
        .flatten()
        .filter_map(|kind| match kind {
            "BULL_CALL_DEBIT" => Some(SpreadKind::BullCallDebit),
            "BULL_PUT_CREDIT" => Some(SpreadKind::BullPutCredit),
            "BEAR_PUT_DEBIT" => Some(SpreadKind::BearPutDebit),
            "BEAR_CALL_CREDIT" => Some(SpreadKind::BearCallCredit),
            "CALL_CALENDAR_DEBIT" => Some(SpreadKind::CallCalendarDebit),
            "PUT_CALENDAR_DEBIT" => Some(SpreadKind::PutCalendarDebit),
            "IRON_CONDOR" => Some(SpreadKind::IronCondor),
            "IRON_BUTTERFLY" => Some(SpreadKind::IronButterfly),
            "CALL_BUTTERFLY" => Some(SpreadKind::CallButterfly),
            "PUT_BUTTERFLY" => Some(SpreadKind::PutButterfly),
            _ => None,
        })
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn forecast_horizon_seconds(projection: &ReplayUiProjection) -> u32 {
    projection
        .forecast_acceptance
        .as_ref()
        .and_then(|value| value.get("horizonSeconds"))
        .and_then(Value::as_u64)
        .and_then(|value| u32::try_from(value).ok())
        .filter(|value| *value > 0)
        .unwrap_or(300)
}

fn forecast_hold_seconds(horizon_seconds: u32, policy: &ForecastTradePolicy) -> i64 {
    i64::from(horizon_seconds).clamp(policy.hold_floor_seconds, policy.hold_ceiling_seconds)
}

fn teacher_selection_score(
    policy: &ForecastTradePolicy,
    teacher: &SimTeacherState,
    symbol: &str,
    eligible: &[&SpreadEvaluation],
    item: &SpreadEvaluation,
    now: DateTime<Utc>,
) -> f64 {
    spread_cycle_score(policy, eligible, item) + teacher.seek_bonus(symbol, item, now)
}

fn spread_cycle_score(
    policy: &ForecastTradePolicy,
    eligible: &[&SpreadEvaluation],
    item: &SpreadEvaluation,
) -> f64 {
    let expected_values = eligible
        .iter()
        .map(|evaluation| evaluation.expected_pnl_micros)
        .collect::<Vec<_>>();
    let returns = eligible
        .iter()
        .map(|evaluation| evaluation.expected_return_on_risk)
        .collect::<Vec<_>>();
    let target_stop_edge =
        f64::midpoint(item.probability_target - item.probability_stop, 1.0).clamp(0.0, 1.0);
    policy.ranking_expected_value * normalize_scores(item.expected_pnl_micros, &expected_values)
        + policy.ranking_directional_edge * target_stop_edge
        + policy.ranking_return_on_risk * normalize_scores(item.expected_return_on_risk, &returns)
        + policy.ranking_liquidity * (item.candidate.liquidity_score / 100.0).clamp(0.0, 1.0)
}

#[allow(clippy::cast_precision_loss)]
fn sim_execution_control_view(policy: &SimExecutionPolicy, stop_loss_return_on_risk: f64) -> Value {
    let effective_entry_floor =
        stop_loss_return_on_risk + policy.minimum_entry_stop_headroom_return_on_risk;
    json!({
        "minimumExpectedPnl": policy.minimum_expected_pnl_micros / 1_000_000.0,
        "minimumReturnOnRisk": policy.minimum_return_on_risk,
        "minimumLiquidityScore": policy.minimum_liquidity_score,
        "maximumFillUncertaintyBps": policy.maximum_fill_uncertainty_bps,
        "maximumCandidateLoss": policy.maximum_candidate_loss_micros as f64 / 1_000_000.0,
        "maximumTotalDefinedRisk": policy.maximum_total_defined_risk_micros as f64 / 1_000_000.0,
        "maximumOpenPositions": policy.maximum_open_positions,
        "maximumDailySelectedOrders": policy.maximum_daily_selected_orders,
        "maximumDailyLoss": policy.maximum_daily_loss_micros as f64 / 1_000_000.0,
        "symbolCooldownSeconds": policy.symbol_cooldown_seconds,
        "minimumEntryStopHeadroomReturnOnRisk": policy.minimum_entry_stop_headroom_return_on_risk,
        "effectiveMinimumEntryLiquidationReturnOnRisk": effective_entry_floor,
    })
}

fn forecast_trade_control_view(policy: &ForecastTradePolicy) -> Value {
    json!({
        "version": policy.policy_version,
        "profitTargetReturnOnRisk": policy.profit_target_return_on_risk,
        "stopLossReturnOnRisk": policy.stop_loss_return_on_risk,
        "holdFloorSeconds": policy.hold_floor_seconds,
        "holdCeilingSeconds": policy.hold_ceiling_seconds,
        "invalidationMarks": policy.invalidation_marks,
        "invalidationGraceSeconds": policy.invalidation_grace_seconds,
        "ranking": {
            "expectedValue": policy.ranking_expected_value,
            "directionalEdge": policy.ranking_directional_edge,
            "returnOnRisk": policy.ranking_return_on_risk,
            "liquidity": policy.ranking_liquidity,
        },
    })
}

fn overlay_control_view(overlay: Option<&SimOperatorOverlay>) -> Value {
    match overlay {
        Some(overlay) => json!({
            "present": true,
            "authority": SIM_OVERLAY_AUTHORITY,
            "appliedAt": overlay.applied_at,
            "commandId": overlay.command_id,
            "reason": overlay.reason,
            "fields": overlay.fields,
        }),
        None => json!({
            "present": false,
            "authority": "SESSION_SCOPED_SIM_OVERLAY_NOT_ATTACHED",
        }),
    }
}

fn merge_session_overlay(
    compiled_execution: &SimExecutionPolicy,
    compiled_trade: &ForecastTradePolicy,
    payload: &Value,
) -> Result<(SimExecutionPolicy, ForecastTradePolicy, Value)> {
    let mut object = payload
        .as_object()
        .context("overlay payload must be a JSON object")?
        .clone();
    let trade_payload = object.remove("forecastTrade");
    if object.is_empty() && trade_payload.is_none() {
        bail!("overlay payload has no fields");
    }
    let (execution, mut fields) = if object.is_empty() {
        (compiled_execution.clone(), serde_json::Map::new())
    } else {
        let (policy, value) =
            merge_sim_execution_overlay(compiled_execution, &Value::Object(object))?;
        (
            policy,
            value
                .as_object()
                .cloned()
                .context("SIM overlay fields must be an object")?,
        )
    };
    let trade = if let Some(trade_payload) = trade_payload {
        let (policy, value) = merge_forecast_trade_overlay(compiled_trade, &trade_payload)?;
        fields.insert("forecastTrade".to_owned(), value);
        policy
    } else {
        compiled_trade.clone()
    };
    validate_entry_stop_headroom(&execution, &trade)?;
    Ok((execution, trade, Value::Object(fields)))
}

fn validate_entry_stop_headroom(
    execution: &SimExecutionPolicy,
    trade: &ForecastTradePolicy,
) -> Result<()> {
    let headroom = execution.minimum_entry_stop_headroom_return_on_risk;
    let effective_floor = trade.stop_loss_return_on_risk + headroom;
    if !headroom.is_finite()
        || headroom <= 0.0
        || !effective_floor.is_finite()
        || effective_floor >= 0.0
    {
        bail!(
            "entry stop headroom must be positive and keep the effective immediate-liquidation floor below zero"
        )
    }
    Ok(())
}

#[allow(clippy::cast_precision_loss)]
fn merge_sim_execution_overlay(
    compiled: &SimExecutionPolicy,
    payload: &Value,
) -> Result<(SimExecutionPolicy, Value)> {
    let object = payload
        .as_object()
        .context("overlay payload must be a JSON object")?;
    if object.is_empty() {
        bail!("overlay payload has no fields");
    }
    let mut policy = compiled.clone();
    let mut fields = serde_json::Map::new();
    for (key, value) in object {
        match key.as_str() {
            "minimumExpectedPnl" => {
                let dollars = overlay_finite(value, key)?;
                overlay_range(key, dollars, -100.0, 50.0)?;
                policy.minimum_expected_pnl_micros = dollars * 1_000_000.0;
                fields.insert(key.clone(), json!(dollars));
            }
            "minimumReturnOnRisk" => {
                let next = overlay_finite(value, key)?;
                overlay_range(key, next, -0.50, 0.20)?;
                policy.minimum_return_on_risk = next;
                fields.insert(key.clone(), json!(next));
            }
            "minimumEntryStopHeadroomReturnOnRisk" => {
                let next = overlay_finite(value, key)?;
                overlay_range(
                    key,
                    next,
                    compiled.minimum_entry_stop_headroom_return_on_risk,
                    0.20,
                )?;
                policy.minimum_entry_stop_headroom_return_on_risk = next;
                fields.insert(key.clone(), json!(next));
            }
            "minimumLiquidityScore" => {
                let next = overlay_finite(value, key)?;
                overlay_range(key, next, 20.0, 80.0)?;
                policy.minimum_liquidity_score = next;
                fields.insert(key.clone(), json!(next));
            }
            "maximumFillUncertaintyBps" => {
                let next = overlay_integer(value, key)?;
                overlay_integer_range(key, next, 500, compiled.maximum_fill_uncertainty_bps)?;
                policy.maximum_fill_uncertainty_bps = next;
                fields.insert(key.clone(), json!(next));
            }
            "maximumCandidateLoss" => {
                let dollars = overlay_finite(value, key)?;
                let compiled_dollars = compiled.maximum_candidate_loss_micros as f64 / 1_000_000.0;
                overlay_range(key, dollars, 50.0, compiled_dollars)?;
                policy.maximum_candidate_loss_micros = dollars_to_micros(dollars)?;
                fields.insert(key.clone(), json!(dollars));
            }
            "maximumTotalDefinedRisk" => {
                let dollars = overlay_finite(value, key)?;
                let compiled_dollars =
                    compiled.maximum_total_defined_risk_micros as f64 / 1_000_000.0;
                overlay_range(key, dollars, 200.0, compiled_dollars)?;
                policy.maximum_total_defined_risk_micros = dollars_to_micros(dollars)?;
                fields.insert(key.clone(), json!(dollars));
            }
            "maximumOpenPositions" => {
                let next = overlay_integer(value, key)?;
                overlay_integer_range(
                    key,
                    next,
                    1,
                    i64::try_from(compiled.maximum_open_positions).unwrap_or(i64::MAX),
                )?;
                policy.maximum_open_positions =
                    usize::try_from(next).context("maximumOpenPositions is out of range")?;
                fields.insert(key.clone(), json!(next));
            }
            "maximumDailySelectedOrders" => {
                let next = overlay_integer(value, key)?;
                overlay_integer_range(
                    key,
                    next,
                    1,
                    i64::try_from(compiled.maximum_daily_selected_orders).unwrap_or(i64::MAX),
                )?;
                policy.maximum_daily_selected_orders =
                    u64::try_from(next).context("maximumDailySelectedOrders is out of range")?;
                fields.insert(key.clone(), json!(next));
            }
            "maximumDailyLoss" => {
                let dollars = overlay_finite(value, key)?;
                let compiled_dollars = compiled.maximum_daily_loss_micros as f64 / 1_000_000.0;
                overlay_range(key, dollars, 50.0, compiled_dollars)?;
                policy.maximum_daily_loss_micros = dollars_to_micros(dollars)?;
                fields.insert(key.clone(), json!(dollars));
            }
            "symbolCooldownSeconds" => {
                let next = overlay_integer(value, key)?;
                overlay_integer_range(key, next, 60, compiled.symbol_cooldown_seconds.max(60))?;
                policy.symbol_cooldown_seconds = next;
                fields.insert(key.clone(), json!(next));
            }
            _ => bail!("unsupported overlay field {key}"),
        }
    }
    Ok((policy, Value::Object(fields)))
}

fn merge_forecast_trade_overlay(
    compiled: &ForecastTradePolicy,
    payload: &Value,
) -> Result<(ForecastTradePolicy, Value)> {
    let object = payload
        .as_object()
        .context("forecastTrade overlay must be a JSON object")?;
    if object.is_empty() {
        bail!("forecastTrade overlay has no fields");
    }
    let mut policy = compiled.clone();
    let mut fields = serde_json::Map::new();
    for (key, value) in object {
        match key.as_str() {
            "profitTargetReturnOnRisk" => {
                let next = overlay_finite(value, key)?;
                overlay_range(key, next, 0.15, 0.50)?;
                policy.profit_target_return_on_risk = next;
                fields.insert(key.clone(), json!(next));
            }
            "stopLossReturnOnRisk" => {
                let next = overlay_finite(value, key)?;
                overlay_range(key, next, -0.30, -0.10)?;
                policy.stop_loss_return_on_risk = next;
                fields.insert(key.clone(), json!(next));
            }
            "holdFloorSeconds" => {
                let next = overlay_integer(value, key)?;
                overlay_integer_range(key, next, 60, 300)?;
                policy.hold_floor_seconds = next;
                fields.insert(key.clone(), json!(next));
            }
            "holdCeilingSeconds" => {
                let next = overlay_integer(value, key)?;
                overlay_integer_range(key, next, 300, 900)?;
                policy.hold_ceiling_seconds = next;
                fields.insert(key.clone(), json!(next));
            }
            "invalidationMarks" => {
                let next = overlay_integer(value, key)?;
                overlay_integer_range(key, next, 1, 4)?;
                policy.invalidation_marks =
                    u8::try_from(next).context("invalidationMarks is out of range")?;
                fields.insert(key.clone(), json!(next));
            }
            "invalidationGraceSeconds" => {
                let next = overlay_integer(value, key)?;
                overlay_integer_range(key, next, 0, 300)?;
                policy.invalidation_grace_seconds = next;
                fields.insert(key.clone(), json!(next));
            }
            "ranking" => {
                let ranking = merge_forecast_ranking(value)?;
                policy.ranking_expected_value = ranking.0;
                policy.ranking_directional_edge = ranking.1;
                policy.ranking_return_on_risk = ranking.2;
                policy.ranking_liquidity = ranking.3;
                fields.insert(
                    key.clone(),
                    json!({
                        "expectedValue": ranking.0,
                        "directionalEdge": ranking.1,
                        "returnOnRisk": ranking.2,
                        "liquidity": ranking.3,
                    }),
                );
            }
            _ => bail!("unsupported forecastTrade overlay field {key}"),
        }
    }
    if policy.hold_floor_seconds > policy.hold_ceiling_seconds {
        bail!("holdFloorSeconds must be at most holdCeilingSeconds");
    }
    if policy.profit_target_return_on_risk <= policy.stop_loss_return_on_risk.abs() {
        bail!("profitTargetReturnOnRisk must be greater than the absolute stop");
    }
    Ok((policy, Value::Object(fields)))
}

fn merge_forecast_ranking(value: &Value) -> Result<(f64, f64, f64, f64)> {
    let ranking = value
        .as_object()
        .context("forecastTrade ranking must be an object")?;
    let expected_value = overlay_finite(
        ranking
            .get("expectedValue")
            .context("ranking.expectedValue is required")?,
        "ranking.expectedValue",
    )?;
    let directional_edge = overlay_finite(
        ranking
            .get("directionalEdge")
            .context("ranking.directionalEdge is required")?,
        "ranking.directionalEdge",
    )?;
    let return_on_risk = overlay_finite(
        ranking
            .get("returnOnRisk")
            .context("ranking.returnOnRisk is required")?,
        "ranking.returnOnRisk",
    )?;
    let liquidity = overlay_finite(
        ranking
            .get("liquidity")
            .context("ranking.liquidity is required")?,
        "ranking.liquidity",
    )?;
    overlay_range("ranking.expectedValue", expected_value, 0.0, 1.0)?;
    overlay_range("ranking.directionalEdge", directional_edge, 0.0, 1.0)?;
    overlay_range("ranking.returnOnRisk", return_on_risk, 0.0, 1.0)?;
    overlay_range("ranking.liquidity", liquidity, 0.0, 1.0)?;
    let sum = expected_value + directional_edge + return_on_risk + liquidity;
    if (sum - 1.0).abs() > 1e-9 {
        bail!("forecastTrade ranking weights must sum to 1.0");
    }
    if ranking.keys().any(|key| {
        !matches!(
            key.as_str(),
            "expectedValue" | "directionalEdge" | "returnOnRisk" | "liquidity"
        )
    }) {
        bail!("forecastTrade ranking has an unsupported field");
    }
    Ok((expected_value, directional_edge, return_on_risk, liquidity))
}

fn overlay_finite(value: &Value, field: &str) -> Result<f64> {
    let next = value
        .as_f64()
        .context(format!("{field} must be a finite number"))?;
    if !next.is_finite() {
        bail!("{field} must be a finite number");
    }
    Ok(next)
}

#[allow(clippy::cast_possible_truncation)]
fn overlay_integer(value: &Value, field: &str) -> Result<i64> {
    if let Some(next) = value.as_i64() {
        return Ok(next);
    }
    let next = overlay_finite(value, field)?;
    if (next - next.round()).abs() > 1e-9 {
        bail!("{field} must be an integer");
    }
    Ok(next.round() as i64)
}

fn overlay_range(field: &str, value: f64, minimum: f64, maximum: f64) -> Result<()> {
    if value < minimum || value > maximum {
        bail!("{field} must be between {minimum} and {maximum}");
    }
    Ok(())
}

fn overlay_integer_range(field: &str, value: i64, minimum: i64, maximum: i64) -> Result<()> {
    if value < minimum || value > maximum {
        bail!("{field} must be between {minimum} and {maximum}");
    }
    Ok(())
}

fn normalize_scores(value: f64, population: &[f64]) -> f64 {
    let min = population.iter().copied().fold(f64::INFINITY, f64::min);
    let max = population.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    if !min.is_finite() || !max.is_finite() || (max - min).abs() < f64::EPSILON {
        0.5
    } else {
        ((value - min) / (max - min)).clamp(0.0, 1.0)
    }
}

fn forecast_cone(projection: &ReplayUiProjection) -> (Option<f64>, Option<f64>, Option<f64>) {
    let Some(point) = projection.forecast.last() else {
        return (None, None, None);
    };
    (
        point.get("p10").and_then(Value::as_f64),
        point.get("p50").and_then(Value::as_f64),
        point.get("p90").and_then(Value::as_f64),
    )
}

fn attach_structure_advice(projection: &mut ReplayUiProjection) -> Result<()> {
    let Some(forecast) = projection
        .tastycast
        .as_ref()
        .and_then(|value| serde_json::from_value::<TastyCastForecast>(value.clone()).ok())
    else {
        return Ok(());
    };
    let Some(acceptance) = projection
        .forecast_acceptance
        .as_ref()
        .and_then(|value| serde_json::from_value::<ForecastAcceptance>(value.clone()).ok())
    else {
        return Ok(());
    };
    let run = detect_run(&forecast, &acceptance);
    let advice = advise_structure_v3(
        &forecast,
        &acceptance,
        &run,
        v4_structure_notes(projection.v4_forecast_center.as_ref()),
    );
    projection.structure_advice = Some(serde_json::to_value(advice)?);
    Ok(())
}

fn attach_run_state(projection: &mut ReplayUiProjection) -> Result<()> {
    let Some(forecast) = projection
        .tastycast
        .as_ref()
        .and_then(|value| serde_json::from_value::<TastyCastForecast>(value.clone()).ok())
    else {
        return Ok(());
    };
    let Some(acceptance) = projection
        .forecast_acceptance
        .as_ref()
        .and_then(|value| serde_json::from_value::<ForecastAcceptance>(value.clone()).ok())
    else {
        return Ok(());
    };
    let run = detect_run(&forecast, &acceptance);
    projection.run_state = Some(serde_json::to_value(run)?);
    Ok(())
}

fn projection_run_direction(projection: &ReplayUiProjection) -> RunDirection {
    projection
        .run_state
        .as_ref()
        .and_then(|value| serde_json::from_value::<RunState>(value.clone()).ok())
        .map_or(RunDirection::None, |run| run.state)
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
    if !matches!(
        archive.schema_version,
        1 | 2 | RESEARCH_TRADE_ARCHIVE_SCHEMA_VERSION
    ) {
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

fn seed_daily_sim_caps(
    simulation: &mut LiveSimulationRuntime,
    trades: &BTreeMap<String, ResearchTradeProjection>,
    trading_date: NaiveDate,
) {
    let today = trading_date.to_string();
    let todays = trades
        .values()
        .filter(|trade| trade.trading_date == today && trade.status == "CLOSED")
        .collect::<Vec<_>>();
    simulation.closed_pnls = todays.iter().filter_map(|trade| trade.pnl_micros).collect();
    let count = u64::try_from(todays.len()).unwrap_or(0);
    simulation.selected_orders = count;
    simulation.filled_orders = count;
}

fn load_daily_sim_state(path: &Path, trading_date: NaiveDate) -> Result<Option<DailySimState>> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let state = serde_json::from_slice::<DailySimState>(&bytes)
        .with_context(|| format!("invalid daily SIM state {}", path.display()))?;
    if state.schema_version != 1
        || state.selected_orders > 10_000
        || state.filled_orders > state.selected_orders
        || state.closed_pnls.len() > usize::try_from(state.selected_orders).unwrap_or(usize::MAX)
        || state
            .closed_pnls
            .iter()
            .any(|pnl| pnl.unsigned_abs() > MAX_EXACT_MONEY_MICROS)
    {
        bail!("daily SIM state {} violates bounds", path.display())
    }
    if state.trading_date != trading_date {
        return Ok(None);
    }
    Ok(Some(state))
}

fn load_teacher_state(path: &Path) -> SimTeacherState {
    let Ok(bytes) = fs::read(path) else {
        return SimTeacherState::default();
    };
    let mut state = serde_json::from_slice::<SimTeacherState>(&bytes).unwrap_or_default();
    state
        .lessons
        .retain(|lesson| teacher_lesson_kind_supported(&lesson.kind));
    state
}

fn teacher_control_view(teacher: &SimTeacherState, now: DateTime<Utc>) -> Value {
    let active = teacher
        .lessons
        .iter()
        .filter(|lesson| teacher_lesson_live(lesson, now))
        .collect::<Vec<_>>();
    let last = teacher.lessons.iter().max_by_key(|lesson| lesson.issued_at);
    json!({
        "version": teacher.version,
        "activeLessons": active.iter().map(|lesson| json!({
            "lessonId": lesson.lesson_id,
            "issuedAt": lesson.issued_at,
            "issuer": lesson.issuer,
            "reason": lesson.reason,
            "kind": lesson.kind,
            "symbol": lesson.symbol,
            "structure": lesson.structure,
            "preferCredit": lesson.prefer_credit,
            "minTargetEdge": lesson.min_target_edge,
            "seekWeight": lesson.seek_weight,
            "note": lesson.note,
            "until": lesson.until,
        })).collect::<Vec<_>>(),
        "lastLessonAt": last.map(|lesson| lesson.issued_at),
        "lastIssuer": last.map(|lesson| lesson.issuer.clone()),
    })
}

fn parse_teacher_lesson(
    payload: &Value,
    command: &OperatorCommand,
    processed_at: DateTime<Utc>,
) -> Result<SimTeacherLesson> {
    let object = payload
        .as_object()
        .context("teacher lesson payload must be an object")?;
    let kind = object
        .get("kind")
        .and_then(Value::as_str)
        .context("teacher lesson kind is required")?;
    let issuer = object
        .get("issuer")
        .and_then(Value::as_str)
        .unwrap_or("OPERATOR");
    if issuer != "AGENT" && issuer != "OPERATOR" {
        bail!("teacher issuer must be AGENT or OPERATOR");
    }
    let until = object
        .get("until")
        .map(|value| {
            value
                .as_str()
                .context("until must be an RFC3339 timestamp")
                .and_then(|text| {
                    DateTime::parse_from_rfc3339(text)
                        .map(|stamp| stamp.with_timezone(&Utc))
                        .context("until is not RFC3339")
                })
        })
        .transpose()?;
    let mut lesson = SimTeacherLesson {
        lesson_id: command.command_id.clone(),
        issued_at: processed_at,
        issuer: issuer.to_owned(),
        reason: command.reason.clone(),
        active: true,
        kind: kind.to_owned(),
        symbol: object
            .get("symbol")
            .and_then(Value::as_str)
            .map(|symbol| symbol.trim().to_ascii_uppercase())
            .filter(|symbol| !symbol.is_empty()),
        structure: object
            .get("structure")
            .and_then(Value::as_str)
            .map(str::to_owned),
        prefer_credit: object.get("preferCredit").and_then(Value::as_bool),
        min_target_edge: object.get("minTargetEdge").and_then(Value::as_f64),
        seek_weight: object.get("seekWeight").and_then(Value::as_f64),
        note: object
            .get("note")
            .and_then(Value::as_str)
            .map(str::to_owned),
        until,
    };
    match kind {
        "AVOID_SYMBOL" => {
            lesson
                .symbol
                .as_ref()
                .context("AVOID_SYMBOL requires a symbol")?;
        }
        "AVOID_STRUCTURE" | "PREFER_STRUCTURE" | "SEEK_STRUCTURE" => {
            let structure = lesson
                .structure
                .as_deref()
                .with_context(|| format!("{kind} requires a structure"))?;
            if !teacher_structure_supported(structure) {
                bail!("unsupported teacher structure {structure}");
            }
            if kind == "SEEK_STRUCTURE" {
                let weight = lesson.seek_weight.unwrap_or(0.5);
                if !(0.1..=1.0).contains(&weight) {
                    bail!("seekWeight must be between 0.1 and 1.0");
                }
                lesson.seek_weight = Some(weight);
            }
        }
        "SEEK_SYMBOL" => {
            lesson
                .symbol
                .as_ref()
                .context("SEEK_SYMBOL requires a symbol")?;
            let weight = lesson.seek_weight.unwrap_or(0.3);
            if !(0.1..=1.0).contains(&weight) {
                bail!("seekWeight must be between 0.1 and 1.0");
            }
            lesson.seek_weight = Some(weight);
        }
        "PREFER_CREDIT" => {
            if lesson.prefer_credit != Some(true) {
                bail!("PREFER_CREDIT requires preferCredit=true");
            }
        }
        "MIN_TARGET_EDGE" => {
            let edge = lesson
                .min_target_edge
                .context("MIN_TARGET_EDGE requires minTargetEdge")?;
            if !(0.05..=0.30).contains(&edge) {
                bail!("minTargetEdge must be between 0.05 and 0.30");
            }
        }
        "NOTE" => {
            let note = lesson.note.as_deref().context("NOTE requires a note")?;
            if note.is_empty() || note.len() > 500 {
                bail!("NOTE text must be 1–500 characters");
            }
        }
        _ => bail!("unsupported teacher lesson kind {kind}"),
    }
    Ok(lesson)
}

fn teacher_lesson_kind_supported(kind: &str) -> bool {
    matches!(
        kind,
        "AVOID_SYMBOL"
            | "AVOID_STRUCTURE"
            | "SEEK_SYMBOL"
            | "PREFER_CREDIT"
            | "MIN_TARGET_EDGE"
            | "NOTE"
    )
}

fn teacher_structure_supported(structure: &str) -> bool {
    SpreadKind::from_label(structure).is_some()
        || STRATEGY_PLAYBOOK
            .template(structure)
            .is_some_and(|template| template.sim_eligible && template.built)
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

fn open_heart_jsonl(path: Option<&Path>) -> Result<Option<BufWriter<fs::File>>> {
    let Some(path) = path else {
        return Ok(None);
    };
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .with_context(|| format!("could not open heart JSONL {}", path.display()))?;
    Ok(Some(BufWriter::new(file)))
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

fn load_wave_activation(path: Option<&Path>) -> Result<Option<WaveActivation>> {
    let Some(path) = path else {
        return Ok(None);
    };
    let metadata = fs::metadata(path)
        .with_context(|| format!("Wave activation {} is unavailable", path.display()))?;
    if !metadata.is_file() || metadata.len() > 1024 * 1024 {
        bail!("Wave activation must be a bounded regular file")
    }
    let activation: WaveActivation = serde_json::from_slice(&fs::read(path)?)?;
    validate_wave_activation(&activation)?;
    if activation.activated_at > Utc::now() + ChronoDuration::seconds(1) {
        bail!("Wave activation is future-dated")
    }
    Ok(Some(activation))
}

fn load_fast_wave_activation(path: Option<&Path>) -> Result<Option<FastWaveActivation>> {
    let Some(path) = path else {
        return Ok(None);
    };
    let metadata = fs::metadata(path)
        .with_context(|| format!("fast Wave activation {} is unavailable", path.display()))?;
    if !metadata.is_file() || metadata.len() > 1024 * 1024 {
        bail!("fast Wave activation must be a bounded regular file")
    }
    let activation: FastWaveActivation = serde_json::from_slice(&fs::read(path)?)?;
    validate_fast_wave_activation(&activation)?;
    if activation.activated_at > Utc::now() + ChronoDuration::seconds(1) {
        bail!("fast Wave activation is future-dated")
    }
    if activation.hot_trigger_version != HOT_TRIGGER_VERSION
        || activation.magazine_policy_version != MAGAZINE_POLICY_VERSION
        || activation.fire_policy_version != FIRE_POLICY_VERSION
    {
        bail!(
            "fast Wave activation is not bound to the hot-trigger, magazine, and fire-policy versions"
        )
    }
    Ok(Some(activation))
}

fn load_trade_learner_activation(path: Option<&Path>) -> Result<Option<TradeLearnerActivation>> {
    let Some(path) = path else {
        return Ok(None);
    };
    let metadata = fs::metadata(path)
        .with_context(|| format!("trade-learner activation {} is unavailable", path.display()))?;
    if !metadata.is_file() || metadata.len() > 1024 * 1024 {
        bail!("trade-learner activation must be a bounded regular file")
    }
    let activation: TradeLearnerActivation = serde_json::from_slice(&fs::read(path)?)?;
    validate_trade_learner_activation(&activation)?;
    if activation.activated_at > Utc::now() + ChronoDuration::seconds(1) {
        bail!("trade-learner activation is future-dated")
    }
    if activation.effective_trading_date > Utc::now().date_naive() {
        return Ok(None);
    }
    Ok(Some(activation))
}

fn load_trade_learner_shadow(
    path: Option<&Path>,
    trading_date: NaiveDate,
) -> Result<Option<TradeMultiLearnerArtifact>> {
    let Some(path) = path else {
        return Ok(None);
    };
    let metadata = fs::metadata(path)
        .with_context(|| format!("trade-learner shadow {} is unavailable", path.display()))?;
    if !metadata.is_file() || metadata.len() > 16 * 1024 * 1024 {
        bail!("trade-learner shadow must be a bounded regular file")
    }
    let artifact: TradeMultiLearnerArtifact = serde_json::from_slice(&fs::read(path)?)
        .with_context(|| format!("invalid trade-learner shadow {}", path.display()))?;
    if artifact.schema_version != TRADE_MULTI_LEARNER_SCHEMA_VERSION
        || artifact.learner_version != TRADE_MULTI_LEARNER_VERSION
        || artifact.authority != TRADE_MULTI_LEARNER_AUTHORITY
        || artifact.trained_through >= trading_date
        || artifact.generated_at > Utc::now() + ChronoDuration::seconds(1)
    {
        bail!("trade-learner shadow is not valid prior-day research evidence")
    }
    Ok(Some(artifact))
}

fn qualified_wave_candidate(
    projection: &ReplayUiProjection,
    activation: Option<&WaveActivation>,
) -> Result<Option<(String, f64)>> {
    let Some(activation) = activation else {
        return Ok(None);
    };
    let Some(value) = projection.wave_trader.as_ref() else {
        return Ok(None);
    };
    let evaluation: WaveEvaluation = serde_json::from_value(value.clone())?;
    validate_wave_evaluation_activation(&evaluation, activation)?;
    if evaluation.attack.disposition != WaveAttackDisposition::SimEligible {
        return Ok(None);
    }
    let candidate = evaluation
        .attack
        .candidate
        .as_ref()
        .context("SIM-eligible Wave decision has no candidate")?;
    let probability_up = match evaluation.wave.direction {
        WaveDirection::Up => 1.0,
        WaveDirection::Down => 0.0,
        WaveDirection::None => bail!("SIM-eligible Wave decision has no direction"),
    };
    if candidate.contract.contract_key.trim().is_empty() {
        bail!("SIM-eligible Wave decision has no candidate key")
    }
    Ok(Some((
        candidate.contract.contract_key.clone(),
        probability_up,
    )))
}

fn validate_wave_evaluation_activation(
    evaluation: &WaveEvaluation,
    activation: &WaveActivation,
) -> Result<()> {
    if evaluation.wave.config_hash != activation.configuration_hash
        || evaluation.action.scoring_version != activation.action_policy_version
        || evaluation.wave.detector_version != activation.wave_detector_version
        || evaluation
            .forecast
            .as_ref()
            .is_some_and(|forecast| forecast.forecast_version != activation.forecast_version)
        || evaluation
            .attack
            .candidate
            .as_ref()
            .is_some_and(|candidate| {
                candidate.selector_version != activation.option_selector_version
            })
    {
        bail!("Wave evidence does not match the governed activation")
    }
    Ok(())
}

#[cfg(test)]
#[allow(
    clippy::cloned_ref_to_slice_refs,
    clippy::float_cmp,
    clippy::unnecessary_get_then_check
)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn forecast_sensor_fallbacks_match_the_served_forecast_contract() {
        assert_eq!(
            match_archetype_from_probability(0.70),
            MatchArchetype::StrongBullish
        );
        assert_eq!(
            match_archetype_from_probability(0.69),
            MatchArchetype::ModerateBullish
        );
        assert_eq!(
            match_archetype_from_probability(0.31),
            MatchArchetype::ModerateBearish
        );
        assert_eq!(
            match_archetype_from_probability(0.30),
            MatchArchetype::StrongBearish
        );
        assert!(low_or_abstain_forecast_quality(Some(
            &json!({"quality":"LOW"})
        )));
        assert!(low_or_abstain_forecast_quality(Some(
            &json!({"quality":"ABSTAIN"})
        )));
        assert!(!low_or_abstain_forecast_quality(Some(
            &json!({"quality":"MEDIUM"})
        )));
    }

    #[test]
    fn stale_warm_compatibility_is_removed_from_the_current_forecast() {
        let mut projection = serde_json::from_slice::<ReplayUiProjection>(include_bytes!(
            "../../../../ui/public/replay-view.json"
        ))
        .unwrap();
        projection.prediction_id = Some("current-forecast".to_owned());
        projection.forecast_compatibility = Some(json!({
            "evidence": [{"forecastId":"stale-forecast"}]
        }));
        projection.strategy_opportunities = vec![json!({
            "candidateId":"candidate-1",
            "forecastCompatibility":{"forecastId":"stale-forecast"}
        })];

        drop_mismatched_forecast_compatibility(&mut projection);

        assert!(projection.forecast_compatibility.is_none());
        assert!(
            projection.strategy_opportunities[0]
                .get("forecastCompatibility")
                .is_none()
        );
    }

    #[test]
    fn current_warm_compatibility_is_preserved() {
        let mut projection = serde_json::from_slice::<ReplayUiProjection>(include_bytes!(
            "../../../../ui/public/replay-view.json"
        ))
        .unwrap();
        projection.prediction_id = Some("current-forecast".to_owned());
        projection.forecast_compatibility = Some(json!({
            "evidence": [{"forecastId":"current-forecast"}]
        }));
        projection.strategy_opportunities = vec![json!({
            "candidateId":"candidate-1",
            "forecastCompatibility":{"forecastId":"current-forecast"}
        })];

        drop_mismatched_forecast_compatibility(&mut projection);

        assert!(projection.forecast_compatibility.is_some());
        assert!(
            projection.strategy_opportunities[0]
                .get("forecastCompatibility")
                .is_some()
        );
    }

    #[test]
    fn stale_warm_option_projection_is_not_attached_to_a_new_forecast() {
        let mut projection = serde_json::from_slice::<ReplayUiProjection>(include_bytes!(
            "../../../../ui/public/replay-view.json"
        ))
        .unwrap();
        projection.prediction_id = Some("current-forecast".to_owned());
        projection.spreads.clear();
        projection.strategy_opportunities.clear();
        let mut stale = projection.clone();
        stale.prediction_id = Some("stale-forecast".to_owned());
        stale.spreads = vec![json!({"candidateId":"stale-spread"})];
        stale.strategy_opportunities = vec![json!({"opportunityId":"stale-opportunity"})];
        let warmed = FastWarmProjection {
            projection: stale,
            timings: OptionPassTimings::default(),
        };

        apply_warm_option_projection(&mut projection, &warmed);

        assert!(projection.spreads.is_empty());
        assert!(projection.strategy_opportunities.is_empty());
    }

    #[test]
    fn decision_trace_primary_blocker_is_deterministic_and_specific() {
        let blockers = vec![
            decision_blocker(
                "NON_POSITIVE_EXPECTED_PNL",
                DecisionTraceLane::Warm,
                DecisionTraceStage::Armed,
                Vec::new(),
                Some("candidate".to_owned()),
                "consider-v1",
            ),
            decision_blocker(
                "QUOTE_STALE",
                DecisionTraceLane::Warm,
                DecisionTraceStage::Armed,
                vec![DecisionTraceFact::numeric(
                    "quoteAge", 2_500.0, 2_000.0, "ms",
                )],
                Some("candidate".to_owned()),
                "magazine-v1",
            ),
            decision_blocker(
                "SOURCE_STALE",
                DecisionTraceLane::System,
                DecisionTraceStage::SourceHealth,
                Vec::new(),
                Some("session".to_owned()),
                "source-v1",
            ),
        ];
        let primary = primary_blocker(&blockers).unwrap();
        assert_eq!(primary.code, "SOURCE_STALE");
        assert_eq!(primary.class, DecisionBlockerClass::System);
        assert_eq!(
            primary.retry_condition.as_deref(),
            Some("WAIT_FOR_LIVE_SOURCE")
        );

        let without_system = primary_blocker(&blockers[..2]).unwrap();
        assert_eq!(without_system.code, "QUOTE_STALE");
        assert_eq!(without_system.class, DecisionBlockerClass::Data);
        assert!(
            blockers
                .iter()
                .any(|item| item.code == "NON_POSITIVE_EXPECTED_PNL")
        );
    }

    #[test]
    fn decision_trace_audit_signature_ignores_publication_clock() {
        let start = Utc.with_ymd_and_hms(2026, 9, 24, 15, 0, 0).unwrap();
        let mut first = DecisionTraceView::empty("SPY", start);
        first.disposition = "ARMED".to_owned();
        first.next_condition = "WAIT_FOR_PERSISTENT_IGNITION".to_owned();
        let mut later = first.clone();
        later.observed_at = start + ChronoDuration::seconds(5);
        assert_eq!(
            decision_trace_signature(&first).unwrap(),
            decision_trace_signature(&later).unwrap()
        );
        later.disposition = "TRIGGERED".to_owned();
        assert_ne!(
            decision_trace_signature(&first).unwrap(),
            decision_trace_signature(&later).unwrap()
        );
    }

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
    fn hot_feature_tape_uses_price_volume_option_flow_and_iv() {
        let start = Utc::now();
        let mut prices = BTreeMap::new();
        let mut flows = VecDeque::new();
        let mut last = None;
        for tick in 0_u32..8 {
            let at = start + ChronoDuration::milliseconds(i64::from(tick) * 250);
            let surge = if tick == 7 { 20.0 } else { 1.0 };
            flows.push_back(FastFlowBucket {
                bucket: at.timestamp_millis().div_euclid(250),
                underlying_volume: surge,
                option_volume: surge,
                option_trades: if tick == 7 { 20 } else { 1 },
                delta_flow: surge * 0.6,
                iv_sum: 0.2 + f64::from(tick) * 0.02,
                iv_count: 1,
            });
            last = hot_feature_sample(
                "SPY",
                at,
                500.0 + f64::from(tick).powi(2) * 0.02,
                SnapshotId::derived(&format!("hot-test-{tick}")),
                &mut prices,
                Some(&flows),
            );
        }
        let sample = last.expect("a causal pre-breakout range must produce hot features");
        assert!(sample.price_acceleration_z > 0.0);
        assert!(sample.breakout_distance_bps > 0.0);
        assert!(sample.breakout_strength > 0.0);
        assert!(sample.underlying_volume_velocity_z > 0.0);
        assert!(sample.option_volume_velocity_z > 0.0);
        assert!(sample.delta_flow_imbalance > 0.0);
        assert!(sample.iv_acceleration_z.is_some());
    }

    #[test]
    fn hot_features_drive_action_hunter_attack_focus() {
        let observed_at = Utc::now();
        let sample = HotFeatureSample {
            source_snapshot_id: SnapshotId::derived("action-hot-source"),
            symbol: "AMD".to_owned(),
            observed_at,
            price_velocity_z: 4.0,
            price_acceleration_z: 4.0,
            breakout_distance_bps: 8.0,
            breakout_strength: 4.0,
            underlying_volume_velocity_z: 4.0,
            option_volume_velocity_z: 4.0,
            delta_flow_imbalance: 1.0,
            iv_acceleration_z: Some(4.0),
        };
        let snapshot = action_snapshot_from_hot(&sample, &ConfigHash("config".to_owned()), None);
        let score = score_action(&snapshot, &ActionHunterPolicy::default()).unwrap();
        assert_eq!(score.state, tasty6_wave::ActionState::Surging);
        let focus = allocate_focus(&[score], &BTreeSet::new(), &FocusPolicy::default());
        assert_eq!(focus.watch, vec!["AMD"]);
        assert_eq!(focus.hot, vec!["AMD"]);
        assert_eq!(focus.attack, vec!["AMD"]);
    }

    #[test]
    fn live_option_summaries_feed_warm_oi_terrain() {
        let observed_at = Utc::now();
        let mut surfaces = LiveOptionSurfaces::default();
        for (symbol, right, open_interest, gamma) in [
            (".SPY260925C500", OptionRight::Call, 800.0, 0.02),
            (".SPY260925P500", OptionRight::Put, 600.0, 0.03),
        ] {
            surfaces
                .selected_by_underlying
                .entry("SPY".to_owned())
                .or_default()
                .insert(
                    symbol.to_owned(),
                    LiveSelectedContract {
                        underlying_symbol: "SPY".to_owned(),
                        expiration: "2026-09-25".to_owned(),
                        days_to_expiration: 1,
                        right,
                        strike: 500.0,
                    },
                );
            surfaces
                .contract_underlying
                .insert(symbol.to_owned(), "SPY".to_owned());
            let mut summary = test_event(
                "MARKET_SUMMARY",
                json!({"symbol": symbol, "fields": {"openInterest": open_interest}}),
            );
            summary.decision_timestamp = observed_at;
            surfaces.apply(&summary);
            let mut greeks = test_event(
                "MARKET_GREEKS",
                json!({"symbol": symbol, "fields": {"gamma": gamma}}),
            );
            greeks.decision_timestamp = observed_at;
            surfaces.apply(&greeks);
        }

        let landscape = live_oi_landscape(
            &surfaces,
            "SPY",
            dollars_to_micros(500.0).unwrap(),
            observed_at,
        )
        .expect("complete option summaries should produce OI terrain");
        assert_eq!(landscape.call_oi_above_spot, 800);
        assert_eq!(landscape.put_oi_below_spot, 600);
        assert_eq!(
            landscape
                .nearest_call_cluster
                .as_ref()
                .map(|cluster| cluster.open_interest),
            Some(800)
        );
        assert!(landscape.gamma_weighted_oi_near_spot > 0.0);
    }

    #[test]
    fn forecast_hold_seconds_clamps_horizon_to_policy_window() {
        let policy = ForecastTradePolicy::default();
        assert_eq!(
            forecast_hold_seconds(0, &policy),
            FORECAST_HOLD_FLOOR_SECONDS
        );
        assert_eq!(forecast_hold_seconds(300, &policy), 300);
        assert_eq!(
            forecast_hold_seconds(1_800, &policy),
            FORECAST_HOLD_CEILING_SECONDS
        );
        let mut tight = policy.clone();
        tight.hold_floor_seconds = 120;
        tight.hold_ceiling_seconds = 300;
        assert_eq!(forecast_hold_seconds(60, &tight), 120);
        assert_eq!(forecast_hold_seconds(900, &tight), 300);
    }

    #[test]
    fn credit_stop_never_crosses_the_absolute_position_stop() {
        let mut candidate = spread_candidate_for_entry_gate();
        candidate.kind = SpreadKind::BullPutCredit;
        candidate.price_effect = PriceEffect::Credit;
        candidate.entry_price_micros = 2_000_000;
        candidate.max_profit_micros = 2_000_000;
        candidate.max_loss_micros = 5_000_000;
        let policy = position_policy_for_candidate(
            &ForecastTradePolicy::default(),
            &candidate,
            Utc::now(),
            300,
        );

        assert!(
            policy.stop_loss_return_on_risk.unwrap()
                > policy.absolute_stop_loss_return_on_risk.unwrap()
        );
        assert_eq!(
            policy.stop_loss_return_on_risk,
            Some(FORECAST_STOP_LOSS_RETURN_ON_RISK)
        );
    }

    #[test]
    fn sim_execution_overlay_tightens_gates_and_rejects_loosened_caps() {
        let compiled = SimExecutionPolicy::default();
        let mut legacy = serde_json::to_value(&compiled).unwrap();
        let legacy_object = legacy.as_object_mut().unwrap();
        legacy_object.remove("minimum_entry_stop_headroom_return_on_risk");
        legacy_object.insert(
            "minimum_liquidation_buffer_return_on_risk".to_owned(),
            json!(-0.15),
        );
        let migrated: SimExecutionPolicy = serde_json::from_value(legacy).unwrap();
        assert_eq!(
            migrated.minimum_entry_stop_headroom_return_on_risk,
            default_entry_stop_headroom_return_on_risk()
        );
        let (policy, fields) = merge_sim_execution_overlay(
            &compiled,
            &json!({
                "minimumLiquidityScore": 60.0,
                "maximumOpenPositions": 3,
                "maximumDailySelectedOrders": 12,
            }),
        )
        .unwrap();
        assert_eq!(policy.minimum_liquidity_score, 60.0);
        assert_eq!(policy.maximum_open_positions, 3);
        assert_eq!(policy.maximum_daily_selected_orders, 12);
        assert_eq!(
            policy.maximum_candidate_loss_micros,
            compiled.maximum_candidate_loss_micros
        );
        assert_eq!(fields["minimumLiquidityScore"], 60.0);

        let (eased, eased_fields) = merge_sim_execution_overlay(
            &compiled,
            &json!({
                "minimumReturnOnRisk": -0.50,
                "minimumExpectedPnl": -100.0,
            }),
        )
        .unwrap();
        assert_eq!(eased.minimum_return_on_risk, -0.50);
        assert_eq!(eased.minimum_expected_pnl_micros, -100_000_000.0);
        assert_eq!(eased_fields["minimumReturnOnRisk"], -0.50);

        assert!(
            merge_sim_execution_overlay(&compiled, &json!({ "minimumReturnOnRisk": -0.51 }))
                .is_err()
        );

        assert!(
            merge_sim_execution_overlay(
                &compiled,
                &json!({ "maximumOpenPositions": compiled.maximum_open_positions + 1 })
            )
            .is_err()
        );
        assert!(
            merge_sim_execution_overlay(&compiled, &json!({ "maximumCandidateLoss": 600.0 }))
                .is_err()
        );
        assert!(merge_sim_execution_overlay(&compiled, &json!({ "unknownKnob": 1 })).is_err());
        assert!(merge_sim_execution_overlay(&compiled, &json!({})).is_err());

        let trade = ForecastTradePolicy::default();
        let (execution, overlaid, fields) = merge_session_overlay(
            &compiled,
            &trade,
            &json!({
                "maximumOpenPositions": 3,
                "forecastTrade": {
                    "invalidationMarks": 1,
                    "holdFloorSeconds": 120,
                    "holdCeilingSeconds": 300,
                    "profitTargetReturnOnRisk": 0.25,
                    "stopLossReturnOnRisk": -0.15,
                    "ranking": {
                        "expectedValue": 0.40,
                        "directionalEdge": 0.30,
                        "returnOnRisk": 0.20,
                        "liquidity": 0.10
                    }
                }
            }),
        )
        .unwrap();
        assert_eq!(execution.maximum_open_positions, 3);
        assert_eq!(overlaid.invalidation_marks, 1);
        assert_eq!(overlaid.hold_floor_seconds, 120);
        assert_eq!(overlaid.ranking_expected_value, 0.40);
        assert!(
            (overlaid.stop_loss_return_on_risk
                + execution.minimum_entry_stop_headroom_return_on_risk
                + 0.10)
                .abs()
                < f64::EPSILON
        );
        assert!(fields.get("forecastTrade").is_some());
        assert!(
            merge_session_overlay(
                &compiled,
                &trade,
                &json!({
                    "minimumEntryStopHeadroomReturnOnRisk": 0.20,
                    "forecastTrade": {"stopLossReturnOnRisk": -0.15}
                })
            )
            .is_err()
        );
        assert!(
            merge_session_overlay(
                &compiled,
                &trade,
                &json!({ "forecastTrade": { "ranking": {
                    "expectedValue": 0.50,
                    "directionalEdge": 0.30,
                    "returnOnRisk": 0.20,
                    "liquidity": 0.10
                }}})
            )
            .is_err()
        );
        assert!(
            merge_session_overlay(
                &compiled,
                &trade,
                &json!({ "forecastTrade": {
                    "profitTargetReturnOnRisk": 0.15,
                    "stopLossReturnOnRisk": -0.20
                }})
            )
            .is_err()
        );
        assert!(
            merge_session_overlay(
                &compiled,
                &trade,
                &json!({ "forecastTrade": {
                    "holdFloorSeconds": 300,
                    "holdCeilingSeconds": 240
                }})
            )
            .is_err()
        );
        let (_, with_grace, _) = merge_session_overlay(
            &compiled,
            &trade,
            &json!({ "forecastTrade": { "invalidationGraceSeconds": 180 } }),
        )
        .unwrap();
        assert_eq!(with_grace.invalidation_grace_seconds, 180);
        assert!(
            merge_session_overlay(
                &compiled,
                &trade,
                &json!({ "forecastTrade": { "invalidationGraceSeconds": 400 } })
            )
            .is_err()
        );
    }

    #[test]
    fn control_plane_publishes_runtime_execution_and_forecast_trade_knobs() {
        let policy = SimExecutionPolicy::default();
        let trade_policy = ForecastTradePolicy::default();
        let execution = sim_execution_control_view(&policy, trade_policy.stop_loss_return_on_risk);
        assert_eq!(execution["minimumEntryStopHeadroomReturnOnRisk"], 0.05);
        assert!(
            (execution["effectiveMinimumEntryLiquidationReturnOnRisk"]
                .as_f64()
                .unwrap()
                + 0.15)
                .abs()
                < f64::EPSILON
        );
        assert_eq!(
            execution["maximumDailySelectedOrders"],
            SIM_MAXIMUM_DAILY_SELECTED_ORDERS
        );
        let trade = forecast_trade_control_view(&trade_policy);
        assert_eq!(trade["version"], FORECAST_TRADE_POLICY_VERSION);
        assert_eq!(trade["holdFloorSeconds"], FORECAST_HOLD_FLOOR_SECONDS);
        assert_eq!(trade["holdCeilingSeconds"], FORECAST_HOLD_CEILING_SECONDS);
        assert_eq!(trade["invalidationMarks"], FORECAST_INVALIDATION_MARKS);
        assert_eq!(
            trade["invalidationGraceSeconds"],
            FORECAST_INVALIDATION_GRACE_SECONDS
        );
        assert_eq!(
            trade["ranking"]["directionalEdge"],
            RANKING_WEIGHT_DIRECTIONAL_EDGE
        );
        assert_eq!(
            trade["ranking"]["expectedValue"],
            RANKING_WEIGHT_EXPECTED_VALUE
        );
        assert_eq!(
            trade["profitTargetReturnOnRisk"],
            FORECAST_PROFIT_TARGET_RETURN_ON_RISK
        );
        assert_eq!(
            trade["stopLossReturnOnRisk"],
            FORECAST_STOP_LOSS_RETURN_ON_RISK
        );
    }

    #[test]
    fn spread_cycle_score_ranks_higher_expectancy_ahead_of_weaker_peer() {
        let stronger = spread_evaluation_for_test(
            spread_candidate_for_entry_gate(),
            80_000_000.0,
            0.40,
            0.20,
            0.18,
        );
        let mut weaker_candidate = spread_candidate_for_entry_gate();
        weaker_candidate.liquidity_score = 45.0;
        let weaker = spread_evaluation_for_test(weaker_candidate, 10_000_000.0, 0.30, 0.20, 0.06);
        let eligible = vec![&stronger, &weaker];
        let policy = ForecastTradePolicy::default();
        assert!(
            spread_cycle_score(&policy, &eligible, &stronger)
                > spread_cycle_score(&policy, &eligible, &weaker)
        );
    }

    #[test]
    fn consider_rejects_unaccepted_forecast_and_family_mismatch() {
        let mut runtime = LiveSimulationRuntime::new(SimExecutionPolicy::default()).unwrap();
        let evaluation = spread_evaluation_for_test(
            spread_candidate_for_entry_gate(),
            80_000_000.0,
            0.40,
            0.20,
            0.18,
        );
        runtime
            .consider(
                "AMD",
                Some(0.62),
                &[evaluation.clone()],
                false,
                &[],
                300,
                RunDirection::None,
            )
            .unwrap();
        assert_eq!(
            runtime.selection_rejections.get("FORECAST_NOT_ACCEPTED"),
            Some(&1)
        );
        assert!(runtime.orders.is_empty());

        runtime
            .consider(
                "AMD",
                Some(0.62),
                &[evaluation.clone()],
                true,
                &[],
                300,
                RunDirection::None,
            )
            .unwrap();
        assert_eq!(
            runtime.selection_rejections.get("MARKET_TIME_UNAVAILABLE"),
            Some(&1)
        );

        runtime.last_market_at = Some(Utc.with_ymd_and_hms(2026, 9, 18, 15, 0, 0).unwrap());
        runtime
            .consider(
                "AMD",
                Some(0.62),
                &[evaluation.clone()],
                true,
                &[SpreadKind::BearPutDebit],
                300,
                RunDirection::None,
            )
            .unwrap();
        assert_eq!(
            runtime.selection_rejections.get("FORECAST_FAMILY_MISMATCH"),
            Some(&1)
        );

        let tied_target_stop = spread_evaluation_for_test(
            spread_candidate_for_entry_gate(),
            80_000_000.0,
            0.20,
            0.20,
            0.18,
        );
        let at = Utc.with_ymd_and_hms(2026, 9, 18, 15, 0, 0).unwrap();
        arm_consider_quotes(&mut runtime, &tied_target_stop.candidate, at);
        runtime
            .consider(
                "AMD",
                Some(0.62),
                &[tied_target_stop],
                true,
                &[],
                300,
                RunDirection::None,
            )
            .unwrap();
        assert!(
            runtime
                .selection_rejections
                .get("TARGET_NOT_AHEAD_OF_STOP")
                .is_none()
        );
        assert_eq!(runtime.orders.len(), 1);
    }

    #[test]
    fn consider_run_up_rejects_negative_ev() {
        let at = Utc.with_ymd_and_hms(2026, 9, 18, 15, 0, 0).unwrap();
        let mut runtime = LiveSimulationRuntime::new(SimExecutionPolicy::default()).unwrap();
        runtime.last_market_at = Some(at);
        let mut evaluation = spread_evaluation_for_test(
            spread_candidate_for_entry_gate(),
            -20_000_000.0,
            0.10,
            0.40,
            0.18,
        );
        evaluation.expected_return_on_risk = -0.10;
        arm_consider_quotes(&mut runtime, &evaluation.candidate, at);
        runtime
            .consider(
                "AMD",
                Some(0.70),
                &[evaluation],
                true,
                &[SpreadKind::BullCallDebit],
                300,
                RunDirection::RunUp,
            )
            .unwrap();
        assert!(runtime.orders.is_empty());
        assert_eq!(
            runtime
                .selection_rejections
                .get("NON_POSITIVE_EXPECTED_PNL"),
            Some(&1)
        );
    }

    #[test]
    fn forced_range_path_cannot_bypass_negative_expectancy() {
        let at = Utc.with_ymd_and_hms(2026, 9, 29, 18, 0, 0).unwrap();
        let mut runtime = LiveSimulationRuntime::new(SimExecutionPolicy::default()).unwrap();
        runtime.last_market_at = Some(at);
        runtime.forced_range_condor = true;
        let mut evaluation = spread_evaluation_for_test(
            spread_candidate_for_entry_gate(),
            -20_000_000.0,
            0.35,
            0.20,
            0.18,
        );
        evaluation.expected_return_on_risk = -0.10;
        arm_consider_quotes(&mut runtime, &evaluation.candidate, at);
        let kind = evaluation.candidate.kind;

        runtime
            .consider(
                "AMD",
                Some(0.50),
                &[evaluation],
                true,
                &[kind],
                300,
                RunDirection::None,
            )
            .unwrap();

        assert!(runtime.orders.is_empty());
        assert_eq!(
            runtime
                .selection_rejections
                .get("NON_POSITIVE_EXPECTED_PNL"),
            Some(&1)
        );
    }

    #[test]
    fn forced_range_path_cannot_enter_beyond_its_stop() {
        let at = Utc.with_ymd_and_hms(2026, 9, 29, 18, 0, 0).unwrap();
        let mut runtime = LiveSimulationRuntime::new(SimExecutionPolicy::default()).unwrap();
        runtime.last_market_at = Some(at);
        runtime.forced_range_condor = true;
        let evaluation = spread_evaluation_for_test(
            spread_candidate_for_entry_gate(),
            20_000_000.0,
            0.35,
            0.20,
            0.18,
        );
        let candidate = &evaluation.candidate;
        runtime.quotes.insert(
            candidate.long_leg().symbol.clone(),
            sim_quote_for_entry_gate(&candidate.long_leg().symbol, 1_900_000, 2_000_000, at),
        );
        runtime.quotes.insert(
            candidate.short_leg().symbol.clone(),
            sim_quote_for_entry_gate(&candidate.short_leg().symbol, 1_000_000, 1_100_000, at),
        );
        let kind = candidate.kind;

        runtime
            .consider(
                "AMD",
                Some(0.50),
                &[evaluation],
                true,
                &[kind],
                300,
                RunDirection::None,
            )
            .unwrap();

        assert!(runtime.orders.is_empty());
        assert_eq!(
            runtime
                .selection_rejections
                .get("ENTRY_STOP_HEADROOM_BELOW_LIMIT"),
            Some(&1)
        );
    }

    #[test]
    fn centered_butterfly_is_not_permanently_package_breached() {
        let center = 100_000_000;
        assert!(!range_boundary_breached(
            Some(SpreadKind::IronButterfly),
            Some(center),
            Some(center),
            center - 1
        ));
        assert!(!range_boundary_breached(
            Some(SpreadKind::IronButterfly),
            Some(center),
            Some(center),
            center + 1
        ));
    }

    #[test]
    fn iron_condor_still_invalidates_outside_its_short_range() {
        let short_put = 95_000_000;
        let short_call = 105_000_000;
        assert!(!range_boundary_breached(
            Some(SpreadKind::IronCondor),
            Some(short_put),
            Some(short_call),
            100_000_000
        ));
        assert!(range_boundary_breached(
            Some(SpreadKind::IronCondor),
            Some(short_put),
            Some(short_call),
            94_000_000
        ));
        assert!(range_boundary_breached(
            Some(SpreadKind::IronCondor),
            Some(short_put),
            Some(short_call),
            106_000_000
        ));
    }

    #[test]
    fn cached_forecast_only_vetoes_hard_breakout_opposition() {
        assert!(cached_breakout_veto_accepts(Some(0.50), WaveDirection::Up));
        assert!(cached_breakout_veto_accepts(
            Some(0.50),
            WaveDirection::Down
        ));
        assert!(!cached_breakout_veto_accepts(Some(0.20), WaveDirection::Up));
        assert!(!cached_breakout_veto_accepts(
            Some(0.80),
            WaveDirection::Down
        ));
        assert!(!cached_breakout_veto_accepts(None, WaveDirection::Up));
        assert!(!cached_breakout_veto_accepts(
            Some(0.50),
            WaveDirection::None
        ));
    }

    #[test]
    fn magazine_preflight_preserves_concrete_candidate_rejection() {
        let at = Utc.with_ymd_and_hms(2026, 9, 18, 15, 0, 0).unwrap();
        let mut runtime = LiveSimulationRuntime::new(SimExecutionPolicy::default()).unwrap();
        runtime.last_market_at = Some(at);
        let evaluation =
            spread_evaluation_for_test(spread_candidate_for_entry_gate(), -1.0, 0.40, 0.20, 0.18);
        let evidence = SimulationEvidence {
            symbol: "AMD".to_owned(),
            probability_up: Some(1.0),
            evaluations: vec![evaluation.clone()],
            fast_evaluations: vec![evaluation.clone()],
            counterfactuals: Vec::new(),
            forecast_accepted: true,
            advised_kinds: vec![SpreadKind::BullCallDebit],
            horizon_seconds: 300,
            run_state: RunDirection::None,
            forecast_observed_at: at,
            predicted_move_bps: 10.0,
            regime: "TEST".to_owned(),
        };
        let (passed, reasons) = runtime.preflight_candidate(&evidence, &evaluation).unwrap();
        assert!(!passed);
        assert_eq!(reasons, vec!["NON_POSITIVE_EXPECTED_PNL"]);
    }

    #[test]
    fn disallowed_family_diagnostics_do_not_consume_allowed_magazine_capacity() {
        let mut allowed_counts = BTreeMap::new();
        let mut diagnostics = BTreeSet::new();
        assert!(admit_fast_magazine_candidate(
            "SPY",
            SpreadKind::BullCallDebit,
            false,
            &mut allowed_counts,
            &mut diagnostics,
        ));
        assert!(!admit_fast_magazine_candidate(
            "SPY",
            SpreadKind::BullCallDebit,
            false,
            &mut allowed_counts,
            &mut diagnostics,
        ));
        for _ in 0..4 {
            assert!(admit_fast_magazine_candidate(
                "SPY",
                SpreadKind::BullPutCredit,
                true,
                &mut allowed_counts,
                &mut diagnostics,
            ));
        }
        assert!(!admit_fast_magazine_candidate(
            "SPY",
            SpreadKind::BullPutCredit,
            true,
            &mut allowed_counts,
            &mut diagnostics,
        ));
    }

    #[test]
    fn magazine_preflight_uses_range_family_without_waiving_economic_gates() {
        let at = Utc.with_ymd_and_hms(2026, 9, 18, 15, 0, 0).unwrap();
        let mut runtime = LiveSimulationRuntime::new(SimExecutionPolicy::default()).unwrap();
        runtime.last_market_at = Some(at);
        let mut evaluation = spread_evaluation_for_test(
            spread_candidate_for_entry_gate(),
            10_000_000.0,
            0.40,
            0.20,
            0.18,
        );
        evaluation.candidate.kind = SpreadKind::IronCondor;
        evaluation.candidate.price_effect = PriceEffect::Credit;
        evaluation.candidate.candidate_id = tasty6_core::CandidateId::derived("range-preflight");
        arm_credit_consider_quotes(&mut runtime, &evaluation.candidate, at);
        let evidence = SimulationEvidence {
            symbol: "AMD".to_owned(),
            probability_up: Some(0.5),
            evaluations: vec![evaluation.clone()],
            fast_evaluations: vec![evaluation.clone()],
            counterfactuals: Vec::new(),
            forecast_accepted: true,
            advised_kinds: vec![SpreadKind::IronCondor],
            horizon_seconds: 300,
            run_state: RunDirection::None,
            forecast_observed_at: at,
            predicted_move_bps: 10.0,
            regime: "TEST".to_owned(),
        };

        let (passed, reasons) = runtime.preflight_candidate(&evidence, &evaluation).unwrap();

        assert!(passed, "range preflight was rejected: {reasons:?}");
        assert_eq!(reasons, vec!["CONSIDER_GREEN"]);
    }

    #[test]
    fn vix_size_mult_halves_candidate_loss_cap() {
        let at = Utc.with_ymd_and_hms(2026, 9, 18, 15, 0, 0).unwrap();
        let mut runtime = LiveSimulationRuntime::new(SimExecutionPolicy::default()).unwrap();
        runtime.last_market_at = Some(at);
        runtime.execution_policy.maximum_candidate_loss_micros = 150_000_000;
        runtime.sensor_size_mult.insert("AMD".to_owned(), 0.5);
        let evaluation = spread_evaluation_for_test(
            spread_candidate_for_entry_gate(),
            80_000_000.0,
            0.40,
            0.20,
            0.18,
        );
        arm_consider_quotes(&mut runtime, &evaluation.candidate, at);
        runtime
            .consider(
                "AMD",
                Some(0.70),
                &[evaluation],
                true,
                &[],
                300,
                RunDirection::None,
            )
            .unwrap();
        assert_eq!(
            runtime
                .selection_rejections
                .get("CANDIDATE_MAXIMUM_LOSS_ABOVE_LIMIT"),
            Some(&1)
        );
        assert!(runtime.orders.is_empty());
    }

    #[test]
    fn consider_idle_run_with_empty_evals_records_run_not_armed() {
        let mut runtime = LiveSimulationRuntime::new(SimExecutionPolicy::default()).unwrap();
        runtime.last_market_at = Some(Utc.with_ymd_and_hms(2026, 9, 18, 15, 0, 0).unwrap());
        runtime
            .consider("AMD", Some(0.70), &[], true, &[], 300, RunDirection::None)
            .unwrap();
        assert_eq!(runtime.selection_rejections.get("RUN_NOT_ARMED"), Some(&1));
        assert!(runtime.orders.is_empty());
    }

    #[test]
    fn consider_run_up_keeps_directional_debit_family() {
        let at = Utc.with_ymd_and_hms(2026, 9, 18, 15, 0, 0).unwrap();
        let mut runtime = LiveSimulationRuntime::new(SimExecutionPolicy::default()).unwrap();
        runtime.last_market_at = Some(at);
        let mut lesson = teacher_lesson("PREFER_CREDIT");
        lesson.prefer_credit = Some(true);
        runtime.teacher.lessons.push(lesson);
        let debit = directional_evaluation();
        let mut credit = directional_evaluation();
        credit.candidate.kind = SpreadKind::BullPutCredit;
        credit.candidate.price_effect = PriceEffect::Credit;
        credit.candidate.candidate_id = tasty6_core::CandidateId::derived("credit-run");
        arm_consider_quotes(&mut runtime, &debit.candidate, at);
        runtime
            .consider(
                "AMD",
                Some(0.70),
                &[debit, credit],
                true,
                &[SpreadKind::BullCallDebit],
                300,
                RunDirection::RunUp,
            )
            .unwrap();
        assert_eq!(runtime.orders.len(), 1);
        assert_eq!(
            runtime.orders.values().next().unwrap().candidate.kind,
            SpreadKind::BullCallDebit
        );
        assert_eq!(
            runtime.selection_rejections.get("FORECAST_FAMILY_MISMATCH"),
            Some(&1)
        );
    }

    #[test]
    fn consider_run_up_honors_structure_avoid_on_run_debit() {
        let at = Utc.with_ymd_and_hms(2026, 9, 18, 15, 0, 0).unwrap();
        let mut runtime = LiveSimulationRuntime::new(SimExecutionPolicy::default()).unwrap();
        runtime.last_market_at = Some(at);
        let mut avoid = teacher_lesson("AVOID_STRUCTURE");
        avoid.symbol = Some("AMD".to_owned());
        avoid.structure = Some("BULL_CALL_DEBIT".to_owned());
        runtime.teacher.lessons.push(avoid);
        let evaluation = directional_evaluation();
        arm_consider_quotes(&mut runtime, &evaluation.candidate, at);
        runtime
            .consider(
                "AMD",
                Some(0.70),
                &[evaluation],
                true,
                &[SpreadKind::BullCallDebit],
                300,
                RunDirection::RunUp,
            )
            .unwrap();
        assert!(runtime.orders.is_empty());
        assert_eq!(
            runtime
                .selection_rejections
                .get("TEACHER_STRUCTURE_AVOIDED"),
            Some(&1)
        );
    }

    #[test]
    fn teacher_lesson_avoids_a_symbol_before_selection() {
        let at = Utc.with_ymd_and_hms(2026, 9, 18, 15, 0, 0).unwrap();
        let mut runtime = LiveSimulationRuntime::new(SimExecutionPolicy::default()).unwrap();
        runtime.last_market_at = Some(at);
        runtime.teacher.lessons.push(SimTeacherLesson {
            lesson_id: "lesson-amd".to_owned(),
            issued_at: at,
            issuer: "AGENT".to_owned(),
            reason: "do not chase AMD after invalidation dumps".to_owned(),
            active: true,
            kind: "AVOID_SYMBOL".to_owned(),
            symbol: Some("AMD".to_owned()),
            structure: None,
            prefer_credit: None,
            min_target_edge: None,
            seek_weight: None,
            note: None,
            until: None,
        });
        let evaluation = spread_evaluation_for_test(
            spread_candidate_for_entry_gate(),
            80_000_000.0,
            0.40,
            0.20,
            0.18,
        );
        runtime
            .consider(
                "AMD",
                Some(0.62),
                &[evaluation],
                true,
                &[],
                300,
                RunDirection::None,
            )
            .unwrap();
        assert_eq!(
            runtime.selection_rejections.get("TEACHER_SYMBOL_AVOIDED"),
            Some(&1)
        );
        assert!(runtime.orders.is_empty());
    }

    fn teacher_lesson(kind: &str) -> SimTeacherLesson {
        SimTeacherLesson {
            lesson_id: format!("lesson-{kind}"),
            issued_at: Utc.with_ymd_and_hms(2026, 9, 18, 15, 0, 0).unwrap(),
            issuer: "AGENT".to_owned(),
            reason: "profit-seek test".to_owned(),
            active: true,
            kind: kind.to_owned(),
            symbol: None,
            structure: None,
            prefer_credit: None,
            min_target_edge: None,
            seek_weight: None,
            note: None,
            until: None,
        }
    }

    #[test]
    fn reviewed_learner_policy_blocks_structure_in_warm_and_fire_gates() {
        let at = Utc.with_ymd_and_hms(2026, 9, 28, 15, 0, 0).unwrap();
        let mut runtime = LiveSimulationRuntime::new(SimExecutionPolicy::default()).unwrap();
        runtime.last_market_at = Some(at);
        let candidate = spread_candidate_for_entry_gate();
        arm_consider_quotes(&mut runtime, &candidate, at);
        let evaluation = spread_evaluation_for_test(candidate, 80_000_000.0, 0.40, 0.20, 0.18);
        let rules = vec![tasty6_wave::TradeLearnerPolicyRule {
            recommendation_id: "0123456789abcdef0123456789abcdef".to_owned(),
            learner: tasty6_wave::TradeLearnerKind::Structure,
            segment: "BULL_CALL_DEBIT".to_owned(),
            action: tasty6_wave::LearnerRecommendationAction::BlockProfile,
        }];
        let source = "a".repeat(64);
        let trained = chrono::NaiveDate::from_ymd_opt(2026, 9, 25).unwrap();
        let effective = chrono::NaiveDate::from_ymd_opt(2026, 9, 28).unwrap();
        let activation = TradeLearnerActivation {
            schema_version: tasty6_wave::TRADE_LEARNER_ACTIVATION_SCHEMA_VERSION,
            activation_version: tasty6_wave::TRADE_LEARNER_ACTIVATION_VERSION.to_owned(),
            activation_id: tasty6_wave::activation_id(&source, trained, effective, at, &rules),
            source_artifact_sha256: source,
            trained_through: trained,
            effective_trading_date: effective,
            activated_at: at,
            reviewer: "operator".to_owned(),
            reason: "walk-forward evidence proved repeat harm".to_owned(),
            rules,
            execution_scope: "SIM_SELECTION_BLOCK_ONLY".to_owned(),
            authority: tasty6_wave::TRADE_LEARNER_ACTIVATION_AUTHORITY.to_owned(),
        };
        runtime.trade_learner_activation = Some(activation);
        runtime
            .consider(
                "AMD",
                Some(0.62),
                std::slice::from_ref(&evaluation),
                true,
                &[],
                300,
                RunDirection::None,
            )
            .unwrap();
        assert_eq!(
            runtime
                .selection_rejections
                .get("QUALIFIED_LEARNER_STRUCTURE_BLOCKED"),
            Some(&1)
        );
        assert!(runtime.orders.is_empty());
        let (allowed, reasons) = runtime.dynamic_candidate_gate("AMD", &evaluation, at, false);
        assert!(!allowed);
        assert!(
            reasons
                .iter()
                .any(|reason| reason == "QUALIFIED_LEARNER_STRUCTURE_BLOCKED")
        );
    }

    fn directional_evaluation() -> SpreadEvaluation {
        spread_evaluation_for_test(
            spread_candidate_for_entry_gate(),
            80_000_000.0,
            0.40,
            0.20,
            0.18,
        )
    }

    fn loss_protection_for_test(
        at: DateTime<Utc>,
        root_maximum_loss_micros: i64,
    ) -> RuntimeLossProtection {
        RuntimeLossProtection {
            policy_version: LOSS_PROTECTION_POLICY_VERSION.to_owned(),
            reversal_chain_id: "loss-chain-test".to_owned(),
            root_position_id: String::new(),
            parent_position_id: None,
            generation: 0,
            maximum_reversals: LOSS_PROTECTION_MAX_REVERSALS,
            reversals_used: 0,
            opposite_direction: WaveDirection::Down,
            primed_candidate_id: "primed-bear".to_owned(),
            primed_at: at,
            state: LossProtectionState::Primed,
            loss_marks: 0,
            latest_adverse_excursion_return_on_risk: None,
            activated_at: None,
            activated_loss_return_on_risk: None,
            root_maximum_loss_micros,
            original_realized_pnl_micros: 0,
            recovery_target_pnl_micros: loss_protection_recovery_target(root_maximum_loss_micros),
        }
    }

    fn arm_consider_quotes(
        runtime: &mut LiveSimulationRuntime,
        candidate: &SpreadCandidate,
        at: DateTime<Utc>,
    ) {
        for quote in [
            sim_quote_for_entry_gate(&candidate.long_leg().symbol, 1_990_000, 2_000_000, at),
            sim_quote_for_entry_gate(&candidate.short_leg().symbol, 1_000_000, 1_010_000, at),
        ] {
            runtime.quotes.insert(quote.symbol.clone(), quote);
        }
    }

    fn arm_credit_consider_quotes(
        runtime: &mut LiveSimulationRuntime,
        candidate: &SpreadCandidate,
        at: DateTime<Utc>,
    ) {
        for quote in [
            sim_quote_for_entry_gate(&candidate.long_leg().symbol, 990_000, 1_000_000, at),
            sim_quote_for_entry_gate(&candidate.short_leg().symbol, 2_010_000, 2_020_000, at),
        ] {
            runtime.quotes.insert(quote.symbol.clone(), quote);
        }
    }

    #[test]
    fn teacher_min_target_edge_rejects_thin_target_lead() {
        let at = Utc.with_ymd_and_hms(2026, 9, 18, 15, 0, 0).unwrap();
        let mut runtime = LiveSimulationRuntime::new(SimExecutionPolicy::default()).unwrap();
        runtime.last_market_at = Some(at);
        let mut lesson = teacher_lesson("MIN_TARGET_EDGE");
        lesson.min_target_edge = Some(0.10);
        runtime.teacher.lessons.push(lesson);
        let thin = spread_evaluation_for_test(
            spread_candidate_for_entry_gate(),
            80_000_000.0,
            0.40,
            0.39,
            0.18,
        );
        runtime
            .consider(
                "AMD",
                Some(0.62),
                &[thin],
                true,
                &[],
                300,
                RunDirection::None,
            )
            .unwrap();
        assert_eq!(
            runtime
                .selection_rejections
                .get("TEACHER_TARGET_EDGE_BELOW"),
            Some(&1)
        );
        assert!(runtime.orders.is_empty());
    }

    #[test]
    fn teacher_prefer_structure_keeps_matching_family() {
        let at = Utc.with_ymd_and_hms(2026, 9, 18, 15, 0, 0).unwrap();
        let mut runtime = LiveSimulationRuntime::new(SimExecutionPolicy::default()).unwrap();
        runtime.last_market_at = Some(at);
        let mut lesson = teacher_lesson("PREFER_STRUCTURE");
        lesson.structure = Some("BULL_PUT_CREDIT".to_owned());
        runtime.teacher.lessons.push(lesson);
        let debit = directional_evaluation();
        let mut credit = directional_evaluation();
        credit.candidate.kind = SpreadKind::BullPutCredit;
        credit.candidate.price_effect = PriceEffect::Credit;
        credit.candidate.candidate_id = tasty6_core::CandidateId::derived("credit-prefer");
        credit.expected_pnl_micros = 10_000_000.0;
        arm_credit_consider_quotes(&mut runtime, &credit.candidate, at);
        runtime
            .consider(
                "AMD",
                Some(0.62),
                &[debit, credit],
                true,
                &[SpreadKind::BullCallDebit, SpreadKind::BullPutCredit],
                300,
                RunDirection::None,
            )
            .unwrap();
        assert_eq!(
            runtime.selection_rejections.get("TEACHER_PREFER_STRUCTURE"),
            Some(&1)
        );
        let order = runtime.orders.values().next().expect("selected credit");
        assert_eq!(order.candidate.kind, SpreadKind::BullPutCredit);
    }

    #[test]
    fn teacher_seek_structure_ranks_credit_over_higher_ev_debit() {
        let at = Utc.with_ymd_and_hms(2026, 9, 18, 15, 0, 0).unwrap();
        let mut runtime = LiveSimulationRuntime::new(SimExecutionPolicy::default()).unwrap();
        runtime.last_market_at = Some(at);
        let mut lesson = teacher_lesson("SEEK_STRUCTURE");
        lesson.structure = Some("BULL_PUT_CREDIT".to_owned());
        lesson.seek_weight = Some(0.5);
        runtime.teacher.lessons.push(lesson);
        let debit = directional_evaluation();
        let mut credit = directional_evaluation();
        credit.candidate.kind = SpreadKind::BullPutCredit;
        credit.candidate.price_effect = PriceEffect::Credit;
        credit.candidate.candidate_id = tasty6_core::CandidateId::derived("credit-seek");
        credit.expected_pnl_micros = 10_000_000.0;
        arm_credit_consider_quotes(&mut runtime, &credit.candidate, at);
        runtime
            .consider(
                "AMD",
                Some(0.62),
                &[debit, credit],
                true,
                &[SpreadKind::BullCallDebit, SpreadKind::BullPutCredit],
                300,
                RunDirection::None,
            )
            .unwrap();
        let order = runtime.orders.values().next().expect("selected seek");
        assert_eq!(order.candidate.kind, SpreadKind::BullPutCredit);
        assert!(order.teacher_seek_bonus > 0.0);
        assert_eq!(runtime.funnel_counts.get("TEACHER_SEEK_APPLIED"), Some(&1));
        assert_eq!(
            order.template_id.as_deref(),
            Some("BULL_PUT_CREDIT_INTRADAY")
        );
    }

    #[test]
    fn teacher_seek_template_id_matches_iron_condor_kind() {
        let at = Utc.with_ymd_and_hms(2026, 9, 18, 15, 0, 0).unwrap();
        let mut runtime = LiveSimulationRuntime::new(SimExecutionPolicy::default()).unwrap();
        runtime.last_market_at = Some(at);
        let mut lesson = teacher_lesson("SEEK_STRUCTURE");
        lesson.structure = Some("IRON_CONDOR_INTRADAY".to_owned());
        lesson.seek_weight = Some(0.8);
        runtime.teacher.lessons.push(lesson);
        let debit = directional_evaluation();
        let mut condor = directional_evaluation();
        condor.candidate.kind = SpreadKind::IronCondor;
        condor.candidate.price_effect = PriceEffect::Credit;
        condor.candidate.candidate_id = tasty6_core::CandidateId::derived("range-condor");
        condor.expected_pnl_micros = 10_000_000.0;
        arm_credit_consider_quotes(&mut runtime, &condor.candidate, at);
        runtime
            .consider(
                "SPY",
                Some(0.5),
                &[debit, condor],
                true,
                &[SpreadKind::BullCallDebit, SpreadKind::IronCondor],
                300,
                RunDirection::None,
            )
            .unwrap();
        let order = runtime.orders.values().next().expect("selected condor");
        assert_eq!(order.candidate.kind, SpreadKind::IronCondor);
        assert_eq!(order.template_id.as_deref(), Some("IRON_CONDOR_INTRADAY"));
        assert!(order.teacher_seek_bonus > 0.0);
    }

    #[test]
    fn teacher_seek_cannot_resurrect_avoided_structure() {
        let at = Utc.with_ymd_and_hms(2026, 9, 18, 15, 0, 0).unwrap();
        let mut runtime = LiveSimulationRuntime::new(SimExecutionPolicy::default()).unwrap();
        runtime.last_market_at = Some(at);
        let mut avoid = teacher_lesson("AVOID_STRUCTURE");
        avoid.structure = Some("BULL_PUT_CREDIT".to_owned());
        let mut seek = teacher_lesson("SEEK_STRUCTURE");
        seek.structure = Some("BULL_PUT_CREDIT".to_owned());
        seek.seek_weight = Some(1.0);
        runtime.teacher.lessons.push(avoid);
        runtime.teacher.lessons.push(seek);
        let mut credit = directional_evaluation();
        credit.candidate.kind = SpreadKind::BullPutCredit;
        credit.candidate.price_effect = PriceEffect::Credit;
        runtime
            .consider(
                "AMD",
                Some(0.62),
                &[credit],
                true,
                &[SpreadKind::BullPutCredit],
                300,
                RunDirection::None,
            )
            .unwrap();
        assert_eq!(
            runtime
                .selection_rejections
                .get("TEACHER_STRUCTURE_AVOIDED"),
            Some(&1)
        );
        assert!(runtime.orders.is_empty());
    }

    #[test]
    fn submit_published_candidate_rejects_unknown_and_unaccepted() {
        let at = Utc.with_ymd_and_hms(2026, 9, 18, 15, 0, 0).unwrap();
        let mut runtime = LiveSimulationRuntime::new(SimExecutionPolicy::default()).unwrap();
        runtime.last_market_at = Some(at);
        let evaluation = directional_evaluation();
        let candidate_id = evaluation.candidate.candidate_id.to_string();
        runtime
            .consider(
                "AMD",
                Some(0.62),
                &[evaluation.clone()],
                false,
                &[],
                300,
                RunDirection::None,
            )
            .unwrap();
        let unknown = runtime.submit_published_candidate("AMD", "missing-candidate");
        assert!(
            unknown
                .unwrap_err()
                .to_string()
                .contains("UNKNOWN_CANDIDATE")
        );
        let unaccepted = runtime.submit_published_candidate("AMD", &candidate_id);
        assert!(
            unaccepted
                .unwrap_err()
                .to_string()
                .contains("FORECAST_NOT_ACCEPTED")
        );
        assert!(runtime.orders.is_empty());
    }

    #[test]
    fn submit_published_candidate_places_the_forced_eligible_row() {
        let at = Utc.with_ymd_and_hms(2026, 9, 18, 15, 0, 0).unwrap();
        let mut runtime = LiveSimulationRuntime::new(SimExecutionPolicy::default()).unwrap();
        runtime.last_market_at = Some(at);
        runtime.new_entries_paused = true;
        let evaluation = directional_evaluation();
        let candidate_id = evaluation.candidate.candidate_id.to_string();
        arm_consider_quotes(&mut runtime, &evaluation.candidate, at);
        runtime
            .consider(
                "AMD",
                Some(0.62),
                &[evaluation],
                true,
                &[SpreadKind::BullCallDebit],
                300,
                RunDirection::None,
            )
            .unwrap();
        assert!(runtime.orders.is_empty());
        runtime.new_entries_paused = false;
        let detail = runtime
            .submit_published_candidate("AMD", &candidate_id)
            .unwrap();
        assert!(detail.contains(&candidate_id));
        assert_eq!(runtime.selected_orders, 1);
        assert_eq!(
            runtime.orders.values().next().unwrap().teacher_seek_bonus,
            0.0
        );
    }

    #[test]
    fn loss_protection_reversal_bypasses_only_symbol_cooldown() {
        let at = Utc.with_ymd_and_hms(2026, 9, 18, 15, 0, 0).unwrap();
        let mut runtime = LiveSimulationRuntime::new(SimExecutionPolicy::default()).unwrap();
        runtime.last_market_at = Some(at);
        runtime.last_selected_at.insert("AMD".to_owned(), at);
        let evaluation = directional_evaluation();
        arm_consider_quotes(&mut runtime, &evaluation.candidate, at);

        let (ordinary_allowed, ordinary_reasons) =
            runtime.dynamic_candidate_gate("AMD", &evaluation, at, false);
        assert!(!ordinary_allowed);
        assert!(ordinary_reasons.contains(&"SYMBOL_COOLDOWN_ACTIVE".to_owned()));
        let (reversal_allowed, reversal_reasons) =
            runtime.dynamic_candidate_gate("AMD", &evaluation, at, true);
        assert!(reversal_allowed, "{reversal_reasons:?}");

        runtime.forced_reversal = true;
        runtime
            .consider(
                "AMD",
                Some(0.62),
                std::slice::from_ref(&evaluation),
                true,
                &[SpreadKind::BullCallDebit],
                300,
                RunDirection::None,
            )
            .unwrap();
        assert_eq!(
            runtime
                .selection_rejections
                .get("LOSS_PROTECTION_CHAIN_AUTHORITY_MISSING"),
            Some(&1)
        );
        assert!(runtime.orders.is_empty());
        let mut protection = loss_protection_for_test(at, evaluation.candidate.max_loss_micros);
        protection.root_position_id = "SIM/root-position".to_owned();
        protection.parent_position_id = Some("SIM/root-position".to_owned());
        protection.generation = 1;
        protection.reversals_used = protection.maximum_reversals;
        protection.state = LossProtectionState::Reversed;
        runtime.forced_loss_protection = Some(protection);
        runtime
            .consider(
                "AMD",
                Some(0.62),
                &[evaluation],
                true,
                &[SpreadKind::BullCallDebit],
                300,
                RunDirection::None,
            )
            .unwrap();
        assert_eq!(runtime.selected_orders, 1);
    }

    #[test]
    fn loss_protection_arms_on_fill_and_permits_exactly_one_close_then_reverse() {
        let at = Utc.with_ymd_and_hms(2026, 9, 18, 15, 0, 0).unwrap();
        let mut runtime = LiveSimulationRuntime::new(SimExecutionPolicy::default()).unwrap();
        runtime.last_market_at = Some(at);
        runtime
            .underlying_prices
            .insert("AMD".to_owned(), 186_000_000);
        let evaluation = directional_evaluation();
        let candidate = evaluation.candidate.clone();
        let protection = loss_protection_for_test(at, candidate.max_loss_micros);
        runtime.forced_loss_protection = Some(protection);
        arm_consider_quotes(&mut runtime, &candidate, at);
        runtime
            .consider(
                "AMD",
                Some(0.62),
                &[evaluation],
                true,
                &[SpreadKind::BullCallDebit],
                300,
                RunDirection::None,
            )
            .unwrap();
        runtime.forced_loss_protection = None;
        let order = runtime.orders.values().next().expect("protected order");
        assert_eq!(order.loss_protection.as_ref().unwrap().maximum_reversals, 1);

        for quote in [
            sim_quote_for_entry_gate(
                &candidate.long_leg().symbol,
                1_980_000,
                1_990_000,
                at + ChronoDuration::milliseconds(30),
            ),
            sim_quote_for_entry_gate(
                &candidate.short_leg().symbol,
                1_000_000,
                1_010_000,
                at + ChronoDuration::milliseconds(31),
            ),
            sim_quote_for_entry_gate(
                &candidate.long_leg().symbol,
                1_980_000,
                1_990_000,
                at + ChronoDuration::milliseconds(36),
            ),
        ] {
            let events = runtime.exchange.on_quote(quote).unwrap();
            runtime.consume_execution_events(events).unwrap();
        }
        assert_eq!(
            runtime.positions.len(),
            1,
            "order events: {:?}",
            runtime
                .orders
                .values()
                .flat_map(|order| order.events.iter().map(|event| (
                    event.state,
                    event.reason_codes.clone(),
                    event.fill.as_ref().map(|fill| fill.net_price_micros)
                )))
                .collect::<Vec<_>>()
        );

        for second in [1_i64, 2] {
            let marked_at = at + ChronoDuration::seconds(second);
            runtime.quotes.insert(
                candidate.long_leg().symbol.clone(),
                sim_quote_for_entry_gate(
                    &candidate.long_leg().symbol,
                    1_870_000,
                    1_880_000,
                    marked_at,
                ),
            );
            runtime.quotes.insert(
                candidate.short_leg().symbol.clone(),
                sim_quote_for_entry_gate(
                    &candidate.short_leg().symbol,
                    1_000_000,
                    1_010_000,
                    marked_at,
                ),
            );
            runtime.mark_open_positions(marked_at).unwrap();
        }
        let open = runtime
            .positions
            .values()
            .find(|state| state.position.status != PositionStatus::Closed)
            .unwrap();
        assert_eq!(
            open.loss_protection.as_ref().unwrap().state,
            LossProtectionState::Eligible
        );

        let trigger_at = at + ChronoDuration::seconds(2);
        let trigger = HotTrigger {
            hot_trigger_id: tasty6_core::HotTriggerId::derived("loss-protection-trigger"),
            source_snapshot_id: SnapshotId::derived("loss-protection-snapshot"),
            symbol: "AMD".to_owned(),
            observed_at: trigger_at,
            ignition_at: trigger_at - ChronoDuration::milliseconds(500),
            action: HotTriggerAction::FireDown,
            score: -2.0,
            persistence_ms: 500,
            reason_codes: vec!["OPPOSITE_BREAKOUT_CONFIRMED".to_owned()],
            trigger_version: HOT_TRIGGER_VERSION.to_owned(),
            authority: FAST_WAVE_AUTHORITY.to_owned(),
        };
        let closure = runtime
            .apply_loss_protection(&trigger)
            .unwrap()
            .expect("eligible loss must close before reversal");
        assert_eq!(closure.protection.maximum_reversals, 1);
        assert!(runtime.apply_loss_protection(&trigger).unwrap().is_none());
        assert_eq!(
            runtime.finalize_loss_protection_attempt(&closure, true),
            Some(LossProtectionState::ReversalRequested)
        );
        let root = runtime.positions.get(&closure.parent_position_id).unwrap();
        assert_eq!(root.loss_protection.as_ref().unwrap().reversals_used, 1);
        assert_eq!(
            root.loss_protection.as_ref().unwrap().state,
            LossProtectionState::ReversalRequested
        );
        assert_eq!(
            runtime.prune_archived_closed_positions(),
            0,
            "a closed root must remain available until its replacement settles"
        );

        let mut reversal = closure.protection.clone();
        reversal.parent_position_id = Some(closure.parent_position_id.clone());
        reversal.generation = 1;
        reversal.reversals_used = reversal.maximum_reversals;
        reversal.state = LossProtectionState::ReversalRequested;

        let mut reversal_evaluation = directional_evaluation();
        reversal_evaluation.candidate.candidate_id =
            tasty6_core::CandidateId::derived("loss-protection-reversal");
        reversal_evaluation.candidate.kind = SpreadKind::BearPutDebit;
        let mut no_fill_runtime = runtime.clone();
        no_fill_runtime.last_market_at = Some(trigger_at);
        arm_consider_quotes(
            &mut no_fill_runtime,
            &reversal_evaluation.candidate,
            trigger_at,
        );
        no_fill_runtime.forced_candidate_id =
            Some(reversal_evaluation.candidate.candidate_id.to_string());
        no_fill_runtime.forced_reversal = true;
        no_fill_runtime.forced_loss_protection = Some(reversal.clone());
        no_fill_runtime
            .consider(
                "AMD",
                Some(0.38),
                std::slice::from_ref(&reversal_evaluation),
                true,
                &[SpreadKind::BearPutDebit],
                300,
                RunDirection::None,
            )
            .unwrap();
        let expiration_events = no_fill_runtime
            .exchange
            .advance_time(trigger_at + ChronoDuration::seconds(16))
            .unwrap();
        no_fill_runtime
            .consume_execution_events(expiration_events)
            .unwrap();
        let no_fill_root = no_fill_runtime
            .positions
            .get(&closure.parent_position_id)
            .unwrap();
        assert_eq!(
            no_fill_root.loss_protection.as_ref().unwrap().state,
            LossProtectionState::Flattened
        );
        assert_eq!(no_fill_runtime.prune_archived_closed_positions(), 1);

        let mut filled_runtime = runtime;
        filled_runtime.last_market_at = Some(trigger_at);
        arm_consider_quotes(
            &mut filled_runtime,
            &reversal_evaluation.candidate,
            trigger_at,
        );
        filled_runtime.forced_candidate_id =
            Some(reversal_evaluation.candidate.candidate_id.to_string());
        filled_runtime.forced_reversal = true;
        filled_runtime.forced_loss_protection = Some(reversal.clone());
        filled_runtime
            .consider(
                "AMD",
                Some(0.38),
                std::slice::from_ref(&reversal_evaluation),
                true,
                &[SpreadKind::BearPutDebit],
                300,
                RunDirection::None,
            )
            .unwrap();
        for quote in [
            sim_quote_for_entry_gate(
                &reversal_evaluation.candidate.long_leg().symbol,
                1_980_000,
                1_990_000,
                trigger_at + ChronoDuration::milliseconds(30),
            ),
            sim_quote_for_entry_gate(
                &reversal_evaluation.candidate.short_leg().symbol,
                1_000_000,
                1_010_000,
                trigger_at + ChronoDuration::milliseconds(31),
            ),
            sim_quote_for_entry_gate(
                &reversal_evaluation.candidate.long_leg().symbol,
                1_980_000,
                1_990_000,
                trigger_at + ChronoDuration::milliseconds(36),
            ),
        ] {
            let events = filled_runtime.exchange.on_quote(quote.clone()).unwrap();
            filled_runtime.quotes.insert(quote.symbol.clone(), quote);
            filled_runtime.consume_execution_events(events).unwrap();
        }
        let root = filled_runtime
            .positions
            .get(&closure.parent_position_id)
            .unwrap();
        assert_eq!(
            root.loss_protection.as_ref().unwrap().state,
            LossProtectionState::Reversed
        );
        let child = filled_runtime
            .positions
            .values()
            .find(|state| state.position.status != PositionStatus::Closed)
            .expect("filled reversal child");
        assert_eq!(
            child.loss_protection.as_ref().unwrap().state,
            LossProtectionState::Reversed
        );
    }

    #[test]
    fn consider_stores_forecast_horizon_on_selected_order() {
        let at = Utc.with_ymd_and_hms(2026, 9, 18, 15, 0, 0).unwrap();
        let mut runtime = LiveSimulationRuntime::new(SimExecutionPolicy::default()).unwrap();
        let candidate = spread_candidate_for_entry_gate();
        let evaluation =
            spread_evaluation_for_test(candidate.clone(), 80_000_000.0, 0.40, 0.20, 0.18);
        runtime.last_market_at = Some(at);
        for quote in [
            sim_quote_for_entry_gate(&candidate.long_leg().symbol, 1_990_000, 2_000_000, at),
            sim_quote_for_entry_gate(&candidate.short_leg().symbol, 1_000_000, 1_010_000, at),
        ] {
            runtime.quotes.insert(quote.symbol.clone(), quote);
        }
        runtime
            .consider(
                "AMD",
                Some(0.62),
                &[evaluation],
                true,
                &[SpreadKind::BullCallDebit],
                300,
                RunDirection::None,
            )
            .unwrap();
        let order = runtime.orders.values().next().expect("selected order");
        assert_eq!(order.horizon_seconds, 300);
        assert_eq!(runtime.selected_orders, 1);
    }

    #[test]
    fn forecast_invalidation_requires_two_consecutive_marks() {
        let opened_at = Utc.with_ymd_and_hms(2026, 9, 18, 15, 0, 0).unwrap();
        let mut runtime = LiveSimulationRuntime::new(SimExecutionPolicy::default()).unwrap();
        let candidate = spread_candidate_for_entry_gate();
        runtime.last_market_at = Some(opened_at);
        runtime
            .underlying_prices
            .insert("AMD".to_owned(), 187_000_000);
        let evaluation =
            spread_evaluation_for_test(candidate.clone(), 80_000_000.0, 0.40, 0.20, 0.18);
        for quote in [
            sim_quote_for_entry_gate(
                &candidate.long_leg().symbol,
                1_990_000,
                2_000_000,
                opened_at,
            ),
            sim_quote_for_entry_gate(
                &candidate.short_leg().symbol,
                1_000_000,
                1_010_000,
                opened_at,
            ),
        ] {
            runtime.quotes.insert(quote.symbol.clone(), quote.clone());
            let events = runtime.exchange.on_quote(quote).unwrap();
            runtime.consume_execution_events(events).unwrap();
        }
        runtime
            .consider(
                "AMD",
                Some(0.62),
                &[evaluation],
                true,
                &[SpreadKind::BullCallDebit],
                300,
                RunDirection::None,
            )
            .unwrap();
        let fill_at = opened_at + ChronoDuration::seconds(1);
        for quote in [
            sim_quote_for_entry_gate(&candidate.long_leg().symbol, 1_990_000, 2_000_000, fill_at),
            sim_quote_for_entry_gate(&candidate.short_leg().symbol, 1_000_000, 1_010_000, fill_at),
        ] {
            runtime.quotes.insert(quote.symbol.clone(), quote.clone());
            let events = runtime.exchange.on_quote(quote).unwrap();
            runtime.consume_execution_events(events).unwrap();
        }
        assert_eq!(runtime.positions.len(), 1);
        let position = runtime.positions.values().next().unwrap();
        assert_eq!(
            position.policy.policy_version,
            FORECAST_TRADE_POLICY_VERSION
        );
        assert_eq!(
            position.policy.time_exit_at,
            Some(position.position.opened_at + ChronoDuration::seconds(300))
        );

        runtime
            .forecast_gates
            .insert("AMD".to_owned(), (false, Vec::new()));
        let opened_at = runtime
            .positions
            .values()
            .next()
            .unwrap()
            .position
            .opened_at;
        let during_grace = opened_at + ChronoDuration::seconds(2);
        for quote in [
            sim_quote_for_entry_gate(
                &candidate.long_leg().symbol,
                1_990_000,
                2_000_000,
                during_grace,
            ),
            sim_quote_for_entry_gate(
                &candidate.short_leg().symbol,
                1_000_000,
                1_010_000,
                during_grace,
            ),
        ] {
            runtime.quotes.insert(quote.symbol.clone(), quote);
        }
        runtime.mark_open_positions(during_grace).unwrap();
        runtime
            .mark_open_positions(during_grace + ChronoDuration::seconds(1))
            .unwrap();
        let during = runtime.positions.values().next().unwrap();
        assert_eq!(during.invalid_forecast_marks, 0);
        assert_eq!(during.position.status, PositionStatus::Open);

        let after_grace =
            opened_at + ChronoDuration::seconds(FORECAST_INVALIDATION_GRACE_SECONDS + 1);
        for quote in [
            sim_quote_for_entry_gate(
                &candidate.long_leg().symbol,
                1_990_000,
                2_000_000,
                after_grace,
            ),
            sim_quote_for_entry_gate(
                &candidate.short_leg().symbol,
                1_000_000,
                1_010_000,
                after_grace,
            ),
        ] {
            runtime.quotes.insert(quote.symbol.clone(), quote.clone());
        }
        runtime.mark_open_positions(after_grace).unwrap();
        let unarmed = runtime.positions.values().next().unwrap();
        assert_eq!(unarmed.invalid_forecast_marks, 0);
        assert!(!unarmed.forecast_valid_seen);
        assert_eq!(unarmed.position.status, PositionStatus::Open);

        let confirm_at = after_grace + ChronoDuration::seconds(1);
        runtime
            .forecast_gates
            .insert("AMD".to_owned(), (true, vec![SpreadKind::BullCallDebit]));
        for quote in [
            sim_quote_for_entry_gate(
                &candidate.long_leg().symbol,
                1_990_000,
                2_000_000,
                confirm_at,
            ),
            sim_quote_for_entry_gate(
                &candidate.short_leg().symbol,
                1_000_000,
                1_010_000,
                confirm_at,
            ),
        ] {
            runtime.quotes.insert(quote.symbol.clone(), quote);
        }
        runtime.mark_open_positions(confirm_at).unwrap();
        let armed = runtime.positions.values().next().unwrap();
        assert!(armed.forecast_valid_seen);
        assert_eq!(armed.position.status, PositionStatus::Open);

        runtime
            .forecast_gates
            .insert("AMD".to_owned(), (false, Vec::new()));
        let first_mark = confirm_at + ChronoDuration::seconds(1);
        for quote in [
            sim_quote_for_entry_gate(
                &candidate.long_leg().symbol,
                1_990_000,
                2_000_000,
                first_mark,
            ),
            sim_quote_for_entry_gate(
                &candidate.short_leg().symbol,
                1_000_000,
                1_010_000,
                first_mark,
            ),
        ] {
            runtime.quotes.insert(quote.symbol.clone(), quote.clone());
        }
        runtime.mark_open_positions(first_mark).unwrap();
        let first = runtime.positions.values().next().unwrap();
        assert_eq!(first.invalid_forecast_marks, 1);
        assert_eq!(first.position.status, PositionStatus::Open);

        let second_mark = first_mark + ChronoDuration::seconds(1);
        for quote in [
            sim_quote_for_entry_gate(
                &candidate.long_leg().symbol,
                1_990_000,
                2_000_000,
                second_mark,
            ),
            sim_quote_for_entry_gate(
                &candidate.short_leg().symbol,
                1_000_000,
                1_010_000,
                second_mark,
            ),
        ] {
            runtime.quotes.insert(quote.symbol.clone(), quote);
        }
        runtime.mark_open_positions(second_mark).unwrap();
        let second = runtime.positions.values().next().unwrap();
        assert_eq!(second.invalid_forecast_marks, 2);
        assert_eq!(second.position.status, PositionStatus::Closed);
        assert_eq!(
            second.latest.as_ref().map(|update| update.decision.trigger),
            Some(Some(ExitTrigger::SignalInvalidation))
        );
        assert!(second.latest.as_ref().is_some_and(|update| {
            update
                .decision
                .reason_codes
                .iter()
                .any(|reason| reason == "SIGNAL_INVALIDATED")
        }));
    }

    #[test]
    fn entry_liquidation_gate_rejects_a_spread_born_inside_its_stop() {
        let at = Utc.with_ymd_and_hms(2026, 9, 18, 15, 0, 0).unwrap();
        let candidate = spread_candidate_for_entry_gate();
        let quotes = BTreeMap::from([
            (
                candidate.long_leg().symbol.clone(),
                sim_quote_for_entry_gate(&candidate.long_leg().symbol, 1_900_000, 2_000_000, at),
            ),
            (
                candidate.short_leg().symbol.clone(),
                sim_quote_for_entry_gate(&candidate.short_leg().symbol, 1_000_000, 1_100_000, at),
            ),
        ]);

        let return_on_risk =
            conservative_entry_liquidation_return_on_risk(&candidate, &quotes, 1_010_000, at)
                .unwrap();

        assert!(return_on_risk <= -0.15);
    }

    #[test]
    fn entry_liquidation_gate_allows_a_tight_mark_with_stop_buffer() {
        let at = Utc.with_ymd_and_hms(2026, 9, 18, 15, 0, 0).unwrap();
        let candidate = spread_candidate_for_entry_gate();
        let quotes = BTreeMap::from([
            (
                candidate.long_leg().symbol.clone(),
                sim_quote_for_entry_gate(&candidate.long_leg().symbol, 1_990_000, 2_000_000, at),
            ),
            (
                candidate.short_leg().symbol.clone(),
                sim_quote_for_entry_gate(&candidate.short_leg().symbol, 1_000_000, 1_010_000, at),
            ),
        ]);

        let return_on_risk =
            conservative_entry_liquidation_return_on_risk(&candidate, &quotes, 1_010_000, at)
                .unwrap();

        assert!(
            return_on_risk
                > ForecastTradePolicy::default().stop_loss_return_on_risk
                    + SimExecutionPolicy::default().minimum_entry_stop_headroom_return_on_risk
        );
    }

    #[test]
    fn entry_slippage_budget_respects_all_contract_ratios() {
        let mut candidate = spread_candidate_for_entry_gate();
        assert_eq!(
            candidate_entry_slippage_budget_micros(&candidate, SIM_SLIPPAGE_MICROS_PER_LEG),
            Some(10_000)
        );

        candidate.legs[1].quantity = 2;
        let mut far_wing = candidate.legs[0].clone();
        far_wing.symbol = ".AMD260918C195".to_owned();
        candidate.legs.push(far_wing);
        assert_eq!(
            candidate_entry_slippage_budget_micros(&candidate, SIM_SLIPPAGE_MICROS_PER_LEG),
            Some(20_000)
        );
    }

    #[test]
    fn consider_rejects_a_cached_limit_that_is_no_longer_marketable() {
        let at = Utc.with_ymd_and_hms(2026, 9, 29, 18, 47, 51).unwrap();
        let mut runtime = LiveSimulationRuntime::new(SimExecutionPolicy::default()).unwrap();
        let candidate = spread_candidate_for_entry_gate();
        let evaluation =
            spread_evaluation_for_test(candidate.clone(), 80_000_000.0, 0.40, 0.20, 0.18);
        runtime.last_market_at = Some(at);
        runtime.quotes.insert(
            candidate.long_leg().symbol.clone(),
            sim_quote_for_entry_gate(&candidate.long_leg().symbol, 2_050_000, 2_060_000, at),
        );
        runtime.quotes.insert(
            candidate.short_leg().symbol.clone(),
            sim_quote_for_entry_gate(&candidate.short_leg().symbol, 1_000_000, 1_010_000, at),
        );

        assert_eq!(
            modeled_entry_fill_price_micros(
                &candidate,
                &runtime.quotes,
                at,
                &simulation_fill_policy("test")
            ),
            Some(1_070_000)
        );
        runtime
            .consider(
                "AMD",
                Some(0.62),
                &[evaluation],
                true,
                &[SpreadKind::BullCallDebit],
                300,
                RunDirection::None,
            )
            .unwrap();

        assert!(runtime.orders.is_empty());
        assert_eq!(
            runtime
                .selection_rejections
                .get("ENTRY_LIMIT_NOT_MARKETABLE"),
            Some(&1)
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
            sim_quote_for_entry_gate(
                &candidate.long_leg().symbol,
                1_990_000,
                2_000_000,
                opened_at,
            ),
            sim_quote_for_entry_gate(
                &candidate.short_leg().symbol,
                1_000_000,
                1_010_000,
                opened_at,
            ),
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
                lane: CounterfactualLane::Compatibility,
                entry_evidence: CounterfactualEntryEvidence::default(),
                mirror: None,
            }])
            .unwrap();

        let fill_at = opened_at + ChronoDuration::seconds(1);
        for quote in [
            sim_quote_for_entry_gate(&candidate.long_leg().symbol, 1_990_000, 2_000_000, fill_at),
            sim_quote_for_entry_gate(&candidate.short_leg().symbol, 1_000_000, 1_010_000, fill_at),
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
            sim_quote_for_entry_gate(&candidate.long_leg().symbol, 3_000_000, 3_010_000, close_at),
            sim_quote_for_entry_gate(
                &candidate.short_leg().symbol,
                1_000_000,
                1_010_000,
                close_at,
            ),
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
    fn motion_exploration_is_isolated_and_samples_both_edge_signs() {
        let at = Utc.with_ymd_and_hms(2026, 9, 18, 15, 0, 0).unwrap();
        let mut runtime = LiveSimulationRuntime::new(SimExecutionPolicy::default()).unwrap();
        let candidate = spread_candidate_for_entry_gate();
        runtime.last_market_at = Some(at);
        let mut entry_evidence = CounterfactualEntryEvidence {
            modeled_expected_pnl_micros: -8_000_000.0,
            stressed_expected_pnl_micros: None,
            expected_return_on_risk: -0.08,
            liquidity_score: 72.0,
            fill_uncertainty_micros: 1_000_000,
            horizon_seconds: 300,
            regime: "TREND_UP".to_owned(),
            profile: exploration_profile(&candidate),
        };
        runtime
            .consider_counterfactuals(&[CounterfactualCandidate {
                compatibility_id: "admission-negative-stress".to_owned(),
                candidate: candidate.clone(),
                sampling: CounterfactualSamplingMetadata::default(),
                lane: CounterfactualLane::AdmissionExploration,
                entry_evidence: entry_evidence.clone(),
                mirror: None,
            }])
            .unwrap();
        assert_eq!(runtime.counterfactual.admission_exploration_submitted, 1);
        assert_eq!(runtime.counterfactual.submitted, 0);
        assert_eq!(runtime.selected_orders, 0);

        entry_evidence.modeled_expected_pnl_micros = 8_000_000.0;
        entry_evidence.expected_return_on_risk = 0.08;
        entry_evidence.stressed_expected_pnl_micros = Some(3_000_000.0);
        runtime.last_market_at = Some(at + ChronoDuration::seconds(1));
        runtime
            .consider_counterfactuals(&[CounterfactualCandidate {
                compatibility_id: "admission-positive-stress".to_owned(),
                candidate,
                sampling: CounterfactualSamplingMetadata::default(),
                lane: CounterfactualLane::AdmissionExploration,
                entry_evidence,
                mirror: None,
            }])
            .unwrap();
        assert_eq!(runtime.counterfactual.admission_exploration_submitted, 2);
        assert_eq!(runtime.counterfactual.submitted, 0);
        assert_eq!(runtime.selected_orders, 0);
        assert_eq!(runtime.counterfactual.orders.len(), 2);
    }

    #[test]
    fn vertical_mirror_reverses_exact_legs_and_prices_its_own_natural_side() {
        let at = Utc.with_ymd_and_hms(2026, 9, 30, 15, 0, 0).unwrap();
        let primary = spread_candidate_for_entry_gate();
        let quotes = BTreeMap::from([
            (
                primary.long_leg().symbol.clone(),
                sim_quote_for_entry_gate(&primary.long_leg().symbol, 1_990_000, 2_000_000, at),
            ),
            (
                primary.short_leg().symbol.clone(),
                sim_quote_for_entry_gate(&primary.short_leg().symbol, 1_000_000, 1_010_000, at),
            ),
        ]);

        let mirror = build_vertical_mirror_candidate(&primary, &quotes).unwrap();
        assert_eq!(mirror.kind, SpreadKind::BearCallCredit);
        assert_eq!(mirror.price_effect, PriceEffect::Credit);
        assert_eq!(mirror.entry_price_micros, 980_000);
        assert_eq!(mirror.opening_cash_per_share_micros, 980_000);
        assert_eq!(mirror.legs.len(), primary.legs.len());
        for (primary_leg, mirror_leg) in primary.legs.iter().zip(&mirror.legs) {
            assert_eq!(primary_leg.symbol, mirror_leg.symbol);
            assert_eq!(primary_leg.quantity, mirror_leg.quantity);
            assert_eq!(
                mirror_leg.side,
                match primary_leg.side {
                    LegSide::Long => LegSide::Short,
                    LegSide::Short => LegSide::Long,
                }
            );
        }
    }

    #[test]
    fn paired_mirrors_share_a_fixed_horizon_and_learn_both_lost() {
        let at = Utc.with_ymd_and_hms(2026, 9, 30, 15, 0, 0).unwrap();
        let mut runtime = LiveSimulationRuntime::new(SimExecutionPolicy::default()).unwrap();
        runtime.last_market_at = Some(at);
        runtime
            .underlying_prices
            .insert("AMD".to_owned(), 187_000_000);
        let primary = spread_candidate_for_entry_gate();
        let initial_quotes = [
            sim_quote_for_entry_gate(&primary.long_leg().symbol, 1_990_000, 2_000_000, at),
            sim_quote_for_entry_gate(&primary.short_leg().symbol, 1_000_000, 1_010_000, at),
        ];
        for quote in &initial_quotes {
            runtime.quotes.insert(quote.symbol.clone(), quote.clone());
        }
        let mirror = build_vertical_mirror_candidate(&primary, &runtime.quotes).unwrap();
        let pair_id = "paired-fixed-horizon-test".to_owned();
        let candidate = |candidate: SpreadCandidate, role: MirrorPairRole| {
            let profile = exploration_profile(&candidate);
            CounterfactualCandidate {
                compatibility_id: format!("{pair_id}/{role:?}"),
                candidate,
                sampling: CounterfactualSamplingMetadata::default(),
                lane: CounterfactualLane::AdmissionExploration,
                entry_evidence: CounterfactualEntryEvidence {
                    liquidity_score: 80.0,
                    fill_uncertainty_micros: 10_000_000,
                    horizon_seconds: 30,
                    regime: "FLAT".to_owned(),
                    profile,
                    ..CounterfactualEntryEvidence::default()
                },
                mirror: Some(MirrorPairMetadata {
                    pair_id: pair_id.clone(),
                    role,
                }),
            }
        };
        runtime
            .consider_counterfactuals(&[
                candidate(primary.clone(), MirrorPairRole::Primary),
                candidate(mirror, MirrorPairRole::Mirror),
            ])
            .unwrap();
        assert_eq!(
            runtime.counterfactual.admission_exploration_pairs_submitted,
            1
        );
        assert_eq!(runtime.counterfactual.orders.len(), 2);
        assert!(runtime.counterfactual.orders.values().all(|order| {
            order.fixed_exit_at
                == Some(at + ChronoDuration::seconds(i64::from(MIRROR_FINAL_HORIZON_SECONDS)))
        }));

        let fill_at = at + ChronoDuration::seconds(1);
        for mut quote in initial_quotes {
            quote.source_timestamp = fill_at;
            quote.received_at = fill_at;
            runtime.quotes.insert(quote.symbol.clone(), quote.clone());
            let events = runtime.counterfactual.exchange.on_quote(quote).unwrap();
            runtime.consume_counterfactual_events(events).unwrap();
        }
        assert_eq!(runtime.counterfactual.positions.len(), 2);
        assert_eq!(runtime.counterfactual.admission_exploration_pairs_filled, 1);

        runtime
            .mark_counterfactual_positions(at + ChronoDuration::seconds(2))
            .unwrap();
        assert_eq!(runtime.counterfactual.positions.len(), 2);

        let fast_checkpoint_at = at + ChronoDuration::seconds(31);
        for quote in runtime.quotes.values_mut() {
            quote.source_timestamp = fast_checkpoint_at;
            quote.received_at = fast_checkpoint_at;
        }
        runtime
            .mark_counterfactual_positions(fast_checkpoint_at)
            .unwrap();
        assert_eq!(runtime.counterfactual.positions.len(), 2);
        assert_eq!(
            runtime
                .counterfactual
                .online_exploration_learner
                .pair_checkpoints_completed,
            2
        );

        let close_at = at + ChronoDuration::seconds(181);
        for quote in runtime.quotes.values_mut() {
            quote.source_timestamp = close_at;
            quote.received_at = close_at;
        }
        runtime.mark_counterfactual_positions(close_at).unwrap();
        assert!(runtime.counterfactual.positions.is_empty());
        assert_eq!(
            runtime
                .counterfactual
                .online_exploration_learner
                .pairs_completed,
            1
        );
        assert_eq!(
            runtime
                .counterfactual
                .online_exploration_learner
                .pair_checkpoints_completed,
            4
        );
        assert_eq!(
            runtime.counterfactual.online_exploration_learner.both_lost,
            1
        );
        assert_eq!(
            runtime
                .counterfactual
                .online_exploration_learner
                .raw_outcomes_discarded,
            2
        );
        assert!(runtime.counterfactual.pending_mirror_checkpoints.is_empty());
    }

    #[test]
    fn multi_horizon_learner_ranks_evidence_without_promoting_a_relative_loser() {
        let mut learner = OnlineExplorationLearner::default();
        let primary = |pnl, return_on_risk| PendingMirrorArmOutcome {
            symbol: "SPY".to_owned(),
            regime: "TREND_UP".to_owned(),
            profile: "BULL_CALL_DEBIT|DEBIT|WIDTH_1|LIQ_9".to_owned(),
            realized_pnl_micros: pnl,
            realized_return_on_risk: return_on_risk,
        };
        let mirror = |pnl, return_on_risk| PendingMirrorArmOutcome {
            symbol: "SPY".to_owned(),
            regime: "TREND_UP".to_owned(),
            profile: "BEAR_CALL_CREDIT|CREDIT|WIDTH_1|LIQ_9".to_owned(),
            realized_pnl_micros: pnl,
            realized_return_on_risk: return_on_risk,
        };

        learner.observe_pair_checkpoint(
            &primary(-5_000_000, -0.05),
            &mirror(-9_000_000, -0.09),
            15,
        );
        learner.observe_pair_checkpoint(&primary(2_000_000, 0.02), &mirror(-6_000_000, -0.06), 30);
        learner.observe_pair_checkpoint(
            &primary(-1_000_000, -0.01),
            &mirror(-2_000_000, -0.02),
            MIRROR_FINAL_HORIZON_SECONDS,
        );

        assert_eq!(learner.pair_checkpoints_completed, 3);
        assert_eq!(learner.pairs_completed, 1);
        assert_eq!(learner.both_lost, 1);
        assert_eq!(learner.primary_profitable, 0);
        assert_eq!(learner.primary_relative_wins, 1);
        assert!(!learner.hierarchical_cells.is_empty());
        assert!(
            learner
                .pair_selection_score(
                    "SPY",
                    "TREND_UP",
                    "BULL_CALL_DEBIT|DEBIT|WIDTH_1|LIQ_9",
                    "BEAR_CALL_CREDIT|CREDIT|WIDTH_1|LIQ_9",
                )
                .is_finite()
        );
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
                lane: CounterfactualLane::Compatibility,
                entry_evidence: CounterfactualEntryEvidence::default(),
                mirror: None,
            }])
            .unwrap();
        let fill_at = opened_at + ChronoDuration::seconds(1);
        for quote in [
            sim_quote_for_entry_gate(&candidate.long_leg().symbol, 1_990_000, 2_000_000, fill_at),
            sim_quote_for_entry_gate(&candidate.short_leg().symbol, 1_000_000, 1_010_000, fill_at),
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
                "remove":[candidate.long_leg().symbol, candidate.short_leg().symbol],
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
            trading_date: NaiveDate::from_ymd_opt(2026, 9, 18).unwrap(),
            state_dir: state_dir.clone(),
            projection_root,
            projection_socket: None,
            persist_projection_files: true,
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
            persist_research_evidence: true,
            position_pins_file: None,
            research_pins_file: None,
            tastycast_state_dir: None,
            wave_state_dir: None,
            wave_activation: None,
            fast_wave_activation: None,
            trade_learner_activation: None,
            trade_learner_shadow: None,
            exploration_policy_file: None,
            research_trade_ledger_file: None,
            strike_model_evidence_file: None,
            skill_matrix_file: None,
            v4_campaign_state_file: None,
            forecast_compatibility_activation: None,
            operator_inbox: None,
            duration_seconds: 0,
            skip_gpu_probe: true,
            debug_heart: None,
            debug_event_clock: false,
            sensor_cache_file: directory.path().join("sensor-cache.json"),
            daily_bars_file: directory.path().join("daily-bars.json"),
            economic_calendar_file: directory.path().join("economic-calendar.json"),
            control_authority: ControlAuthorityArgument::BoundedSim,
            control_intent: ControlIntentArgument::Balanced,
            volatility_report_file: directory.path().join("volatility-report.json"),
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
            trading_date: NaiveDate::from_ymd_opt(2026, 9, 18).unwrap(),
            state_dir: directory.path().join("state"),
            projection_root: directory.path().join("projection"),
            projection_socket: None,
            persist_projection_files: true,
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
            persist_research_evidence: true,
            position_pins_file: None,
            research_pins_file: None,
            tastycast_state_dir: None,
            wave_state_dir: None,
            wave_activation: None,
            fast_wave_activation: None,
            trade_learner_activation: None,
            trade_learner_shadow: None,
            exploration_policy_file: None,
            research_trade_ledger_file: None,
            strike_model_evidence_file: None,
            skill_matrix_file: None,
            v4_campaign_state_file: None,
            forecast_compatibility_activation: None,
            operator_inbox: Some(inbox),
            duration_seconds: 0,
            skip_gpu_probe: true,
            debug_heart: None,
            debug_event_clock: false,
            sensor_cache_file: directory.path().join("sensor-cache.json"),
            daily_bars_file: directory.path().join("daily-bars.json"),
            economic_calendar_file: directory.path().join("economic-calendar.json"),
            control_authority: ControlAuthorityArgument::BoundedSim,
            control_intent: ControlIntentArgument::Balanced,
            volatility_report_file: directory.path().join("volatility-report.json"),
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
            payload: None,
        };
        engine.apply_operator_command(&command, now).unwrap();
        assert!(engine.simulation.new_entries_paused);
        let wrong_run = OperatorCommand {
            command_id: "resume-wrong-run".to_owned(),
            run_id: "stale-run".to_owned(),
            command: "RESUME_NEW_ENTRIES".to_owned(),
            ..command.clone()
        };
        assert!(engine.apply_operator_command(&wrong_run, now).is_err());
        assert!(engine.simulation.new_entries_paused);
        engine.simulation.audit_backpressure_paused = true;
        let resume = OperatorCommand {
            command_id: "resume-1".to_owned(),
            command: "RESUME_NEW_ENTRIES".to_owned(),
            ..command.clone()
        };
        engine.apply_operator_command(&resume, now).unwrap();
        assert!(!engine.simulation.new_entries_paused);
        assert!(engine.simulation.entries_paused());
        engine.flush_fast_warm_evidence().unwrap();
        assert!(!engine.simulation.entries_paused());

        let overlay = OperatorCommand {
            command_id: "overlay-1".to_owned(),
            command: "SET_SIM_OVERLAY".to_owned(),
            reason: "tighten liquidity for the afternoon tape".to_owned(),
            payload: Some(json!({
                "minimumLiquidityScore": 60.0,
                "maximumOpenPositions": 3
            })),
            ..command.clone()
        };
        engine.apply_operator_command(&overlay, now).unwrap();
        assert_eq!(
            engine.simulation.execution_policy.minimum_liquidity_score,
            60.0
        );
        assert_eq!(engine.simulation.execution_policy.maximum_open_positions, 3);
        assert_eq!(
            engine.simulation.forecast_trade_policy.invalidation_marks,
            2
        );

        let trade_overlay = OperatorCommand {
            command_id: "overlay-trade".to_owned(),
            payload: Some(json!({
                "forecastTrade": {
                    "invalidationMarks": 1,
                    "holdFloorSeconds": 90,
                    "profitTargetReturnOnRisk": 0.40
                }
            })),
            ..overlay.clone()
        };
        engine.apply_operator_command(&trade_overlay, now).unwrap();
        assert_eq!(
            engine.simulation.forecast_trade_policy.invalidation_marks,
            1
        );
        assert_eq!(
            engine.simulation.forecast_trade_policy.hold_floor_seconds,
            90
        );
        assert_eq!(
            engine
                .simulation
                .forecast_trade_policy
                .profit_target_return_on_risk,
            0.40
        );
        assert_eq!(
            engine.simulation.execution_policy.maximum_open_positions,
            SimExecutionPolicy::default().maximum_open_positions
        );
        assert!(
            engine
                .simulation
                .execution_overlay
                .as_ref()
                .is_some_and(|item| item.command_id == "overlay-trade")
        );
        let too_loose = OperatorCommand {
            command_id: "overlay-loose".to_owned(),
            payload: Some(json!({ "maximumDailySelectedOrders": 20_000 })),
            ..overlay.clone()
        };
        assert!(engine.apply_operator_command(&too_loose, now).is_err());
        assert_eq!(
            engine
                .simulation
                .execution_policy
                .maximum_daily_selected_orders,
            SIM_MAXIMUM_DAILY_SELECTED_ORDERS
        );
        let clear = OperatorCommand {
            command_id: "overlay-clear".to_owned(),
            command: "CLEAR_SIM_OVERLAY".to_owned(),
            payload: None,
            reason: "restore compiled gates".to_owned(),
            ..overlay.clone()
        };
        engine.apply_operator_command(&clear, now).unwrap();
        assert!(engine.simulation.execution_overlay.is_none());
        assert_eq!(
            engine.simulation.execution_policy.minimum_liquidity_score,
            40.0
        );
        assert_eq!(
            engine.simulation.execution_policy.maximum_open_positions,
            SimExecutionPolicy::default().maximum_open_positions
        );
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
        projection.structure_advice = Some(json!({
            "schemaVersion":1,
            "policyVersion":"TASTYCAST_STRUCTURE_ADVICE_V1",
            "authority":"SHADOW_STRUCTURE_ADVICE_NO_EXECUTION_AUTHORITY",
            "forecastId":projection.prediction_id,
            "horizonSeconds":300,
            "archetype":"MODERATE_BULLISH",
            "advisedKind":"BULL_PUT_CREDIT",
            "alternateKind":"BULL_CALL_DEBIT",
            "gate":"EXPRESSIONS_OPEN",
            "reasonCodes":["STRUCTURE_FROM_SERVED_ARCHETYPE","STRUCTURE_DEFINED_RISK_CREDIT_FIRST"],
            "servedEvidence":{"probabilityUp":0.62,"directionEdge":0.12,"upsideTouch":null,"downsideTouch":null,"regime":"TREND"},
            "v4Notes":[]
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
            .project(
                &projection,
                ForecastCompatibilityPolicy::shadow_v1(),
                None,
                &ForecastTradePolicy::default(),
                None,
            )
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
        surfaces.apply(&test_event(
            "BOUNDED_OPTION_CHAIN_SELECTED",
            json!({
                "underlying":"AMD",
                "contracts":[
                    {"streamer-symbol":".AMD260918C185","underlying-symbol":"AMD","expiration-date":"2026-09-18","days-to-expiration":1,"option-type":"C","strike-price":"185"},
                    {"streamer-symbol":".AMD260918C190","underlying-symbol":"AMD","expiration-date":"2026-09-18","days-to-expiration":1,"option-type":"C","strike-price":"190"},
                    {"streamer-symbol":".AMD260918P180","underlying-symbol":"AMD","expiration-date":"2026-09-18","days-to-expiration":1,"option-type":"P","strike-price":"180"},
                    {"streamer-symbol":".AMD260918P185","underlying-symbol":"AMD","expiration-date":"2026-09-18","days-to-expiration":1,"option-type":"P","strike-price":"185"}
                ]
            }),
        ));
        for (symbol, bid, ask, delta) in [
            (".AMD260918C185", 2.0, 2.1, 0.55),
            (".AMD260918C190", 1.0, 1.1, 0.35),
            (".AMD260918P180", 1.0, 1.1, -0.25),
            (".AMD260918P185", 2.0, 2.1, -0.45),
        ] {
            surfaces.apply(&test_event(
                "MARKET_QUOTE",
                json!({"symbol":symbol,"timestamp_basis":"RECEIVE_TIME_NO_VALID_PROVIDER_TIMESTAMP","fields":{"bidPrice":bid,"askPrice":ask}}),
            ));
            surfaces.apply(&test_event(
                "MARKET_GREEKS",
                json!({"symbol":symbol,"timestamp_basis":"RECEIVE_TIME_NO_VALID_PROVIDER_TIMESTAMP","fields":{"volatility":0.35,"delta":delta,"gamma":0.04,"theta":-0.25,"vega":0.08}}),
            ));
        }
        let expanded = surfaces
            .project(
                &projection,
                ForecastCompatibilityPolicy::shadow_v1(),
                None,
                &ForecastTradePolicy::default(),
                None,
            )
            .expect("accepted live surface must keep the expanded contract set");
        assert_eq!(expanded.contracts.contracts.len(), 4);
        assert!(
            !expanded.simulation_spread_evaluations.is_empty(),
            "accepted names must evaluate directional spreads"
        );
        assert!(
            expanded
                .simulation_spread_evaluations
                .iter()
                .all(|evaluation| matches!(
                    evaluation.candidate.kind,
                    SpreadKind::BullPutCredit | SpreadKind::BullCallDebit
                )),
            "accepted bullish names must not generate opposite-direction families"
        );
        assert!(
            expanded.fast_spread_evaluations.iter().any(|evaluation| {
                matches!(
                    evaluation.candidate.kind,
                    SpreadKind::BearPutDebit | SpreadKind::BearCallCredit
                )
            }),
            "the warm fast magazine must prebuild the opposite directional shelf"
        );
        projection.forecast_acceptance.as_mut().unwrap()["disposition"] = json!("ABSTAIN");
        let abstained = surfaces
            .project(
                &projection,
                ForecastCompatibilityPolicy::shadow_v1(),
                None,
                &ForecastTradePolicy::default(),
                None,
            )
            .unwrap();
        assert!(abstained.strategy_opportunities.is_empty());
        assert!(abstained.spreads.spreads.is_empty());
        assert!(abstained.simulation_spread_evaluations.is_empty());
        assert!(
            !abstained.fast_spread_evaluations.is_empty(),
            "ABSTAIN closes arming and firing, not two-sided warm construction"
        );
        assert_eq!(abstained.contracts.contracts.len(), 4);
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
        assert_eq!(
            projection["failure_attribution"]["entryFriction"]["availableTrades"],
            0
        );
        assert_eq!(
            projection["failure_attribution"]["entryFriction"]["missingTrades"],
            2
        );
        assert_eq!(
            projection["failure_attribution"]["entryFriction"]["historicalCoverageCaveat"],
            "HISTORICAL_ENTRY_FRICTION_NOT_RECORDED"
        );
    }

    #[test]
    fn research_attribution_separates_exit_cause_and_entry_friction() {
        let mut stop = research_trade_for_test("stop", 16, Some(-30_000_000));
        stop.entry_liquidation_return_on_risk = Some(-0.12);
        stop.entry_fees_micros = Some(1_400_000);
        stop.exit_fees_micros = Some(1_000_000);
        stop.entry_slippage_micros = Some(1_000_000);
        stop.entry_round_trip_spread_cost_micros = Some(20_000_000);
        stop.exit_spread_cost_micros = Some(8_000_000);
        let mut target = research_trade_for_test("target", 16, Some(40_000_000));
        target.entry_liquidation_return_on_risk = Some(-0.04);
        let attribution = LiveSimulationRuntime::research_failure_attribution(&[stop, target]);

        assert_eq!(attribution["completedTrades"], 2);
        assert_eq!(attribution["entryFriction"]["availableTrades"], 2);
        assert_eq!(attribution["entryFriction"]["missingTrades"], 0);
        assert_eq!(
            attribution["transactionCosts"]["entryRoundTripSpreadCostMicros"],
            20_000_000
        );
        assert!(
            attribution["byExitCause"]
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row["exitCause"] == "STOP_LOSS" && row["trades"] == 1)
        );
    }

    #[test]
    fn daily_sim_state_preserves_intraday_order_and_loss_caps_across_restart() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("daily-sim-state.json");
        let date = NaiveDate::from_ymd_opt(2026, 9, 18).unwrap();
        let mut writer = ProjectionWriter::default();
        writer
            .write_json(
                &path,
                &DailySimState {
                    schema_version: 1,
                    trading_date: date,
                    selected_orders: 7,
                    filled_orders: 6,
                    closed_pnls: vec![-20_000_000, 8_000_000],
                    updated_at: Utc::now(),
                },
            )
            .unwrap();

        let restored = load_daily_sim_state(&path, date).unwrap().unwrap();
        assert_eq!(restored.selected_orders, 7);
        assert_eq!(restored.closed_pnls.iter().sum::<i64>(), -12_000_000);
        assert!(
            load_daily_sim_state(&path, NaiveDate::from_ymd_opt(2026, 9, 19).unwrap())
                .unwrap()
                .is_none()
        );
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
    fn quiet_range_prior_is_symmetric_causal_and_keeps_escape_risk() {
        let mut projection = serde_json::from_slice::<ReplayUiProjection>(include_bytes!(
            "../../../../ui/public/replay-view.json"
        ))
        .unwrap();
        let decision = Utc.with_ymd_and_hms(2026, 9, 29, 19, 0, 0).unwrap();
        projection.symbol = "SPY".to_owned();
        projection.underlying_price = 700.0;
        projection.decision_timestamp = decision;
        projection.horizon_minutes = Some(5);
        projection.model_version = Some("TASTYCAST_TEST".to_owned());
        projection.forecast = (1..=5)
            .map(|minute| {
                json!({
                    "minute": minute,
                    "p10": 700.0 - f64::from(minute),
                    "p25": 700.0 - f64::from(minute) * 0.5,
                    "p50": 700.0,
                    "p75": 700.0 + f64::from(minute) * 0.5,
                    "p90": 700.0 + f64::from(minute),
                })
            })
            .collect();
        let prediction_id = PredictionId::derived("quiet-range-test");
        let snapshot_id = SnapshotId::derived("quiet-range-test");
        let scenarios =
            range_quiet_scenario_set(&projection, prediction_id, snapshot_id, &BTreeMap::new())
                .unwrap();

        assert_eq!(scenarios.generated_at, decision);
        assert_eq!(scenarios.decision_timestamp, decision);
        assert_eq!(scenarios.paths.len(), 20);
        assert_eq!(
            scenarios.scenario_set_version,
            "quiet_range_conditional_sim_prior_v1"
        );
        assert!(
            (scenarios
                .paths
                .iter()
                .map(|path| path.probability)
                .sum::<f64>()
                - 1.0)
                .abs()
                < 1e-12
        );
        assert_eq!(
            scenarios
                .paths
                .iter()
                .filter(|path| path.scenario_id.contains("PINNED"))
                .count(),
            12
        );
        assert_eq!(
            scenarios
                .paths
                .iter()
                .filter(|path| path.scenario_id.contains("CONTAINED"))
                .count(),
            6
        );
        assert_eq!(
            scenarios
                .paths
                .iter()
                .filter(|path| path.scenario_id.contains("ESCAPE"))
                .count(),
            2
        );
        let terminal_moves = scenarios
            .paths
            .iter()
            .map(|path| {
                path.steps.last().unwrap().underlying_price_micros
                    - dollars_to_micros(projection.underlying_price).unwrap()
            })
            .collect::<Vec<_>>();
        assert!(terminal_moves[0..12].iter().all(|movement| *movement == 0));
        for pair in terminal_moves[12..].chunks_exact(2) {
            assert_eq!(pair[0], -pair[1]);
        }
        assert!(terminal_moves[18].abs() > terminal_moves[12].abs());
        assert!(
            scenarios
                .paths
                .iter()
                .all(|path| path.steps.iter().all(|step| {
                    step.iv_change == 0.0
                        && step.liquidity_regime == "QUIET_RANGE_CONDITIONAL_SIM_PRIOR"
                }))
        );
    }

    #[test]
    fn magazine_pruning_removes_expired_tickets_from_the_authoritative_snapshot() {
        let now = Utc.with_ymd_and_hms(2026, 9, 29, 19, 0, 0).unwrap();
        let make_ticket = |symbol: &str, armed_at: DateTime<Utc>| {
            let candidate = StagedCandidate::new(
                MagazineGenerationId::derived(&format!("generation-{symbol}")),
                tasty6_core::SpreadEvaluationId::derived(&format!("evaluation-{symbol}")),
                SnapshotId::derived(&format!("snapshot-{symbol}")),
                symbol.to_owned(),
                WaveDirection::Up,
                "BULL_CALL_DEBIT".to_owned(),
                vec![ContractLegRef {
                    contract_key: format!("{symbol}-CALL"),
                    quantity: 1,
                    bid_micros: 100_000,
                    ask_micros: 110_000,
                    quote_observed_at: armed_at,
                    greeks_observed_at: armed_at,
                }],
                100_000_000,
                0.10,
                5.0,
                RemainingExcursionCurve::linear(10.0, 300.0),
                true,
                ConsiderSnapshot {
                    gate_decision_id: GateDecisionId::derived(&format!("gate-{symbol}")),
                    passed: true,
                    reason_codes: vec!["CONSIDER_GREEN".to_owned()],
                    evaluated_at: armed_at,
                    policy_version: "TEST".to_owned(),
                    config_hash: ConfigHash("test".to_owned()),
                },
                armed_at,
            );
            let ArmResult::Armed(ticket) =
                arm_candidate(candidate, armed_at, MagazineFreshnessPolicy::default())
            else {
                panic!("fresh test candidate must arm")
            };
            ticket
        };
        let expired = make_ticket("OLD", now - ChronoDuration::seconds(16));
        let live = make_ticket("LIVE", now);
        let mut runtime = FastEntryRuntime {
            magazine: Some(MagazineSnapshot {
                generation_id: MagazineGenerationId::derived("prune-test"),
                built_at: now,
                published_at: now,
                tickets: vec![expired, live],
                staged: Vec::new(),
                blocked: Vec::new(),
                policy_version: MAGAZINE_POLICY_VERSION.to_owned(),
                authority: FAST_WAVE_AUTHORITY.to_owned(),
            }),
            ..FastEntryRuntime::default()
        };

        assert!(prune_expired_fast_tickets(&mut runtime, now));
        let tickets = &runtime.magazine.as_ref().unwrap().tickets;
        assert_eq!(tickets.len(), 1);
        assert_eq!(tickets[0].candidate.symbol, "LIVE");
        assert!(!prune_expired_fast_tickets(&mut runtime, now));
    }

    #[test]
    fn compressed_fast_magazine_evidence_is_lossless_and_integrity_checked() {
        let now = Utc.with_ymd_and_hms(2026, 9, 29, 19, 0, 0).unwrap();
        let magazine = MagazineSnapshot {
            generation_id: MagazineGenerationId::derived("compressed-evidence-test"),
            built_at: now,
            published_at: now,
            tickets: Vec::new(),
            staged: Vec::new(),
            blocked: Vec::new(),
            policy_version: MAGAZINE_POLICY_VERSION.to_owned(),
            authority: FAST_WAVE_AUTHORITY.to_owned(),
        };

        let evidence = compress_fast_magazine_evidence(&magazine).unwrap();
        assert_eq!(evidence.schema_version, 1);
        assert_eq!(evidence.codec, "ZSTD_JSON_BASE64_V1");
        assert_eq!(
            decompress_fast_magazine_evidence(&evidence).unwrap(),
            magazine
        );

        let mut corrupted = evidence;
        corrupted.uncompressed_sha256 = "0".repeat(64);
        assert!(decompress_fast_magazine_evidence(&corrupted).is_err());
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
        projection.volume_history = vec![
            tasty6_replay::UiVolumePoint {
                minute: -0.5,
                volume: 100.0,
                relative_volume: 1.0,
                volume_velocity_z: 0.0,
            },
            tasty6_replay::UiVolumePoint {
                minute: 0.0,
                volume: 200.0,
                relative_volume: 2.0,
                volume_velocity_z: 1.0,
            },
        ];

        align_actual_history_to_forecast(&mut projection, forecast_decision, 100.0);

        assert_eq!(projection.actual.len(), 2);
        assert!((projection.actual[0].minute + 0.25).abs() < 1e-9);
        assert!(projection.actual[1].minute.abs() < f64::EPSILON);
        assert!((projection.actual[1].price - 100.0).abs() < f64::EPSILON);
        assert_eq!(projection.volume_history.len(), 1);
        assert!((projection.volume_history[0].minute + 0.25).abs() < 1e-9);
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
                    schema_version: 1,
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
                    schema_version: 99,
                    trades: vec![research_trade_for_test("unsupported", 16, Some(40_000_000))],
                },
            )
            .unwrap();
        assert!(load_research_trade_archive(&path).is_err());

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

    #[test]
    fn v4_forecast_center_is_research_only_and_cannot_prune() {
        let mut projection = serde_json::from_slice::<ReplayUiProjection>(include_bytes!(
            "../../../../ui/public/replay-view.json"
        ))
        .unwrap();
        projection.symbol = "AMD".to_owned();
        projection.tastycast = None;
        attach_v4_forecast_center(&mut projection, None, None, Utc::now());
        assert!(projection.v4_forecast_center.is_none());
        let matrix = tasty6_tastycast::v4_skill::skill_matrix_artifact(
            Vec::new(),
            "2026-09-19".to_owned(),
            Utc::now(),
        );
        attach_v4_forecast_center(&mut projection, Some(&matrix), None, Utc::now());
        let center = projection.v4_forecast_center.as_ref().unwrap();
        assert_eq!(center["authority"], SKILL_MATRIX_AUTHORITY);
        assert_eq!(center["pruningAuthorized"], false);
        assert_eq!(center["liveTradingAuthority"], "NONE");
        assert_eq!(center["status"], "RESEARCH_ONLY");
        assert_eq!(center["models"].as_array().unwrap().len(), 6);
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
            legs: vec![
                tasty6_options::SpreadLeg {
                    symbol: ".AMD260918C185".to_owned(),
                    side: LegSide::Long,
                    right: OptionRight::Call,
                    strike_micros: 185_000_000,
                    quantity: 1,
                },
                tasty6_options::SpreadLeg {
                    symbol: ".AMD260918C190".to_owned(),
                    side: LegSide::Short,
                    right: OptionRight::Call,
                    strike_micros: 190_000_000,
                    quantity: 1,
                },
            ],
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

    #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
    fn spread_evaluation_for_test(
        candidate: SpreadCandidate,
        expected_pnl_micros: f64,
        probability_target: f64,
        probability_stop: f64,
        expected_return_on_risk: f64,
    ) -> SpreadEvaluation {
        SpreadEvaluation {
            evaluation_id: tasty6_core::SpreadEvaluationId::derived("entry-gate-evaluation"),
            candidate,
            exit_policy_version: FORECAST_TRADE_POLICY_VERSION.to_owned(),
            scenario_set_version: "test".to_owned(),
            scenario_set_id: ScenarioSetId::derived("entry-gate-scenario-set"),
            authority_level: tasty6_core::EvidenceAuthorityLevel::ScenarioEvaluated,
            expected_pnl_micros,
            median_pnl_micros: expected_pnl_micros as i64,
            probability_target,
            probability_stop,
            probability_invalidation: 0.10,
            probability_time_exit: 0.20,
            probability_max_profit: 0.15,
            probability_max_loss: 0.10,
            pnl_quantiles: tasty6_options::PnlQuantiles {
                p05_micros: -100_000_000,
                p25_micros: -20_000_000,
                p50_micros: expected_pnl_micros as i64,
                p75_micros: 40_000_000,
                p95_micros: 80_000_000,
            },
            expected_shortfall_05_micros: -90_000_000.0,
            expected_return_on_risk,
            downside_adjusted_expectancy: None,
            outcomes: Vec::new(),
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
            exit_trigger: pnl_micros.map(|pnl| {
                if pnl > 0 {
                    "PROFIT_TARGET"
                } else {
                    "STOP_LOSS"
                }
                .to_owned()
            }),
            fees_micros: Some(2_000_000),
            entry_fees_micros: None,
            exit_fees_micros: None,
            entry_slippage_micros: None,
            entry_round_trip_spread_cost_micros: None,
            exit_spread_cost_micros: None,
            entry_liquidation_pnl_micros: None,
            entry_liquidation_return_on_risk: None,
            stop_loss_return_on_risk: None,
            loss_protection: None,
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
            wave_id: Some(format!("wave-{id}")),
            trigger_score: Some(1.5),
            trigger_persistence_ms: Some(1_000),
            wave_age_ms: Some(10_000),
            remaining_move_bps: Some(25.0),
            decision_latency_ms: Some(3),
            expected_pnl_micros: Some(12_000_000.0),
            expected_return_on_risk: Some(0.06),
            liquidity_score: Some(0.9),
            fill_uncertainty_micros: Some(1_000_000),
            option_mfe_micros: pnl_micros.map(|pnl| pnl.max(10_000_000)),
            option_mae_micros: pnl_micros.map(|pnl| pnl.min(-5_000_000)),
            maximum_available_option_pnl_micros: Some(20_000_000),
            capture_ratio: pnl_micros.map(|pnl| pnl as f64 / 20_000_000.0),
            exit_mark_age_ms: Some(500),
            source_lag_ms: Some(100),
            template_id: None,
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
