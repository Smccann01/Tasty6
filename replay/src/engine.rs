use crate::{
    AppliedFaults, FaultError, FaultPlan, MarketSnapshot, RawMarketSource, RawReplayRecord,
    ReplaySourceError, SnapshotBuilder, SnapshotError, apply_faults, is_downstream_event,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;
use tasty6_core::{
    CURRENT_SCHEMA_VERSION, ConfigHash, EventEnvelope, EventId, MarketOrigin, OperatingMode,
    Origin, SessionId, SystemConfig, canonical_json, hash_config,
};
use tasty6_market::{
    ActiveEquityInfo, normalize_dxlink_payload, parse_active_equities, parse_chain,
    parse_equity_session, parse_equity_trading_info, parse_reference_price,
    select_bounded_chain_with_minimum_dte,
};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ReplaySpeed {
    One,
    Five,
    Ten,
    Fifty,
    #[default]
    Max,
    Step,
}

impl ReplaySpeed {
    #[must_use]
    pub const fn divisor(self) -> Option<u32> {
        match self {
            Self::One => Some(1),
            Self::Five => Some(5),
            Self::Ten => Some(10),
            Self::Fifty => Some(50),
            Self::Max | Self::Step => None,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct RawReplayOptions {
    pub source_sha256: String,
    pub symbol: String,
    pub max_contracts: usize,
    #[serde(default)]
    pub mover_symbols: Vec<String>,
    pub code_version: String,
    pub speed: ReplaySpeed,
    pub faults: FaultPlan,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ReplayHashes {
    pub normalized_events_sha256: String,
    pub snapshots_sha256: String,
    pub downstream_snapshots_sha256: String,
    pub data_health_transitions_sha256: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ReplayCounts {
    pub input_records: u64,
    pub delivered_records: u64,
    pub normalized_events: u64,
    pub snapshots: u64,
    pub downstream_snapshots: u64,
    pub data_health_transitions: u64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct GoldenReplayReport {
    pub schema_version: u16,
    pub replay_mode: String,
    pub source_sha256: String,
    pub session_id: SessionId,
    pub config_hash: ConfigHash,
    pub code_version: String,
    pub symbol: String,
    pub max_contracts: usize,
    #[serde(default)]
    pub mover_symbols: Vec<String>,
    pub speed: ReplaySpeed,
    pub requested_faults: FaultPlan,
    pub applied_faults: AppliedFaults,
    pub counts: ReplayCounts,
    pub hashes: ReplayHashes,
    pub timestamp_policy: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ReplayOutput {
    pub events: Vec<EventEnvelope>,
    pub snapshots: Vec<MarketSnapshot>,
    pub report: GoldenReplayReport,
}

/// Replays raw captures as fast as possible while preserving deterministic artifacts.
///
/// # Errors
///
/// Returns an error on corrupt input, invalid adapter data, or snapshot failure.
pub fn replay_raw(
    source: &impl RawMarketSource,
    options: &RawReplayOptions,
) -> Result<ReplayOutput, ReplayError> {
    replay_raw_with_delivery(source, options, |_, _| Ok(()))
}

/// Replays raw captures and invokes an operational pacing hook before each delivery.
/// The hook receives the deterministic delay and transport sequence; neither enters artifacts.
///
/// # Errors
///
/// Returns an error on source, pacing, adapter, or snapshot failure.
pub fn replay_raw_with_delivery<F>(
    source: &impl RawMarketSource,
    options: &RawReplayOptions,
    mut deliver: F,
) -> Result<ReplayOutput, ReplayError>
where
    F: FnMut(Duration, u64) -> Result<(), ReplayError>,
{
    validate_options(options)?;
    let input = source.records()?;
    let input_count = u64::try_from(input.len()).unwrap_or(u64::MAX);
    let (records, mut applied_faults) = apply_faults(input, &options.faults)?;
    let config = replay_config(options);
    let config_hash = hash_config(&config)?;
    let session_id = SessionId::derived(&format!(
        "raw-replay/{}/{}/{}",
        options.source_sha256, options.symbol, config_hash.0
    ));
    let mut adapter = RawAdapter::new(session_id, config_hash.clone(), options);
    let mut events = Vec::new();
    let mut previous_receive_time = None;

    for record in &records {
        let delay = operational_delay(previous_receive_time, record, options.speed);
        deliver(delay, record.capture.transport_sequence)?;
        previous_receive_time = Some(record.capture.received_at);

        if options.faults.disconnect == Some(record.capture.transport_sequence)
            && record.occurrence == 0
        {
            events.push(adapter.health_event(record, "DISCONNECTED", "injected-replay-fault"));
            applied_faults.disconnects = applied_faults.disconnects.saturating_add(1);
        }
        events.extend(adapter.normalize(record)?);
    }

    let mut snapshot_builder = SnapshotBuilder::default();
    let snapshots = events
        .iter()
        .map(|event| snapshot_builder.apply(event))
        .collect::<Result<Vec<_>, _>>()?;
    let health = events
        .iter()
        .filter(|event| event.event_type == "MARKET_STREAM_HEALTH")
        .collect::<Vec<_>>();
    let hashes = ReplayHashes {
        normalized_events_sha256: hash_items(&events)?,
        snapshots_sha256: hash_items(&snapshots)?,
        downstream_snapshots_sha256: hash_items(
            &events
                .iter()
                .zip(&snapshots)
                .filter(|(event, _)| is_downstream_event(&event.event_type))
                .map(|(_, snapshot)| snapshot.downstream_projection())
                .collect::<Vec<_>>(),
        )?,
        data_health_transitions_sha256: hash_items(&health)?,
    };
    let report = GoldenReplayReport {
        schema_version: 1,
        replay_mode: "RAW".to_owned(),
        source_sha256: options.source_sha256.clone(),
        session_id,
        config_hash,
        code_version: options.code_version.clone(),
        symbol: options.symbol.clone(),
        max_contracts: options.max_contracts,
        mover_symbols: options.mover_symbols.clone(),
        speed: options.speed,
        requested_faults: options.faults.clone(),
        applied_faults,
        counts: ReplayCounts {
            input_records: input_count,
            delivered_records: u64::try_from(records.len()).unwrap_or(u64::MAX),
            normalized_events: u64::try_from(events.len()).unwrap_or(u64::MAX),
            snapshots: u64::try_from(snapshots.len()).unwrap_or(u64::MAX),
            downstream_snapshots: u64::try_from(
                events
                    .iter()
                    .filter(|event| is_downstream_event(&event.event_type))
                    .count(),
            )
            .unwrap_or(u64::MAX),
            data_health_transitions: u64::try_from(health.len()).unwrap_or(u64::MAX),
        },
        hashes,
        timestamp_policy:
            "ORIGINAL_RECEIVE_TIMESTAMP; DELIVERY_TIME_EXCLUDED_FROM_ARTIFACTS_AND_HASHES"
                .to_owned(),
    };
    Ok(ReplayOutput {
        events,
        snapshots,
        report,
    })
}

/// Replays a verified raw-record iterator with bounded memory. Each event/snapshot pair is emitted
/// before the next pair is built, while hashes are accumulated incrementally.
///
/// Reordering is intentionally handled by the buffered fault-test path because an arbitrary swap
/// can require retaining an unbounded interval. Normal qualification replay uses this function.
///
/// # Errors
///
/// Returns an error on corrupt input, unsupported streaming faults, pacing, adapter, snapshot, or
/// output-sink failure.
#[allow(clippy::too_many_lines)]
pub fn replay_raw_streaming<I, F, E>(
    records: I,
    options: &RawReplayOptions,
    mut deliver: F,
    mut emit: E,
) -> Result<GoldenReplayReport, ReplayError>
where
    I: IntoIterator<Item = Result<RawReplayRecord, ReplaySourceError>>,
    F: FnMut(Duration, u64) -> Result<(), ReplayError>,
    E: FnMut(&EventEnvelope, &MarketSnapshot) -> Result<(), ReplayError>,
{
    validate_options(options)?;
    if options.faults.reorder_events.is_some() {
        return Err(ReplayError::StreamingReorderUnsupported);
    }
    let (_, mut applied_faults) = apply_faults(Vec::new(), &options.faults)?;
    let config_hash = hash_config(&replay_config(options))?;
    let session_id = SessionId::derived(&format!(
        "raw-replay/{}/{}/{}",
        options.source_sha256, options.symbol, config_hash.0
    ));
    let mut adapter = RawAdapter::new(session_id, config_hash.clone(), options);
    let mut snapshot_builder = SnapshotBuilder::default();
    let mut event_hash = CanonicalStreamHash::default();
    let mut snapshot_hash = CanonicalStreamHash::default();
    let mut downstream_snapshot_hash = CanonicalStreamHash::default();
    let mut health_hash = CanonicalStreamHash::default();
    let mut counts = ReplayCounts {
        input_records: 0,
        delivered_records: 0,
        normalized_events: 0,
        snapshots: 0,
        downstream_snapshots: 0,
        data_health_transitions: 0,
    };
    let mut previous_receive_time = None;

    for record in records {
        let record = record?;
        counts.input_records = counts.input_records.saturating_add(1);
        if options
            .faults
            .restart_at
            .is_some_and(|start| record.capture.transport_sequence < start)
        {
            applied_faults.restart_filtered_events =
                applied_faults.restart_filtered_events.saturating_add(1);
            continue;
        }
        if options.faults.drop_event == Some(record.capture.transport_sequence) {
            applied_faults.dropped_events = applied_faults.dropped_events.saturating_add(1);
            continue;
        }
        let mut record = record;
        if let Some(delay) = &options.faults.delay_event
            && delay.sequence == record.capture.transport_sequence
        {
            record.delivery_delay_milliseconds =
                u64::try_from(delay.milliseconds).map_err(|_| FaultError::NegativeDelay)?;
            applied_faults.delayed_events = applied_faults.delayed_events.saturating_add(1);
        }
        let duplicate = if options.faults.duplicate_event == Some(record.capture.transport_sequence)
        {
            let mut duplicate = record.clone();
            duplicate.occurrence = duplicate.occurrence.saturating_add(1);
            applied_faults.duplicate_events = applied_faults.duplicate_events.saturating_add(1);
            Some(duplicate)
        } else {
            None
        };
        for delivered in std::iter::once(record).chain(duplicate) {
            let delay = operational_delay(previous_receive_time, &delivered, options.speed);
            deliver(delay, delivered.capture.transport_sequence)?;
            previous_receive_time = Some(delivered.capture.received_at);
            counts.delivered_records = counts.delivered_records.saturating_add(1);

            if options.faults.disconnect == Some(delivered.capture.transport_sequence)
                && delivered.occurrence == 0
            {
                let event =
                    adapter.health_event(&delivered, "DISCONNECTED", "injected-replay-fault");
                process_stream_event(
                    &event,
                    &mut snapshot_builder,
                    &mut event_hash,
                    &mut snapshot_hash,
                    &mut downstream_snapshot_hash,
                    &mut health_hash,
                    &mut counts,
                    &mut emit,
                )?;
                applied_faults.disconnects = applied_faults.disconnects.saturating_add(1);
            }
            for event in adapter.normalize(&delivered)? {
                process_stream_event(
                    &event,
                    &mut snapshot_builder,
                    &mut event_hash,
                    &mut snapshot_hash,
                    &mut downstream_snapshot_hash,
                    &mut health_hash,
                    &mut counts,
                    &mut emit,
                )?;
            }
        }
    }

    Ok(GoldenReplayReport {
        schema_version: 1,
        replay_mode: "RAW".to_owned(),
        source_sha256: options.source_sha256.clone(),
        session_id,
        config_hash,
        code_version: options.code_version.clone(),
        symbol: options.symbol.clone(),
        max_contracts: options.max_contracts,
        mover_symbols: options.mover_symbols.clone(),
        speed: options.speed,
        requested_faults: options.faults.clone(),
        applied_faults,
        counts,
        hashes: ReplayHashes {
            normalized_events_sha256: event_hash.finish(),
            snapshots_sha256: snapshot_hash.finish(),
            downstream_snapshots_sha256: downstream_snapshot_hash.finish(),
            data_health_transitions_sha256: health_hash.finish(),
        },
        timestamp_policy:
            "ORIGINAL_RECEIVE_TIMESTAMP; DELIVERY_TIME_EXCLUDED_FROM_ARTIFACTS_AND_HASHES"
                .to_owned(),
    })
}

#[allow(clippy::too_many_arguments)]
fn process_stream_event<E>(
    event: &EventEnvelope,
    snapshot_builder: &mut SnapshotBuilder,
    event_hash: &mut CanonicalStreamHash,
    snapshot_hash: &mut CanonicalStreamHash,
    downstream_snapshot_hash: &mut CanonicalStreamHash,
    health_hash: &mut CanonicalStreamHash,
    counts: &mut ReplayCounts,
    emit: &mut E,
) -> Result<(), ReplayError>
where
    E: FnMut(&EventEnvelope, &MarketSnapshot) -> Result<(), ReplayError>,
{
    let snapshot = snapshot_builder.apply(event)?;
    event_hash.update(event)?;
    snapshot_hash.update(&snapshot)?;
    counts.normalized_events = counts.normalized_events.saturating_add(1);
    counts.snapshots = counts.snapshots.saturating_add(1);
    if is_downstream_event(&event.event_type) {
        downstream_snapshot_hash.update(&snapshot.downstream_projection())?;
        counts.downstream_snapshots = counts.downstream_snapshots.saturating_add(1);
    }
    if event.event_type == "MARKET_STREAM_HEALTH" {
        health_hash.update(event)?;
        counts.data_health_transitions = counts.data_health_transitions.saturating_add(1);
    }
    emit(event, &snapshot)
}

#[derive(Default)]
struct CanonicalStreamHash(Sha256);

impl CanonicalStreamHash {
    fn update<T: Serialize>(&mut self, item: &T) -> Result<(), serde_json::Error> {
        let bytes = canonical_json(item)?;
        self.0
            .update(u64::try_from(bytes.len()).unwrap_or(u64::MAX).to_le_bytes());
        self.0.update(bytes);
        Ok(())
    }

    fn finish(self) -> String {
        hex::encode(self.0.finalize())
    }
}

#[must_use]
pub fn operational_delay(
    previous_receive_time: Option<DateTime<Utc>>,
    record: &RawReplayRecord,
    speed: ReplaySpeed,
) -> Duration {
    let base = previous_receive_time
        .and_then(|previous| (record.capture.received_at - previous).to_std().ok())
        .unwrap_or_default();
    let scaled = speed
        .divisor()
        .map_or(Duration::ZERO, |divisor| base / divisor);
    scaled.saturating_add(Duration::from_millis(record.delivery_delay_milliseconds))
}

fn validate_options(options: &RawReplayOptions) -> Result<(), ReplayError> {
    if options.source_sha256.len() != 64
        || !options
            .source_sha256
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit())
    {
        return Err(ReplayError::InvalidSourceDigest);
    }
    if options.symbol.trim().is_empty()
        || options.max_contracts == 0
        || options.mover_symbols.is_empty()
        || options.mover_symbols.len() > 100
        || options
            .mover_symbols
            .iter()
            .any(|symbol| symbol.trim().is_empty())
    {
        return Err(ReplayError::InvalidOptions);
    }
    if options.code_version.trim().is_empty() {
        return Err(ReplayError::InvalidCodeVersion);
    }
    Ok(())
}

fn replay_config(options: &RawReplayOptions) -> SystemConfig {
    let mut config = SystemConfig::baseline(OperatingMode::Replay);
    config
        .settings
        .insert("replay_mode".to_owned(), json!("RAW"));
    config
        .settings
        .insert("source_sha256".to_owned(), json!(options.source_sha256));
    config
        .settings
        .insert("symbol".to_owned(), json!(options.symbol));
    config
        .settings
        .insert("max_contracts".to_owned(), json!(options.max_contracts));
    config
        .settings
        .insert("mover_symbols".to_owned(), json!(options.mover_symbols));
    config
        .settings
        .insert("faults".to_owned(), json!(options.faults));
    config
}

struct RawAdapter<'a> {
    session_id: SessionId,
    config_hash: ConfigHash,
    options: &'a RawReplayOptions,
    producer_sequence: u64,
    reference_price: Option<f64>,
    regular_session_open: bool,
    primary_trading: Option<tasty6_market::EquityTradingInfo>,
    active_equities: BTreeMap<String, ActiveEquityInfo>,
    active_equity_pages: usize,
}

impl<'a> RawAdapter<'a> {
    fn new(session_id: SessionId, config_hash: ConfigHash, options: &'a RawReplayOptions) -> Self {
        Self {
            session_id,
            config_hash,
            options,
            producer_sequence: 0,
            reference_price: None,
            regular_session_open: false,
            primary_trading: None,
            active_equities: BTreeMap::new(),
            active_equity_pages: 0,
        }
    }

    fn normalize(&mut self, raw: &RawReplayRecord) -> Result<Vec<EventEnvelope>, ReplayError> {
        if raw.capture.source.contains("dxlink") {
            self.normalize_dxlink(raw)
        } else if raw.capture.source.ends_with("equity-session") {
            let session = parse_equity_session(&raw.capture.bytes)?;
            self.regular_session_open = session.state.eq_ignore_ascii_case("open");
            let payload: Value = serde_json::from_slice(&raw.capture.bytes)?;
            Ok(vec![self.market_event(
                raw,
                0,
                "EQUITY_SESSION_STATE",
                payload,
                Some(format!("session-state:{}", session.state)),
            )])
        } else if raw.capture.source.ends_with("equity-instrument") {
            let trading = parse_equity_trading_info(&raw.capture.bytes)?;
            self.primary_trading = Some(trading.clone());
            let payload: Value = serde_json::from_slice(&raw.capture.bytes)?;
            Ok(vec![self.market_event(
                raw,
                0,
                "UNDERLYING_TRADING_METADATA",
                payload,
                Some(format!(
                    "overnight-permitted:{}",
                    trading.overnight_trading_permitted
                )),
            )])
        } else if raw.capture.source.ends_with("active-equities") {
            self.normalize_active_equities(raw)
        } else if raw.capture.source.ends_with("underlying-quote") {
            self.reference_price = Some(parse_reference_price(&raw.capture.bytes)?);
            let payload = serde_json::from_slice(&raw.capture.bytes)?;
            Ok(vec![self.market_event(
                raw,
                0,
                "UNDERLYING_QUOTE_SNAPSHOT",
                payload,
                Some("underlying-quote".to_owned()),
            )])
        } else if raw.capture.source.ends_with("option-chain") {
            let full_chain = parse_chain(&raw.capture.bytes)?;
            let selected = select_bounded_chain_with_minimum_dte(
                &full_chain,
                self.reference_price,
                self.options.max_contracts,
                i32::from(!self.regular_session_open),
            );
            let payload = json!({
                "underlying": self.options.symbol,
                "reference_price": self.reference_price,
                "full_chain_count": full_chain.len(),
                "selected_count": selected.len(),
                "contracts": selected,
            });
            Ok(vec![self.market_event(
                raw,
                0,
                "BOUNDED_OPTION_CHAIN_SELECTED",
                payload,
                Some("bounded-chain".to_owned()),
            )])
        } else {
            Err(ReplayError::UnsupportedRawSource(
                raw.capture.source.clone(),
            ))
        }
    }

    fn normalize_active_equities(
        &mut self,
        raw: &RawReplayRecord,
    ) -> Result<Vec<EventEnvelope>, ReplayError> {
        const PAGE_SIZE: usize = 1_000;
        const MAXIMUM_PAGES: usize = 10;
        let response: Value = serde_json::from_slice(&raw.capture.bytes)?;
        let item_count = response
            .pointer("/data/items")
            .and_then(Value::as_array)
            .map(std::vec::Vec::len)
            .ok_or(ReplayError::InvalidActiveEquities)?;
        let wanted = self
            .options
            .mover_symbols
            .iter()
            .cloned()
            .collect::<BTreeSet<_>>();
        if let Some(trading) = &self.primary_trading {
            self.active_equities.insert(
                self.options.symbol.clone(),
                ActiveEquityInfo {
                    symbol: self.options.symbol.clone(),
                    streamer_symbol: trading.streamer_symbol.clone(),
                    active: true,
                    illiquid: false,
                    options_closing_only: false,
                    index: false,
                    etf: false,
                },
            );
        }
        for equity in parse_active_equities(&raw.capture.bytes)? {
            if wanted.contains(&equity.symbol) {
                self.active_equities.insert(equity.symbol.clone(), equity);
            }
        }
        self.active_equity_pages = self.active_equity_pages.saturating_add(1);
        let complete = wanted
            .iter()
            .all(|symbol| self.active_equities.contains_key(symbol))
            || item_count < PAGE_SIZE
            || self.active_equity_pages >= MAXIMUM_PAGES;
        if !complete {
            return Ok(Vec::new());
        }
        let selected = self
            .options
            .mover_symbols
            .iter()
            .filter_map(|symbol| self.active_equities.get(symbol))
            .filter(|equity| {
                equity.active && !equity.illiquid && !equity.options_closing_only && !equity.index
            })
            .cloned()
            .collect::<Vec<_>>();
        let selected_symbols = selected
            .iter()
            .map(|equity| equity.symbol.as_str())
            .collect::<BTreeSet<_>>();
        let omitted = self
            .options
            .mover_symbols
            .iter()
            .filter(|symbol| !selected_symbols.contains(symbol.as_str()))
            .collect::<Vec<_>>();
        let payload = json!({
            "scope": if self.options.mover_symbols.len() == 1 { "FOCUSED_UNDERLYING" } else { "BOUNDED_OPTIONABLE_UNIVERSE" },
            "requested_count": self.options.mover_symbols.len(),
            "selected_count": selected.len(),
            "omitted": omitted,
            "symbols": selected,
        });
        Ok(vec![self.market_event(
            raw,
            0,
            "MOVER_UNIVERSE_SELECTED",
            payload,
            Some("bounded-mover-universe".to_owned()),
        )])
    }

    fn normalize_dxlink(
        &mut self,
        raw: &RawReplayRecord,
    ) -> Result<Vec<EventEnvelope>, ReplayError> {
        let frame: Value = serde_json::from_slice(&raw.capture.bytes)?;
        let frame_type = frame
            .get("type")
            .and_then(Value::as_str)
            .ok_or(ReplayError::InvalidDxlinkControl)?;
        let normalized = normalize_dxlink_payload(&raw.capture.bytes, raw.capture.received_at)?;
        if !normalized.is_empty() {
            return normalized
                .into_iter()
                .enumerate()
                .map(|(index, event)| {
                    let index = u32::try_from(index).unwrap_or(u32::MAX);
                    Ok(self.market_event(
                        raw,
                        index,
                        &format!("MARKET_{}", event.event_type.to_ascii_uppercase()),
                        serde_json::to_value(event)?,
                        None,
                    ))
                })
                .collect();
        }
        let health = match frame_type {
            "AUTH_STATE" => frame
                .get("state")
                .and_then(Value::as_str)
                .map(|state| (state, "dxlink-auth")),
            "ERROR" => Some(("ERROR", "dxlink-protocol")),
            _ => None,
        };
        Ok(health.map_or_else(Vec::new, |(state, reason)| {
            vec![self.health_event(raw, state, reason)]
        }))
    }

    fn health_event(&mut self, raw: &RawReplayRecord, state: &str, reason: &str) -> EventEnvelope {
        self.market_event(
            raw,
            0,
            "MARKET_STREAM_HEALTH",
            json!({"state":state,"reason":reason}),
            Some(format!("health:{state}:{reason}")),
        )
    }

    fn market_event(
        &mut self,
        raw: &RawReplayRecord,
        item_index: u32,
        event_type: &str,
        payload: Value,
        identity_suffix: Option<String>,
    ) -> EventEnvelope {
        self.producer_sequence = self.producer_sequence.saturating_add(1);
        let identity_suffix = identity_suffix.unwrap_or_else(|| item_index.to_string());
        let event_id = EventId::derived(&format!(
            "raw-replay/{}/{}/{}/{event_type}/{identity_suffix}",
            raw.record_id, raw.occurrence, raw.capture.transport_sequence
        ));
        EventEnvelope {
            event_id,
            event_type: event_type.to_owned(),
            schema_version: CURRENT_SCHEMA_VERSION,
            session_id: self.session_id,
            causation_id: Some(raw.record_id),
            correlation_id: raw.record_id,
            origin: Origin::Market(MarketOrigin {
                source_id: raw.capture.source.clone(),
                channel_id: if raw.capture.source.contains("dxlink") {
                    "3".to_owned()
                } else {
                    "rest".to_owned()
                },
                source_sequence: Some(format!(
                    "{}:{}:{}",
                    raw.capture.transport_sequence, raw.occurrence, item_index
                )),
                source_timestamp: raw.capture.received_at,
                receive_timestamp: raw.capture.received_at,
            }),
            decision_timestamp: raw.capture.received_at,
            config_hash: self.config_hash.clone(),
            code_version: self.options.code_version.clone(),
            payload,
        }
    }
}

fn hash_items<T: Serialize>(items: &[T]) -> Result<String, serde_json::Error> {
    let mut digest = Sha256::new();
    for item in items {
        let bytes = canonical_json(item)?;
        digest.update(u64::try_from(bytes.len()).unwrap_or(u64::MAX).to_le_bytes());
        digest.update(bytes);
    }
    Ok(hex::encode(digest.finalize()))
}

#[derive(Debug, thiserror::Error)]
pub enum ReplayError {
    #[error(transparent)]
    Source(#[from] ReplaySourceError),
    #[error(transparent)]
    Fault(#[from] FaultError),
    #[error(transparent)]
    Snapshot(#[from] SnapshotError),
    #[error("replay configuration could not be serialized")]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Dxlink(#[from] tasty6_market::DxlinkParseError),
    #[error(transparent)]
    TastyApi(#[from] tasty6_market::TastyApiError),
    #[error(transparent)]
    Chain(#[from] tasty6_market::ChainError),
    #[error("raw capture used unsupported source {0}")]
    UnsupportedRawSource(String),
    #[error("active-equities response omitted its item array")]
    InvalidActiveEquities,
    #[error("DXLink control frame had no type")]
    InvalidDxlinkControl,
    #[error("source digest must be a 32-byte hexadecimal SHA-256")]
    InvalidSourceDigest,
    #[error("symbol, mover universe, and maximum contract count must be valid")]
    InvalidOptions,
    #[error("code version cannot be empty")]
    InvalidCodeVersion,
    #[error("replay delivery hook failed: {0}")]
    Delivery(String),
    #[error("arbitrary reorder faults require the buffered replay path")]
    StreamingReorderUnsupported,
    #[error("replay output sink failed: {0}")]
    Output(String),
    #[error("normalized event was invalid: {0}")]
    InvalidNormalizedEvent(String),
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use tasty6_core::EventId;
    use tasty6_market::RawCapture;

    #[derive(Clone)]
    struct MemorySource(Vec<RawReplayRecord>);

    impl RawMarketSource for MemorySource {
        fn records(&self) -> Result<Vec<RawReplayRecord>, ReplaySourceError> {
            Ok(self.0.clone())
        }
    }

    fn source() -> MemorySource {
        let at = Utc.with_ymd_and_hms(2026, 9, 15, 14, 0, 0).unwrap();
        let payloads = [
            br#"{"type":"AUTH_STATE","state":"AUTHORIZED"}"#.to_vec(),
            br#"{"type":"FEED_DATA","channel":3,"data":["Quote",["Quote","SPY",650.0,650.1,10,11]]}"#.to_vec(),
            br#"{"type":"FEED_DATA","channel":3,"data":["Trade",["Trade","SPY",650.05,1000,2]]}"#.to_vec(),
        ];
        MemorySource(
            payloads
                .into_iter()
                .enumerate()
                .map(|(index, bytes)| RawReplayRecord {
                    record_id: EventId::derived(&format!("raw-{index}")),
                    capture: RawCapture {
                        transport_sequence: u64::try_from(index + 1).unwrap(),
                        received_at: at + chrono::Duration::seconds(i64::try_from(index).unwrap()),
                        source: "tastytrade-dxlink".to_owned(),
                        content_type: "application/json".to_owned(),
                        bytes,
                    },
                    occurrence: 0,
                    delivery_delay_milliseconds: 0,
                })
                .collect(),
        )
    }

    fn options(speed: ReplaySpeed) -> RawReplayOptions {
        RawReplayOptions {
            source_sha256: "a".repeat(64),
            symbol: "SPY".to_owned(),
            max_contracts: 12,
            mover_symbols: vec!["SPY".to_owned()],
            code_version: "test".to_owned(),
            speed,
            faults: FaultPlan::default(),
        }
    }

    #[test]
    fn same_input_produces_identical_golden_outputs() {
        let first = replay_raw(&source(), &options(ReplaySpeed::Max)).unwrap();
        let second = replay_raw(&source(), &options(ReplaySpeed::Max)).unwrap();
        assert_eq!(first, second);
        assert_eq!(first.report.counts.normalized_events, 3);
        assert_eq!(first.report.counts.data_health_transitions, 1);
    }

    #[test]
    fn pacing_does_not_change_artifact_hashes() {
        let fast = replay_raw(&source(), &options(ReplaySpeed::Max)).unwrap();
        let timed = replay_raw(&source(), &options(ReplaySpeed::One)).unwrap();
        assert_eq!(fast.report.hashes, timed.report.hashes);
        assert_eq!(fast.events, timed.events);
        assert_eq!(fast.snapshots, timed.snapshots);
    }

    #[test]
    fn duplicate_fault_changes_stream_deterministically() {
        let mut configured = options(ReplaySpeed::Max);
        configured.faults.duplicate_event = Some(2);
        let first = replay_raw(&source(), &configured).unwrap();
        let second = replay_raw(&source(), &configured).unwrap();
        assert_eq!(first.report.hashes, second.report.hashes);
        assert_eq!(first.report.applied_faults.duplicate_events, 1);
        assert_eq!(first.report.counts.delivered_records, 4);
    }

    #[test]
    fn streaming_and_buffered_paths_have_identical_outputs() {
        let expected = replay_raw(&source(), &options(ReplaySpeed::Max)).unwrap();
        let mut events = Vec::new();
        let mut snapshots = Vec::new();
        let report = replay_raw_streaming(
            source().records().unwrap().into_iter().map(Ok),
            &options(ReplaySpeed::Max),
            |_, _| Ok(()),
            |event, snapshot| {
                events.push(event.clone());
                snapshots.push(snapshot.clone());
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(report, expected.report);
        assert_eq!(events, expected.events);
        assert_eq!(snapshots, expected.snapshots);
    }

    #[test]
    fn streaming_and_buffered_fault_semantics_match() {
        let mut configured = options(ReplaySpeed::Max);
        configured.faults.duplicate_event = Some(2);
        configured.faults.disconnect = Some(2);
        configured.faults.delay_event = Some(crate::DelayFault {
            sequence: 3,
            milliseconds: 25,
        });
        let expected = replay_raw(&source(), &configured).unwrap();
        let mut events = Vec::new();
        let mut snapshots = Vec::new();
        let report = replay_raw_streaming(
            source().records().unwrap().into_iter().map(Ok),
            &configured,
            |_, _| Ok(()),
            |event, snapshot| {
                events.push(event.clone());
                snapshots.push(snapshot.clone());
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(report, expected.report);
        assert_eq!(events, expected.events);
        assert_eq!(snapshots, expected.snapshots);
    }

    #[test]
    fn replay_speed_scaling_is_operational_and_exact() {
        let mut record = source().0[1].clone();
        record.capture.received_at = Utc.with_ymd_and_hms(2026, 9, 15, 14, 0, 10).unwrap();
        record.delivery_delay_milliseconds = 1_000;
        let previous = Some(Utc.with_ymd_and_hms(2026, 9, 15, 14, 0, 0).unwrap());
        assert_eq!(
            operational_delay(previous, &record, ReplaySpeed::One),
            Duration::from_secs(11)
        );
        assert_eq!(
            operational_delay(previous, &record, ReplaySpeed::Five),
            Duration::from_secs(3)
        );
        assert_eq!(
            operational_delay(previous, &record, ReplaySpeed::Ten),
            Duration::from_secs(2)
        );
        assert_eq!(
            operational_delay(previous, &record, ReplaySpeed::Fifty),
            Duration::from_millis(1_200)
        );
        assert_eq!(
            operational_delay(previous, &record, ReplaySpeed::Max),
            Duration::from_secs(1)
        );
        assert_eq!(
            record.capture.received_at,
            Utc.with_ymd_and_hms(2026, 9, 15, 14, 0, 10).unwrap()
        );
    }
}
