//! Point-in-time option-structure estimates. Dealer sign is always an estimate with confidence.

use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use tasty6_core::{StructureStateId, VolSurfaceId};
use tasty6_volatility::{Black76Input, DataTier, OptionRight, black76};
use thiserror::Error;

pub const STRUCTURE_AUTHORITY: &str = "STRUCTURAL_RESEARCH_ONLY_NO_EXECUTION_AUTHORITY";

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum EstimateConfidence {
    None,
    Low,
    Medium,
    High,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DealerSignEstimate {
    DealerLongOptions,
    DealerShortOptions,
    Unknown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum VolatilityRegime {
    LongGStable,
    ShortG,
    VovStress,
    Jump,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExposureRow {
    pub expiration: String,
    pub strike: f64,
    pub call_open_interest: u64,
    pub put_open_interest: u64,
    pub call_gamma: f64,
    pub put_gamma: f64,
    pub call_vanna: f64,
    pub put_vanna: f64,
    pub call_charm_per_day: f64,
    pub put_charm_per_day: f64,
    pub multiplier: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OpenInterestRow {
    pub expiration: String,
    pub strike: f64,
    pub call_open_interest: u64,
    pub put_open_interest: u64,
    pub call_implied_volatility: f64,
    pub put_implied_volatility: f64,
    pub multiplier: u32,
}

/// Derives gamma, vanna, and charm from the same Black-76 assumptions as the fitted surface.
///
/// # Errors
///
/// Returns an error when OI metadata or Black-76 inputs are invalid.
pub fn derive_exposure_row(
    row: &OpenInterestRow,
    forward: f64,
    discount_factor: f64,
    time_years: f64,
) -> Result<ExposureRow, StructureError> {
    if row.expiration.trim().is_empty()
        || row.strike <= 0.0
        || row.multiplier == 0
        || !row.call_implied_volatility.is_finite()
        || row.call_implied_volatility <= 0.0
        || !row.put_implied_volatility.is_finite()
        || row.put_implied_volatility <= 0.0
    {
        return Err(StructureError::InvalidInput);
    }
    let value = |right, volatility| {
        black76(Black76Input {
            forward,
            strike: row.strike,
            time_years,
            discount_factor,
            volatility,
            right,
        })
        .map_err(|_| StructureError::InvalidInput)
    };
    let call = value(OptionRight::Call, row.call_implied_volatility)?;
    let put = value(OptionRight::Put, row.put_implied_volatility)?;
    Ok(ExposureRow {
        expiration: row.expiration.clone(),
        strike: row.strike,
        call_open_interest: row.call_open_interest,
        put_open_interest: row.put_open_interest,
        call_gamma: call.forward_gamma,
        put_gamma: put.forward_gamma,
        call_vanna: call.forward_vanna,
        put_vanna: put.forward_vanna,
        call_charm_per_day: call.forward_charm_per_day,
        put_charm_per_day: put.forward_charm_per_day,
        multiplier: row.multiplier,
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct StructureInput {
    pub source_surface_id: VolSurfaceId,
    pub underlying_symbol: String,
    pub evaluated_at: DateTime<Utc>,
    pub open_interest_as_of: NaiveDate,
    pub spot: f64,
    pub rows: Vec<ExposureRow>,
    pub dealer_sign: DealerSignEstimate,
    pub sign_confidence: EstimateConfidence,
    pub data_tier: DataTier,
    pub volatility_of_volatility: f64,
    pub jump_score: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct StructurePolicy {
    pub minimum_absolute_gex: f64,
    pub vov_stress_threshold: f64,
    pub jump_threshold: f64,
    pub required_confirmations: u32,
    pub policy_version: &'static str,
}

impl Default for StructurePolicy {
    fn default() -> Self {
        Self {
            minimum_absolute_gex: 1_000_000.0,
            vov_stress_threshold: 0.08,
            jump_threshold: 0.70,
            required_confirmations: 3,
            policy_version: "RETAIL_STRUCTURE_REGIME_V1",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StructureState {
    pub structure_state_id: StructureStateId,
    pub source_surface_id: VolSurfaceId,
    pub underlying_symbol: String,
    pub evaluated_at: DateTime<Utc>,
    pub open_interest_as_of: NaiveDate,
    pub data_tier: DataTier,
    pub unsigned_gex_dollars_per_one_percent: f64,
    pub signed_gex_dollars_per_one_percent: Option<f64>,
    pub signed_vex: Option<f64>,
    pub signed_chex_dollars_per_day: Option<f64>,
    pub dealer_sign: DealerSignEstimate,
    pub confidence: EstimateConfidence,
    pub candidate_regime: VolatilityRegime,
    pub confirmed_regime: VolatilityRegime,
    pub reason_codes: Vec<String>,
    pub policy_version: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RegimeTracker {
    pub confirmed: VolatilityRegime,
    pub pending: VolatilityRegime,
    pub pending_count: u32,
}

impl Default for RegimeTracker {
    fn default() -> Self {
        Self {
            confirmed: VolatilityRegime::Unknown,
            pending: VolatilityRegime::Unknown,
            pending_count: 0,
        }
    }
}

impl RegimeTracker {
    /// Requires repeated observations before changing gamma regime; stress regimes latch immediately.
    pub fn observe(&mut self, candidate: VolatilityRegime, required_confirmations: u32) {
        if matches!(
            candidate,
            VolatilityRegime::VovStress | VolatilityRegime::Jump
        ) {
            self.confirmed = candidate;
            self.pending = candidate;
            self.pending_count = required_confirmations.max(1);
            return;
        }
        if candidate == self.confirmed {
            self.pending = candidate;
            self.pending_count = 0;
            return;
        }
        if candidate == self.pending {
            self.pending_count = self.pending_count.saturating_add(1);
        } else {
            self.pending = candidate;
            self.pending_count = 1;
        }
        if self.pending_count >= required_confirmations.max(1) {
            self.confirmed = candidate;
            self.pending_count = 0;
        }
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub enum StructureError {
    #[error("structure input, exposure row, or policy is invalid")]
    InvalidInput,
}

/// Calculates point-in-time exposure estimates and applies stateful regime confirmation.
///
/// # Errors
///
/// Returns an error for invalid exposure rows, state inputs, or regime policy.
#[allow(clippy::cast_precision_loss, clippy::similar_names)]
pub fn compute_structure_state(
    input: &StructureInput,
    policy: StructurePolicy,
    tracker: &mut RegimeTracker,
) -> Result<StructureState, StructureError> {
    if input.underlying_symbol.trim().is_empty()
        || !input.spot.is_finite()
        || input.spot <= 0.0
        || input.rows.is_empty()
        || !input.volatility_of_volatility.is_finite()
        || input.volatility_of_volatility < 0.0
        || !input.jump_score.is_finite()
        || !(0.0..=1.0).contains(&input.jump_score)
        || !policy.minimum_absolute_gex.is_finite()
        || policy.minimum_absolute_gex < 0.0
        || policy.required_confirmations == 0
        || policy.policy_version.trim().is_empty()
        || input.rows.iter().any(invalid_row)
    {
        return Err(StructureError::InvalidInput);
    }
    let spot_move = input.spot * 0.01;
    let mut unsigned_gex = 0.0;
    let mut unsigned_vex = 0.0;
    let mut unsigned_chex = 0.0;
    for row in &input.rows {
        let multiplier = f64::from(row.multiplier);
        let call_oi = row.call_open_interest as f64;
        let put_oi = row.put_open_interest as f64;
        unsigned_gex += (row.call_gamma.abs() * call_oi + row.put_gamma.abs() * put_oi)
            * multiplier
            * input.spot
            * spot_move;
        unsigned_vex +=
            (row.call_vanna.abs() * call_oi + row.put_vanna.abs() * put_oi) * multiplier;
        unsigned_chex += (row.call_charm_per_day.abs() * call_oi
            + row.put_charm_per_day.abs() * put_oi)
            * multiplier
            * input.spot;
    }
    let sign = match input.dealer_sign {
        DealerSignEstimate::DealerLongOptions => Some(1.0),
        DealerSignEstimate::DealerShortOptions => Some(-1.0),
        DealerSignEstimate::Unknown => None,
    };
    let signed_gex = sign.map(|value| value * unsigned_gex);
    let candidate_regime = if input.jump_score >= policy.jump_threshold {
        VolatilityRegime::Jump
    } else if input.volatility_of_volatility >= policy.vov_stress_threshold {
        VolatilityRegime::VovStress
    } else if signed_gex.is_some_and(|value| value <= -policy.minimum_absolute_gex) {
        VolatilityRegime::ShortG
    } else if signed_gex.is_some_and(|value| value >= policy.minimum_absolute_gex) {
        VolatilityRegime::LongGStable
    } else {
        VolatilityRegime::Unknown
    };
    tracker.observe(candidate_regime, policy.required_confirmations);
    let mut reasons = Vec::new();
    if input.dealer_sign == DealerSignEstimate::Unknown {
        reasons.push("DEALER_SIGN_UNKNOWN".to_owned());
    }
    if input.data_tier == DataTier::Retail {
        reasons.push("RETAIL_SIGN_INFERENCE_LIMITED".to_owned());
    }
    if tracker.confirmed != candidate_regime {
        reasons.push("REGIME_AWAITING_CONFIRMATION".to_owned());
    }
    let identity = format!(
        "structure/{}/{}/{}/{:.6}/{:?}/{:?}/{}",
        input.source_surface_id,
        input.underlying_symbol,
        input.evaluated_at,
        unsigned_gex,
        input.dealer_sign,
        tracker.confirmed,
        policy.policy_version
    );
    Ok(StructureState {
        structure_state_id: StructureStateId::derived(&identity),
        source_surface_id: input.source_surface_id,
        underlying_symbol: input.underlying_symbol.clone(),
        evaluated_at: input.evaluated_at,
        open_interest_as_of: input.open_interest_as_of,
        data_tier: input.data_tier,
        unsigned_gex_dollars_per_one_percent: unsigned_gex,
        signed_gex_dollars_per_one_percent: signed_gex,
        signed_vex: sign.map(|value| value * unsigned_vex),
        signed_chex_dollars_per_day: sign.map(|value| value * unsigned_chex),
        dealer_sign: input.dealer_sign,
        confidence: input.sign_confidence,
        candidate_regime,
        confirmed_regime: tracker.confirmed,
        reason_codes: reasons,
        policy_version: policy.policy_version.to_owned(),
    })
}

fn invalid_row(row: &ExposureRow) -> bool {
    row.expiration.trim().is_empty()
        || !row.strike.is_finite()
        || row.strike <= 0.0
        || row.multiplier == 0
        || [
            row.call_gamma,
            row.put_gamma,
            row.call_vanna,
            row.put_vanna,
            row.call_charm_per_day,
            row.put_charm_per_day,
        ]
        .iter()
        .any(|value| !value.is_finite())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(sign: DealerSignEstimate) -> StructureInput {
        StructureInput {
            source_surface_id: VolSurfaceId::derived("surface"),
            underlying_symbol: "SPX".to_owned(),
            evaluated_at: Utc::now(),
            open_interest_as_of: NaiveDate::from_ymd_opt(2026, 9, 29).unwrap(),
            spot: 6_000.0,
            rows: vec![ExposureRow {
                expiration: "2026-10-02".to_owned(),
                strike: 6_000.0,
                call_open_interest: 10_000,
                put_open_interest: 10_000,
                call_gamma: 0.01,
                put_gamma: 0.01,
                call_vanna: 0.05,
                put_vanna: -0.05,
                call_charm_per_day: -0.01,
                put_charm_per_day: 0.01,
                multiplier: 100,
            }],
            dealer_sign: sign,
            sign_confidence: EstimateConfidence::Low,
            data_tier: DataTier::Retail,
            volatility_of_volatility: 0.02,
            jump_score: 0.1,
        }
    }

    #[test]
    fn one_observation_cannot_flip_gamma_regime() {
        let mut tracker = RegimeTracker::default();
        let policy = StructurePolicy::default();
        let first = compute_structure_state(
            &input(DealerSignEstimate::DealerShortOptions),
            policy,
            &mut tracker,
        )
        .unwrap();
        assert_eq!(first.candidate_regime, VolatilityRegime::ShortG);
        assert_eq!(first.confirmed_regime, VolatilityRegime::Unknown);
        for _ in 0..2 {
            compute_structure_state(
                &input(DealerSignEstimate::DealerShortOptions),
                policy,
                &mut tracker,
            )
            .unwrap();
        }
        assert_eq!(tracker.confirmed, VolatilityRegime::ShortG);
    }

    #[test]
    fn retail_unknown_sign_never_invents_signed_gex() {
        let mut tracker = RegimeTracker::default();
        let state = compute_structure_state(
            &input(DealerSignEstimate::Unknown),
            StructurePolicy::default(),
            &mut tracker,
        )
        .unwrap();
        assert!(state.signed_gex_dollars_per_one_percent.is_none());
        assert_eq!(state.candidate_regime, VolatilityRegime::Unknown);
    }
}
