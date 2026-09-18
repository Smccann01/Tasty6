use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use clap::{Args, ValueEnum};
use journal::{EvidenceLedger, JournalReader, JournalRecord, JournalWriter, SegmentManifest};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use tasty6_core::{
    CURRENT_SCHEMA_VERSION, ConfigHash, DecisionFrameDeclared, DecisionFrameId, DerivedOrigin,
    EventEnvelope, EventId, FeatureFrameId, IncidentId, ObservationId, Origin, OutcomeDisposition,
    PredictionDisposition, PredictionDispositionEvent, SessionId,
};
use tasty6_movers::{MoverObservation, TrackingUpdate};
use tasty6_prediction::{BaselineModel, BaselinePrediction, PredictionConfig, evaluate_baselines};

#[derive(Clone, Copy, Debug, Eq, PartialEq, ValueEnum)]
pub enum ActiveModelArgument {
    Prior,
    Momentum,
    MeanReversion,
    Logistic,
    ReturnRegression,
}

impl From<ActiveModelArgument> for BaselineModel {
    fn from(value: ActiveModelArgument) -> Self {
        match value {
            ActiveModelArgument::Prior => Self::Prior,
            ActiveModelArgument::Momentum => Self::Momentum,
            ActiveModelArgument::MeanReversion => Self::MeanReversion,
            ActiveModelArgument::Logistic => Self::Logistic,
            ActiveModelArgument::ReturnRegression => Self::ReturnRegression,
        }
    }
}

