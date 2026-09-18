use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use clap::{Parser, ValueEnum};
use journal::{JournalReader, JournalRecord, JournalWriter, SegmentManifest};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};
use tasty6_core::{
    CURRENT_SCHEMA_VERSION, ConfigHash, DerivedOrigin, EventEnvelope, EventId, Origin, SessionId,
    canonical_json,
};
use tasty6_simulation::{
    ReconstructedExecution, SimExchange, SimExecutionEvent, SimFillPolicy, SimMarketQuote,
    SimOrderRequest, reconstruct_execution,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq, ValueEnum)]
enum SourceMode {
    Real,
    Replay,
}

#[derive(Debug, Parser)]
#[command(name = "tasty6-sim-exchange")]
#[command(about = "Simulated execution against the authoritative Tasty 6 market-data spine")]
struct Arguments {
    #[arg(long)]
    market_journal: PathBuf,
    #[arg(long)]
    input: PathBuf,
    #[arg(long)]
    output_dir: PathBuf,
    #[arg(long, value_enum, default_value_t = SourceMode::Replay)]
    source_mode: SourceMode,
    /// Continue tailing a live recorder journal for this many wall-clock seconds.
    #[arg(long, default_value_t = 0)]
    follow_seconds: u64,
    #[arg(long, default_value_t = 50)]
    poll_interval_ms: u64,
    /// In follow mode, stop only after the recorder's final persisted integrity summary.
    #[arg(long)]
    until_integrity_summary: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct SimRunInput {
    policy: SimFillPolicy,
    orders: Vec<SimOrderRequest>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct SimRunReport {
    schema_version: u16,
    source_mode: String,
    source_market_journal_sha256: String,
    input_sha256: String,
    config_hash: String,
    code_version: String,
    session_id: SessionId,
    market_event_count: u64,
    authoritative_quote_count: u64,
    provider_timestamp_quote_count: u64,
    observed_live_update_quote_count: u64,
    ignored_quote_count: u64,
    ignored_quote_reason_counts: BTreeMap<String, u64>,
    quote_symbol_counts: BTreeMap<String, u64>,
    execution_event_count: u64,
    fill_count: u64,
    reconstructions: Vec<ReconstructedExecution>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum AcceptedQuoteBasis {
    ProviderTimestamp,
    ObservedLiveUpdateReceiveTime,
    Replay,
}

struct AcceptedMarketQuote {
    quote: SimMarketQuote,
    basis: AcceptedQuoteBasis,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct QuoteFingerprint {
    bid_micros: i64,
    ask_micros: i64,
    bid_size: u32,
    ask_size: u32,
}

#[derive(Default)]
struct RealQuoteAuthorityTracker {
    last_seen: BTreeMap<String, (DateTime<Utc>, QuoteFingerprint)>,
}

impl RealQuoteAuthorityTracker {
    fn observed_live_update(
        &mut self,
        symbol: &str,
        received_at: DateTime<Utc>,
        fingerprint: QuoteFingerprint,
    ) -> bool {
        let qualified = self
            .last_seen
            .get(symbol)
            .is_some_and(|(prior_at, prior)| *prior_at < received_at && *prior != fingerprint);
        self.last_seen
            .insert(symbol.to_owned(), (received_at, fingerprint));
        qualified
    }
}

fn main() -> Result<()> {
    let arguments = Arguments::parse();
    validate_arguments(&arguments)?;
    run(&arguments)
}

#[allow(clippy::too_many_lines)]
fn run(arguments: &Arguments) -> Result<()> {
    if arguments.output_dir.exists() {
        bail!("refusing to overwrite simulated-exchange output directory")
    }
    let input_file = fs::File::open(&arguments.input)
        .with_context(|| format!("read simulation input {}", arguments.input.display()))?;
    let mut input: SimRunInput = serde_json::from_reader(BufReader::new(input_file))
        .with_context(|| format!("decode simulation input {}", arguments.input.display()))?;
    input
        .orders
        .sort_by_key(|order| (order.created_at, order.order_id));
    let config_hash = ConfigHash(format!(
        "{:x}",
        Sha256::digest(canonical_json(&input.policy)?)
    ));
    let code_version = executable_code_version()?;
    fs::create_dir_all(&arguments.output_dir)?;
    let journal_path = arguments.output_dir.join("execution.t6j");
    let mut output = JournalWriter::open_append_only(&journal_path)?;
    let mut reader = JournalReader::open_streaming(&arguments.market_journal)?;
    let mut exchange = SimExchange::new(input.policy.clone())?;
    let mut by_order = BTreeMap::<String, Vec<SimExecutionEvent>>::new();
    let mut pending_orders = input.orders.into_iter().peekable();
    let mut producer_sequence = 0_u64;
    let mut market_event_count = 0_u64;
    let mut authoritative_quote_count = 0_u64;
    let mut provider_timestamp_quote_count = 0_u64;
    let mut observed_live_update_quote_count = 0_u64;
    let mut ignored_quote_count = 0_u64;
    let mut ignored_quote_reason_counts = BTreeMap::<String, u64>::new();
    let mut quote_symbol_counts = BTreeMap::<String, u64>::new();
    let mut execution_event_count = 0_u64;
    let mut fill_count = 0_u64;
    let mut last_market_at = None;
    let mut source_session_id = None;
    let mut feed_healthy = false;
    let mut quote_authority_tracker = RealQuoteAuthorityTracker::default();
    let mut recorder_integrity_summary_seen = false;
    let deadline = (arguments.follow_seconds > 0)
        .then(|| Instant::now() + Duration::from_secs(arguments.follow_seconds));

    loop {
        let Some(record) = reader.read_next_available()? else {
            if deadline.is_some_and(|value| Instant::now() < value) {
                thread::sleep(Duration::from_millis(arguments.poll_interval_ms));
                continue;
            }
            break;
        };
        let event = record.to_event()?;
        let recorder_complete = event.event_type == "MARKET_INTEGRITY_SUMMARY";
        recorder_integrity_summary_seen |= recorder_complete;
        match source_session_id {
            None => source_session_id = Some(event.session_id),
            Some(session_id) if session_id != event.session_id => {
                bail!("market journal contains more than one session identity")
            }
            Some(_) => {}
        }
        if let Some(previous) = last_market_at
            && event.decision_timestamp < previous
        {
            bail!("authoritative market journal moved backward in decision time")
        }
        while pending_orders
            .peek()
            .is_some_and(|order| order.created_at <= event.decision_timestamp)
        {
            let order = pending_orders.next().expect("peeked order exists");
            let emitted = exchange.submit(order)?;
            persist_events(
                &mut output,
                &mut by_order,
                emitted,
                &event,
                &config_hash,
                &code_version,
                &mut producer_sequence,
                &mut execution_event_count,
                &mut fill_count,
            )?;
        }
        market_event_count = market_event_count.saturating_add(1);
        last_market_at = Some(event.decision_timestamp);
        if event.event_type == "MARKET_STREAM_HEALTH" {
            match event.payload.get("state").and_then(Value::as_str) {
                Some("CONNECTED" | "AUTHORIZED" | "SUBSCRIBED" | "RECONNECTED") => {
                    feed_healthy = true;
                }
                Some("CONNECTING" | "RECONNECTING" | "DISCONNECTED" | "STALE") => {
                    feed_healthy = false;
                }
                Some(_) | None => {}
            }
        }
        let emitted = if event.event_type == "MARKET_QUOTE" && feed_healthy {
            if let Some(accepted) =
                market_quote(&event, arguments.source_mode, &mut quote_authority_tracker)?
            {
                if accepted.quote.ask_micros < accepted.quote.bid_micros {
                    ignored_quote_count = ignored_quote_count.saturating_add(1);
                    increment_reason(&mut ignored_quote_reason_counts, "CROSSED_QUOTE");
                    exchange.advance_time(event.decision_timestamp)?
                } else {
                    authoritative_quote_count = authoritative_quote_count.saturating_add(1);
                    match accepted.basis {
                        AcceptedQuoteBasis::ProviderTimestamp => {
                            provider_timestamp_quote_count =
                                provider_timestamp_quote_count.saturating_add(1);
                        }
                        AcceptedQuoteBasis::ObservedLiveUpdateReceiveTime => {
                            observed_live_update_quote_count =
                                observed_live_update_quote_count.saturating_add(1);
                        }
                        AcceptedQuoteBasis::Replay => {}
                    }
                    quote_symbol_counts
                        .entry(accepted.quote.symbol.clone())
                        .and_modify(|count| *count = count.saturating_add(1))
                        .or_insert(1);
                    let quote = accepted.quote;
                    exchange.on_quote(quote.clone()).with_context(|| {
                    format!(
                        "invalid authoritative quote symbol={} bid={} ask={} source={} received={} basis={}",
                        quote.symbol,
                        quote.bid_micros,
                        quote.ask_micros,
                        quote.source_timestamp,
                        quote.received_at,
                        quote.timestamp_basis
                    )
                })?
                }
            } else {
                ignored_quote_count = ignored_quote_count.saturating_add(1);
                increment_reason(&mut ignored_quote_reason_counts, "UNUSABLE_QUOTE");
                exchange.advance_time(event.decision_timestamp)?
            }
        } else {
            if event.event_type == "MARKET_QUOTE" {
                ignored_quote_count = ignored_quote_count.saturating_add(1);
                increment_reason(&mut ignored_quote_reason_counts, "FEED_NOT_HEALTHY");
            }
            exchange.advance_time(event.decision_timestamp)?
        };
        persist_events(
            &mut output,
            &mut by_order,
            emitted,
            &event,
            &config_hash,
            &code_version,
            &mut producer_sequence,
            &mut execution_event_count,
            &mut fill_count,
        )?;
        if recorder_complete && arguments.until_integrity_summary {
            break;
        }
    }

    if arguments.until_integrity_summary && !recorder_integrity_summary_seen {
        bail!("live market journal did not publish its final integrity summary before timeout")
    }

    let source_session_id = source_session_id.context("market journal contains no events")?;
    for order in pending_orders {
        if last_market_at.is_some_and(|at| order.created_at < at) {
            bail!("pending order creation time precedes the consumed market clock")
        }
        let cause = synthetic_cause(
            source_session_id,
            order.created_at,
            &config_hash,
            &code_version,
        );
        let emitted = exchange.submit(order)?;
        persist_events(
            &mut output,
            &mut by_order,
            emitted,
            &cause,
            &config_hash,
            &code_version,
            &mut producer_sequence,
            &mut execution_event_count,
            &mut fill_count,
        )?;
    }
    drop(output);

    let reconstructions = by_order
        .values()
        .map(|events| reconstruct_execution(events))
        .collect::<Result<Vec<_>, _>>()?;
    verify_persisted_reconstruction(&journal_path, &reconstructions)?;
    let manifest = SegmentManifest::build(&journal_path, Utc::now())?;
    manifest.write(arguments.output_dir.join("execution.manifest.json"))?;
    let report = SimRunReport {
        schema_version: 1,
        source_mode: match arguments.source_mode {
            SourceMode::Real => "REAL_TASTYTRADE_READ_ONLY",
            SourceMode::Replay => "REPLAY_SAME_INTERFACE",
        }
        .to_owned(),
        source_market_journal_sha256: hash_file(&arguments.market_journal)?,
        input_sha256: hash_file(&arguments.input)?,
        config_hash: config_hash.0,
        code_version,
        session_id: source_session_id,
        market_event_count,
        authoritative_quote_count,
        provider_timestamp_quote_count,
        observed_live_update_quote_count,
        ignored_quote_count,
        ignored_quote_reason_counts,
        quote_symbol_counts,
        execution_event_count,
        fill_count,
        reconstructions,
    };
    atomic_write(
        &arguments.output_dir.join("sim-exchange-report.json"),
        &serde_json::to_vec_pretty(&report)?,
    )?;
    println!("SIM_EXCHANGE=PASS");
    println!("SOURCE_MODE={}", report.source_mode);
    println!("MARKET_EVENTS={market_event_count}");
    println!("AUTHORITATIVE_QUOTES={authoritative_quote_count}");
    println!("PROVIDER_TIMESTAMP_QUOTES={provider_timestamp_quote_count}");
    println!("OBSERVED_LIVE_UPDATE_QUOTES={observed_live_update_quote_count}");
    println!("IGNORED_QUOTES={ignored_quote_count}");
    println!(
        "IGNORED_QUOTE_REASONS={}",
        serde_json::to_string(&report.ignored_quote_reason_counts)?
    );
    println!("EXECUTION_EVENTS={execution_event_count}");
    println!("FILLS={fill_count}");
    println!("OUTPUT={}", arguments.output_dir.display());
    Ok(())
}

fn increment_reason(counts: &mut BTreeMap<String, u64>, reason: &str) {
    counts
        .entry(reason.to_owned())
        .and_modify(|count| *count = count.saturating_add(1))
        .or_insert(1);
}

#[allow(clippy::too_many_arguments)]
fn persist_events(
    output: &mut JournalWriter,
    by_order: &mut BTreeMap<String, Vec<SimExecutionEvent>>,
    events: Vec<SimExecutionEvent>,
    cause: &EventEnvelope,
    config_hash: &ConfigHash,
    code_version: &str,
    producer_sequence: &mut u64,
    event_count: &mut u64,
    fill_count: &mut u64,
) -> Result<()> {
    for execution in events {
        *producer_sequence = producer_sequence.saturating_add(1);
        *event_count = event_count.saturating_add(1);
        if execution.fill.is_some() {
            *fill_count = fill_count.saturating_add(1);
        }
        let envelope = EventEnvelope {
            event_id: execution.event_id,
            event_type: if execution.fill.is_some() {
                "SIMULATION_FILL".to_owned()
            } else {
                "SIMULATION_ORDER_STATE".to_owned()
            },
            schema_version: CURRENT_SCHEMA_VERSION,
            session_id: cause.session_id,
            causation_id: Some(cause.event_id),
            correlation_id: EventId::derived(&format!(
                "execution-attempt/{}",
                execution.execution_attempt_id
            )),
            origin: Origin::Derived(DerivedOrigin {
                producer_component: "tasty6-sim-exchange".to_owned(),
                producer_sequence: *producer_sequence,
            }),
            decision_timestamp: execution.occurred_at,
            config_hash: config_hash.clone(),
            code_version: code_version.to_owned(),
            payload: serde_json::to_value(&execution)?,
        };
        output.append(&JournalRecord::from_event(&envelope)?)?;
        by_order
            .entry(execution.order_id.to_string())
            .or_default()
            .push(execution);
    }
    Ok(())
}

fn market_quote(
    event: &EventEnvelope,
    mode: SourceMode,
    tracker: &mut RealQuoteAuthorityTracker,
) -> Result<Option<AcceptedMarketQuote>> {
    let Some(symbol) = event.payload.get("symbol").and_then(Value::as_str) else {
        return Ok(None);
    };
    let fields = event
        .payload
        .get("fields")
        .context("market quote has no fields")?;
    let timestamp_basis = event
        .payload
        .get("timestamp_basis")
        .and_then(Value::as_str)
        .unwrap_or("UNKNOWN");
    let origin_source_timestamp = match &event.origin {
        Origin::Market(origin) if origin.source_id == "tastytrade-dxlink" => {
            origin.source_timestamp
        }
        Origin::Market(_) if mode == SourceMode::Real => {
            bail!("REAL source mode rejected a non-DXLink market quote")
        }
        Origin::Derived(_) if mode == SourceMode::Real => {
            bail!("REAL source mode rejected replay-derived market provenance")
        }
        Origin::Market(origin) => origin.source_timestamp,
        Origin::Derived(_) => event.decision_timestamp,
    };
    let Some(bid_micros) = price_micros(fields.get("bidPrice")) else {
        return Ok(None);
    };
    let Some(ask_micros) = price_micros(fields.get("askPrice")) else {
        return Ok(None);
    };
    let bid_size = quote_size(fields.get("bidSize"));
    let ask_size = quote_size(fields.get("askSize"));
    let (source_timestamp, accepted_basis, effective_timestamp_basis) = match mode {
        SourceMode::Replay => (
            origin_source_timestamp,
            AcceptedQuoteBasis::Replay,
            timestamp_basis.to_owned(),
        ),
        SourceMode::Real if timestamp_basis.starts_with("PROVIDER_") => (
            origin_source_timestamp,
            AcceptedQuoteBasis::ProviderTimestamp,
            timestamp_basis.to_owned(),
        ),
        SourceMode::Real if timestamp_basis == "RECEIVE_TIME_NO_VALID_PROVIDER_TIMESTAMP" => {
            let fingerprint = QuoteFingerprint {
                bid_micros,
                ask_micros,
                bid_size,
                ask_size,
            };
            if !tracker.observed_live_update(symbol, event.decision_timestamp, fingerprint) {
                return Ok(None);
            }
            (
                event.decision_timestamp,
                AcceptedQuoteBasis::ObservedLiveUpdateReceiveTime,
                "OBSERVED_LIVE_DXLINK_UPDATE_RECEIVE_TIME".to_owned(),
            )
        }
        SourceMode::Real => return Ok(None),
    };
    Ok(Some(AcceptedMarketQuote {
        basis: accepted_basis,
        quote: SimMarketQuote {
            symbol: symbol.to_owned(),
            bid_micros,
            ask_micros,
            bid_size,
            ask_size,
            source_timestamp,
            received_at: event.decision_timestamp,
            authority: "AUTHORITATIVE".to_owned(),
            timestamp_basis: effective_timestamp_basis,
        },
    }))
}

#[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
fn price_micros(value: Option<&Value>) -> Option<i64> {
    let value = number(value?)?;
    let micros = (value * 1_000_000.0).round();
    (value > 0.0 && micros <= i64::MAX as f64).then_some(micros as i64)
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn quote_size(value: Option<&Value>) -> u32 {
    let Some(value) = value.and_then(number) else {
        return 0;
    };
    if value <= 0.0 {
        0
    } else {
        value.floor().min(f64::from(u32::MAX)) as u32
    }
}

fn number(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str().and_then(|text| text.parse().ok()))
        .filter(|number| number.is_finite())
}

fn synthetic_cause(
    session_id: SessionId,
    at: DateTime<Utc>,
    config_hash: &ConfigHash,
    code_version: &str,
) -> EventEnvelope {
    let event_id = EventId::derived(&format!("sim-exchange/no-market-cause/{session_id}/{at}"));
    EventEnvelope {
        event_id,
        event_type: "SIMULATION_CLOCK".to_owned(),
        schema_version: CURRENT_SCHEMA_VERSION,
        session_id,
        causation_id: None,
        correlation_id: event_id,
        origin: Origin::Derived(DerivedOrigin {
            producer_component: "tasty6-sim-exchange".to_owned(),
            producer_sequence: 0,
        }),
        decision_timestamp: at,
        config_hash: config_hash.clone(),
        code_version: code_version.to_owned(),
        payload: serde_json::json!({"clock":"ORDER_CREATED_AFTER_MARKET_EOF"}),
    }
}

fn verify_persisted_reconstruction(path: &Path, expected: &[ReconstructedExecution]) -> Result<()> {
    let mut grouped = BTreeMap::<String, Vec<SimExecutionEvent>>::new();
    let mut reader = JournalReader::open(path)?;
    while let Some(record) = reader.read_next()? {
        let envelope = record.to_event()?;
        let execution: SimExecutionEvent = serde_json::from_value(envelope.payload)?;
        grouped
            .entry(execution.order_id.to_string())
            .or_default()
            .push(execution);
    }
    let actual = grouped
        .values()
        .map(|events| reconstruct_execution(events))
        .collect::<Result<Vec<_>, _>>()?;
    if actual != expected {
        bail!("persisted simulated execution reconstruction diverged")
    }
    Ok(())
}

fn validate_arguments(arguments: &Arguments) -> Result<()> {
    if arguments.poll_interval_ms == 0 || arguments.poll_interval_ms > 5_000 {
        bail!("--poll-interval-ms must be between 1 and 5000")
    }
    if arguments.follow_seconds > 86_400 {
        bail!("--follow-seconds cannot exceed 86400")
    }
    if arguments.until_integrity_summary && arguments.follow_seconds == 0 {
        bail!("--until-integrity-summary requires a positive --follow-seconds safety timeout")
    }
    Ok(())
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

#[cfg(test)]
mod tests {
    use super::*;
    use journal::JournalWriter;
    use tasty6_core::{
        CandidateId, ExecutionAttemptId, MarketOrigin, MoverObservationId, PredictionId,
        SimulationOrderId, SnapshotId,
    };
    use tasty6_simulation::{SimLegAction, SimOrderLeg, SimPriceEffect};
    use tempfile::tempdir;

    fn at(milliseconds: i64) -> DateTime<Utc> {
        DateTime::from_timestamp_millis(1_800_000_000_000 + milliseconds).unwrap()
    }

    fn market_event(
        session_id: SessionId,
        sequence: u64,
        kind: &str,
        at: DateTime<Utc>,
        payload: Value,
    ) -> EventEnvelope {
        let event_id = EventId::derived(&format!("real-market/{sequence}"));
        EventEnvelope {
            event_id,
            event_type: kind.to_owned(),
            schema_version: CURRENT_SCHEMA_VERSION,
            session_id,
            causation_id: None,
            correlation_id: event_id,
            origin: Origin::Market(MarketOrigin {
                source_id: if kind == "MARKET_QUOTE" {
                    "tastytrade-dxlink".to_owned()
                } else {
                    "tasty6-recorder".to_owned()
                },
                channel_id: "3".to_owned(),
                source_sequence: None,
                source_timestamp: at,
                receive_timestamp: at,
            }),
            decision_timestamp: at,
            config_hash: ConfigHash("0".repeat(64)),
            code_version: "test".to_owned(),
            payload,
        }
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn real_source_path_persists_and_reconstructs_a_simulated_fill() {
        let directory = tempdir().unwrap();
        let market_path = directory.path().join("normalized.t6j");
        let input_path = directory.path().join("input.json");
        let output_dir = directory.path().join("output");
        let session_id = SessionId::derived("real-sim-test");
        let mut market = JournalWriter::open(&market_path).unwrap();
        let events = [
            market_event(
                session_id,
                1,
                "MARKET_STREAM_HEALTH",
                at(0),
                serde_json::json!({"state":"CONNECTED","reason":"test"}),
            ),
            market_event(
                session_id,
                2,
                "MARKET_STREAM_HEALTH",
                at(1),
                serde_json::json!({"state":"AUTHORIZED","reason":"dxlink-auth"}),
            ),
            market_event(
                session_id,
                3,
                "MARKET_STREAM_HEALTH",
                at(2),
                serde_json::json!({"state":"SUBSCRIBED","reason":"bounded-chain"}),
            ),
            market_event(
                session_id,
                4,
                "MARKET_QUOTE",
                at(30),
                serde_json::json!({
                    "symbol":"LONG",
                    "timestamp_basis":"RECEIVE_TIME_NO_VALID_PROVIDER_TIMESTAMP",
                    "fields":{"bidPrice":4.20,"askPrice":4.30,"bidSize":20,"askSize":20}
                }),
            ),
            market_event(
                session_id,
                5,
                "MARKET_QUOTE",
                at(31),
                serde_json::json!({
                    "symbol":"SHORT",
                    "timestamp_basis":"RECEIVE_TIME_NO_VALID_PROVIDER_TIMESTAMP",
                    "fields":{"bidPrice":1.80,"askPrice":1.90,"bidSize":20,"askSize":20}
                }),
            ),
            market_event(
                session_id,
                6,
                "MARKET_QUOTE",
                at(40),
                serde_json::json!({
                    "symbol":"LONG",
                    "timestamp_basis":"RECEIVE_TIME_NO_VALID_PROVIDER_TIMESTAMP",
                    "fields":{"bidPrice":4.21,"askPrice":4.31,"bidSize":19,"askSize":20}
                }),
            ),
            market_event(
                session_id,
                7,
                "MARKET_QUOTE",
                at(41),
                serde_json::json!({
                    "symbol":"SHORT",
                    "timestamp_basis":"RECEIVE_TIME_NO_VALID_PROVIDER_TIMESTAMP",
                    "fields":{"bidPrice":1.81,"askPrice":1.91,"bidSize":20,"askSize":19}
                }),
            ),
        ];
        for event in events {
            market
                .append(&JournalRecord::from_event(&event).unwrap())
                .unwrap();
        }
        drop(market);
        let input = SimRunInput {
            policy: SimFillPolicy {
                policy_version: "fill-v1".to_owned(),
                acknowledgement_latency_ms: 10,
                minimum_fill_latency_ms: 10,
                maximum_quote_age_ms: 1_000,
                slippage_micros_per_leg: 10_000,
                commission_micros_per_contract: 650_000,
                fixed_order_fee_micros: 100_000,
                liquidity_participation_bps: 2_500,
                maximum_units_per_quote: 2,
                maximum_order_quantity: 10,
            },
            orders: vec![SimOrderRequest {
                order_id: SimulationOrderId::derived("real-order"),
                execution_attempt_id: ExecutionAttemptId::derived("real-attempt"),
                candidate_id: CandidateId::derived("real-candidate"),
                prediction_id: PredictionId::derived("real-prediction"),
                mover_observation_id: MoverObservationId::derived("real-mover"),
                snapshot_id: SnapshotId::derived("real-snapshot"),
                created_at: at(1),
                quantity: 1,
                multiplier: 100,
                price_effect: SimPriceEffect::Debit,
                limit_price_micros: 2_600_000,
                time_in_force_ms: 1_000,
                legs: vec![
                    SimOrderLeg {
                        symbol: "LONG".to_owned(),
                        action: SimLegAction::Buy,
                        ratio: 1,
                    },
                    SimOrderLeg {
                        symbol: "SHORT".to_owned(),
                        action: SimLegAction::Sell,
                        ratio: 1,
                    },
                ],
                fill_policy_version: "fill-v1".to_owned(),
                cost_policy_version: "cost-v1".to_owned(),
            }],
        };
        fs::write(&input_path, serde_json::to_vec_pretty(&input).unwrap()).unwrap();
        run(&Arguments {
            market_journal: market_path,
            input: input_path,
            output_dir: output_dir.clone(),
            source_mode: SourceMode::Real,
            follow_seconds: 0,
            poll_interval_ms: 10,
            until_integrity_summary: false,
        })
        .unwrap();
        let report: SimRunReport =
            serde_json::from_slice(&fs::read(output_dir.join("sim-exchange-report.json")).unwrap())
                .unwrap();
        assert_eq!(report.authoritative_quote_count, 2);
        assert_eq!(report.provider_timestamp_quote_count, 0);
        assert_eq!(report.observed_live_update_quote_count, 2);
        assert_eq!(report.ignored_quote_count, 2);
        assert_eq!(report.fill_count, 1);
        assert_eq!(report.reconstructions[0].filled_quantity, 1);
        assert_eq!(report.reconstructions[0].fill_event_ids.len(), 1);
        assert!(report.reconstructions[0].signed_cash_flow_micros < 0);
        let persisted = JournalReader::open(output_dir.join("execution.t6j"))
            .unwrap()
            .read_all()
            .unwrap();
        let fill = persisted
            .iter()
            .map(|record| record.to_event().unwrap())
            .find(|event| event.event_type == "SIMULATION_FILL")
            .unwrap();
        let execution: SimExecutionEvent = serde_json::from_value(fill.payload).unwrap();
        assert!(execution.fill.unwrap().legs.iter().all(|leg| {
            leg.quote_timestamp_basis == "OBSERVED_LIVE_DXLINK_UPDATE_RECEIVE_TIME"
        }));
    }
}
