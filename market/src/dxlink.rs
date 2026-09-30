use crate::{
    MAXIMUM_OPTION_STREAM_SYMBOLS, MarketRecorder, OptionSubscriptionDelta,
    OptionSubscriptionManager, PublicResponse, QuoteToken, RecorderError, SubscriptionOutcome,
    parse_chain, parse_reference_price, select_bounded_chain_with_minimum_dte,
};
use chrono::{DateTime, Utc};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;
use tasty6_core::EventEnvelope;
use tokio::{
    sync::mpsc,
    time::{Instant, interval_at, sleep_until, timeout},
};
use tokio_tungstenite::{connect_async, tungstenite::Message};

const FEED_CHANNEL: u32 = 3;
const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(30);
const STALE_CHECK_INTERVAL: Duration = Duration::from_secs(5);
const MARKET_DATA_STALE_TIMEOUT: Duration = Duration::from_secs(20);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
const SOCKET_WRITE_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_SUBSCRIPTION_TOPICS_PER_FRAME: usize = 200;
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NormalizedMarketEvent {
    pub event_type: String,
    pub symbol: String,
    pub received_at: DateTime<Utc>,
    pub source_timestamp: DateTime<Utc>,
    pub timestamp_basis: String,
    pub fields: BTreeMap<String, Value>,
}

#[derive(Clone, Debug)]
pub struct DxlinkSubscription {
    pub underlying_streamer_symbols: Vec<String>,
    pub option_streamer_symbols: Vec<String>,
    pub aggregation_period_seconds: f64,
    pub activity_start: Option<DateTime<Utc>>,
    pub activity_end: Option<DateTime<Utc>>,
}

#[derive(Clone, Debug)]
pub struct OptionRootHydration {
    pub underlying_symbol: String,
    pub quote_response: PublicResponse,
    pub chain_response: PublicResponse,
    pub maximum_contracts: usize,
    pub minimum_days_to_expiration: i32,
}

#[derive(Clone, Debug)]
pub enum OptionRosterCommand {
    Hydrate(OptionRootHydration),
    Release { underlying_symbol: String },
}

struct StreamControl {
    updates: mpsc::Receiver<OptionSubscriptionDelta>,
    observed_events: Option<mpsc::Sender<EventEnvelope>>,
    commands: Option<mpsc::Receiver<OptionRosterCommand>>,
    subscription_manager: Option<OptionSubscriptionManager>,
}

/// Converts a compact `DXLink` `FEED_DATA` frame into typed normalized events.
/// Control frames are valid and produce an empty event list.
///
/// # Errors
///
/// Returns a sanitized contract error for malformed JSON, unknown event layouts, or bad rows.
pub fn normalize_dxlink_payload(
    payload: &[u8],
    received_at: DateTime<Utc>,
) -> Result<Vec<NormalizedMarketEvent>, DxlinkParseError> {
    let frame: Value =
        serde_json::from_slice(payload).map_err(|_| DxlinkParseError::InvalidJson)?;
    let object = frame.as_object().ok_or(DxlinkParseError::InvalidFrame)?;
    let frame_type = object
        .get("type")
        .and_then(Value::as_str)
        .ok_or(DxlinkParseError::InvalidFrame)?;
    if frame_type != "FEED_DATA" {
        return Ok(Vec::new());
    }
    let data = object
        .get("data")
        .and_then(Value::as_array)
        .ok_or(DxlinkParseError::MissingData)?;
    parse_compact_rows(data, received_at)
}

fn parse_compact_rows(
    data: &[Value],
    received_at: DateTime<Utc>,
) -> Result<Vec<NormalizedMarketEvent>, DxlinkParseError> {
    let mut active_type: Option<&str> = None;
    let mut events = Vec::new();
    for value in data {
        if let Some(label) = value.as_str() {
            field_layouts(label)?;
            active_type = Some(label);
            continue;
        }
        let row = value
            .as_array()
            .ok_or(DxlinkParseError::InvalidCompactData)?;
        let event_type = active_type.ok_or(DxlinkParseError::MissingEventType)?;
        let fields = select_layout(event_type, row)?;
        for compact_event in row.chunks_exact(fields.len()) {
            let row_type = compact_event[0]
                .as_str()
                .ok_or(DxlinkParseError::InvalidRow)?;
            let symbol = compact_event[1]
                .as_str()
                .ok_or(DxlinkParseError::InvalidRow)?;
            if row_type != event_type || symbol.trim().is_empty() {
                return Err(DxlinkParseError::InvalidRow);
            }
            let mapped = fields
                .iter()
                .zip(compact_event)
                .map(|(name, value)| ((*name).to_owned(), value.clone()))
                .collect::<BTreeMap<_, _>>();
            let (source_timestamp, timestamp_basis) =
                source_timestamp(event_type, &mapped, received_at);
            events.push(NormalizedMarketEvent {
                event_type: event_type.to_owned(),
                symbol: symbol.to_owned(),
                received_at,
                source_timestamp,
                timestamp_basis,
                fields: mapped,
            });
        }
    }
    Ok(events)
}

#[allow(clippy::too_many_lines)]
fn field_layouts(event_type: &str) -> Result<&'static [&'static [&'static str]], DxlinkParseError> {
    match event_type {
        "Quote" => Ok(&[
            &[
                "eventType",
                "eventSymbol",
                "eventTime",
                "sequence",
                "timeNanoPart",
                "bidTime",
                "bidExchangeCode",
                "bidPrice",
                "bidSize",
                "askTime",
                "askExchangeCode",
                "askPrice",
                "askSize",
            ],
            &[
                "eventType",
                "eventSymbol",
                "bidPrice",
                "askPrice",
                "bidSize",
                "askSize",
            ],
        ]),
        "Trade" => Ok(&[
            &[
                "eventType",
                "eventSymbol",
                "eventTime",
                "time",
                "sequence",
                "timeNanoPart",
                "exchangeCode",
                "price",
                "change",
                "size",
                "dayVolume",
                "dayTurnover",
                "tickDirection",
                "extendedTradingHours",
            ],
            &["eventType", "eventSymbol", "price", "dayVolume", "size"],
        ]),
        "Greeks" => Ok(&[
            &[
                "eventType",
                "eventSymbol",
                "eventTime",
                "eventFlags",
                "index",
                "time",
                "sequence",
                "price",
                "volatility",
                "delta",
                "gamma",
                "theta",
                "rho",
                "vega",
            ],
            &[
                "eventType",
                "eventSymbol",
                "volatility",
                "delta",
                "gamma",
                "theta",
                "rho",
                "vega",
            ],
        ]),
        "Summary" => Ok(&[
            &[
                "eventType",
                "eventSymbol",
                "eventTime",
                "dayId",
                "dayOpenPrice",
                "dayHighPrice",
                "dayLowPrice",
                "dayClosePrice",
                "prevDayId",
                "prevDayClosePrice",
                "prevDayVolume",
                "openInterest",
            ],
            &[
                "eventType",
                "eventSymbol",
                "openInterest",
                "dayOpenPrice",
                "dayHighPrice",
                "dayLowPrice",
                "prevDayClosePrice",
            ],
        ]),
        "Candle" => Ok(&[
            &[
                "eventType",
                "eventSymbol",
                "eventTime",
                "eventFlags",
                "index",
                "time",
                "sequence",
                "count",
                "open",
                "high",
                "low",
                "close",
                "volume",
                "vwap",
                "bidVolume",
                "askVolume",
                "impVolatility",
                "openInterest",
            ],
            &[
                "eventType",
                "eventSymbol",
                "time",
                "open",
                "high",
                "low",
                "close",
                "volume",
            ],
        ]),
        _ => Err(DxlinkParseError::UnsupportedEventType),
    }
}

