use anyhow::{Context, Result, bail};
use chrono::{DateTime, Duration, Utc};
use clap::Parser;
use journal::{JournalReader, JournalRecord, JournalWriter, SegmentManifest};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use tasty6_core::{
    CURRENT_SCHEMA_VERSION, ConfigHash, DerivedOrigin, EventEnvelope, EventId, Origin,
    OutcomeDisposition, PredictionId, PredictionOutcomeId, SessionId, SnapshotId,
};
use tasty6_prediction::PriceSample;

#[derive(Debug, Parser)]
#[command(
    name = "tasty6-label",
    about = "Create immutable delayed forecast labels"
)]
struct Cli {
    /// Build 4 output directory containing observations.t6j.
    predictions_dir: PathBuf,
    /// Replay directory containing canonical.t6j and snapshots.t6j.
    replay_dir: PathBuf,
    #[arg(long)]
    output_dir: PathBuf,
    #[arg(long, default_value_t = 15)]
    maximum_outcome_age_seconds: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct ReturnQuantiles {
    p10: f64,
    p25: f64,
    p50: f64,
    p75: f64,
    p90: f64,
}

#[derive(Clone, Debug, Deserialize)]
struct ForecastPoint {
    price: f64,
}

#[derive(Clone, Debug, Deserialize)]
struct PredictionEvidence {
    prediction_id: PredictionId,
    symbol: String,
    decision_timestamp: DateTime<Utc>,
    horizon_seconds: u32,
    probability_up: f64,
    expected_return: f64,
    return_quantiles: ReturnQuantiles,
    forecast: Vec<ForecastPoint>,
    model_version: String,
    config_hash: ConfigHash,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct PredictionOutcome {
    outcome_id: PredictionOutcomeId,
    prediction_id: PredictionId,
    symbol: String,
    model_version: String,
    decision_timestamp: DateTime<Utc>,
    target_timestamp: DateTime<Utc>,
    horizon_seconds: u32,
    disposition: OutcomeDisposition,
    reason_code: Option<String>,
    source_price: f64,
    outcome_timestamp: Option<DateTime<Utc>>,
    outcome_snapshot_id: Option<SnapshotId>,
    outcome_price: Option<f64>,
    realized_return: Option<f64>,
    outcome_up: Option<bool>,
    probability_up: f64,
    expected_return: f64,
    return_quantiles: ReturnQuantiles,
    label_policy_version: String,
}

#[derive(Clone, Debug, Serialize)]
struct CalibrationBucket {
    lower_inclusive: f64,
    upper_exclusive: f64,
    predicted_mean: Option<f64>,
    observed_frequency: Option<f64>,
    sample_size: u64,
}

#[derive(Clone, Debug, Serialize)]
struct EvaluationMetrics {
    model_version: String,
    horizon_seconds: u32,
    total: u64,
    labeled: u64,
    pending: u64,
    invalid: u64,
    brier_score: Option<f64>,
    log_loss: Option<f64>,
    direction_accuracy: Option<f64>,
    return_mae: Option<f64>,
    p10_p90_coverage: Option<f64>,
    p25_p75_coverage: Option<f64>,
    calibration: Vec<CalibrationBucket>,
}

#[derive(Serialize)]
struct LabelReport {
    schema_version: u16,
    status: String,
    session_id: SessionId,
    label_policy_version: String,
    source_prediction_sha256: String,
    source_snapshot_sha256: String,
    outcomes_sha256: String,
    outcome_count: u64,
    labeled: u64,
    pending: u64,
    invalid: u64,
    chronological_partition: String,
    overlap_policy: String,
    metrics: Vec<EvaluationMetrics>,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    if cli.output_dir.exists() {
        bail!("refusing to overwrite label output directory")
    }
    let predictions_path = cli.predictions_dir.join("observations.t6j");
    let canonical_path = cli.replay_dir.join("canonical.t6j");
    let snapshots_path = cli.replay_dir.join("snapshots.t6j");
    let predictions = read_predictions(&predictions_path)?;
    if predictions.is_empty() {
        bail!("Build 5 requires at least one persisted Build 4 prediction")
    }
    let symbols = predictions
        .iter()
        .map(|prediction| prediction.symbol.clone())
        .collect::<BTreeSet<_>>();
    let (session_id, samples_by_symbol) = read_samples(&canonical_path, &symbols)?;
    fs::create_dir_all(&cli.output_dir)?;
    let output_path = cli.output_dir.join("outcomes.t6j");
    let mut writer = JournalWriter::open_append_only(&output_path)?;
    let mut outcomes = Vec::with_capacity(predictions.len());
    let label_policy = format!(
        "FIRST_AT_OR_AFTER_TARGET_MAX_AGE_{}S_V1",
        cli.maximum_outcome_age_seconds
    );
    for (sequence, prediction) in predictions.iter().enumerate() {
        let samples = samples_by_symbol
            .get(&prediction.symbol)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let outcome = label(
            prediction,
            samples,
            cli.maximum_outcome_age_seconds,
            &label_policy,
        )?;
        let event_id =
            EventId::derived(&format!("prediction-outcome-event/{}", outcome.outcome_id));
        let event = EventEnvelope {
            event_id,
            event_type: "PREDICTION_OUTCOME".to_owned(),
            schema_version: CURRENT_SCHEMA_VERSION,
            session_id,
            causation_id: None,
            correlation_id: EventId::derived(&format!("prediction/{}", prediction.prediction_id)),
            origin: Origin::Derived(DerivedOrigin {
                producer_component: "tasty6-label-build5".to_owned(),
                producer_sequence: u64::try_from(sequence + 1).unwrap_or(u64::MAX),
            }),
            decision_timestamp: outcome
                .outcome_timestamp
                .unwrap_or(outcome.target_timestamp),
            config_hash: prediction.config_hash.clone(),
            code_version: env!("CARGO_PKG_VERSION").to_owned(),
            payload: serde_json::to_value(&outcome)?,
        };
        writer.append(&JournalRecord::from_event(&event)?)?;
        outcomes.push(outcome);
    }
    drop(writer);
    SegmentManifest::build(&output_path, Utc::now())?
        .write(cli.output_dir.join("outcomes.manifest.json"))?;
    let metrics = metrics(&outcomes);
    let report = LabelReport {
        schema_version: 1,
        status: "BUILD_5_LABELING_COMPLETE".to_owned(),
        session_id,
        label_policy_version: label_policy,
        source_prediction_sha256: hash_file(&predictions_path)?,
        source_snapshot_sha256: hash_file(&snapshots_path)?,
        outcomes_sha256: hash_file(&output_path)?,
        outcome_count: count(&outcomes, |_| true),
        labeled: count(&outcomes, |row| {
            row.disposition == OutcomeDisposition::Labeled
        }),
        pending: count(&outcomes, |row| {
            row.disposition == OutcomeDisposition::Pending
        }),
        invalid: count(&outcomes, |row| {
            row.disposition == OutcomeDisposition::Invalid
        }),
        chronological_partition: "ORDERED_BY_DECISION_TIMESTAMP".to_owned(),
        overlap_policy: "PURGE_AND_EMBARGO_REQUIRED_BEFORE_TRAINING_OR_HOLDOUT".to_owned(),
        metrics,
    };
    atomic_write(
        &cli.output_dir.join("label-report.json"),
        &serde_json::to_vec_pretty(&report)?,
    )?;
    println!("PASS: immutable Build 5 prediction outcomes written");
    println!("OUTCOMES {}", report.outcome_count);
    println!("LABELED {}", report.labeled);
    println!("PENDING {}", report.pending);
    println!("INVALID {}", report.invalid);
    println!("OUTPUT {}", cli.output_dir.display());
    Ok(())
}

fn read_predictions(path: &Path) -> Result<Vec<PredictionEvidence>> {
    let mut reader = JournalReader::open_streaming(path)?;
    let mut predictions = Vec::new();
    while let Some(record) = reader.read_next()? {
        let event = record.to_event()?;
        if event.event_type == "PREDICTION" {
            predictions.push(serde_json::from_value(event.payload)?);
        }
    }
    predictions.sort_by_key(|row: &PredictionEvidence| {
        (
            row.decision_timestamp,
            row.horizon_seconds,
            row.model_version.clone(),
        )
    });
    Ok(predictions)
}

fn read_samples(
    canonical_path: &Path,
    symbols: &BTreeSet<String>,
) -> Result<(SessionId, BTreeMap<String, Vec<PriceSample>>)> {
    let mut canonical = JournalReader::open_streaming(canonical_path)?;
    let mut session_id = None;
    let mut output: BTreeMap<String, Vec<PriceSample>> = BTreeMap::new();
    while let Some(record) = canonical.read_next()? {
        let market = record.to_event()?;
        session_id.get_or_insert(market.session_id);
        if !matches!(market.event_type.as_str(), "MARKET_QUOTE" | "MARKET_TRADE") {
            continue;
        }
        let Some(symbol) = market.payload.get("symbol").and_then(Value::as_str) else {
            continue;
        };
        let symbol = symbol.to_ascii_uppercase();
        if !symbols.contains(&symbol) {
            continue;
        }
        if let Some(price) = market_event_price(&market.event_type, &market.payload) {
            let sample = PriceSample {
                timestamp: market.decision_timestamp,
                price,
                snapshot_id: SnapshotId::derived(&format!(
                    "label-market-projection/{}",
                    market.event_id
                )),
            };
            let rows = output.entry(symbol).or_default();
            if let Some(prior) = rows.last_mut()
                && prior.timestamp.timestamp() == sample.timestamp.timestamp()
            {
                *prior = sample;
            } else {
                rows.push(sample);
            }
        }
    }
    Ok((session_id.context("no session ID in replay")?, output))
}

fn market_event_price(event_type: &str, payload: &Value) -> Option<f64> {
    if event_type == "MARKET_TRADE" {
        return payload.pointer("/fields/price").and_then(number);
    }
    let bid = payload.pointer("/fields/bidPrice").and_then(number)?;
    let ask = payload.pointer("/fields/askPrice").and_then(number)?;
    (ask >= bid).then(|| f64::midpoint(bid, ask))
}

fn number(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str().and_then(|text| text.parse().ok()))
        .filter(|number| number.is_finite() && *number > 0.0)
}

fn label(
    prediction: &PredictionEvidence,
    samples: &[PriceSample],
    maximum_age_seconds: u32,
    policy: &str,
) -> Result<PredictionOutcome> {
    let source_price = prediction
        .forecast
        .first()
        .context("prediction forecast has no decision point")?
        .price;
    if !source_price.is_finite() || source_price <= 0.0 {
        bail!("prediction source price is invalid")
    }
    let target =
        prediction.decision_timestamp + Duration::seconds(i64::from(prediction.horizon_seconds));
    let index = samples.partition_point(|sample| sample.timestamp < target);
    let future = samples.get(index).filter(|sample| {
        sample.timestamp - target <= Duration::seconds(i64::from(maximum_age_seconds))
    });
    let replay_end = samples.last().map(|sample| sample.timestamp);
    let (disposition, reason, timestamp, snapshot, price, realized) = match future {
        Some(sample) => (
            OutcomeDisposition::Labeled,
            None,
            Some(sample.timestamp),
            Some(sample.snapshot_id),
            Some(sample.price),
            Some(sample.price / source_price - 1.0),
        ),
        None if replay_end.is_none_or(|end| end < target) => (
            OutcomeDisposition::Pending,
            Some("HORIZON_NOT_YET_OBSERVED".to_owned()),
            None,
            None,
            None,
            None,
        ),
        None => (
            OutcomeDisposition::Invalid,
            Some("MISSING_OR_STALE_OUTCOME_PRICE".to_owned()),
            None,
            None,
            None,
            None,
        ),
    };
    Ok(PredictionOutcome {
        outcome_id: PredictionOutcomeId::derived(&format!("{}/{policy}", prediction.prediction_id)),
        prediction_id: prediction.prediction_id,
        symbol: prediction.symbol.clone(),
        model_version: prediction.model_version.clone(),
        decision_timestamp: prediction.decision_timestamp,
        target_timestamp: target,
        horizon_seconds: prediction.horizon_seconds,
        disposition,
        reason_code: reason,
        source_price,
        outcome_timestamp: timestamp,
        outcome_snapshot_id: snapshot,
        outcome_price: price,
        realized_return: realized,
        outcome_up: realized.map(|value| value > 0.0),
        probability_up: prediction.probability_up,
        expected_return: prediction.expected_return,
        return_quantiles: prediction.return_quantiles.clone(),
        label_policy_version: policy.to_owned(),
    })
}

fn metrics(outcomes: &[PredictionOutcome]) -> Vec<EvaluationMetrics> {
    let mut groups: BTreeMap<(String, u32), Vec<&PredictionOutcome>> = BTreeMap::new();
    for outcome in outcomes {
        groups
            .entry((outcome.model_version.clone(), outcome.horizon_seconds))
            .or_default()
            .push(outcome);
    }
    groups
        .into_iter()
        .map(|((model_version, horizon_seconds), rows)| {
            let labeled = rows
                .iter()
                .copied()
                .filter(|row| row.disposition == OutcomeDisposition::Labeled)
                .collect::<Vec<_>>();
            let brier = average(&labeled, |row| {
                let outcome = if row.outcome_up? { 1.0 } else { 0.0 };
                Some((row.probability_up - outcome).powi(2))
            });
            let log_loss = average(&labeled, |row| {
                let p = row.probability_up.clamp(1e-12, 1.0 - 1e-12);
                Some(if row.outcome_up? {
                    -p.ln()
                } else {
                    -(1.0 - p).ln()
                })
            });
            let direction_accuracy = average(&labeled, |row| {
                Some(f64::from((row.probability_up >= 0.5) == row.outcome_up?))
            });
            let return_mae = average(&labeled, |row| {
                Some((row.expected_return - row.realized_return?).abs())
            });
            let p10_p90_coverage = average(&labeled, |row| {
                let actual = row.realized_return?;
                Some(f64::from(
                    actual >= row.return_quantiles.p10 && actual <= row.return_quantiles.p90,
                ))
            });
            let p25_p75_coverage = average(&labeled, |row| {
                let actual = row.realized_return?;
                Some(f64::from(
                    actual >= row.return_quantiles.p25 && actual <= row.return_quantiles.p75,
                ))
            });
            EvaluationMetrics {
                model_version,
                horizon_seconds,
                total: u64::try_from(rows.len()).unwrap_or(u64::MAX),
                labeled: u64::try_from(labeled.len()).unwrap_or(u64::MAX),
                pending: count_refs(&rows, OutcomeDisposition::Pending),
                invalid: count_refs(&rows, OutcomeDisposition::Invalid),
                brier_score: brier,
                log_loss,
                direction_accuracy,
                return_mae,
                p10_p90_coverage,
                p25_p75_coverage,
                calibration: calibration(&labeled),
            }
        })
        .collect()
}

fn calibration(rows: &[&PredictionOutcome]) -> Vec<CalibrationBucket> {
    (0..10)
        .map(|bucket| {
            let lower = f64::from(bucket) / 10.0;
            let upper = f64::from(bucket + 1) / 10.0;
            let members = rows
                .iter()
                .copied()
                .filter(|row| {
                    row.probability_up >= lower
                        && (row.probability_up < upper
                            || (bucket == 9 && row.probability_up <= 1.0))
                })
                .collect::<Vec<_>>();
            CalibrationBucket {
                lower_inclusive: lower,
                upper_exclusive: upper,
                predicted_mean: average(&members, |row| Some(row.probability_up)),
                observed_frequency: average(&members, |row| Some(f64::from(row.outcome_up?))),
                sample_size: u64::try_from(members.len()).unwrap_or(u64::MAX),
            }
        })
        .collect()
}

fn average<T>(rows: &[&T], value: impl Fn(&T) -> Option<f64>) -> Option<f64> {
    let values = rows.iter().filter_map(|row| value(row)).collect::<Vec<_>>();
    let count = u32::try_from(values.len()).ok().map(f64::from)?;
    (count > 0.0).then(|| values.iter().sum::<f64>() / count)
}

fn count(rows: &[PredictionOutcome], predicate: impl Fn(&PredictionOutcome) -> bool) -> u64 {
    u64::try_from(rows.iter().filter(|row| predicate(row)).count()).unwrap_or(u64::MAX)
}

fn count_refs(rows: &[&PredictionOutcome], disposition: OutcomeDisposition) -> u64 {
    u64::try_from(
        rows.iter()
            .filter(|row| row.disposition == disposition)
            .count(),
    )
    .unwrap_or(u64::MAX)
}

fn hash_file(path: &Path) -> Result<String> {
    Ok(tasty6_core::sha256_file(path)?)
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let partial = path.with_extension("partial");
    fs::write(&partial, bytes)?;
    fs::rename(partial, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn evidence() -> PredictionEvidence {
        PredictionEvidence {
            prediction_id: PredictionId::derived("p"),
            symbol: "SPY".to_owned(),
            decision_timestamp: Utc.with_ymd_and_hms(2026, 9, 16, 14, 0, 0).unwrap(),
            horizon_seconds: 60,
            probability_up: 0.7,
            expected_return: 0.01,
            return_quantiles: ReturnQuantiles {
                p10: -0.01,
                p25: 0.0,
                p50: 0.01,
                p75: 0.02,
                p90: 0.03,
            },
            forecast: vec![ForecastPoint { price: 100.0 }],
            model_version: "TEST".to_owned(),
            config_hash: ConfigHash("00".repeat(32)),
        }
    }

    #[test]
    fn label_uses_first_fresh_sample_at_or_after_horizon() {
        let prediction = evidence();
        let target = prediction.decision_timestamp + Duration::seconds(60);
        let samples = vec![PriceSample {
            timestamp: target + Duration::seconds(2),
            price: 102.0,
            snapshot_id: SnapshotId::derived("future"),
        }];
        let outcome = label(&prediction, &samples, 15, "V1").unwrap();
        assert_eq!(outcome.disposition, OutcomeDisposition::Labeled);
        assert!(
            (outcome.realized_return.context("realized return").unwrap() - 0.02).abs()
                < f64::EPSILON
        );
    }

    #[test]
    fn incomplete_horizon_stays_pending() {
        let prediction = evidence();
        let samples = vec![PriceSample {
            timestamp: prediction.decision_timestamp + Duration::seconds(30),
            price: 101.0,
            snapshot_id: SnapshotId::derived("early"),
        }];
        assert_eq!(
            label(&prediction, &samples, 15, "V1").unwrap().disposition,
            OutcomeDisposition::Pending
        );
    }
}
