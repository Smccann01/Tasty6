use anyhow::{Context, Result, bail};
use chrono::{DateTime, Datelike, NaiveDate, TimeZone, Utc};
use clap::Parser;
use journal::JournalReader;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use tasty6_core::sha256_file;
use tasty6_options::{CandidateInputAuthority, CandidateRunInput};
use tasty6_volatility::{
    DataTier, ForwardEstimationPolicy, OptionRight, ParityQuote, SurfaceQuote,
    estimate_forward_from_parity,
};

const AUTHORITY: &str = "REPLAY_SHADOW_INPUT_ONLY_NO_BROKER_WRITE_AUTHORITY";

#[derive(Debug, Parser)]
#[command(name = "tasty6-volatility-journal")]
#[command(about = "Build fail-closed volatility research input from a canonical market journal")]
struct Arguments {
    canonical_journal: PathBuf,
    #[arg(long)]
    underlying: String,
    #[arg(long)]
    output: PathBuf,
    #[arg(long)]
    observed_at: Option<DateTime<Utc>>,
    /// Optional candidate input used to attach exact prediction/snapshot lineage.
    #[arg(long)]
    candidate_input: Option<PathBuf>,
    /// Optional read-only session projection used only for shadow strategy expression.
    #[arg(long)]
    forecast_projection: Option<PathBuf>,
    /// Optional volatility-position context for shadow management advice.
    #[arg(long)]
    management_context: Option<PathBuf>,
    #[arg(long, default_value_t = 0.60)]
    directional_threshold: f64,
    #[arg(long, default_value_t = 0.04)]
    annual_rate: f64,
    #[arg(long, default_value_t = 21)]
    settlement_hour_utc: u32,
    #[arg(long, default_value_t = 15)]
    maximum_quote_age_seconds: i64,
    #[arg(long, default_value_t = 60)]
    return_interval_seconds: i64,
    #[arg(long, default_value_t = 20)]
    minimum_return_observations: usize,
    #[arg(long, default_value_t = 10)]
    minimum_vov_observations: usize,
    #[arg(long, default_value_t = 300)]
    horizon_seconds: u32,
    #[arg(long, default_value_t = 0.94)]
    rv_decay: f64,
    #[arg(long, default_value_t = 0.001)]
    hedge_cost_variance: f64,
}

#[derive(Clone, Debug)]
struct SelectedContract {
    contract_id: String,
    expiry: NaiveDate,
    strike: f64,
    right: OptionRight,
}

#[derive(Clone, Debug)]
struct TimedQuote {
    at: DateTime<Utc>,
    bid: f64,
    ask: f64,
}

