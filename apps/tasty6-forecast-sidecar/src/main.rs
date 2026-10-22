use anyhow::{Context, Result, bail};
use chrono::{DateTime, Datelike, NaiveDate, TimeZone, Timelike, Utc, Weekday};
use clap::{ArgAction, Parser};
use journal::{JournalReader, JournalRecord, JournalWriter};
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tasty6_core::{
    CURRENT_SCHEMA_VERSION, DerivedOrigin, EventEnvelope, EventId, Origin, SessionId,
};
use tasty6_platform::{format_accelerator_status, probe_accelerator_maybe_skipped};
use tasty6_prediction::PriceSample;
use tasty6_tastycast::intelligence::MARKET_STATE_VERSION;
use tasty6_tastycast::v4::{V4_CONTRACT_VERSION, emit_model_forecast_set};
use tasty6_tastycast::v4_skill::{
    SKILL_MATRIX_AUTHORITY, SkillMatrixArtifact, validate_skill_matrix_artifact,
};
use tasty6_tastycast::{
    AdaptiveConformalCalibrator, AdaptiveDirectionCalibrator, AdaptiveFactorResidual,
    AdaptiveModelSkill, BarrierHazardModelArtifact, BarrierRouterArtifact, BarrierSide,
    CROSS_MARKET_CONTEXT_VERSION, CausalFeature, CompetingRiskModelArtifact, CrossMarketContext,
    CrossMarketFeature, FACTOR_RESIDUAL_VERSION, FactorSnapshot, FeatureConditionedHazardArtifact,
    ForecastScore, HorizonForecast, JointPriceIvModelArtifact, MODEL_SKILL_VERSION,
    MarketStateSnapshot, ShadowPathChallenger, SimLearningArtifacts, TastyCastConfig,
    TastyCastError, TastyCastForecast, after_hours_chop_skip, assess_uncertainty,
    attach_barrier_hazard_challenger, attach_barrier_router, attach_barrier_surface,
    attach_competing_risk_challenger, attach_cross_market_context,
    attach_feature_conditioned_hazard, attach_joint_price_iv_challenger, attach_market_state,
    attach_shadow_path_challenger, evaluate_sim_learning, forecast_at_with_skill, score_horizon,
};

const MAX_SAMPLES_PER_SYMBOL: usize = 2_100;
const MAX_RECORDS_PER_SLICE: u64 = 2_000;
const CONFORMAL_VERSION: &str = "TASTYCAST_ADAPTIVE_CONFORMAL_V2";
const MINIMUM_CONFORMAL_SAMPLES: usize = 30;
const MAXIMUM_CONFORMAL_SAMPLES_PER_HORIZON: usize = 512;
const DIRECTION_CALIBRATION_VERSION: &str = "TASTYCAST_DIRECTION_CALIBRATION_V2_PRIOR_DAY_MONOTONE";
const MINIMUM_DIRECTION_SAMPLES: usize = 30;
const MAXIMUM_DIRECTION_SAMPLES_PER_HORIZON: usize = 512;
const MINIMUM_MODEL_SKILL_SAMPLES: usize = 30;
const MAXIMUM_MODEL_SKILL_SAMPLES: usize = 512;

#[derive(Debug, Parser)]
#[command(
    name = "tasty6-forecast-sidecar",
    about = "Read-only causal TastyCast ensemble sidecar"
)]
struct Arguments {
    /// Growing normalized market journal. The sidecar only reads it.
    normalized_journal: PathBuf,
    /// Bounded durable state, forecast journal, and latest projections.
    #[arg(long)]
    state_dir: PathBuf,
    /// Retain forecast/outcome journals. Disable for online RAM-first learning.
    #[arg(long, default_value_t = true, action = ArgAction::Set)]
    persist_evidence: bool,
    /// Optional shared, versioned cross-session calibration state directory.
    #[arg(long)]
    learning_state_dir: Option<PathBuf>,
    /// Optional chronologically trained, shadow-only first-passage hazard challenger.
    #[arg(long)]
    barrier_hazard_model: Option<PathBuf>,
    /// Optional V3.2 feature-conditioned hazard artifact. It is always attached as shadow-only
    /// evidence and cannot grant pruning or execution authority.
    #[arg(long)]
    conditional_hazard_model: Option<PathBuf>,
    /// Optional V3.3 target-first/stop-first/neither challenger artifact.
    #[arg(long)]
    competing_risk_model: Option<PathBuf>,
    /// Optional V3.4 chronologically qualified shadow router artifact.
    #[arg(long)]
    barrier_router: Option<PathBuf>,
    /// Optional V3.5 joint price/IV shadow artifact. Missing required IV features fail closed.
    #[arg(long)]
    joint_price_iv_model: Option<PathBuf>,
    /// Optional prior-day V4 skill matrix. Research evidence only; it cannot route or prune.
    #[arg(long)]
    skill_matrix: Option<PathBuf>,
    /// Optional bounded handoff directory written by temporal/TimesFM/Chronos shadow workers.
    /// Each `<SYMBOL>.json` file contains challenger outputs for one exact decision boundary.
    #[arg(long)]
    path_challenger_dir: Option<PathBuf>,
    /// Allowlisted underlying universe. Option symbols are never inferred into this set.
    #[arg(long)]
    symbols_file: PathBuf,
    /// Atomically published current mover/primary roster from the session engine.
    #[arg(long)]
    focus_file: Option<PathBuf>,
    #[arg(long, default_value = "SPY")]
    primary_symbol: String,
    /// Always-retained causal benchmark/sector context. These features are shadow evidence and do
    /// not receive ensemble weight without a chronologically validated model artifact.
    #[arg(
        long,
        value_delimiter = ',',
        default_value = "SPY,QQQ,IWM,DIA,SMH,SOXX"
    )]
    context_symbols: Vec<String>,
    #[arg(long, default_value_t = 100)]
    max_symbols: usize,
    #[arg(long, default_value_t = 100)]
    poll_interval_ms: u64,
    #[arg(long, default_value_t = 15)]
    decision_interval_seconds: u32,
    /// Zero means run until interrupted.
    #[arg(long, default_value_t = 0)]
    duration_seconds: u64,
    /// Skip Vulkan/wgpu probe. Research sidecar probes by default when built with `--features gpu`.
    #[arg(long, default_value_t = false)]
    skip_gpu_probe: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SidecarStatus {
    schema_version: u16,
    running: bool,
    broker_write_capability: &'static str,
    source_records: u64,
    market_samples: u64,
    forecasts_published: u64,
    model_forecasts_published: u64,
    outcomes_published: u64,
    v4_contract_version: String,
    calibration_observations: usize,
    symbols_with_state: usize,
    symbols_with_forecast: usize,
    active_symbols: Vec<String>,
    context_symbols: Vec<String>,
    last_market_event_at: Option<DateTime<Utc>>,
    last_forecast_at: Option<DateTime<Utc>>,
    generated_at: DateTime<Utc>,
    ensemble_version: String,
    calibration_version: String,
    barrier_challenger_version: Option<String>,
    barrier_challenger_authority: Option<String>,
    conditional_hazard_version: Option<String>,
    competing_risk_version: Option<String>,
    barrier_router_version: Option<String>,
    joint_price_iv_version: Option<String>,
    path_challenger_handoff_enabled: bool,
    skill_matrix_version: Option<String>,
    skill_matrix_authority: Option<String>,
}

struct Sidecar {
    config: TastyCastConfig,
    allowlist: BTreeSet<String>,
    active_symbols: BTreeSet<String>,
    mover_context: BTreeMap<String, MoverContext>,
    context_symbols: BTreeSet<String>,
    primary_symbol: String,
    samples: BTreeMap<String, VecDeque<PriceSample>>,
    iv_contracts: BTreeMap<String, OptionIvContract>,
    iv_samples: BTreeMap<String, VecDeque<OptionIvSample>>,
    last_ticks: BTreeMap<String, i64>,
    latest: BTreeMap<String, TastyCastForecast>,
    journal: Option<JournalWriter>,
    outcome_journal: Option<JournalWriter>,
    model_forecast_journal: Option<JournalWriter>,
    calibration_state_dir: PathBuf,
    pending: BTreeMap<String, VecDeque<PendingHorizon>>,
    conformal: AdaptiveConformalCalibrator,
    direction: AdaptiveDirectionCalibrator,
    skill: AdaptiveModelSkill,
    residual: AdaptiveFactorResidual,
    /// Prior-session snapshot used by the SIM permission lane. Intraday outcomes update
    /// `residual`, but cannot feed back into decisions made in the same session.
    sim_residual: AdaptiveFactorResidual,
    barrier_hazard_model: Option<BarrierHazardModelArtifact>,
    conditional_hazard_model: Option<FeatureConditionedHazardArtifact>,
    competing_risk_model: Option<CompetingRiskModelArtifact>,
    barrier_router: Option<BarrierRouterArtifact>,
    joint_price_iv_model: Option<JointPriceIvModelArtifact>,
    skill_matrix: Option<SkillMatrixArtifact>,
    path_challenger_dir: Option<PathBuf>,
    session_id: Option<SessionId>,
    code_version: String,
    producer_sequence: u64,
    source_records: u64,
    market_samples: u64,
    forecasts_published: u64,
    model_forecasts_published: u64,
    outcomes_published: u64,
    last_market_event_at: Option<DateTime<Utc>>,
    last_forecast_at: Option<DateTime<Utc>>,
}

