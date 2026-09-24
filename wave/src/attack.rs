use crate::{
    ActionScore, AttackCandidate, AttackDecision, AttackDisposition, ContractEconomics, Direction,
    MAXIMUM_HOLD_SECONDS, OPERATING_HORIZONS_SECONDS, Playbook, PlaybookDecision,
    RemainingWaveValue, WAVE_AUTHORITY, WaveForecast, WaveState,
};
use chrono::{DateTime, Utc};
use tasty6_core::{AttackCandidateId, WaveId};
use thiserror::Error;

#[derive(Clone, Debug, PartialEq)]
pub struct PlaybookPolicy {
    pub ignition_enabled: bool,
    pub continuation_enabled: bool,
    pub reversal_enabled: bool,
    pub router_version: String,
}

impl Default for PlaybookPolicy {
    fn default() -> Self {
        Self {
            ignition_enabled: true,
            continuation_enabled: true,
            reversal_enabled: false,
            router_version: "PLAYBOOK_ROUTER_V1".to_owned(),
        }
    }
}

#[must_use]
pub fn route_playbook(
    wave_id: Option<WaveId>,
    state: WaveState,
    policy: &PlaybookPolicy,
) -> PlaybookDecision {
    let playbook = match state {
        WaveState::IgnitionUp | WaveState::IgnitionDown if policy.ignition_enabled => {
            Playbook::IgnitionMomentum
        }
        WaveState::ExpansionUp
        | WaveState::ExpansionDown
        | WaveState::ContinuationUp
        | WaveState::ContinuationDown
            if policy.continuation_enabled =>
        {
            Playbook::Continuation
        }
        WaveState::ExhaustionUp
        | WaveState::ExhaustionDown
        | WaveState::ReversalUp
        | WaveState::ReversalDown
            if policy.reversal_enabled =>
        {
            Playbook::ReversalWatch
        }
        _ => Playbook::NoTrade,
    };
    PlaybookDecision {
        wave_id,
        eligible: playbook != Playbook::NoTrade,
        reason_codes: vec![
            match playbook {
                Playbook::IgnitionMomentum => "IGNITION_MOMENTUM_PLAYBOOK",
                Playbook::Continuation => "CONTINUATION_PLAYBOOK",
                Playbook::ReversalWatch => "REVERSAL_WATCH_PLAYBOOK",
                Playbook::NoTrade => "NO_APPROVED_PLAYBOOK",
            }
            .to_owned(),
        ],
        playbook,
        router_version: policy.router_version.clone(),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ValuePolicy {
    pub adverse_excursion_weight: f64,
    pub uncertainty_fraction: f64,
    pub value_policy_version: String,
}

impl Default for ValuePolicy {
    fn default() -> Self {
        Self {
            adverse_excursion_weight: 0.50,
            uncertainty_fraction: 0.15,
            value_policy_version: "REMAINING_WAVE_VALUE_V1".to_owned(),
        }
    }
}

#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum AttackError {
    #[error("remaining-wave value arithmetic overflowed")]
    ArithmeticOverflow,
    #[error("remaining-wave value policy is invalid")]
    InvalidValuePolicy,
    #[error("attack or option-selector policy is invalid")]
    InvalidAttackPolicy,
    #[error("contract economics are malformed")]
    InvalidContractEconomics,
    #[error("attack evidence exceeds Wave Trader SIM/research authority or causal lineage")]
    InvalidAuthority,
}

/// Computes residual option value after every modeled cost and uncertainty charge.
///
/// # Errors
///
/// Rejects invalid policy weights and fixed-point overflow.
pub fn remaining_wave_value(
    wave_id: WaveId,
    contract: &ContractEconomics,
    expected_remaining_seconds: u32,
    policy: &ValuePolicy,
) -> Result<RemainingWaveValue, AttackError> {
    if !policy.adverse_excursion_weight.is_finite()
        || !policy.uncertainty_fraction.is_finite()
        || policy.adverse_excursion_weight < 0.0
        || policy.uncertainty_fraction < 0.0
        || policy.value_policy_version.trim().is_empty()
    {
        return Err(AttackError::InvalidValuePolicy);
    }
    let spread_cost_micros = contract
        .ask_micros
        .saturating_sub(contract.bid_micros)
        .max(0);
    let adverse_excursion_cost_micros = scale_micros(
        contract.expected_mae_micros.abs(),
        policy.adverse_excursion_weight,
    )?;
    let uncertainty_penalty_micros = scale_micros(
        contract.expected_mfe_capture_micros.max(0),
        policy.uncertainty_fraction,
    )?;
    let net_attack_edge_micros = contract
        .expected_mfe_capture_micros
        .checked_sub(spread_cost_micros)
        .and_then(|value| value.checked_sub(contract.slippage_micros.max(0)))
        .and_then(|value| value.checked_sub(contract.commission_micros.max(0)))
        .and_then(|value| value.checked_sub(adverse_excursion_cost_micros))
        .and_then(|value| value.checked_sub(uncertainty_penalty_micros))
        .ok_or(AttackError::ArithmeticOverflow)?;
    Ok(RemainingWaveValue {
        wave_id,
        gross_favorable_capture_micros: contract.expected_mfe_capture_micros,
        spread_cost_micros,
        slippage_micros: contract.slippage_micros.max(0),
        commission_micros: contract.commission_micros.max(0),
        adverse_excursion_cost_micros,
        uncertainty_penalty_micros,
        net_attack_edge_micros,
        expected_remaining_seconds,
        value_policy_version: policy.value_policy_version.clone(),
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct OptionSelectorPolicy {
    pub minimum_liquidity_score: f64,
    pub maximum_quote_age_ms: u64,
    pub minimum_net_edge_micros: i64,
    pub selector_version: String,
    pub value_policy: ValuePolicy,
}

impl Default for OptionSelectorPolicy {
    fn default() -> Self {
        Self {
            minimum_liquidity_score: 55.0,
            maximum_quote_age_ms: 2_000,
            minimum_net_edge_micros: 1,
            selector_version: "WAVE_TO_OPTION_SELECTOR_V1".to_owned(),
            value_policy: ValuePolicy::default(),
        }
    }
}

/// Selects the real contract with the greatest after-cost residual-wave value. Single legs and
/// verticals compete in the same evidence set; neither structure receives a policy preference.
///
/// # Errors
///
/// Propagates invalid value-policy and arithmetic failures.
pub fn select_option(
    forecast: &WaveForecast,
    playbook: Playbook,
    contracts: &[ContractEconomics],
    selected_at: DateTime<Utc>,
    policy: &OptionSelectorPolicy,
) -> Result<Option<AttackCandidate>, AttackError> {
    validate_selector_policy(policy)?;
    if contracts.iter().any(invalid_contract) {
        return Err(AttackError::InvalidContractEconomics);
    }
    let mut eligible = Vec::new();
    for contract in contracts {
        if contract.direction != forecast.direction
            || contract.liquidity_score < policy.minimum_liquidity_score
            || contract.quote_age_ms > policy.maximum_quote_age_ms
            || contract.expected_hold_seconds > forecast.expected_remaining_seconds
            || contract.expected_mark_change_micros <= 0
        {
            continue;
        }
        let value = remaining_wave_value(
            forecast.wave_id,
            contract,
            forecast.expected_remaining_seconds,
            &policy.value_policy,
        )?;
        if value.net_attack_edge_micros >= policy.minimum_net_edge_micros {
            eligible.push((contract, value));
        }
    }
    eligible.sort_by(
        |(left_contract, left_value), (right_contract, right_value)| {
            right_value
                .net_attack_edge_micros
                .cmp(&left_value.net_attack_edge_micros)
                .then_with(|| {
                    right_contract
                        .liquidity_score
                        .total_cmp(&left_contract.liquidity_score)
                })
                .then_with(|| left_contract.contract_key.cmp(&right_contract.contract_key))
        },
    );
    Ok(eligible.first().map(|(contract, value)| {
        let candidate_id = AttackCandidateId::derived(&format!(
            "wave-attack/{}/{}/{}/{}",
            forecast.wave_id, contract.contract_key, selected_at, policy.selector_version
        ));
        AttackCandidate {
            attack_candidate_id: candidate_id,
            wave_id: forecast.wave_id,
            symbol: forecast.symbol.clone(),
            selected_at,
            playbook,
            contract: (*contract).clone(),
            remaining_wave_value: value.clone(),
            reason_codes: vec!["BEST_AFTER_COST_WAVE_CAPTURE".to_owned()],
            selector_version: policy.selector_version.clone(),
            authority: WAVE_AUTHORITY.to_owned(),
        }
    }))
}

#[derive(Clone, Debug, PartialEq)]
pub struct AttackGatePolicy {
    pub minimum_action_score: f64,
    pub continuation_horizon_seconds: u32,
    pub minimum_continuation_probability: f64,
    pub minimum_remaining_seconds: u32,
    pub minimum_remaining_mfe_bps: f64,
    pub maximum_expected_mae_bps: f64,
    pub minimum_target_first_probability: f64,
    pub maximum_adverse_first_probability: f64,
    pub maximum_wave_age_seconds: u32,
    pub minimum_liquidity_score: f64,
    pub gate_version: String,
    pub playbook_policy: PlaybookPolicy,
    pub option_selector_policy: OptionSelectorPolicy,
}

impl Default for AttackGatePolicy {
    fn default() -> Self {
        Self {
            minimum_action_score: 70.0,
            continuation_horizon_seconds: 120,
            minimum_continuation_probability: 0.58,
            minimum_remaining_seconds: 30,
            minimum_remaining_mfe_bps: 20.0,
            maximum_expected_mae_bps: 25.0,
            minimum_target_first_probability: 0.52,
            maximum_adverse_first_probability: 0.35,
            maximum_wave_age_seconds: 570,
            minimum_liquidity_score: 55.0,
            gate_version: "TRADEABLE_MOVE_GATE_V1".to_owned(),
            playbook_policy: PlaybookPolicy::default(),
            option_selector_policy: OptionSelectorPolicy::default(),
        }
    }
}

pub struct AttackGateInput<'a> {
    pub action: &'a ActionScore,
    pub forecast: &'a WaveForecast,
    pub contracts: &'a [ContractEconomics],
    /// Result of the existing Tasty6 risk/safety `consider()` gates.
    pub existing_consider_passed: bool,
    pub evaluated_at: DateTime<Utc>,
}

/// Enforces the ordered tradeable-move gate. A valid forecast may still return no trade.
///
/// # Errors
///
/// Returns option-value arithmetic or policy errors.
pub fn evaluate_attack(
    input: &AttackGateInput<'_>,
    policy: &AttackGatePolicy,
) -> Result<AttackDecision, AttackError> {
    validate_attack_policy(policy)?;
    let forecast = input.forecast;
    if input.action.authority != WAVE_AUTHORITY
        || forecast.authority != WAVE_AUTHORITY
        || input.action.observed_at != forecast.forecast_at
        || forecast.expected_remaining_seconds > MAXIMUM_HOLD_SECONDS
    {
        return Err(AttackError::InvalidAuthority);
    }
    let playbook = route_playbook(
        Some(forecast.wave_id),
        forecast.state,
        &policy.playbook_policy,
    );
    let mut reasons = Vec::new();
    if input.action.symbol != forecast.symbol {
        reasons.push("ACTION_WAVE_SYMBOL_MISMATCH".to_owned());
    }
    if input.action.score < policy.minimum_action_score {
        reasons.push("ACTION_NOT_PRESENT".to_owned());
    }
    if !forecast.state.is_active() || forecast.direction == Direction::None {
        reasons.push("VALID_WAVE_NOT_PRESENT".to_owned());
    }
    if !playbook.eligible {
        reasons.push("NO_APPROVED_PLAYBOOK".to_owned());
    }
    if forecast
        .continuation_at(policy.continuation_horizon_seconds)
        .is_none_or(|value| value < policy.minimum_continuation_probability)
    {
        reasons.push("CONTINUATION_THRESHOLD_FAILED".to_owned());
    }
    if forecast.wave_age_seconds > policy.maximum_wave_age_seconds
        || forecast.expected_remaining_seconds < policy.minimum_remaining_seconds
    {
        reasons.push("LATE_WAVE_NO_TRADE".to_owned());
    }
    if forecast.expected_remaining_mfe_bps < policy.minimum_remaining_mfe_bps {
        reasons.push("INSUFFICIENT_REMAINING_EDGE".to_owned());
    }
    if forecast.expected_remaining_mae_bps > policy.maximum_expected_mae_bps {
        reasons.push("EXPECTED_MAE_EXCEEDS_BUDGET".to_owned());
    }
    let barrier = forecast
        .barrier_races
        .iter()
        .find(|race| race.horizon_seconds == policy.continuation_horizon_seconds);
    if barrier.is_none_or(|race| {
        race.probability_target_first < policy.minimum_target_first_probability
            || race.probability_adverse_first > policy.maximum_adverse_first_probability
    }) {
        reasons.push("BARRIER_RACE_REJECTED".to_owned());
    }
    if input.action.liquidity_score < policy.minimum_liquidity_score {
        reasons.push("LIQUIDITY_REJECT".to_owned());
    }
    if !input.existing_consider_passed {
        reasons.push("EXISTING_CONSIDER_GATE_REJECTED".to_owned());
    }
    if !reasons.is_empty() {
        return Ok(rejected(forecast.wave_id, reasons, &policy.gate_version));
    }
    let candidate = select_option(
        forecast,
        playbook.playbook,
        input.contracts,
        input.evaluated_at,
        &policy.option_selector_policy,
    )?;
    let Some(candidate) = candidate else {
        return Ok(rejected(
            forecast.wave_id,
            vec!["NO_REAL_OPTION_CAN_MONETIZE_REMAINING_WAVE".to_owned()],
            &policy.gate_version,
        ));
    };
    Ok(AttackDecision {
        wave_id: Some(forecast.wave_id),
        disposition: AttackDisposition::SimEligible,
        candidate: Some(candidate),
        reason_codes: vec!["SIM_ATTACK_ELIGIBLE".to_owned()],
        gate_version: policy.gate_version.clone(),
        authority: WAVE_AUTHORITY.to_owned(),
    })
}

fn validate_attack_policy(policy: &AttackGatePolicy) -> Result<(), AttackError> {
    if !(0.0..=100.0).contains(&policy.minimum_action_score)
        || !OPERATING_HORIZONS_SECONDS.contains(&policy.continuation_horizon_seconds)
        || !(0.0..=1.0).contains(&policy.minimum_continuation_probability)
        || policy.minimum_remaining_seconds > MAXIMUM_HOLD_SECONDS
        || !policy.minimum_remaining_mfe_bps.is_finite()
        || policy.minimum_remaining_mfe_bps < 0.0
        || !policy.maximum_expected_mae_bps.is_finite()
        || policy.maximum_expected_mae_bps < 0.0
        || !(0.0..=1.0).contains(&policy.minimum_target_first_probability)
        || !(0.0..=1.0).contains(&policy.maximum_adverse_first_probability)
        || policy.maximum_wave_age_seconds > MAXIMUM_HOLD_SECONDS
        || !(0.0..=100.0).contains(&policy.minimum_liquidity_score)
        || policy.gate_version.trim().is_empty()
        || policy.playbook_policy.router_version.trim().is_empty()
    {
        return Err(AttackError::InvalidAttackPolicy);
    }
    validate_selector_policy(&policy.option_selector_policy)
}

fn validate_selector_policy(policy: &OptionSelectorPolicy) -> Result<(), AttackError> {
    if !(0.0..=100.0).contains(&policy.minimum_liquidity_score)
        || policy.maximum_quote_age_ms == 0
        || policy.minimum_net_edge_micros < 0
        || policy.selector_version.trim().is_empty()
    {
        return Err(AttackError::InvalidAttackPolicy);
    }
    if !policy.value_policy.adverse_excursion_weight.is_finite()
        || !policy.value_policy.uncertainty_fraction.is_finite()
        || policy.value_policy.adverse_excursion_weight < 0.0
        || policy.value_policy.uncertainty_fraction < 0.0
        || policy.value_policy.value_policy_version.trim().is_empty()
    {
        return Err(AttackError::InvalidValuePolicy);
    }
    Ok(())
}

fn invalid_contract(contract: &ContractEconomics) -> bool {
    contract.contract_key.trim().is_empty()
        || contract.bid_micros < 0
        || contract.ask_micros <= 0
        || contract.ask_micros < contract.bid_micros
        || !(0.0..=100.0).contains(&contract.liquidity_score)
        || ![
            contract.delta,
            contract.gamma,
            contract.theta_per_day_micros,
            contract.vega_per_point_micros,
        ]
        .into_iter()
        .all(f64::is_finite)
        || contract.slippage_micros < 0
        || contract.commission_micros < 0
        || contract.expected_hold_seconds > MAXIMUM_HOLD_SECONDS
        || contract
            .time_to_breakeven_seconds
            .is_some_and(|seconds| seconds > contract.expected_hold_seconds)
        || contract.model_version.trim().is_empty()
}

fn rejected(wave_id: WaveId, reasons: Vec<String>, gate_version: &str) -> AttackDecision {
    AttackDecision {
        wave_id: Some(wave_id),
        disposition: AttackDisposition::Rejected,
        candidate: None,
        reason_codes: reasons,
        gate_version: gate_version.to_owned(),
        authority: WAVE_AUTHORITY.to_owned(),
    }
}

#[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
fn scale_micros(value: i64, weight: f64) -> Result<i64, AttackError> {
    let scaled = value as f64 * weight;
    if !scaled.is_finite() || scaled > i64::MAX as f64 {
        return Err(AttackError::ArithmeticOverflow);
    }
    Ok(scaled.round() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BarrierRace, HorizonProbability, OptionStructure, WaveQuality};
    use chrono::{TimeZone, Utc};

    fn contract(key: &str, structure: OptionStructure, capture: i64) -> ContractEconomics {
        ContractEconomics {
            contract_key: key.to_owned(),
            structure,
            direction: Direction::Up,
            bid_micros: 1_000_000,
            ask_micros: 1_050_000,
            liquidity_score: 90.0,
            delta: 0.5,
            gamma: 0.02,
            theta_per_day_micros: -20_000.0,
            vega_per_point_micros: 40_000.0,
            expected_mark_change_micros: capture,
            expected_mfe_capture_micros: capture,
            expected_mae_micros: 100_000,
            slippage_micros: 20_000,
            commission_micros: 2_000,
            expected_hold_seconds: 90,
            time_to_breakeven_seconds: Some(20),
            quote_age_ms: 200,
            model_version: "repricer-v1".to_owned(),
        }
    }

    fn forecast() -> WaveForecast {
        let at = Utc.timestamp_opt(1_800_000_000, 0).unwrap();
        WaveForecast {
            wave_id: WaveId::derived("wave"),
            symbol: "AMD".to_owned(),
            forecast_at: at,
            wave_started_at: at,
            wave_age_seconds: 20,
            state: WaveState::IgnitionUp,
            direction: Direction::Up,
            continuation: crate::OPERATING_HORIZONS_SECONDS
                .into_iter()
                .map(|horizon_seconds| HorizonProbability {
                    horizon_seconds,
                    probability: 0.75,
                })
                .collect(),
            exhaustion: Vec::new(),
            reversal: Vec::new(),
            expected_remaining_mfe_bps: 50.0,
            expected_remaining_mae_bps: 10.0,
            predicted_peak_seconds: 220,
            expected_remaining_seconds: 200,
            barrier_races: crate::OPERATING_HORIZONS_SECONDS
                .into_iter()
                .map(|horizon_seconds| BarrierRace {
                    horizon_seconds,
                    target_bps: 25,
                    adverse_bps: 15,
                    probability_target_first: 0.70,
                    probability_adverse_first: 0.20,
                    probability_neither: 0.10,
                    expected_target_touch_seconds: Some(60.0),
                    expected_adverse_touch_seconds: Some(90.0),
                })
                .collect(),
            quality: WaveQuality::High,
            confidence: 0.8,
            calibration_version: "cal-v1".to_owned(),
            reason_codes: Vec::new(),
            forecast_version: "forecast-v1".to_owned(),
            authority: WAVE_AUTHORITY.to_owned(),
        }
    }

    fn action() -> ActionScore {
        ActionScore {
            action_snapshot_id: tasty6_core::ActionSnapshotId::derived("action"),
            symbol: "AMD".to_owned(),
            observed_at: forecast().forecast_at,
            score: 90.0,
            state: crate::ActionState::Surging,
            direction_bias: Direction::Up,
            liquidity_score: 90.0,
            reason_codes: Vec::new(),
            scoring_version: "action-v1".to_owned(),
            authority: WAVE_AUTHORITY.to_owned(),
        }
    }

    #[test]
    fn single_leg_and_vertical_compete_on_after_cost_value() {
        let forecast = forecast();
        let contracts = vec![
            contract("single", OptionStructure::SingleLeg, 400_000),
            contract("vertical", OptionStructure::Vertical, 500_000),
        ];
        let selected = select_option(
            &forecast,
            Playbook::IgnitionMomentum,
            &contracts,
            forecast.forecast_at,
            &OptionSelectorPolicy::default(),
        )
        .unwrap()
        .unwrap();
        assert_eq!(selected.contract.contract_key, "vertical");
    }

    #[test]
    fn late_wave_is_rejected_even_with_good_direction() {
        let mut forecast = forecast();
        forecast.wave_age_seconds = 580;
        forecast.expected_remaining_seconds = 20;
        let result = evaluate_attack(
            &AttackGateInput {
                action: &action(),
                forecast: &forecast,
                contracts: &[contract("single", OptionStructure::SingleLeg, 500_000)],
                existing_consider_passed: true,
                evaluated_at: forecast.forecast_at,
            },
            &AttackGatePolicy::default(),
        )
        .unwrap();
        assert_eq!(result.disposition, AttackDisposition::Rejected);
        assert!(
            result
                .reason_codes
                .contains(&"LATE_WAVE_NO_TRADE".to_owned())
        );
    }

    #[test]
    fn malformed_contract_economics_fail_closed() {
        let forecast = forecast();
        let mut malformed = contract("bad", OptionStructure::SingleLeg, 500_000);
        malformed.ask_micros = malformed.bid_micros - 1;
        assert_eq!(
            select_option(
                &forecast,
                Playbook::IgnitionMomentum,
                &[malformed],
                forecast.forecast_at,
                &OptionSelectorPolicy::default(),
            ),
            Err(AttackError::InvalidContractEconomics)
        );
    }
}