fn select_layout(
    event_type: &str,
    row: &[Value],
) -> Result<&'static [&'static str], DxlinkParseError> {
    if row.is_empty() {
        return Err(DxlinkParseError::WrongFieldCount);
    }
    field_layouts(event_type)?
        .iter()
        .copied()
        .find(|fields| {
            row.len().is_multiple_of(fields.len())
                && row.chunks_exact(fields.len()).all(|chunk| {
                    chunk.first().and_then(Value::as_str) == Some(event_type)
                        && chunk
                            .get(1)
                            .and_then(Value::as_str)
                            .is_some_and(|value| !value.is_empty())
                })
        })
        .ok_or(DxlinkParseError::WrongFieldCount)
}

fn source_timestamp(
    event_type: &str,
    fields: &BTreeMap<String, Value>,
    received_at: DateTime<Utc>,
) -> (DateTime<Utc>, String) {
    let selected = match event_type {
        "Quote" => ["bidTime", "askTime"]
            .into_iter()
            .filter_map(|field| fields.get(field).and_then(provider_time))
            .max()
            .map(|timestamp| (timestamp, "PROVIDER_QUOTE_SIDE_TIME")),
        "Trade" => fields
            .get("time")
            .and_then(provider_time)
            .map(|timestamp| (timestamp, "PROVIDER_TRADE_TIME")),
        "Greeks" => fields
            .get("time")
            .and_then(provider_time)
            .map(|timestamp| (timestamp, "PROVIDER_GREEKS_TIME")),
        "Summary" => fields
            .get("eventTime")
            .and_then(provider_time)
            .map(|timestamp| (timestamp, "PROVIDER_EVENT_TIME")),
        "Candle" => fields
            .get("time")
            .and_then(provider_time)
            .or_else(|| fields.get("eventTime").and_then(provider_time))
            .map(|timestamp| (timestamp, "PROVIDER_CANDLE_TIME")),
        _ => None,
    };
    match selected {
        Some((timestamp, basis)) if timestamp <= received_at => (timestamp, basis.to_owned()),
        _ => (
            received_at,
            "RECEIVE_TIME_NO_VALID_PROVIDER_TIMESTAMP".to_owned(),
        ),
    }
}

fn provider_time(value: &Value) -> Option<DateTime<Utc>> {
    let raw = value
        .as_i64()
        .or_else(|| value.as_u64().and_then(|number| i64::try_from(number).ok()))
        .or_else(|| value.as_str().and_then(|text| text.parse::<i64>().ok()))?;
    if raw <= 0 {
        return None;
    }
    let milliseconds = if raw < 100_000_000_000 {
        raw.checked_mul(1_000)?
    } else {
        raw
    };
    if milliseconds < 946_684_800_000 {
        return None;
    }
    DateTime::from_timestamp_millis(milliseconds)
}

/// Runs the read-only market stream until the supplied duration elapses.
/// Incoming frames are durably captured before any protocol or feed parsing.
///
/// # Errors
///
/// Returns a sanitized connection, protocol, or recorder error. Secret token values are never
/// included in errors or journals.
pub async fn run_dxlink_stream(
    quote_token: &QuoteToken,
    subscription: &DxlinkSubscription,
    recorder: &mut MarketRecorder,
    duration: Duration,
) -> Result<(), DxlinkError> {
    let (sender, receiver) = mpsc::channel(1);
    let result = run_dxlink_stream_dynamic(
        quote_token,
        subscription.clone(),
        receiver,
        recorder,
        duration,
    )
    .await;
    drop(sender);
    result
}

/// Runs the read-only feed while accepting bounded, journaled add/remove updates. Reconnects use
/// the latest complete subscription, so a transport interruption cannot silently restore a stale
/// startup roster.
///
/// # Errors
///
/// Returns a sanitized connection, protocol, recorder, or invalid-delta error.
pub async fn run_dxlink_stream_dynamic(
    quote_token: &QuoteToken,
    subscription: DxlinkSubscription,
    updates: mpsc::Receiver<OptionSubscriptionDelta>,
    recorder: &mut MarketRecorder,
    duration: Duration,
) -> Result<(), DxlinkError> {
    run_dxlink_stream_internal(
        quote_token,
        subscription,
        StreamControl {
            updates,
            observed_events: None,
            commands: None,
            subscription_manager: None,
        },
        recorder,
        duration,
    )
    .await
}

/// Runs the dynamic read-only feed and forwards canonical events only after their journal append
/// succeeds. The bounded observer channel is backpressure, not a lossy market-tick side channel.
/// It is used by the in-process mover controller while the immutable journals remain authoritative.
///
/// # Errors
///
/// Returns a sanitized stream/recorder error, or `ObserverDisconnected` if the required consumer
/// disappears while the feed is active.
pub async fn run_dxlink_stream_observed(
    quote_token: &QuoteToken,
    subscription: DxlinkSubscription,
    updates: mpsc::Receiver<OptionSubscriptionDelta>,
    observed_events: mpsc::Sender<EventEnvelope>,
    recorder: &mut MarketRecorder,
    duration: Duration,
) -> Result<(), DxlinkError> {
    run_dxlink_stream_internal(
        quote_token,
        subscription,
        StreamControl {
            updates,
            observed_events: Some(observed_events),
            commands: None,
            subscription_manager: None,
        },
        recorder,
        duration,
    )
    .await
}

/// Runs the observed stream with a single-owner, raw-first option-roster control plane. REST quote
/// and chain responses are captured by the same recorder before they are parsed, selected, or used
/// to change the `DXLink` subscription.
///
/// # Errors
///
/// Returns a sanitized stream, recorder, hydration, or subscription error.
pub async fn run_dxlink_stream_orchestrated(
    quote_token: &QuoteToken,
    subscription: DxlinkSubscription,
    commands: mpsc::Receiver<OptionRosterCommand>,
    subscription_manager: OptionSubscriptionManager,
    recorder: &mut MarketRecorder,
    duration: Duration,
) -> Result<(), DxlinkError> {
    let (_sender, updates) = mpsc::channel(1);
    run_dxlink_stream_internal(
        quote_token,
        subscription,
        StreamControl {
            updates,
            // The dynamic mover controller tails the canonical journal independently. Slow REST
            // hydration must never apply backpressure to the sole DXLink socket reader.
            observed_events: None,
            commands: Some(commands),
            subscription_manager: Some(subscription_manager),
        },
        recorder,
        duration,
    )
    .await
}

