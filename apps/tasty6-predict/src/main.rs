use anyhow::{Context, Result, bail};
use chrono::Utc;
use clap::{Args, Parser, Subcommand};
use journal::JournalReader;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use tasty6_core::SessionId;
use tasty6_core::canonical_json;
use tasty6_prediction::{
    BaselinePrediction, ModelMetrics, PredictionConfig, PriceSample, calculate_metrics,
    evaluate_baselines,
};
use tasty6_replay::{
    SnapshotBuilder, SymbolState, effective_regular_market_state, restore_snapshot_fast,
};

mod stream;

#[derive(Parser, Debug)]
#[command(name = "tasty6-predict")]
#[command(about = "Causal baseline prediction experiments over immutable Tasty 6 replay")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    EvaluateAfterHours(EvaluateArguments),
    /// Produce an immutable Build 4 prediction stream and evidence ledger from replay journals.
    Stream(stream::StreamArguments),
}

#[derive(Args, Debug)]
struct EvaluateArguments {
    replay_dir: PathBuf,
    #[arg(long)]
    output_dir: PathBuf,
    #[arg(long, default_value = "SPY")]
    symbol: String,
    #[arg(long, default_value_t = 5)]
    decision_interval_seconds: u32,
    #[arg(long, default_value_t = 60)]
    lookback_seconds: u32,
    #[arg(long, value_delimiter = ',', default_value = "60,300")]
    horizons_seconds: Vec<u32>,
    #[arg(long, default_value_t = 15)]
    maximum_sample_age_seconds: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct EvaluationReport {
    schema_version: u16,
    experiment_status: String,
    evidence_scope: String,
    symbol: String,
    session_id: String,
    regular_market_state: String,
    overnight_eligible: bool,
    first_sample_at: chrono::DateTime<Utc>,
    last_sample_at: chrono::DateTime<Utc>,
    sample_span_seconds: i64,
    causal_price_samples: u64,
    source_canonical_sha256: String,
    source_snapshots_sha256: String,
    config: PredictionConfig,
    config_hash: String,
    code_version: String,
    prediction_records: u64,
    predictions_sha256: String,
    metrics: Vec<ModelMetrics>,
    limitations: Vec<String>,
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Command::EvaluateAfterHours(arguments) => evaluate_after_hours(&arguments),
        Command::Stream(arguments) => stream::run(&arguments),
    }
}

