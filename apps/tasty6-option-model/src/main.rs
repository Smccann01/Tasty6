use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use clap::Parser;
use journal::JournalReader;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use tasty6_core::{
    MoverObservationId, Origin, PredictionDisposition, PredictionId, ScenarioSetId, SnapshotId,
    hash_config,
};
use tasty6_options::{
    CandidateInputAuthority, CandidateRunInput, ContractProjectionInput, ExitPolicy, GreekScenario,
    ModelAuthority, OptionAnalyticsSnapshot, OptionModelEvidence, OptionModelPolicy, OptionQuote,
    OptionRight, RankingPolicy, RankingWeights, ScenarioPath, ScenarioSet, ScenarioStep,
    SpreadGenerationConfig, SpreadKind, model_option_scenario, project_contracts_for_ui,
};
use tasty6_prediction::{BaselineModel, BaselinePrediction};

#[derive(Debug, Parser)]
#[command(name = "tasty6-option-model")]
#[command(about = "Link a causal underlying forecast to recorded option quote/Greek scenarios")]
struct Arguments {
    canonical_journal: PathBuf,
    #[arg(long)]
    prediction_records: PathBuf,
    #[arg(long)]
    output: PathBuf,
    #[arg(long, default_value = "momentum")]
    model: String,
    #[arg(long, default_value_t = 300)]
    horizon_seconds: u32,
    #[arg(long, default_value_t = 0.0)]
    iv_change_points: f64,
    #[arg(long, default_value_t = 0.01)]
    exit_slippage_per_share: f64,
    #[arg(long, default_value_t = 2.0)]
    round_trip_fees_per_contract: f64,
    #[arg(long)]
    allow_stale_research: bool,
    /// Optional point-in-time input for the defined-risk spread laboratory. This fails closed
    /// unless the causal quote/Greek surface and realized-volatility evidence are usable.
    #[arg(long)]
    candidate_input_output: Option<PathBuf>,
    /// Optional authoritative `contracts[]` fragment for the Predictive Options Lab. Only fresh,
    /// source-timed scenario evidence is eligible; stale research evidence fails closed.
    #[arg(long)]
    contracts_ui_output: Option<PathBuf>,
    /// Optional immutable JSONL stream containing every causal frame that has a fresh, complete
    /// option surface. Skipped frames remain counted in the companion report.
    #[arg(long)]
    candidate_stream_output_dir: Option<PathBuf>,
}

#[derive(Clone, Debug, Default)]
struct PartialSurface {
    quote: Option<TimedFields>,
    greeks: Option<TimedFields>,
}

#[derive(Clone, Debug)]
struct TimedFields {
    received_at: DateTime<Utc>,
    source_at: Option<DateTime<Utc>>,
    timestamp_basis: String,
    fields: Value,
}

struct SurfaceCapture {
    selected: BTreeMap<String, SelectedContract>,
    surfaces: BTreeMap<String, PartialSurface>,
    underlying_prices: Vec<(DateTime<Utc>, f64)>,
}