async fn run_dxlink_stream_internal(
    quote_token: &QuoteToken,
    mut subscription: DxlinkSubscription,
    mut control: StreamControl,
    recorder: &mut MarketRecorder,
    duration: Duration,
) -> Result<(), DxlinkError> {
    if duration.is_zero() {
        return Err(DxlinkError::InvalidDuration);
    }
    validate_subscription(&subscription)?;
    let deadline = Instant::now() + duration;
    let mut reconnect_attempt = 0_u32;
    let mut reconnect_reason = "initial";
    while Instant::now() < deadline {
        if reconnect_attempt == 0 {
            recorder.record_health("CONNECTING", "initial", Utc::now())?;
        } else {
            recorder.record_health("RECONNECTING", reconnect_reason, Utc::now())?;
        }
        match run_connection(
            quote_token,
            &mut subscription,
            &mut control,
            recorder,
            deadline,
            reconnect_attempt > 0,
        )
        .await
        {
            Ok(ConnectionExit::Deadline) => return Ok(()),
            Ok(ConnectionExit::Disconnected) => {
                reconnect_reason = "transport-closed";
                recorder.record_health("DISCONNECTED", reconnect_reason, Utc::now())?;
                reconnect_attempt = reconnect_attempt.saturating_add(1);
                let seconds = 1_u64 << reconnect_attempt.saturating_sub(1).min(5);
                let wake = (Instant::now() + Duration::from_secs(seconds)).min(deadline);
                sleep_until(wake).await;
            }
            Ok(ConnectionExit::StaleMarketData) => {
                reconnect_reason = "market-data-timeout";
                recorder.record_health("DISCONNECTED", reconnect_reason, Utc::now())?;
                reconnect_attempt = reconnect_attempt.saturating_add(1);
                let seconds = 1_u64 << reconnect_attempt.saturating_sub(1).min(5);
                let wake = (Instant::now() + Duration::from_secs(seconds)).min(deadline);
                sleep_until(wake).await;
            }
            Ok(ConnectionExit::HandshakeTimeout) => {
                reconnect_reason = "handshake-timeout";
                recorder.record_health("DISCONNECTED", reconnect_reason, Utc::now())?;
                reconnect_attempt = reconnect_attempt.saturating_add(1);
                let seconds = 1_u64 << reconnect_attempt.saturating_sub(1).min(5);
                let wake = (Instant::now() + Duration::from_secs(seconds)).min(deadline);
                sleep_until(wake).await;
            }
            Err(error) => {
                let Some(reason) = reconnect_reason_for_error(&error) else {
                    return Err(error);
                };
                reconnect_reason = reason;
                recorder.record_health("DISCONNECTED", reconnect_reason, Utc::now())?;
                reconnect_attempt = reconnect_attempt.saturating_add(1);
                let seconds = 1_u64 << reconnect_attempt.saturating_sub(1).min(5);
                let wake = (Instant::now() + Duration::from_secs(seconds)).min(deadline);
                sleep_until(wake).await;
            }
        }
    }
    Ok(())
}

async fn run_connection(
    quote_token: &QuoteToken,
    subscription: &mut DxlinkSubscription,
    control: &mut StreamControl,
    recorder: &mut MarketRecorder,
    deadline: Instant,
    reconnecting: bool,
) -> Result<ConnectionExit, DxlinkError> {
    let connect_budget = deadline
        .saturating_duration_since(Instant::now())
        .min(Duration::from_secs(10));
    let (mut socket, _) = timeout(connect_budget, connect_async(&quote_token.dxlink_url))
        .await
        .map_err(|_| DxlinkError::Transport)?
        .map_err(|_| DxlinkError::Transport)?;
    if !reconnecting {
        recorder.record_health("CONNECTED", "websocket-open", Utc::now())?;
    }
    send_json(&mut socket, setup_frame()).await?;
    let connected_at = Instant::now();
    let start = connected_at + KEEPALIVE_INTERVAL;
    let mut keepalive = interval_at(start, KEEPALIVE_INTERVAL);
    let mut stale_check = interval_at(connected_at + STALE_CHECK_INTERVAL, STALE_CHECK_INTERVAL);
    let mut last_market_data = Instant::now();
    let mut handshake = HandshakeState {
        reconnecting,
        ..HandshakeState::default()
    };
    loop {
        tokio::select! {
            () = sleep_until(deadline) => return Ok(ConnectionExit::Deadline),
            _ = keepalive.tick() => send_json(&mut socket, json!({"type":"KEEPALIVE","channel":0})).await?,
            _ = stale_check.tick() => {
                if let Some(exit) = liveness_exit(
                    handshake.subscription_sent,
                    expects_market_activity(subscription, Utc::now()),
                    connected_at.elapsed(),
                    last_market_data.elapsed(),
                ) {
                    if exit == ConnectionExit::StaleMarketData {
                        recorder.record_stale_interval(Utc::now())?;
                    }
                    return Ok(exit);
                }
            }
            Some(delta) = control.updates.recv() => {
                apply_and_record_delta(subscription, &delta, recorder, &mut socket, handshake.subscription_sent).await?;
            }
            command = receive_roster_command(&mut control.commands) => {
                let manager = control.subscription_manager
                    .as_mut()
                    .ok_or(DxlinkError::InvalidSubscriptionDelta)?;
                if let Some(delta) = apply_roster_command(command, manager, recorder)? {
                    apply_and_record_delta(subscription, &delta, recorder, &mut socket, handshake.subscription_sent).await?;
                }
            }
            next = socket.next() => {
                let Some(message) = next else { return Ok(ConnectionExit::Disconnected); };
                let message = message.map_err(|_| DxlinkError::Transport)?;
                match message {
                    Message::Text(text) => {
                        if process_inbound(text.as_bytes().to_vec(), quote_token, subscription, control.observed_events.as_ref(), recorder, &mut socket, &mut handshake).await? {
                            last_market_data = Instant::now();
                        }
                    }
                    Message::Binary(bytes) => {
                        if process_inbound(bytes.to_vec(), quote_token, subscription, control.observed_events.as_ref(), recorder, &mut socket, &mut handshake).await? {
                            last_market_data = Instant::now();
                        }
                    }
                    Message::Ping(bytes) => send_message(&mut socket, Message::Pong(bytes)).await?,
                    Message::Close(_) => return Ok(ConnectionExit::Disconnected),
                    Message::Pong(_) | Message::Frame(_) => {}
                }
            }
        }
    }
}

async fn receive_roster_command(
    commands: &mut Option<mpsc::Receiver<OptionRosterCommand>>,
) -> OptionRosterCommand {
    loop {
        if let Some(receiver) = commands {
            if let Some(command) = receiver.recv().await {
                return command;
            }
            *commands = None;
        }
        std::future::pending::<()>().await;
    }
}