fn evaluate_after_hours(arguments: &EvaluateArguments) -> Result<()> {
    if arguments.output_dir.exists() {
        bail!("refusing to overwrite prediction output directory")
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
    let (session_id, regular_market_state, overnight_eligible, samples) =
        read_price_samples(&canonical_path, &snapshots_path, &config.symbol)?;
    if regular_market_state.eq_ignore_ascii_case("open") || !overnight_eligible {
        bail!(
            "after-hours evaluation requires a non-open regular market phase and overnight eligibility"
        )
    }
    let first = samples
        .first()
        .context("no underlying market samples found")?;
    let last = samples
        .last()
        .context("no underlying market samples found")?;
    let predictions = evaluate_baselines(&config, &samples)?;
    let metrics = calculate_metrics(&predictions);
    let predictions_bytes = json_lines(&predictions)?;
    let prediction_digest = format!("{:x}", Sha256::digest(&predictions_bytes));
    let code_version = executable_code_version()?;
    let config_hash = config.config_hash()?.0;
    let report = EvaluationReport {
        schema_version: 1,
        experiment_status: "EXPLORATORY_NOT_VALIDATED".to_owned(),
        evidence_scope: "ONE_RECORDED_PRODUCTION_AFTER_HOURS_SESSION".to_owned(),
        symbol: config.symbol.clone(),
        session_id: session_id.to_string(),
        regular_market_state,
        overnight_eligible,
        first_sample_at: first.timestamp,
        last_sample_at: last.timestamp,
        sample_span_seconds: (last.timestamp - first.timestamp).num_seconds(),
        causal_price_samples: u64::try_from(samples.len()).unwrap_or(u64::MAX),
        source_canonical_sha256: hash_file(&canonical_path)?,
        source_snapshots_sha256: hash_file(&snapshots_path)?,
        config,
        config_hash,
        code_version,
        prediction_records: u64::try_from(predictions.len()).unwrap_or(u64::MAX),
        predictions_sha256: prediction_digest,
        metrics,
        limitations: vec![
            "These are fixed causal baselines, not trained or validated production models.".to_owned(),
            "Overlapping horizons make adjacent observations statistically dependent.".to_owned(),
            "One short overnight session cannot establish expectancy, calibration, or trading edge."
                .to_owned(),
            "No option pricing, fills, transaction costs, or trade selection are evaluated.".to_owned(),
            "A flat terminal return is labeled not-up for binary scoring.".to_owned(),
        ],
    };
    persist_results(&arguments.output_dir, &predictions_bytes, &report)?;
    print_summary(&arguments.output_dir, &report);
    Ok(())
}

fn persist_results(
    output_dir: &Path,
    predictions_bytes: &[u8],
    report: &EvaluationReport,
) -> Result<()> {
    fs::create_dir_all(output_dir)?;
    atomic_write(&output_dir.join("predictions.jsonl"), predictions_bytes)?;
    atomic_write(
        &output_dir.join("prediction-report.json"),
        &serde_json::to_vec_pretty(report)?,
    )?;
    let mut checksum_lines = Vec::new();
    for name in ["predictions.jsonl", "prediction-report.json"] {
        checksum_lines.extend_from_slice(
            format!("{}  {name}\n", hash_file(&output_dir.join(name))?).as_bytes(),
        );
    }
    atomic_write(&output_dir.join("checksums.sha256"), &checksum_lines)?;
    Ok(())
}

fn print_summary(output_dir: &Path, report: &EvaluationReport) {
    println!("PASS: causal after-hours baseline experiment completed");
    println!("STATUS EXPLORATORY_NOT_VALIDATED");
    println!("PRICE_SAMPLES {}", report.causal_price_samples);
    println!("SPAN_SECONDS {}", report.sample_span_seconds);
    for metric in &report.metrics {
        println!(
            "MODEL {} HORIZON {}s LABELED {} BRIER {} ACCURACY {}",
            metric.model_version,
            metric.horizon_seconds,
            metric.labeled,
            display(metric.brier_score),
            display(metric.direction_accuracy)
        );
    }
    println!(
        "REPORT {}",
        output_dir.join("prediction-report.json").display()
    );
}

pub(crate) fn read_price_samples(
    canonical_path: &Path,
    snapshots_path: &Path,
    symbol: &str,
) -> Result<(SessionId, String, bool, Vec<PriceSample>)> {
    let mut events = JournalReader::open_streaming(canonical_path)?;
    let mut snapshots = JournalReader::open_streaming(snapshots_path)?;
    let mut output: Vec<PriceSample> = Vec::new();
    let normalized_symbol = symbol.to_ascii_uppercase();
    let mut snapshot_builder = SnapshotBuilder::for_symbols([normalized_symbol.clone()]);
    let mut session_id = None;
    let mut regular_market_state = None;
    let mut overnight_eligible = false;
    loop {
        let event = events
            .read_next()?
            .map(|record| record.to_event())
            .transpose()?;
        let snapshot_event = snapshots
            .read_next()?
            .map(|record| record.to_event())
            .transpose()?;
        match (event, snapshot_event) {
            (None, None) => break,
            (Some(event), Some(snapshot_event)) => {
                let snapshot =
                    restore_snapshot_fast(&mut snapshot_builder, &event, snapshot_event.payload)?;
                if !matches!(event.event_type.as_str(), "MARKET_QUOTE" | "MARKET_TRADE")
                    || event
                        .payload
                        .get("symbol")
                        .and_then(Value::as_str)
                        .is_none_or(|value| !value.eq_ignore_ascii_case(symbol))
                {
                    continue;
                }
                session_id.get_or_insert(event.session_id);
                let state = effective_regular_market_state(&snapshot, event.decision_timestamp);
                if state.is_some() {
                    regular_market_state = state;
                }
                overnight_eligible = snapshot
                    .reference
                    .get("UNDERLYING_TRADING_METADATA")
                    .and_then(|value| value.pointer("/data/overnight-trading-permitted"))
                    .and_then(Value::as_bool)
                    .unwrap_or(overnight_eligible);
                let overnight_context = regular_market_state
                    .as_deref()
                    .is_some_and(|state| !state.eq_ignore_ascii_case("open"))
                    && overnight_eligible;
                if let Some(price) = snapshot
                    .symbols
                    .get(&normalized_symbol)
                    .and_then(|state| symbol_price(state, overnight_context))
                {
                    let sample = PriceSample {
                        timestamp: event.decision_timestamp,
                        price,
                        snapshot_id: snapshot.snapshot_id,
                    };
                    if let Some(prior) = output.last_mut()
                        && prior.timestamp.timestamp() == sample.timestamp.timestamp()
                    {
                        *prior = sample;
                    } else {
                        output.push(sample);
                    }
                }
            }
            _ => bail!("canonical and snapshot journals have different lengths"),
        }
    }
    Ok((
        session_id.context("no session ID found")?,
        regular_market_state.context("no authoritative regular market state found")?,
        overnight_eligible,
        output,
    ))
}

fn symbol_price(state: &SymbolState, overnight_context: bool) -> Option<f64> {
    let quote_midpoint = || {
        let quote = state.quote.as_ref()?;
        let bid = quote.pointer("/fields/bidPrice").and_then(number)?;
        let ask = quote.pointer("/fields/askPrice").and_then(number)?;
        (bid > 0.0 && ask >= bid).then(|| f64::midpoint(bid, ask))
    };
    let last_trade = || {
        state
            .trade
            .as_ref()
            .and_then(|value| value.pointer("/fields/price"))
            .and_then(number)
    };
    if overnight_context {
        quote_midpoint()
    } else {
        last_trade().or_else(quote_midpoint)
    }
}

fn number(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str().and_then(|text| text.parse::<f64>().ok()))
        .filter(|value| value.is_finite())
}

fn json_lines(predictions: &[BaselinePrediction]) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    for prediction in predictions {
        bytes.extend_from_slice(&canonical_json(prediction)?);
        bytes.push(b'\n');
    }
    Ok(bytes)
}

fn executable_code_version() -> Result<String> {
    let executable = std::env::current_exe()?;
    Ok(format!(
        "{}+sha256:{}",
        env!("CARGO_PKG_VERSION"),
        hash_file(&executable)?
    ))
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

fn display(value: Option<f64>) -> String {
    value.map_or_else(|| "n/a".to_owned(), |number| format!("{number:.6}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overnight_price_uses_quote_instead_of_cached_regular_trade() {
        let state = SymbolState {
            quote: Some(serde_json::json!({
                "fields": {"bidPrice": 101.0, "askPrice": 103.0}
            })),
            trade: Some(serde_json::json!({"fields": {"price": 99.0}})),
            ..SymbolState::default()
        };
        assert_eq!(symbol_price(&state, true), Some(102.0));
        assert_eq!(symbol_price(&state, false), Some(99.0));
    }

    #[test]
    fn overnight_price_does_not_fall_back_to_cached_trade() {
        let state = SymbolState {
            trade: Some(serde_json::json!({"fields": {"price": 99.0}})),
            ..SymbolState::default()
        };
        assert_eq!(symbol_price(&state, true), None);
    }
}