#[derive(Clone, Copy, Debug)]
struct MoverContext {
    source_timestamp: DateTime<Utc>,
    rank: f64,
    rank_velocity: Option<f64>,
    persistence: f64,
    spread_quality: Option<f64>,
    volume_ratio: Option<f64>,
    realized_volatility_change: Option<f64>,
}

#[derive(Clone)]
struct PendingHorizon {
    forecast_event_id: EventId,
    forecast_id: tasty6_core::PredictionId,
    symbol: String,
    decision_timestamp: DateTime<Utc>,
    source_price: f64,
    source_atm_iv: Option<f64>,
    source_iv_skew: Option<f64>,
    horizon: HorizonForecast,
    path: PendingPathState,
    factor_snapshot: FactorSnapshot,
    raw_expected: f64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum FirstInterquartileTouch {
    Upper,
    Lower,
    SameObservation,
    Neither,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum InterquartileTouchOutcome {
    Both,
    UpperOnly,
    LowerOnly,
    Neither,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum SourceCrossPattern {
    BothDirections,
    AboveOnly,
    BelowOnly,
    Neither,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum ForecastDirectionOutcome {
    Correct,
    Incorrect,
    Flat,
}

#[derive(Clone, Debug)]
struct PendingPathState {
    decision_timestamp: DateTime<Utc>,
    source_price: f64,
    forecast_expected_return: f64,
    upper_price: f64,
    lower_price: f64,
    maximum_price: f64,
    minimum_price: f64,
    last_price: f64,
    sum_squared_log_returns: f64,
    observation_count: u64,
    touched_upper: bool,
    touched_lower: bool,
    first_touch: FirstInterquartileTouch,
    barriers: Vec<PendingBarrierState>,
}

#[derive(Clone, Debug)]
struct PendingBarrierState {
    side: BarrierSide,
    price: f64,
    normalized_distance: f64,
    first_touch_seconds: Option<f64>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct BarrierTouchOutcome {
    side: BarrierSide,
    price: f64,
    normalized_distance: f64,
    touched: bool,
    first_touch_seconds: Option<f64>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ForecastPathOutcome {
    maximum_upside_excursion: f64,
    maximum_downside_excursion: f64,
    maximum_favorable_excursion: f64,
    maximum_adverse_excursion: f64,
    realized_path_volatility: f64,
    observation_count: u64,
    interquartile_touch: InterquartileTouchOutcome,
    first_interquartile_touch: FirstInterquartileTouch,
    source_cross_pattern: SourceCrossPattern,
    terminal_direction: ForecastDirectionOutcome,
    barrier_outcomes: Vec<BarrierTouchOutcome>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ForecastOutcome {
    forecast_id: tasty6_core::PredictionId,
    symbol: String,
    decision_timestamp: DateTime<Utc>,
    horizon_seconds: u32,
    outcome_timestamp: DateTime<Utc>,
    source_price: f64,
    outcome_price: f64,
    realized_return: f64,
    source_atm_iv: Option<f64>,
    outcome_atm_iv: Option<f64>,
    realized_iv_change_points: Option<f64>,
    realized_skew_change: Option<f64>,
    path: ForecastPathOutcome,
    score: ForecastScore,
}

#[derive(Clone, Debug)]
struct OptionIvContract {
    underlying: String,
    right: String,
    strike: f64,
}

#[derive(Clone, Copy, Debug)]
struct OptionIvSample {
    timestamp: DateTime<Utc>,
    volatility: f64,
}

#[derive(Clone, Copy, Debug)]
struct IvState {
    source_timestamp: DateTime<Utc>,
    atm_iv: f64,
    iv_change_60s: Option<f64>,
    skew: Option<f64>,
}

impl PendingPathState {
    fn new(
        source_price: f64,
        decision_timestamp: DateTime<Utc>,
        horizon: &HorizonForecast,
        barrier_surface: Option<&tasty6_tastycast::BarrierSurface>,
    ) -> Self {
        Self {
            decision_timestamp,
            source_price,
            forecast_expected_return: horizon.expected_return,
            upper_price: horizon.price_quantiles.p75,
            lower_price: horizon.price_quantiles.p25,
            maximum_price: source_price,
            minimum_price: source_price,
            last_price: source_price,
            sum_squared_log_returns: 0.0,
            observation_count: 0,
            touched_upper: false,
            touched_lower: false,
            first_touch: FirstInterquartileTouch::Neither,
            barriers: barrier_surface
                .into_iter()
                .flat_map(|surface| &surface.barriers)
                .map(|barrier| PendingBarrierState {
                    side: barrier.side,
                    price: barrier.price,
                    normalized_distance: barrier.normalized_distance,
                    first_touch_seconds: None,
                })
                .collect(),
        }
    }

    fn observe(&mut self, price: f64, observed_at: DateTime<Utc>) {
        if !price.is_finite() || price <= 0.0 {
            return;
        }
        self.maximum_price = self.maximum_price.max(price);
        self.minimum_price = self.minimum_price.min(price);
        let log_return = (price / self.last_price).ln();
        self.sum_squared_log_returns += log_return * log_return;
        self.last_price = price;
        self.observation_count = self.observation_count.saturating_add(1);
        let upper_now = price >= self.upper_price;
        let lower_now = price <= self.lower_price;
        match (
            self.first_touch,
            upper_now && !self.touched_upper,
            lower_now && !self.touched_lower,
        ) {
            (FirstInterquartileTouch::Neither, true, true) => {
                self.first_touch = FirstInterquartileTouch::SameObservation;
            }
            (FirstInterquartileTouch::Neither, true, false) => {
                self.first_touch = FirstInterquartileTouch::Upper;
            }
            (FirstInterquartileTouch::Neither, false, true) => {
                self.first_touch = FirstInterquartileTouch::Lower;
            }
            _ => {}
        }
        self.touched_upper |= upper_now;
        self.touched_lower |= lower_now;
        let elapsed_seconds = observed_at
            .signed_duration_since(self.decision_timestamp)
            .to_std()
            .unwrap_or_default()
            .as_secs_f64();
        for barrier in &mut self.barriers {
            let touched = match barrier.side {
                BarrierSide::Upside => price >= barrier.price,
                BarrierSide::Downside => price <= barrier.price,
            };
            if touched && barrier.first_touch_seconds.is_none() {
                barrier.first_touch_seconds = Some(elapsed_seconds);
            }
        }
    }

    fn finish(&self, outcome_price: f64) -> ForecastPathOutcome {
        let maximum_upside_excursion = (self.maximum_price / self.source_price - 1.0).max(0.0);
        let maximum_downside_excursion = (1.0 - self.minimum_price / self.source_price).max(0.0);
        let bullish = self.forecast_expected_return >= 0.0;
        let terminal_return = outcome_price / self.source_price - 1.0;
        let interquartile_touch = match (self.touched_upper, self.touched_lower) {
            (true, true) => InterquartileTouchOutcome::Both,
            (true, false) => InterquartileTouchOutcome::UpperOnly,
            (false, true) => InterquartileTouchOutcome::LowerOnly,
            (false, false) => InterquartileTouchOutcome::Neither,
        };
        let traded_above = self.maximum_price > self.source_price;
        let traded_below = self.minimum_price < self.source_price;
        let source_cross_pattern = match (traded_above, traded_below) {
            (true, true) => SourceCrossPattern::BothDirections,
            (true, false) => SourceCrossPattern::AboveOnly,
            (false, true) => SourceCrossPattern::BelowOnly,
            (false, false) => SourceCrossPattern::Neither,
        };
        let terminal_direction = if terminal_return.abs() <= f64::EPSILON {
            ForecastDirectionOutcome::Flat
        } else if (terminal_return > 0.0) == bullish {
            ForecastDirectionOutcome::Correct
        } else {
            ForecastDirectionOutcome::Incorrect
        };
        ForecastPathOutcome {
            maximum_upside_excursion,
            maximum_downside_excursion,
            maximum_favorable_excursion: if bullish {
                maximum_upside_excursion
            } else {
                maximum_downside_excursion
            },
            maximum_adverse_excursion: if bullish {
                maximum_downside_excursion
            } else {
                maximum_upside_excursion
            },
            realized_path_volatility: self.sum_squared_log_returns.sqrt(),
            observation_count: self.observation_count,
            interquartile_touch,
            first_interquartile_touch: self.first_touch,
            source_cross_pattern,
            terminal_direction,
            barrier_outcomes: self
                .barriers
                .iter()
                .map(|barrier| BarrierTouchOutcome {
                    side: barrier.side,
                    price: barrier.price,
                    normalized_distance: barrier.normalized_distance,
                    touched: barrier.first_touch_seconds.is_some(),
                    first_touch_seconds: barrier.first_touch_seconds,
                })
                .collect(),
        }
    }
}

impl Sidecar {
    fn new(arguments: &Arguments, allowlist: BTreeSet<String>) -> Result<Self> {
        let config = TastyCastConfig {
            decision_interval_seconds: arguments.decision_interval_seconds,
            calibration_version: CONFORMAL_VERSION.to_owned(),
            ..TastyCastConfig::default()
        };
        config.validate()?;
        fs::create_dir_all(arguments.state_dir.join("latest"))?;
        let calibration_state_dir = arguments
            .learning_state_dir
            .clone()
            .unwrap_or_else(|| arguments.state_dir.clone());
        fs::create_dir_all(&calibration_state_dir)?;
        let conformal = load_conformal_calibrator(&calibration_state_dir)?;
        let direction = load_direction_calibrator(&calibration_state_dir)?;
        let skill = load_model_skill(&calibration_state_dir)?;
        let residual = load_factor_residual(&calibration_state_dir)?;
        let sim_residual = residual.clone();
        let barrier_hazard_model =
            load_barrier_hazard_model(arguments.barrier_hazard_model.as_deref())?;
        let conditional_hazard_model =
            load_conditional_hazard_model(arguments.conditional_hazard_model.as_deref())?;
        let competing_risk_model =
            load_competing_risk_model(arguments.competing_risk_model.as_deref())?;
        let barrier_router = load_barrier_router(arguments.barrier_router.as_deref())?;
        let joint_price_iv_model =
            load_joint_price_iv_model(arguments.joint_price_iv_model.as_deref())?;
        let skill_matrix = load_skill_matrix(arguments.skill_matrix.as_deref())?;
        let primary_symbol = arguments.primary_symbol.trim().to_ascii_uppercase();
        if !allowlist.contains(&primary_symbol) {
            bail!("primary symbol is not in the allowlist")
        }
        let context_symbols = arguments
            .context_symbols
            .iter()
            .map(|symbol| symbol.trim().to_ascii_uppercase())
            .filter(|symbol| !symbol.is_empty())
            .collect::<BTreeSet<_>>();
        if context_symbols.is_empty()
            || context_symbols
                .iter()
                .any(|symbol| !allowlist.contains(symbol))
        {
            bail!("cross-market context symbols must be non-empty allowlisted underlyings")
        }
        Ok(Self {
            config,
            allowlist,
            active_symbols: BTreeSet::from([primary_symbol.clone()]),
            mover_context: BTreeMap::new(),
            context_symbols,
            primary_symbol,
            samples: BTreeMap::new(),
            iv_contracts: BTreeMap::new(),
            iv_samples: BTreeMap::new(),
            last_ticks: BTreeMap::new(),
            latest: BTreeMap::new(),
            journal: arguments
                .persist_evidence
                .then(|| JournalWriter::open_append_only(arguments.state_dir.join("forecasts.t6j")))
                .transpose()?,
            outcome_journal: arguments
                .persist_evidence
                .then(|| {
                    JournalWriter::open_append_only(
                        arguments.state_dir.join("forecast-outcomes.t6j"),
                    )
                })
                .transpose()?,
            model_forecast_journal: arguments
                .persist_evidence
                .then(|| {
                    JournalWriter::open_append_only(arguments.state_dir.join("model-forecasts.t6j"))
                })
                .transpose()?,
            calibration_state_dir,
            pending: BTreeMap::new(),
            conformal,
            direction,
            skill,
            residual,
            sim_residual,
            barrier_hazard_model,
            conditional_hazard_model,
            competing_risk_model,
            barrier_router,
            joint_price_iv_model,
            skill_matrix,
            path_challenger_dir: arguments.path_challenger_dir.clone(),
            session_id: None,
            code_version: executable_code_version(),
            producer_sequence: 0,
            source_records: 0,
            market_samples: 0,
            forecasts_published: 0,
            model_forecasts_published: 0,
            outcomes_published: 0,
            last_market_event_at: None,
            last_forecast_at: None,
        })
    }

    #[allow(clippy::too_many_lines)]
    fn apply(&mut self, event: &EventEnvelope, state_dir: &Path) -> Result<()> {
        self.source_records = self.source_records.saturating_add(1);
        self.session_id.get_or_insert(event.session_id);
        if event.event_type == "BOUNDED_OPTION_CHAIN_SELECTED" {
            self.apply_option_chain(event);
            return Ok(());
        }
        if event.event_type == "OPTION_SUBSCRIPTION_CHANGED"
            && event.payload.get("state").and_then(Value::as_str) == Some("UNSUBSCRIBED")
        {
            if let Some(underlying) = event
                .payload
                .get("underlying_symbol")
                .and_then(Value::as_str)
            {
                self.release_option_context(underlying);
            }
            return Ok(());
        }
        if event.event_type == "MARKET_GREEKS" {
            self.apply_option_greeks(event);
            return Ok(());
        }
        if !matches!(event.event_type.as_str(), "MARKET_QUOTE" | "MARKET_TRADE") {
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
        let forecast_symbol = self.active_symbols.contains(&symbol);
        if !forecast_symbol && !self.context_symbols.contains(&symbol) {
            return Ok(());
        }
        let Some(price) = market_price(event) else {
            return Ok(());
        };
        self.market_samples = self.market_samples.saturating_add(1);
        self.last_market_event_at = Some(event.decision_timestamp);
        self.resolve_outcomes(&symbol, event.decision_timestamp, price)?;
        let second = event.decision_timestamp.timestamp();
        let sample = PriceSample {
            timestamp: event.decision_timestamp,
            price,
            snapshot_id: tasty6_core::SnapshotId::derived(&format!(
                "tastycast-source/{}/{}/{second}",
                event.session_id, symbol
            )),
        };
        {
            let values = self.samples.entry(symbol.clone()).or_default();
            if values
                .back()
                .is_some_and(|prior| prior.timestamp.timestamp() == second)
            {
                values.pop_back();
            }
            values.push_back(sample);
            while values.len() > MAX_SAMPLES_PER_SYMBOL {
                values.pop_front();
            }
        }
        if !forecast_symbol {
            return Ok(());
        }
        let interval = i64::from(self.config.decision_interval_seconds);
        let tick = second.div_euclid(interval) * interval;
        if self.last_ticks.get(&symbol).copied() == Some(tick) {
            return Ok(());
        }
        self.last_ticks.insert(symbol.clone(), tick);
        let decision = Utc
            .timestamp_opt(tick, 0)
            .single()
            .context("invalid decision timestamp")?;
        let contiguous = self
            .samples
            .get(&symbol)
            .into_iter()
            .flatten()
            .cloned()
            .collect::<Vec<_>>();
        if after_hours_chop_skip(&self.config, &contiguous, decision) {
            return Ok(());
        }
        match forecast_at_with_skill(
            &self.config,
            &symbol,
            &contiguous,
            decision,
            Some(&self.skill),
        ) {
            Ok(mut forecast) => {
                let context = cross_market_context(
                    &self.samples,
                    &self.context_symbols,
                    decision,
                    self.config.lookback_seconds,
                );
                attach_cross_market_context(&mut forecast, context)?;
                let iv_state = self.iv_state(&forecast.symbol, forecast.source_price, decision);
                let market_state = market_state_snapshot(
                    &forecast,
                    &self.samples,
                    &self.context_symbols,
                    decision,
                    iv_state,
                    self.mover_context.get(&forecast.symbol),
                );
                if let Err(error) = attach_market_state(&mut forecast, market_state) {
                    eprintln!("TASTYCAST_MARKET_STATE_SKIPPED {error}");
                }
                self.conformal.apply(&mut forecast)?;
                self.direction.apply(&mut forecast)?;
                // V1 factor residuals remain a research learner only. They are updated below from
                // matured outcomes, but cannot rewrite the served probability or expected return;
                // their minute-level correlated samples have not passed a day-block campaign.
                attach_barrier_surface(&mut forecast)?;
                if let Some(model) = self.barrier_hazard_model.as_ref() {
                    // A same-day or future artifact is deliberately ignored. The analytical
                    // baseline remains available while the challenger fails closed to no weight.
                    if let Err(error) = attach_barrier_hazard_challenger(&mut forecast, model)
                        && !matches!(error, TastyCastError::InvalidBarrierModel)
                    {
                        return Err(error.into());
                    }
                }
                if let Some(model) = self.conditional_hazard_model.as_ref()
                    && let Err(error) = attach_feature_conditioned_hazard(&mut forecast, model)
                    && !matches!(
                        error,
                        TastyCastError::InvalidConditionalHazardModel
                            | TastyCastError::InvalidMarketState
                    )
                {
                    return Err(error.into());
                }
                if let Some(model) = self.competing_risk_model.as_ref()
                    && let Err(error) = attach_competing_risk_challenger(&mut forecast, model)
                    && !matches!(error, TastyCastError::InvalidCompetingRiskModel)
                {
                    return Err(error.into());
                }
                if let Some(router) = self.barrier_router.as_ref()
                    && let Err(error) = attach_barrier_router(&mut forecast, router)
                    && !matches!(error, TastyCastError::InvalidBarrierRouter)
                {
                    return Err(error.into());
                }
                if let Some(model) = self.joint_price_iv_model.as_ref()
                    && let Err(error) = attach_joint_price_iv_challenger(&mut forecast, model)
                    && !matches!(
                        error,
                        TastyCastError::InvalidJointPriceIvModel
                            | TastyCastError::InvalidMarketState
                    )
                {
                    return Err(error.into());
                }
                if let Some(directory) = self.path_challenger_dir.as_deref() {
                    for challenger in load_path_challengers(directory, &forecast.symbol)? {
                        // Stale/future/wrong-horizon handoffs are ignored without affecting the
                        // authoritative ensemble. Malformed bounded files remain hard errors.
                        let _ = attach_shadow_path_challenger(&mut forecast, challenger);
                    }
                }
                if let Some(state) = forecast.market_state.as_ref() {
                    forecast.uncertainty_state = Some(assess_uncertainty(&forecast, state));
                }
                forecast.sim_learning = Some(evaluate_sim_learning(
                    &forecast,
                    SimLearningArtifacts {
                        factor_residual: &self.sim_residual,
                        skill_matrix: self.skill_matrix.as_ref(),
                        barrier_evidence_days: self
                            .barrier_hazard_model
                            .as_ref()
                            .map(|model| model.evidence_days),
                        competing_risk_evidence_days: self
                            .competing_risk_model
                            .as_ref()
                            .map(|model| model.evidence_days),
                        joint_price_iv_evidence_days: self
                            .joint_price_iv_model
                            .as_ref()
                            .map(|model| model.evidence_days),
                    },
                ));
                self.publish_forecast(forecast, event.event_id, state_dir)?;
            }
            Err(TastyCastError::InsufficientSamples | TastyCastError::StaleSamples) => {}
            Err(error) => return Err(error.into()),
        }
        Ok(())
    }

    fn apply_option_chain(&mut self, event: &EventEnvelope) {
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
        let mut selected = BTreeMap::new();
        for contract in contracts {
            let Some(symbol) = contract.get("streamer-symbol").and_then(Value::as_str) else {
                continue;
            };
            let Some(right) = contract.get("option-type").and_then(Value::as_str) else {
                continue;
            };
            let Some(strike) = contract
                .get("strike-price")
                .and_then(Value::as_str)
                .and_then(|value| value.parse::<f64>().ok())
            else {
                continue;
            };
            if matches!(right, "C" | "P") && strike.is_finite() && strike > 0.0 {
                selected.insert(
                    symbol.to_owned(),
                    OptionIvContract {
                        underlying: underlying.clone(),
                        right: right.to_owned(),
                        strike,
                    },
                );
            }
        }
        self.iv_contracts.retain(|symbol, contract| {
            contract.underlying != underlying || selected.contains_key(symbol)
        });
        self.iv_contracts.extend(selected);
        self.iv_samples
            .retain(|symbol, _| self.iv_contracts.contains_key(symbol));
    }

    fn release_option_context(&mut self, underlying: &str) {
        let underlying = underlying.to_ascii_uppercase();
        self.iv_contracts
            .retain(|_, contract| contract.underlying != underlying);
        self.iv_samples
            .retain(|symbol, _| self.iv_contracts.contains_key(symbol));
    }

    fn apply_option_greeks(&mut self, event: &EventEnvelope) {
        let Some(symbol) = event.payload.get("symbol").and_then(Value::as_str) else {
            return;
        };
        if !self.iv_contracts.contains_key(symbol) {
            return;
        }
        let Some(volatility) = event
            .payload
            .get("fields")
            .and_then(|fields| value_number(fields, "volatility"))
            .filter(|value| value.is_finite() && *value > 0.0 && *value <= 10.0)
        else {
            return;
        };
        let samples = self.iv_samples.entry(symbol.to_owned()).or_default();
        samples.push_back(OptionIvSample {
            timestamp: event.decision_timestamp,
            volatility,
        });
        while samples.len() > MAX_SAMPLES_PER_SYMBOL {
            samples.pop_front();
        }
    }

    #[allow(clippy::cast_precision_loss)]
    fn iv_state(&self, underlying: &str, spot: f64, decision: DateTime<Utc>) -> Option<IvState> {
        let mut nearest = BTreeMap::<String, (&str, f64)>::new();
        for (symbol, contract) in &self.iv_contracts {
            if contract.underlying != underlying {
                continue;
            }
            let distance = (contract.strike - spot).abs();
            let replace = nearest
                .get(&contract.right)
                .is_none_or(|(_, prior_distance)| distance < *prior_distance);
            if replace {
                nearest.insert(contract.right.clone(), (symbol, distance));
            }
        }
        let selected = nearest
            .values()
            .filter_map(|(symbol, _)| {
                let samples = self.iv_samples.get(*symbol)?;
                let current = samples
                    .iter()
                    .rev()
                    .find(|sample| sample.timestamp <= decision)?;
                let prior_cutoff = decision - chrono::Duration::seconds(60);
                let prior = samples
                    .iter()
                    .rev()
                    .find(|sample| sample.timestamp <= prior_cutoff)
                    .map(|sample| sample.volatility);
                let right = self.iv_contracts.get(*symbol)?.right.clone();
                Some((right, *current, prior))
            })
            .collect::<Vec<_>>();
        if selected.is_empty() {
            return None;
        }
        let atm_iv = selected
            .iter()
            .map(|(_, sample, _)| sample.volatility)
            .sum::<f64>()
            / selected.len() as f64;
        let prior_values = selected
            .iter()
            .filter_map(|(_, _, prior)| *prior)
            .collect::<Vec<_>>();
        let iv_change_60s = (!prior_values.is_empty()).then(|| {
            let prior = prior_values.iter().sum::<f64>() / prior_values.len() as f64;
            (atm_iv - prior) * 100.0
        });
        let call = selected
            .iter()
            .find(|(right, _, _)| right == "C")
            .map(|(_, sample, _)| sample.volatility);
        let put = selected
            .iter()
            .find(|(right, _, _)| right == "P")
            .map(|(_, sample, _)| sample.volatility);
        Some(IvState {
            source_timestamp: selected
                .iter()
                .map(|(_, sample, _)| sample.timestamp)
                .min()?,
            atm_iv,
            iv_change_60s,
            skew: put.zip(call).map(|(put, call)| (put - call) * 100.0),
        })
    }

    fn publish_forecast(
        &mut self,
        forecast: TastyCastForecast,
        cause: EventId,
        state_dir: &Path,
    ) -> Result<()> {
        let session_id = self
            .session_id
            .context("market session identity unavailable")?;
        self.producer_sequence = self.producer_sequence.saturating_add(1);
        let event_id = EventId::derived(&format!("tastycast/{}", forecast.forecast_id));
        let envelope = EventEnvelope {
            event_id,
            event_type: "TASTYCAST_FORECAST".to_owned(),
            schema_version: CURRENT_SCHEMA_VERSION,
            session_id,
            causation_id: Some(cause),
            correlation_id: event_id,
            origin: Origin::Derived(DerivedOrigin {
                producer_component: "tasty6-forecast-sidecar".to_owned(),
                producer_sequence: self.producer_sequence,
            }),
            decision_timestamp: forecast.decision_timestamp,
            config_hash: forecast.config_hash.clone(),
            code_version: self.code_version.clone(),
            payload: compact_forecast_evidence(&forecast)?,
        };
        if let Some(journal) = &mut self.journal {
            journal.append(&JournalRecord::from_event(&envelope)?)?;
        }
        self.publish_model_forecasts(&forecast, cause, session_id)?;
        atomic_json(
            &state_dir
                .join("latest")
                .join(format!("{}.json", forecast.symbol)),
            &forecast,
        )?;
        self.last_forecast_at = Some(forecast.decision_timestamp);
        self.forecasts_published = self.forecasts_published.saturating_add(1);
        let own = trailing_return(
            &self
                .samples
                .get(&forecast.symbol)
                .into_iter()
                .flatten()
                .filter(|sample| sample.timestamp <= forecast.decision_timestamp)
                .collect::<Vec<_>>(),
            forecast.decision_timestamp,
            300,
        );
        let spy = trailing_return(
            &self
                .samples
                .get("SPY")
                .into_iter()
                .flatten()
                .filter(|sample| sample.timestamp <= forecast.decision_timestamp)
                .collect::<Vec<_>>(),
            forecast.decision_timestamp,
            300,
        );
        let snapshot = FactorSnapshot::from_forecast(&forecast, own, spy);
        let pending = self.pending.entry(forecast.symbol.clone()).or_default();
        for horizon in &forecast.horizons {
            pending.push_back(PendingHorizon {
                forecast_event_id: event_id,
                forecast_id: forecast.forecast_id,
                symbol: forecast.symbol.clone(),
                decision_timestamp: forecast.decision_timestamp,
                source_price: forecast.source_price,
                source_atm_iv: forecast
                    .market_state
                    .as_ref()
                    .and_then(|state| state.value("volatility.atm_iv")),
                source_iv_skew: forecast
                    .market_state
                    .as_ref()
                    .and_then(|state| state.value("volatility.skew")),
                horizon: horizon.clone(),
                path: PendingPathState::new(
                    forecast.source_price,
                    forecast.decision_timestamp,
                    horizon,
                    forecast.barrier_surface.as_ref(),
                ),
                factor_snapshot: snapshot.clone(),
                raw_expected: horizon.expected_return,
            });
        }
        self.latest.insert(forecast.symbol.clone(), forecast);
        Ok(())
    }

    fn resolve_outcomes(
        &mut self,
        symbol: &str,
        outcome_timestamp: DateTime<Utc>,
        outcome_price: f64,
    ) -> Result<()> {
        let outcome_iv = self.iv_state(symbol, outcome_price, outcome_timestamp);
        let mut due = Vec::new();
        if let Some(pending) = self.pending.get_mut(symbol) {
            let mut future = VecDeque::with_capacity(pending.len());
            while let Some(item) = pending.pop_front() {
                let mut item = item;
                item.path.observe(outcome_price, outcome_timestamp);
                let target = item.decision_timestamp
                    + chrono::Duration::seconds(i64::from(item.horizon.horizon_seconds));
                if outcome_timestamp >= target {
                    due.push(item);
                } else {
                    future.push_back(item);
                }
            }
            *pending = future;
        }
        let mut calibration_changed = false;
        for item in due {
            let realized_return = outcome_price / item.source_price - 1.0;
            let outcome = ForecastOutcome {
                forecast_id: item.forecast_id,
                symbol: item.symbol.clone(),
                decision_timestamp: item.decision_timestamp,
                horizon_seconds: item.horizon.horizon_seconds,
                outcome_timestamp,
                source_price: item.source_price,
                outcome_price,
                realized_return,
                source_atm_iv: item.source_atm_iv,
                outcome_atm_iv: outcome_iv.map(|state| state.atm_iv),
                realized_iv_change_points: item
                    .source_atm_iv
                    .zip(outcome_iv.map(|state| state.atm_iv))
                    .map(|(source, outcome)| (outcome - source) * 100.0),
                realized_skew_change: item
                    .source_iv_skew
                    .zip(outcome_iv.and_then(|state| state.skew))
                    .map(|(source, outcome)| outcome - source),
                path: item.path.finish(outcome_price),
                score: score_horizon(&item.horizon, realized_return),
            };
            self.producer_sequence = self.producer_sequence.saturating_add(1);
            let event_id = EventId::derived(&format!(
                "tastycast-outcome/{}/{}/{}",
                outcome.forecast_id, outcome.horizon_seconds, outcome_timestamp
            ));
            let envelope = EventEnvelope {
                event_id,
                event_type: "TASTYCAST_FORECAST_OUTCOME".to_owned(),
                schema_version: CURRENT_SCHEMA_VERSION,
                session_id: self
                    .session_id
                    .context("market session identity unavailable")?,
                causation_id: Some(item.forecast_event_id),
                correlation_id: item.forecast_event_id,
                origin: Origin::Derived(DerivedOrigin {
                    producer_component: "tasty6-forecast-sidecar".to_owned(),
                    producer_sequence: self.producer_sequence,
                }),
                decision_timestamp: outcome_timestamp,
                config_hash: self.config.config_hash()?,
                code_version: self.code_version.clone(),
                payload: serde_json::to_value(outcome)?,
            };
            if let Some(journal) = &mut self.outcome_journal {
                journal.append(&JournalRecord::from_event(&envelope)?)?;
            }
            self.conformal.observe(&item.horizon, realized_return)?;
            self.direction.observe(&item.horizon, realized_return)?;
            self.skill.observe(&item.horizon, realized_return)?;
            self.residual
                .observe(&item.factor_snapshot, realized_return - item.raw_expected);
            calibration_changed = true;
            self.outcomes_published = self.outcomes_published.saturating_add(1);
        }
        if calibration_changed {
            atomic_json(
                &self
                    .calibration_state_dir
                    .join("adaptive-conformal-state.json"),
                &self.conformal,
            )?;
            atomic_json(
                &self
                    .calibration_state_dir
                    .join("adaptive-direction-state.json"),
                &self.direction,
            )?;
            atomic_json(
                &self.calibration_state_dir.join("adaptive-model-skill.json"),
                &self.skill,
            )?;
            atomic_json(
                &self.calibration_state_dir.join("factor-residual-v1.json"),
                &self.residual,
            )?;
        }
        Ok(())
    }

    fn publish_model_forecasts(
        &mut self,
        forecast: &TastyCastForecast,
        cause: EventId,
        session_id: SessionId,
    ) -> Result<()> {
        let set = emit_model_forecast_set(forecast)?;
        self.producer_sequence = self.producer_sequence.saturating_add(1);
        let event_id = EventId::derived(&format!("tastycast-v4/{}", forecast.forecast_id));
        let envelope = EventEnvelope {
            event_id,
            event_type: "TASTYCAST_MODEL_FORECAST".to_owned(),
            schema_version: CURRENT_SCHEMA_VERSION,
            session_id,
            causation_id: Some(cause),
            correlation_id: event_id,
            origin: Origin::Derived(DerivedOrigin {
                producer_component: "tasty6-forecast-sidecar".to_owned(),
                producer_sequence: self.producer_sequence,
            }),
            decision_timestamp: forecast.decision_timestamp,
            config_hash: forecast.config_hash.clone(),
            code_version: self.code_version.clone(),
            payload: serde_json::to_value(&set)?,
        };
        if let Some(journal) = &mut self.model_forecast_journal {
            journal.append(&JournalRecord::from_event(&envelope)?)?;
        }
        self.model_forecasts_published = self
            .model_forecasts_published
            .saturating_add(u64::try_from(set.forecasts.len()).unwrap_or(0));
        Ok(())
    }

    fn status(&self, running: bool) -> SidecarStatus {
        SidecarStatus {
            schema_version: 1,
            running,
            broker_write_capability: "NONE",
            source_records: self.source_records,
            market_samples: self.market_samples,
            forecasts_published: self.forecasts_published,
            model_forecasts_published: self.model_forecasts_published,
            outcomes_published: self.outcomes_published,
            v4_contract_version: V4_CONTRACT_VERSION.to_owned(),
            calibration_observations: self.conformal.total_observations(),
            symbols_with_state: self.samples.len(),
            symbols_with_forecast: self.latest.len(),
            active_symbols: self.active_symbols.iter().cloned().collect(),
            context_symbols: self.context_symbols.iter().cloned().collect(),
            last_market_event_at: self.last_market_event_at,
            last_forecast_at: self.last_forecast_at,
            generated_at: Utc::now(),
            ensemble_version: self.config.ensemble_version.clone(),
            calibration_version: self.config.calibration_version.clone(),
            barrier_challenger_version: self
                .barrier_hazard_model
                .as_ref()
                .map(|model| model.model_version.clone()),
            barrier_challenger_authority: self
                .barrier_hazard_model
                .as_ref()
                .map(|model| model.authority.clone()),
            conditional_hazard_version: self
                .conditional_hazard_model
                .as_ref()
                .map(|model| model.model_version.clone()),
            competing_risk_version: self
                .competing_risk_model
                .as_ref()
                .map(|model| model.model_version.clone()),
            barrier_router_version: self
                .barrier_router
                .as_ref()
                .map(|model| model.router_version.clone()),
            joint_price_iv_version: self
                .joint_price_iv_model
                .as_ref()
                .map(|model| model.model_version.clone()),
            path_challenger_handoff_enabled: self.path_challenger_dir.is_some(),
            skill_matrix_version: self
                .skill_matrix
                .as_ref()
                .map(|artifact| artifact.version.clone()),
            skill_matrix_authority: self
                .skill_matrix
                .as_ref()
                .map(|artifact| artifact.authority.clone()),
        }
    }

    fn refresh_focus(&mut self, path: Option<&Path>) -> Result<()> {
        let Some(path) = path else {
            return Ok(());
        };
        let Ok(bytes) = fs::read(path) else {
            return Ok(());
        };
        let value: Value = serde_json::from_slice(&bytes)?;
        let generated_at = value
            .get("generatedAt")
            .and_then(Value::as_str)
            .and_then(|text| DateTime::parse_from_rfc3339(text).ok())
            .map(|timestamp| timestamp.with_timezone(&Utc));
        let mut active = value
            .get("symbols")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_ascii_uppercase)
            .filter(|symbol| self.allowlist.contains(symbol))
            .collect::<BTreeSet<_>>();
        active.insert(self.primary_symbol.clone());
        let mut mover_context = BTreeMap::new();
        if let Some(source_timestamp) = generated_at {
            for mover in value
                .get("movers")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let Some(symbol) = mover
                    .get("symbol")
                    .and_then(Value::as_str)
                    .map(str::to_ascii_uppercase)
                    .filter(|symbol| self.allowlist.contains(symbol))
                else {
                    continue;
                };
                let Some(rank) = mover.get("rank").and_then(Value::as_f64) else {
                    continue;
                };
                mover_context.insert(
                    symbol,
                    MoverContext {
                        source_timestamp,
                        rank,
                        rank_velocity: mover.get("rankVelocity").and_then(Value::as_f64),
                        persistence: mover
                            .get("rankPersistence")
                            .and_then(Value::as_f64)
                            .unwrap_or_default(),
                        spread_quality: mover.get("spreadQuality").and_then(Value::as_f64),
                        volume_ratio: mover.get("volumeRatio").and_then(Value::as_f64),
                        realized_volatility_change: mover
                            .get("realizedVolatilityChange")
                            .and_then(Value::as_f64),
                    },
                );
            }
        }
        self.active_symbols = active;
        self.mover_context = mover_context;
        Ok(())
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let arguments = Arguments::parse();
    validate_arguments(&arguments)?;
    let allowlist = load_symbols(&arguments.symbols_file, arguments.max_symbols)?;
    let mut sidecar = Sidecar::new(&arguments, allowlist)?;
    let mut reader = JournalReader::open_streaming(&arguments.normalized_journal)?;
    let started = Instant::now();
    let shutdown = tokio::signal::ctrl_c();
    tokio::pin!(shutdown);
    let accelerator = probe_accelerator_maybe_skipped(arguments.skip_gpu_probe);
    println!("{}", format_accelerator_status(&accelerator));
    println!("TASTYCAST        LIVE_READ_ONLY");
    println!(
        "SOURCE           {}",
        arguments.normalized_journal.display()
    );
    println!("STATE            {}", arguments.state_dir.display());
    println!(
        "EVIDENCE_MODE    {}",
        if arguments.persist_evidence {
            "DURABLE_JOURNALS"
        } else {
            "ONLINE_RAM_ONLY"
        }
    );
    println!("BROKER_WRITE     NONE");
    loop {
        sidecar.refresh_focus(arguments.focus_file.as_deref())?;
        let mut consumed = 0;
        while consumed < MAX_RECORDS_PER_SLICE
            && let Some(record) = reader.read_next_available()?
        {
            sidecar.apply(&record.to_event()?, &arguments.state_dir)?;
            consumed += 1;
        }
        atomic_json(
            &arguments.state_dir.join("status.json"),
            &sidecar.status(true),
        )?;
        if arguments.duration_seconds > 0
            && started.elapsed() >= Duration::from_secs(arguments.duration_seconds)
        {
            break;
        }
        if consumed == 0 {
            tokio::select! {
                result = &mut shutdown => {
                    result.context("could not receive shutdown signal")?;
                    break;
                }
                () = tokio::time::sleep(Duration::from_millis(arguments.poll_interval_ms)) => {}
            }
        }
    }
    atomic_json(
        &arguments.state_dir.join("status.json"),
        &sidecar.status(false),
    )?;
    println!("TASTYCAST_STOPPED CLEANLY");
    Ok(())
}

fn compact_forecast_evidence(forecast: &TastyCastForecast) -> Result<Value> {
    let mut value = serde_json::to_value(forecast)?;
    if let Some(horizons) = value.get_mut("horizons").and_then(Value::as_array_mut) {
        for horizon in horizons {
            if let Some(object) = horizon.as_object_mut() {
                // The UI curve is deterministically reconstructed from terminal quantiles. Keep it
                // in `latest/`, but do not repeat six derived path points in every immutable event.
                object.remove("path");
                object.remove("priceQuantiles");
            }
        }
    }
    Ok(value)
}

fn load_conformal_calibrator(state_dir: &Path) -> Result<AdaptiveConformalCalibrator> {
    let path = state_dir.join("adaptive-conformal-state.json");
    if !path.exists() {
        return AdaptiveConformalCalibrator::new(
            CONFORMAL_VERSION,
            MINIMUM_CONFORMAL_SAMPLES,
            MAXIMUM_CONFORMAL_SAMPLES_PER_HORIZON,
        )
        .map_err(Into::into);
    }
    let calibrator: AdaptiveConformalCalibrator = serde_json::from_slice(
        &fs::read(&path)
            .with_context(|| format!("could not read conformal state {}", path.display()))?,
    )
    .with_context(|| format!("invalid conformal state {}", path.display()))?;
    calibrator.validate()?;
    if calibrator.version != CONFORMAL_VERSION
        || calibrator.minimum_samples != MINIMUM_CONFORMAL_SAMPLES
        || calibrator.maximum_samples_per_horizon != MAXIMUM_CONFORMAL_SAMPLES_PER_HORIZON
    {
        bail!("persisted conformal state policy does not match the running sidecar")
    }
    Ok(calibrator)
}

fn load_direction_calibrator(state_dir: &Path) -> Result<AdaptiveDirectionCalibrator> {
    let path = state_dir.join("adaptive-direction-state.json");
    if !path.exists() {
        return AdaptiveDirectionCalibrator::new(
            DIRECTION_CALIBRATION_VERSION,
            MINIMUM_DIRECTION_SAMPLES,
            MAXIMUM_DIRECTION_SAMPLES_PER_HORIZON,
        )
        .map_err(Into::into);
    }
    let calibrator: AdaptiveDirectionCalibrator = serde_json::from_slice(
        &fs::read(&path)
            .with_context(|| format!("could not read direction state {}", path.display()))?,
    )
    .with_context(|| format!("invalid direction state {}", path.display()))?;
    calibrator.validate()?;
    if calibrator.version != DIRECTION_CALIBRATION_VERSION
        || calibrator.minimum_samples != MINIMUM_DIRECTION_SAMPLES
        || calibrator.maximum_samples_per_horizon != MAXIMUM_DIRECTION_SAMPLES_PER_HORIZON
    {
        return AdaptiveDirectionCalibrator::new(
            DIRECTION_CALIBRATION_VERSION,
            MINIMUM_DIRECTION_SAMPLES,
            MAXIMUM_DIRECTION_SAMPLES_PER_HORIZON,
        )
        .map_err(Into::into);
    }
    Ok(calibrator)
}

fn load_model_skill(state_dir: &Path) -> Result<AdaptiveModelSkill> {
    let path = state_dir.join("adaptive-model-skill.json");
    if !path.exists() {
        return AdaptiveModelSkill::new(
            MODEL_SKILL_VERSION,
            MINIMUM_MODEL_SKILL_SAMPLES,
            MAXIMUM_MODEL_SKILL_SAMPLES,
        )
        .map_err(Into::into);
    }
    let skill: AdaptiveModelSkill = serde_json::from_slice(
        &fs::read(&path)
            .with_context(|| format!("could not read model skill {}", path.display()))?,
    )
    .with_context(|| format!("invalid model skill {}", path.display()))?;
    skill.validate()?;
    if skill.version != MODEL_SKILL_VERSION
        || skill.minimum_samples != MINIMUM_MODEL_SKILL_SAMPLES
        || skill.maximum_samples_per_key != MAXIMUM_MODEL_SKILL_SAMPLES
    {
        return AdaptiveModelSkill::new(
            MODEL_SKILL_VERSION,
            MINIMUM_MODEL_SKILL_SAMPLES,
            MAXIMUM_MODEL_SKILL_SAMPLES,
        )
        .map_err(Into::into);
    }
    Ok(skill)
}

fn load_factor_residual(state_dir: &Path) -> Result<AdaptiveFactorResidual> {
    let path = state_dir.join("factor-residual-v1.json");
    if !path.exists() {
        return Ok(AdaptiveFactorResidual::new());
    }
    let residual: AdaptiveFactorResidual = serde_json::from_slice(
        &fs::read(&path)
            .with_context(|| format!("could not read factor residual {}", path.display()))?,
    )
    .with_context(|| format!("invalid factor residual {}", path.display()))?;
    if residual.version != FACTOR_RESIDUAL_VERSION {
        return Ok(AdaptiveFactorResidual::new());
    }
    Ok(residual)
}

fn load_barrier_hazard_model(path: Option<&Path>) -> Result<Option<BarrierHazardModelArtifact>> {
    let Some(path) = path.filter(|path| path.is_file()) else {
        return Ok(None);
    };
    let metadata = fs::metadata(path)?;
    if !metadata.is_file() || metadata.len() > 16 * 1024 * 1024 {
        bail!("barrier hazard model is not a bounded regular file")
    }
    let model = serde_json::from_slice(&fs::read(path)?)
        .with_context(|| format!("invalid barrier hazard model {}", path.display()))?;
    Ok(Some(model))
}

fn load_conditional_hazard_model(
    path: Option<&Path>,
) -> Result<Option<FeatureConditionedHazardArtifact>> {
    let Some(path) = path.filter(|path| path.is_file()) else {
        return Ok(None);
    };
    let metadata = fs::metadata(path)?;
    if !metadata.is_file() || metadata.len() > 16 * 1024 * 1024 {
        bail!("conditional hazard model is not a bounded regular file")
    }
    let model = serde_json::from_slice(&fs::read(path)?)
        .with_context(|| format!("invalid conditional hazard model {}", path.display()))?;
    Ok(Some(model))
}

fn load_competing_risk_model(path: Option<&Path>) -> Result<Option<CompetingRiskModelArtifact>> {
    let Some(path) = path.filter(|path| path.is_file()) else {
        return Ok(None);
    };
    let metadata = fs::metadata(path)?;
    if !metadata.is_file() || metadata.len() > 16 * 1024 * 1024 {
        bail!("competing-risk model is not a bounded regular file")
    }
    let model = serde_json::from_slice(&fs::read(path)?)
        .with_context(|| format!("invalid competing-risk model {}", path.display()))?;
    Ok(Some(model))
}

fn load_barrier_router(path: Option<&Path>) -> Result<Option<BarrierRouterArtifact>> {
    let Some(path) = path.filter(|path| path.is_file()) else {
        return Ok(None);
    };
    let metadata = fs::metadata(path)?;
    if !metadata.is_file() || metadata.len() > 16 * 1024 * 1024 {
        bail!("barrier router is not a bounded regular file")
    }
    let model = serde_json::from_slice(&fs::read(path)?)
        .with_context(|| format!("invalid barrier router {}", path.display()))?;
    Ok(Some(model))
}

fn load_joint_price_iv_model(path: Option<&Path>) -> Result<Option<JointPriceIvModelArtifact>> {
    let Some(path) = path.filter(|path| path.is_file()) else {
        return Ok(None);
    };
    let metadata = fs::metadata(path)?;
    if !metadata.is_file() || metadata.len() > 16 * 1024 * 1024 {
        bail!("joint price/IV model is not a bounded regular file")
    }
    let model = serde_json::from_slice(&fs::read(path)?)
        .with_context(|| format!("invalid joint price/IV model {}", path.display()))?;
    Ok(Some(model))
}

fn load_skill_matrix(path: Option<&Path>) -> Result<Option<SkillMatrixArtifact>> {
    let Some(path) = path.filter(|path| path.is_file()) else {
        return Ok(None);
    };
    let metadata = fs::metadata(path)?;
    if !metadata.is_file() || metadata.len() > 16 * 1024 * 1024 {
        bail!("skill matrix is not a bounded regular file")
    }
    let artifact: SkillMatrixArtifact = serde_json::from_slice(&fs::read(path)?)
        .with_context(|| format!("invalid skill matrix {}", path.display()))?;
    if artifact.authority != SKILL_MATRIX_AUTHORITY || artifact.status != "RESEARCH_ONLY" {
        bail!("skill matrix is not research-only and cannot be loaded")
    }
    if validate_skill_matrix_artifact(&artifact, Utc::now().date_naive()).is_err() {
        return Ok(None);
    }
    Ok(Some(artifact))
}

fn load_path_challengers(directory: &Path, symbol: &str) -> Result<Vec<ShadowPathChallenger>> {
    if !symbol
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
    {
        return Ok(Vec::new());
    }
    let path = directory.join(format!("{symbol}.json"));
    let Ok(metadata) = fs::metadata(&path) else {
        return Ok(Vec::new());
    };
    if !metadata.is_file() || metadata.len() > 4 * 1024 * 1024 {
        bail!("path challenger handoff is not a bounded regular file")
    }
    let value: Value = serde_json::from_slice(&fs::read(&path)?)
        .with_context(|| format!("invalid path challenger handoff {}", path.display()))?;
    let challengers = value.get("challengers").cloned().unwrap_or(value);
    serde_json::from_value(challengers)
        .with_context(|| format!("invalid path challenger records {}", path.display()))
}

fn validate_arguments(arguments: &Arguments) -> Result<()> {
    if !arguments.normalized_journal.is_file()
        || !arguments.symbols_file.is_file()
        || !(1..=500).contains(&arguments.max_symbols)
        || !(50..=5_000).contains(&arguments.poll_interval_ms)
        || arguments.decision_interval_seconds == 0
    {
        bail!("invalid bounded sidecar configuration")
    }
    Ok(())
}

fn load_symbols(path: &Path, maximum: usize) -> Result<BTreeSet<String>> {
    let contents = fs::read_to_string(path)?;
    let mut symbols = BTreeSet::new();
    for line in contents.lines() {
        let content = line.split_once('#').map_or(line, |(prefix, _)| prefix);
        for token in content.split_whitespace() {
            let symbol = token.trim().to_ascii_uppercase();
            if !symbol.is_empty() {
                symbols.insert(symbol);
            }
            if symbols.len() == maximum {
                return Ok(symbols);
            }
        }
    }
    if symbols.is_empty() {
        bail!("symbol allowlist is empty")
    }
    Ok(symbols)
}

fn cross_market_context(
    samples: &BTreeMap<String, VecDeque<PriceSample>>,
    context_symbols: &BTreeSet<String>,
    decision_timestamp: DateTime<Utc>,
    maximum_lookback_seconds: u32,
) -> CrossMarketContext {
    let features = context_symbols
        .iter()
        .filter_map(|symbol| {
            let causal = samples
                .get(symbol)?
                .iter()
                .filter(|sample| sample.timestamp <= decision_timestamp)
                .filter(|sample| {
                    decision_timestamp
                        .signed_duration_since(sample.timestamp)
                        .num_seconds()
                        <= i64::from(maximum_lookback_seconds)
                })
                .collect::<Vec<_>>();
            let latest = causal.last()?;
            let source_age_ms = u64::try_from(
                decision_timestamp
                    .signed_duration_since(latest.timestamp)
                    .num_milliseconds()
                    .max(0),
            )
            .unwrap_or(u64::MAX);
            Some(CrossMarketFeature {
                symbol: symbol.clone(),
                source_timestamp: latest.timestamp,
                source_age_ms,
                source_price: latest.price,
                return_60_seconds: trailing_return(&causal, decision_timestamp, 60),
                return_300_seconds: trailing_return(&causal, decision_timestamp, 300),
                realized_volatility_60_seconds: trailing_realized_volatility(
                    &causal,
                    decision_timestamp,
                    60,
                ),
            })
        })
        .collect();
    CrossMarketContext {
        version: CROSS_MARKET_CONTEXT_VERSION.to_owned(),
        features,
    }
}

#[allow(clippy::too_many_lines)]
fn market_state_snapshot(
    forecast: &TastyCastForecast,
    samples: &BTreeMap<String, VecDeque<PriceSample>>,
    context_symbols: &BTreeSet<String>,
    decision_timestamp: DateTime<Utc>,
    iv_state: Option<IvState>,
    mover_context: Option<&MoverContext>,
) -> MarketStateSnapshot {
    let mut features = Vec::new();
    let symbol_samples = samples
        .get(&forecast.symbol)
        .into_iter()
        .flatten()
        .filter(|sample| sample.timestamp <= decision_timestamp)
        .collect::<Vec<_>>();
    let symbol_timestamp = symbol_samples
        .last()
        .map_or(decision_timestamp, |sample| sample.timestamp);
    let mut push = |name: &str, value: Option<f64>, source_timestamp: DateTime<Utc>| {
        // Focus/mover files stamp `generatedAt` at publication, which can be after the 15s
        // decision tick. Future-dated features fail snapshot validation and used to kill the
        // sidecar. Treat them as missing at this decision instead of leaking later evidence.
        let (value, source_timestamp) = if source_timestamp > decision_timestamp {
            (None, decision_timestamp)
        } else {
            (value, source_timestamp)
        };
        features.push(CausalFeature {
            name: name.to_owned(),
            value,
            source_timestamp,
            source_age_ms: u64::try_from(
                decision_timestamp
                    .signed_duration_since(source_timestamp)
                    .num_milliseconds()
                    .max(0),
            )
            .unwrap_or(u64::MAX),
        });
    };
    let return_30 = trailing_return(&symbol_samples, decision_timestamp, 30);
    let return_60 = trailing_return(&symbol_samples, decision_timestamp, 60);
    let return_300 = trailing_return(&symbol_samples, decision_timestamp, 300);
    let prior_return_30 = trailing_window_return(&symbol_samples, decision_timestamp, 60, 30);
    push("symbol.return_30s", return_30, symbol_timestamp);
    push("symbol.return_60s", return_60, symbol_timestamp);
    push("symbol.return_300s", return_300, symbol_timestamp);
    push(
        "symbol.velocity_60s",
        return_60.map(|value| value / 60.0),
        symbol_timestamp,
    );
    push(
        "symbol.acceleration_30s",
        return_30
            .zip(prior_return_30)
            .map(|(recent, prior)| recent - prior),
        symbol_timestamp,
    );
    push(
        "symbol.realized_volatility_60s",
        trailing_realized_volatility(&symbol_samples, decision_timestamp, 60),
        symbol_timestamp,
    );
    push(
        "forecast.regime_confidence",
        Some(forecast.regime_confidence),
        decision_timestamp,
    );
    push(
        "forecast.direction_agreement",
        forecast
            .horizon(300)
            .or_else(|| forecast.horizons.first())
            .map(|horizon| horizon.direction_agreement),
        decision_timestamp,
    );
    push(
        "session.minutes_since_regular_open",
        session_minutes_since_regular_open(decision_timestamp),
        decision_timestamp,
    );
    // The current normalized underlying stream does not carry these values. Preserve explicit
    // missingness rather than manufacturing zeros.
    for name in [
        "symbol.volume_acceleration",
        "symbol.vwap_distance",
        "symbol.session_range_location",
        "volatility.vix_return_60s",
    ] {
        push(name, None, decision_timestamp);
    }
    let mover_timestamp = mover_context.map_or(decision_timestamp, |state| state.source_timestamp);
    push(
        "symbol.relative_volume",
        mover_context.and_then(|state| state.volume_ratio),
        mover_timestamp,
    );
    push(
        "symbol.realized_volatility_change",
        mover_context.and_then(|state| state.realized_volatility_change),
        mover_timestamp,
    );
    push(
        "mover.rank",
        mover_context.map(|state| state.rank),
        mover_timestamp,
    );
    push(
        "mover.rank_velocity",
        mover_context.and_then(|state| state.rank_velocity),
        mover_timestamp,
    );
    push(
        "mover.persistence",
        mover_context.map(|state| state.persistence),
        mover_timestamp,
    );
    push(
        "mover.spread_quality",
        mover_context.and_then(|state| state.spread_quality),
        mover_timestamp,
    );
    push(
        "volatility.atm_iv",
        iv_state.map(|state| state.atm_iv),
        iv_state.map_or(decision_timestamp, |state| state.source_timestamp),
    );
    push(
        "volatility.iv_change_60s",
        iv_state.and_then(|state| state.iv_change_60s),
        iv_state.map_or(decision_timestamp, |state| state.source_timestamp),
    );
    push(
        "volatility.skew",
        iv_state.and_then(|state| state.skew),
        iv_state.map_or(decision_timestamp, |state| state.source_timestamp),
    );
    for context_symbol in context_symbols {
        let causal = samples
            .get(context_symbol)
            .into_iter()
            .flatten()
            .filter(|sample| sample.timestamp <= decision_timestamp)
            .collect::<Vec<_>>();
        let source_timestamp = causal
            .last()
            .map_or(decision_timestamp, |sample| sample.timestamp);
        let prefix = format!("context.{}", context_symbol.to_ascii_lowercase());
        push(
            &format!("{prefix}.return_60s"),
            trailing_return(&causal, decision_timestamp, 60),
            source_timestamp,
        );
        push(
            &format!("{prefix}.return_300s"),
            trailing_return(&causal, decision_timestamp, 300),
            source_timestamp,
        );
        push(
            &format!("{prefix}.realized_volatility_60s"),
            trailing_realized_volatility(&causal, decision_timestamp, 60),
            source_timestamp,
        );
    }
    features.sort_by(|left, right| left.name.cmp(&right.name));
    MarketStateSnapshot {
        version: MARKET_STATE_VERSION.to_owned(),
        decision_timestamp,
        features,
    }
}

fn trailing_window_return(
    samples: &[&PriceSample],
    decision_timestamp: DateTime<Utc>,
    end_seconds_ago: i64,
    width_seconds: i64,
) -> Option<f64> {
    let end = decision_timestamp - chrono::Duration::seconds(end_seconds_ago - width_seconds);
    let start = decision_timestamp - chrono::Duration::seconds(end_seconds_ago);
    let start_price = samples
        .iter()
        .rev()
        .find(|sample| sample.timestamp <= start)
        .map(|sample| sample.price)?;
    let end_price = samples
        .iter()
        .rev()
        .find(|sample| sample.timestamp <= end)
        .map(|sample| sample.price)?;
    (start_price > 0.0).then_some(end_price / start_price - 1.0)
}

fn session_minutes_since_regular_open(timestamp: DateTime<Utc>) -> Option<f64> {
    let utc_minutes = i32::try_from(timestamp.hour() * 60 + timestamp.minute()).ok()?;
    let eastern_minutes =
        (utc_minutes + eastern_utc_offset_hours(timestamp.date_naive()) * 60).rem_euclid(1_440);
    Some(f64::from(eastern_minutes - 570))
}

fn eastern_utc_offset_hours(date: NaiveDate) -> i32 {
    let second_sunday_march = nth_sunday(date.year(), 3, 2);
    let first_sunday_november = nth_sunday(date.year(), 11, 1);
    if date >= second_sunday_march && date < first_sunday_november {
        -4
    } else {
        -5
    }
}

fn nth_sunday(year: i32, month: u32, occurrence: u32) -> NaiveDate {
    let first = NaiveDate::from_ymd_opt(year, month, 1).expect("valid calendar month");
    let days_until_sunday = match first.weekday() {
        Weekday::Sun => 0,
        weekday => 7 - weekday.num_days_from_sunday(),
    };
    let day = 1 + days_until_sunday + 7 * occurrence.saturating_sub(1);
    NaiveDate::from_ymd_opt(year, month, day).expect("valid US DST transition")
}

fn trailing_return(
    samples: &[&PriceSample],
    decision_timestamp: DateTime<Utc>,
    seconds: i64,
) -> Option<f64> {
    let start = decision_timestamp - chrono::Duration::seconds(seconds);
    let window = samples
        .iter()
        .copied()
        .filter(|sample| sample.timestamp >= start)
        .collect::<Vec<_>>();
    let first = window.first()?;
    let last = window.last()?;
    (window.len() >= 2).then_some(last.price / first.price - 1.0)
}

fn trailing_realized_volatility(
    samples: &[&PriceSample],
    decision_timestamp: DateTime<Utc>,
    seconds: i64,
) -> Option<f64> {
    let start = decision_timestamp - chrono::Duration::seconds(seconds);
    let returns = samples
        .iter()
        .copied()
        .filter(|sample| sample.timestamp >= start)
        .collect::<Vec<_>>()
        .windows(2)
        .map(|pair| (pair[1].price / pair[0].price).ln())
        .collect::<Vec<_>>();
    if returns.len() < 2 {
        return None;
    }
    Some(
        returns
            .iter()
            .map(|value| value * value)
            .sum::<f64>()
            .sqrt(),
    )
}

fn market_price(event: &EventEnvelope) -> Option<f64> {
    let fields = event.payload.get("fields")?;
    let price = if event.event_type == "MARKET_QUOTE" {
        let bid = value_number(fields, "bidPrice");
        let ask = value_number(fields, "askPrice");
        bid.zip(ask)
            .filter(|(bid, ask)| *bid > 0.0 && ask >= bid)
            .map(|(bid, ask)| f64::midpoint(bid, ask))
            .or(ask)
            .or(bid)
    } else {
        value_number(fields, "price")
    }?;
    (price.is_finite() && price > 0.0).then_some(price)
}

fn value_number(value: &Value, key: &str) -> Option<f64> {
    value.get(key).and_then(|item| {
        item.as_f64()
            .or_else(|| item.as_str().and_then(|text| text.parse().ok()))
    })
}

fn atomic_json<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let parent = path.parent().context("output path has no parent")?;
    fs::create_dir_all(parent)?;
    let partial = path.with_extension("json.partial");
    fs::write(&partial, serde_json::to_vec_pretty(value)?)?;
    fs::rename(partial, path)?;
    Ok(())
}

fn executable_code_version() -> String {
    let bytes = fs::read(std::env::current_exe().unwrap_or_default()).unwrap_or_default();
    format!("sha256:{}", hex_digest(&bytes))
}

fn hex_digest(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration as ChronoDuration;
    use serde_json::json;
    use tasty6_core::{ConfigHash, MarketOrigin, SnapshotId};

    #[test]
    fn quote_midpoint_is_used_without_option_symbol_inference() {
        let event = EventEnvelope {
            event_id: EventId::derived("event"),
            event_type: "MARKET_QUOTE".to_owned(),
            schema_version: 1,
            session_id: SessionId::derived("session"),
            causation_id: None,
            correlation_id: EventId::derived("event"),
            origin: Origin::Market(MarketOrigin {
                source_id: "test".to_owned(),
                channel_id: "test".to_owned(),
                source_sequence: None,
                source_timestamp: Utc::now(),
                receive_timestamp: Utc::now(),
            }),
            decision_timestamp: Utc::now(),
            config_hash: ConfigHash("0".repeat(64)),
            code_version: "test".to_owned(),
            payload: json!({"symbol":"AMD","fields":{"bidPrice":100.0,"askPrice":102.0}}),
        };
        assert_eq!(market_price(&event), Some(101.0));
    }

    #[test]
    fn cross_market_features_are_causal_and_bounded_to_the_decision() {
        let decision = DateTime::parse_from_rfc3339("2026-09-17T14:31:00Z")
            .unwrap()
            .to_utc();
        let mut samples = BTreeMap::new();
        samples.insert(
            "SPY".to_owned(),
            VecDeque::from([
                PriceSample {
                    timestamp: decision - ChronoDuration::seconds(60),
                    price: 100.0,
                    snapshot_id: SnapshotId::derived("spy-0"),
                },
                PriceSample {
                    timestamp: decision,
                    price: 101.0,
                    snapshot_id: SnapshotId::derived("spy-1"),
                },
                PriceSample {
                    timestamp: decision + ChronoDuration::seconds(1),
                    price: 500.0,
                    snapshot_id: SnapshotId::derived("spy-future"),
                },
            ]),
        );
        let context =
            cross_market_context(&samples, &BTreeSet::from(["SPY".to_owned()]), decision, 300);

        assert_eq!(context.features.len(), 1);
        assert!((context.features[0].source_price - 101.0).abs() < f64::EPSILON);
        assert_eq!(context.features[0].source_timestamp, decision);
        assert!((context.features[0].return_60_seconds.unwrap_or_default() - 0.01).abs() < 1e-12);
    }

    #[test]
    fn matured_path_labels_capture_excursions_volatility_and_reversal() {
        let horizon = HorizonForecast {
            horizon_seconds: 300,
            probability_up: 0.7,
            expected_return: 0.01,
            expected_price: 101.0,
            return_quantiles: tasty6_tastycast::ReturnQuantiles {
                p10: -0.02,
                p25: -0.005,
                p50: 0.01,
                p75: 0.015,
                p90: 0.03,
            },
            price_quantiles: tasty6_tastycast::PriceQuantiles {
                p10: 98.0,
                p25: 99.5,
                p50: 101.0,
                p75: 101.5,
                p90: 103.0,
            },
            raw_return_quantiles: None,
            raw_price_quantiles: None,
            calibration: None,
            raw_probability_up: None,
            direction_calibration: None,
            direction_agreement: 0.8,
            forecast_dispersion: 0.001,
            members: Vec::new(),
            path: Vec::new(),
        };
        let decision = DateTime::parse_from_rfc3339("2026-09-17T14:30:00Z")
            .unwrap()
            .to_utc();
        let mut state = PendingPathState::new(100.0, decision, &horizon, None);
        state.observe(101.0, decision + ChronoDuration::seconds(30));
        state.observe(99.0, decision + ChronoDuration::seconds(60));
        state.observe(102.0, decision + ChronoDuration::seconds(90));
        let outcome = state.finish(102.0);

        assert!((outcome.maximum_favorable_excursion - 0.02).abs() < 1e-12);
        assert!((outcome.maximum_adverse_excursion - 0.01).abs() < 1e-12);
        assert_eq!(
            outcome.source_cross_pattern,
            SourceCrossPattern::BothDirections
        );
        assert_eq!(
            outcome.terminal_direction,
            ForecastDirectionOutcome::Correct
        );
        assert_eq!(
            outcome.first_interquartile_touch,
            FirstInterquartileTouch::Lower
        );
        assert!(outcome.realized_path_volatility > 0.0);
    }
}
