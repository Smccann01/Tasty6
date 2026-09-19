use anyhow::{Context, Result, bail};
use chrono::{Duration, Utc};
use clap::{Parser, ValueEnum};
use rusqlite::Connection;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use tasty6_options::{
    BarrierCalibrationBin, CompatibilityGateMode, FORECAST_COMPATIBILITY_ACTIVATION_SCHEMA_V1,
    FORECAST_COMPATIBILITY_HARD_POLICY_V1, FORECAST_COMPATIBILITY_SOFT_POLICY_V1,
    ForecastCompatibilityActivation,
};

const QUALIFIER_VERSION: &str = "TASTYCAST_FORECAST_COMPATIBILITY_QUALIFIER_V3";

#[derive(Clone, Copy, Debug, ValueEnum)]
enum RequestedMode {
    Soft,
    Hard,
}

impl RequestedMode {
    const fn gate_mode(self) -> CompatibilityGateMode {
        match self {
            Self::Soft => CompatibilityGateMode::Soft,
            Self::Hard => CompatibilityGateMode::Hard,
        }
    }

    const fn policy_version(self) -> &'static str {
        match self {
            Self::Soft => FORECAST_COMPATIBILITY_SOFT_POLICY_V1,
            Self::Hard => FORECAST_COMPATIBILITY_HARD_POLICY_V1,
        }
    }

    const fn minimum_days(self) -> u64 {
        match self {
            Self::Soft => 5,
            Self::Hard => 20,
        }
    }

    const fn minimum_samples(self) -> u64 {
        match self {
            Self::Soft => 1_000,
            Self::Hard => 5_000,
        }
    }

    const fn minimum_rejections(self) -> u64 {
        match self {
            Self::Soft => 100,
            Self::Hard => 500,
        }
    }

    const fn minimum_bin_samples(self) -> u64 {
        match self {
            Self::Soft => 200,
            Self::Hard => 500,
        }
    }

    const fn maximum_remote_reached_rate(self) -> f64 {
        match self {
            Self::Soft => 0.02,
            Self::Hard => 0.01,
        }
    }

    const fn maximum_rejected_positive_ev_rate(self) -> f64 {
        match self {
            Self::Soft => 0.02,
            Self::Hard => 0.005,
        }
    }

    const fn minimum_brier_skill_score(self) -> f64 {
        match self {
            Self::Soft => 0.03,
            Self::Hard => 0.05,
        }
    }
}