#[derive(Default)]
struct Capture {
    session_key: Option<String>,
    selected: BTreeMap<String, SelectedContract>,
    latest_quotes: HashMap<String, TimedQuote>,
    underlying_prices: Vec<(DateTime<Utc>, f64)>,
    volatility_history: HashMap<String, Vec<(DateTime<Utc>, f64)>>,
    latest_market_at: Option<DateTime<Utc>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ResearchInput {
    schema_version: u16,
    session_key: String,
    source_snapshot_key: String,
    source_snapshot_id: Option<tasty6_core::SnapshotId>,
    underlying_symbol: String,
    observed_at: DateTime<Utc>,
    data_tier: DataTier,
    expiries: Vec<ExpiryRequest>,
    log_returns: Vec<f64>,
    periods_per_year: f64,
    rv_decay: f64,
    horizon_seconds: u32,
    volatility_history: Vec<f64>,
    jump_score: f64,
    hedge_cost_variance: f64,
    structure: Option<Value>,
    forecast: Option<ForecastRequest>,
    hedge: Option<Value>,
    management: Option<Value>,
    attribution: Option<Value>,
    input_diagnostics: InputDiagnostics,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ExpiryRequest {
    expiry: String,
    forward: f64,
    discount_factor: f64,
    time_years: f64,
    quotes: Vec<SurfaceQuote>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ForecastRequest {
    prediction_key: String,
    prediction_id: tasty6_core::PredictionId,
    probability_up: f64,
    expected_absolute_move_fraction: f64,
    accepted: bool,
    directional_threshold: f64,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProjectionForecastInput {
    symbol: String,
    prediction_id: tasty6_core::PredictionId,
    snapshot_id: tasty6_core::SnapshotId,
    decision_timestamp: DateTime<Utc>,
    underlying_price: f64,
    model_up_probability: f64,
    horizon_minutes: u32,
    forecast_acceptance: Option<ProjectionForecastAcceptance>,
    forecast: Vec<ProjectionForecastPoint>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProjectionForecastAcceptance {
    disposition: String,
    horizon_seconds: u32,
}

#[derive(Clone, Debug, Deserialize)]
struct ProjectionForecastPoint {
    price: f64,
    p10: f64,
    p90: f64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct InputDiagnostics {
    authority: &'static str,
    selected_contracts: usize,
    fresh_contract_quotes: usize,
    expiry_count: usize,
    return_observations: usize,
    vov_observations: usize,
    maximum_quote_age_seconds: i64,
    forward_estimator: &'static str,
}

fn main() -> Result<()> {
    let arguments = Arguments::parse();
    validate_arguments(&arguments)?;
    if arguments.output.exists() {
        bail!("refusing to overwrite volatility journal input")
    }
    let underlying = arguments.underlying.trim().to_ascii_uppercase();
    let candidate = arguments
        .candidate_input
        .as_deref()
        .map(read_json::<CandidateRunInput>)
        .transpose()?;
    let projection = arguments
        .forecast_projection
        .as_deref()
        .map(read_json::<ProjectionForecastInput>)
        .transpose()?;
    if let (Some(explicit), Some(candidate)) = (arguments.observed_at, candidate.as_ref())
        && explicit != candidate.decision_timestamp
    {
        bail!("--observed-at must equal candidate decision timestamp")
    }
    let cutoff = arguments
        .observed_at
        .or(candidate.as_ref().map(|value| value.decision_timestamp));
    let capture = read_journal(&arguments.canonical_journal, &underlying, cutoff)?;
    let observed_at = cutoff
        .or(capture.latest_market_at)
        .context("journal contains no causal market observations")?;
    let input = build_input(
        &arguments,
        &underlying,
        capture,
        observed_at,
        candidate.as_ref(),
        projection.as_ref(),
    )?;
    atomic_write(&arguments.output, &serde_json::to_vec_pretty(&input)?)?;
    println!(
        "volatility journal input: {} expiries | {} quotes | {} | {}",
        input.expiries.len(),
        input.input_diagnostics.fresh_contract_quotes,
        AUTHORITY,
        arguments.output.display()
    );
    Ok(())
}

fn validate_arguments(arguments: &Arguments) -> Result<()> {
    if (arguments.candidate_input.is_some() && arguments.forecast_projection.is_some())
        || arguments.underlying.trim().is_empty()
        || !arguments.annual_rate.is_finite()
        || !(-0.10..=0.50).contains(&arguments.annual_rate)
        || arguments.settlement_hour_utc > 23
        || arguments.maximum_quote_age_seconds <= 0
        || arguments.return_interval_seconds <= 0
        || arguments.minimum_return_observations < 2
        || arguments.minimum_vov_observations < 2
        || arguments.horizon_seconds == 0
        || !arguments.directional_threshold.is_finite()
        || !(0.5..1.0).contains(&arguments.directional_threshold)
        || !arguments.rv_decay.is_finite()
        || !(0.0..1.0).contains(&arguments.rv_decay)
        || !arguments.hedge_cost_variance.is_finite()
        || arguments.hedge_cost_variance < 0.0
    {
        bail!("volatility journal adapter arguments are invalid")
    }
    Ok(())
}

fn read_journal(path: &Path, underlying: &str, cutoff: Option<DateTime<Utc>>) -> Result<Capture> {
    let mut reader = JournalReader::open_streaming(path)?;
    let mut capture = Capture::default();
    while let Some(record) = reader.read_next()? {
        let event = record.to_event()?;
        if cutoff.is_some_and(|value| event.decision_timestamp > value) {
            continue;
        }
        capture
            .session_key
            .get_or_insert_with(|| event.session_id.to_string());
        if matches!(
            event.event_type.as_str(),
            "VOL_SURFACE_ROSTER_SELECTED" | "BOUNDED_OPTION_CHAIN_SELECTED"
        ) {
            apply_roster(&mut capture, &event.payload, underlying);
            continue;
        }
        if !matches!(event.event_type.as_str(), "MARKET_QUOTE" | "MARKET_GREEKS") {
            continue;
        }
        capture.latest_market_at = Some(
            capture
                .latest_market_at
                .map_or(event.decision_timestamp, |current| {
                    current.max(event.decision_timestamp)
                }),
        );
        let Some(symbol) = event.payload.get("symbol").and_then(Value::as_str) else {
            continue;
        };
        let fields = event.payload.get("fields").unwrap_or(&Value::Null);
        if event.event_type == "MARKET_QUOTE" && symbol.eq_ignore_ascii_case(underlying) {
            if let Some(mid) = quote_mid(fields) {
                capture
                    .underlying_prices
                    .push((event.decision_timestamp, mid));
            }
        } else if event.event_type == "MARKET_QUOTE" && capture.selected.contains_key(symbol) {
            if let (Some(bid), Some(ask)) = (number(fields, "bidPrice"), number(fields, "askPrice"))
                && bid >= 0.0
                && ask > bid
            {
                capture.latest_quotes.insert(
                    symbol.to_owned(),
                    TimedQuote {
                        at: event.decision_timestamp,
                        bid,
                        ask,
                    },
                );
            }
        } else if event.event_type == "MARKET_GREEKS"
            && capture.selected.contains_key(symbol)
            && let Some(volatility) = number(fields, "volatility")
            && volatility > 0.0
        {
            capture
                .volatility_history
                .entry(symbol.to_owned())
                .or_default()
                .push((event.decision_timestamp, volatility));
        }
    }
    Ok(capture)
}

fn apply_roster(capture: &mut Capture, payload: &Value, underlying: &str) {
    if !payload
        .get("underlying")
        .and_then(Value::as_str)
        .is_some_and(|value| value.eq_ignore_ascii_case(underlying))
    {
        return;
    }
    let Some(contracts) = payload.get("contracts").and_then(Value::as_array) else {
        return;
    };
    capture.selected.clear();
    for contract in contracts {
        let Some((symbol, selected)) = selected_contract(contract) else {
            continue;
        };
        capture.selected.insert(symbol, selected);
    }
}

fn selected_contract(value: &Value) -> Option<(String, SelectedContract)> {
    let contract_id = value.get("streamer-symbol")?.as_str()?.to_owned();
    let right = match value.get("option-type")?.as_str()? {
        "C" => OptionRight::Call,
        "P" => OptionRight::Put,
        _ => return None,
    };
    Some((
        contract_id.clone(),
        SelectedContract {
            contract_id,
            expiry: value.get("expiration-date")?.as_str()?.parse().ok()?,
            strike: value.get("strike-price")?.as_str()?.parse().ok()?,
            right,
        },
    ))
}

#[allow(clippy::too_many_lines, clippy::cast_precision_loss)]
fn build_input(
    arguments: &Arguments,
    underlying: &str,
    capture: Capture,
    observed_at: DateTime<Utc>,
    candidate: Option<&CandidateRunInput>,
    projection: Option<&ProjectionForecastInput>,
) -> Result<ResearchInput> {
    if let Some(candidate) = candidate
        && (candidate.scenario_set.underlying_symbol != underlying
            || candidate.decision_timestamp != observed_at
            || candidate.scenario_set.prediction_id != candidate.prediction_id
            || candidate.scenario_set.snapshot_id != candidate.snapshot_id)
    {
        bail!("candidate input does not match volatility journal lineage")
    }
    if let Some(candidate) = candidate {
        verify_candidate_market_lineage(
            candidate,
            &capture,
            observed_at,
            arguments.maximum_quote_age_seconds,
        )?;
    }
    let prices = resample_prices(
        &capture.underlying_prices,
        observed_at,
        arguments.return_interval_seconds,
    );
    let log_returns = prices
        .windows(2)
        .map(|pair| (pair[1] / pair[0]).ln())
        .filter(|value| value.is_finite())
        .collect::<Vec<_>>();
    if log_returns.len() < arguments.minimum_return_observations {
        bail!(
            "only {} return observations; {} required",
            log_returns.len(),
            arguments.minimum_return_observations
        );
    }
    let mut by_expiry = BTreeMap::<NaiveDate, Vec<SurfaceQuote>>::new();
    for (symbol, contract) in &capture.selected {
        let Some(quote) = capture.latest_quotes.get(symbol) else {
            continue;
        };
        let age = observed_at.signed_duration_since(quote.at).num_seconds();
        if !(0..=arguments.maximum_quote_age_seconds).contains(&age) {
            continue;
        }
        by_expiry
            .entry(contract.expiry)
            .or_default()
            .push(SurfaceQuote {
                contract_id: contract.contract_id.clone(),
                strike: contract.strike,
                bid: quote.bid,
                ask: quote.ask,
                right: contract.right,
            });
    }
    let fresh_contract_quotes = by_expiry.values().map(Vec::len).sum();
    let expiries = by_expiry
        .into_iter()
        .filter_map(|(expiry, mut quotes)| {
            quotes.sort_by(|left, right| {
                left.strike
                    .total_cmp(&right.strike)
                    .then_with(|| format!("{:?}", left.right).cmp(&format!("{:?}", right.right)))
            });
            build_expiry_request(arguments, observed_at, expiry, quotes).transpose()
        })
        .collect::<Result<Vec<_>>>()?;
    if expiries.is_empty() {
        bail!("no expiry has enough fresh paired quotes for a parity forward")
    }
    let expiry_count = expiries.len();
    let atm_symbol = capture
        .selected
        .iter()
        .filter(|(_, contract)| {
            capture
                .volatility_history
                .contains_key(contract.contract_id.as_str())
        })
        .max_by(|(_, left), (_, right)| {
            let spot = *prices.last().unwrap_or(&f64::NAN);
            let left_count = capture
                .volatility_history
                .get(left.contract_id.as_str())
                .map_or(0, Vec::len);
            let right_count = capture
                .volatility_history
                .get(right.contract_id.as_str())
                .map_or(0, Vec::len);
            left_count.cmp(&right_count).then_with(|| {
                (right.strike - spot)
                    .abs()
                    .total_cmp(&(left.strike - spot).abs())
            })
        })
        .map(|(symbol, _)| symbol)
        .context("no selected contract has volatility history")?;
    let volatility_history = capture
        .volatility_history
        .get(atm_symbol)
        .into_iter()
        .flatten()
        .filter(|(at, _)| *at <= observed_at)
        .map(|(_, value)| *value)
        .collect::<Vec<_>>();
    if volatility_history.len() < arguments.minimum_vov_observations {
        bail!(
            "only {} fixed-contract volatility observations; {} required",
            volatility_history.len(),
            arguments.minimum_vov_observations
        );
    }
    let journal_hash = sha256_file(&arguments.canonical_journal)?;
    let session_key = capture
        .session_key
        .context("journal contains no session identity")?;
    let forecast = match (candidate, projection) {
        (Some(value), None) => Some(forecast_from_candidate(
            value,
            arguments.directional_threshold,
        )?),
        (None, Some(value)) => Some(forecast_from_projection(
            value,
            underlying,
            observed_at,
            arguments.directional_threshold,
        )?),
        (None, None) => None,
        (Some(_), Some(_)) => bail!("candidate and projection forecasts are mutually exclusive"),
    };
    let management = arguments
        .management_context
        .as_deref()
        .map(read_json::<Value>)
        .transpose()?;
    Ok(ResearchInput {
        schema_version: 1,
        session_key,
        source_snapshot_key: format!("journal/{journal_hash}/{underlying}/{observed_at}"),
        source_snapshot_id: candidate
            .map(|value| value.snapshot_id)
            .or_else(|| projection.map(|value| value.snapshot_id)),
        underlying_symbol: underlying.to_owned(),
        observed_at,
        data_tier: DataTier::Retail,
        expiries,
        log_returns: log_returns.clone(),
        periods_per_year: 252.0 * 23_400.0 / arguments.return_interval_seconds as f64,
        rv_decay: arguments.rv_decay,
        horizon_seconds: candidate.map_or_else(
            || {
                projection.map_or(arguments.horizon_seconds, |value| {
                    value.forecast_acceptance.as_ref().map_or_else(
                        || value.horizon_minutes.saturating_mul(60),
                        |acceptance| acceptance.horizon_seconds,
                    )
                })
            },
            |value| value.scenario_set.horizon_seconds,
        ),
        volatility_history: volatility_history.clone(),
        jump_score: jump_score(&log_returns),
        hedge_cost_variance: arguments.hedge_cost_variance,
        structure: None,
        forecast,
        hedge: None,
        management,
        attribution: None,
        input_diagnostics: InputDiagnostics {
            authority: AUTHORITY,
            selected_contracts: capture.selected.len(),
            fresh_contract_quotes,
            expiry_count,
            return_observations: log_returns.len(),
            vov_observations: volatility_history.len(),
            maximum_quote_age_seconds: arguments.maximum_quote_age_seconds,
            forward_estimator: "PUT_CALL_PARITY_MEDIAN_V1",
        },
    })
}

#[allow(clippy::cast_precision_loss)]
fn verify_candidate_market_lineage(
    candidate: &CandidateRunInput,
    capture: &Capture,
    observed_at: DateTime<Utc>,
    maximum_quote_age_seconds: i64,
) -> Result<()> {
    if candidate.quotes.is_empty() {
        bail!("candidate input has no option quotes")
    }
    for candidate_quote in &candidate.quotes {
        let selected = capture
            .selected
            .get(&candidate_quote.symbol)
            .context("candidate contract is absent from the causal surface roster")?;
        let market_quote = capture
            .latest_quotes
            .get(&candidate_quote.symbol)
            .context("candidate contract has no causal market quote")?;
        let age = observed_at
            .signed_duration_since(market_quote.at)
            .num_seconds();
        let expected_right = match candidate_quote.right {
            tasty6_options::OptionRight::Call => OptionRight::Call,
            tasty6_options::OptionRight::Put => OptionRight::Put,
        };
        let candidate_strike = candidate_quote.strike_micros as f64 / 1_000_000.0;
        let candidate_bid = candidate_quote.bid_micros as f64 / 1_000_000.0;
        let candidate_ask = candidate_quote.ask_micros as f64 / 1_000_000.0;
        if selected.right != expected_right
            || (selected.strike - candidate_strike).abs() > 0.5e-6
            || selected.expiry.to_string() != candidate_quote.expiration
            || !(0..=maximum_quote_age_seconds).contains(&age)
            || (market_quote.bid - candidate_bid).abs() > 0.5e-6
            || (market_quote.ask - candidate_ask).abs() > 0.5e-6
        {
            bail!("candidate quote lineage does not match the causal journal surface")
        }
    }
    Ok(())
}

#[allow(clippy::cast_precision_loss)]
fn forecast_from_candidate(
    candidate: &CandidateRunInput,
    directional_threshold: f64,
) -> Result<ForecastRequest> {
    let source_micros = candidate
        .generation_config
        .underlying_price_micros
        .context("candidate input lacks its causal underlying price")?;
    if source_micros <= 0 || candidate.scenario_set.paths.is_empty() {
        bail!("candidate scenario set cannot produce a forecast view")
    }
    let source = source_micros as f64;
    let mut probability_sum = 0.0;
    let mut probability_up = 0.0;
    let mut expected_absolute_move_fraction = 0.0;
    for path in &candidate.scenario_set.paths {
        let final_price = path
            .steps
            .last()
            .context("candidate scenario path has no steps")?
            .underlying_price_micros;
        if !path.probability.is_finite() || path.probability < 0.0 || final_price <= 0 {
            bail!("candidate scenario path is invalid")
        }
        probability_sum += path.probability;
        if final_price > source_micros {
            probability_up += path.probability;
        }
        expected_absolute_move_fraction +=
            path.probability * ((final_price as f64 - source) / source).abs();
    }
    if !probability_sum.is_finite() || (probability_sum - 1.0_f64).abs() > 1.0e-6 {
        bail!("candidate scenario probabilities do not sum to one")
    }
    Ok(ForecastRequest {
        prediction_key: format!("candidate/{}", candidate.prediction_id),
        prediction_id: candidate.prediction_id,
        probability_up,
        expected_absolute_move_fraction,
        accepted: candidate.authority == CandidateInputAuthority::Fresh,
        directional_threshold,
    })
}

fn forecast_from_projection(
    projection: &ProjectionForecastInput,
    underlying: &str,
    observed_at: DateTime<Utc>,
    directional_threshold: f64,
) -> Result<ForecastRequest> {
    let skew_seconds = (observed_at - projection.decision_timestamp)
        .num_seconds()
        .unsigned_abs();
    if !projection.symbol.eq_ignore_ascii_case(underlying)
        || skew_seconds > 120
        || !projection.underlying_price.is_finite()
        || projection.underlying_price <= 0.0
        || !projection.model_up_probability.is_finite()
        || !(0.0..=1.0).contains(&projection.model_up_probability)
        || projection.horizon_minutes == 0
    {
        bail!("forecast projection does not match the causal surface frame")
    }
    let terminal = projection
        .forecast
        .last()
        .context("forecast projection has no path")?;
    if !terminal.price.is_finite()
        || !terminal.p10.is_finite()
        || !terminal.p90.is_finite()
        || terminal.price <= 0.0
        || terminal.p10 <= 0.0
        || terminal.p90 < terminal.p10
    {
        bail!("forecast projection path is invalid")
    }
    let median_move =
        ((terminal.price - projection.underlying_price) / projection.underlying_price).abs();
    let interval_move = (terminal.p90 - terminal.p10) / (2.0 * projection.underlying_price);
    let expected_absolute_move_fraction = median_move.max(interval_move);
    let accepted = projection
        .forecast_acceptance
        .as_ref()
        .is_some_and(|value| value.disposition == "ACCEPTED");
    Ok(ForecastRequest {
        prediction_key: format!("projection/{}", projection.prediction_id),
        prediction_id: projection.prediction_id,
        probability_up: projection.model_up_probability,
        expected_absolute_move_fraction,
        accepted,
        directional_threshold,
    })
}

#[allow(clippy::cast_precision_loss)]
fn build_expiry_request(
    arguments: &Arguments,
    observed_at: DateTime<Utc>,
    expiry: NaiveDate,
    quotes: Vec<SurfaceQuote>,
) -> Result<Option<ExpiryRequest>> {
    let settlement = Utc
        .with_ymd_and_hms(
            expiry.year(),
            expiry.month(),
            expiry.day(),
            arguments.settlement_hour_utc,
            0,
            0,
        )
        .single()
        .context("expiry settlement timestamp is invalid")?;
    let seconds = settlement.signed_duration_since(observed_at).num_seconds();
    if seconds <= 0 {
        return Ok(None);
    }
    let time_years = seconds as f64 / (365.0 * 86_400.0);
    let discount_factor = (-arguments.annual_rate * time_years).exp();
    let parity = quotes
        .iter()
        .map(|quote| ParityQuote {
            contract_id: quote.contract_id.clone(),
            strike: quote.strike,
            bid: quote.bid,
            ask: quote.ask,
            right: quote.right,
        })
        .collect::<Vec<_>>();
    let Ok(forward) =
        estimate_forward_from_parity(&parity, discount_factor, ForwardEstimationPolicy::default())
    else {
        return Ok(None);
    };
    Ok(Some(ExpiryRequest {
        expiry: expiry.to_string(),
        forward: forward.forward,
        discount_factor,
        time_years,
        quotes,
    }))
}

fn resample_prices(
    observations: &[(DateTime<Utc>, f64)],
    cutoff: DateTime<Utc>,
    interval_seconds: i64,
) -> Vec<f64> {
    let mut buckets = BTreeMap::new();
    for (at, price) in observations {
        if *at <= cutoff && price.is_finite() && *price > 0.0 {
            let bucket = at.timestamp() / interval_seconds;
            let replace = buckets
                .get(&bucket)
                .is_none_or(|(previous_at, _)| at >= previous_at);
            if replace {
                buckets.insert(bucket, (*at, *price));
            }
        }
    }
    buckets.into_values().map(|(_, price)| price).collect()
}

#[allow(clippy::cast_precision_loss)]
fn jump_score(returns: &[f64]) -> f64 {
    // A maximum standardized return grows mechanically with the number of observations. Using
    // the entire session therefore made one old print latch `jump_score` at 1.0 for the rest of
    // the day. Score only the latest five-minute window (60 five-second returns by default) and
    // measure excess beyond four sigma. The permission threshold of 0.5 now represents a current
    // six-sigma move instead of an ordinary historical maximum in a long sample.
    const RECENT_RETURN_WINDOW: usize = 60;
    const BASELINE_SIGMA: f64 = 4.0;
    const FULL_SCALE_EXCESS_SIGMA: f64 = 4.0;
    let recent = &returns[returns.len().saturating_sub(RECENT_RETURN_WINDOW)..];
    if recent.len() < 8 {
        return 0.0;
    }
    let mean = recent.iter().sum::<f64>() / recent.len() as f64;
    let variance = recent
        .iter()
        .map(|value| (value - mean).powi(2))
        .sum::<f64>()
        / recent.len() as f64;
    let sigma = variance.sqrt();
    if sigma <= f64::EPSILON {
        0.0
    } else {
        let maximum_sigma = recent
            .iter()
            .map(|value| (value - mean).abs())
            .fold(0.0, f64::max)
            / sigma;
        ((maximum_sigma - BASELINE_SIGMA) / FULL_SCALE_EXCESS_SIGMA).clamp(0.0, 1.0)
    }
}

fn quote_mid(fields: &Value) -> Option<f64> {
    let bid = number(fields, "bidPrice")?;
    let ask = number(fields, "askPrice")?;
    (bid >= 0.0 && ask >= bid).then_some(f64::midpoint(bid, ask))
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

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let temporary = path.with_extension("tmp");
    fs::write(&temporary, bytes)?;
    fs::rename(temporary, path)?;
    Ok(())
}

fn read_json<T: for<'de> serde::Deserialize<'de>>(path: &Path) -> Result<T> {
    serde_json::from_slice(
        &fs::read(path).with_context(|| format!("cannot read {}", path.display()))?,
    )
    .with_context(|| format!("{} is invalid", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    #[test]
    fn resampling_is_causal_and_uses_last_price_per_bucket() {
        let now = Utc.with_ymd_and_hms(2026, 9, 29, 18, 0, 0).unwrap();
        let values = vec![
            (now + Duration::seconds(20), 101.0),
            (now, 100.0),
            (now + Duration::seconds(65), 102.0),
            (now + Duration::seconds(125), 103.0),
        ];
        assert_eq!(
            resample_prices(&values, now + Duration::seconds(70), 60),
            vec![101.0, 102.0]
        );
    }

    #[test]
    fn jump_score_is_bounded() {
        let mut returns = (0..59)
            .map(|index| if index % 2 == 0 { 0.001 } else { -0.001 })
            .collect::<Vec<_>>();
        returns.push(0.05);
        let score = jump_score(&returns);
        assert!((0.0..=1.0).contains(&score));
        assert!(score > 0.5);
    }

    #[test]
    fn old_jump_does_not_poison_the_current_window() {
        let mut returns = vec![0.05];
        returns.extend((0..120).map(|index| if index % 2 == 0 { 0.001 } else { -0.001 }));
        assert!(jump_score(&returns).abs() < f64::EPSILON);
    }

    #[test]
    fn read_only_projection_supplies_shadow_forecast_without_candidate_authority() {
        let observed_at = Utc::now();
        let projection = ProjectionForecastInput {
            symbol: "SPY".to_owned(),
            prediction_id: tasty6_core::PredictionId::derived("projection-forecast"),
            snapshot_id: tasty6_core::SnapshotId::derived("projection-snapshot"),
            decision_timestamp: observed_at - Duration::seconds(10),
            underlying_price: 100.0,
            model_up_probability: 0.65,
            horizon_minutes: 5,
            forecast_acceptance: Some(ProjectionForecastAcceptance {
                disposition: "ACCEPTED".to_owned(),
                horizon_seconds: 300,
            }),
            forecast: vec![ProjectionForecastPoint {
                price: 101.0,
                p10: 98.0,
                p90: 102.0,
            }],
        };

        let forecast = forecast_from_projection(&projection, "SPY", observed_at, 0.60).unwrap();
        assert!(forecast.accepted);
        assert!((forecast.probability_up - 0.65).abs() < f64::EPSILON);
        assert!((forecast.expected_absolute_move_fraction - 0.02).abs() < f64::EPSILON);
        assert!(forecast_from_projection(&projection, "QQQ", observed_at, 0.60).is_err());
    }
}
