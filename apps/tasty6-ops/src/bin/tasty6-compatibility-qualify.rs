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

const QUALIFIER_VERSION: &str = "TASTYCAST_FORECAST_COMPATIBILITY_QUALIFIER_V1";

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
    promotion_authority: &'static str,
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
        "SELECT COUNT(DISTINCT trading_date) FROM compatibility_examples WHERE gate_mode=?1",
        source_mode,
    )?;
    let samples = count_mode(
        &connection,
        "SELECT COUNT(*) FROM compatibility_examples WHERE gate_mode=?1",
        source_mode,
    )?;
    let rejected = count_mode(
        &connection,
        "SELECT COUNT(*) FROM compatibility_examples
         WHERE gate_mode=?1 AND disposition IN ('SHADOW_REJECT','REJECT')",
        source_mode,
    )?;
    let matured_rejections = count_mode(
        &connection,
        "SELECT COUNT(*) FROM compatibility_examples
         WHERE gate_mode=?1 AND disposition IN ('SHADOW_REJECT','REJECT')
           AND realized_touched IS NOT NULL",
        source_mode,
    )?;
    let remote_reached = count_mode(
        &connection,
        "SELECT COUNT(*) FROM compatibility_examples
         WHERE gate_mode=?1 AND remote_barrier_reached=1",
        source_mode,
    )?;
    let rejected_positive_ev = count_mode(
        &connection,
        "SELECT COUNT(*) FROM compatibility_examples
         WHERE gate_mode=?1 AND rejected_positive_modeled_ev=1",
        source_mode,
    )?;
    let remote_rate = ratio(remote_reached, matured_rejections);
    let positive_ev_rate = ratio(rejected_positive_ev, rejected);
    let bins = calibrated_bins(&connection, arguments.mode.minimum_bin_samples())?;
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
    let passed = reasons.is_empty();
    let report = QualificationReport {
        schema_version: 1,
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
                "TASTYCAST_BARRIER_EMPIRICAL_WILSON_V1/{}",
                Utc::now().date_naive()
            ),
            qualification_report_sha256: report_sha,
            generated_at: Utc::now(),
            training_cutoff_date: Utc::now().date_naive().to_string(),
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
) -> Result<Vec<BarrierCalibrationBin>> {
    let mut statement = connection.prepare(
        "SELECT horizon_seconds,side,normalized_distance,COUNT(*),AVG(touched)
         FROM barrier_examples GROUP BY horizon_seconds,side,normalized_distance
         HAVING COUNT(*) >= ?1 ORDER BY horizon_seconds,side,normalized_distance",
    )?;
    let rows = statement.query_map([i64::try_from(minimum_samples)?], |row| {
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
    })?;
    let mut bins = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    for group in bins.chunk_by_mut(|left, right| {
        left.horizon_seconds == right.horizon_seconds && left.side == right.side
    }) {
        let mut previous_probability = 1.0_f64;
        let mut previous_lower = 1.0_f64;
        let mut previous_upper = 1.0_f64;
        for bin in group {
            bin.calibrated_probability_touch =
                bin.calibrated_probability_touch.min(previous_probability);
            bin.confidence_lower = bin
                .confidence_lower
                .min(previous_lower)
                .min(bin.calibrated_probability_touch);
            bin.confidence_upper = bin
                .confidence_upper
                .min(previous_upper)
                .max(bin.calibrated_probability_touch);
            previous_probability = bin.calibrated_probability_touch;
            previous_lower = bin.confidence_lower;
            previous_upper = bin.confidence_upper;
        }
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
        let mut previous_probability = 0.0_f64;
        let mut previous_lower = 0.0_f64;
        let mut previous_upper = 0.0_f64;
        for bin in group {
            bin.calibrated_probability_touch =
                bin.calibrated_probability_touch.max(previous_probability);
            bin.confidence_lower = bin
                .confidence_lower
                .max(previous_lower)
                .min(bin.calibrated_probability_touch);
            bin.confidence_upper = bin
                .confidence_upper
                .max(previous_upper)
                .max(bin.calibrated_probability_touch);
            previous_probability = bin.calibrated_probability_touch;
            previous_lower = bin.confidence_lower;
            previous_upper = bin.confidence_upper;
        }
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
        let bins = calibrated_bins(&connection, 5).unwrap();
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
}