#[derive(Clone, Debug)]
struct SelectedContract {
    days_to_expiration: i32,
    expiration: String,
    right: OptionRight,
    strike: f64,
    underlying_symbol: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct ForecastLink {
    prediction_id: PredictionId,
    snapshot_id: SnapshotId,
    symbol: String,
    mover_observation_id: Option<MoverObservationId>,
    model_version: String,
    decision_timestamp: DateTime<Utc>,
    horizon_seconds: u32,
    probability_up: f64,
    source_price: f64,
    expected_return: f64,
    expected_underlying_move: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct OptionModelReport {
    schema_version: u16,
    status: String,
    authority_scope: String,
    source_journal_sha256: String,
    source_predictions_sha256: String,
    evaluated_at: DateTime<Utc>,
    selected_contracts: u64,
    complete_surfaces: u64,
    fresh_projections: u64,
    research_only_stale_projections: u64,
    unavailable_projections: u64,
    forecast: ForecastLink,
    policy: OptionModelPolicy,
    evidence: Vec<OptionModelEvidence>,
    limitations: Vec<String>,
}

#[derive(Serialize)]
struct CandidateStreamReport {
    schema_version: u16,
    status: String,
    configured_prediction_frames: u64,
    emitted_candidate_inputs: u64,
    skipped_unavailable_frames: u64,
    candidate_inputs_sha256: String,
    model: String,
    horizon_seconds: u32,
    authority_scope: &'static str,
}

fn main() -> Result<()> {
    let arguments = Arguments::parse();
    if arguments.output.exists() {
        bail!("refusing to overwrite option-model output")
    }
    let model = parse_model(&arguments.model)?;
    let journal_end = journal_end_timestamp(&arguments.canonical_journal)?;
    let latest_decision =
        journal_end - chrono::Duration::seconds(i64::from(arguments.horizon_seconds));
    let forecast = select_forecast(
        &arguments.prediction_records,
        model,
        arguments.horizon_seconds,
        latest_decision,
    )?;
    let capture = read_surface(
        &arguments.canonical_journal,
        forecast.decision_timestamp,
        &forecast.symbol,
    )?;
    let mut policy = OptionModelPolicy::strict();
    policy.allow_stale_research = arguments.allow_stale_research;
    run_candidate_stream_if_requested(&arguments, model, &policy)?;
    let scenario = GreekScenario {
        underlying_move: forecast.expected_underlying_move,
        iv_change_points: arguments.iv_change_points,
        elapsed_seconds: forecast.horizon_seconds,
        exit_slippage_per_share: arguments.exit_slippage_per_share,
        round_trip_fees_per_contract: arguments.round_trip_fees_per_contract,
    };
    let evidence = build_evidence(
        &capture.selected,
        &capture.surfaces,
        &scenario,
        forecast.decision_timestamp,
        &policy,
    );
    write_optional_candidate_products(&arguments, &forecast, &capture, &policy)?;
    let fresh = count_authority(&evidence, ModelAuthority::Fresh);
    let stale = count_authority(&evidence, ModelAuthority::ResearchOnlyStale);
    let unavailable = count_authority(&evidence, ModelAuthority::Unavailable);
    let report = OptionModelReport {
        schema_version: 1,
        status: if fresh > 0 {
            "FRESH_MODEL_PROJECTION_AVAILABLE".to_owned()
        } else if stale > 0 {
            "RESEARCH_ONLY_STALE_PROJECTION".to_owned()
        } else {
            "BLOCKED_UNTRUSTED_OPTION_INPUTS".to_owned()
        },
        authority_scope: "READ_ONLY_RECORDED_MARKET_DATA_NO_ORDER_CAPABILITY".to_owned(),
        source_journal_sha256: hash_file(&arguments.canonical_journal)?,
        source_predictions_sha256: hash_file(&arguments.prediction_records)?,
        evaluated_at: forecast.decision_timestamp,
        selected_contracts: u64::try_from(capture.selected.len()).unwrap_or(u64::MAX),
        complete_surfaces: u64::try_from(
            capture
                .surfaces
                .values()
                .filter(|value| value.quote.is_some() && value.greeks.is_some())
                .count(),
        )
        .unwrap_or(u64::MAX),
        fresh_projections: fresh,
        research_only_stale_projections: stale,
        unavailable_projections: unavailable,
        forecast,
        policy,
        evidence,
        limitations: vec![
            "The option model is a local Greek approximation, not an expiration payoff model."
                .to_owned(),
            "Provider Greeks and quote timestamps must be fresh before the output has decision authority."
                .to_owned(),
            "Bounded research-only stale projections may create explicitly labeled simulation experiments, but cannot receive promotion rankings, gate decisions, or orders."
                .to_owned(),
            "Predictive accuracy requires future source-timed option quotes from regular-session captures."
                .to_owned(),
        ],
    };
    atomic_write(&arguments.output, &serde_json::to_vec_pretty(&report)?)?;
    print_report(&report, &arguments.output);
    Ok(())
}

fn write_optional_candidate_products(
    arguments: &Arguments,
    forecast: &ForecastLink,
    capture: &SurfaceCapture,
    policy: &OptionModelPolicy,
) -> Result<()> {
    if arguments.candidate_input_output.is_none() && arguments.contracts_ui_output.is_none() {
        return Ok(());
    }
    let input = build_candidate_input(
        forecast,
        capture,
        policy,
        arguments.exit_slippage_per_share,
        false,
    )
    .context("causal option surface cannot produce candidate input")?;
    if let Some(path) = &arguments.candidate_input_output {
        if path.exists() {
            bail!("refusing to overwrite candidate input output")
        }
        atomic_write(path, &serde_json::to_vec_pretty(&input)?)?;
        println!("CANDIDATE_INPUT {}", path.display());
    }
    if let Some(path) = &arguments.contracts_ui_output {
        if path.exists() {
            bail!("refusing to overwrite contract UI output")
        }
        let snapshots = selected_analytics_snapshots(capture);
        let projection = project_contracts_for_ui(&ContractProjectionInput {
            authority: input.authority,
            underlying_price_micros: dollars_to_micros(forecast.source_price)?,
            quotes: &input.quotes,
            snapshots: &snapshots,
            scenario_set: &input.scenario_set,
            exit_policy: &input.exit_policy,
            entry_fee_micros_per_contract: input.generation_config.entry_fee_micros_per_leg,
            exit_fee_micros_per_contract: input.generation_config.exit_fee_micros_per_leg,
            cost_policy_version: &input.generation_config.cost_policy_version,
        })?;
        atomic_write(path, &serde_json::to_vec_pretty(&projection)?)?;
        println!("CONTRACTS_UI {}", path.display());
    }
    Ok(())
}

fn run_candidate_stream_if_requested(
    arguments: &Arguments,
    model: BaselineModel,
    policy: &OptionModelPolicy,
) -> Result<()> {
    let Some(output_dir) = &arguments.candidate_stream_output_dir else {
        return Ok(());
    };
    build_candidate_stream(
        &arguments.canonical_journal,
        &arguments.prediction_records,
        model,
        arguments.horizon_seconds,
        policy,
        arguments.exit_slippage_per_share,
        output_dir,
    )
}

fn print_report(report: &OptionModelReport, output: &Path) {
    println!("OPTION_MODEL_STATUS {}", report.status);
    println!("SELECTED_CONTRACTS {}", report.selected_contracts);
    println!("COMPLETE_SURFACES {}", report.complete_surfaces);
    println!("FRESH_PROJECTIONS {}", report.fresh_projections);
    println!(
        "RESEARCH_ONLY_STALE_PROJECTIONS {}",
        report.research_only_stale_projections
    );
    println!("UNAVAILABLE_PROJECTIONS {}", report.unavailable_projections);
    println!("OUTPUT {}", output.display());
}

fn parse_model(value: &str) -> Result<BaselineModel> {
    match value.to_ascii_lowercase().as_str() {
        "prior" => Ok(BaselineModel::Prior),
        "momentum" => Ok(BaselineModel::Momentum),
        "mean-reversion" | "mean_reversion" => Ok(BaselineModel::MeanReversion),
        _ => bail!("model must be prior, momentum, or mean-reversion"),
    }
}

fn select_forecast(
    path: &Path,
    model: BaselineModel,
    horizon: u32,
    latest_decision: DateTime<Utc>,
) -> Result<ForecastLink> {
    if path.extension().is_some_and(|extension| extension == "t6j") {
        return select_stream_forecast(path, model, horizon, latest_decision);
    }
    let mut selected = None;
    for line in BufReader::new(fs::File::open(path)?).lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let prediction: BaselinePrediction = serde_json::from_str(&line)?;
        if prediction.model == model
            && prediction.horizon_seconds == horizon
            && prediction.prediction_disposition == PredictionDisposition::Predicted
            && prediction.decision_timestamp <= latest_decision
        {
            selected = Some(prediction);
        }
    }
    let prediction = selected.context("no matching predicted observation")?;
    let source_price = prediction
        .source_price
        .context("prediction has no source price")?;
    let expected_return = prediction
        .expected_return
        .context("prediction has no expected return")?;
    Ok(ForecastLink {
        prediction_id: prediction.prediction_id,
        snapshot_id: prediction
            .source_snapshot_id
            .context("prediction has no source snapshot")?,
        symbol: prediction.symbol,
        mover_observation_id: None,
        model_version: prediction.model_version,
        decision_timestamp: prediction.decision_timestamp,
        horizon_seconds: prediction.horizon_seconds,
        probability_up: prediction
            .probability_up
            .context("prediction has no probability")?,
        source_price,
        expected_return,
        expected_underlying_move: source_price * expected_return,
    })
}

fn select_stream_forecast(
    path: &Path,
    model: BaselineModel,
    horizon: u32,
    latest_decision: DateTime<Utc>,
) -> Result<ForecastLink> {
    let mut reader = JournalReader::open_streaming(path)?;
    let mut selected = None;
    while let Some(record) = reader.read_next()? {
        let event = record.to_event()?;
        if event.event_type != "PREDICTION" {
            continue;
        }
        if event.decision_timestamp > latest_decision {
            continue;
        }
        let payload = &event.payload;
        if payload.get("horizon_seconds").and_then(Value::as_u64) != Some(u64::from(horizon)) {
            continue;
        }
        let model_version = payload
            .get("model_version")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !model_version_matches(model, model_version) {
            continue;
        }
        selected = Some(forecast_from_event(&event, horizon)?);
    }
    selected.context("no matching predicted observation in prediction journal")
}

fn forecast_from_event(event: &tasty6_core::EventEnvelope, horizon: u32) -> Result<ForecastLink> {
    let payload = &event.payload;
    let forecast = payload
        .get("forecast")
        .and_then(Value::as_array)
        .context("prediction forecast is missing")?;
    let source_price = forecast
        .first()
        .and_then(|point| point.get("price"))
        .and_then(Value::as_f64)
        .context("prediction source price is missing")?;
    let expected_return = payload
        .get("expected_return")
        .and_then(Value::as_f64)
        .context("prediction expected return is missing")?;
    Ok(ForecastLink {
        prediction_id: serde_json::from_value(
            payload
                .get("prediction_id")
                .cloned()
                .context("prediction ID is missing")?,
        )?,
        snapshot_id: serde_json::from_value(
            payload
                .get("snapshot_id")
                .cloned()
                .context("snapshot ID is missing")?,
        )?,
        symbol: payload
            .get("symbol")
            .and_then(Value::as_str)
            .context("prediction symbol is missing")?
            .to_owned(),
        mover_observation_id: payload
            .get("mover_observation_id")
            .filter(|value| !value.is_null())
            .cloned()
            .map(serde_json::from_value)
            .transpose()?,
        model_version: payload
            .get("model_version")
            .and_then(Value::as_str)
            .context("model version is missing")?
            .to_owned(),
        decision_timestamp: event.decision_timestamp,
        horizon_seconds: horizon,
        probability_up: payload
            .get("probability_up")
            .and_then(Value::as_f64)
            .context("prediction probability is missing")?,
        source_price,
        expected_return,
        expected_underlying_move: source_price * expected_return,
    })
}

fn journal_end_timestamp(path: &Path) -> Result<DateTime<Utc>> {
    let mut reader = JournalReader::open_streaming(path)?;
    let mut end = None;
    while let Some(record) = reader.read_next()? {
        let event = record.to_event()?;
        end = Some(end.map_or(event.decision_timestamp, |current| {
            std::cmp::max(current, event.decision_timestamp)
        }));
    }
    end.context("market journal contains no events")
}

fn build_candidate_stream(
    market_path: &Path,
    predictions_path: &Path,
    model: BaselineModel,
    horizon: u32,
    policy: &OptionModelPolicy,
    slippage_per_share: f64,
    output_dir: &Path,
) -> Result<()> {
    if output_dir.exists() {
        bail!("refusing to overwrite candidate-stream output directory")
    }
    if predictions_path
        .extension()
        .is_none_or(|value| value != "t6j")
    {
        bail!("candidate-stream mode requires an immutable Build 4 prediction journal")
    }
    let journal_end = journal_end_timestamp(market_path)?;
    let latest_decision = journal_end - chrono::Duration::seconds(i64::from(horizon));
    let forecasts = read_stream_forecasts(predictions_path, model, horizon, latest_decision)?;
    if forecasts.is_empty() {
        bail!("candidate-stream mode found no complete-horizon prediction frames")
    }
    fs::create_dir_all(output_dir)?;
    let output_path = output_dir.join("candidate-inputs.jsonl");
    let partial_path = output_dir.join("candidate-inputs.jsonl.partial");
    let mut output = fs::File::create(&partial_path)?;
    let mut market = JournalReader::open_streaming(market_path)?;
    let mut next_event = market
        .read_next()?
        .map(|record| record.to_event())
        .transpose()?;
    let mut capture = SurfaceCapture {
        selected: BTreeMap::new(),
        surfaces: BTreeMap::new(),
        underlying_prices: Vec::new(),
    };
    let mut emitted = 0_u64;
    let mut skipped = 0_u64;
    for forecast in &forecasts {
        while next_event
            .as_ref()
            .is_some_and(|event| event.decision_timestamp <= forecast.decision_timestamp)
        {
            let event = next_event.take().expect("checked as present");
            apply_surface_event(&mut capture, &event, &forecast.symbol);
            next_event = market
                .read_next()?
                .map(|record| record.to_event())
                .transpose()?;
        }
        let retention_start = forecast.decision_timestamp - chrono::Duration::minutes(10);
        capture
            .underlying_prices
            .retain(|(timestamp, _)| *timestamp >= retention_start);
        let mut research_policy = policy.clone();
        research_policy.allow_stale_research = true;
        match build_candidate_input(
            forecast,
            &capture,
            &research_policy,
            slippage_per_share,
            true,
        ) {
            Ok(input) => {
                serde_json::to_writer(&mut output, &input)?;
                output.write_all(b"\n")?;
                emitted = emitted.saturating_add(1);
            }
            Err(_) => skipped = skipped.saturating_add(1),
        }
    }
    output.sync_all()?;
    drop(output);
    fs::rename(&partial_path, &output_path)?;
    let report = CandidateStreamReport {
        schema_version: 1,
        status: if emitted > 0 {
            "CAUSAL_CANDIDATE_STREAM_COMPLETE"
        } else {
            "NO_FRESH_COMPLETE_OPTION_FRAMES"
        }
        .to_owned(),
        configured_prediction_frames: u64::try_from(forecasts.len()).unwrap_or(u64::MAX),
        emitted_candidate_inputs: emitted,
        skipped_unavailable_frames: skipped,
        candidate_inputs_sha256: hash_file(&output_path)?,
        model: format!("{model:?}"),
        horizon_seconds: horizon,
        authority_scope: "READ_ONLY_RECORDED_MARKET_DATA_NO_ORDER_CAPABILITY",
    };
    atomic_write(
        &output_dir.join("candidate-stream-report.json"),
        &serde_json::to_vec_pretty(&report)?,
    )?;
    println!(
        "CANDIDATE_STREAM_FRAMES {}",
        report.configured_prediction_frames
    );
    println!("CANDIDATE_INPUTS {}", report.emitted_candidate_inputs);
    println!("SKIPPED_UNAVAILABLE {}", report.skipped_unavailable_frames);
    if emitted == 0 {
        bail!("no prediction frame had a fresh, complete option surface")
    }
    Ok(())
}

fn read_stream_forecasts(
    path: &Path,
    model: BaselineModel,
    horizon: u32,
    latest_decision: DateTime<Utc>,
) -> Result<Vec<ForecastLink>> {
    let mut reader = JournalReader::open_streaming(path)?;
    let mut forecasts = Vec::new();
    while let Some(record) = reader.read_next()? {
        let event = record.to_event()?;
        if event.event_type != "PREDICTION" || event.decision_timestamp > latest_decision {
            continue;
        }
        let payload = &event.payload;
        if payload.get("horizon_seconds").and_then(Value::as_u64) != Some(u64::from(horizon)) {
            continue;
        }
        let version = payload
            .get("model_version")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if model_version_matches(model, version) {
            forecasts.push(forecast_from_event(&event, horizon)?);
        }
    }
    forecasts.sort_by_key(|forecast| forecast.decision_timestamp);
    Ok(forecasts)
}

fn model_version_matches(model: BaselineModel, version: &str) -> bool {
    let expected = match model {
        BaselineModel::Prior => "PRIOR",
        BaselineModel::Momentum => "MOMENTUM",
        BaselineModel::MeanReversion => "MEAN_REVERSION",
        BaselineModel::Logistic => "LOGISTIC",
        BaselineModel::ReturnRegression => "RETURN_REGRESSION",
    };
    version.to_ascii_uppercase().contains(expected)
}

fn read_surface(path: &Path, cutoff: DateTime<Utc>, underlying: &str) -> Result<SurfaceCapture> {
    let mut reader = JournalReader::open_streaming(path)?;
    let mut capture = SurfaceCapture {
        selected: BTreeMap::new(),
        surfaces: BTreeMap::new(),
        underlying_prices: Vec::new(),
    };
    let mut evaluated_at = None;
    while let Some(record) = reader.read_next()? {
        let event = record.to_event()?;
        if event.decision_timestamp > cutoff {
            continue;
        }
        evaluated_at = Some(evaluated_at.map_or(event.decision_timestamp, |current| {
            std::cmp::max(current, event.decision_timestamp)
        }));
        apply_surface_event(&mut capture, &event, underlying);
    }
    evaluated_at.context("journal contains no causal events")?;
    Ok(capture)
}

fn apply_surface_event(
    capture: &mut SurfaceCapture,
    event: &tasty6_core::EventEnvelope,
    underlying: &str,
) {
    if event.event_type == "BOUNDED_OPTION_CHAIN_SELECTED" {
        if let Some(contracts) = event.payload.get("contracts").and_then(Value::as_array) {
            capture
                .selected
                .extend(contracts.iter().filter_map(selected_contract));
        }
        return;
    }
    if !matches!(event.event_type.as_str(), "MARKET_QUOTE" | "MARKET_GREEKS") {
        return;
    }
    let Some(symbol) = event.payload.get("symbol").and_then(Value::as_str) else {
        return;
    };
    if event.event_type == "MARKET_QUOTE" && symbol.eq_ignore_ascii_case(underlying) {
        if let Some(mid) = quote_mid(event.payload.get("fields").unwrap_or(&Value::Null)) {
            capture
                .underlying_prices
                .push((event.decision_timestamp, mid));
        }
        return;
    }
    if !capture.selected.contains_key(symbol) {
        return;
    }
    let timed = TimedFields {
        received_at: event.decision_timestamp,
        source_at: provider_source(event),
        timestamp_basis: event
            .payload
            .get("timestamp_basis")
            .and_then(Value::as_str)
            .unwrap_or("UNKNOWN")
            .to_owned(),
        fields: event.payload.get("fields").cloned().unwrap_or(Value::Null),
    };
    let surface = capture.surfaces.entry(symbol.to_owned()).or_default();
    if event.event_type == "MARKET_QUOTE" {
        surface.quote = Some(timed);
    } else {
        surface.greeks = Some(timed);
    }
}

fn selected_contract(contract: &Value) -> Option<(String, SelectedContract)> {
    let symbol = contract.get("streamer-symbol")?.as_str()?.to_owned();
    let days = i32::try_from(contract.get("days-to-expiration")?.as_i64()?).ok()?;
    let right = match contract.get("option-type")?.as_str()? {
        "C" => OptionRight::Call,
        "P" => OptionRight::Put,
        _ => return None,
    };
    Some((
        symbol,
        SelectedContract {
            days_to_expiration: days,
            expiration: contract.get("expiration-date")?.as_str()?.to_owned(),
            right,
            strike: contract.get("strike-price")?.as_str()?.parse().ok()?,
            underlying_symbol: contract.get("underlying-symbol")?.as_str()?.to_owned(),
        },
    ))
}

fn provider_source(event: &tasty6_core::EventEnvelope) -> Option<DateTime<Utc>> {
    let basis = event
        .payload
        .get("timestamp_basis")
        .and_then(Value::as_str)?;
    if basis == "RECEIVE_TIME_NO_VALID_PROVIDER_TIMESTAMP" {
        return Some(event.decision_timestamp);
    }
    if !basis.starts_with("PROVIDER_") {
        return None;
    }
    match &event.origin {
        Origin::Market(origin) => Some(origin.source_timestamp),
        Origin::Derived(_) => None,
    }
}

fn build_evidence(
    selected: &BTreeMap<String, SelectedContract>,
    surfaces: &BTreeMap<String, PartialSurface>,
    scenario: &GreekScenario,
    evaluated_at: DateTime<Utc>,
    policy: &OptionModelPolicy,
) -> Vec<OptionModelEvidence> {
    selected
        .iter()
        .filter_map(|(symbol, contract)| {
            let surface = surfaces.get(symbol)?;
            let quote = surface.quote.as_ref()?;
            let greeks = surface.greeks.as_ref()?;
            let snapshot = OptionAnalyticsSnapshot {
                symbol: symbol.clone(),
                days_to_expiration: contract.days_to_expiration,
                quote_received_at: quote.received_at,
                quote_source_at: quote.source_at,
                quote_timestamp_basis: quote.timestamp_basis.clone(),
                greeks_received_at: greeks.received_at,
                greeks_source_at: greeks.source_at,
                greeks_timestamp_basis: greeks.timestamp_basis.clone(),
                bid: number(&quote.fields, "bidPrice")?,
                ask: number(&quote.fields, "askPrice")?,
                implied_volatility: number(&greeks.fields, "volatility")?,
                delta: number(&greeks.fields, "delta")?,
                gamma: number(&greeks.fields, "gamma")?,
                theta_per_day: number(&greeks.fields, "theta")?,
                vega_per_iv_point: number(&greeks.fields, "vega")?,
                multiplier: 100,
            };
            Some(model_option_scenario(
                &snapshot,
                scenario,
                evaluated_at,
                policy,
            ))
        })
        .collect()
}

fn selected_analytics_snapshots(
    capture: &SurfaceCapture,
) -> BTreeMap<String, OptionAnalyticsSnapshot> {
    capture
        .selected
        .iter()
        .filter_map(|(symbol, contract)| {
            let surface = capture.surfaces.get(symbol)?;
            analytics_snapshot(symbol, contract, surface).map(|snapshot| (symbol.clone(), snapshot))
        })
        .collect()
}

fn build_candidate_input(
    forecast: &ForecastLink,
    capture: &SurfaceCapture,
    policy: &OptionModelPolicy,
    slippage_per_share: f64,
    allow_bounded_research_stale: bool,
) -> Result<CandidateRunInput> {
    let return_sigma = realized_return_sigma(
        &capture.underlying_prices,
        forecast.decision_timestamp,
        forecast.horizon_seconds,
    )
    .context("insufficient causal underlying observations for realized-volatility scenarios")?;
    let mut snapshots = BTreeMap::new();
    let mut quotes = Vec::new();
    let mut input_authority = CandidateInputAuthority::Fresh;
    for (symbol, contract) in &capture.selected {
        let Some(surface) = capture.surfaces.get(symbol) else {
            continue;
        };
        let Some(snapshot) = analytics_snapshot(symbol, contract, surface) else {
            continue;
        };
        let freshness = model_option_scenario(
            &snapshot,
            &GreekScenario {
                underlying_move: 0.0,
                iv_change_points: 0.0,
                elapsed_seconds: 0,
                exit_slippage_per_share: slippage_per_share,
                round_trip_fees_per_contract: 0.0,
            },
            forecast.decision_timestamp,
            policy,
        );
        match freshness.authority {
            ModelAuthority::Fresh => {}
            ModelAuthority::ResearchOnlyStale
                if allow_bounded_research_stale
                    && freshness
                        .quote_age_seconds
                        .is_some_and(|age| (0..=30).contains(&age))
                    && freshness
                        .greeks_age_seconds
                        .is_some_and(|age| (0..=300).contains(&age)) =>
            {
                input_authority = CandidateInputAuthority::ResearchOnlyStale;
            }
            ModelAuthority::ResearchOnlyStale | ModelAuthority::Unavailable => continue,
        }
        quotes.push(OptionQuote {
            symbol: symbol.clone(),
            underlying_symbol: contract.underlying_symbol.clone(),
            expiration: contract.expiration.clone(),
            days_to_expiration: snapshot.days_to_expiration,
            right: contract.right,
            strike_micros: dollars_to_micros(contract.strike)?,
            bid_micros: dollars_to_micros(snapshot.bid)?,
            ask_micros: dollars_to_micros(snapshot.ask)?,
            multiplier: snapshot.multiplier,
            liquidity_score: liquidity_score(snapshot.bid, snapshot.ask),
            delta: Some(snapshot.delta).filter(|value| value.is_finite()),
        });
        snapshots.insert(symbol.clone(), snapshot);
    }
    let fresh_calls = quotes
        .iter()
        .filter(|quote| quote.right == OptionRight::Call)
        .count();
    let fresh_puts = quotes
        .iter()
        .filter(|quote| quote.right == OptionRight::Put)
        .count();
    if fresh_calls < 2 || fresh_puts < 2 {
        bail!(
            "at least two fresh calls and two fresh puts are required; found {fresh_calls} calls and {fresh_puts} puts"
        )
    }
    let scenario_set = build_scenario_set(forecast, &snapshots, return_sigma, slippage_per_share)?;
    Ok(CandidateRunInput {
        prediction_id: forecast.prediction_id,
        snapshot_id: forecast.snapshot_id,
        mover_observation_id: forecast.mover_observation_id,
        decision_timestamp: forecast.decision_timestamp,
        authority: input_authority,
        quotes,
        generation_config: default_generation_config(),
        scenario_set,
        exit_policy: ExitPolicy {
            profit_target_return_on_risk: Some(0.30),
            stop_loss_return_on_risk: Some(0.20),
            invalidation: None,
            time_stop_minutes: forecast.horizon_seconds.div_ceil(60).max(1),
            policy_version: "target30_stop20_horizon_v1".to_owned(),
            grace_seconds: 0,
            stop_confirmation_steps: 1,
        },
        ranking_policy: default_ranking_policy(),
    })
}

fn default_generation_config() -> SpreadGenerationConfig {
    SpreadGenerationConfig {
        enabled_kinds: vec![
            SpreadKind::BullCallDebit,
            SpreadKind::BullPutCredit,
            SpreadKind::BearPutDebit,
            SpreadKind::BearCallCredit,
            SpreadKind::CallCalendarDebit,
            SpreadKind::PutCalendarDebit,
            SpreadKind::IronCondor,
            SpreadKind::IronButterfly,
            SpreadKind::CallButterfly,
            SpreadKind::PutButterfly,
        ],
        maximum_width_micros: 10_000_000,
        maximum_loss_micros: 2_000_000_000,
        maximum_leg_quote_width_micros: 1_000_000,
        minimum_liquidity_score: 40.0,
        entry_fee_micros_per_leg: 1_000_000,
        exit_fee_micros_per_leg: 1_000_000,
        maximum_candidates: 250,
        generator_version: "point_in_time_structure_v2".to_owned(),
        cost_policy_version: "conservative_quote_costs_v1".to_owned(),
        underlying_price_micros: None,
    }
}

fn default_ranking_policy() -> RankingPolicy {
    RankingPolicy {
        minimum_expected_pnl_micros: 0.0,
        minimum_return_on_risk: 0.10,
        minimum_liquidity_score: 40.0,
        maximum_loss_micros: 2_000_000_000,
        maximum_fill_uncertainty_micros: 100_000_000,
        weights: RankingWeights {
            expected_value: 0.30,
            return_on_risk: 0.25,
            target_probability: 0.25,
            tail_risk_penalty: 0.10,
            fill_uncertainty_penalty: 0.05,
            liquidity_penalty: 0.05,
        },
        policy_version: "balanced_defined_risk_v1".to_owned(),
    }
}

fn analytics_snapshot(
    symbol: &str,
    contract: &SelectedContract,
    surface: &PartialSurface,
) -> Option<OptionAnalyticsSnapshot> {
    let quote = surface.quote.as_ref()?;
    let greeks = surface.greeks.as_ref()?;
    Some(OptionAnalyticsSnapshot {
        symbol: symbol.to_owned(),
        days_to_expiration: contract.days_to_expiration,
        quote_received_at: quote.received_at,
        quote_source_at: quote.source_at,
        quote_timestamp_basis: quote.timestamp_basis.clone(),
        greeks_received_at: greeks.received_at,
        greeks_source_at: greeks.source_at,
        greeks_timestamp_basis: greeks.timestamp_basis.clone(),
        bid: number(&quote.fields, "bidPrice")?,
        ask: number(&quote.fields, "askPrice")?,
        implied_volatility: number(&greeks.fields, "volatility")?,
        delta: number(&greeks.fields, "delta")?,
        gamma: number(&greeks.fields, "gamma")?,
        theta_per_day: number(&greeks.fields, "theta")?,
        vega_per_iv_point: number(&greeks.fields, "vega")?,
        multiplier: 100,
    })
}

fn build_scenario_set(
    forecast: &ForecastLink,
    snapshots: &BTreeMap<String, OptionAnalyticsSnapshot>,
    return_sigma: f64,
    slippage_per_share: f64,
) -> Result<ScenarioSet> {
    const QUANTILES: [(f64, f64); 7] = [
        (-1.645, 0.05),
        (-1.0, 0.11),
        (-0.5, 0.15),
        (0.0, 0.38),
        (0.5, 0.15),
        (1.0, 0.11),
        (1.645, 0.05),
    ];
    let minutes = forecast.horizon_seconds.div_ceil(60).max(1);
    let mut paths = Vec::new();
    for (index, (z_score, probability)) in QUANTILES.into_iter().enumerate() {
        let mut steps = Vec::new();
        for minute in 1..=minutes {
            let fraction = f64::from(minute) / f64::from(minutes);
            let scenario_return =
                forecast.expected_return * fraction + z_score * return_sigma * fraction.sqrt();
            let underlying_price = forecast.source_price * (1.0 + scenario_return).max(0.01);
            let underlying_move = underlying_price - forecast.source_price;
            let elapsed_seconds = minute.saturating_mul(60).min(forecast.horizon_seconds);
            let mut sell_fills = BTreeMap::new();
            let mut buy_fills = BTreeMap::new();
            for (symbol, snapshot) in snapshots {
                let delta_change = snapshot.delta * underlying_move;
                let gamma_change = 0.5 * snapshot.gamma * underlying_move.powi(2);
                let theta_change = snapshot.theta_per_day * f64::from(elapsed_seconds) / 86_400.0;
                let modeled_change = delta_change + gamma_change + theta_change;
                let sell = (snapshot.bid + modeled_change - slippage_per_share).max(0.0);
                let buy = (snapshot.ask + modeled_change + slippage_per_share).max(0.0);
                sell_fills.insert(symbol.clone(), dollars_to_micros(sell)?);
                buy_fills.insert(symbol.clone(), dollars_to_micros(buy)?);
            }
            steps.push(ScenarioStep {
                elapsed_minutes: minute,
                underlying_price_micros: dollars_to_micros(underlying_price)?,
                iv_change: 0.0,
                skew_change: 0.0,
                liquidity_regime: "RECORDED_BASELINE".to_owned(),
                leg_sell_fill_micros: sell_fills,
                leg_buy_fill_micros: buy_fills,
            });
        }
        paths.push(ScenarioPath {
            scenario_id: format!("realized-vol-quantile-{index}"),
            probability,
            steps,
        });
    }
    let underlying_model_version = forecast.model_version.clone();
    let volatility_model_version = "causal_realized_variance_5m_v1".to_owned();
    let repricer_version = "anchored_delta_gamma_theta_v1".to_owned();
    let fill_model_version = "side_aware_bid_ask_slippage_v1".to_owned();
    let scenario_set_version = "seven_quantile_paths_v1".to_owned();
    let config_hash = hash_config(&serde_json::json!({
        "symbol": forecast.symbol,
        "decision_timestamp": forecast.decision_timestamp,
        "horizon_seconds": forecast.horizon_seconds,
        "underlying_model_version": underlying_model_version,
        "volatility_model_version": volatility_model_version,
        "repricer_version": repricer_version,
        "fill_model_version": fill_model_version,
        "scenario_set_version": scenario_set_version,
        "return_sigma": return_sigma,
        "slippage_per_share": slippage_per_share,
        "paths": paths,
    }))?;
    let scenario_set_id = ScenarioSetId::derived(&format!(
        "scenario-set/{}/{}/{}",
        forecast.prediction_id, forecast.snapshot_id, config_hash.0
    ));
    Ok(ScenarioSet {
        scenario_set_id,
        prediction_id: forecast.prediction_id,
        snapshot_id: forecast.snapshot_id,
        underlying_symbol: forecast.symbol.clone(),
        decision_timestamp: forecast.decision_timestamp,
        horizon_seconds: forecast.horizon_seconds,
        config_hash,
        generated_at: forecast.decision_timestamp,
        underlying_model_version,
        volatility_model_version,
        repricer_version,
        fill_model_version,
        scenario_set_version,
        paths,
    })
}

fn realized_return_sigma(
    prices: &[(DateTime<Utc>, f64)],
    cutoff: DateTime<Utc>,
    horizon_seconds: u32,
) -> Option<f64> {
    let start = cutoff - chrono::Duration::minutes(5);
    let mut sampled = BTreeMap::new();
    for (timestamp, price) in prices {
        if *timestamp >= start && *timestamp <= cutoff && price.is_finite() && *price > 0.0 {
            sampled.insert(timestamp.timestamp(), *price);
        }
    }
    let observations = sampled.into_iter().collect::<Vec<_>>();
    if observations.len() < 10 {
        return None;
    }
    let rates = observations
        .windows(2)
        .filter_map(|window| {
            let elapsed = window[1].0 - window[0].0;
            let elapsed = u32::try_from(elapsed).ok()?;
            (elapsed > 0).then(|| {
                let value = (window[1].1 / window[0].1).ln();
                value * value / f64::from(elapsed)
            })
        })
        .collect::<Vec<_>>();
    if rates.len() < 8 {
        return None;
    }
    let count = u32::try_from(rates.len()).ok()?;
    let variance_rate = rates.iter().sum::<f64>() / f64::from(count);
    let sigma = (variance_rate * f64::from(horizon_seconds)).sqrt();
    sigma.is_finite().then_some(sigma.max(0.0001))
}

fn quote_mid(fields: &Value) -> Option<f64> {
    let bid = number(fields, "bidPrice")?;
    let ask = number(fields, "askPrice")?;
    (bid >= 0.0 && ask >= bid).then_some(bid.midpoint(ask))
}

fn liquidity_score(bid: f64, ask: f64) -> f64 {
    if ask <= 0.0 || bid < 0.0 || ask < bid {
        return 0.0;
    }
    (100.0 * (1.0 - (ask - bid) / ask)).clamp(0.0, 100.0)
}

#[allow(clippy::cast_possible_truncation)]
fn dollars_to_micros(value: f64) -> Result<i64> {
    let scaled = value * 1_000_000.0;
    if !scaled.is_finite() || !(0.0..=9_000_000_000_000_000_000.0).contains(&scaled) {
        bail!("invalid nonnegative monetary value")
    }
    Ok(scaled.round() as i64)
}

fn number(fields: &Value, name: &str) -> Option<f64> {
    fields
        .get(name)
        .and_then(|value| {
            value
                .as_f64()
                .or_else(|| value.as_str().and_then(|text| text.parse().ok()))
        })
        .filter(|value| value.is_finite())
}

fn count_authority(evidence: &[OptionModelEvidence], authority: ModelAuthority) -> u64 {
    u64::try_from(
        evidence
            .iter()
            .filter(|value| value.authority == authority)
            .count(),
    )
    .unwrap_or(u64::MAX)
}

fn hash_file(path: &Path) -> Result<String> {
    Ok(tasty6_core::sha256_file(path)?)
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    if !parent.exists() {
        bail!("output parent does not exist")
    }
    let partial = path.with_extension("partial");
    fs::write(&partial, bytes)?;
    fs::rename(partial, path)?;
    Ok(())
}
