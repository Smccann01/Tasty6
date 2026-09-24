//! Causal lookback: re-forecast history with current models, explain misses, optionally warm calibrators.
#![allow(
    clippy::cast_precision_loss,
    clippy::too_many_arguments,
    clippy::too_many_lines
)]

use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use clap::Parser;
use journal::JournalReader;
use rayon::prelude::*;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use tasty6_core::{EventEnvelope, SnapshotId};
use tasty6_prediction::PriceSample;
use tasty6_tastycast::{
    AdaptiveConformalCalibrator, AdaptiveDirectionCalibrator, AdaptiveFactorResidual,
    AdaptiveModelSkill, FACTOR_RESIDUAL_VERSION, FactorSnapshot, ForecastQuality,
    MODEL_SKILL_VERSION, ModelStatus, TastyCastConfig, TastyCastForecast, after_hours_chop_skip,
    apply_factor_residual, forecast_at_with_skill, is_us_equity_regular_hours, score_horizon,
};

const CONFORMAL_VERSION: &str = "TASTYCAST_ADAPTIVE_CONFORMAL_V2";
const DIRECTION_VERSION: &str = "TASTYCAST_DIRECTION_CALIBRATION_V2_PRIOR_DAY_MONOTONE";
const LOOKBACK_REPORT_VERSION: &str = "TASTYCAST_LOOKBACK_REPORT_V1";
const LOOKBACK_ATLAS_VERSION: &str = "TASTYCAST_LOOKBACK_ATLAS_V1";
const MIN_SAMPLES: usize = 32;
const MAX_SAMPLES: usize = 2_100;

#[derive(Debug, Parser)]
#[command(
    name = "tasty6-forecast-lookback",
    about = "Causal lookback learner and error atlas"
)]
struct Arguments {
    /// Glob or list of completed session roots containing normalized.t6j.
    #[arg(long, required = true)]
    sessions: Vec<PathBuf>,
    #[arg(long, default_value = "data/learning")]
    learning_root: PathBuf,
    #[arg(long, default_value_t = 15)]
    stride_seconds: i64,
    #[arg(long, default_value = "SPY")]
    context_symbol: String,
    /// Write conformal/direction/skill checkpoints if HIGH direction clears the gate.
    #[arg(long, default_value_t = false)]
    write_calibration: bool,
    /// Write factor-residual checkpoint if the same gate clears.
    #[arg(long, default_value_t = false)]
    write_residual: bool,
}

#[derive(Clone)]
struct Pending {
    forecast: TastyCastForecast,
    snapshot: FactorSnapshot,
    raw_expected: f64,
    horizon_seconds: u32,
}

#[derive(Default)]
struct Totals {
    n: u64,
    high: u64,
    medium: u64,
    low: u64,
    abstain: u64,
    dir_hits: u64,
    dir_n: u64,
    high_dir_hits: u64,
    high_dir_n: u64,
    brier: f64,
    high_brier: f64,
    cover80: u64,
    cover50: u64,
    after_hours_chop_high: u64,
}

