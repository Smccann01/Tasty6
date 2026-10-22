use crate::MarketSnapshot;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, VecDeque};
use tasty6_core::EventEnvelope;

const UI_PRICE_HISTORY_SECONDS: i64 = 600;
const UI_PRICE_HISTORY_MAX_SAMPLES: usize = 601;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplayUiProjection {
    pub provenance: UiProvenance,
    pub live_control: UiLiveControl,
    pub operating_context: UiOperatingContext,
    pub availability: UiAvailability,
    pub symbol: String,
    pub snapshot_id: String,
    pub prediction_id: Option<String>,
    pub decision_timestamp: DateTime<Utc>,
    pub horizon_minutes: Option<u32>,
    pub underlying_price: f64,
    pub model_up_probability: Option<f64>,
    pub confidence: Option<f64>,
    pub calibration_version: Option<String>,
    pub model_version: Option<String>,
    pub freshness_ms: u64,
    pub market_state: Option<String>,
    pub actual: Vec<UiPricePoint>,
    /// Causal, observed trade volume retained for Wave Chart rendering. This is internal
    /// projection evidence and is only emitted through the versioned `waveChart` contract.
    #[serde(default, skip_serializing)]
    pub volume_history: Vec<UiVolumePoint>,
    pub forecast: Vec<Value>,
    pub movers: Vec<UiMover>,
    #[serde(default)]
    pub option_chain: Vec<UiOptionReference>,
    pub contracts: Vec<Value>,
    pub spreads: Vec<Value>,
    /// Cross-strategy summaries produced from the same frozen `ScenarioSet` as contracts/spreads.
    /// The browser displays these values but never derives trade probabilities itself.
    #[serde(default)]
    pub strategy_opportunities: Vec<Value>,
    pub positions: Vec<UiPosition>,
    /// Optional read-only ensemble evidence supplied by the independent `TastyCast` sidecar.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tastycast: Option<Value>,
    /// Optional SIM/research-only Wave Trader evidence supplied by the independent sidecar.
    /// This object is display/research evidence and never grants broker-write authority.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wave_trader: Option<Value>,
    /// Versioned operator-facing Wave Chart contract assembled by the session engine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wave_chart: Option<Value>,
    /// Versioned causal gate between the underlying forecast and new trade-expression search.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forecast_acceptance: Option<Value>,
    /// Shadow-only forecast-to-structure compatibility evidence. This is observational until a
    /// separately qualified policy is promoted; absence never blocks full `ScenarioSet` evaluation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forecast_compatibility: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub research: Option<Value>,
    /// Research-only V4 Forecast Center. It cannot prune, rank, or authorize SIM/LIVE.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub v4_forecast_center: Option<Value>,
    /// Shadow structure identity from the served forecast. It cannot open expression search.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub structure_advice: Option<Value>,
    /// Causal 300s run detector. Absence is idle. It cannot authorize LIVE.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_state: Option<Value>,
    /// Allowlisted discovery tickers the operator may search. Not a recommendation list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discovery_universe: Option<Vec<String>>,
    /// Authoritative, read-only operating policy, decision funnel, and operator-state snapshot.
    /// The browser may render this object but cannot manufacture or alter its authority.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control_plane: Option<Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiOperatingContext {
    pub market_hours: String,
    pub execution_mode: String,
    pub broker_environment: String,
    pub connection_state: String,
    pub latency_ms: Option<f64>,
    pub latency_source: Option<String>,
    pub measured_at: Option<DateTime<Utc>>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiProvenance {
    pub data_state: String,
    pub label: String,
    pub generated_at: DateTime<Utc>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiLiveControl {
    pub broker_write_capability: String,
    pub gateway_state: String,
    pub arm_required: bool,
    pub arm_ttl_seconds: u32,
    pub arm_endpoint: Option<String>,
    pub gate_decision_id: Option<String>,
    pub order_fingerprint: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiAvailability {
    pub market_data: String,
    pub movers: String,
    pub prediction: String,
    pub options: String,
    pub spreads: String,
    pub positions: String,
    /// Distinguishes a running market/prediction observer from a process that can actually create,
    /// fill, and manage simulated orders. This is deliberately independent of `execution_mode`:
    /// `SIM` is a safety boundary, not proof that the simulated execution loop is attached.
    #[serde(default = "default_simulation_availability")]
    pub simulation: String,
}

/// One authoritative open position. Simulation and live positions share a display contract but
/// retain distinct identity and source fields so the UI can never blend the two populations.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiPosition {
    pub position_id: String,
    pub source: String,
    pub symbol: String,
    pub structure: String,
    pub quantity: f64,
    pub opened_at: DateTime<Utc>,
    pub entry_value: f64,
    pub mark_value: Option<f64>,
    pub unrealized_pnl: Option<f64>,
    pub max_loss: Option<f64>,
    pub target_value: Option<f64>,
    pub stop_value: Option<f64>,
    /// Soft scratch-review time. A losing position may remain open past this timestamp under the
    /// published policy while it waits for a stop, reversal, or the hard ceiling.
    pub exit_deadline: Option<DateTime<Utc>>,
    /// Unconditional maximum hold. Position management must flatten at or after this timestamp.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hard_exit_deadline: Option<DateTime<Utc>>,
    pub freshness_ms: Option<u64>,
    pub status: String,
    pub manager_action: String,
    pub exit_trigger: Option<String>,
    pub execution_instruction: String,
    pub return_on_risk: Option<f64>,
    pub policy_version: String,
    pub decision_at: Option<DateTime<Utc>>,
    pub reason_codes: Vec<String>,
    pub prediction_id: String,
    pub candidate_id: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub legs: Vec<UiPositionLeg>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mark_history: Vec<UiPositionMark>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probability_target_before_stop: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probability_stop_before_target: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probability_authority_level: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probability_updated_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loss_protection: Option<UiLossProtection>,
}

/// Auditable one-shot protection attached to a simulated position. Generation zero is the
/// original trade; generation one is its sole permitted reversal.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiLossProtection {
    pub policy_version: String,
    pub reversal_chain_id: String,
    pub generation: u8,
    pub maximum_reversals: u8,
    pub reversals_used: u8,
    pub state: String,
    pub opposite_direction: String,
    pub primed_candidate_id: String,
    pub primed_at: DateTime<Utc>,
    pub watch_return_on_risk: f64,
    pub trigger_return_on_risk: f64,
    pub latest_adverse_excursion_return_on_risk: Option<f64>,
    pub recovery_target_pnl: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiPositionLeg {
    pub contract_id: String,
    pub action: String,
    pub side: String,
    pub strike: f64,
    pub quantity: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub liquidation_value: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiPositionMark {
    pub at: DateTime<Utc>,
    pub mark_value: Option<f64>,
    pub unrealized_pnl: Option<f64>,
    pub return_on_risk: Option<f64>,
    pub underlying_price: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UiPricePoint {
    pub minute: f64,
    pub price: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiVolumePoint {
    pub minute: f64,
    pub volume: f64,
    pub relative_volume: f64,
    pub volume_velocity_z: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiMover {
    pub symbol: String,
    pub direction: String,
    pub rank: u32,
    pub previous_rank: u32,
    pub price: f64,
    pub change_percent: f64,
    pub model_up_probability: Option<f64>,
    pub freshness_ms: u64,
    pub sparkline: Vec<f64>,
    pub status: String,
    pub window_seconds: u32,
    #[serde(default)]
    pub rank_velocity: Option<i32>,
    #[serde(default)]
    pub rank_persistence: u32,
    #[serde(default)]
    pub spread_quality: Option<f64>,
    #[serde(default)]
    pub volume_ratio: Option<f64>,
    #[serde(default)]
    pub realized_volatility_change: Option<f64>,
}

/// Point-in-time option reference data captured from the broker chain. These rows are deliberately
/// separate from modeled contracts: a recorded strike may be displayed without implying that
/// expected value, Greeks, or a trade candidate are available.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiOptionReference {
    pub contract_id: String,
    pub side: String,
    pub strike: f64,
    pub expiration: String,
    pub captured_at: DateTime<Utc>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct MoverPoint {
    price: f64,
    absolute_return: f64,
    direction: String,
    rank: u32,
    previous_rank: u32,
    freshness_ms: u64,
    status: String,
    rank_velocity: Option<i32>,
    rank_persistence: u32,
    spread_quality: Option<f64>,
    volume_ratio: Option<f64>,
    realized_volatility_change: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct PredictionPoint {
    prediction_id: String,
    snapshot_id: String,
    decision_timestamp: DateTime<Utc>,
    horizon_seconds: u32,
    probability_up: f64,
    confidence: f64,
    calibration_version: String,
    model_version: String,
    forecast: Vec<Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReplayUiProjectionBuilder {
    symbol: String,
    prices: VecDeque<(DateTime<Utc>, f64)>,
    #[serde(default)]
    volumes: VecDeque<(DateTime<Utc>, f64)>,
    latest: Option<MarketSnapshot>,
    movers: BTreeMap<(String, u32), VecDeque<MoverPoint>>,
    mover_stream_attached: bool,
    prediction: Option<PredictionPoint>,
    prediction_stream_attached: bool,
    selected_model_version: String,
    selected_horizon_seconds: u32,
    option_chain: Vec<UiOptionReference>,
    option_chain_captured_at: Option<DateTime<Utc>>,
}

impl ReplayUiProjectionBuilder {
    #[must_use]
    pub fn new(symbol: impl Into<String>) -> Self {
        Self {
            symbol: symbol.into().to_ascii_uppercase(),
            prices: VecDeque::with_capacity(UI_PRICE_HISTORY_MAX_SAMPLES),
            volumes: VecDeque::with_capacity(UI_PRICE_HISTORY_MAX_SAMPLES),
            latest: None,
            movers: BTreeMap::new(),
            mover_stream_attached: false,
            prediction: None,
            prediction_stream_attached: false,
            selected_model_version: "FIXED_LOGISTIC_DIRECTION_V1".to_owned(),
            selected_horizon_seconds: 300,
            option_chain: Vec::new(),
            option_chain_captured_at: None,
        }
    }

    #[must_use]
    pub fn with_prediction_selection(
        mut self,
        model_version: impl Into<String>,
        horizon_seconds: u32,
    ) -> Self {
        self.selected_model_version = model_version.into();
        self.selected_horizon_seconds = horizon_seconds;
        self
    }

    pub fn apply(&mut self, event: &EventEnvelope, snapshot: &MarketSnapshot) {
        self.apply_option_chain(event);
        let price = if event.event_type == "MARKET_TRADE"
            && is_overnight_context(snapshot, event.decision_timestamp)
        {
            None
        } else {
            event_price(event, &self.symbol)
        };
        if let Some(price) = price {
            if self
                .prices
                .back()
                .is_some_and(|(at, _)| *at > event.decision_timestamp)
            {
                self.latest = Some(snapshot.clone());
                return;
            }
            // UI history is a time series, not a tick archive. Keep the latest
            // observation in each one-second bucket so a bursty quote feed cannot
            // consume the entire visible history window in a few seconds.
            if self
                .prices
                .back()
                .is_some_and(|(at, _)| at.timestamp() == event.decision_timestamp.timestamp())
            {
                let _ = self.prices.pop_back();
            }
            self.prices.push_back((event.decision_timestamp, price));
            if event.event_type == "MARKET_TRADE"
                && let Some(size) = event_trade_size(event, &self.symbol)
            {
                if self
                    .volumes
                    .back()
                    .is_some_and(|(at, _)| at.timestamp() == event.decision_timestamp.timestamp())
                {
                    if let Some((_, bucket_volume)) = self.volumes.back_mut() {
                        *bucket_volume += size;
                    }
                } else {
                    self.volumes.push_back((event.decision_timestamp, size));
                }
            }
            let retain_after =
                event.decision_timestamp - chrono::Duration::seconds(UI_PRICE_HISTORY_SECONDS);
            while self
                .prices
                .front()
                .is_some_and(|(at, _)| *at < retain_after)
            {
                let _ = self.prices.pop_front();
            }
            while self.prices.len() > UI_PRICE_HISTORY_MAX_SAMPLES {
                let _ = self.prices.pop_front();
            }
            while self
                .volumes
                .front()
                .is_some_and(|(at, _)| *at < retain_after)
            {
                let _ = self.volumes.pop_front();
            }
            while self.volumes.len() > UI_PRICE_HISTORY_MAX_SAMPLES {
                let _ = self.volumes.pop_front();
            }
        }
        self.latest = Some(snapshot.clone());
    }

    /// Refreshes shared market/session state without treating an unrelated symbol event as this
    /// projection's own price or option-chain observation.
    pub fn sync_snapshot(&mut self, snapshot: &MarketSnapshot) {
        self.latest = Some(snapshot.clone());
    }

    /// Releases the shared snapshot between publications.
    ///
    /// The continuous engine owns the authoritative latest snapshot. Keeping another `Arc` alias
    /// here while `SnapshotBuilder` applies the next market event would force `Arc::make_mut` to
    /// clone the complete symbol map on every tick. The engine reattaches the latest snapshot
    /// before finishing a projection, so releasing this cache does not discard UI evidence.
    pub fn release_snapshot(&mut self) {
        self.latest = None;
    }

    fn apply_option_chain(&mut self, event: &EventEnvelope) {
        if event.event_type != "BOUNDED_OPTION_CHAIN_SELECTED"
            || event.payload.get("underlying").and_then(Value::as_str) != Some(self.symbol.as_str())
            || self
                .option_chain_captured_at
                .is_some_and(|captured| captured > event.decision_timestamp)
        {
            return;
        }
        let Some(contracts) = event.payload.get("contracts").and_then(Value::as_array) else {
            return;
        };
        let references = contracts
            .iter()
            .filter_map(|contract| {
                let side = match contract.get("option-type").and_then(Value::as_str)? {
                    "C" => "CALL",
                    "P" => "PUT",
                    _ => return None,
                };
                let strike = contract.get("strike-price").and_then(|value| {
                    value
                        .as_str()
                        .and_then(|text| text.parse::<f64>().ok())
                        .or_else(|| number(value))
                })?;
                let contract_id = contract.get("symbol").and_then(Value::as_str)?;
                let expiration = contract.get("expiration-date").and_then(Value::as_str)?;
                (strike.is_finite() && strike > 0.0).then(|| UiOptionReference {
                    contract_id: contract_id.to_owned(),
                    side: side.to_owned(),
                    strike,
                    expiration: expiration.to_owned(),
                    captured_at: event.decision_timestamp,
                })
            })
            .collect::<Vec<_>>();
        if references.is_empty() {
            return;
        }
        self.option_chain = references;
        self.option_chain_captured_at = Some(event.decision_timestamp);
    }

    /// Adds one Build 3 mover observation without introducing a compile-time dependency from the
    /// replay boundary back to the mover engine.
    pub fn apply_mover(&mut self, event: &EventEnvelope) {
        self.mover_stream_attached = true;
        if event.event_type != "MOVER_OBSERVATION" {
            return;
        }
        let payload = &event.payload;
        let Some(symbol) = payload.get("symbol").and_then(Value::as_str) else {
            return;
        };
        let Some(window_seconds) = payload.pointer("/window/seconds").and_then(Value::as_u64)
        else {
            return;
        };
        let Ok(window_seconds) = u32::try_from(window_seconds) else {
            return;
        };
        let Some(price) = payload.get("price").and_then(number) else {
            return;
        };
        let status = payload
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("INELIGIBLE")
            .to_owned();
        let rank = payload
            .get("direction_rank")
            .or_else(|| payload.get("rank"))
            .and_then(Value::as_u64)
            .and_then(|value| u32::try_from(value).ok())
            .unwrap_or_default();
        let previous_rank = payload
            .get("previous_direction_rank")
            .or_else(|| payload.get("previous_rank"))
            .and_then(Value::as_u64)
            .and_then(|value| u32::try_from(value).ok())
            .unwrap_or(rank);
        let absolute_return = payload
            .get("absolute_return")
            .and_then(number)
            .unwrap_or_default();
        let point = MoverPoint {
            price,
            absolute_return,
            direction: payload
                .get("direction")
                .and_then(Value::as_str)
                .map_or_else(
                    || {
                        if absolute_return < 0.0 {
                            "DOWN".to_owned()
                        } else if absolute_return > 0.0 {
                            "UP".to_owned()
                        } else {
                            "FLAT".to_owned()
                        }
                    },
                    str::to_owned,
                ),
            rank,
            previous_rank,
            freshness_ms: payload
                .get("data_freshness_ms")
                .and_then(Value::as_u64)
                .unwrap_or_default(),
            status,
            rank_velocity: payload
                .get("direction_rank_velocity")
                .or_else(|| payload.get("rank_velocity"))
                .and_then(Value::as_i64)
                .and_then(|value| i32::try_from(value).ok()),
            rank_persistence: payload
                .get("rank_persistence")
                .and_then(Value::as_u64)
                .and_then(|value| u32::try_from(value).ok())
                .unwrap_or_default(),
            spread_quality: payload.get("spread_quality").and_then(number),
            volume_ratio: payload.get("volume_ratio").and_then(number),
            realized_volatility_change: payload.get("realized_volatility_change").and_then(number),
        };
        let history = self
            .movers
            .entry((symbol.to_ascii_uppercase(), window_seconds))
            .or_default();
        history.push_back(point);
        if history.len() > 60 {
            history.pop_front();
        }
    }

    /// Adds one immutable Build 4 prediction vintage. Only the configured model/horizon is selected
    /// for the operating chart; every other vintage remains preserved in the source journal.
    pub fn apply_prediction(&mut self, event: &EventEnvelope) {
        self.prediction_stream_attached = true;
        if event.event_type != "PREDICTION" {
            return;
        }
        let payload = &event.payload;
        if payload.get("symbol").and_then(Value::as_str) != Some(self.symbol.as_str())
            || payload.get("model_version").and_then(Value::as_str)
                != Some(self.selected_model_version.as_str())
            || payload.get("horizon_seconds").and_then(Value::as_u64)
                != Some(u64::from(self.selected_horizon_seconds))
        {
            return;
        }
        let Some(prediction_id) = payload.get("prediction_id").and_then(Value::as_str) else {
            return;
        };
        let Some(snapshot_id) = payload.get("snapshot_id").and_then(Value::as_str) else {
            return;
        };
        let Some(decision_timestamp) = payload
            .get("decision_timestamp")
            .and_then(Value::as_str)
            .and_then(|value| value.parse::<DateTime<Utc>>().ok())
        else {
            return;
        };
        let Some(probability_up) = payload.get("probability_up").and_then(number) else {
            return;
        };
        let Some(confidence) = payload.get("confidence").and_then(number) else {
            return;
        };
        let Some(calibration_version) = payload.get("calibration_version").and_then(Value::as_str)
        else {
            return;
        };
        let Some(model_version) = payload.get("model_version").and_then(Value::as_str) else {
            return;
        };
        let Some(forecast) = payload.get("forecast").and_then(Value::as_array) else {
            return;
        };
        if self
            .prediction
            .as_ref()
            .is_some_and(|prior| prior.decision_timestamp > decision_timestamp)
        {
            return;
        }
        self.prediction = Some(PredictionPoint {
            prediction_id: prediction_id.to_owned(),
            snapshot_id: snapshot_id.to_owned(),
            decision_timestamp,
            horizon_seconds: self.selected_horizon_seconds,
            probability_up,
            confidence,
            calibration_version: calibration_version.to_owned(),
            model_version: model_version.to_owned(),
            forecast: forecast.clone(),
        });
    }

    /// Completes a replay-only market projection. Option fields remain unavailable until their
    /// authoritative builds emit them; an attached Build 4 stream supplies immutable predictions.
    ///
    /// # Errors
    ///
    /// Returns an error when no snapshot or finite positive underlying price exists.
    #[allow(clippy::too_many_lines)]
    pub fn finish(self) -> Result<ReplayUiProjection, ProjectionError> {
        let latest = self.latest.ok_or(ProjectionError::NoSnapshots)?;
        let final_price = self
            .prices
            .back()
            .map(|(_, price)| *price)
            .or_else(|| snapshot_price(&latest, &self.symbol))
            .filter(|price| price.is_finite() && *price > 0.0)
            .ok_or(ProjectionError::NoUnderlyingPrice)?;
        let now = latest.as_of;
        let actual = if self.prices.is_empty() {
            vec![UiPricePoint {
                minute: 0.0,
                price: final_price,
            }]
        } else {
            self.prices
                .into_iter()
                .map(|(at, price)| {
                    let milliseconds = (at - now).num_milliseconds();
                    let bounded =
                        i32::try_from(milliseconds).unwrap_or(if milliseconds.is_negative() {
                            i32::MIN
                        } else {
                            i32::MAX
                        });
                    UiPricePoint {
                        minute: f64::from(bounded) / 60_000.0,
                        price,
                    }
                })
                .collect()
        };
        let volume_history = ui_volume_history(self.volumes, now);
        let regular_state = effective_regular_market_state(&latest, now);
        let overnight_permitted = latest
            .reference
            .get("UNDERLYING_TRADING_METADATA")
            .and_then(|value| value.pointer("/data/overnight-trading-permitted"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let market_state = regular_state.map(|state| {
            if overnight_permitted && state.eq_ignore_ascii_case("closed") {
                "Regular closed · Overnight eligible".to_owned()
            } else if overnight_permitted && !state.eq_ignore_ascii_case("open") {
                format!("{state} · Extended eligible")
            } else {
                state
            }
        });
        let movers = ui_movers(self.movers);
        let prediction = self.prediction;
        let prediction_available = prediction.is_some();
        let option_chain_available = !self.option_chain.is_empty();
        let mut availability = replay_availability(
            self.mover_stream_attached,
            self.prediction_stream_attached,
            prediction_available,
        );
        availability.options = if option_chain_available {
            "CHAIN_REFERENCE_ONLY".to_owned()
        } else {
            "OPTION_CHAIN_NOT_RECORDED".to_owned()
        };
        Ok(ReplayUiProjection {
            provenance: UiProvenance {
                data_state: "REPLAY".to_owned(),
                label: if prediction_available {
                    "Recorded market replay — unvalidated baseline forecast".to_owned()
                } else {
                    "Recorded market replay — predictions and options unavailable".to_owned()
                },
                generated_at: now,
            },
            live_control: UiLiveControl {
                broker_write_capability: "NONE".to_owned(),
                gateway_state: "UNAVAILABLE".to_owned(),
                arm_required: true,
                arm_ttl_seconds: 120,
                arm_endpoint: None,
                gate_decision_id: None,
                order_fingerprint: None,
            },
            operating_context: replay_operating_context(&latest),
            availability,
            symbol: self.symbol,
            snapshot_id: prediction.as_ref().map_or_else(
                || latest.snapshot_id.to_string(),
                |value| value.snapshot_id.clone(),
            ),
            prediction_id: prediction.as_ref().map(|value| value.prediction_id.clone()),
            decision_timestamp: prediction
                .as_ref()
                .map_or(now, |value| value.decision_timestamp),
            horizon_minutes: prediction.as_ref().map(|value| value.horizon_seconds / 60),
            underlying_price: final_price,
            model_up_probability: prediction.as_ref().map(|value| value.probability_up),
            confidence: prediction.as_ref().map(|value| value.confidence),
            calibration_version: prediction
                .as_ref()
                .map(|value| value.calibration_version.clone()),
            model_version: prediction.as_ref().map(|value| value.model_version.clone()),
            freshness_ms: 0,
            market_state,
            actual,
            volume_history,
            forecast: prediction.map_or_else(Vec::new, |value| value.forecast),
            movers,
            option_chain: self.option_chain,
            contracts: Vec::new(),
            spreads: Vec::new(),
            strategy_opportunities: Vec::new(),
            positions: Vec::new(),
            tastycast: None,
            wave_trader: None,
            wave_chart: None,
            forecast_acceptance: None,
            forecast_compatibility: None,
            research: None,
            v4_forecast_center: None,
            structure_advice: None,
            run_state: None,
            discovery_universe: None,
            control_plane: None,
        })
    }
}

fn replay_availability(
    mover_stream_attached: bool,
    prediction_stream_attached: bool,
    prediction_available: bool,
) -> UiAvailability {
    UiAvailability {
        market_data: "AVAILABLE".to_owned(),
        movers: if mover_stream_attached {
            "AVAILABLE".to_owned()
        } else {
            "AWAITING_BUILD_3".to_owned()
        },
        prediction: if prediction_available {
            "AVAILABLE_UNVALIDATED".to_owned()
        } else if prediction_stream_attached {
            "NO_MATCHING_PREDICTION".to_owned()
        } else {
            "AWAITING_BUILD_4".to_owned()
        },
        options: "OPTION_CHAIN_NOT_RECORDED".to_owned(),
        spreads: "AWAITING_BUILD_6".to_owned(),
        positions: "AWAITING_BUILD_8".to_owned(),
        simulation: "REPLAY_ONLY".to_owned(),
    }
}

fn default_simulation_availability() -> String {
    "UNSPECIFIED".to_owned()
}

fn replay_operating_context(snapshot: &MarketSnapshot) -> UiOperatingContext {
    UiOperatingContext {
        market_hours: if is_overnight_context(snapshot, snapshot.as_of) {
            "EXTENDED".to_owned()
        } else {
            "NORMAL".to_owned()
        },
        execution_mode: "SIM".to_owned(),
        broker_environment: "PROD".to_owned(),
        connection_state: "REPLAY".to_owned(),
        latency_ms: None,
        latency_source: None,
        measured_at: None,
    }
}

fn ui_movers(histories: BTreeMap<(String, u32), VecDeque<MoverPoint>>) -> Vec<UiMover> {
    let mut by_symbol = BTreeMap::<String, (u32, VecDeque<MoverPoint>)>::new();
    for ((symbol, window), history) in histories {
        if history.back().is_none_or(|point| {
            point.status == "INELIGIBLE"
                || point.rank == 0
                || point.rank > 10
                || point.direction == "FLAT"
        }) {
            continue;
        }
        let replace = by_symbol.get(&symbol).is_none_or(|(selected, _)| {
            mover_window_priority(window) < mover_window_priority(*selected)
        });
        if replace {
            by_symbol.insert(symbol, (window, history));
        }
    }
    let mut movers = by_symbol
        .into_iter()
        .filter_map(|(symbol, (window_seconds, history))| {
            let latest = history.back()?;
            Some(UiMover {
                symbol,
                direction: latest.direction.clone(),
                rank: latest.rank,
                previous_rank: latest.previous_rank,
                price: latest.price,
                change_percent: latest.absolute_return * 100.0,
                model_up_probability: None,
                freshness_ms: latest.freshness_ms,
                sparkline: normalized_sparkline(&history),
                status: latest.status.clone(),
                window_seconds,
                rank_velocity: latest.rank_velocity,
                rank_persistence: latest.rank_persistence,
                spread_quality: latest.spread_quality,
                volume_ratio: latest.volume_ratio,
                realized_volatility_change: latest.realized_volatility_change,
            })
        })
        .collect::<Vec<_>>();
    movers.sort_by_key(|mover| {
        (
            match mover.direction.as_str() {
                "UP" => 0,
                "DOWN" => 1,
                _ => 2,
            },
            mover.rank,
            mover.symbol.clone(),
        )
    });
    movers
}

const fn mover_window_priority(window_seconds: u32) -> u8 {
    match window_seconds {
        23_400 => 0,
        300 => 1,
        _ => 2,
    }
}

fn normalized_sparkline(history: &VecDeque<MoverPoint>) -> Vec<f64> {
    let minimum = history
        .iter()
        .map(|point| point.price)
        .fold(f64::INFINITY, f64::min);
    let maximum = history
        .iter()
        .map(|point| point.price)
        .fold(f64::NEG_INFINITY, f64::max);
    if (maximum - minimum).abs() < f64::EPSILON {
        return vec![8.0; history.len().max(2)];
    }
    history
        .iter()
        .map(|point| 4.0 + (point.price - minimum) / (maximum - minimum) * 12.0)
        .collect()
}

fn event_price(event: &EventEnvelope, symbol: &str) -> Option<f64> {
    if event.payload.get("symbol")?.as_str()? != symbol {
        return None;
    }
    let fields = event.payload.get("fields")?;
    match event.event_type.as_str() {
        "MARKET_TRADE" => number(fields.get("price")?),
        "MARKET_QUOTE" => {
            let bid = number(fields.get("bidPrice")?)?;
            let ask = number(fields.get("askPrice")?)?;
            (bid > 0.0 && ask >= bid).then(|| f64::midpoint(bid, ask))
        }
        _ => None,
    }
}

fn event_trade_size(event: &EventEnvelope, symbol: &str) -> Option<f64> {
    if event.payload.get("symbol")?.as_str()? != symbol || event.event_type != "MARKET_TRADE" {
        return None;
    }
    let fields = event.payload.get("fields")?;
    ["size", "lastSize", "quantity"]
        .into_iter()
        .find_map(|field| fields.get(field).and_then(number))
        .filter(|size| size.is_finite() && *size > 0.0)
}

#[allow(clippy::cast_precision_loss)]
fn ui_volume_history(
    volumes: VecDeque<(DateTime<Utc>, f64)>,
    now: DateTime<Utc>,
) -> Vec<UiVolumePoint> {
    let mut prior_volumes = Vec::<f64>::with_capacity(volumes.len());
    let mut prior_deltas = Vec::<f64>::with_capacity(volumes.len());
    let mut previous = None;
    volumes
        .into_iter()
        .map(|(at, volume)| {
            let baseline = if prior_volumes.is_empty() {
                volume
            } else {
                prior_volumes.iter().sum::<f64>() / prior_volumes.len() as f64
            };
            let relative_volume = if baseline > 0.0 {
                volume / baseline
            } else {
                1.0
            };
            let delta = previous.map_or(0.0, |last| volume - last);
            let volume_velocity_z = if prior_deltas.len() < 2 {
                0.0
            } else {
                let mean = prior_deltas.iter().sum::<f64>() / prior_deltas.len() as f64;
                let variance = prior_deltas
                    .iter()
                    .map(|sample| (sample - mean).powi(2))
                    .sum::<f64>()
                    / prior_deltas.len() as f64;
                let standard_deviation = variance.sqrt();
                if standard_deviation > f64::EPSILON {
                    (delta - mean) / standard_deviation
                } else {
                    0.0
                }
            };
            prior_volumes.push(volume);
            prior_deltas.push(delta);
            previous = Some(volume);
            UiVolumePoint {
                minute: (at - now).num_milliseconds() as f64 / 60_000.0,
                volume,
                relative_volume,
                volume_velocity_z,
            }
        })
        .collect()
}

fn snapshot_price(snapshot: &MarketSnapshot, symbol: &str) -> Option<f64> {
    snapshot
        .symbols
        .get(symbol)
        .and_then(|state| state.trade.as_ref())
        .and_then(|trade| trade.pointer("/fields/price"))
        .and_then(number)
        .or_else(|| {
            let quote = snapshot.reference.get("UNDERLYING_QUOTE_SNAPSHOT")?;
            ["last-ext", "mark", "last", "mid"]
                .into_iter()
                .find_map(|field| {
                    quote
                        .pointer(&format!("/data/items/0/{field}"))
                        .and_then(number)
                })
        })
}

fn is_overnight_context(snapshot: &MarketSnapshot, at: DateTime<Utc>) -> bool {
    effective_regular_market_state(snapshot, at)
        .is_some_and(|state| !state.eq_ignore_ascii_case("open"))
        && snapshot
            .reference
            .get("UNDERLYING_TRADING_METADATA")
            .and_then(|value| value.pointer("/data/overnight-trading-permitted"))
            .and_then(Value::as_bool)
            .unwrap_or(false)
}

/// Resolves regular-session phase at an event timestamp from the broker schedule captured in the
/// immutable session reference. This prevents a startup label such as `Pre-market` from remaining
/// authoritative after the recorded clock crosses `open-at`.
#[must_use]
pub fn effective_regular_market_state(
    snapshot: &MarketSnapshot,
    at: DateTime<Utc>,
) -> Option<String> {
    let data = snapshot
        .reference
        .get("EQUITY_SESSION_STATE")?
        .get("data")?;
    let parse = |field: &str| {
        data.get(field)
            .and_then(Value::as_str)
            .and_then(|value| DateTime::parse_from_rfc3339(value).ok())
            .map(|value| value.with_timezone(&Utc))
    };
    if let (Some(open), Some(close)) = (parse("open-at"), parse("close-at")) {
        if at >= open && at < close {
            return Some("Open".to_owned());
        }
        if parse("start-at").is_some_and(|start| at >= start && at < open) {
            return Some("Pre-market".to_owned());
        }
        if parse("close-at-ext").is_some_and(|close_ext| at >= close && at < close_ext) {
            return Some("Post-market".to_owned());
        }
        return Some("Closed".to_owned());
    }
    data.get("state").and_then(Value::as_str).map(str::to_owned)
}

fn number(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str().and_then(|text| text.parse::<f64>().ok()))
        .filter(|value| value.is_finite())
}

#[derive(Debug, thiserror::Error, Eq, PartialEq)]
pub enum ProjectionError {
    #[error("replay projection requires at least one snapshot")]
    NoSnapshots,
    #[error("replay projection could not determine a finite positive underlying price")]
    NoUnderlyingPrice,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SnapshotBuilder;
    use chrono::TimeZone;
    use tasty6_core::{
        CURRENT_SCHEMA_VERSION, ConfigHash, DerivedOrigin, EventId, Origin, SessionId,
    };

    #[test]
    fn replay_projection_never_invents_predictions_or_contracts() {
        let id = EventId::derived("projection-event");
        let event = EventEnvelope {
            event_id: id,
            event_type: "MARKET_TRADE".to_owned(),
            schema_version: CURRENT_SCHEMA_VERSION,
            session_id: SessionId::derived("projection-session"),
            causation_id: None,
            correlation_id: id,
            origin: Origin::Derived(DerivedOrigin {
                producer_component: "test".to_owned(),
                producer_sequence: 1,
            }),
            decision_timestamp: Utc.with_ymd_and_hms(2026, 9, 15, 14, 0, 0).unwrap(),
            config_hash: ConfigHash("a".repeat(64)),
            code_version: "test".to_owned(),
            payload: serde_json::json!({
                "symbol":"SPY",
                "fields":{"price":650.25}
            }),
        };
        let snapshot = SnapshotBuilder::default().apply(&event).unwrap();
        let mut builder = ReplayUiProjectionBuilder::new("SPY");
        builder.apply(&event, &snapshot);
        let mut mover = event.clone();
        mover.event_id = EventId::derived("projection-mover");
        mover.event_type = "MOVER_OBSERVATION".to_owned();
        mover.payload = serde_json::json!({
            "symbol":"SPY",
            "window":{"name":"5m","seconds":300},
            "price":650.25,
            "absolute_return":0.012,
            "rank":1,
            "previous_rank":2,
            "data_freshness_ms":20,
            "status":"MOVER"
        });
        builder.apply_mover(&mover);
        let projection = builder.finish().unwrap();
        assert_eq!(projection.provenance.data_state, "REPLAY");
        assert!((projection.underlying_price - 650.25).abs() < f64::EPSILON);
        assert!(projection.prediction_id.is_none());
        assert!(projection.forecast.is_empty());
        assert!(projection.option_chain.is_empty());
        assert!(projection.contracts.is_empty());
        assert!(projection.spreads.is_empty());
        assert!(projection.positions.is_empty());
        assert_eq!(projection.operating_context.execution_mode, "SIM");
        assert_eq!(projection.operating_context.connection_state, "REPLAY");
        assert_eq!(projection.availability.movers, "AVAILABLE");
        assert_eq!(projection.availability.positions, "AWAITING_BUILD_8");
        assert_eq!(projection.movers.len(), 1);
        assert!(projection.movers[0].model_up_probability.is_none());
    }

    #[test]
    fn projection_retains_a_bounded_ten_minute_one_hertz_price_window() {
        let mut builder = ReplayUiProjectionBuilder::new("SPY");
        let mut snapshots = SnapshotBuilder::default();
        let start = Utc.with_ymd_and_hms(2026, 9, 17, 14, 0, 0).unwrap();
        for second in 0_u32..=660 {
            let event_id = EventId::derived(&format!("ui-history-{second}"));
            let event = EventEnvelope {
                event_id,
                event_type: "MARKET_TRADE".to_owned(),
                schema_version: CURRENT_SCHEMA_VERSION,
                session_id: SessionId::derived("ui-history-session"),
                causation_id: None,
                correlation_id: event_id,
                origin: Origin::Derived(DerivedOrigin {
                    producer_component: "test".to_owned(),
                    producer_sequence: u64::from(second),
                }),
                decision_timestamp: start + chrono::Duration::seconds(i64::from(second)),
                config_hash: ConfigHash("a".repeat(64)),
                code_version: "test".to_owned(),
                payload: serde_json::json!({
                    "symbol":"SPY",
                    "fields":{"price":650.0 + f64::from(second) / 100.0, "size": 100.0 + f64::from(second)}
                }),
            };
            let snapshot = snapshots.apply(&event).unwrap();
            builder.apply(&event, &snapshot);
        }

        let projection = builder.finish().unwrap();
        assert_eq!(projection.actual.len(), UI_PRICE_HISTORY_MAX_SAMPLES);
        assert_eq!(
            projection.volume_history.len(),
            UI_PRICE_HISTORY_MAX_SAMPLES
        );
        assert!((projection.actual[0].minute + 10.0).abs() < f64::EPSILON);
        assert!(projection.actual.last().unwrap().minute.abs() < f64::EPSILON);
        assert!((projection.volume_history[0].minute + 10.0).abs() < f64::EPSILON);
        assert!(
            projection
                .volume_history
                .iter()
                .all(|point| point.volume > 0.0
                    && point.relative_volume.is_finite()
                    && point.volume_velocity_z.is_finite())
        );
    }

    #[test]
    fn projection_exposes_captured_strikes_without_inventing_option_models() {
        let id = EventId::derived("option-reference-market");
        let at = Utc.with_ymd_and_hms(2026, 9, 16, 14, 0, 0).unwrap();
        let market = EventEnvelope {
            event_id: id,
            event_type: "MARKET_TRADE".to_owned(),
            schema_version: CURRENT_SCHEMA_VERSION,
            session_id: SessionId::derived("option-reference-session"),
            causation_id: None,
            correlation_id: id,
            origin: Origin::Derived(DerivedOrigin {
                producer_component: "test".to_owned(),
                producer_sequence: 1,
            }),
            decision_timestamp: at,
            config_hash: ConfigHash("a".repeat(64)),
            code_version: "test".to_owned(),
            payload: serde_json::json!({"symbol":"ARM","fields":{"price":246.25}}),
        };
        let snapshot = SnapshotBuilder::default().apply(&market).unwrap();
        let mut builder = ReplayUiProjectionBuilder::new("ARM");
        builder.apply(&market, &snapshot);
        let mut chain = market.clone();
        chain.event_id = EventId::derived("option-reference-chain");
        chain.event_type = "BOUNDED_OPTION_CHAIN_SELECTED".to_owned();
        chain.payload = serde_json::json!({
            "underlying":"ARM",
            "contracts":[
                {"symbol":"ARM  261016C00245000","option-type":"C","strike-price":"245.0","expiration-date":"2026-10-16"},
                {"symbol":"ARM  261016P00245000","option-type":"P","strike-price":"245.0","expiration-date":"2026-10-16"}
            ]
        });
        builder.apply(&chain, &snapshot);

        let projection = builder.finish().unwrap();
        assert_eq!(projection.option_chain.len(), 2);
        assert!((projection.option_chain[0].strike - 245.0).abs() < f64::EPSILON);
        assert_eq!(projection.option_chain[0].side, "CALL");
        assert_eq!(projection.availability.options, "CHAIN_REFERENCE_ONLY");
        assert!(projection.contracts.is_empty());
    }

    #[test]
    fn recorded_schedule_advances_a_cached_premarket_label_to_open() {
        let at = Utc.with_ymd_and_hms(2026, 9, 16, 16, 0, 0).unwrap();
        let mut snapshot = MarketSnapshot {
            snapshot_id: tasty6_core::SnapshotId::derived("scheduled-state"),
            session_id: SessionId::derived("scheduled-session"),
            snapshot_sequence: 1,
            triggering_event_id: EventId::derived("scheduled-event"),
            as_of: at,
            symbols: std::sync::Arc::new(BTreeMap::new()),
            reference: std::sync::Arc::new(BTreeMap::new()),
            data_health: None,
        };
        std::sync::Arc::make_mut(&mut snapshot.reference).insert(
            "EQUITY_SESSION_STATE".to_owned(),
            serde_json::json!({"data": {
                "state": "Pre-market",
                "start-at": "2026-09-16T12:15:00Z",
                "open-at": "2026-09-16T13:30:00Z",
                "close-at": "2026-09-16T20:00:00Z",
                "close-at-ext": "2026-09-17T00:00:00Z"
            }}),
        );
        assert_eq!(
            effective_regular_market_state(&snapshot, at).as_deref(),
            Some("Open")
        );
        assert_eq!(
            effective_regular_market_state(
                &snapshot,
                Utc.with_ymd_and_hms(2026, 9, 16, 21, 0, 0).unwrap()
            )
            .as_deref(),
            Some("Post-market")
        );
    }

    #[test]
    fn attached_prediction_stream_opens_only_the_selected_forecast_vintage() {
        let id = EventId::derived("prediction-projection-market");
        let at = Utc.with_ymd_and_hms(2026, 9, 15, 14, 0, 0).unwrap();
        let event = EventEnvelope {
            event_id: id,
            event_type: "MARKET_TRADE".to_owned(),
            schema_version: CURRENT_SCHEMA_VERSION,
            session_id: SessionId::derived("prediction-projection-session"),
            causation_id: None,
            correlation_id: id,
            origin: Origin::Derived(DerivedOrigin {
                producer_component: "test".to_owned(),
                producer_sequence: 1,
            }),
            decision_timestamp: at,
            config_hash: ConfigHash("a".repeat(64)),
            code_version: "test".to_owned(),
            payload: serde_json::json!({"symbol":"SPY","fields":{"price":650.25}}),
        };
        let snapshot = SnapshotBuilder::default().apply(&event).unwrap();
        let mut builder = ReplayUiProjectionBuilder::new("SPY")
            .with_prediction_selection("FIXED_LOGISTIC_DIRECTION_V1", 300);
        builder.apply(&event, &snapshot);
        let mut prediction = event.clone();
        prediction.event_id = EventId::derived("prediction-projection-forecast");
        prediction.event_type = "PREDICTION".to_owned();
        prediction.payload = serde_json::json!({
            "prediction_id":"11111111-1111-5111-8111-111111111111",
            "snapshot_id":snapshot.snapshot_id.to_string(),
            "symbol":"SPY",
            "decision_timestamp":at,
            "horizon_seconds":300,
            "probability_up":0.62,
            "confidence":0.24,
            "calibration_version":"UNCALIBRATED_BUILD4_BASELINE_V1",
            "model_version":"FIXED_LOGISTIC_DIRECTION_V1",
            "forecast":[
                {"minute":0.0,"p10":650.25,"p25":650.25,"p50":650.25,"p75":650.25,"p90":650.25},
                {"minute":5.0,"p10":648.0,"p25":649.0,"p50":651.0,"p75":652.0,"p90":653.0}
            ]
        });
        builder.apply_prediction(&prediction);
        let projection = builder.finish().unwrap();
        assert_eq!(projection.availability.prediction, "AVAILABLE_UNVALIDATED");
        assert_eq!(projection.forecast.len(), 2);
        assert_eq!(projection.horizon_minutes, Some(5));
        assert_eq!(projection.model_up_probability, Some(0.62));
        assert!(projection.contracts.is_empty());
        assert_eq!(
            projection.provenance.label,
            "Recorded market replay — unvalidated baseline forecast"
        );
    }

    #[test]
    fn overnight_projection_excludes_cached_regular_trade_from_quote_path() {
        let mut builder = ReplayUiProjectionBuilder::new("SPY");
        let mut snapshots = SnapshotBuilder::default();
        let events = [
            (
                "EQUITY_SESSION_STATE",
                serde_json::json!({"data":{"state":"Closed"}}),
            ),
            (
                "UNDERLYING_TRADING_METADATA",
                serde_json::json!({"data":{"overnight-trading-permitted":true}}),
            ),
            (
                "MARKET_QUOTE",
                serde_json::json!({
                    "symbol":"SPY",
                    "fields":{"bidPrice":759.4,"askPrice":759.5}
                }),
            ),
            (
                "MARKET_TRADE",
                serde_json::json!({"symbol":"SPY","fields":{"price":757.38}}),
            ),
        ];
        for (index, (event_type, payload)) in events.into_iter().enumerate() {
            let event_id = EventId::derived(&format!("overnight-{index}"));
            let event = EventEnvelope {
                event_id,
                event_type: event_type.to_owned(),
                schema_version: CURRENT_SCHEMA_VERSION,
                session_id: SessionId::derived("overnight-session"),
                causation_id: None,
                correlation_id: event_id,
                origin: Origin::Derived(DerivedOrigin {
                    producer_component: "test".to_owned(),
                    producer_sequence: u64::try_from(index).unwrap(),
                }),
                decision_timestamp: Utc
                    .with_ymd_and_hms(2026, 9, 16, 3, 0, u32::try_from(index).unwrap())
                    .unwrap(),
                config_hash: ConfigHash("a".repeat(64)),
                code_version: "test".to_owned(),
                payload,
            };
            let snapshot = snapshots.apply(&event).unwrap();
            builder.apply(&event, &snapshot);
        }

        let projection = builder.finish().unwrap();
        assert_eq!(
            projection.market_state.as_deref(),
            Some("Regular closed · Overnight eligible")
        );
        assert_eq!(projection.operating_context.market_hours, "EXTENDED");
        assert_eq!(projection.actual.len(), 1);
        assert!((projection.actual[0].price - 759.45).abs() < f64::EPSILON);
    }

    #[test]
    fn daily_mover_rail_prefers_session_direction_over_intraday_direction() {
        let point = |direction: &str, rank: u32| {
            VecDeque::from([MoverPoint {
                price: 100.0,
                absolute_return: if direction == "UP" { 0.02 } else { -0.02 },
                direction: direction.to_owned(),
                rank,
                previous_rank: rank,
                freshness_ms: 0,
                status: "MOVER".to_owned(),
                rank_velocity: None,
                rank_persistence: 0,
                spread_quality: None,
                volume_ratio: None,
                realized_volatility_change: None,
            }])
        };
        let histories = BTreeMap::from([
            (("AMD".to_owned(), 300), point("DOWN", 1)),
            (("AMD".to_owned(), 23_400), point("UP", 2)),
        ]);

        let movers = ui_movers(histories);

        assert_eq!(movers.len(), 1);
        assert_eq!(movers[0].direction, "UP");
        assert_eq!(movers[0].rank, 2);
        assert_eq!(movers[0].window_seconds, 23_400);
    }
}