#[derive(Args, Debug)]
pub struct StreamArguments {
    /// Replay directory containing paired canonical.t6j and snapshots.t6j journals.
    replay_dir: PathBuf,
    #[arg(long)]
    output_dir: PathBuf,
    #[arg(long, default_value = "SPY")]
    symbol: String,
    #[arg(long, default_value_t = 5)]
    decision_interval_seconds: u32,
    #[arg(long, default_value_t = 60)]
    lookback_seconds: u32,
    #[arg(long, value_delimiter = ',', default_value = "60,300,900")]
    horizons_seconds: Vec<u32>,
    #[arg(long, default_value_t = 15)]
    maximum_sample_age_seconds: u32,
    /// Model vintage selected for the operating UI; every baseline is still recorded.
    #[arg(long, value_enum, default_value_t = ActiveModelArgument::Logistic)]
    active_model: ActiveModelArgument,
    /// Horizon selected for the operating UI.
    #[arg(long, default_value_t = 300)]
    active_horizon_seconds: u32,
    /// Optional Build 3 observation journal. When supplied, every forecast is linked to the latest
    /// causal mover context at or before its decision frame.
    #[arg(long)]
    movers_journal: Option<PathBuf>,
    /// Optional Build 3 tracking journal. When supplied, frames outside the symbol's causal daily
    /// top-mover roster remain in the ledger as explicit `INELIGIBLE_NOT_IN_ROSTER` dispositions.
    #[arg(long)]
    tracking_journal: Option<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ForecastPoint {
    minute: f64,
    price: f64,
    p10: f64,
    p25: f64,
    p50: f64,
    p75: f64,
    p90: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct ReturnQuantiles {
    p10: f64,
    p25: f64,
    p50: f64,
    p75: f64,
    p90: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct PredictionEvidence {
    prediction_id: tasty6_core::PredictionId,
    observation_id: ObservationId,
    symbol: String,
    decision_timestamp: DateTime<Utc>,
    horizon_seconds: u32,
    probability_up: f64,
    probability_down: f64,
    expected_return: f64,
    return_quantiles: ReturnQuantiles,
    forecast: Vec<ForecastPoint>,
    confidence: f64,
    uncertainty: f64,
    snapshot_id: tasty6_core::SnapshotId,
    feature_frame_id: FeatureFrameId,
    mover_observation_id: Option<tasty6_core::MoverObservationId>,
    feature_version: String,
    model_version: String,
    training_data_cutoff: Option<DateTime<Utc>>,
    calibration_version: String,
    validation_status: String,
    config_hash: ConfigHash,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct CompletenessReport {
    expected_observations: u64,
    actual_observations: u64,
    predicted: u64,
    abstained: u64,
    ineligible: u64,
    expired_before_prediction: u64,
    missing_observations: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct StreamReport {
    schema_version: u16,
    status: String,
    validation_status: String,
    session_id: SessionId,
    symbol: String,
    regular_market_state: String,
    overnight_eligible: bool,
    source_canonical_sha256: String,
    source_snapshots_sha256: String,
    observations_sha256: String,
    config: PredictionConfig,
    config_hash: String,
    code_version: String,
    active_model_version: String,
    active_horizon_seconds: u32,
    completeness: CompletenessReport,
    mover_conditioned_predictions: u64,
    roster_gated_observations: u64,
}

#[derive(Clone, Debug)]
struct TimedTrackingUpdate {
    at: DateTime<Utc>,
    update: TrackingUpdate,
}

#[allow(clippy::too_many_lines)]
pub fn run(arguments: &StreamArguments) -> Result<()> {
    if arguments.output_dir.exists() {
        bail!("refusing to overwrite prediction stream output directory")
    }
    if !arguments
        .horizons_seconds
        .contains(&arguments.active_horizon_seconds)
    {
        bail!("active horizon must be present in configured horizons")
    }
    let mut config = PredictionConfig::after_hours_baselines(&arguments.symbol);
    config.decision_interval_seconds = arguments.decision_interval_seconds;
    config.lookback_seconds = arguments.lookback_seconds;
    config
        .horizons_seconds
        .clone_from(&arguments.horizons_seconds);
    config.maximum_sample_age_seconds = arguments.maximum_sample_age_seconds;
    config.validate()?;

    let canonical_path = arguments.replay_dir.join("canonical.t6j");
    let snapshots_path = arguments.replay_dir.join("snapshots.t6j");
    let (session_id, market_state, overnight_eligible, samples) =
        crate::read_price_samples(&canonical_path, &snapshots_path, &config.symbol)?;
    if samples.is_empty() {
        bail!("prediction stream requires at least one causal price sample")
    }
    let mut predictions = evaluate_baselines(&config, &samples)?;
    let mover_observations = arguments
        .movers_journal
        .as_ref()
        .map(|path| read_mover_observations(path, &config.symbol))
        .transpose()?
        .unwrap_or_default();
    let tracking_updates = arguments
        .tracking_journal
        .as_ref()
        .map(read_tracking_updates)
        .transpose()?
        .unwrap_or_default();
    let roster_gated_observations = if arguments.tracking_journal.is_some() {
        apply_tracking_gate(&mut predictions, &tracking_updates)
    } else {
        0
    };
    validate_complete_keys(&predictions)?;
    let expected = expected_observation_count(&config, &samples)?;
    let actual = u64::try_from(predictions.len()).unwrap_or(u64::MAX);
    if actual != expected {
        bail!("prediction completeness failure: expected {expected}, produced {actual}")
    }

    fs::create_dir_all(&arguments.output_dir)?;
    let code_version = crate::executable_code_version()?;
    let config_hash = config.config_hash()?;
    let journal_path = arguments.output_dir.join("observations.t6j");
    let ledger_path = arguments.output_dir.join("evidence.sqlite");
    let mut journal = JournalWriter::open_append_only(&journal_path)?;
    let ledger = EvidenceLedger::open(&ledger_path)?;
    let mut sequence = 0_u64;
    let mut completeness = CompletenessReport {
        expected_observations: expected,
        actual_observations: actual,
        predicted: 0,
        abstained: 0,
        ineligible: 0,
        expired_before_prediction: 0,
        missing_observations: 0,
    };
    let mut mover_conditioned_predictions = 0_u64;
    for prediction in &predictions {
        let mover_observation = latest_mover_observation(
            &mover_observations,
            &prediction.symbol,
            prediction.decision_timestamp,
        );
        if prediction.prediction_disposition == PredictionDisposition::Predicted
            && mover_observation.is_some()
        {
            mover_conditioned_predictions = mover_conditioned_predictions.saturating_add(1);
        }
        persist_observation(
            &mut journal,
            &ledger,
            &mut sequence,
            session_id,
            prediction,
            &config,
            &config_hash,
            &code_version,
            mover_observation,
        )?;
        match prediction.prediction_disposition {
            PredictionDisposition::Predicted => completeness.predicted += 1,
            PredictionDisposition::Abstained => completeness.abstained += 1,
            PredictionDisposition::Ineligible => completeness.ineligible += 1,
            PredictionDisposition::ExpiredBeforePrediction => {
                completeness.expired_before_prediction += 1;
            }
        }
    }
    drop(journal);
    SegmentManifest::build(&journal_path, Utc::now())?
        .write(arguments.output_dir.join("observations.manifest.json"))?;
    let report = StreamReport {
        schema_version: 1,
        status: "BUILD_4_STREAM_COMPLETE".to_owned(),
        validation_status: "UNVALIDATED_BASELINES_ONLY".to_owned(),
        session_id,
        symbol: config.symbol.clone(),
        regular_market_state: market_state,
        overnight_eligible,
        source_canonical_sha256: crate::hash_file(&canonical_path)?,
        source_snapshots_sha256: crate::hash_file(&snapshots_path)?,
        observations_sha256: crate::hash_file(&journal_path)?,
        config,
        config_hash: config_hash.0,
        code_version,
        active_model_version: BaselineModel::from(arguments.active_model)
            .version()
            .to_owned(),
        active_horizon_seconds: arguments.active_horizon_seconds,
        completeness,
        mover_conditioned_predictions,
        roster_gated_observations,
    };
    crate::atomic_write(
        &arguments.output_dir.join("prediction-stream-report.json"),
        &serde_json::to_vec_pretty(&report)?,
    )?;
    println!("PASS: immutable Build 4 prediction stream written");
    println!("OBSERVATIONS {}", report.completeness.actual_observations);
    println!("MISSING {}", report.completeness.missing_observations);
    println!("PREDICTED {}", report.completeness.predicted);
    println!("ABSTAINED {}", report.completeness.abstained);
    println!("INELIGIBLE {}", report.completeness.ineligible);
    println!("VALIDATION_STATUS {}", report.validation_status);
    println!(
        "MOVER_CONDITIONED_PREDICTIONS {}",
        report.mover_conditioned_predictions
    );
    println!("ROSTER_GATED {}", report.roster_gated_observations);
    println!("OUTPUT {}", arguments.output_dir.display());
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn persist_observation(
    journal: &mut JournalWriter,
    ledger: &EvidenceLedger,
    sequence: &mut u64,
    session_id: SessionId,
    prediction: &BaselinePrediction,
    config: &PredictionConfig,
    config_hash: &ConfigHash,
    code_version: &str,
    mover_observation: Option<&MoverObservation>,
) -> Result<()> {
    let key = format!(
        "{}/{}/{}/{}/{}",
        session_id,
        prediction.symbol,
        prediction.decision_timestamp.to_rfc3339(),
        prediction.horizon_seconds,
        prediction.model_version
    );
    let observation_id = ObservationId::derived(&format!("observation/{key}"));
    let frame = DecisionFrameDeclared {
        event_id: EventId::derived(&format!("decision-frame-event/{key}")),
        observation_id,
        decision_frame_id: DecisionFrameId::derived(&format!("decision-frame/{key}")),
        session_id,
        symbol: prediction.symbol.clone(),
        horizon_seconds: prediction.horizon_seconds,
        scheduled_decision_timestamp: prediction.decision_timestamp,
        config_hash: config_hash.0.clone(),
        code_version: code_version.to_owned(),
        created_at: prediction.decision_timestamp,
    };
    ledger.apply_decision_frame(&frame)?;
    append_payload_event(
        journal,
        sequence,
        session_id,
        frame.event_id,
        "DECISION_FRAME_DECLARED",
        prediction.decision_timestamp,
        config_hash,
        code_version,
        &frame,
    )?;

    let feature_frame_id = FeatureFrameId::derived(&format!("feature-frame/{key}"));
    let incident_id = matches!(
        prediction.prediction_disposition,
        PredictionDisposition::Ineligible | PredictionDisposition::ExpiredBeforePrediction
    )
    .then(|| IncidentId::derived(&format!("prediction-incident/{key}")));
    let disposition = PredictionDispositionEvent {
        event_id: EventId::derived(&format!("prediction-disposition-event/{key}")),
        observation_id,
        disposition: prediction.prediction_disposition,
        prediction_id: (prediction.prediction_disposition == PredictionDisposition::Predicted)
            .then_some(prediction.prediction_id),
        snapshot_id: prediction.source_snapshot_id,
        mover_observation_id: mover_observation.map(|value| value.mover_observation_id),
        feature_frame_id: (prediction.prediction_disposition == PredictionDisposition::Predicted)
            .then_some(feature_frame_id),
        incident_id,
        reason_code: prediction.prediction_reason.clone(),
        decision_timestamp: prediction.decision_timestamp,
    };
    disposition.validate()?;
    ledger.apply_prediction_disposition(&disposition)?;
    append_payload_event(
        journal,
        sequence,
        session_id,
        disposition.event_id,
        "PREDICTION_DISPOSITION",
        prediction.decision_timestamp,
        config_hash,
        code_version,
        &disposition,
    )?;

    if prediction.prediction_disposition == PredictionDisposition::Predicted {
        let evidence = prediction_evidence(
            prediction,
            observation_id,
            feature_frame_id,
            config,
            config_hash,
            mover_observation,
        )?;
        append_payload_event(
            journal,
            sequence,
            session_id,
            EventId::derived(&format!("prediction-event/{key}")),
            "PREDICTION",
            prediction.decision_timestamp,
            config_hash,
            code_version,
            &evidence,
        )?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn append_payload_event<T: Serialize>(
    journal: &mut JournalWriter,
    sequence: &mut u64,
    session_id: SessionId,
    event_id: EventId,
    event_type: &str,
    decision_timestamp: DateTime<Utc>,
    config_hash: &ConfigHash,
    code_version: &str,
    payload: &T,
) -> Result<()> {
    *sequence = sequence.saturating_add(1);
    let envelope = EventEnvelope {
        event_id,
        event_type: event_type.to_owned(),
        schema_version: CURRENT_SCHEMA_VERSION,
        session_id,
        causation_id: None,
        correlation_id: event_id,
        origin: Origin::Derived(DerivedOrigin {
            producer_component: "tasty6-predict-build4".to_owned(),
            producer_sequence: *sequence,
        }),
        decision_timestamp,
        config_hash: config_hash.clone(),
        code_version: code_version.to_owned(),
        payload: serde_json::to_value(payload)?,
    };
    journal.append(&JournalRecord::from_event(&envelope)?)?;
    Ok(())
}

fn prediction_evidence(
    prediction: &BaselinePrediction,
    observation_id: ObservationId,
    feature_frame_id: FeatureFrameId,
    config: &PredictionConfig,
    config_hash: &ConfigHash,
    mover_observation: Option<&MoverObservation>,
) -> Result<PredictionEvidence> {
    let source_price = prediction
        .source_price
        .context("predicted observation has no source price")?;
    let probability_up = prediction
        .probability_up
        .context("predicted observation has no probability")?;
    let expected_return = prediction
        .expected_return
        .context("predicted observation has no expected return")?;
    let snapshot_id = prediction
        .source_snapshot_id
        .context("predicted observation has no snapshot")?;
    let terminal_sigma = prediction
        .lookback_return
        .map_or(config.probability_scale_return, f64::abs)
        .max(config.probability_scale_return * 0.5)
        * (f64::from(prediction.horizon_seconds) / f64::from(config.lookback_seconds)).sqrt();
    let terminal = return_quantiles(expected_return, terminal_sigma);
    let confidence = ((probability_up - 0.5).abs() * 2.0).clamp(0.0, 1.0);
    Ok(PredictionEvidence {
        prediction_id: prediction.prediction_id,
        observation_id,
        symbol: prediction.symbol.clone(),
        decision_timestamp: prediction.decision_timestamp,
        horizon_seconds: prediction.horizon_seconds,
        probability_up,
        probability_down: 1.0 - probability_up,
        expected_return,
        return_quantiles: terminal,
        forecast: forecast_curve(
            source_price,
            expected_return,
            terminal_sigma,
            prediction.horizon_seconds,
        ),
        confidence,
        uncertainty: 1.0 - confidence,
        snapshot_id,
        feature_frame_id,
        mover_observation_id: mover_observation.map(|value| value.mover_observation_id),
        feature_version: if mover_observation.is_some() {
            "CAUSAL_PRICE_LOOKBACK_60S_PLUS_MOVER_CONTEXT_V1"
        } else {
            "CAUSAL_PRICE_LOOKBACK_60S_V1"
        }
        .to_owned(),
        model_version: prediction.model_version.clone(),
        training_data_cutoff: None,
        calibration_version: "UNCALIBRATED_BUILD4_BASELINE_V1".to_owned(),
        validation_status: "UNVALIDATED_BASELINE".to_owned(),
        config_hash: config_hash.clone(),
    })
}

fn return_quantiles(mean: f64, sigma: f64) -> ReturnQuantiles {
    ReturnQuantiles {
        p10: mean - 1.281_551_565_544_600_4 * sigma,
        p25: mean - 0.674_489_750_196_081_7 * sigma,
        p50: mean,
        p75: mean + 0.674_489_750_196_081_7 * sigma,
        p90: mean + 1.281_551_565_544_600_4 * sigma,
    }
}

fn forecast_curve(price: f64, mean: f64, sigma: f64, horizon_seconds: u32) -> Vec<ForecastPoint> {
    [0.0_f64, 0.25, 0.5, 0.75, 1.0]
        .into_iter()
        .map(|fraction| {
            let quantiles = return_quantiles(mean * fraction, sigma * fraction.sqrt());
            let projected = |value: f64| (price * (1.0 + value)).max(f64::EPSILON);
            let p50 = projected(quantiles.p50);
            ForecastPoint {
                minute: f64::from(horizon_seconds) * fraction / 60.0,
                price: p50,
                p10: projected(quantiles.p10),
                p25: projected(quantiles.p25),
                p50,
                p75: projected(quantiles.p75),
                p90: projected(quantiles.p90),
            }
        })
        .collect()
}

fn read_mover_observations(path: &PathBuf, symbol: &str) -> Result<Vec<MoverObservation>> {
    let mut reader = JournalReader::open(path)?;
    let mut observations = Vec::new();
    while let Some(record) = reader.read_next()? {
        let event = record.to_event()?;
        if event.event_type != "MOVER_OBSERVATION" {
            continue;
        }
        let observation: MoverObservation = serde_json::from_value(event.payload)?;
        if observation.symbol.eq_ignore_ascii_case(symbol) && observation.window.seconds == 300 {
            observations.push(observation);
        }
    }
    observations.sort_by_key(|observation| observation.decision_timestamp);
    Ok(observations)
}

fn read_tracking_updates(path: &PathBuf) -> Result<Vec<TimedTrackingUpdate>> {
    let mut reader = JournalReader::open(path)?;
    let mut updates = Vec::new();
    while let Some(record) = reader.read_next()? {
        let event = record.to_event()?;
        if event.event_type == "MOVER_TRACKING_UPDATE" {
            updates.push(TimedTrackingUpdate {
                at: event.decision_timestamp,
                update: serde_json::from_value(event.payload)?,
            });
        }
    }
    updates.sort_by_key(|update| update.at);
    Ok(updates)
}

fn apply_tracking_gate(
    predictions: &mut [BaselinePrediction],
    updates: &[TimedTrackingUpdate],
) -> u64 {
    let mut gated = 0_u64;
    for prediction in predictions {
        let admitted = updates
            .partition_point(|update| update.at <= prediction.decision_timestamp)
            .checked_sub(1)
            .and_then(|index| updates.get(index))
            .is_some_and(|update| {
                update
                    .update
                    .roster
                    .iter()
                    .any(|tracked| tracked.symbol.eq_ignore_ascii_case(&prediction.symbol))
            });
        if admitted {
            continue;
        }
        prediction.prediction_disposition = PredictionDisposition::Ineligible;
        prediction.prediction_reason = Some("INELIGIBLE_NOT_IN_ROSTER".to_owned());
        prediction.probability_up = None;
        prediction.expected_return = None;
        prediction.lookback_return = None;
        prediction.outcome_disposition = OutcomeDisposition::Invalid;
        prediction.outcome_reason = Some("PREDICTION_NOT_EMITTED".to_owned());
        prediction.outcome_timestamp = None;
        prediction.outcome_price = None;
        prediction.realized_return = None;
        prediction.outcome_up = None;
        gated = gated.saturating_add(1);
    }
    gated
}

fn latest_mover_observation<'a>(
    observations: &'a [MoverObservation],
    symbol: &str,
    decision_timestamp: DateTime<Utc>,
) -> Option<&'a MoverObservation> {
    let observation = observations
        .partition_point(|value| value.decision_timestamp <= decision_timestamp)
        .checked_sub(1)
        .and_then(|index| observations.get(index))?;
    (observation.symbol.eq_ignore_ascii_case(symbol)
        && decision_timestamp - observation.decision_timestamp <= chrono::Duration::seconds(60))
    .then_some(observation)
}

fn expected_observation_count(
    config: &PredictionConfig,
    samples: &[tasty6_prediction::PriceSample],
) -> Result<u64> {
    let first = samples
        .first()
        .context("no first sample")?
        .timestamp
        .timestamp();
    let last = samples
        .last()
        .context("no last sample")?
        .timestamp
        .timestamp();
    let interval = i64::from(config.decision_interval_seconds);
    let start = if first.rem_euclid(interval) == 0 {
        first
    } else {
        first + interval - first.rem_euclid(interval)
    };
    let frames = if start > last {
        0
    } else {
        u64::try_from((last - start) / interval + 1).unwrap_or(u64::MAX)
    };
    let horizons = u64::try_from(config.horizons_seconds.len()).unwrap_or(u64::MAX);
    Ok(frames.saturating_mul(horizons).saturating_mul(5))
}

fn validate_complete_keys(predictions: &[BaselinePrediction]) -> Result<()> {
    let mut keys = BTreeSet::new();
    for prediction in predictions {
        let key = (
            prediction.symbol.clone(),
            prediction.decision_timestamp,
            prediction.horizon_seconds,
            prediction.model,
        );
        if !keys.insert(key) {
            bail!("duplicate prediction disposition for configured observation")
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;
    use tasty6_core::SnapshotId;
    use tasty6_movers::{MoverDirection, TrackedMover, TrackingReason};

    #[test]
    fn forecast_curve_is_ordered_and_starts_at_the_decision_price() {
        let curve = forecast_curve(100.0, 0.01, 0.02, 300);
        assert_eq!(curve.len(), 5);
        assert!((curve[0].p10 - 100.0).abs() < f64::EPSILON);
        assert!((curve[0].p90 - 100.0).abs() < f64::EPSILON);
        assert!((curve.last().unwrap().minute - 5.0).abs() < f64::EPSILON);
        assert!(curve.iter().all(|point| {
            point.p10 <= point.p25
                && point.p25 <= point.p50
                && point.p50 <= point.p75
                && point.p75 <= point.p90
        }));
    }

    #[test]
    fn tracking_gate_records_frames_outside_admission_as_ineligible() {
        let at = DateTime::from_timestamp(1_800_000_000, 0).unwrap();
        let mut config = PredictionConfig::after_hours_baselines("AMD");
        config.decision_interval_seconds = 30;
        config.horizons_seconds = vec![60];
        let samples = [0_i64, 30, 60, 90, 120]
            .into_iter()
            .map(|offset| tasty6_prediction::PriceSample {
                timestamp: at + Duration::seconds(offset),
                price: 100.0 + f64::from(i32::try_from(offset).unwrap()) / 100.0,
                snapshot_id: SnapshotId::derived(&format!("snapshot/{offset}")),
            })
            .collect::<Vec<_>>();
        let mut predictions = evaluate_baselines(&config, &samples).unwrap();
        let tracked = TrackedMover {
            symbol: "AMD".to_owned(),
            trading_session_date: "2027-01-15".to_owned(),
            direction: MoverDirection::Up,
            direction_rank: Some(1),
            reason: TrackingReason::TopUp,
            entered_at: at + Duration::seconds(60),
            last_observed_at: Some(at + Duration::seconds(60)),
        };
        let updates = vec![
            TimedTrackingUpdate {
                at: at + Duration::seconds(60),
                update: TrackingUpdate {
                    trading_session_date: "2027-01-15".to_owned(),
                    admitted: vec!["AMD".to_owned()],
                    released: Vec::new(),
                    roster: vec![tracked],
                },
            },
            TimedTrackingUpdate {
                at: at + Duration::seconds(90),
                update: TrackingUpdate {
                    trading_session_date: "2027-01-15".to_owned(),
                    admitted: Vec::new(),
                    released: vec!["AMD".to_owned()],
                    roster: Vec::new(),
                },
            },
        ];

        let gated = apply_tracking_gate(&mut predictions, &updates);

        assert!(gated > 0);
        assert!(
            predictions
                .iter()
                .filter(|row| row.decision_timestamp < at + Duration::seconds(60))
                .all(|row| {
                    row.prediction_disposition == PredictionDisposition::Ineligible
                        && row.prediction_reason.as_deref() == Some("INELIGIBLE_NOT_IN_ROSTER")
                })
        );
        assert!(
            predictions
                .iter()
                .filter(|row| row.decision_timestamp == at + Duration::seconds(60))
                .all(|row| {
                    row.prediction_reason.as_deref() != Some("INELIGIBLE_NOT_IN_ROSTER")
                })
        );
        assert!(
            predictions
                .iter()
                .filter(|row| row.decision_timestamp >= at + Duration::seconds(90))
                .all(|row| {
                    row.prediction_disposition == PredictionDisposition::Ineligible
                        && row.prediction_reason.as_deref() == Some("INELIGIBLE_NOT_IN_ROSTER")
                })
        );
    }
}