async fn apply_and_record_delta<S>(
    subscription: &mut DxlinkSubscription,
    delta: &OptionSubscriptionDelta,
    recorder: &mut MarketRecorder,
    socket: &mut S,
    subscription_sent: bool,
) -> Result<(), DxlinkError>
where
    S: futures_util::Sink<Message, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    apply_option_subscription_delta(subscription, delta)?;
    if subscription_sent {
        send_json(socket, option_subscription_delta_frame(delta)).await?;
    }
    recorder.record_subscription_delta(delta, Utc::now())?;
    Ok(())
}

fn apply_roster_command(
    command: OptionRosterCommand,
    manager: &mut OptionSubscriptionManager,
    recorder: &mut MarketRecorder,
) -> Result<Option<OptionSubscriptionDelta>, DxlinkError> {
    let outcome = match command {
        OptionRosterCommand::Hydrate(hydration) => {
            let symbol = hydration.underlying_symbol.trim().to_ascii_uppercase();
            if symbol.is_empty()
                || !(2..=crate::MAXIMUM_CONTRACTS_PER_ROOT).contains(&hydration.maximum_contracts)
            {
                return Err(DxlinkError::DynamicHydration);
            }
            let quote_raw = recorder.capture_raw(
                format!("tastytrade-rest/{}", hydration.quote_response.endpoint),
                "application/json",
                hydration.quote_response.received_at,
                hydration.quote_response.body,
            )?;
            let reference_price = parse_reference_price(&quote_raw.capture.bytes)
                .map_err(|_| DxlinkError::DynamicHydration)?;
            let quote_value = serde_json::from_slice(&quote_raw.capture.bytes)
                .map_err(|_| DxlinkError::DynamicHydration)?;
            recorder.record_reference(&quote_raw, "UNDERLYING_QUOTE_SNAPSHOT", quote_value)?;

            let chain_raw = recorder.capture_raw(
                format!("tastytrade-rest/{}", hydration.chain_response.endpoint),
                "application/json",
                hydration.chain_response.received_at,
                hydration.chain_response.body,
            )?;
            let full_chain =
                parse_chain(&chain_raw.capture.bytes).map_err(|_| DxlinkError::DynamicHydration)?;
            let selected = select_bounded_chain_with_minimum_dte(
                &full_chain,
                Some(reference_price),
                hydration.maximum_contracts,
                hydration.minimum_days_to_expiration,
            );
            if selected.len() < 2 || selected.iter().any(|item| item.underlying_symbol != symbol) {
                return Err(DxlinkError::DynamicHydration);
            }
            recorder.record_reference(
                &chain_raw,
                "BOUNDED_OPTION_CHAIN_SELECTED",
                json!({
                    "underlying": symbol,
                    "reference_price": reference_price,
                    "full_chain_count": full_chain.len(),
                    "selected_count": selected.len(),
                    "contracts": selected,
                    "subscription_reason": "DAILY_MOVER_ADMITTED"
                }),
            )?;
            if matches!(
                manager
                    .admit(&symbol)
                    .map_err(|_| DxlinkError::DynamicHydration)?,
                SubscriptionOutcome::HydrationRequired { .. } | SubscriptionOutcome::NoChange
            ) {
                manager
                    .activate(
                        &symbol,
                        selected
                            .iter()
                            .map(|item| item.streamer_symbol.clone())
                            .collect(),
                    )
                    .map_err(|_| DxlinkError::DynamicHydration)?
            } else {
                return Err(DxlinkError::DynamicHydration);
            }
        }
        OptionRosterCommand::Release { underlying_symbol } => {
            manager
                .release(&underlying_symbol)
                .map_err(|_| DxlinkError::DynamicHydration)?
        }
    };
    Ok(match outcome {
        SubscriptionOutcome::Delta(delta) => Some(delta),
        SubscriptionOutcome::NoChange
        | SubscriptionOutcome::HydrationRequired { .. }
        | SubscriptionOutcome::HeldByPosition { .. } => None,
    })
}

async fn process_inbound<S>(
    bytes: Vec<u8>,
    quote_token: &QuoteToken,
    subscription: &DxlinkSubscription,
    observed_events: Option<&mpsc::Sender<EventEnvelope>>,
    recorder: &mut MarketRecorder,
    socket: &mut S,
    handshake: &mut HandshakeState,
) -> Result<bool, DxlinkError>
where
    S: futures_util::Sink<Message, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    let raw = recorder.capture_raw("tastytrade-dxlink", "application/json", Utc::now(), bytes)?;
    let Ok(normalized) = recorder.normalize_dxlink_events(&raw) else {
        return Ok(false);
    };
    if let Some(sender) = observed_events {
        for event in normalized {
            sender
                .send(event)
                .await
                .map_err(|_| DxlinkError::ObserverDisconnected)?;
        }
    }
    let frame: Map<String, Value> = match serde_json::from_slice(&raw.capture.bytes) {
        Ok(frame) => frame,
        Err(_) => return Ok(false),
    };
    let frame_type = frame
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or_default();
    match frame_type {
        "AUTH_STATE" if frame.get("state").and_then(Value::as_str) == Some("UNAUTHORIZED") => {
            send_json(
                socket,
                json!({"type":"AUTH","channel":0,"token":quote_token.expose()}),
            )
            .await?;
        }
        "AUTH_STATE" if frame.get("state").and_then(Value::as_str) == Some("AUTHORIZED") => {
            recorder.record_health("AUTHORIZED", "dxlink-auth", Utc::now())?;
            send_json(socket, channel_request_frame()).await?;
        }
        "CHANNEL_OPENED"
            if frame.get("channel").and_then(Value::as_u64) == Some(u64::from(FEED_CHANNEL)) =>
        {
            send_json(
                socket,
                feed_setup_frame(subscription.aggregation_period_seconds),
            )
            .await?;
        }
        "FEED_CONFIG"
            if frame.get("channel").and_then(Value::as_u64) == Some(u64::from(FEED_CHANNEL)) =>
        {
            if !handshake.subscription_sent {
                for frame in subscription_frames(subscription) {
                    send_json(socket, frame).await?;
                }
                if handshake.reconnecting {
                    recorder.record_health("RECONNECTED", "subscription-restored", Utc::now())?;
                }
                recorder.record_health("SUBSCRIBED", "bounded-chain", Utc::now())?;
                handshake.subscription_sent = true;
            }
        }
        "ERROR" => return Err(DxlinkError::Protocol),
        _ => {}
    }
    Ok(frame_type == "FEED_DATA")
}

async fn send_json<S>(socket: &mut S, value: Value) -> Result<(), DxlinkError>
where
    S: futures_util::Sink<Message, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    send_message(socket, Message::Text(value.to_string().into())).await
}

async fn send_message<S>(socket: &mut S, message: Message) -> Result<(), DxlinkError>
where
    S: futures_util::Sink<Message, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    let send = socket.send(message);
    timeout(SOCKET_WRITE_TIMEOUT, send)
        .await
        .map_err(|_| DxlinkError::Transport)?
        .map_err(|_| DxlinkError::Transport)
}

fn setup_frame() -> Value {
    json!({
        "type":"SETUP", "channel":0, "version":"0.1-DXF-JS/0.3.0",
        "keepaliveTimeout":60, "acceptKeepaliveTimeout":60
    })
}