fn main() -> Result<()> {
    let arguments = Arguments::parse();
    if arguments.stride_seconds < 5 {
        bail!("stride-seconds must be at least 5");
    }
    let mut samples: BTreeMap<String, Vec<PriceSample>> = BTreeMap::new();
    for root in expand_sessions(&arguments.sessions)? {
        load_session_prices(&root, &mut samples)?;
    }
    let config = TastyCastConfig::default();
    let mut skill = AdaptiveModelSkill::new(MODEL_SKILL_VERSION, 30, 512)?;
    let mut conformal = AdaptiveConformalCalibrator::new(CONFORMAL_VERSION, 30, 512)?;
    let mut direction = AdaptiveDirectionCalibrator::new(DIRECTION_VERSION, 30, 512)?;
    let mut residual = AdaptiveFactorResidual::new();
    let mut pending: HashMap<String, VecDeque<Pending>> = HashMap::new();
    let mut totals = Totals::default();
    let mut atlas: BTreeMap<String, AtlasBin> = BTreeMap::new();
    let mut members: BTreeMap<String, MemberBin> = BTreeMap::new();
    let context = arguments.context_symbol.trim().to_ascii_uppercase();

    let mut times = BTreeSet::new();
    for series in samples.values() {
        for sample in series {
            times.insert(sample.timestamp);
        }
    }
    let buckets = bucket_decision_times(times, arguments.stride_seconds);
    for now in buckets {
        for (symbol, series) in &samples {
            let Some(price) = latest_price_at(series, now) else {
                continue;
            };
            resolve(
                symbol,
                now,
                price,
                &mut pending,
                &mut conformal,
                &mut direction,
                &mut skill,
                &mut residual,
                &mut totals,
                &mut atlas,
                &mut members,
            )?;
        }
        let spy_series = samples.get(&context).map(Vec::as_slice);
        let produced: Vec<(String, TastyCastForecast, FactorSnapshot)> = samples
            .par_iter()
            .filter_map(|(symbol, series)| {
                forecast_one(&config, symbol, series, now, &skill, &residual, spy_series)
            })
            .collect();
        for (symbol, forecast, snapshot) in produced {
            let queue = pending.entry(symbol).or_default();
            for horizon in &forecast.horizons {
                queue.push_back(Pending {
                    forecast: forecast.clone(),
                    snapshot: snapshot.clone(),
                    raw_expected: horizon.expected_return,
                    horizon_seconds: horizon.horizon_seconds,
                });
            }
        }
    }

    let report = build_report(&totals, &members);
    let atlas_report = build_atlas(&atlas);
    println!("{}", serde_json::to_string_pretty(&report)?);
    let daily = arguments.learning_root.join("daily");
    fs::create_dir_all(&daily)?;
    let date = Utc::now().date_naive();
    fs::write(
        daily.join(format!("lookback-{date}.json")),
        serde_json::to_vec_pretty(&report)?,
    )?;
    fs::write(
        daily.join(format!("lookback-atlas-{date}.json")),
        serde_json::to_vec_pretty(&atlas_report)?,
    )?;

    let high_n = totals.high_dir_n;
    let high_hit = if high_n == 0 {
        0.0
    } else {
        totals.high_dir_hits as f64 / high_n as f64
    };
    let gate_ok = high_n >= 200 && high_hit >= 0.55;
    println!(
        "HIGH direction {:.1}% on {high_n} rows; after-hours CHOP marked HIGH: {}",
        high_hit * 100.0,
        totals.after_hours_chop_high
    );
    if arguments.write_calibration || arguments.write_residual {
        if !gate_ok {
            bail!(
                "refusing calibration write: HIGH direction {high_hit:.3} on {high_n} rows (need ≥55% on ≥200)"
            );
        }
        let cal = arguments.learning_root.join("calibration");
        fs::create_dir_all(&cal)?;
        if arguments.write_calibration {
            write_json(&cal.join("adaptive-conformal-state.json"), &conformal)?;
            write_json(&cal.join("adaptive-direction-state.json"), &direction)?;
            write_json(&cal.join("adaptive-model-skill.json"), &skill)?;
        }
        if arguments.write_residual {
            write_json(&cal.join("factor-residual-v1.json"), &residual)?;
        }
        println!("wrote calibration under {}", cal.display());
    }
    let _ = FACTOR_RESIDUAL_VERSION;
    Ok(())
}

#[derive(Default)]
struct AtlasBin {
    n: u64,
    misses: u64,
    high_n: u64,
    high_hits: u64,
}

#[derive(Default)]
struct MemberBin {
    n: u64,
    dir_hits: u64,
    brier: f64,
    abs_mu: f64,
    sigma: f64,
}

