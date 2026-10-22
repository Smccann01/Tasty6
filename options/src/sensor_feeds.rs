//! File-backed sensor feeds: market-metrics cache, daily bars, index agreement, and calendar.

use crate::sensor::{
    EvidenceTag, SELECTOR_VERSION, SENSOR_CACHE_TTL_SECS, SENSOR_VERSION, SensorHysteresis,
    SensorInputs, observe_sensor, select_strategy,
};
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SensorCache {
    pub version: String,
    pub cached_at: Option<DateTime<Utc>>,
    pub vix: Option<f64>,
    pub vix_as_of: Option<DateTime<Utc>>,
    #[serde(default)]
    pub metrics: BTreeMap<String, SymbolMetrics>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SymbolMetrics {
    pub iv_rank: Option<f64>,
    pub iv_minus_hv: Option<f64>,
    pub iv_5d_change: Option<f64>,
    pub liquidity_rating: Option<f64>,
    pub next_earnings: Option<NaiveDate>,
    pub implied_volatility: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DailyBarCache {
    pub version: String,
    #[serde(default)]
    pub symbols: BTreeMap<String, Vec<DailyBar>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DailyBar {
    pub date: NaiveDate,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DailyTrendSnapshot {
    pub sma20: f64,
    pub sma50: Option<f64>,
    pub atr10: Option<f64>,
    pub prev_close: f64,
    pub score: f64,
    pub momentum: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EconomicCalendar {
    pub version: String,
    pub expires_on: Option<NaiveDate>,
    #[serde(default)]
    pub events: Vec<EconomicEvent>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EconomicEvent {
    pub date: NaiveDate,
    pub kind: String,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SensorReplayFrame {
    pub at: DateTime<Utc>,
    pub symbol: String,
    pub two_expiries: bool,
    pub inputs: SensorInputs,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SensorReplayPick {
    pub at: DateTime<Utc>,
    pub symbol: String,
    pub direction: String,
    pub vol_level: String,
    pub state: String,
    pub no_trade: bool,
    pub primary_template_id: Option<String>,
    pub reasons: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SensorReplayReport {
    pub version: String,
    pub selector_version: String,
    pub frame_count: usize,
    pub no_trade_count: usize,
    pub picks_by_state: BTreeMap<String, BTreeMap<String, u64>>,
    pub frames: Vec<SensorReplayPick>,
}

impl SensorCache {
    #[must_use]
    pub fn is_fresh(&self, now: DateTime<Utc>) -> bool {
        self.cached_at.is_some_and(|cached_at| {
            (now - cached_at).num_seconds() >= 0
                && (now - cached_at).num_seconds() <= SENSOR_CACHE_TTL_SECS
        })
    }

    #[must_use]
    pub fn metric(&self, symbol: &str, now: DateTime<Utc>) -> Option<&SymbolMetrics> {
        if !self.is_fresh(now) {
            return None;
        }
        self.metrics.get(symbol)
    }

    #[must_use]
    pub fn vix_value(&self, now: DateTime<Utc>) -> Option<f64> {
        if !self.is_fresh(now) {
            return None;
        }
        self.vix
    }
}

/// Loads a timestamped market-metrics cache. Missing or malformed files return empty.
#[must_use]
pub fn load_sensor_cache(path: &Path) -> SensorCache {
    read_json(path).unwrap_or_else(|| SensorCache {
        version: "sensor-cache-v1".to_owned(),
        ..SensorCache::default()
    })
}

/// Loads accumulated daily bars. Missing files return empty.
#[must_use]
pub fn load_daily_bar_cache(path: &Path) -> DailyBarCache {
    read_json(path).unwrap_or_else(|| DailyBarCache {
        version: "daily-bars-v1".to_owned(),
        ..DailyBarCache::default()
    })
}

/// Loads the FOMC/CPI/jobs calendar. Missing files return empty.
#[must_use]
pub fn load_economic_calendar(path: &Path) -> EconomicCalendar {
    read_json(path).unwrap_or_else(|| EconomicCalendar {
        version: "economic-calendar-v1".to_owned(),
        ..EconomicCalendar::default()
    })
}

fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> Option<T> {
    let bytes = std::fs::read(path).ok()?;
    serde_json::from_slice(&bytes).ok()
}

impl EconomicCalendar {
    #[must_use]
    pub fn is_current(&self, today: NaiveDate) -> bool {
        self.expires_on.is_some_and(|expires| today <= expires)
    }

    #[must_use]
    pub fn macro_on(&self, today: NaiveDate) -> bool {
        self.is_current(today)
            && self.events.iter().any(|event| {
                event.date == today && matches!(event.kind.as_str(), "FOMC" | "CPI" | "JOBS")
            })
    }

    #[must_use]
    pub fn evidence(&self, today: NaiveDate) -> EvidenceTag {
        if self.is_current(today) {
            EvidenceTag::Real
        } else {
            EvidenceTag::Missing
        }
    }
}

/// True when next earnings is today or tomorrow (0–5 DTE stand-aside window).
#[must_use]
pub fn earnings_inside_window(next: Option<NaiveDate>, today: NaiveDate) -> bool {
    next.is_some_and(|date| {
        let delta = (date - today).num_days();
        (0..=1).contains(&delta)
    })
}

/// Combines SPY/QQQ/IWM up-probabilities into a −100..+100 context score.
#[must_use]
pub fn index_agreement_score(probabilities: &[Option<f64>]) -> Option<f64> {
    let scores = probabilities
        .iter()
        .filter_map(|item| {
            item.map(|probability| ((probability - 0.5) * 200.0).clamp(-100.0, 100.0))
        })
        .collect::<Vec<_>>();
    if scores.len() < 2 {
        None
    } else {
        average(&scores)
    }
}

/// Merges completed historical daily bars. Existing same-date bars keep the wider high/low.
pub fn merge_daily_bars(cache: &mut DailyBarCache, symbol: &str, bars: &[DailyBar]) {
    for bar in bars {
        if !bar.close.is_finite() || bar.close <= 0.0 {
            continue;
        }
        let series = cache
            .symbols
            .entry(symbol.to_ascii_uppercase())
            .or_default();
        if let Some(existing) = series.iter_mut().find(|item| item.date == bar.date) {
            existing.open = bar.open;
            existing.high = existing.high.max(bar.high);
            existing.low = existing.low.min(bar.low);
            existing.close = bar.close;
        } else {
            series.push(*bar);
        }
        series.sort_by_key(|item| item.date);
        let excess = series.len().saturating_sub(80);
        if excess > 0 {
            series.drain(..excess);
        }
    }
}

/// Maps a 5-day IV index change into the sensor expanding-z units (0.8 ≈ +2 vol points).
#[must_use]
pub fn iv_5d_change_to_acceleration_z(change: f64) -> f64 {
    change / 0.02
}

/// Builds a replay frame from a `TastyCast` forecast payload plus cached feeds.
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn sensor_frame_from_tastycast_forecast(
    payload: &serde_json::Value,
    extras: &SensorReplayContext,
) -> Option<SensorReplayFrame> {
    let symbol = payload.get("symbol")?.as_str()?.to_ascii_uppercase();
    let at = payload
        .get("decisionTimestamp")
        .and_then(serde_json::Value::as_str)
        .and_then(|value| DateTime::parse_from_rfc3339(value).ok())
        .map(|value| value.with_timezone(&Utc))?;
    let probability_up = payload
        .get("horizons")
        .and_then(serde_json::Value::as_array)
        .and_then(|horizons| {
            horizons
                .iter()
                .find(|horizon| {
                    horizon
                        .get("horizonSeconds")
                        .and_then(serde_json::Value::as_u64)
                        == Some(300)
                })
                .or_else(|| horizons.first())
                .and_then(|horizon| {
                    horizon
                        .get("probabilityUp")
                        .and_then(serde_json::Value::as_f64)
                })
        });
    let quality = payload.get("quality").and_then(serde_json::Value::as_str);
    let regime = payload
        .get("regime")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned);
    let live_price = payload
        .get("sourcePrice")
        .and_then(serde_json::Value::as_f64);
    let today = at.date_naive();
    let metrics = extras.cache.metrics.get(&symbol);
    let mut evidence = extras.assumed_evidence();
    if metrics.is_some() {
        evidence.iv_rank = EvidenceTag::Real;
        evidence.iv_minus_hv = EvidenceTag::Real;
        evidence.liquidity = EvidenceTag::Real;
        evidence.earnings = EvidenceTag::Real;
        evidence.tradability = EvidenceTag::Real;
    }
    evidence.macro_event = extras.calendar.evidence(today);
    let daily =
        live_price.and_then(|price| compute_daily_trend(&extras.bars, &symbol, today, price));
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
        extras.index_p_up.get("SPY").copied(),
        extras.index_p_up.get("QQQ").copied(),
        extras.index_p_up.get("IWM").copied(),
    ]);
    evidence.index_context = if context.is_some() {
        EvidenceTag::Real
    } else {
        EvidenceTag::Missing
    };
    let iv_rank = metrics
        .and_then(|item| item.iv_rank)
        .or(match regime.as_deref() {
            Some("HIGH_VOLATILITY") => Some(60.0),
            Some("LOW_VOLATILITY") => Some(20.0),
            _ => Some(40.0),
        });
    if metrics.and_then(|item| item.iv_rank).is_none() {
        evidence.iv_rank = EvidenceTag::Proxy;
    }
    Some(SensorReplayFrame {
        at,
        symbol,
        two_expiries: extras.two_expiries,
        inputs: SensorInputs {
            probability_up,
            forecast_quality_low: quality.is_some_and(|item| {
                item.eq_ignore_ascii_case("LOW") || item.eq_ignore_ascii_case("ABSTAIN")
            }),
            regime,
            iv_rank,
            iv_acceleration_z: metrics
                .and_then(|item| item.iv_5d_change)
                .map(iv_5d_change_to_acceleration_z),
            iv_minus_hv: metrics.and_then(|item| item.iv_minus_hv),
            daily_trend_score: daily.map(|item| item.score),
            momentum_atr: daily.and_then(|item| item.momentum),
            context_score: context,
            vix: extras.cache.vix,
            liquidity_rating: metrics.and_then(|item| item.liquidity_rating),
            earnings_inside_window: earnings_inside_window(
                metrics.and_then(|item| item.next_earnings),
                today,
            ),
            macro_inside_window: extras.calendar.macro_on(today),
            evidence,
            ..SensorInputs::default()
        },
    })
}

#[derive(Clone, Debug, Default)]
pub struct SensorReplayContext {
    pub cache: SensorCache,
    pub bars: DailyBarCache,
    pub calendar: EconomicCalendar,
    pub index_p_up: BTreeMap<String, f64>,
    pub two_expiries: bool,
}

impl SensorReplayContext {
    fn assumed_evidence(&self) -> crate::sensor::SensorEvidence {
        let mut evidence = crate::sensor::SensorEvidence::assumed_real();
        evidence.vix = if self.cache.vix.is_some() {
            EvidenceTag::Real
        } else {
            EvidenceTag::Missing
        };
        evidence
    }
}

/// Inserts or updates today's bar from a live print. SMA/ATR ignore the in-progress day.
pub fn upsert_daily_bar(cache: &mut DailyBarCache, symbol: &str, date: NaiveDate, price: f64) {
    if !price.is_finite() || price <= 0.0 {
        return;
    }
    let bars = cache
        .symbols
        .entry(symbol.to_ascii_uppercase())
        .or_default();
    if let Some(bar) = bars.iter_mut().rev().find(|bar| bar.date == date) {
        bar.high = bar.high.max(price);
        bar.low = bar.low.min(price);
        bar.close = price;
    } else {
        bars.push(DailyBar {
            date,
            open: price,
            high: price,
            low: price,
            close: price,
        });
        bars.sort_by_key(|bar| bar.date);
    }
    let excess = bars.len().saturating_sub(80);
    if excess > 0 {
        bars.drain(..excess);
    }
}

/// 20/50 SMA and 10-day ATR from completed daily bars, scored against live price.
#[must_use]
pub fn compute_daily_trend(
    cache: &DailyBarCache,
    symbol: &str,
    today: NaiveDate,
    live_price: f64,
) -> Option<DailyTrendSnapshot> {
    let bars = cache.symbols.get(&symbol.to_ascii_uppercase())?;
    let completed = bars
        .iter()
        .filter(|bar| bar.date < today)
        .copied()
        .collect::<Vec<_>>();
    if completed.len() < 20 {
        return None;
    }
    let sma20 = mean_close(&completed[completed.len() - 20..])?;
    let sma50 = (completed.len() >= 50)
        .then(|| mean_close(&completed[completed.len() - 50..]))
        .flatten();
    let atr10 = atr(&completed, 10);
    let prev_close = completed.last()?.close;
    let atr_for_score = atr10.filter(|value| *value > 0.0).unwrap_or(sma20 * 0.01);
    let vs20 = ((live_price - sma20) / atr_for_score.max(1e-6) * 40.0).clamp(-80.0, 80.0);
    let vs50 = sma50.map_or(0.0, |sma| if live_price >= sma { 20.0 } else { -20.0 });
    let momentum = atr10
        .filter(|value| *value > 0.0)
        .map(|atr| ((live_price - prev_close) / atr).clamp(-2.5, 2.5));
    Some(DailyTrendSnapshot {
        sma20,
        sma50,
        atr10,
        prev_close,
        score: (vs20 + vs50).clamp(-100.0, 100.0),
        momentum,
    })
}

fn mean_close(bars: &[DailyBar]) -> Option<f64> {
    let n = i32::try_from(bars.len()).ok()?;
    (n > 0).then(|| bars.iter().map(|bar| bar.close).sum::<f64>() / f64::from(n))
}

fn average(values: &[f64]) -> Option<f64> {
    let n = i32::try_from(values.len()).ok()?;
    (n > 0).then(|| values.iter().sum::<f64>() / f64::from(n))
}

fn atr(bars: &[DailyBar], period: usize) -> Option<f64> {
    if bars.len() < period + 1 {
        return None;
    }
    let window = &bars[bars.len() - (period + 1)..];
    let mut ranges = Vec::with_capacity(period);
    for pair in window.windows(2) {
        let prior = pair[0].close;
        let bar = pair[1];
        let tr = (bar.high - bar.low)
            .max((bar.high - prior).abs())
            .max((bar.low - prior).abs());
        ranges.push(tr);
    }
    if ranges.len() < period {
        return None;
    }
    average(&ranges)
}

/// Replays recorded sensor frames with hysteresis and groups picks by market state.
#[must_use]
pub fn replay_sensor_frames(frames: &[SensorReplayFrame]) -> SensorReplayReport {
    let mut memory = BTreeMap::<String, SensorHysteresis>::new();
    let mut picks_by_state = BTreeMap::<String, BTreeMap<String, u64>>::new();
    let mut picks = Vec::with_capacity(frames.len());
    let mut no_trade_count = 0;
    for frame in frames {
        let prior = memory.get(&frame.symbol);
        let (reading, next) = observe_sensor(&frame.inputs, prior);
        memory.insert(frame.symbol.clone(), next);
        let choice = select_strategy(&reading, frame.two_expiries);
        let state = format!("{:?}/{:?}", reading.direction, reading.vol_level);
        if choice.no_trade {
            no_trade_count += 1;
        }
        let pick_key = if choice.no_trade {
            "NO_TRADE".to_owned()
        } else {
            choice
                .primary_template_id
                .clone()
                .unwrap_or_else(|| "NO_TRADE".to_owned())
        };
        *picks_by_state
            .entry(state.clone())
            .or_default()
            .entry(pick_key)
            .or_default() += 1;
        picks.push(SensorReplayPick {
            at: frame.at,
            symbol: frame.symbol.clone(),
            direction: format!("{:?}", reading.direction),
            vol_level: format!("{:?}", reading.vol_level),
            state,
            no_trade: choice.no_trade,
            primary_template_id: choice.primary_template_id,
            reasons: choice.reasons,
        });
    }
    SensorReplayReport {
        version: SENSOR_VERSION.to_owned(),
        selector_version: SELECTOR_VERSION.to_owned(),
        frame_count: frames.len(),
        no_trade_count,
        picks_by_state,
        frames: picks,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sensor::SensorEvidence;
    use chrono::TimeZone;

    fn bar(day: u32, close: f64) -> DailyBar {
        DailyBar {
            date: NaiveDate::from_ymd_opt(2026, 8, day).unwrap(),
            open: close - 1.0,
            high: close + 1.0,
            low: close - 1.5,
            close,
        }
    }

    #[test]
    fn index_agreement_needs_two_legs() {
        assert!(index_agreement_score(&[Some(0.7), None, None]).is_none());
        let score = index_agreement_score(&[Some(0.7), Some(0.6), Some(0.55)]).unwrap();
        assert!((score - 23.333).abs() < 0.1);
    }

    #[test]
    fn daily_trend_requires_twenty_completed_bars() {
        let mut cache = DailyBarCache {
            version: "daily-bars-v1".to_owned(),
            symbols: BTreeMap::new(),
        };
        let mut closes = Vec::new();
        for day in 1..=25 {
            closes.push(bar(day, 100.0 + f64::from(day)));
        }
        cache.symbols.insert("SPY".to_owned(), closes);
        let today = NaiveDate::from_ymd_opt(2026, 8, 26).unwrap();
        let trend = compute_daily_trend(&cache, "SPY", today, 130.0).unwrap();
        assert!(trend.sma20 > 110.0);
        assert!(trend.score > 0.0);
        assert!(trend.momentum.is_some());
    }

    #[test]
    fn calendar_stand_aside_on_event_day() {
        let calendar = EconomicCalendar {
            version: "economic-calendar-v1".to_owned(),
            expires_on: NaiveDate::from_ymd_opt(2026, 12, 31),
            events: vec![EconomicEvent {
                date: NaiveDate::from_ymd_opt(2026, 10, 14).unwrap(),
                kind: "CPI".to_owned(),
                label: "CPI".to_owned(),
            }],
        };
        let today = NaiveDate::from_ymd_opt(2026, 10, 14).unwrap();
        assert!(calendar.macro_on(today));
        assert_eq!(calendar.evidence(today), EvidenceTag::Real);
        assert!(!calendar.macro_on(NaiveDate::from_ymd_opt(2026, 10, 15).unwrap()));
    }

    #[test]
    fn five_day_iv_change_maps_to_expanding_z() {
        assert!((iv_5d_change_to_acceleration_z(0.02) - 1.0).abs() < f64::EPSILON);
        assert!(iv_5d_change_to_acceleration_z(0.021) >= 0.8);
    }

    #[test]
    fn tastycast_forecast_becomes_a_replay_frame() {
        let payload = serde_json::json!({
            "symbol": "SPY",
            "decisionTimestamp": "2026-09-25T19:27:15Z",
            "sourcePrice": 770.42,
            "regime": "LOW_VOLATILITY",
            "quality": "MEDIUM",
            "horizons": [
                {"horizonSeconds": 60, "probabilityUp": 0.67},
                {"horizonSeconds": 300, "probabilityUp": 0.70}
            ]
        });
        let frame = sensor_frame_from_tastycast_forecast(&payload, &SensorReplayContext::default())
            .unwrap();
        assert_eq!(frame.symbol, "SPY");
        assert_eq!(frame.inputs.probability_up, Some(0.70));
        assert_eq!(frame.inputs.regime.as_deref(), Some("LOW_VOLATILITY"));
        assert_eq!(frame.inputs.iv_rank, Some(20.0));
        assert_eq!(frame.inputs.evidence.iv_rank, EvidenceTag::Proxy);
    }

    #[test]
    fn replay_groups_picks_by_state() {
        let at = Utc.with_ymd_and_hms(2026, 9, 21, 16, 0, 0).unwrap();
        let frames = vec![
            SensorReplayFrame {
                at,
                symbol: "SPY".to_owned(),
                two_expiries: false,
                inputs: SensorInputs {
                    probability_up: Some(0.50),
                    iv_rank: Some(62.0),
                    evidence: SensorEvidence::assumed_real(),
                    ..SensorInputs::default()
                },
            },
            SensorReplayFrame {
                at,
                symbol: "QQQ".to_owned(),
                two_expiries: false,
                inputs: SensorInputs {
                    probability_up: Some(0.70),
                    iv_rank: Some(18.0),
                    evidence: SensorEvidence::assumed_real(),
                    ..SensorInputs::default()
                },
            },
        ];
        let report = replay_sensor_frames(&frames);
        assert_eq!(report.frame_count, 2);
        assert_eq!(report.no_trade_count, 0);
        assert_eq!(
            report.picks_by_state["Neutral/High"]["IRON_CONDOR_INTRADAY"],
            1
        );
        assert_eq!(
            report.picks_by_state["Up/Low"]["BULL_CALL_DEBIT_INTRADAY"],
            1
        );
    }
}