fn channel_request_frame() -> Value {
    json!({"type":"CHANNEL_REQUEST","channel":FEED_CHANNEL,"service":"FEED","parameters":{"contract":"AUTO"}})
}

fn feed_setup_frame(aggregation_period_seconds: f64) -> Value {
    json!({
        "type":"FEED_SETUP", "channel":FEED_CHANNEL,
        "acceptAggregationPeriod":aggregation_period_seconds, "acceptDataFormat":"COMPACT",
        "acceptEventFields": {
            "Quote":["eventType","eventSymbol","eventTime","sequence","timeNanoPart","bidTime","bidExchangeCode","bidPrice","bidSize","askTime","askExchangeCode","askPrice","askSize"],
            "Trade":["eventType","eventSymbol","eventTime","time","sequence","timeNanoPart","exchangeCode","price","change","size","dayVolume","dayTurnover","tickDirection","extendedTradingHours"],
            "Greeks":["eventType","eventSymbol","eventTime","eventFlags","index","time","sequence","price","volatility","delta","gamma","theta","rho","vega"],
            "Summary":["eventType","eventSymbol","eventTime","dayId","dayOpenPrice","dayHighPrice","dayLowPrice","dayClosePrice","prevDayId","prevDayClosePrice","prevDayVolume","openInterest"],
            "Candle":["eventType","eventSymbol","eventTime","eventFlags","index","time","sequence","count","open","high","low","close","volume","vwap","bidVolume","askVolume","impVolatility","openInterest"]
        }
    })
}

fn subscription_topics(subscription: &DxlinkSubscription) -> Vec<Value> {
    let mut add = Vec::with_capacity(
        subscription.underlying_streamer_symbols.len() * 3
            + subscription.option_streamer_symbols.len() * 3,
    );
    for symbol in &subscription.underlying_streamer_symbols {
        for event_type in ["Quote", "Trade", "Summary"] {
            add.push(json!({"type":event_type,"symbol":symbol}));
        }
    }
    for symbol in &subscription.option_streamer_symbols {
        for event_type in ["Quote", "Greeks", "Summary"] {
            add.push(json!({"type":event_type,"symbol":symbol}));
        }
    }
    add
}

fn subscription_frames(subscription: &DxlinkSubscription) -> Vec<Value> {
    subscription_topics(subscription)
        .chunks(MAX_SUBSCRIPTION_TOPICS_PER_FRAME)
        .enumerate()
        .map(|(index, add)| {
            json!({
                "type":"FEED_SUBSCRIPTION",
                "channel":FEED_CHANNEL,
                "reset":index == 0,
                "add":add
            })
        })
        .collect()
}

fn option_subscription_delta_frame(delta: &OptionSubscriptionDelta) -> Value {
    let entries = |symbols: &[String]| {
        symbols
            .iter()
            .flat_map(|symbol| {
                ["Quote", "Greeks", "Summary"]
                    .into_iter()
                    .map(move |event_type| json!({"type":event_type,"symbol":symbol}))
            })
            .collect::<Vec<_>>()
    };
    json!({
        "type":"FEED_SUBSCRIPTION",
        "channel":FEED_CHANNEL,
        "reset":false,
        "add":entries(&delta.add),
        "remove":entries(&delta.remove)
    })
}

fn apply_option_subscription_delta(
    subscription: &mut DxlinkSubscription,
    delta: &OptionSubscriptionDelta,
) -> Result<(), DxlinkError> {
    if delta.underlying_symbol.trim().is_empty()
        || has_duplicates(&delta.add)
        || has_duplicates(&delta.remove)
        || delta.add.iter().any(|symbol| symbol.trim().is_empty())
        || delta.remove.iter().any(|symbol| symbol.trim().is_empty())
        || delta.add.iter().any(|symbol| delta.remove.contains(symbol))
    {
        return Err(DxlinkError::InvalidSubscriptionDelta);
    }
    let mut current = subscription
        .option_streamer_symbols
        .iter()
        .cloned()
        .collect::<BTreeSet<_>>();
    if delta.remove.iter().any(|symbol| !current.contains(symbol))
        || delta.add.iter().any(|symbol| current.contains(symbol))
    {
        return Err(DxlinkError::InvalidSubscriptionDelta);
    }
    for symbol in &delta.remove {
        current.remove(symbol);
    }
    current.extend(delta.add.iter().cloned());
    if current.is_empty() || current.len() > MAXIMUM_OPTION_STREAM_SYMBOLS {
        return Err(DxlinkError::InvalidSubscriptionDelta);
    }
    subscription.option_streamer_symbols = current.into_iter().collect();
    validate_subscription(subscription)
}

fn validate_subscription(subscription: &DxlinkSubscription) -> Result<(), DxlinkError> {
    if subscription.underlying_streamer_symbols.is_empty()
        || subscription.underlying_streamer_symbols.len() > 100
        || subscription
            .underlying_streamer_symbols
            .iter()
            .any(|symbol| symbol.trim().is_empty())
        || subscription.option_streamer_symbols.is_empty()
        || subscription.option_streamer_symbols.len() > MAXIMUM_OPTION_STREAM_SYMBOLS
        || subscription
            .option_streamer_symbols
            .iter()
            .any(|symbol| symbol.trim().is_empty())
        || has_duplicates(&subscription.underlying_streamer_symbols)
        || has_duplicates(&subscription.option_streamer_symbols)
        || !subscription.aggregation_period_seconds.is_finite()
        || !(0.1..=5.0).contains(&subscription.aggregation_period_seconds)
    {
        return Err(DxlinkError::InvalidSubscription);
    }
    match (subscription.activity_start, subscription.activity_end) {
        (Some(start), Some(end)) if start < end => {}
        (None, None) => {}
        _ => return Err(DxlinkError::InvalidSubscription),
    }
    Ok(())
}

fn has_duplicates(symbols: &[String]) -> bool {
    let unique = symbols.iter().collect::<BTreeSet<_>>();
    unique.len() != symbols.len()
}