fn expand_sessions(paths: &[PathBuf]) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    for path in paths {
        let text = path.to_string_lossy();
        if text.contains('*') || text.contains('?') {
            for entry in glob_simple(&text)? {
                if entry.join("normalized.t6j").exists() {
                    out.push(entry);
                }
            }
        } else if path.join("normalized.t6j").exists() {
            out.push(path.clone());
        } else if path.is_file() {
            out.push(path.parent().unwrap_or(path).to_path_buf());
        }
    }
    out.sort();
    out.dedup();
    if out.is_empty() {
        bail!("no session roots with normalized.t6j");
    }
    Ok(out)
}

fn glob_simple(pattern: &str) -> Result<Vec<PathBuf>> {
    let path = Path::new(pattern);
    let parent = path.parent().unwrap_or(Path::new("."));
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let (prefix, suffix) = match name.split_once('*') {
        Some((prefix, rest)) => (prefix, rest.rsplit('*').next().unwrap_or(rest)),
        None => (name, ""),
    };
    let mut out = Vec::new();
    for entry in fs::read_dir(parent)? {
        let entry = entry?;
        let fname = entry.file_name();
        let text = fname.to_string_lossy();
        if text.starts_with(prefix) && text.ends_with(suffix) && entry.path().is_dir() {
            out.push(entry.path());
        }
    }
    Ok(out)
}

fn load_session_prices(
    root: &Path,
    samples: &mut BTreeMap<String, Vec<PriceSample>>,
) -> Result<()> {
    let path = root.join("normalized.t6j");
    let mut reader =
        JournalReader::open(&path).with_context(|| format!("open {}", path.display()))?;
    while let Some(record) = reader.read_next()? {
        let Ok(event) = record.to_event() else {
            continue;
        };
        ingest_price(&event, samples);
    }
    for series in samples.values_mut() {
        series.sort_by_key(|sample| sample.timestamp);
        series.dedup_by_key(|sample| sample.timestamp);
    }
    Ok(())
}

