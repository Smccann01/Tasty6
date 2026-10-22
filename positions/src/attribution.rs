use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tasty6_core::VolAttributionId;
use thiserror::Error;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AttributionStatus {
    Reconciled,
    ResidualAboveTolerance,
}

#[derive(Clone, Debug, PartialEq)]
pub struct VolAttributionInput {
    pub trade_id: String,
    pub evaluated_at: DateTime<Utc>,
    pub total_pnl_micros: i64,
    pub directional_delta_micros: i64,
    pub gamma_variance_gap_micros: i64,
    pub vega_surface_micros: i64,
    pub vanna_charm_micros: i64,
    pub theta_carry_micros: i64,
    pub hedge_pnl_micros: i64,
    pub slippage_and_fees_micros: i64,
    pub reconciliation_tolerance_micros: i64,
    pub model_version: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct VolAttribution {
    pub attribution_id: VolAttributionId,
    pub trade_id: String,
    pub evaluated_at: DateTime<Utc>,
    pub total_pnl_micros: i64,
    pub directional_delta_micros: i64,
    pub gamma_variance_gap_micros: i64,
    pub vega_surface_micros: i64,
    pub vanna_charm_micros: i64,
    pub theta_carry_micros: i64,
    pub hedge_pnl_micros: i64,
    pub slippage_and_fees_micros: i64,
    pub unexplained_micros: i64,
    pub status: AttributionStatus,
    pub model_version: String,
    pub authority: String,
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub enum AttributionError {
    #[error("attribution identity, tolerance, or fixed-point sum is invalid")]
    InvalidInput,
}

/// Reconciles fixed-point P&L components and exposes rather than hides unexplained residual.
///
/// # Errors
///
/// Returns an error for missing identity, invalid tolerance, or fixed-point overflow.
pub fn reconcile_volatility_attribution(
    input: &VolAttributionInput,
) -> Result<VolAttribution, AttributionError> {
    if input.trade_id.trim().is_empty()
        || input.model_version.trim().is_empty()
        || input.reconciliation_tolerance_micros < 0
    {
        return Err(AttributionError::InvalidInput);
    }
    let explained = [
        input.directional_delta_micros,
        input.gamma_variance_gap_micros,
        input.vega_surface_micros,
        input.vanna_charm_micros,
        input.theta_carry_micros,
        input.hedge_pnl_micros,
        input.slippage_and_fees_micros,
    ]
    .into_iter()
    .try_fold(0_i64, i64::checked_add)
    .ok_or(AttributionError::InvalidInput)?;
    let unexplained = input
        .total_pnl_micros
        .checked_sub(explained)
        .ok_or(AttributionError::InvalidInput)?;
    let status =
        if unexplained.unsigned_abs() <= input.reconciliation_tolerance_micros.unsigned_abs() {
            AttributionStatus::Reconciled
        } else {
            AttributionStatus::ResidualAboveTolerance
        };
    let identity = format!(
        "vol-attribution/{}/{}/{}/{}/{}",
        input.trade_id,
        input.evaluated_at,
        input.total_pnl_micros,
        unexplained,
        input.model_version
    );
    Ok(VolAttribution {
        attribution_id: VolAttributionId::derived(&identity),
        trade_id: input.trade_id.clone(),
        evaluated_at: input.evaluated_at,
        total_pnl_micros: input.total_pnl_micros,
        directional_delta_micros: input.directional_delta_micros,
        gamma_variance_gap_micros: input.gamma_variance_gap_micros,
        vega_surface_micros: input.vega_surface_micros,
        vanna_charm_micros: input.vanna_charm_micros,
        theta_carry_micros: input.theta_carry_micros,
        hedge_pnl_micros: input.hedge_pnl_micros,
        slippage_and_fees_micros: input.slippage_and_fees_micros,
        unexplained_micros: unexplained,
        status,
        model_version: input.model_version.clone(),
        authority: "RESEARCH_ATTRIBUTION_ONLY".to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attribution_reconciles_to_fixed_point_total() {
        let result = reconcile_volatility_attribution(&VolAttributionInput {
            trade_id: "trade-1".to_owned(),
            evaluated_at: Utc::now(),
            total_pnl_micros: -45_000_000,
            directional_delta_micros: 10_000_000,
            gamma_variance_gap_micros: 31_000_000,
            vega_surface_micros: -46_000_000,
            vanna_charm_micros: -12_000_000,
            theta_carry_micros: 0,
            hedge_pnl_micros: -13_000_000,
            slippage_and_fees_micros: -15_000_000,
            reconciliation_tolerance_micros: 1,
            model_version: "attribution-v1".to_owned(),
        })
        .unwrap();
        assert_eq!(result.unexplained_micros, 0);
        assert_eq!(result.status, AttributionStatus::Reconciled);
    }
}