fn expects_market_activity(subscription: &DxlinkSubscription, at: DateTime<Utc>) -> bool {
    subscription
        .activity_start
        .zip(subscription.activity_end)
        .is_some_and(|(start, end)| at >= start && at <= end)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DailyCandle {
    pub symbol: String,
    pub date: chrono::NaiveDate,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
}

/// One-shot `DXLink` daily-candle replay for pre-open SMA/ATR. Does not start the overnight feed.
///
/// # Errors
///
/// Returns a sanitized transport or protocol error. Secret token values are never included.
#[allow(clippy::too_many_lines)]
pub async fn fetch_daily_candles(
    quote_token: &QuoteToken,
    symbols: &[String],
    from: DateTime<Utc>,
    limit: Duration,
) -> Result<BTreeMap<String, Vec<DailyCandle>>, DxlinkError> {
    if symbols.is_empty() || limit.is_zero() {
        return Err(DxlinkError::InvalidDuration);
    }
    let (mut socket, _) = timeout(
        Duration::from_secs(10),
        connect_async(&quote_token.dxlink_url),
    )
    .await
    .map_err(|_| DxlinkError::Transport)?
    .map_err(|_| DxlinkError::Transport)?;
    send_json(&mut socket, setup_frame()).await?;
    let deadline = Instant::now() + limit;
    let mut subscribed = false;
    let mut collected: BTreeMap<String, BTreeMap<chrono::NaiveDate, DailyCandle>> = BTreeMap::new();
    loop {
        if Instant::now() >= deadline {
            break;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        let next = timeout(remaining.min(Duration::from_secs(2)), socket.next()).await;
        let Ok(Some(message)) = next else {
            if Instant::now() >= deadline {
                break;
            }
            continue;
        };
        let message = message.map_err(|_| DxlinkError::Transport)?;
        let bytes = match message {
            Message::Text(text) => text.as_bytes().to_vec(),
            Message::Binary(bin) => bin.to_vec(),
            Message::Ping(bytes) => {
                send_message(&mut socket, Message::Pong(bytes)).await?;
                continue;
            }
            Message::Close(_) => break,
            Message::Pong(_) | Message::Frame(_) => continue,
        };
        let frame: Map<String, Value> = match serde_json::from_slice(&bytes) {
            Ok(frame) => frame,
            Err(_) => continue,
        };
        let frame_type = frame
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default();
        match frame_type {
            "AUTH_STATE" if frame.get("state").and_then(Value::as_str) == Some("UNAUTHORIZED") => {
                send_json(
                    &mut socket,
                    json!({"type":"AUTH","channel":0,"token":quote_token.expose()}),
                )
                .await?;
            }
            "AUTH_STATE" if frame.get("state").and_then(Value::as_str) == Some("AUTHORIZED") => {
                send_json(&mut socket, channel_request_frame()).await?;
            }
            "CHANNEL_OPENED"
                if frame.get("channel").and_then(Value::as_u64)
                    == Some(u64::from(FEED_CHANNEL)) =>
            {
                send_json(&mut socket, feed_setup_frame(0.1)).await?;
            }
            "FEED_CONFIG"
                if frame.get("channel").and_then(Value::as_u64)
                    == Some(u64::from(FEED_CHANNEL))
                    && !subscribed =>
            {
                let from_ms = from.timestamp_millis();
                let add = symbols
                    .iter()
                    .map(|symbol| {
                        json!({
                            "type": "Candle",
                            "symbol": format!("{symbol}{{=d}}"),
                            "fromTime": from_ms,
                        })
                    })
                    .collect::<Vec<_>>();
                send_json(
                    &mut socket,
                    json!({
                        "type": "FEED_SUBSCRIPTION",
                        "channel": FEED_CHANNEL,
                        "reset": true,
                        "add": add,
                    }),
                )
                .await?;
                subscribed = true;
            }
            "FEED_DATA" => {
                if let Ok(events) = normalize_dxlink_payload(&bytes, Utc::now()) {
                    for event in events {
                        if let Some(bar) = daily_candle_from_event(&event) {
                            collected
                                .entry(bar.symbol.clone())
                                .or_default()
                                .insert(bar.date, bar);
                        }
                    }
                }
                let ready = symbols.iter().all(|symbol| {
                    collected
                        .get(&symbol.to_ascii_uppercase())
                        .is_some_and(|bars| bars.len() >= 20)
                });
                if ready {
                    break;
                }
            }
            "ERROR" => return Err(DxlinkError::Protocol),
            _ => {}
        }
    }
    let _ = socket.close(None).await;
    Ok(collected
        .into_iter()
        .map(|(symbol, by_date)| (symbol, by_date.into_values().collect()))
        .collect())
}

fn daily_candle_from_event(event: &NormalizedMarketEvent) -> Option<DailyCandle> {
    if event.event_type != "Candle" {
        return None;
    }
    let open = compact_number(event.fields.get("open"))?;
    let high = compact_number(event.fields.get("high"))?;
    let low = compact_number(event.fields.get("low"))?;
    let close = compact_number(event.fields.get("close"))?;
    if ![open, high, low, close]
        .iter()
        .all(|value| value.is_finite() && *value > 0.0)
    {
        return None;
    }
    let symbol = event
        .symbol
        .split('{')
        .next()
        .unwrap_or(&event.symbol)
        .to_ascii_uppercase();
    Some(DailyCandle {
        symbol,
        date: event.source_timestamp.date_naive(),
        open,
        high,
        low,
        close,
    })
}

fn compact_number(value: Option<&Value>) -> Option<f64> {
    let value = value?;
    value
        .as_f64()
        .or_else(|| value.as_str().and_then(|item| item.parse().ok()))
        .filter(|item| item.is_finite())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ConnectionExit {
    Deadline,
    Disconnected,
    StaleMarketData,
    HandshakeTimeout,
}

fn liveness_exit(
    subscription_sent: bool,
    market_activity_expected: bool,
    connected_elapsed: Duration,
    market_data_elapsed: Duration,
) -> Option<ConnectionExit> {
    if !subscription_sent && connected_elapsed >= HANDSHAKE_TIMEOUT {
        Some(ConnectionExit::HandshakeTimeout)
    } else if subscription_sent
        && market_activity_expected
        && market_data_elapsed >= MARKET_DATA_STALE_TIMEOUT
    {
        Some(ConnectionExit::StaleMarketData)
    } else {
        None
    }
}

fn reconnect_reason_for_error(error: &DxlinkError) -> Option<&'static str> {
    match error {
        DxlinkError::Transport => Some("transport-closed"),
        // DXLink can answer an expired or half-open connection with an ERROR control frame. The
        // bounded current subscription is safe to replay; backoff prevents a malformed request
        // from creating a tight reconnect loop.
        DxlinkError::Protocol => Some("protocol-error"),
        _ => None,
    }
}

#[derive(Default)]
struct HandshakeState {
    subscription_sent: bool,
    reconnecting: bool,
}

#[derive(Debug, thiserror::Error, Eq, PartialEq)]
pub enum DxlinkParseError {
    #[error("DXLink frame is not valid JSON")]
    InvalidJson,
    #[error("DXLink frame is missing required control fields")]
    InvalidFrame,
    #[error("DXLink feed frame is missing data")]
    MissingData,
    #[error("DXLink compact data is malformed")]
    InvalidCompactData,
    #[error("DXLink compact data has a row before an event type")]
    MissingEventType,
    #[error("DXLink event type is unsupported")]
    UnsupportedEventType,
    #[error("DXLink compact row has the wrong number of fields")]
    WrongFieldCount,
    #[error("DXLink compact row is invalid")]
    InvalidRow,
}

#[derive(Debug, thiserror::Error)]
pub enum DxlinkError {
    #[error("DXLink transport failed")]
    Transport,
    #[error("DXLink returned a protocol error")]
    Protocol,
    #[error("stream duration must be greater than zero")]
    InvalidDuration,
    #[error("stream subscription must contain an underlying and bounded option symbols")]
    InvalidSubscription,
    #[error("dynamic option subscription update is invalid or exceeds bounded capacity")]
    InvalidSubscriptionDelta,
    #[error("required canonical-event observer disconnected")]
    ObserverDisconnected,
    #[error("dynamic mover option-chain hydration failed")]
    DynamicHydration,
    #[error(transparent)]
    Recorder(#[from] RecorderError),
}

#[cfg(test)]
mod tests {
    use super::*;
    use tasty6_core::{OperatingMode, SessionId, SystemConfig, hash_config};
    use tempfile::tempdir;

    #[test]
    fn compact_daily_candle_maps_ohlc() {
        let received_at = DateTime::parse_from_rfc3339("2026-09-21T20:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let body = br#"{"type":"FEED_DATA","channel":3,"data":["Candle",["Candle","SPY{=d}",1726948800000,650.0,652.0,648.0,651.0,1000000]]}"#;
        let events = normalize_dxlink_payload(body, received_at).unwrap();
        assert_eq!(events.len(), 1);
        let bar = daily_candle_from_event(&events[0]).unwrap();
        assert_eq!(bar.symbol, "SPY");
        assert!((bar.close - 651.0).abs() < f64::EPSILON);
        assert!((bar.high - 652.0).abs() < f64::EPSILON);
    }

    #[test]
    fn compact_feed_data_maps_requested_fields() {
        let at = Utc::now();
        let body = br#"{"type":"FEED_DATA","channel":3,"data":["Quote",["Quote","SPY",650.1,650.2,10,12],["Quote",".SPY",2.1,2.2,4,6],"Trade",["Trade","SPY",650.15,100000,20]]}"#;
        let events = normalize_dxlink_payload(body, at).unwrap();
        assert_eq!(events.len(), 3);
        assert_eq!(events[0].event_type, "Quote");
        assert_eq!(events[0].fields["bidPrice"], json!(650.1));
        assert_eq!(events[2].event_type, "Trade");
        assert_eq!(events[2].fields["dayVolume"], json!(100_000));
    }

    #[test]
    fn compact_feed_data_splits_provider_batched_rows() {
        let at = Utc::now();
        let body = br#"{"type":"FEED_DATA","channel":3,"data":["Trade",["Trade","SPY",650.0,1000,10,"Trade","QQQ",580.0,2000,20]]}"#;
        let events = normalize_dxlink_payload(body, at).unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].symbol, "SPY");
        assert_eq!(events[1].symbol, "QQQ");
    }

    #[test]
    fn enriched_option_events_preserve_provider_source_time() {
        let received_at = DateTime::parse_from_rfc3339("2026-09-16T21:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let body = br#"{"type":"FEED_DATA","channel":3,"data":["Greeks",["Greeks",".SPY260918C760",1758042000000,0,1,1758041100000,7,2.3,0.21,0.52,0.04,-0.08,0.01,0.12]]}"#;
        let events = normalize_dxlink_payload(body, received_at).unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].timestamp_basis, "PROVIDER_GREEKS_TIME");
        assert_eq!(
            events[0].source_timestamp.timestamp_millis(),
            1_758_041_100_000
        );
        assert_eq!(events[0].fields["price"], json!(2.3));
    }

    #[test]
    fn missing_quote_side_times_remain_explicitly_receive_timed() {
        let received_at = DateTime::parse_from_rfc3339("2026-09-16T21:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let body = br#"{"type":"FEED_DATA","channel":3,"data":["Quote",["Quote",".SPY260918C760",1758056400000,1,0,null,"Q",2.1,4,null,"Q",2.2,6]]}"#;
        let events = normalize_dxlink_payload(body, received_at).unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(
            events[0].timestamp_basis,
            "RECEIVE_TIME_NO_VALID_PROVIDER_TIMESTAMP"
        );
        assert_eq!(events[0].source_timestamp, received_at);
    }

    #[test]
    fn control_frame_is_valid_but_has_no_market_events() {
        let events = normalize_dxlink_payload(
            br#"{"type":"AUTH_STATE","channel":0,"state":"AUTHORIZED"}"#,
            Utc::now(),
        )
        .unwrap();
        assert!(events.is_empty());
    }

    #[test]
    fn subscription_is_bounded_to_requested_symbols() {
        let subscription = DxlinkSubscription {
            underlying_streamer_symbols: vec!["SPY".to_owned(), "AMD".to_owned()],
            option_streamer_symbols: vec![".SPY-A".to_owned(), ".SPY-B".to_owned()],
            aggregation_period_seconds: 0.1,
            activity_start: None,
            activity_end: None,
        };
        let frames = subscription_frames(&subscription);
        assert_eq!(frames.len(), 1);
        let value = &frames[0];
        assert_eq!(value["add"].as_array().unwrap().len(), 12);
        assert_eq!(
            value["add"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|item| item["symbol"] == "AMD")
                .count(),
            3
        );
    }

    #[test]
    fn full_subscription_is_chunked_and_only_first_frame_resets() {
        let subscription = DxlinkSubscription {
            underlying_streamer_symbols: (0..43).map(|index| format!("S{index}")).collect(),
            option_streamer_symbols: (0..MAXIMUM_OPTION_STREAM_SYMBOLS)
                .map(|index| format!(".OPT-{index}"))
                .collect(),
            aggregation_period_seconds: 0.1,
            activity_start: None,
            activity_end: None,
        };
        let frames = subscription_frames(&subscription);
        assert_eq!(frames.len(), 5);
        assert_eq!(
            frames
                .iter()
                .map(|frame| frame["add"].as_array().unwrap().len())
                .sum::<usize>(),
            43 * 3 + MAXIMUM_OPTION_STREAM_SYMBOLS * 3
        );
        assert!(frames[0]["reset"].as_bool().unwrap());
        assert!(
            frames[1..]
                .iter()
                .all(|frame| !frame["reset"].as_bool().unwrap())
        );
        assert!(frames.iter().all(|frame| {
            frame["add"].as_array().unwrap().len() <= MAX_SUBSCRIPTION_TOPICS_PER_FRAME
        }));
    }

    #[test]
    fn subscribed_active_connection_exits_when_market_data_is_stale() {
        assert_eq!(
            liveness_exit(
                true,
                true,
                Duration::from_secs(25),
                MARKET_DATA_STALE_TIMEOUT,
            ),
            Some(ConnectionExit::StaleMarketData)
        );
    }

    #[test]
    fn quiet_market_does_not_trigger_market_data_reconnect() {
        assert_eq!(
            liveness_exit(
                true,
                false,
                Duration::from_secs(120),
                Duration::from_secs(120),
            ),
            None
        );
    }

    #[test]
    fn incomplete_handshake_has_an_independent_deadline() {
        assert_eq!(
            liveness_exit(false, true, HANDSHAKE_TIMEOUT, Duration::from_secs(0),),
            Some(ConnectionExit::HandshakeTimeout)
        );
    }

    #[test]
    fn transport_and_protocol_failures_are_reconnectable_but_contract_errors_are_not() {
        assert_eq!(
            reconnect_reason_for_error(&DxlinkError::Transport),
            Some("transport-closed")
        );
        assert_eq!(
            reconnect_reason_for_error(&DxlinkError::Protocol),
            Some("protocol-error")
        );
        assert_eq!(
            reconnect_reason_for_error(&DxlinkError::InvalidSubscription),
            None
        );
    }

    #[test]
    fn subscription_rejects_duplicate_or_unbounded_underlyings() {
        let duplicate = DxlinkSubscription {
            underlying_streamer_symbols: vec!["SPY".to_owned(), "SPY".to_owned()],
            option_streamer_symbols: vec![".SPY-A".to_owned()],
            aggregation_period_seconds: 0.1,
            activity_start: None,
            activity_end: None,
        };
        assert!(matches!(
            validate_subscription(&duplicate),
            Err(DxlinkError::InvalidSubscription)
        ));

        let unbounded = DxlinkSubscription {
            underlying_streamer_symbols: (0..101).map(|index| format!("S{index}")).collect(),
            option_streamer_symbols: vec![".SPY-A".to_owned()],
            aggregation_period_seconds: 0.1,
            activity_start: None,
            activity_end: None,
        };
        assert!(matches!(
            validate_subscription(&unbounded),
            Err(DxlinkError::InvalidSubscription)
        ));

        let too_many_options = DxlinkSubscription {
            underlying_streamer_symbols: vec!["SPY".to_owned()],
            option_streamer_symbols: (0..=MAXIMUM_OPTION_STREAM_SYMBOLS)
                .map(|index| format!(".SPY-{index}"))
                .collect(),
            aggregation_period_seconds: 0.1,
            activity_start: None,
            activity_end: None,
        };
        assert!(matches!(
            validate_subscription(&too_many_options),
            Err(DxlinkError::InvalidSubscription)
        ));
    }

    #[test]
    fn dynamic_delta_updates_only_option_symbols_and_uses_non_reset_frame() {
        let mut subscription = DxlinkSubscription {
            underlying_streamer_symbols: vec!["AMD".to_owned()],
            option_streamer_symbols: vec![".AMD-A".to_owned(), ".AMD-B".to_owned()],
            aggregation_period_seconds: 0.1,
            activity_start: None,
            activity_end: None,
        };
        let delta = OptionSubscriptionDelta {
            underlying_symbol: "AMD".to_owned(),
            generation: 2,
            add: vec![".AMD-C".to_owned()],
            remove: vec![".AMD-A".to_owned()],
            state: crate::OptionRootState::OptionActive,
            reason: "CHAIN_REFRESH".to_owned(),
        };
        apply_option_subscription_delta(&mut subscription, &delta).unwrap();
        assert_eq!(
            subscription.option_streamer_symbols,
            vec![".AMD-B", ".AMD-C"]
        );
        let frame = option_subscription_delta_frame(&delta);
        assert_eq!(frame["reset"], false);
        assert_eq!(frame["add"].as_array().unwrap().len(), 3);
        assert_eq!(frame["remove"].as_array().unwrap().len(), 3);
    }

    #[test]
    fn dynamic_delta_rejects_unknown_removals_and_add_remove_overlap() {
        let subscription = || DxlinkSubscription {
            underlying_streamer_symbols: vec!["AMD".to_owned()],
            option_streamer_symbols: vec![".AMD-A".to_owned(), ".AMD-B".to_owned()],
            aggregation_period_seconds: 0.1,
            activity_start: None,
            activity_end: None,
        };
        let delta = |add: Vec<&str>, remove: Vec<&str>| OptionSubscriptionDelta {
            underlying_symbol: "AMD".to_owned(),
            generation: 2,
            add: add.into_iter().map(str::to_owned).collect(),
            remove: remove.into_iter().map(str::to_owned).collect(),
            state: crate::OptionRootState::OptionActive,
            reason: "TEST".to_owned(),
        };
        let mut unknown = subscription();
        assert!(matches!(
            apply_option_subscription_delta(&mut unknown, &delta(vec![], vec![".AMD-Z"])),
            Err(DxlinkError::InvalidSubscriptionDelta)
        ));
        let mut overlap = subscription();
        assert!(matches!(
            apply_option_subscription_delta(&mut overlap, &delta(vec![".AMD-C"], vec![".AMD-C"])),
            Err(DxlinkError::InvalidSubscriptionDelta)
        ));
    }

    #[test]
    fn mover_hydration_is_captured_before_subscription_delta() {
        let directory = tempdir().unwrap();
        let mut recorder = MarketRecorder::open(
            directory.path().join("raw.t6j"),
            directory.path().join("normalized.t6j"),
            SessionId::derived("dynamic-hydration-test"),
            hash_config(&SystemConfig::baseline(OperatingMode::Research)).unwrap(),
            "test",
        )
        .unwrap();
        let now = Utc::now();
        let quote = PublicResponse {
            endpoint: "underlying-quote",
            received_at: now,
            body: br#"{"data":{"items":[{"mark":"185.25"}]}}"#.to_vec(),
        };
        let chain = PublicResponse {
            endpoint: "option-chain",
            received_at: now,
            body: br#"{"data":{"items":[
                {"active":true,"days-to-expiration":2,"expiration-date":"2026-09-18","is-closing-only":false,"option-chain-type":"Standard","option-type":"C","streamer-symbol":".AMD-C185","strike-price":"185","symbol":"AMD-C185","underlying-symbol":"AMD"},
                {"active":true,"days-to-expiration":2,"expiration-date":"2026-09-18","is-closing-only":false,"option-chain-type":"Standard","option-type":"P","streamer-symbol":".AMD-P185","strike-price":"185","symbol":"AMD-P185","underlying-symbol":"AMD"}
            ]}}"#
                .to_vec(),
        };
        let mut manager = OptionSubscriptionManager::default();
        let delta = apply_roster_command(
            OptionRosterCommand::Hydrate(OptionRootHydration {
                underlying_symbol: "AMD".to_owned(),
                quote_response: quote,
                chain_response: chain,
                maximum_contracts: 12,
                minimum_days_to_expiration: 0,
            }),
            &mut manager,
            &mut recorder,
        )
        .unwrap()
        .unwrap();
        assert_eq!(delta.add, vec![".AMD-C185", ".AMD-P185"]);
        assert_eq!(recorder.metrics().raw_records, 2);
        assert_eq!(recorder.metrics().normalized_events, 2);
        drop(recorder);
        let raw_records = journal::JournalReader::open(directory.path().join("raw.t6j"))
            .unwrap()
            .read_all()
            .unwrap();
        let normalized = journal::JournalReader::open(directory.path().join("normalized.t6j"))
            .unwrap()
            .read_all()
            .unwrap();
        assert_eq!(raw_records.len(), 2);
        assert_eq!(
            normalized
                .iter()
                .map(|record| record.record_type.as_str())
                .collect::<Vec<_>>(),
            vec!["UNDERLYING_QUOTE_SNAPSHOT", "BOUNDED_OPTION_CHAIN_SELECTED"]
        );
    }
}
