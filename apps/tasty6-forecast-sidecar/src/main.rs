use anyhow::{Context, Result, bail};
use chrono::{DateTime, TimeZone, Utc};
use clap::Parser;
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
use tasty6_prediction::PriceSample;
use tasty6_tastycast::{
    AdaptiveConformalCalibrator, BarrierHazardModelArtifact, BarrierSide,
    CROSS_MARKET_CONTEXT_VERSION, CrossMarketContext, CrossMarketFeature, ForecastScore,
    HorizonForecast, TastyCastConfig, TastyCastError, TastyCastForecast,
    attach_barrier_hazard_challenger, attach_barrier_surface, attach_cross_market_context,
    forecast_at, score_horizon,
};

const MAX_SAMPLES_PER_SYMBOL: usize = 2_100;
const MAX_RECORDS_PER_SLICE: u64 = 2_000;
const CONFORMAL_VERSION: &str = "TASTYCAST_ADAPTIVE_CONFORMAL_V2";
const MINIMUM_CONFORMAL_SAMPLES: usize = 30;
const MAXIMUM_CONFORMAL_SAMPLES_PER_HORIZON: usize = 512;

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
    /// Optional shared, versioned cross-session calibration state directory.
    #[arg(long)]
    learning_state_dir: Option<PathBuf>,
    /// Optional chronologically trained, shadow-only first-passage hazard challenger.
    #[arg(long)]
    barrier_hazard_model: Option<PathBuf>,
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
    outcomes_published: u64,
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
}

struct Sidecar {
    config: TastyCastConfig,
    allowlist: BTreeSet<String>,
    active_symbols: BTreeSet<String>,
    context_symbols: BTreeSet<String>,
    primary_symbol: String,
    samples: BTreeMap<String, VecDeque<PriceSample>>,
    last_ticks: BTreeMap<String, i64>,
    latest: BTreeMap<String, TastyCastForecast>,
    journal: JournalWriter,
    outcome_journal: JournalWriter,
    calibration_state_dir: PathBuf,
    pending: BTreeMap<String, VecDeque<PendingHorizon>>,
    conformal: AdaptiveConformalCalibrator,
    barrier_hazard_model: Option<BarrierHazardModelArtifact>,
    session_id: Option<SessionId>,
    code_version: String,
    producer_sequence: u64,
    source_records: u64,
    market_samples: u64,
    forecasts_published: u64,
    outcomes_published: u64,
    last_market_event_at: Option<DateTime<Utc>>,
    last_forecast_at: Option<DateTime<Utc>>,
}

#[derive(Clone)]
struct PendingHorizon {
    forecast_event_id: EventId,
    forecast_id: tasty6_core::PredictionId,
    symbol: String,
    decision_timestamp: DateTime<Utc>,
    source_price: f64,
    horizon: HorizonForecast,
    path: PendingPathState,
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
    path: ForecastPathOutcome,
    score: ForecastScore,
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
        let barrier_hazard_model =
            load_barrier_hazard_model(arguments.barrier_hazard_model.as_deref())?;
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
            context_symbols,
            primary_symbol,
            samples: BTreeMap::new(),
            last_ticks: BTreeMap::new(),
            latest: BTreeMap::new(),
            journal: JournalWriter::open_append_only(arguments.state_dir.join("forecasts.t6j"))?,
            outcome_journal: JournalWriter::open_append_only(
                arguments.state_dir.join("forecast-outcomes.t6j"),
            )?,
            calibration_state_dir,
            pending: BTreeMap::new(),
            conformal,
            barrier_hazard_model,
            session_id: None,
            code_version: executable_code_version(),
            producer_sequence: 0,
            source_records: 0,
            market_samples: 0,
            forecasts_published: 0,
            outcomes_published: 0,
            last_market_event_at: None,
            last_forecast_at: None,
        })
    }

    fn apply(&mut self, event: &EventEnvelope, state_dir: &Path) -> Result<()> {
        self.source_records = self.source_records.saturating_add(1);
        self.session_id.get_or_insert(event.session_id);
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
        match forecast_at(&self.config, &symbol, &contiguous, decision) {
            Ok(mut forecast) => {
                let context = cross_market_context(
                    &self.samples,
                    &self.context_symbols,
                    decision,
                    self.config.lookback_seconds,
                );
                attach_cross_market_context(&mut forecast, context)?;
                self.conformal.apply(&mut forecast)?;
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
                self.publish_forecast(forecast, event.event_id, state_dir)?;
            }
            Err(TastyCastError::InsufficientSamples | TastyCastError::StaleSamples) => {}
            Err(error) => return Err(error.into()),
        }
        Ok(())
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
        self.journal
            .append(&JournalRecord::from_event(&envelope)?)?;
        atomic_json(
            &state_dir
                .join("latest")
                .join(format!("{}.json", forecast.symbol)),
            &forecast,
        )?;
        self.last_forecast_at = Some(forecast.decision_timestamp);
        self.forecasts_published = self.forecasts_published.saturating_add(1);
        let pending = self.pending.entry(forecast.symbol.clone()).or_default();
        for horizon in &forecast.horizons {
            pending.push_back(PendingHorizon {
                forecast_event_id: event_id,
                forecast_id: forecast.forecast_id,
                symbol: forecast.symbol.clone(),
                decision_timestamp: forecast.decision_timestamp,
                source_price: forecast.source_price,
                horizon: horizon.clone(),
                path: PendingPathState::new(
                    forecast.source_price,
                    forecast.decision_timestamp,
                    horizon,
                    forecast.barrier_surface.as_ref(),
                ),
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
            self.outcome_journal
                .append(&JournalRecord::from_event(&envelope)?)?;
            self.conformal.observe(&item.horizon, realized_return)?;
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
        }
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
            outcomes_published: self.outcomes_published,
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
        self.active_symbols = active;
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
    println!("TASTYCAST        LIVE_READ_ONLY");
    println!(
        "SOURCE           {}",
        arguments.normalized_journal.display()
    );
    println!("STATE            {}", arguments.state_dir.display());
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
    let number = |key: &str| {
        fields.get(key).and_then(|value| {
            value
                .as_f64()
                .or_else(|| value.as_str().and_then(|text| text.parse().ok()))
        })
    };
    let price = if event.event_type == "MARKET_QUOTE" {
        let bid = number("bidPrice");
        let ask = number("askPrice");
        bid.zip(ask)
            .filter(|(bid, ask)| *bid > 0.0 && ask >= bid)
            .map(|(bid, ask)| f64::midpoint(bid, ask))
            .or(ask)
            .or(bid)
    } else {
        number("price")
    }?;
    (price.is_finite() && price > 0.0).then_some(price)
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