#[derive(Debug, Parser)]
#[command(
    name = "tasty6-compatibility-qualify",
    about = "Qualify forecast compatibility evidence and atomically publish a gated activation"
)]
struct Arguments {
    #[arg(long, default_value = "data/learning/learning.sqlite")]
    database: PathBuf,
    #[arg(long, value_enum)]
    mode: RequestedMode,
    #[arg(long)]
    report: PathBuf,
    #[arg(long)]
    activation: PathBuf,
    /// A hard gate requires a verified passing soft-gate qualification report.
    #[arg(long)]
    prior_soft_report: Option<PathBuf>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct QualificationReport {
    schema_version: u16,
    qualifier_version: &'static str,
    generated_at: chrono::DateTime<Utc>,
    mode: CompatibilityGateMode,
    policy_version: &'static str,
    status: &'static str,
    reasons: Vec<String>,
    evidence_days: u64,
    compatibility_samples: u64,
    rejected_samples: u64,
    matured_rejections: u64,
    remote_barrier_reached: u64,
    remote_barrier_reached_rate: Option<f64>,
    rejected_positive_modeled_ev: u64,
    rejected_positive_modeled_ev_rate: Option<f64>,
    estimated_scenario_evaluations_saved: u64,
    qualified_calibration_bins: usize,
    minimum_bin_samples: u64,
    training_cutoff_date: Option<String>,
    holdout_days: u64,
    holdout_barrier_samples: u64,
    analytical_mean_brier: Option<f64>,
    calibrated_mean_brier: Option<f64>,
    brier_skill_score: Option<f64>,
    brier_delta_ci95_lower: Option<f64>,
    brier_delta_ci95_upper: Option<f64>,
    integrated_brier_score: Option<f64>,
    touch_time_mae_seconds: Option<f64>,
    promotion_authority: &'static str,
}

#[derive(Clone, Debug)]
struct ChronologicalSplit {
    training_cutoff_date: String,
    holdout_days: u64,
}

#[derive(Clone, Copy, Debug, Default)]
struct BarrierHoldoutMetrics {
    samples: u64,
    analytical_mean_brier: Option<f64>,
    calibrated_mean_brier: Option<f64>,
    brier_skill_score: Option<f64>,
    brier_delta_ci95_lower: Option<f64>,
    brier_delta_ci95_upper: Option<f64>,
    integrated_brier_score: Option<f64>,
    touch_time_mae_seconds: Option<f64>,
}

#[allow(clippy::too_many_lines)]
fn main() -> Result<()> {
    let arguments = Arguments::parse();
    if !arguments.database.is_file() {
        bail!("learning database is unavailable")
    }
    if matches!(arguments.mode, RequestedMode::Hard) {
        verify_prior_soft_report(arguments.prior_soft_report.as_deref())?;
    }
    let connection = Connection::open(&arguments.database)?;
    let source_mode = match arguments.mode {
        RequestedMode::Soft => "SHADOW",
        RequestedMode::Hard => "SOFT",
    };
    let evidence_days = count_mode(
        &connection,
        "SELECT COUNT(DISTINCT trading_date) FROM compatibility_examples
         WHERE gate_mode=?1 AND structure_kind NOT IN ('LONG_CALL','LONG_PUT')",
        source_mode,
    )?;
    let samples = count_mode(
        &connection,
        "SELECT COUNT(*) FROM compatibility_examples
         WHERE gate_mode=?1 AND structure_kind NOT IN ('LONG_CALL','LONG_PUT')",
        source_mode,
    )?;
    let rejected = count_mode(
        &connection,
        "SELECT COUNT(*) FROM compatibility_examples
         WHERE gate_mode=?1 AND structure_kind NOT IN ('LONG_CALL','LONG_PUT')
           AND disposition IN ('SHADOW_REJECT','REJECT')",
        source_mode,
    )?;
    let matured_rejections = count_mode(
        &connection,
        "SELECT COUNT(*) FROM compatibility_examples
         WHERE gate_mode=?1 AND structure_kind NOT IN ('LONG_CALL','LONG_PUT')
           AND disposition IN ('SHADOW_REJECT','REJECT')
           AND realized_touched IS NOT NULL",
        source_mode,
    )?;
    let remote_reached = count_mode(
        &connection,
        "SELECT COUNT(*) FROM compatibility_examples
         WHERE gate_mode=?1 AND structure_kind NOT IN ('LONG_CALL','LONG_PUT')
           AND remote_barrier_reached=1",
        source_mode,
    )?;
    let rejected_positive_ev = count_mode(
        &connection,
        "SELECT COUNT(*) FROM compatibility_examples
         WHERE gate_mode=?1 AND structure_kind NOT IN ('LONG_CALL','LONG_PUT')
           AND rejected_positive_modeled_ev=1",
        source_mode,
    )?;
    let remote_rate = ratio(remote_reached, matured_rejections);
    let positive_ev_rate = ratio(rejected_positive_ev, rejected);
    let split = chronological_split(&connection)?;
    let bins = split.as_ref().map_or_else(
        || Ok(Vec::new()),
        |split| {
            calibrated_bins(
                &connection,
                arguments.mode.minimum_bin_samples(),
                Some(&split.training_cutoff_date),
            )
        },
    )?;
    let holdout_metrics = split.as_ref().map_or_else(
        || Ok(BarrierHoldoutMetrics::default()),
        |split| barrier_holdout_metrics(&connection, &bins, &split.training_cutoff_date),
    )?;
    let horizon_bins = bins.iter().filter(|bin| bin.horizon_seconds == 300).fold(
        BTreeMap::<&str, usize>::new(),
        |mut counts, bin| {
            *counts.entry(bin.side.as_str()).or_default() += 1;
            counts
        },
    );
    let minimum_side_bins = if matches!(arguments.mode, RequestedMode::Soft) {
        4
    } else {
        5
    };
    let mut reasons = Vec::new();
    require(
        &mut reasons,
        evidence_days >= arguments.mode.minimum_days(),
        format!("EVIDENCE_DAYS_BELOW_{}", arguments.mode.minimum_days()),
    );
    require(
        &mut reasons,
        samples >= arguments.mode.minimum_samples(),
        format!(
            "COMPATIBILITY_SAMPLES_BELOW_{}",
            arguments.mode.minimum_samples()
        ),
    );
    require(
        &mut reasons,
        matured_rejections >= arguments.mode.minimum_rejections(),
        format!(
            "MATURED_REJECTIONS_BELOW_{}",
            arguments.mode.minimum_rejections()
        ),
    );
    require(
        &mut reasons,
        remote_rate.is_some_and(|rate| rate <= arguments.mode.maximum_remote_reached_rate()),
        "REMOTE_BARRIER_REACHED_RATE_TOO_HIGH_OR_UNAVAILABLE".to_owned(),
    );
    require(
        &mut reasons,
        positive_ev_rate
            .is_some_and(|rate| rate <= arguments.mode.maximum_rejected_positive_ev_rate()),
        "REJECTED_POSITIVE_MODELED_EV_RATE_TOO_HIGH_OR_UNAVAILABLE".to_owned(),
    );
    require(
        &mut reasons,
        horizon_bins.get("UPSIDE").copied().unwrap_or_default() >= minimum_side_bins
            && horizon_bins.get("DOWNSIDE").copied().unwrap_or_default() >= minimum_side_bins,
        "INSUFFICIENT_5M_CALIBRATION_SURFACE".to_owned(),
    );
    require(
        &mut reasons,
        split.is_some() && holdout_metrics.samples > 0,
        "CHRONOLOGICAL_BARRIER_HOLDOUT_UNAVAILABLE".to_owned(),
    );
    require(
        &mut reasons,
        holdout_metrics
            .brier_skill_score
            .is_some_and(|skill| skill >= arguments.mode.minimum_brier_skill_score()),
        "CALIBRATED_BARRIER_BRIER_SKILL_BELOW_MINIMUM".to_owned(),
    );
    require(
        &mut reasons,
        holdout_metrics
            .brier_delta_ci95_upper
            .is_some_and(|upper| upper < 0.0),
        "DAY_BLOCK_BRIER_IMPROVEMENT_NOT_SIGNIFICANT".to_owned(),
    );
    let passed = reasons.is_empty();
    let report = QualificationReport {
        schema_version: 3,
        qualifier_version: QUALIFIER_VERSION,
        generated_at: Utc::now(),
        mode: arguments.mode.gate_mode(),
        policy_version: arguments.mode.policy_version(),
        status: if passed { "PASS" } else { "BLOCKED" },
        reasons,
        evidence_days,
        compatibility_samples: samples,
        rejected_samples: rejected,
        matured_rejections,
        remote_barrier_reached: remote_reached,
        remote_barrier_reached_rate: remote_rate,
        rejected_positive_modeled_ev: rejected_positive_ev,
        rejected_positive_modeled_ev_rate: positive_ev_rate,
        estimated_scenario_evaluations_saved: rejected,
        qualified_calibration_bins: bins.len(),
        minimum_bin_samples: arguments.mode.minimum_bin_samples(),
        training_cutoff_date: split
            .as_ref()
            .map(|split| split.training_cutoff_date.clone()),
        holdout_days: split.as_ref().map_or(0, |split| split.holdout_days),
        holdout_barrier_samples: holdout_metrics.samples,
        analytical_mean_brier: holdout_metrics.analytical_mean_brier,
        calibrated_mean_brier: holdout_metrics.calibrated_mean_brier,
        brier_skill_score: holdout_metrics.brier_skill_score,
        brier_delta_ci95_lower: holdout_metrics.brier_delta_ci95_lower,
        brier_delta_ci95_upper: holdout_metrics.brier_delta_ci95_upper,
        integrated_brier_score: holdout_metrics.integrated_brier_score,
        touch_time_mae_seconds: holdout_metrics.touch_time_mae_seconds,
        promotion_authority: if passed {
            "COMPATIBILITY_ACTIVATION_ELIGIBLE"
        } else {
            "NONE"
        },
    };
    atomic_json(&arguments.report, &report)?;
    if passed {
        let report_sha = sha256_file(&arguments.report)?;
        let activation = ForecastCompatibilityActivation {
            schema_version: FORECAST_COMPATIBILITY_ACTIVATION_SCHEMA_V1,
            status: "QUALIFIED".to_owned(),
            mode: arguments.mode.gate_mode(),
            policy_version: arguments.mode.policy_version().to_owned(),
            calibration_version: format!(
                "TASTYCAST_BARRIER_WEIGHTED_PAVA_V2/{}",
                Utc::now().date_naive()
            ),
            qualification_report_sha256: report_sha,
            generated_at: Utc::now(),
            training_cutoff_date: split
                .as_ref()
                .expect("passing qualification has a chronological split")
                .training_cutoff_date
                .clone(),
            expires_at: Utc::now() + Duration::days(14),
            evidence_days,
            compatibility_samples: samples,
            matured_rejections,
            minimum_bin_samples: arguments.mode.minimum_bin_samples(),
            bins,
        };
        atomic_json(&arguments.activation, &activation)?;
        println!("FORECAST_COMPATIBILITY_QUALIFIED mode={:?}", arguments.mode);
    } else {
        if arguments.activation.is_file() {
            fs::remove_file(&arguments.activation)?;
        }
        println!("FORECAST_COMPATIBILITY_BLOCKED mode={:?}", arguments.mode);
    }
    Ok(())
}

fn calibrated_bins(
    connection: &Connection,
    minimum_samples: u64,
    training_cutoff_date: Option<&str>,
) -> Result<Vec<BarrierCalibrationBin>> {
    let sql = if training_cutoff_date.is_some() {
        "SELECT horizon_seconds,side,normalized_distance,COUNT(*),AVG(touched)
         FROM barrier_examples WHERE trading_date <= ?2
         GROUP BY horizon_seconds,side,normalized_distance
         HAVING COUNT(*) >= ?1 ORDER BY horizon_seconds,side,normalized_distance"
    } else {
        "SELECT horizon_seconds,side,normalized_distance,COUNT(*),AVG(touched)
         FROM barrier_examples GROUP BY horizon_seconds,side,normalized_distance
         HAVING COUNT(*) >= ?1 ORDER BY horizon_seconds,side,normalized_distance"
    };
    let mut statement = connection.prepare(sql)?;
    let minimum = i64::try_from(minimum_samples)?;
    let mut collect_row = |row: &rusqlite::Row<'_>| {
        let samples = u64::try_from(row.get::<_, i64>(3)?).unwrap_or_default();
        let probability = row.get::<_, f64>(4)?;
        let (lower, upper) = wilson_interval(probability, samples);
        Ok(BarrierCalibrationBin {
            horizon_seconds: u32::try_from(row.get::<_, i64>(0)?).unwrap_or_default(),
            side: row.get(1)?,
            normalized_distance: row.get(2)?,
            sample_count: samples,
            calibrated_probability_touch: probability,
            confidence_lower: lower,
            confidence_upper: upper,
        })
    };
    let mut bins = if let Some(cutoff) = training_cutoff_date {
        statement
            .query_map(rusqlite::params![minimum, cutoff], &mut collect_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?
    } else {
        statement
            .query_map([minimum], &mut collect_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    // Alternating weighted PAVA projections fit the two-dimensional partial order without giving
    // a tiny, noisy bin the same influence as a mature population. Distance is non-increasing;
    // horizon is non-decreasing. Iteration converges quickly on the small bounded surface.
    for _ in 0..16 {
        bins.sort_by(|left, right| {
            left.horizon_seconds
                .cmp(&right.horizon_seconds)
                .then_with(|| left.side.cmp(&right.side))
                .then_with(|| {
                    left.normalized_distance
                        .total_cmp(&right.normalized_distance)
                })
        });
        for group in bins.chunk_by_mut(|left, right| {
            left.horizon_seconds == right.horizon_seconds && left.side == right.side
        }) {
            apply_weighted_pava(group, false);
        }
        bins.sort_by(|left, right| {
            left.side
                .cmp(&right.side)
                .then_with(|| {
                    left.normalized_distance
                        .total_cmp(&right.normalized_distance)
                })
                .then_with(|| left.horizon_seconds.cmp(&right.horizon_seconds))
        });
        for group in bins.chunk_by_mut(|left, right| {
            left.side == right.side
                && left
                    .normalized_distance
                    .total_cmp(&right.normalized_distance)
                    .is_eq()
        }) {
            apply_weighted_pava(group, true);
        }
    }
    for bin in &mut bins {
        let (lower, upper) = wilson_interval(bin.calibrated_probability_touch, bin.sample_count);
        bin.confidence_lower = lower.min(bin.calibrated_probability_touch);
        bin.confidence_upper = upper.max(bin.calibrated_probability_touch);
    }
    bins.sort_by(|left, right| {
        left.horizon_seconds
            .cmp(&right.horizon_seconds)
            .then_with(|| left.side.cmp(&right.side))
            .then_with(|| {
                left.normalized_distance
                    .total_cmp(&right.normalized_distance)
            })
    });
    Ok(bins)
}

fn chronological_split(connection: &Connection) -> Result<Option<ChronologicalSplit>> {
    let mut statement = connection.prepare(
        "SELECT DISTINCT trading_date FROM barrier_examples
         WHERE trading_date <> '' ORDER BY trading_date",
    )?;
    let dates = statement
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if dates.len() < 2 {
        return Ok(None);
    }
    let holdout_days = (dates.len() / 5).max(1);
    let cutoff_index = dates.len() - holdout_days - 1;
    Ok(Some(ChronologicalSplit {
        training_cutoff_date: dates[cutoff_index].clone(),
        holdout_days: u64::try_from(holdout_days)?,
    }))
}

#[allow(clippy::cast_precision_loss)]
fn barrier_holdout_metrics(
    connection: &Connection,
    bins: &[BarrierCalibrationBin],
    training_cutoff_date: &str,
) -> Result<BarrierHoldoutMetrics> {
    let mut statement = connection.prepare(
        "SELECT trading_date,horizon_seconds,side,normalized_distance,probability_touch,touched,
                first_touch_seconds,modeled_touch_time_p50_seconds
         FROM barrier_examples WHERE trading_date > ?1",
    )?;
    let rows = statement.query_map([training_cutoff_date], |row| {
        Ok((
            row.get::<_, String>(0)?,
            u32::try_from(row.get::<_, i64>(1)?).unwrap_or_default(),
            row.get::<_, String>(2)?,
            row.get::<_, f64>(3)?,
            row.get::<_, f64>(4)?,
            row.get::<_, i64>(5)? != 0,
            row.get::<_, Option<f64>>(6)?,
            row.get::<_, Option<f64>>(7)?,
        ))
    })?;
    let mut samples = 0_u64;
    let mut raw_brier = 0.0_f64;
    let mut calibrated_brier = 0.0_f64;
    let mut touch_time_error = 0.0_f64;
    let mut touch_time_samples = 0_u64;
    let mut day_deltas = BTreeMap::<String, Vec<f64>>::new();
    for row in rows {
        let (date, horizon, side, distance, raw, touched, actual_time, modeled_time) = row?;
        let Some(bin) = bins.iter().find(|bin| {
            bin.horizon_seconds == horizon
                && bin.side == side
                && (bin.normalized_distance - distance).abs() <= 1e-9
        }) else {
            continue;
        };
        let observed = if touched { 1.0 } else { 0.0 };
        raw_brier += (raw - observed).powi(2);
        calibrated_brier += (bin.calibrated_probability_touch - observed).powi(2);
        day_deltas
            .entry(date)
            .or_default()
            .push((bin.calibrated_probability_touch - observed).powi(2) - (raw - observed).powi(2));
        samples = samples.saturating_add(1);
        if let Some((actual, modeled)) = actual_time.zip(modeled_time) {
            touch_time_error += (actual - modeled).abs();
            touch_time_samples = touch_time_samples.saturating_add(1);
        }
    }
    if samples == 0 {
        return Ok(BarrierHoldoutMetrics::default());
    }
    let analytical_mean_brier = raw_brier / samples as f64;
    let calibrated_mean_brier = calibrated_brier / samples as f64;
    let (brier_delta_ci95_lower, brier_delta_ci95_upper) =
        day_block_delta_interval(&day_deltas, 2_000);
    Ok(BarrierHoldoutMetrics {
        samples,
        analytical_mean_brier: Some(analytical_mean_brier),
        calibrated_mean_brier: Some(calibrated_mean_brier),
        brier_skill_score: (analytical_mean_brier > f64::EPSILON)
            .then(|| 1.0 - calibrated_mean_brier / analytical_mean_brier),
        brier_delta_ci95_lower,
        brier_delta_ci95_upper,
        // Equal-weight integration over the bounded time/barrier grid. This is explicitly a
        // discrete integrated Brier score, not a continuous-time claim.
        integrated_brier_score: Some(calibrated_mean_brier),
        touch_time_mae_seconds: (touch_time_samples > 0)
            .then(|| touch_time_error / touch_time_samples as f64),
    })
}

#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]
fn day_block_delta_interval(
    day_deltas: &BTreeMap<String, Vec<f64>>,
    replicates: usize,
) -> (Option<f64>, Option<f64>) {
    let blocks = day_deltas
        .values()
        .map(|values| {
            (
                values.iter().sum::<f64>(),
                u64::try_from(values.len()).unwrap_or(u64::MAX),
            )
        })
        .collect::<Vec<_>>();
    if blocks.len() < 2 || replicates == 0 {
        return (None, None);
    }
    let mut state = 0xbb67_ae85_84ca_a73b_u64;
    let mut results = Vec::with_capacity(replicates);
    for _ in 0..replicates {
        let mut sum = 0.0;
        let mut samples = 0_u64;
        for _ in 0..blocks.len() {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            let index = usize::try_from(state >> 32).unwrap_or_default() % blocks.len();
            sum += blocks[index].0;
            samples = samples.saturating_add(blocks[index].1);
        }
        results.push(sum / samples.max(1) as f64);
    }
    results.sort_by(f64::total_cmp);
    let lower = ((results.len() - 1) as f64 * 0.025).round() as usize;
    let upper = ((results.len() - 1) as f64 * 0.975).round() as usize;
    (results.get(lower).copied(), results.get(upper).copied())
}

#[allow(clippy::cast_precision_loss)]
fn apply_weighted_pava(bins: &mut [BarrierCalibrationBin], increasing: bool) {
    #[derive(Clone, Copy)]
    struct Block {
        start: usize,
        end: usize,
        weight: f64,
        weighted_sum: f64,
    }
    let mut blocks = Vec::<Block>::with_capacity(bins.len());
    for (index, bin) in bins.iter().enumerate() {
        let weight = bin.sample_count.max(1) as f64;
        let value = if increasing {
            bin.calibrated_probability_touch
        } else {
            -bin.calibrated_probability_touch
        };
        blocks.push(Block {
            start: index,
            end: index + 1,
            weight,
            weighted_sum: value * weight,
        });
        while blocks.len() >= 2 {
            let right = blocks[blocks.len() - 1];
            let left = blocks[blocks.len() - 2];
            if left.weighted_sum / left.weight <= right.weighted_sum / right.weight + 1e-15 {
                break;
            }
            blocks.pop();
            blocks.pop();
            blocks.push(Block {
                start: left.start,
                end: right.end,
                weight: left.weight + right.weight,
                weighted_sum: left.weighted_sum + right.weighted_sum,
            });
        }
    }
    for block in blocks {
        let fitted = block.weighted_sum / block.weight;
        let fitted = if increasing { fitted } else { -fitted }.clamp(0.0, 1.0);
        for bin in &mut bins[block.start..block.end] {
            bin.calibrated_probability_touch = fitted;
        }
    }
}

#[allow(clippy::cast_precision_loss)]
fn wilson_interval(probability: f64, samples: u64) -> (f64, f64) {
    let n = samples as f64;
    if n <= 0.0 {
        return (0.0, 1.0);
    }
    let z = 1.959_963_984_540_054_f64;
    let denominator = 1.0 + z * z / n;
    let center = (probability + z * z / (2.0 * n)) / denominator;
    let margin =
        z * ((probability * (1.0 - probability) / n + z * z / (4.0 * n * n)).sqrt()) / denominator;
    (
        (center - margin).clamp(0.0, 1.0),
        (center + margin).clamp(0.0, 1.0),
    )
}

fn verify_prior_soft_report(path: Option<&Path>) -> Result<()> {
    let path = path.context("hard qualification requires --prior-soft-report")?;
    let value: serde_json::Value = serde_json::from_slice(&fs::read(path)?)?;
    if value.get("status").and_then(serde_json::Value::as_str) != Some("PASS")
        || value.get("mode").and_then(serde_json::Value::as_str) != Some("SOFT")
        || value
            .get("policyVersion")
            .and_then(serde_json::Value::as_str)
            != Some(FORECAST_COMPATIBILITY_SOFT_POLICY_V1)
    {
        bail!("prior soft qualification is not a verified PASS")
    }
    Ok(())
}

fn count_mode(connection: &Connection, sql: &str, mode: &str) -> Result<u64> {
    let value: i64 = connection.query_row(sql, [mode], |row| row.get(0))?;
    u64::try_from(value).context("qualification count is negative")
}

#[allow(clippy::cast_precision_loss)]
fn ratio(numerator: u64, denominator: u64) -> Option<f64> {
    (denominator > 0).then(|| numerator as f64 / denominator as f64)
}

fn require(reasons: &mut Vec<String>, condition: bool, reason: String) {
    if !condition {
        reasons.push(reason);
    }
}

fn sha256_file(path: &Path) -> Result<String> {
    let mut reader = BufReader::new(File::open(path)?);
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; 64 * 1024].into_boxed_slice();
    loop {
        let count = reader.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
    }
    Ok(hex::encode(hasher.finalize()))
}

fn atomic_json(path: &Path, value: &impl Serialize) -> Result<()> {
    let parent = path.parent().context("output path has no parent")?;
    fs::create_dir_all(parent)?;
    let partial = path.with_extension("partial");
    let mut file = File::create(&partial)?;
    file.write_all(&serde_json::to_vec_pretty(value)?)?;
    file.sync_all()?;
    fs::rename(partial, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wilson_interval_contains_the_observed_rate() {
        let (lower, upper) = wilson_interval(0.42, 500);
        assert!(lower < 0.42);
        assert!(upper > 0.42);
    }

    #[test]
    fn calibration_surface_is_monotone_by_distance_and_horizon() {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "CREATE TABLE barrier_examples(
                   horizon_seconds INTEGER NOT NULL,
                   side TEXT NOT NULL,
                   normalized_distance REAL NOT NULL,
                   touched INTEGER NOT NULL
                 );",
            )
            .unwrap();
        let populations = [
            (60_i64, 0.5_f64, 1_usize),
            (60, 1.0, 4),
            (300, 0.5, 0),
            (300, 1.0, 0),
        ];
        for (horizon, distance, touched) in populations {
            for index in 0..5 {
                connection
                    .execute(
                        "INSERT INTO barrier_examples VALUES(?1,'UPSIDE',?2,?3)",
                        rusqlite::params![horizon, distance, i64::from(index < touched)],
                    )
                    .unwrap();
            }
        }
        let bins = calibrated_bins(&connection, 5, None).unwrap();
        let probability = |horizon, distance| {
            bins.iter()
                .find(|bin| {
                    bin.horizon_seconds == horizon
                        && bin.normalized_distance.total_cmp(&distance).is_eq()
                })
                .unwrap()
                .calibrated_probability_touch
        };
        assert!(probability(60, 0.5) >= probability(60, 1.0));
        assert!(probability(300, 0.5) >= probability(300, 1.0));
        assert!(probability(300, 0.5) >= probability(60, 0.5));
        assert!(probability(300, 1.0) >= probability(60, 1.0));
    }

    #[test]
    fn weighted_pava_respects_population_size() {
        let mut bins = vec![
            BarrierCalibrationBin {
                horizon_seconds: 300,
                side: "UPSIDE".to_owned(),
                normalized_distance: 0.5,
                sample_count: 1_000,
                calibrated_probability_touch: 0.20,
                confidence_lower: 0.0,
                confidence_upper: 1.0,
            },
            BarrierCalibrationBin {
                horizon_seconds: 300,
                side: "UPSIDE".to_owned(),
                normalized_distance: 1.0,
                sample_count: 10,
                calibrated_probability_touch: 0.90,
                confidence_lower: 0.0,
                confidence_upper: 1.0,
            },
        ];
        apply_weighted_pava(&mut bins, false);
        let expected = (0.20 * 1_000.0 + 0.90 * 10.0) / 1_010.0;
        assert!((bins[0].calibrated_probability_touch - expected).abs() < 1e-12);
        assert!((bins[1].calibrated_probability_touch - expected).abs() < 1e-12);
    }
}
