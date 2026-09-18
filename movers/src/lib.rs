//! Deterministic, point-in-time market-mover observations.

mod tracking;

pub use tracking::{
    DailyMoverTracker, DailyTrackingConfig, TrackedMover, TrackingReason, TrackingUpdate,
};

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, VecDeque};
use tasty6_core::{ConfigHash, EventEnvelope, MoverObservationId, SnapshotId, canonical_json};
use tasty6_replay::{MarketSnapshot, SymbolState, effective_regular_market_state};

const HISTORY_MULTIPLIER: i32 = 2;
const SAMPLE_BUCKET_SECONDS: i64 = 1;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MoverWindow {
    pub name: String,
    pub seconds: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MoverConfig {
    pub symbols: Vec<String>,
    pub benchmark_symbol: Option<String>,
    pub windows: Vec<MoverWindow>,
    pub mover_return_threshold: f64,
    pub near_return_threshold: f64,
    pub maximum_freshness_ms: u64,
    pub maximum_spread_fraction: f64,
    pub top_rank_limit: u32,
    pub decision_interval_ms: u64,
}

impl MoverConfig {
    #[must_use]
    pub fn vertical_slice(symbol: &str) -> Self {
        Self {
            symbols: vec![symbol.trim().to_ascii_uppercase()],
            benchmark_symbol: None,
            windows: vec![
                MoverWindow {
                    name: "1m".to_owned(),
                    seconds: 60,
                },
                MoverWindow {
                    name: "5m".to_owned(),
                    seconds: 300,
                },
                MoverWindow {
                    name: "15m".to_owned(),
                    seconds: 900,
                },
                MoverWindow {
                    name: "session".to_owned(),
                    seconds: 23_400,
                },
            ],
            mover_return_threshold: 0.005,
            near_return_threshold: 0.0025,
            // Discovery can tolerate sparse prints, especially overnight. Prediction and live
            // gates enforce their own much tighter point-in-time freshness requirements.
            maximum_freshness_ms: 30_000,
            maximum_spread_fraction: 0.002,
            top_rank_limit: 10,
            decision_interval_ms: 1_000,
        }
    }

    /// Validates all thresholds and canonicalizes symbol membership.
    ///
    /// # Errors
    ///
    /// Returns [`MoverError::InvalidConfig`] when a required bound is empty or non-positive.
    pub fn validate(&self) -> Result<(), MoverError> {
        if self.symbols.is_empty()
            || self.symbols.iter().any(|symbol| symbol.trim().is_empty())
            || self.windows.is_empty()
            || self
                .windows
                .iter()
                .any(|window| window.name.trim().is_empty() || window.seconds == 0)
            || !self.mover_return_threshold.is_finite()
            || self.mover_return_threshold <= 0.0
            || !self.near_return_threshold.is_finite()
            || self.near_return_threshold <= 0.0
            || self.near_return_threshold > self.mover_return_threshold
            || self.maximum_freshness_ms == 0
            || !self.maximum_spread_fraction.is_finite()
            || self.maximum_spread_fraction <= 0.0
            || self.top_rank_limit == 0
            || self.decision_interval_ms == 0
        {
            return Err(MoverError::InvalidConfig);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum MoverStatus {
    Mover,
    NearMover,
    NonMover,
    Ineligible,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum MoverDirection {
    Up,
    Down,
    Flat,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MoverObservation {
    pub mover_observation_id: MoverObservationId,
    pub snapshot_id: SnapshotId,
    pub symbol: String,
    pub decision_timestamp: DateTime<Utc>,
    pub trading_session_date: String,
    pub window: MoverWindow,
    pub price: Option<f64>,
    pub absolute_return: Option<f64>,
    pub relative_return: Option<f64>,
    pub volume_ratio: Option<f64>,
    pub realized_volatility_change: Option<f64>,
    pub implied_volatility_change: Option<f64>,
    pub direction: MoverDirection,
    pub rank: Option<u32>,
    pub previous_rank: Option<u32>,
    pub rank_velocity: Option<i32>,
    pub direction_rank: Option<u32>,
    pub previous_direction_rank: Option<u32>,
    pub direction_rank_velocity: Option<i32>,
    pub rank_persistence: u32,
    pub spread_quality: Option<f64>,
    pub data_freshness_ms: Option<u64>,
    pub score: Option<f64>,
    pub status: MoverStatus,
    pub reason_codes: Vec<String>,
    pub config_hash: ConfigHash,
    pub code_version: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Sample {
    at: DateTime<Utc>,
    price: f64,
    day_volume: Option<f64>,
    implied_volatility: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct SymbolHistory {
    samples: VecDeque<Sample>,
    session_anchor: Option<Sample>,
}

#[derive(Clone, Debug)]
struct Draft {
    observation: MoverObservation,
    eligible_for_rank: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MoverEngine {
    config: MoverConfig,
    config_hash: ConfigHash,
    code_version: String,
    histories: BTreeMap<String, SymbolHistory>,
    previous_ranks: BTreeMap<(String, String), u32>,
    previous_direction_ranks: BTreeMap<(String, String, MoverDirection), u32>,
    persistence: BTreeMap<(String, String), u32>,
    last_decision_at: Option<DateTime<Utc>>,
    trading_session_date: Option<String>,
}

impl MoverEngine {
    /// Creates a deterministic mover engine.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid configuration or configuration serialization failure.
    pub fn new(config: MoverConfig, code_version: impl Into<String>) -> Result<Self, MoverError> {
        config.validate()?;
        let code_version = code_version.into();
        if code_version.trim().is_empty() {
            return Err(MoverError::InvalidConfig);
        }
        let digest = Sha256::digest(canonical_json(&config)?);
        let config_hash = ConfigHash(hex_digest(&digest));
        let histories = config
            .symbols
            .iter()
            .map(|symbol| (symbol.to_ascii_uppercase(), SymbolHistory::default()))
            .collect();
        Ok(Self {
            config,
            config_hash,
            code_version,
            histories,
            previous_ranks: BTreeMap::new(),
            previous_direction_ranks: BTreeMap::new(),
            persistence: BTreeMap::new(),
            last_decision_at: None,
            trading_session_date: None,
        })
    }

    #[must_use]
    pub fn config_hash(&self) -> &ConfigHash {
        &self.config_hash
    }

    /// Number of compact one-second samples currently retained across the discovery universe.
    /// This intentionally excludes each symbol's single session anchor.
    #[must_use]
    pub fn retained_sample_count(&self) -> usize {
        self.histories
            .values()
            .map(|history| history.samples.len())
            .sum()
    }

    /// Maximum rolling history retained by the engine. Session returns use previous close and a
    /// single session anchor, so the session window never expands the hot sample queue.
    #[must_use]
    pub fn rolling_history_seconds(&self) -> u32 {
        maximum_rolling_window_seconds(&self.config).saturating_mul(HISTORY_MULTIPLIER as u32)
    }

    /// Consumes an authoritative canonical event and its exact point-in-time snapshot.
    /// Returns one ranked observation per configured symbol and window only on underlying quote or
    /// trade decision frames.
    ///
    /// # Errors
    ///
    /// Returns an error when an observed numeric field is non-finite or output IDs cannot be built.
    pub fn apply(
        &mut self,
        event: &EventEnvelope,
        snapshot: &MarketSnapshot,
    ) -> Result<Vec<MoverObservation>, MoverError> {
        let trading_session_date = trading_session_date(snapshot);
        if self.trading_session_date.as_deref() != Some(&trading_session_date) {
            self.reset_for_session(&trading_session_date);
        }
        let Some(event_symbol) = event.payload.get("symbol").and_then(Value::as_str) else {
            return Ok(Vec::new());
        };
        let event_symbol = event_symbol.to_ascii_uppercase();
        if !matches!(event.event_type.as_str(), "MARKET_QUOTE" | "MARKET_TRADE")
            || !self.histories.contains_key(&event_symbol)
            || (event.event_type == "MARKET_TRADE" && outside_regular_session(snapshot))
        {
            return Ok(Vec::new());
        }
        self.capture_sample(&event_symbol, event.decision_timestamp, snapshot)?;
        self.prune(event.decision_timestamp);
        if self.last_decision_at.is_some_and(|previous| {
            nonnegative_millis(event.decision_timestamp - previous)
                < self.config.decision_interval_ms
        }) {
            return Ok(Vec::new());
        }
        self.last_decision_at = Some(event.decision_timestamp);

        let mut output = Vec::new();
        for window in self.config.windows.clone() {
            let mut drafts = self
                .config
                .symbols
                .clone()
                .into_iter()
                .map(|symbol| self.draft(snapshot, &symbol, &window))
                .collect::<Result<Vec<_>, _>>()?;
            rank_drafts(&mut drafts);
            for draft in &mut drafts {
                self.finalize_rank(draft);
            }
            output.extend(drafts.into_iter().map(|draft| draft.observation));
        }
        Ok(output)
    }

    fn reset_for_session(&mut self, trading_session_date: &str) {
        for history in self.histories.values_mut() {
            history.samples.clear();
            history.session_anchor = None;
        }
        self.previous_ranks.clear();
        self.previous_direction_ranks.clear();
        self.persistence.clear();
        self.last_decision_at = None;
        self.trading_session_date = Some(trading_session_date.to_owned());
    }

    fn capture_sample(
        &mut self,
        symbol: &str,
        at: DateTime<Utc>,
        snapshot: &MarketSnapshot,
    ) -> Result<(), MoverError> {
        let state = snapshot.symbols.get(symbol);
        let price = state.and_then(|state| symbol_price(state, outside_regular_session(snapshot)));
        let Some(price) = price else { return Ok(()) };
        finite_positive(price)?;
        let day_volume = state
            .and_then(|value| value.trade.as_ref())
            .and_then(|value| value.pointer("/fields/dayVolume"))
            .and_then(number);
        let implied_volatility = state
            .and_then(|value| value.greeks.as_ref())
            .and_then(|value| value.pointer("/fields/volatility"))
            .and_then(number);
        let history = self
            .histories
            .get_mut(symbol)
            .ok_or(MoverError::UnknownSymbol)?;
        let sample = Sample {
            at,
            price,
            day_volume,
            implied_volatility,
        };
        if history.session_anchor.is_none() {
            history.session_anchor = Some(sample.clone());
        }
        if let Some(latest) = history.samples.back_mut() {
            if at.timestamp() == latest.at.timestamp() {
                if at >= latest.at {
                    *latest = sample;
                }
                return Ok(());
            }
            if at < latest.at {
                return Ok(());
            }
        }
        history.samples.push_back(sample);
        Ok(())
    }

    fn prune(&mut self, now: DateTime<Utc>) {
        let maximum = maximum_rolling_window_seconds(&self.config);
        let retain_after = now
            - Duration::seconds(
                i64::from(maximum) * i64::from(HISTORY_MULTIPLIER) + SAMPLE_BUCKET_SECONDS,
            );
        for history in self.histories.values_mut() {
            while history
                .samples
                .front()
                .is_some_and(|sample| sample.at < retain_after)
            {
                history.samples.pop_front();
            }
        }
    }

    fn draft(
        &self,
        snapshot: &MarketSnapshot,
        symbol: &str,
        window: &MoverWindow,
    ) -> Result<Draft, MoverError> {
        let key = (symbol.to_ascii_uppercase(), window.name.clone());
        let history = self
            .histories
            .get(&key.0)
            .ok_or(MoverError::UnknownSymbol)?;
        let latest = history.samples.back();
        let freshness = latest.map(|sample| nonnegative_millis(snapshot.as_of - sample.at));
        let current_price = latest.map(|sample| sample.price);
        let mut reasons = base_reasons(
            latest.is_some(),
            freshness,
            self.config.maximum_freshness_ms,
            snapshot,
        );
        let cutoff = snapshot.as_of - Duration::seconds(i64::from(window.seconds));
        let prior_cutoff = cutoff - Duration::seconds(i64::from(window.seconds));
        let start = sample_at_or_before(&history.samples, cutoff);
        let prior = sample_at_or_before(&history.samples, prior_cutoff);
        let (has_baseline, absolute_return, benchmark_return) =
            self.observed_returns(latest, start, snapshot, &key.0, window, cutoff);
        if !has_baseline {
            reasons.push("INSUFFICIENT_WINDOW_HISTORY".to_owned());
        }
        let relative_return = absolute_return
            .zip(benchmark_return)
            .map(|(value, benchmark)| value - benchmark);
        let volume_ratio = volume_ratio(latest, start, prior);
        let realized_volatility_change =
            realized_volatility_change(&history.samples, prior_cutoff, cutoff, snapshot.as_of);
        let implied_volatility_change =
            window_implied_volatility_change(history, latest, start, window);
        let spread_quality = snapshot
            .symbols
            .get(&key.0)
            .and_then(spread_fraction)
            .map(|spread| (1.0 - spread / self.config.maximum_spread_fraction).clamp(0.0, 1.0));
        append_metric_reasons(
            &mut reasons,
            spread_quality,
            relative_return,
            volume_ratio,
            realized_volatility_change,
            implied_volatility_change,
        );
        let eligible = is_eligible(
            latest.is_some(),
            has_baseline,
            freshness,
            self.config.maximum_freshness_ms,
            &reasons,
        );
        let score = eligible.then(|| {
            mover_score(
                absolute_return.unwrap_or_default(),
                relative_return.unwrap_or_default(),
                volume_ratio,
                realized_volatility_change,
                implied_volatility_change,
                self.config.mover_return_threshold,
            )
        });
        let mover_observation_id = MoverObservationId::derived(&format!(
            "{}/{}/{}/{}/{}",
            self.config_hash.0, snapshot.snapshot_id, key.0, window.name, window.seconds
        ));
        Ok(Draft {
            eligible_for_rank: eligible,
            observation: MoverObservation {
                mover_observation_id,
                snapshot_id: snapshot.snapshot_id,
                symbol: key.0.clone(),
                decision_timestamp: snapshot.as_of,
                trading_session_date: trading_session_date(snapshot),
                window: window.clone(),
                price: current_price,
                absolute_return,
                relative_return,
                volume_ratio,
                realized_volatility_change,
                implied_volatility_change,
                direction: move_direction(absolute_return),
                rank: None,
                previous_rank: self.previous_ranks.get(&key).copied(),
                rank_velocity: None,
                direction_rank: None,
                previous_direction_rank: None,
                direction_rank_velocity: None,
                rank_persistence: self.persistence.get(&key).copied().unwrap_or(0),
                spread_quality,
                data_freshness_ms: freshness,
                score,
                status: MoverStatus::Ineligible,
                reason_codes: reasons,
                config_hash: self.config_hash.clone(),
                code_version: self.code_version.clone(),
            },
        })
    }

    fn observed_returns(
        &self,
        latest: Option<&Sample>,
        start: Option<&Sample>,
        snapshot: &MarketSnapshot,
        symbol: &str,
        window: &MoverWindow,
        cutoff: DateTime<Utc>,
    ) -> (bool, Option<f64>, Option<f64>) {
        let session_baseline = is_session_window(window).then(|| {
            snapshot_previous_close(snapshot, symbol).or_else(|| {
                self.histories
                    .get(symbol)
                    .and_then(|history| history.session_anchor.as_ref())
                    .map(|sample| sample.price)
            })
        });
        let has_baseline = start.is_some() || session_baseline.flatten().is_some();
        let absolute_return = latest.and_then(|end| {
            session_baseline
                .flatten()
                .or_else(|| start.map(|begin| begin.price))
                .map(|begin| end.price / begin - 1.0)
        });
        let benchmark = benchmark_return(
            self.config.benchmark_symbol.as_deref(),
            &self.histories,
            snapshot,
            window,
            cutoff,
        );
        (has_baseline, absolute_return, benchmark)
    }

    fn finalize_rank(&mut self, draft: &mut Draft) {
        let key = (
            draft.observation.symbol.clone(),
            draft.observation.window.name.clone(),
        );
        let prior = self.previous_ranks.get(&key).copied();
        draft.observation.previous_rank = prior;
        draft.observation.rank_velocity = draft
            .observation
            .rank
            .zip(prior)
            .map(|(current, previous)| rank_delta(previous, current));
        let direction_key = (
            draft.observation.symbol.clone(),
            draft.observation.window.name.clone(),
            draft.observation.direction,
        );
        let prior_direction = self.previous_direction_ranks.get(&direction_key).copied();
        draft.observation.previous_direction_rank = prior_direction;
        draft.observation.direction_rank_velocity = draft
            .observation
            .direction_rank
            .zip(prior_direction)
            .map(|(current, previous)| rank_delta(previous, current));
        let abs_return = draft.observation.absolute_return.unwrap_or_default().abs();
        draft.observation.status = if !draft.eligible_for_rank {
            MoverStatus::Ineligible
        } else if draft
            .observation
            .direction_rank
            .is_some_and(|rank| rank <= self.config.top_rank_limit)
            && abs_return >= self.config.mover_return_threshold
        {
            MoverStatus::Mover
        } else if abs_return >= self.config.near_return_threshold {
            MoverStatus::NearMover
        } else {
            MoverStatus::NonMover
        };
        let persistence = if draft.observation.status == MoverStatus::Mover {
            self.persistence
                .get(&key)
                .copied()
                .unwrap_or(0)
                .saturating_add(1)
        } else {
            0
        };
        draft.observation.rank_persistence = persistence;
        self.persistence.insert(key.clone(), persistence);
        if let Some(rank) = draft.observation.rank {
            self.previous_ranks.insert(key, rank);
        }
        if let Some(rank) = draft.observation.direction_rank {
            self.previous_direction_ranks.insert(direction_key, rank);
        }
    }
}

fn maximum_rolling_window_seconds(config: &MoverConfig) -> u32 {
    config
        .windows
        .iter()
        .filter(|window| !is_session_window(window))
        .map(|window| window.seconds)
        .max()
        .unwrap_or(1)
}

fn rank_drafts(drafts: &mut [Draft]) {
    let mut indices = drafts
        .iter()
        .enumerate()
        .filter(|(_, draft)| draft.eligible_for_rank)
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    indices.sort_by(|left, right| {
        drafts[*right]
            .observation
            .score
            .unwrap_or_default()
            .total_cmp(&drafts[*left].observation.score.unwrap_or_default())
            .then_with(|| {
                drafts[*left]
                    .observation
                    .symbol
                    .cmp(&drafts[*right].observation.symbol)
            })
    });
    for (offset, index) in indices.into_iter().enumerate() {
        drafts[index].observation.rank = u32::try_from(offset + 1).ok();
    }
    for direction in [MoverDirection::Up, MoverDirection::Down] {
        let mut directional = drafts
            .iter()
            .enumerate()
            .filter(|(_, draft)| {
                draft.eligible_for_rank && draft.observation.direction == direction
            })
            .map(|(index, _)| index)
            .collect::<Vec<_>>();
        directional.sort_by(|left, right| {
            let left_return = drafts[*left]
                .observation
                .absolute_return
                .unwrap_or_default();
            let right_return = drafts[*right]
                .observation
                .absolute_return
                .unwrap_or_default();
            let ordering = match direction {
                MoverDirection::Up => right_return.total_cmp(&left_return),
                MoverDirection::Down => left_return.total_cmp(&right_return),
                MoverDirection::Flat => unreachable!(),
            };
            ordering.then_with(|| {
                drafts[*left]
                    .observation
                    .symbol
                    .cmp(&drafts[*right].observation.symbol)
            })
        });
        for (offset, index) in directional.into_iter().enumerate() {
            drafts[index].observation.direction_rank = u32::try_from(offset + 1).ok();
        }
    }
}

fn sample_at_or_before(samples: &VecDeque<Sample>, at: DateTime<Utc>) -> Option<&Sample> {
    samples.iter().rev().find(|sample| sample.at <= at)
}

fn window_implied_volatility_change(
    history: &SymbolHistory,
    latest: Option<&Sample>,
    start: Option<&Sample>,
    window: &MoverWindow,
) -> Option<f64> {
    let baseline = if is_session_window(window) {
        history.session_anchor.as_ref()
    } else {
        start
    };
    latest
        .and_then(|end| end.implied_volatility)
        .zip(baseline.and_then(|begin| begin.implied_volatility))
        .map(|(end, begin)| end - begin)
}

fn benchmark_return(
    benchmark_symbol: Option<&str>,
    histories: &BTreeMap<String, SymbolHistory>,
    snapshot: &MarketSnapshot,
    window: &MoverWindow,
    cutoff: DateTime<Utc>,
) -> Option<f64> {
    let symbol = benchmark_symbol?.to_ascii_uppercase();
    let history = histories.get(&symbol)?;
    if is_session_window(window) {
        return history
            .samples
            .back()
            .zip(
                snapshot_previous_close(snapshot, &symbol)
                    .or_else(|| history.session_anchor.as_ref().map(|sample| sample.price)),
            )
            .map(|(end, begin)| end.price / begin - 1.0);
    }
    history
        .samples
        .back()
        .zip(sample_at_or_before(&history.samples, cutoff))
        .map(|(end, begin)| end.price / begin.price - 1.0)
}

fn is_session_window(window: &MoverWindow) -> bool {
    window.name.eq_ignore_ascii_case("session")
}

/// Returns the broker trading-session date. Extended-hours observations use the upcoming/active
/// regular-session `open-at` date, so premarket, regular, and postmarket share one daily roster.
#[must_use]
pub fn trading_session_date(snapshot: &MarketSnapshot) -> String {
    snapshot
        .reference
        .get("EQUITY_SESSION_STATE")
        .and_then(|value| value.pointer("/data/open-at"))
        .and_then(Value::as_str)
        .and_then(|value| value.get(..10))
        .filter(|value| {
            value.len() == 10
                && value.as_bytes()[4] == b'-'
                && value.as_bytes()[7] == b'-'
                && value
                    .chars()
                    .enumerate()
                    .all(|(index, character)| matches!(index, 4 | 7) || character.is_ascii_digit())
        })
        .map_or_else(|| snapshot.as_of.date_naive().to_string(), str::to_owned)
}

fn snapshot_previous_close(snapshot: &MarketSnapshot, symbol: &str) -> Option<f64> {
    snapshot
        .symbols
        .get(symbol)?
        .summary
        .as_ref()?
        .pointer("/fields/prevDayClosePrice")
        .and_then(number)
        .filter(|value| *value > 0.0)
}

fn move_direction(value: Option<f64>) -> MoverDirection {
    match value {
        Some(value) if value > 0.0 => MoverDirection::Up,
        Some(value) if value < 0.0 => MoverDirection::Down,
        _ => MoverDirection::Flat,
    }
}

fn symbol_price(state: &SymbolState, prefer_quote: bool) -> Option<f64> {
    let quote_price = || {
        let quote = state.quote.as_ref()?;
        let bid = quote.pointer("/fields/bidPrice").and_then(number)?;
        let ask = quote.pointer("/fields/askPrice").and_then(number)?;
        (bid > 0.0 && ask >= bid).then(|| f64::midpoint(bid, ask))
    };
    let trade_price = || {
        state
            .trade
            .as_ref()
            .and_then(|value| value.pointer("/fields/price"))
            .and_then(number)
    };
    if prefer_quote {
        quote_price().or_else(trade_price)
    } else {
        trade_price().or_else(quote_price)
    }
}

fn outside_regular_session(snapshot: &MarketSnapshot) -> bool {
    effective_regular_market_state(snapshot, snapshot.as_of)
        .as_deref()
        .is_some_and(|state| !state.eq_ignore_ascii_case("open"))
}

fn spread_fraction(state: &SymbolState) -> Option<f64> {
    let quote = state.quote.as_ref()?;
    let bid = quote.pointer("/fields/bidPrice").and_then(number)?;
    let ask = quote.pointer("/fields/askPrice").and_then(number)?;
    let midpoint = f64::midpoint(bid, ask);
    (bid > 0.0 && ask >= bid && midpoint > 0.0).then(|| (ask - bid) / midpoint)
}

fn volume_ratio(
    latest: Option<&Sample>,
    start: Option<&Sample>,
    prior: Option<&Sample>,
) -> Option<f64> {
    let current = latest?.day_volume? - start?.day_volume?;
    let baseline = start?.day_volume? - prior?.day_volume?;
    (current >= 0.0 && baseline > 0.0).then(|| current / baseline)
}

fn realized_volatility_change(
    samples: &VecDeque<Sample>,
    prior_start: DateTime<Utc>,
    current_start: DateTime<Utc>,
    end: DateTime<Utc>,
) -> Option<f64> {
    let prior = realized_volatility(samples, prior_start, current_start)?;
    let current = realized_volatility(samples, current_start, end)?;
    Some(current - prior)
}

fn realized_volatility(
    samples: &VecDeque<Sample>,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
) -> Option<f64> {
    let prices = samples
        .iter()
        .filter(|sample| sample.at >= start && sample.at <= end)
        .map(|sample| sample.price)
        .collect::<Vec<_>>();
    if prices.len() < 3 {
        return None;
    }
    let returns = prices
        .windows(2)
        .map(|pair| (pair[1] / pair[0]).ln())
        .collect::<Vec<_>>();
    let sample_count = f64::from(u32::try_from(returns.len()).ok()?);
    let mean = returns.iter().sum::<f64>() / sample_count;
    let variance = returns
        .iter()
        .map(|value| (value - mean).powi(2))
        .sum::<f64>()
        / sample_count;
    Some(variance.sqrt())
}

fn mover_score(
    absolute_return: f64,
    relative_return: f64,
    volume_ratio: Option<f64>,
    realized_volatility_change: Option<f64>,
    implied_volatility_change: Option<f64>,
    return_threshold: f64,
) -> f64 {
    absolute_return.abs() / return_threshold
        + relative_return.abs() / return_threshold * 0.5
        + volume_ratio.map_or(0.0, |value| (value - 1.0).max(0.0) * 0.25)
        + realized_volatility_change.map_or(0.0, |value| value.max(0.0) * 10.0)
        + implied_volatility_change.map_or(0.0, |value| value.abs() * 2.0)
}

fn number(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str().and_then(|text| text.parse::<f64>().ok()))
        .filter(|value| value.is_finite())
}

fn finite_positive(value: f64) -> Result<(), MoverError> {
    if value.is_finite() && value > 0.0 {
        Ok(())
    } else {
        Err(MoverError::InvalidMarketNumber)
    }
}

fn nonnegative_millis(duration: Duration) -> u64 {
    u64::try_from(duration.num_milliseconds().max(0)).unwrap_or(u64::MAX)
}

fn rank_delta(previous: u32, current: u32) -> i32 {
    i32::try_from(previous)
        .unwrap_or(i32::MAX)
        .saturating_sub(i32::try_from(current).unwrap_or(i32::MAX))
}

fn hex_digest(digest: &[u8]) -> String {
    hex::encode(digest)
}

fn base_reasons(
    has_price: bool,
    freshness: Option<u64>,
    maximum_freshness_ms: u64,
    snapshot: &MarketSnapshot,
) -> Vec<String> {
    let mut reasons = Vec::new();
    if !has_price {
        reasons.push("MISSING_PRICE".to_owned());
    }
    if freshness.is_some_and(|value| value > maximum_freshness_ms) {
        reasons.push("STALE_PRICE".to_owned());
    }
    if snapshot.data_health.as_ref().is_some_and(|health| {
        matches!(
            health.state.as_str(),
            "STALE" | "DISCONNECTED" | "RECONNECTING"
        )
    }) {
        reasons.push("UNHEALTHY_FEED".to_owned());
    }
    reasons
}

fn is_eligible(
    has_latest: bool,
    has_window_start: bool,
    freshness: Option<u64>,
    maximum_freshness_ms: u64,
    reasons: &[String],
) -> bool {
    has_latest
        && has_window_start
        && freshness.is_some_and(|value| value <= maximum_freshness_ms)
        && !reasons.iter().any(|reason| {
            matches!(
                reason.as_str(),
                "MISSING_PRICE"
                    | "STALE_PRICE"
                    | "UNHEALTHY_FEED"
                    | "MISSING_SPREAD"
                    | "SPREAD_TOO_WIDE"
            )
        })
}

fn append_metric_reasons(
    reasons: &mut Vec<String>,
    spread_quality: Option<f64>,
    relative_return: Option<f64>,
    volume_ratio: Option<f64>,
    realized_volatility_change: Option<f64>,
    implied_volatility_change: Option<f64>,
) {
    match spread_quality {
        None => reasons.push("MISSING_SPREAD".to_owned()),
        Some(0.0) => reasons.push("SPREAD_TOO_WIDE".to_owned()),
        Some(_) => {}
    }
    for (available, reason) in [
        (relative_return.is_some(), "BENCHMARK_BASELINE_UNAVAILABLE"),
        (volume_ratio.is_some(), "VOLUME_BASELINE_UNAVAILABLE"),
        (
            realized_volatility_change.is_some(),
            "REALIZED_VOL_BASELINE_UNAVAILABLE",
        ),
        (
            implied_volatility_change.is_some(),
            "IV_BASELINE_UNAVAILABLE",
        ),
    ] {
        if !available {
            reasons.push(reason.to_owned());
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum MoverError {
    #[error("invalid mover configuration")]
    InvalidConfig,
    #[error("mover configuration could not be serialized: {0}")]
    ConfigSerialization(#[from] serde_json::Error),
    #[error("configured mover symbol was missing")]
    UnknownSymbol,
    #[error("market data contained a non-finite or non-positive price")]
    InvalidMarketNumber,
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use serde_json::json;
    use std::sync::Arc;
    use tasty6_core::{EventId, SessionId};
    use tasty6_replay::{DataHealthState, SymbolState};

    fn frame(second: i64, price: f64, volume: f64) -> (EventEnvelope, MarketSnapshot) {
        let at = Utc.timestamp_opt(1_800_000_000 + second, 0).unwrap();
        let event_id = EventId::derived(&format!("mover-event-{second}"));
        let payload = json!({
            "symbol": "SPY",
            "fields": {"price": price, "dayVolume": volume}
        });
        let event = EventEnvelope {
            event_id,
            event_type: "MARKET_TRADE".to_owned(),
            schema_version: 1,
            session_id: SessionId::derived("mover-session"),
            causation_id: None,
            correlation_id: event_id,
            origin: tasty6_core::Origin::Derived(tasty6_core::DerivedOrigin {
                producer_component: "mover-test".to_owned(),
                producer_sequence: u64::try_from(second).unwrap(),
            }),
            decision_timestamp: at,
            config_hash: ConfigHash("0".repeat(64)),
            code_version: "test".to_owned(),
            payload: payload.clone(),
        };
        let snapshot = MarketSnapshot {
            snapshot_id: SnapshotId::derived(&format!("mover-snapshot-{second}")),
            session_id: event.session_id,
            snapshot_sequence: u64::try_from(second).unwrap(),
            triggering_event_id: event_id,
            as_of: at,
            symbols: BTreeMap::from([(
                "SPY".to_owned(),
                SymbolState {
                    quote: Some(
                        json!({"fields":{"bidPrice":price - 0.01,"askPrice":price + 0.01}}),
                    ),
                    trade: Some(payload),
                    greeks: None,
                    summary: None,
                },
            )])
            .into(),
            reference: BTreeMap::new().into(),
            data_health: Some(DataHealthState {
                state: "CONNECTED".to_owned(),
                reason: "test".to_owned(),
                event_id,
            }),
        };
        (event, snapshot)
    }

    #[test]
    fn insufficient_history_is_explicitly_ineligible() {
        let mut config = MoverConfig::vertical_slice("SPY");
        config.windows.truncate(1);
        let mut engine = MoverEngine::new(config, "test").unwrap();
        let (event, snapshot) = frame(1, 100.0, 1_000.0);
        let output = engine.apply(&event, &snapshot).unwrap();
        assert_eq!(output.len(), 1);
        assert_eq!(output[0].status, MoverStatus::Ineligible);
        assert!(
            output[0]
                .reason_codes
                .contains(&"INSUFFICIENT_WINDOW_HISTORY".to_owned())
        );
    }

    #[test]
    fn session_return_uses_point_in_time_previous_close_immediately() {
        let mut config = MoverConfig::vertical_slice("SPY");
        config.windows = vec![MoverWindow {
            name: "session".to_owned(),
            seconds: 23_400,
        }];
        let mut engine = MoverEngine::new(config, "test").unwrap();
        let (event, mut snapshot) = frame(1, 103.0, 1_000.0);
        Arc::make_mut(&mut snapshot.symbols)
            .get_mut("SPY")
            .unwrap()
            .summary = Some(json!({
            "fields": {"prevDayClosePrice": 100.0}
        }));

        let output = engine.apply(&event, &snapshot).unwrap();

        assert_eq!(output[0].direction, MoverDirection::Up);
        assert_eq!(output[0].direction_rank, Some(1));
        assert_eq!(output[0].status, MoverStatus::Mover);
        assert!((output[0].absolute_return.unwrap() - 0.03).abs() < 1.0e-12);
        assert!(
            !output[0]
                .reason_codes
                .contains(&"INSUFFICIENT_WINDOW_HISTORY".to_owned())
        );
    }

    #[test]
    fn gainers_and_losers_receive_independent_direction_ranks() {
        fn draft(symbol: &str, absolute_return: f64) -> Draft {
            Draft {
                eligible_for_rank: true,
                observation: MoverObservation {
                    mover_observation_id: MoverObservationId::derived(symbol),
                    snapshot_id: SnapshotId::derived("directional-rank-snapshot"),
                    symbol: symbol.to_owned(),
                    decision_timestamp: Utc.timestamp_opt(1_800_000_000, 0).unwrap(),
                    trading_session_date: "2027-01-15".to_owned(),
                    window: MoverWindow {
                        name: "session".to_owned(),
                        seconds: 23_400,
                    },
                    price: Some(100.0),
                    absolute_return: Some(absolute_return),
                    relative_return: None,
                    volume_ratio: None,
                    realized_volatility_change: None,
                    implied_volatility_change: None,
                    direction: move_direction(Some(absolute_return)),
                    rank: None,
                    previous_rank: None,
                    rank_velocity: None,
                    direction_rank: None,
                    previous_direction_rank: None,
                    direction_rank_velocity: None,
                    rank_persistence: 0,
                    spread_quality: Some(1.0),
                    data_freshness_ms: Some(0),
                    score: Some(absolute_return.abs()),
                    status: MoverStatus::NonMover,
                    reason_codes: Vec::new(),
                    config_hash: ConfigHash("0".repeat(64)),
                    code_version: "test".to_owned(),
                },
            }
        }

        let mut drafts = vec![
            draft("UP2", 0.02),
            draft("DOWN1", -0.05),
            draft("UP1", 0.04),
            draft("DOWN2", -0.01),
        ];
        rank_drafts(&mut drafts);
        let ranks = drafts
            .iter()
            .map(|draft| {
                (
                    draft.observation.symbol.as_str(),
                    draft.observation.direction_rank,
                )
            })
            .collect::<BTreeMap<_, _>>();
        assert_eq!(ranks["UP1"], Some(1));
        assert_eq!(ranks["UP2"], Some(2));
        assert_eq!(ranks["DOWN1"], Some(1));
        assert_eq!(ranks["DOWN2"], Some(2));
    }

    #[test]
    fn deterministic_move_becomes_ranked_mover() {
        let mut config = MoverConfig::vertical_slice("SPY");
        config.windows = vec![MoverWindow {
            name: "10s".to_owned(),
            seconds: 10,
        }];
        config.maximum_freshness_ms = 1_000;
        let mut first = MoverEngine::new(config.clone(), "test").unwrap();
        let mut second = MoverEngine::new(config, "test").unwrap();
        let mut left = Vec::new();
        let mut right = Vec::new();
        for (at, price, volume) in [
            (0, 100.0, 1_000.0),
            (10, 101.0, 1_100.0),
            (20, 102.0, 1_250.0),
        ] {
            let (event, snapshot) = frame(at, price, volume);
            left = first.apply(&event, &snapshot).unwrap();
            right = second.apply(&event, &snapshot).unwrap();
        }
        assert_eq!(left, right);
        assert_eq!(left[0].rank, Some(1));
        assert_eq!(left[0].status, MoverStatus::Mover);
        assert_eq!(left[0].rank_persistence, 2);
    }

    #[test]
    fn broker_session_date_resets_intraday_history_and_rank_state() {
        let mut config = MoverConfig::vertical_slice("SPY");
        config.windows = vec![MoverWindow {
            name: "10s".to_owned(),
            seconds: 10,
        }];
        let mut engine = MoverEngine::new(config, "test").unwrap();
        let (first_event, mut first_snapshot) = frame(0, 100.0, 1_000.0);
        Arc::make_mut(&mut first_snapshot.reference).insert(
            "EQUITY_SESSION_STATE".to_owned(),
            json!({"data":{"state":"Open","open-at":"2027-01-15T14:30:00Z"}}),
        );
        engine.apply(&first_event, &first_snapshot).unwrap();
        let (second_event, mut second_snapshot) = frame(10, 101.0, 1_100.0);
        second_snapshot.reference = first_snapshot.reference.clone();
        let day_one = engine.apply(&second_event, &second_snapshot).unwrap();
        assert_eq!(day_one[0].status, MoverStatus::Mover);
        assert_eq!(day_one[0].trading_session_date, "2027-01-15");

        let (next_event, mut next_snapshot) = frame(20, 102.0, 1_200.0);
        Arc::make_mut(&mut next_snapshot.reference).insert(
            "EQUITY_SESSION_STATE".to_owned(),
            json!({"data":{"state":"Open","open-at":"2027-01-16T14:30:00Z"}}),
        );
        let day_two = engine.apply(&next_event, &next_snapshot).unwrap();
        assert_eq!(day_two[0].trading_session_date, "2027-01-16");
        assert_eq!(day_two[0].status, MoverStatus::Ineligible);
        assert_eq!(day_two[0].rank_persistence, 0);
        assert!(
            day_two[0]
                .reason_codes
                .contains(&"INSUFFICIENT_WINDOW_HISTORY".to_owned())
        );
    }

    #[test]
    fn stale_health_fails_closed() {
        let mut config = MoverConfig::vertical_slice("SPY");
        config.windows = vec![MoverWindow {
            name: "1s".to_owned(),
            seconds: 1,
        }];
        let mut engine = MoverEngine::new(config, "test").unwrap();
        let (event, snapshot) = frame(0, 100.0, 1_000.0);
        engine.apply(&event, &snapshot).unwrap();
        let (event, mut later) = frame(1, 101.0, 1_100.0);
        later.data_health.as_mut().unwrap().state = "STALE".to_owned();
        let output = engine.apply(&event, &later).unwrap();
        assert_eq!(output[0].status, MoverStatus::Ineligible);
        assert!(
            output[0]
                .reason_codes
                .contains(&"UNHEALTHY_FEED".to_owned())
        );
    }

    #[test]
    fn session_window_uses_one_anchor_without_retaining_a_day_of_ticks() {
        let mut config = MoverConfig::vertical_slice("SPY");
        config.windows = vec![MoverWindow {
            name: "session".to_owned(),
            seconds: 23_400,
        }];
        let mut engine = MoverEngine::new(config, "test").unwrap();
        let mut latest = Vec::new();
        for minute in 0_i64..=390 {
            let second = minute * 60;
            let price = 100.0 + f64::from(i32::try_from(minute).unwrap()) * 0.01;
            let volume = 1_000.0 + f64::from(i32::try_from(minute).unwrap()) * 100.0;
            let (event, snapshot) = frame(second, price, volume);
            latest = engine.apply(&event, &snapshot).unwrap();
        }
        assert_eq!(latest[0].status, MoverStatus::Mover);
        assert_eq!(latest[0].rank, Some(1));
        assert!(latest[0].absolute_return.unwrap() > 0.03);
        assert!(engine.retained_sample_count() <= 3);
        assert_eq!(engine.rolling_history_seconds(), 2);
        assert_eq!(
            latest[0].decision_timestamp,
            Utc.timestamp_opt(1_800_023_400, 0).unwrap()
        );
    }

    #[test]
    fn high_frequency_ticks_are_coalesced_and_history_is_bounded() {
        let mut config = MoverConfig::vertical_slice("SPY");
        config.decision_interval_ms = 30_000;
        let mut engine = MoverEngine::new(config, "test").unwrap();
        for second in 0_i64..4_000 {
            for millisecond in [0_i64, 200, 400, 600, 800] {
                let second_value = f64::from(i32::try_from(second).unwrap());
                let millisecond_value = f64::from(i32::try_from(millisecond).unwrap());
                let (mut event, mut snapshot) = frame(
                    second,
                    100.0 + second_value / 10_000.0 + millisecond_value / 1_000_000.0,
                    1_000.0 + second_value,
                );
                let at = event.decision_timestamp + Duration::milliseconds(millisecond);
                event.decision_timestamp = at;
                snapshot.as_of = at;
                engine.apply(&event, &snapshot).unwrap();
            }
        }

        assert_eq!(engine.rolling_history_seconds(), 1_800);
        assert!(engine.retained_sample_count() <= 1_802);
    }
}