fn ingest_price(event: &EventEnvelope, samples: &mut BTreeMap<String, Vec<PriceSample>>) {
    if !matches!(event.event_type.as_str(), "MARKET_QUOTE" | "MARKET_TRADE") {
        return;
    }
    let Some(symbol) = event
        .payload
        .get("symbol")
        .and_then(Value::as_str)
        .map(str::to_ascii_uppercase)
    else {
        return;
    };
    let Some(price) = market_price(event) else {
        return;
    };
    let second = event.decision_timestamp.timestamp();
    samples
        .entry(symbol.clone())
        .or_default()
        .push(PriceSample {
            timestamp: event.decision_timestamp,
            price,
            snapshot_id: SnapshotId::derived(&format!("lookback/{symbol}/{second}")),
        });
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

fn bucket_decision_times(
    times: impl IntoIterator<Item = DateTime<Utc>>,
    stride_seconds: i64,
) -> Vec<DateTime<Utc>> {
    let stride = stride_seconds.max(1);
    let mut buckets = BTreeMap::new();
    for timestamp in times {
        let key = timestamp.timestamp().div_euclid(stride);
        buckets
            .entry(key)
            .and_modify(|existing: &mut DateTime<Utc>| {
                if timestamp > *existing {
                    *existing = timestamp;
                }
            })
            .or_insert(timestamp);
    }
    buckets.into_values().collect()
}

fn samples_at(series: &[PriceSample], now: DateTime<Utc>, max: usize) -> &[PriceSample] {
    let end = series.partition_point(|sample| sample.timestamp <= now);
    let start = end.saturating_sub(max);
    &series[start..end]
}

fn latest_price_at(series: &[PriceSample], now: DateTime<Utc>) -> Option<f64> {
    samples_at(series, now, 1).last().map(|sample| sample.price)
}

fn forecast_one(
    config: &TastyCastConfig,
    symbol: &str,
    series: &[PriceSample],
    now: DateTime<Utc>,
    skill: &AdaptiveModelSkill,
    residual: &AdaptiveFactorResidual,
    spy_series: Option<&[PriceSample]>,
) -> Option<(String, TastyCastForecast, FactorSnapshot)> {
    let window = samples_at(series, now, MAX_SAMPLES);
    if window.len() < MIN_SAMPLES {
        return None;
    }
    if after_hours_chop_skip(config, window, now) {
        return None;
    }
    let mut forecast = forecast_at_with_skill(config, symbol, window, now, Some(skill)).ok()?;
    let own = trailing_return(window, now, 300);
    let spy = spy_series
        .and_then(|series| trailing_return(samples_at(series, now, MAX_SAMPLES), now, 300));
    let snapshot = FactorSnapshot::from_forecast(&forecast, own, spy);
    apply_factor_residual(&mut forecast, residual, &snapshot).ok()?;
    Some((symbol.to_owned(), forecast, snapshot))
}

fn trailing_return(samples: &[PriceSample], now: DateTime<Utc>, seconds: i64) -> Option<f64> {
    let start = now - chrono::Duration::seconds(seconds);
    let start_price = samples
        .iter()
        .rev()
        .find(|sample| sample.timestamp <= start)
        .map(|sample| sample.price)?;
    let end_price = samples
        .iter()
        .rev()
        .find(|sample| sample.timestamp <= now)
        .map(|sample| sample.price)?;
    (start_price > 0.0).then_some(end_price / start_price - 1.0)
}

#[allow(clippy::too_many_arguments)]
fn resolve(
    symbol: &str,
    now: DateTime<Utc>,
    price: f64,
    pending: &mut HashMap<String, VecDeque<Pending>>,
    conformal: &mut AdaptiveConformalCalibrator,
    direction: &mut AdaptiveDirectionCalibrator,
    skill: &mut AdaptiveModelSkill,
    residual: &mut AdaptiveFactorResidual,
    totals: &mut Totals,
    atlas: &mut BTreeMap<String, AtlasBin>,
    members: &mut BTreeMap<String, MemberBin>,
) -> Result<()> {
    let Some(queue) = pending.get_mut(symbol) else {
        return Ok(());
    };
    while queue.front().is_some_and(|item| {
        now >= item.forecast.decision_timestamp
            + chrono::Duration::seconds(i64::from(item.horizon_seconds))
    }) {
        let item = queue.pop_front().expect("front exists");
        let Some(horizon) = item.forecast.horizon(item.horizon_seconds) else {
            continue;
        };
        if item.forecast.source_price <= 0.0 || price <= 0.0 {
            continue;
        }
        let realized = price / item.forecast.source_price - 1.0;
        let score = score_horizon(horizon, realized);
        conformal.observe(horizon, realized)?;
        direction.observe(horizon, realized)?;
        skill.observe(horizon, realized)?;
        residual.observe(&item.snapshot, realized - item.raw_expected);
        record_totals(
            totals,
            &item.forecast,
            realized,
            horizon.expected_return,
            &score,
        );
        record_atlas(
            atlas,
            &item.snapshot,
            &item.forecast,
            realized,
            item.raw_expected,
        );
        record_member_scores(members, &item.forecast, horizon, realized);
    }
    Ok(())
}

fn record_totals(
    totals: &mut Totals,
    forecast: &TastyCastForecast,
    realized: f64,
    expected: f64,
    score: &tasty6_tastycast::ForecastScore,
) {
    totals.n += 1;
    match forecast.quality {
        ForecastQuality::High => totals.high += 1,
        ForecastQuality::Medium => totals.medium += 1,
        ForecastQuality::Low => totals.low += 1,
        ForecastQuality::Abstain => totals.abstain += 1,
    }
    if forecast.quality_reason == "AFTER_HOURS_CHOP" && forecast.quality == ForecastQuality::High {
        totals.after_hours_chop_high += 1;
    }
    totals.brier += score.brier_score;
    if score.p10_p90_covered {
        totals.cover80 += 1;
    }
    if score.p25_p75_covered {
        totals.cover50 += 1;
    }
    let pred_up = expected > 0.0;
    let actual_up = realized > 0.0;
    totals.dir_n += 1;
    totals.dir_hits += u64::from(pred_up == actual_up);
    if forecast.quality == ForecastQuality::High {
        totals.high_dir_n += 1;
        totals.high_dir_hits += u64::from(pred_up == actual_up);
        totals.high_brier += score.brier_score;
    }
}

fn record_atlas(
    atlas: &mut BTreeMap<String, AtlasBin>,
    snapshot: &FactorSnapshot,
    forecast: &TastyCastForecast,
    realized: f64,
    expected: f64,
) {
    let miss = (realized > 0.0) != (expected > 0.0);
    let high = forecast.quality == ForecastQuality::High;
    let hit = !miss;
    for key in snapshot.atlas_keys() {
        let bin = atlas.entry(key).or_default();
        bin.n += 1;
        bin.misses += u64::from(miss);
        if high {
            bin.high_n += 1;
            bin.high_hits += u64::from(hit);
        }
    }
}

fn record_member_scores(
    board: &mut BTreeMap<String, MemberBin>,
    forecast: &TastyCastForecast,
    horizon: &tasty6_tastycast::HorizonForecast,
    realized: f64,
) {
    let hours = if is_us_equity_regular_hours(forecast.decision_timestamp) {
        "RTH"
    } else {
        "AH"
    };
    let quality = match forecast.quality {
        ForecastQuality::High => "HIGH",
        ForecastQuality::Medium => "MEDIUM",
        ForecastQuality::Low => "LOW",
        ForecastQuality::Abstain => "ABSTAIN",
    };
    let horizon_seconds = horizon.horizon_seconds;
    observe_member(
        board,
        hours,
        quality,
        horizon_seconds,
        "ENSEMBLE",
        Some(horizon.probability_up),
        Some(horizon.expected_return),
        horizon
            .members
            .first()
            .and_then(|member| member.return_sigma),
        realized,
    );
    for member in &horizon.members {
        if member.status != ModelStatus::Active {
            continue;
        }
        observe_member(
            board,
            hours,
            quality,
            horizon_seconds,
            member.model.version(),
            member.probability_up,
            member.expected_return,
            member.return_sigma,
            realized,
        );
    }
}

fn observe_member(
    board: &mut BTreeMap<String, MemberBin>,
    hours: &str,
    quality: &str,
    horizon_seconds: u32,
    model: &str,
    probability_up: Option<f64>,
    expected_return: Option<f64>,
    sigma: Option<f64>,
    realized: f64,
) {
    let keys = [
        format!("{hours}|{quality}|{horizon_seconds}|{model}"),
        format!("{hours}|ALL|{horizon_seconds}|{model}"),
        format!("ALL|ALL|{horizon_seconds}|{model}"),
    ];
    let actual_up = realized > 0.0;
    let pred_up = expected_return.is_some_and(|value| value > 0.0);
    let probability = probability_up.unwrap_or(0.5).clamp(1e-9, 1.0 - 1e-9);
    let actual = if actual_up { 1.0 } else { 0.0 };
    let brier = (probability - actual).powi(2);
    let abs_mu = expected_return.unwrap_or(0.0).abs();
    let sigma = sigma.unwrap_or(0.0);
    for key in keys {
        let bin = board.entry(key).or_default();
        bin.n += 1;
        bin.dir_hits += u64::from(pred_up == actual_up);
        bin.brier += brier;
        bin.abs_mu += abs_mu;
        bin.sigma += sigma;
    }
}

fn build_report(totals: &Totals, members: &BTreeMap<String, MemberBin>) -> Value {
    json!({
        "version": LOOKBACK_REPORT_VERSION,
        "n": totals.n,
        "quality": {
            "high": totals.high,
            "medium": totals.medium,
            "low": totals.low,
            "abstain": totals.abstain,
            "afterHoursChopMarkedHigh": totals.after_hours_chop_high,
        },
        "directionHit": ratio(totals.dir_hits, totals.dir_n),
        "highDirectionHit": ratio(totals.high_dir_hits, totals.high_dir_n),
        "highN": totals.high_dir_n,
        "brier": if totals.n == 0 { Value::Null } else { json!(totals.brier / totals.n as f64) },
        "highBrier": if totals.high_dir_n == 0 { Value::Null } else { json!(totals.high_brier / totals.high_dir_n as f64) },
        "cover80": ratio(totals.cover80, totals.n),
        "cover50": ratio(totals.cover50, totals.n),
        "members": member_table(members),
    })
}

fn member_table(members: &BTreeMap<String, MemberBin>) -> Vec<Value> {
    let mut rows: Vec<_> = members
        .iter()
        .filter_map(|(key, bin)| {
            let mut parts = key.split('|');
            let hours = parts.next()?;
            let quality = parts.next()?;
            let horizon: u32 = parts.next()?.parse().ok()?;
            let model = parts.next()?;
            Some(json!({
                "hours": hours,
                "quality": quality,
                "horizonSeconds": horizon,
                "model": model,
                "n": bin.n,
                "directionHit": ratio(bin.dir_hits, bin.n),
                "brier": if bin.n == 0 { Value::Null } else { json!(bin.brier / bin.n as f64) },
                "meanAbsExpected": if bin.n == 0 { Value::Null } else { json!(bin.abs_mu / bin.n as f64) },
                "meanSigma": if bin.n == 0 { Value::Null } else { json!(bin.sigma / bin.n as f64) },
            }))
        })
        .collect();
    rows.sort_by(|left, right| {
        let lh = left["horizonSeconds"].as_u64().unwrap_or(0);
        let rh = right["horizonSeconds"].as_u64().unwrap_or(0);
        lh.cmp(&rh)
            .then_with(|| {
                left["hours"]
                    .as_str()
                    .unwrap_or("")
                    .cmp(right["hours"].as_str().unwrap_or(""))
            })
            .then_with(|| {
                left["quality"]
                    .as_str()
                    .unwrap_or("")
                    .cmp(right["quality"].as_str().unwrap_or(""))
            })
            .then_with(|| {
                let ln = left["n"].as_u64().unwrap_or(0);
                let rn = right["n"].as_u64().unwrap_or(0);
                rn.cmp(&ln)
            })
            .then_with(|| {
                left["model"]
                    .as_str()
                    .unwrap_or("")
                    .cmp(right["model"].as_str().unwrap_or(""))
            })
    });
    rows
}

fn build_atlas(atlas: &BTreeMap<String, AtlasBin>) -> Value {
    let mut rows: Vec<_> = atlas
        .iter()
        .map(|(key, bin)| {
            json!({
                "bucket": key,
                "n": bin.n,
                "missRate": ratio(bin.misses, bin.n),
                "highN": bin.high_n,
                "highDirectionHit": ratio(bin.high_hits, bin.high_n),
            })
        })
        .collect();
    rows.sort_by(|left, right| {
        let ln = left["n"].as_u64().unwrap_or(0);
        let rn = right["n"].as_u64().unwrap_or(0);
        rn.cmp(&ln)
    });
    json!({
        "version": LOOKBACK_ATLAS_VERSION,
        "buckets": rows.into_iter().take(40).collect::<Vec<_>>(),
    })
}

fn ratio(num: u64, den: u64) -> Value {
    if den == 0 {
        Value::Null
    } else {
        json!(num as f64 / den as f64)
    }
}

fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let parent = path.parent().context("no parent")?;
    fs::create_dir_all(parent)?;
    let partial = path.with_extension("json.partial");
    fs::write(&partial, serde_json::to_vec_pretty(value)?)?;
    fs::rename(partial, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn bucket_decision_times_keeps_last_print_per_stride() {
        let start = Utc.with_ymd_and_hms(2026, 9, 21, 14, 0, 0).unwrap();
        let times = [
            start,
            start + chrono::Duration::seconds(3),
            start + chrono::Duration::seconds(14),
            start + chrono::Duration::seconds(15),
            start + chrono::Duration::seconds(16),
        ];
        let buckets = bucket_decision_times(times, 15);
        assert_eq!(buckets.len(), 2);
        assert_eq!(buckets[0], start + chrono::Duration::seconds(14));
        assert_eq!(buckets[1], start + chrono::Duration::seconds(16));
    }

    #[test]
    fn glob_simple_matches_prefix_and_suffix() {
        let root =
            std::env::temp_dir().join(format!("tasty6-lookback-glob-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        fs::create_dir(root.join("read-only-20260921T144814Z-SPY")).unwrap();
        fs::create_dir(root.join("read-only-20260921T182555Z-SPY")).unwrap();
        fs::create_dir(root.join("read-only-20260921T144814Z-QQQ")).unwrap();
        let pattern = root.join("read-only-*SPY");
        let mut found = glob_simple(&pattern.to_string_lossy()).unwrap();
        found.sort();
        let _ = fs::remove_dir_all(&root);
        assert_eq!(found.len(), 2);
        assert!(
            found
                .iter()
                .all(|path| path.file_name().unwrap().to_string_lossy().ends_with("SPY"))
        );
    }

    #[test]
    fn samples_at_is_causal_and_bounded() {
        let start = Utc.with_ymd_and_hms(2026, 9, 21, 14, 0, 0).unwrap();
        let series: Vec<_> = (0..10)
            .map(|index| PriceSample {
                timestamp: start + chrono::Duration::seconds(index),
                price: 100.0 + f64::from(i32::try_from(index).unwrap()),
                snapshot_id: SnapshotId::derived(&format!("s-{index}")),
            })
            .collect();
        let now = start + chrono::Duration::seconds(5);
        let window = samples_at(&series, now, 3);
        assert_eq!(window.len(), 3);
        assert_eq!(window[0].timestamp, start + chrono::Duration::seconds(3));
        assert_eq!(window[2].timestamp, now);
        assert_eq!(latest_price_at(&series, now), Some(105.0));
        assert!(latest_price_at(&series, start - chrono::Duration::seconds(1)).is_none());
    }

    #[test]
    fn member_scoreboard_records_direction_and_brier() {
        let mut board = BTreeMap::new();
        observe_member(
            &mut board,
            "RTH",
            "HIGH",
            300,
            "TASTYCAST_MEAN_REVERSION_V1",
            Some(0.80),
            Some(0.01),
            Some(0.02),
            0.005,
        );
        observe_member(
            &mut board,
            "RTH",
            "HIGH",
            300,
            "TASTYCAST_MEAN_REVERSION_V1",
            Some(0.20),
            Some(-0.01),
            Some(0.02),
            0.005,
        );
        let row = board
            .get("RTH|HIGH|300|TASTYCAST_MEAN_REVERSION_V1")
            .expect("row");
        assert_eq!(row.n, 2);
        assert_eq!(row.dir_hits, 1);
        let brier = row.brier / 2.0;
        assert!((brier - 0.34).abs() < 1e-9);
        assert!(board.contains_key("RTH|ALL|300|TASTYCAST_MEAN_REVERSION_V1"));
        assert!(board.contains_key("ALL|ALL|300|TASTYCAST_MEAN_REVERSION_V1"));
        let table = member_table(&board);
        assert!(table.iter().any(|row| {
            row["model"] == "TASTYCAST_MEAN_REVERSION_V1" && row["horizonSeconds"] == 300
        }));
    }
}
