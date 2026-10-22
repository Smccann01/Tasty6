//! Deterministic simulated exchange driven by authoritative market quotes.

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use tasty6_core::{
    CandidateId, EventId, ExecutionAttemptId, MoverObservationId, OrderState, PredictionId,
    SimulationFillId, SimulationOrderId, SnapshotId, valid_order_transition,
};
use tasty6_options::{LegSide, PriceEffect, SpreadCandidate};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SimPriceEffect {
    Debit,
    Credit,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SimLegAction {
    Buy,
    Sell,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct SimOrderLeg {
    pub symbol: String,
    pub action: SimLegAction,
    pub ratio: u32,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct SimOrderRequest {
    pub order_id: SimulationOrderId,
    pub execution_attempt_id: ExecutionAttemptId,
    pub candidate_id: CandidateId,
    pub prediction_id: PredictionId,
    pub mover_observation_id: MoverObservationId,
    pub snapshot_id: SnapshotId,
    pub created_at: DateTime<Utc>,
    pub quantity: u32,
    pub multiplier: u32,
    pub price_effect: SimPriceEffect,
    /// Positive price magnitude per spread unit.
    pub limit_price_micros: i64,
    pub time_in_force_ms: u64,
    pub legs: Vec<SimOrderLeg>,
    pub fill_policy_version: String,
    pub cost_policy_version: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct SimFillPolicy {
    pub policy_version: String,
    pub acknowledgement_latency_ms: u64,
    pub minimum_fill_latency_ms: u64,
    pub maximum_quote_age_ms: u64,
    pub slippage_micros_per_leg: i64,
    pub commission_micros_per_contract: i64,
    pub fixed_order_fee_micros: i64,
    pub liquidity_participation_bps: u32,
    pub maximum_units_per_quote: u32,
    pub maximum_order_quantity: u32,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct SimMarketQuote {
    pub symbol: String,
    pub bid_micros: i64,
    pub ask_micros: i64,
    pub bid_size: u32,
    pub ask_size: u32,
    pub source_timestamp: DateTime<Utc>,
    pub received_at: DateTime<Utc>,
    pub authority: String,
    pub timestamp_basis: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct SimLegFill {
    pub symbol: String,
    pub action: SimLegAction,
    pub ratio: u32,
    pub price_micros: i64,
    pub quote_source_timestamp: DateTime<Utc>,
    pub quote_received_at: DateTime<Utc>,
    pub quote_timestamp_basis: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct SimFill {
    pub fill_id: SimulationFillId,
    pub quantity: u32,
    pub net_price_micros: i64,
    pub commission_and_fees_micros: i64,
    pub signed_cash_flow_micros: i64,
    pub quote_revision: u64,
    pub legs: Vec<SimLegFill>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct SimExecutionEvent {
    pub event_id: EventId,
    pub execution_attempt_id: ExecutionAttemptId,
    pub order_id: SimulationOrderId,
    pub candidate_id: CandidateId,
    pub prediction_id: PredictionId,
    pub mover_observation_id: MoverObservationId,
    pub snapshot_id: SnapshotId,
    pub occurred_at: DateTime<Utc>,
    pub prior_state: Option<OrderState>,
    pub state: OrderState,
    pub order_quantity: u32,
    pub cumulative_filled_quantity: u32,
    pub fill_policy_version: String,
    pub cost_policy_version: String,
    pub venue: String,
    pub reason_codes: Vec<String>,
    pub fill: Option<SimFill>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ReconstructedExecution {
    pub order_id: SimulationOrderId,
    pub execution_attempt_id: ExecutionAttemptId,
    pub candidate_id: CandidateId,
    pub prediction_id: PredictionId,
    pub mover_observation_id: MoverObservationId,
    pub snapshot_id: SnapshotId,
    pub state: OrderState,
    pub order_quantity: u32,
    pub filled_quantity: u32,
    pub event_count: u32,
    pub fill_count: u32,
    pub signed_cash_flow_micros: i64,
    pub commission_and_fees_micros: i64,
    pub fill_event_ids: Vec<EventId>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
struct OrderRecord {
    request: SimOrderRequest,
    state: OrderState,
    filled_quantity: u32,
    next_event_sequence: u64,
    last_fill_revision: u64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct SimExchange {
    policy: SimFillPolicy,
    quotes: BTreeMap<String, SimMarketQuote>,
    orders: BTreeMap<SimulationOrderId, OrderRecord>,
    active_orders: BTreeSet<SimulationOrderId>,
    quote_revision: u64,
    last_clock: Option<DateTime<Utc>>,
}

/// Converts one atomic Build 6 spread candidate into one atomic simulated order while preserving
/// prediction, snapshot, candidate, mover, fill-policy, and cost-policy lineage.
#[must_use]
pub fn spread_order_request(
    candidate: &SpreadCandidate,
    mover_observation_id: MoverObservationId,
    created_at: DateTime<Utc>,
    quantity: u32,
    limit_price_micros: i64,
    time_in_force_ms: u64,
    fill_policy_version: &str,
) -> SimOrderRequest {
    let key = format!(
        "{}/{}/{created_at}/{quantity}/{limit_price_micros}/{fill_policy_version}",
        candidate.candidate_id, candidate.snapshot_id
    );
    let legs = candidate
        .legs
        .iter()
        .map(|leg| SimOrderLeg {
            symbol: leg.symbol.clone(),
            action: match leg.side {
                LegSide::Long => SimLegAction::Buy,
                LegSide::Short => SimLegAction::Sell,
            },
            ratio: leg.quantity,
        })
        .collect();
    SimOrderRequest {
        order_id: SimulationOrderId::derived(&format!("sim-order/{key}")),
        execution_attempt_id: ExecutionAttemptId::derived(&format!("sim-attempt/{key}")),
        candidate_id: candidate.candidate_id,
        prediction_id: candidate.prediction_id,
        mover_observation_id,
        snapshot_id: candidate.snapshot_id,
        created_at,
        quantity,
        multiplier: candidate.multiplier,
        price_effect: match candidate.price_effect {
            PriceEffect::Debit => SimPriceEffect::Debit,
            PriceEffect::Credit => SimPriceEffect::Credit,
        },
        limit_price_micros,
        time_in_force_ms,
        legs,
        fill_policy_version: fill_policy_version.to_owned(),
        cost_policy_version: candidate.cost_policy_version.clone(),
    }
}

impl SimExchange {
    /// Creates a simulated exchange with immutable fill and cost assumptions.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid latency, liquidity, fee, or capacity bounds.
    pub fn new(policy: SimFillPolicy) -> Result<Self, SimExchangeError> {
        validate_policy(&policy)?;
        Ok(Self {
            policy,
            quotes: BTreeMap::new(),
            orders: BTreeMap::new(),
            active_orders: BTreeSet::new(),
            quote_revision: 0,
            last_clock: None,
        })
    }

    /// Creates and submits an order. Policy-limit failures are persisted as `REJECTED` execution
    /// events rather than disappearing as input errors.
    ///
    /// # Errors
    ///
    /// Returns an error for malformed identity/lineage, duplicates, or backward exchange time.
    pub fn submit(
        &mut self,
        request: SimOrderRequest,
    ) -> Result<Vec<SimExecutionEvent>, SimExchangeError> {
        validate_request_identity(&request)?;
        self.advance_clock(request.created_at)?;
        if self.orders.contains_key(&request.order_id) {
            return Err(SimExchangeError::DuplicateOrder);
        }
        let rejected = rejection_reasons(&request, &self.policy);
        let mut record = OrderRecord {
            request,
            state: OrderState::Created,
            filled_quantity: 0,
            next_event_sequence: 0,
            last_fill_revision: 0,
        };
        let mut events = vec![record.event(
            None,
            OrderState::Created,
            record.request.created_at,
            vec!["ORDER_CREATED".to_owned()],
            None,
        )];
        if rejected.is_empty() {
            events.push(record.transition(
                OrderState::Submitted,
                record.request.created_at,
                vec!["ORDER_SUBMITTED".to_owned()],
                None,
            )?);
        } else {
            events.push(record.transition(
                OrderState::Rejected,
                record.request.created_at,
                rejected,
                None,
            )?);
        }
        let order_id = record.request.order_id;
        if !terminal(record.state) {
            self.active_orders.insert(order_id);
        }
        self.orders.insert(order_id, record);
        Ok(events)
    }

    /// Applies one authoritative market quote and evaluates every eligible simulated order.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid quotes, backward exchange time, or accounting overflow.
    pub fn on_quote(
        &mut self,
        quote: SimMarketQuote,
    ) -> Result<Vec<SimExecutionEvent>, SimExchangeError> {
        validate_quote(&quote)?;
        let received_at = quote.received_at;
        self.advance_clock(received_at)?;
        self.quote_revision = self.quote_revision.saturating_add(1);
        self.quotes.insert(quote.symbol.clone(), quote);
        self.process(received_at)
    }

    /// Advances acknowledgement/expiry timers even when the event is not an option quote.
    ///
    /// # Errors
    ///
    /// Returns an error for backward exchange time or accounting overflow.
    pub fn advance_time(
        &mut self,
        at: DateTime<Utc>,
    ) -> Result<Vec<SimExecutionEvent>, SimExchangeError> {
        self.advance_clock(at)?;
        self.process(at)
    }

    /// Cancels the unfilled remainder of an active order.
    ///
    /// # Errors
    ///
    /// Returns an error for unknown/terminal orders or backward exchange time.
    pub fn cancel(
        &mut self,
        order_id: SimulationOrderId,
        at: DateTime<Utc>,
    ) -> Result<Vec<SimExecutionEvent>, SimExchangeError> {
        self.advance_clock(at)?;
        let record = self
            .orders
            .get_mut(&order_id)
            .ok_or(SimExchangeError::UnknownOrder)?;
        if !matches!(
            record.state,
            OrderState::Submitted | OrderState::Acknowledged | OrderState::PartiallyFilled
        ) {
            return Err(SimExchangeError::TerminalOrder);
        }
        let pending = record.transition(
            OrderState::CancelPending,
            at,
            vec!["CANCEL_REQUESTED".to_owned()],
            None,
        )?;
        let cancelled = record.transition(
            OrderState::Cancelled,
            at,
            vec!["UNFILLED_REMAINDER_CANCELLED".to_owned()],
            None,
        )?;
        self.active_orders.remove(&order_id);
        Ok(vec![pending, cancelled])
    }

    fn process(&mut self, at: DateTime<Utc>) -> Result<Vec<SimExecutionEvent>, SimExchangeError> {
        let mut events = Vec::new();
        let active_order_ids = self.active_orders.iter().copied().collect::<Vec<_>>();
        let mut completed = Vec::new();
        for order_id in active_order_ids {
            let record = self
                .orders
                .get_mut(&order_id)
                .expect("active simulated order must have a durable order record");
            let acknowledge_at = add_milliseconds(
                record.request.created_at,
                self.policy.acknowledgement_latency_ms,
            )?;
            let fill_at = add_milliseconds(
                record.request.created_at,
                self.policy
                    .acknowledgement_latency_ms
                    .saturating_add(self.policy.minimum_fill_latency_ms),
            )?;
            let expire_at =
                add_milliseconds(record.request.created_at, record.request.time_in_force_ms)?;
            if record.state == OrderState::Submitted
                && at >= acknowledge_at
                && acknowledge_at < expire_at
            {
                events.push(record.transition(
                    OrderState::Acknowledged,
                    acknowledge_at,
                    vec!["ORDER_ACKNOWLEDGED_AFTER_MODELED_LATENCY".to_owned()],
                    None,
                )?);
            }
            if at >= expire_at && !terminal(record.state) {
                events.push(record.transition(
                    OrderState::Expired,
                    expire_at,
                    vec!["TIME_IN_FORCE_EXPIRED".to_owned()],
                    None,
                )?);
                completed.push(order_id);
                continue;
            }
            if at < fill_at
                || !matches!(
                    record.state,
                    OrderState::Acknowledged | OrderState::PartiallyFilled
                )
                || record.last_fill_revision == self.quote_revision
            {
                continue;
            }
            let Some(fill) = model_fill(
                &record.request,
                record.filled_quantity,
                &self.policy,
                &self.quotes,
                at,
                self.quote_revision,
                record.next_event_sequence,
            )?
            else {
                continue;
            };
            record.filled_quantity = record
                .filled_quantity
                .checked_add(fill.quantity)
                .ok_or(SimExchangeError::ArithmeticOverflow)?;
            record.last_fill_revision = self.quote_revision;
            let next = if record.filled_quantity == record.request.quantity {
                OrderState::Filled
            } else {
                OrderState::PartiallyFilled
            };
            events.push(record.transition(
                next,
                at,
                vec![if next == OrderState::Filled {
                    "CONSERVATIVE_MARKETABLE_FILL".to_owned()
                } else {
                    "CONSERVATIVE_PARTIAL_FILL".to_owned()
                }],
                Some(fill),
            )?);
            if terminal(record.state) {
                completed.push(order_id);
            }
        }
        for order_id in completed {
            self.active_orders.remove(&order_id);
        }
        Ok(events)
    }

    fn advance_clock(&mut self, at: DateTime<Utc>) -> Result<(), SimExchangeError> {
        if self.last_clock.is_some_and(|previous| at < previous) {
            return Err(SimExchangeError::BackwardTime);
        }
        self.last_clock = Some(at);
        Ok(())
    }
}

impl OrderRecord {
    fn transition(
        &mut self,
        state: OrderState,
        at: DateTime<Utc>,
        reasons: Vec<String>,
        fill: Option<SimFill>,
    ) -> Result<SimExecutionEvent, SimExchangeError> {
        let prior = self.state;
        if !valid_order_transition(prior, state) {
            return Err(SimExchangeError::InvalidTransition(prior, state));
        }
        self.state = state;
        Ok(self.event(Some(prior), state, at, reasons, fill))
    }

    fn event(
        &mut self,
        prior_state: Option<OrderState>,
        state: OrderState,
        occurred_at: DateTime<Utc>,
        reason_codes: Vec<String>,
        fill: Option<SimFill>,
    ) -> SimExecutionEvent {
        self.next_event_sequence = self.next_event_sequence.saturating_add(1);
        SimExecutionEvent {
            event_id: EventId::derived(&format!(
                "sim-exchange/{}/{}/{}",
                self.request.order_id,
                self.next_event_sequence,
                state_label(state)
            )),
            execution_attempt_id: self.request.execution_attempt_id,
            order_id: self.request.order_id,
            candidate_id: self.request.candidate_id,
            prediction_id: self.request.prediction_id,
            mover_observation_id: self.request.mover_observation_id,
            snapshot_id: self.request.snapshot_id,
            occurred_at,
            prior_state,
            state,
            order_quantity: self.request.quantity,
            cumulative_filled_quantity: self.filled_quantity,
            fill_policy_version: self.request.fill_policy_version.clone(),
            cost_policy_version: self.request.cost_policy_version.clone(),
            venue: "SIMULATION".to_owned(),
            reason_codes,
            fill,
        }
    }
}

#[allow(clippy::too_many_lines)]
fn model_fill(
    request: &SimOrderRequest,
    filled_quantity: u32,
    policy: &SimFillPolicy,
    quotes: &BTreeMap<String, SimMarketQuote>,
    at: DateTime<Utc>,
    quote_revision: u64,
    event_sequence: u64,
) -> Result<Option<SimFill>, SimExchangeError> {
    let mut leg_fills = Vec::with_capacity(request.legs.len());
    let mut signed_net = 0_i64;
    let mut capacity = u32::MAX;
    for leg in &request.legs {
        let Some(quote) = quotes.get(&leg.symbol) else {
            return Ok(None);
        };
        if quote.authority != "AUTHORITATIVE"
            || quote.received_at > at
            || quote.source_timestamp > quote.received_at
            || nonnegative_milliseconds(at - quote.source_timestamp) > policy.maximum_quote_age_ms
        {
            return Ok(None);
        }
        let (base, available, signed) = match leg.action {
            SimLegAction::Buy => (quote.ask_micros, quote.ask_size, 1_i64),
            SimLegAction::Sell => (quote.bid_micros, quote.bid_size, -1_i64),
        };
        let price = match leg.action {
            SimLegAction::Buy => base.checked_add(policy.slippage_micros_per_leg),
            SimLegAction::Sell => base.checked_sub(policy.slippage_micros_per_leg),
        }
        .filter(|price| *price > 0)
        .ok_or(SimExchangeError::ArithmeticOverflow)?;
        let ratio = i64::from(leg.ratio);
        signed_net = signed_net
            .checked_add(
                signed
                    .checked_mul(price)
                    .and_then(|value| value.checked_mul(ratio))
                    .ok_or(SimExchangeError::ArithmeticOverflow)?,
            )
            .ok_or(SimExchangeError::ArithmeticOverflow)?;
        let participating = u64::from(available)
            .checked_mul(u64::from(policy.liquidity_participation_bps))
            .ok_or(SimExchangeError::ArithmeticOverflow)?
            / 10_000;
        let leg_capacity = u32::try_from(participating)
            .unwrap_or(u32::MAX)
            .checked_div(leg.ratio)
            .unwrap_or(0);
        capacity = capacity.min(leg_capacity);
        leg_fills.push(SimLegFill {
            symbol: leg.symbol.clone(),
            action: leg.action,
            ratio: leg.ratio,
            price_micros: price,
            quote_source_timestamp: quote.source_timestamp,
            quote_received_at: quote.received_at,
            quote_timestamp_basis: quote.timestamp_basis.clone(),
        });
    }
    let net_price = match request.price_effect {
        SimPriceEffect::Debit if signed_net > 0 => signed_net,
        SimPriceEffect::Credit if signed_net < 0 => signed_net
            .checked_neg()
            .ok_or(SimExchangeError::ArithmeticOverflow)?,
        _ => return Ok(None),
    };
    let marketable = match request.price_effect {
        SimPriceEffect::Debit => net_price <= request.limit_price_micros,
        SimPriceEffect::Credit => net_price >= request.limit_price_micros,
    };
    if !marketable {
        return Ok(None);
    }
    let remaining = request.quantity.saturating_sub(filled_quantity);
    let quantity = remaining.min(capacity).min(policy.maximum_units_per_quote);
    if quantity == 0 {
        return Ok(None);
    }
    let contracts_per_unit = request.legs.iter().try_fold(0_u64, |total, leg| {
        total
            .checked_add(u64::from(leg.ratio))
            .ok_or(SimExchangeError::ArithmeticOverflow)
    })?;
    let commission = contracts_per_unit
        .checked_mul(u64::from(quantity))
        .and_then(|contracts| {
            i64::try_from(contracts)
                .ok()?
                .checked_mul(policy.commission_micros_per_contract)
        })
        .and_then(|value| value.checked_add(policy.fixed_order_fee_micros))
        .ok_or(SimExchangeError::ArithmeticOverflow)?;
    let gross = net_price
        .checked_mul(i64::from(request.multiplier))
        .and_then(|value| value.checked_mul(i64::from(quantity)))
        .ok_or(SimExchangeError::ArithmeticOverflow)?;
    let signed_cash_flow = match request.price_effect {
        SimPriceEffect::Debit => gross
            .checked_neg()
            .and_then(|value| value.checked_sub(commission)),
        SimPriceEffect::Credit => gross.checked_sub(commission),
    }
    .ok_or(SimExchangeError::ArithmeticOverflow)?;
    Ok(Some(SimFill {
        fill_id: SimulationFillId::derived(&format!(
            "{}/{}/{quote_revision}",
            request.order_id,
            event_sequence.saturating_add(1)
        )),
        quantity,
        net_price_micros: net_price,
        commission_and_fees_micros: commission,
        signed_cash_flow_micros: signed_cash_flow,
        quote_revision,
        legs: leg_fills,
    }))
}

/// Reconstructs one order exclusively from its persisted execution events.
///
/// # Errors
///
/// Returns an error for missing creation, invalid transitions, inconsistent quantities, mixed
/// identities, or fills that exceed the order quantity.
pub fn reconstruct_execution(
    events: &[SimExecutionEvent],
) -> Result<ReconstructedExecution, SimExchangeError> {
    let first = events.first().ok_or(SimExchangeError::EmptyExecution)?;
    if first.prior_state.is_some() || first.state != OrderState::Created {
        return Err(SimExchangeError::MissingCreation);
    }
    let mut state = first.state;
    let mut filled = 0_u32;
    let mut fill_count = 0_u32;
    let mut signed_cash_flow_micros = 0_i64;
    let mut commission_and_fees_micros = 0_i64;
    let mut fill_event_ids = Vec::new();
    for event in events.iter().skip(1) {
        if event.order_id != first.order_id
            || event.order_quantity != first.order_quantity
            || event.candidate_id != first.candidate_id
            || event.execution_attempt_id != first.execution_attempt_id
            || event.prediction_id != first.prediction_id
            || event.mover_observation_id != first.mover_observation_id
            || event.snapshot_id != first.snapshot_id
            || event.prior_state != Some(state)
            || !valid_order_transition(state, event.state)
        {
            return Err(SimExchangeError::InconsistentExecution);
        }
        if let Some(fill) = &event.fill {
            filled = filled
                .checked_add(fill.quantity)
                .ok_or(SimExchangeError::ArithmeticOverflow)?;
            fill_count = fill_count.saturating_add(1);
            signed_cash_flow_micros = signed_cash_flow_micros
                .checked_add(fill.signed_cash_flow_micros)
                .ok_or(SimExchangeError::ArithmeticOverflow)?;
            commission_and_fees_micros = commission_and_fees_micros
                .checked_add(fill.commission_and_fees_micros)
                .ok_or(SimExchangeError::ArithmeticOverflow)?;
            fill_event_ids.push(event.event_id);
        }
        if filled != event.cumulative_filled_quantity || filled > first.order_quantity {
            return Err(SimExchangeError::InconsistentExecution);
        }
        state = event.state;
    }
    Ok(ReconstructedExecution {
        order_id: first.order_id,
        execution_attempt_id: first.execution_attempt_id,
        candidate_id: first.candidate_id,
        prediction_id: first.prediction_id,
        mover_observation_id: first.mover_observation_id,
        snapshot_id: first.snapshot_id,
        state,
        order_quantity: first.order_quantity,
        filled_quantity: filled,
        event_count: u32::try_from(events.len()).unwrap_or(u32::MAX),
        fill_count,
        signed_cash_flow_micros,
        commission_and_fees_micros,
        fill_event_ids,
    })
}

fn rejection_reasons(request: &SimOrderRequest, policy: &SimFillPolicy) -> Vec<String> {
    let mut reasons = Vec::new();
    if request.quantity == 0 || request.quantity > policy.maximum_order_quantity {
        reasons.push("ORDER_QUANTITY_OUTSIDE_POLICY".to_owned());
    }
    if request.multiplier == 0 || request.limit_price_micros <= 0 || request.time_in_force_ms == 0 {
        reasons.push("INVALID_ORDER_ECONOMICS".to_owned());
    }
    if request.fill_policy_version != policy.policy_version {
        reasons.push("FILL_POLICY_VERSION_MISMATCH".to_owned());
    }
    let symbols = request
        .legs
        .iter()
        .map(|leg| leg.symbol.as_str())
        .collect::<BTreeSet<_>>();
    if request.legs.len() < 2
        || symbols.len() != request.legs.len()
        || request
            .legs
            .iter()
            .any(|leg| leg.symbol.trim().is_empty() || leg.ratio == 0)
        || !request
            .legs
            .iter()
            .any(|leg| leg.action == SimLegAction::Buy)
        || !request
            .legs
            .iter()
            .any(|leg| leg.action == SimLegAction::Sell)
    {
        reasons.push("INVALID_LEG_STRUCTURE".to_owned());
    }
    reasons
}

fn validate_policy(policy: &SimFillPolicy) -> Result<(), SimExchangeError> {
    if policy.policy_version.trim().is_empty()
        || policy.maximum_quote_age_ms == 0
        || policy.slippage_micros_per_leg < 0
        || policy.commission_micros_per_contract < 0
        || policy.fixed_order_fee_micros < 0
        || !(1..=10_000).contains(&policy.liquidity_participation_bps)
        || policy.maximum_units_per_quote == 0
        || policy.maximum_order_quantity == 0
    {
        return Err(SimExchangeError::InvalidPolicy);
    }
    Ok(())
}

fn validate_request_identity(request: &SimOrderRequest) -> Result<(), SimExchangeError> {
    if request.fill_policy_version.trim().is_empty()
        || request.cost_policy_version.trim().is_empty()
    {
        return Err(SimExchangeError::InvalidOrderIdentity);
    }
    Ok(())
}

fn validate_quote(quote: &SimMarketQuote) -> Result<(), SimExchangeError> {
    if quote.symbol.trim().is_empty()
        || quote.bid_micros <= 0
        || quote.ask_micros < quote.bid_micros
        || quote.source_timestamp > quote.received_at
        || quote.authority.trim().is_empty()
        || quote.timestamp_basis.trim().is_empty()
    {
        return Err(SimExchangeError::InvalidQuote);
    }
    Ok(())
}

fn add_milliseconds(
    at: DateTime<Utc>,
    milliseconds: u64,
) -> Result<DateTime<Utc>, SimExchangeError> {
    let milliseconds = i64::try_from(milliseconds).map_err(|_| SimExchangeError::TimeOverflow)?;
    at.checked_add_signed(Duration::milliseconds(milliseconds))
        .ok_or(SimExchangeError::TimeOverflow)
}

fn nonnegative_milliseconds(duration: Duration) -> u64 {
    u64::try_from(duration.num_milliseconds()).unwrap_or_default()
}

const fn terminal(state: OrderState) -> bool {
    matches!(
        state,
        OrderState::Filled | OrderState::Rejected | OrderState::Cancelled | OrderState::Expired
    )
}

const fn state_label(state: OrderState) -> &'static str {
    match state {
        OrderState::Created => "CREATED",
        OrderState::Submitted => "SUBMITTED",
        OrderState::Acknowledged => "ACKNOWLEDGED",
        OrderState::PartiallyFilled => "PARTIALLY_FILLED",
        OrderState::Filled => "FILLED",
        OrderState::Rejected => "REJECTED",
        OrderState::CancelPending => "CANCEL_PENDING",
        OrderState::Cancelled => "CANCELLED",
        OrderState::Expired => "EXPIRED",
    }
}

#[derive(Debug, thiserror::Error, Eq, PartialEq)]
pub enum SimExchangeError {
    #[error("fill policy is invalid")]
    InvalidPolicy,
    #[error("order identity or version lineage is invalid")]
    InvalidOrderIdentity,
    #[error("market quote is invalid")]
    InvalidQuote,
    #[error("order identity already exists")]
    DuplicateOrder,
    #[error("order identity is unknown")]
    UnknownOrder,
    #[error("order is already terminal")]
    TerminalOrder,
    #[error("exchange clock moved backward")]
    BackwardTime,
    #[error("exchange time overflowed")]
    TimeOverflow,
    #[error("exchange accounting overflowed")]
    ArithmeticOverflow,
    #[error("invalid order transition from {0:?} to {1:?}")]
    InvalidTransition(OrderState, OrderState),
    #[error("execution event stream is empty")]
    EmptyExecution,
    #[error("execution event stream does not start with creation")]
    MissingCreation,
    #[error("execution event stream is inconsistent")]
    InconsistentExecution,
}

#[cfg(test)]
mod tests {
    use super::*;
    use tasty6_options::{OptionRight, SpreadKind, SpreadLeg};

    fn at(milliseconds: i64) -> DateTime<Utc> {
        DateTime::from_timestamp_millis(1_800_000_000_000 + milliseconds).unwrap()
    }

    fn policy() -> SimFillPolicy {
        SimFillPolicy {
            policy_version: "fill-v1".to_owned(),
            acknowledgement_latency_ms: 10,
            minimum_fill_latency_ms: 20,
            maximum_quote_age_ms: 1_000,
            slippage_micros_per_leg: 10_000,
            commission_micros_per_contract: 650_000,
            fixed_order_fee_micros: 100_000,
            liquidity_participation_bps: 2_500,
            maximum_units_per_quote: 2,
            maximum_order_quantity: 10,
        }
    }

    fn order(quantity: u32) -> SimOrderRequest {
        SimOrderRequest {
            order_id: SimulationOrderId::derived("order"),
            execution_attempt_id: ExecutionAttemptId::derived("attempt"),
            candidate_id: CandidateId::derived("candidate"),
            prediction_id: PredictionId::derived("prediction"),
            mover_observation_id: MoverObservationId::derived("mover"),
            snapshot_id: SnapshotId::derived("snapshot"),
            created_at: at(0),
            quantity,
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
        }
    }

    fn quote(symbol: &str, bid: i64, ask: i64, size: u32, time: i64) -> SimMarketQuote {
        SimMarketQuote {
            symbol: symbol.to_owned(),
            bid_micros: bid,
            ask_micros: ask,
            bid_size: size,
            ask_size: size,
            source_timestamp: at(time),
            received_at: at(time),
            authority: "AUTHORITATIVE".to_owned(),
            timestamp_basis: "PROVIDER_QUOTE_SIDE_TIME".to_owned(),
        }
    }

    #[test]
    fn marketable_spread_fills_at_conservative_natural_plus_slippage() {
        let mut exchange = SimExchange::new(policy()).unwrap();
        let mut all = exchange.submit(order(1)).unwrap();
        assert_eq!(all.len(), 2);
        all.extend(
            exchange
                .on_quote(quote("LONG", 4_200_000, 4_300_000, 20, 30))
                .unwrap(),
        );
        let events = exchange
            .on_quote(quote("SHORT", 1_800_000, 1_900_000, 20, 31))
            .unwrap();
        let fill = events.last().unwrap().fill.as_ref().unwrap();
        assert_eq!(fill.net_price_micros, 2_520_000);
        assert_eq!(events.last().unwrap().state, OrderState::Filled);
        assert!(fill.signed_cash_flow_micros < -252_000_000);
        all.extend(events);
        let reconstructed = reconstruct_execution(&all).unwrap();
        assert_eq!(reconstructed.filled_quantity, 1);
        assert_eq!(reconstructed.fill_count, 1);
    }

    #[test]
    fn liquidity_participation_produces_partial_then_complete_fill() {
        let mut exchange = SimExchange::new(policy()).unwrap();
        let mut all = exchange.submit(order(3)).unwrap();
        all.extend(
            exchange
                .on_quote(quote("LONG", 4_200_000, 4_300_000, 8, 30))
                .unwrap(),
        );
        all.extend(
            exchange
                .on_quote(quote("SHORT", 1_800_000, 1_900_000, 8, 31))
                .unwrap(),
        );
        assert_eq!(all.last().unwrap().state, OrderState::PartiallyFilled);
        all.extend(
            exchange
                .on_quote(quote("LONG", 4_200_000, 4_300_000, 8, 32))
                .unwrap(),
        );
        assert_eq!(all.last().unwrap().state, OrderState::Filled);
        assert_eq!(reconstruct_execution(&all).unwrap().filled_quantity, 3);
    }

    #[test]
    fn non_marketable_order_expires_without_midpoint_fill() {
        let mut exchange = SimExchange::new(policy()).unwrap();
        let mut request = order(1);
        request.limit_price_micros = 2_000_000;
        let mut events = exchange.submit(request).unwrap();
        events.extend(
            exchange
                .on_quote(quote("LONG", 4_200_000, 4_300_000, 20, 30))
                .unwrap(),
        );
        events.extend(
            exchange
                .on_quote(quote("SHORT", 1_800_000, 1_900_000, 20, 31))
                .unwrap(),
        );
        events.extend(exchange.advance_time(at(1_001)).unwrap());
        let result = reconstruct_execution(&events).unwrap();
        assert_eq!(result.state, OrderState::Expired);
        assert_eq!(result.filled_quantity, 0);
    }

    #[test]
    fn stale_or_missing_leg_quotes_cannot_fill() {
        let mut exchange = SimExchange::new(policy()).unwrap();
        exchange.submit(order(1)).unwrap();
        exchange
            .on_quote(quote("LONG", 4_200_000, 4_300_000, 20, 30))
            .unwrap();
        let events = exchange
            .on_quote(quote("SHORT", 1_800_000, 1_900_000, 20, 2_000))
            .unwrap();
        assert!(events.iter().all(|event| event.fill.is_none()));
    }

    #[test]
    fn policy_violation_is_an_explicit_rejection() {
        let mut exchange = SimExchange::new(policy()).unwrap();
        let events = exchange.submit(order(11)).unwrap();
        assert_eq!(events.last().unwrap().state, OrderState::Rejected);
        assert!(
            events
                .last()
                .unwrap()
                .reason_codes
                .contains(&"ORDER_QUANTITY_OUTSIDE_POLICY".to_owned())
        );
    }

    #[test]
    fn acknowledged_order_cancels_in_two_explicit_transitions() {
        let mut exchange = SimExchange::new(policy()).unwrap();
        let request = order(1);
        let id = request.order_id;
        exchange.submit(request).unwrap();
        exchange.advance_time(at(11)).unwrap();
        let events = exchange.cancel(id, at(12)).unwrap();
        assert_eq!(events[0].state, OrderState::CancelPending);
        assert_eq!(events[1].state, OrderState::Cancelled);
    }

    #[test]
    fn build6_spread_converts_to_one_atomic_lineage_complete_order() {
        let candidate = SpreadCandidate {
            candidate_id: CandidateId::derived("spread-candidate"),
            prediction_id: PredictionId::derived("spread-prediction"),
            snapshot_id: SnapshotId::derived("spread-snapshot"),
            kind: SpreadKind::BullCallDebit,
            underlying_symbol: "SPY".to_owned(),
            expiration: "2027-01-15".to_owned(),
            multiplier: 100,
            legs: vec![
                SpreadLeg {
                    symbol: "LONG".to_owned(),
                    side: LegSide::Long,
                    right: OptionRight::Call,
                    strike_micros: 185_000_000,
                    quantity: 1,
                },
                SpreadLeg {
                    symbol: "SHORT".to_owned(),
                    side: LegSide::Short,
                    right: OptionRight::Call,
                    strike_micros: 190_000_000,
                    quantity: 1,
                },
            ],
            price_effect: PriceEffect::Debit,
            entry_price_micros: 2_480_000,
            opening_cash_per_share_micros: -2_480_000,
            width_micros: 5_000_000,
            breakeven_micros: 187_480_000,
            max_loss_micros: 250_000_000,
            max_profit_micros: 250_000_000,
            entry_fees_micros: 1_300_000,
            exit_fees_micros: 1_300_000,
            fill_uncertainty_micros: 10_000_000,
            liquidity_score: 90.0,
            generator_version: "generator-v1".to_owned(),
            cost_policy_version: "cost-v1".to_owned(),
        };
        let mover_id = MoverObservationId::derived("spread-mover");
        let order =
            spread_order_request(&candidate, mover_id, at(0), 2, 2_550_000, 5_000, "fill-v1");
        assert_eq!(order.candidate_id, candidate.candidate_id);
        assert_eq!(order.prediction_id, candidate.prediction_id);
        assert_eq!(order.snapshot_id, candidate.snapshot_id);
        assert_eq!(order.mover_observation_id, mover_id);
        assert_eq!(order.legs.len(), 2);
        assert_eq!(order.legs[0].action, SimLegAction::Buy);
        assert_eq!(order.legs[1].action, SimLegAction::Sell);
    }

    #[test]
    fn iron_condor_converts_to_one_four_leg_order() {
        let candidate = SpreadCandidate {
            candidate_id: CandidateId::derived("iron-candidate"),
            prediction_id: PredictionId::derived("iron-prediction"),
            snapshot_id: SnapshotId::derived("iron-snapshot"),
            kind: SpreadKind::IronCondor,
            underlying_symbol: "SPY".to_owned(),
            expiration: "2027-01-15".to_owned(),
            multiplier: 100,
            legs: vec![
                SpreadLeg {
                    symbol: "P175".to_owned(),
                    side: LegSide::Long,
                    right: OptionRight::Put,
                    strike_micros: 175_000_000,
                    quantity: 1,
                },
                SpreadLeg {
                    symbol: "P180".to_owned(),
                    side: LegSide::Short,
                    right: OptionRight::Put,
                    strike_micros: 180_000_000,
                    quantity: 1,
                },
                SpreadLeg {
                    symbol: "C190".to_owned(),
                    side: LegSide::Short,
                    right: OptionRight::Call,
                    strike_micros: 190_000_000,
                    quantity: 1,
                },
                SpreadLeg {
                    symbol: "C195".to_owned(),
                    side: LegSide::Long,
                    right: OptionRight::Call,
                    strike_micros: 195_000_000,
                    quantity: 1,
                },
            ],
            price_effect: PriceEffect::Credit,
            entry_price_micros: 800_000,
            opening_cash_per_share_micros: 800_000,
            width_micros: 5_000_000,
            breakeven_micros: 179_200_000,
            max_loss_micros: 428_000_000,
            max_profit_micros: 72_000_000,
            entry_fees_micros: 4_000_000,
            exit_fees_micros: 4_000_000,
            fill_uncertainty_micros: 10_000_000,
            liquidity_score: 90.0,
            generator_version: "generator-v2".to_owned(),
            cost_policy_version: "cost-v1".to_owned(),
        };
        let order = spread_order_request(
            &candidate,
            MoverObservationId::derived("iron-mover"),
            at(0),
            1,
            800_000,
            15_000,
            "fill-v1",
        );
        assert_eq!(order.legs.len(), 4);
        assert_eq!(order.price_effect, SimPriceEffect::Credit);
        assert_eq!(order.legs[0].action, SimLegAction::Buy);
        assert_eq!(order.legs[1].action, SimLegAction::Sell);
        assert_eq!(order.legs[2].action, SimLegAction::Sell);
        assert_eq!(order.legs[3].action, SimLegAction::Buy);
    }
}
