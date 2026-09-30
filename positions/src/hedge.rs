use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tasty6_core::{HedgeIntentId, SnapshotId};
use thiserror::Error;

pub const SHADOW_HEDGE_AUTHORITY: &str = "SHADOW_ONLY_NO_ORDER_CAPABILITY";

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum HedgeSide {
    Buy,
    Sell,
    None,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DeltaHedgeInput {
    pub source_snapshot_id: SnapshotId,
    pub evaluated_at: DateTime<Utc>,
    pub futures_symbol: String,
    /// Current aggregate option delta in underlying units, including option multipliers.
    pub portfolio_delta: f64,
    /// Aggregate change in delta per day from charm, including multipliers.
    pub charm_delta_per_day: f64,
    pub projection_seconds: u32,
    pub gamma_dollars: f64,
    pub annualized_variance: f64,
    pub minimum_delta_band: f64,
    pub kappa: f64,
    /// Underlying delta units offset by one futures contract (ES approximately 50, MES 5).
    pub futures_delta_per_contract: f64,
    pub maximum_contracts: u32,
    pub policy_version: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HedgeIntent {
    pub hedge_intent_id: HedgeIntentId,
    pub source_snapshot_id: SnapshotId,
    pub evaluated_at: DateTime<Utc>,
    pub futures_symbol: String,
    pub side: HedgeSide,
    pub quantity: u32,
    pub projected_portfolio_delta: f64,
    pub hedge_band: f64,
    pub futures_delta_per_contract: f64,
    pub reason_codes: Vec<String>,
    pub policy_version: String,
    pub authority: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ShadowFuturesQuote {
    pub symbol: String,
    pub bid_micros: i64,
    pub ask_micros: i64,
    pub source_timestamp: DateTime<Utc>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ShadowHedgeFill {
    pub hedge_intent_id: HedgeIntentId,
    pub symbol: String,
    pub side: HedgeSide,
    pub quantity: u32,
    pub fill_price_micros: i64,
    pub commission_and_fees_micros: i64,
    pub source_timestamp: DateTime<Utc>,
    pub authority: String,
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub enum HedgeError {
    #[error("hedge input or policy is invalid")]
    InvalidInput,
}

/// Calculates a shadow futures hedge intent. This type cannot be converted into a broker order.
///
/// # Errors
///
/// Returns an error for invalid delta, variance, conversion, bounds, or policy inputs.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub fn calculate_shadow_hedge(input: &DeltaHedgeInput) -> Result<HedgeIntent, HedgeError> {
    let values = [
        input.portfolio_delta,
        input.charm_delta_per_day,
        input.gamma_dollars,
        input.annualized_variance,
        input.minimum_delta_band,
        input.kappa,
        input.futures_delta_per_contract,
    ];
    if input.futures_symbol.trim().is_empty()
        || input.projection_seconds == 0
        || input.maximum_contracts == 0
        || input.policy_version.trim().is_empty()
        || values.iter().any(|value| !value.is_finite())
        || input.annualized_variance < 0.0
        || input.minimum_delta_band < 0.0
        || input.kappa < 0.0
        || input.futures_delta_per_contract <= 0.0
    {
        return Err(HedgeError::InvalidInput);
    }
    let projected_days = f64::from(input.projection_seconds) / 86_400.0;
    let projected_years = f64::from(input.projection_seconds) / (365.0 * 86_400.0);
    let projected_delta = input.portfolio_delta + input.charm_delta_per_day * projected_days;
    let stochastic_band = input.kappa
        * (input.gamma_dollars.abs() * input.annualized_variance * projected_years).sqrt();
    let hedge_band = input.minimum_delta_band.max(stochastic_band);
    let raw_contracts = (-projected_delta / input.futures_delta_per_contract).round();
    let bounded_contracts = raw_contracts.abs().min(f64::from(input.maximum_contracts)) as u32;
    let outside_band = projected_delta.abs() > hedge_band && bounded_contracts > 0;
    let (side, quantity, reasons) = if !outside_band {
        (
            HedgeSide::None,
            0,
            vec!["DELTA_INSIDE_HEDGE_BAND".to_owned()],
        )
    } else if raw_contracts > 0.0 {
        (
            HedgeSide::Buy,
            bounded_contracts,
            vec!["NEGATIVE_DELTA_OUTSIDE_BAND".to_owned()],
        )
    } else {
        (
            HedgeSide::Sell,
            bounded_contracts,
            vec!["POSITIVE_DELTA_OUTSIDE_BAND".to_owned()],
        )
    };
    let identity = format!(
        "shadow-hedge/{}/{}/{}/{side:?}/{quantity}/{}",
        input.source_snapshot_id, input.evaluated_at, input.futures_symbol, input.policy_version
    );
    Ok(HedgeIntent {
        hedge_intent_id: HedgeIntentId::derived(&identity),
        source_snapshot_id: input.source_snapshot_id,
        evaluated_at: input.evaluated_at,
        futures_symbol: input.futures_symbol.clone(),
        side,
        quantity,
        projected_portfolio_delta: projected_delta,
        hedge_band,
        futures_delta_per_contract: input.futures_delta_per_contract,
        reason_codes: reasons,
        policy_version: input.policy_version.clone(),
        authority: SHADOW_HEDGE_AUTHORITY.to_owned(),
    })
}

/// Applies a conservative hypothetical fill to a shadow intent. No adapter or order type exists.
///
/// # Errors
///
/// Returns an error for mismatched symbols, invalid quotes/fees, or fixed-point overflow.
pub fn simulate_shadow_hedge_fill(
    intent: &HedgeIntent,
    quote: &ShadowFuturesQuote,
    fee_micros_per_contract: i64,
) -> Result<Option<ShadowHedgeFill>, HedgeError> {
    if quote.symbol != intent.futures_symbol
        || quote.bid_micros <= 0
        || quote.ask_micros < quote.bid_micros
        || fee_micros_per_contract < 0
    {
        return Err(HedgeError::InvalidInput);
    }
    if intent.side == HedgeSide::None || intent.quantity == 0 {
        return Ok(None);
    }
    let fill_price_micros = match intent.side {
        HedgeSide::Buy => quote.ask_micros,
        HedgeSide::Sell => quote.bid_micros,
        HedgeSide::None => return Ok(None),
    };
    let fees = fee_micros_per_contract
        .checked_mul(i64::from(intent.quantity))
        .ok_or(HedgeError::InvalidInput)?;
    Ok(Some(ShadowHedgeFill {
        hedge_intent_id: intent.hedge_intent_id,
        symbol: quote.symbol.clone(),
        side: intent.side,
        quantity: intent.quantity,
        fill_price_micros,
        commission_and_fees_micros: fees,
        source_timestamp: quote.source_timestamp,
        authority: SHADOW_HEDGE_AUTHORITY.to_owned(),
    }))
}

/// Marks hypothetical futures P&L using fixed-point prices and point value.
///
/// # Errors
///
/// Returns an error for invalid prices/multipliers or fixed-point overflow.
pub fn shadow_hedge_pnl_micros(
    fill: &ShadowHedgeFill,
    exit_price_micros: i64,
    point_value_dollars: u32,
) -> Result<i64, HedgeError> {
    if exit_price_micros <= 0 || point_value_dollars == 0 {
        return Err(HedgeError::InvalidInput);
    }
    let signed_move = match fill.side {
        HedgeSide::Buy => exit_price_micros.checked_sub(fill.fill_price_micros),
        HedgeSide::Sell => fill.fill_price_micros.checked_sub(exit_price_micros),
        HedgeSide::None => Some(0),
    }
    .ok_or(HedgeError::InvalidInput)?;
    signed_move
        .checked_mul(i64::from(point_value_dollars))
        .and_then(|value| value.checked_mul(i64::from(fill.quantity)))
        .and_then(|value| value.checked_sub(fill.commission_and_fees_micros))
        .ok_or(HedgeError::InvalidInput)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shadow_hedge_is_banded_and_bounded() {
        let intent = calculate_shadow_hedge(&DeltaHedgeInput {
            source_snapshot_id: SnapshotId::derived("snapshot"),
            evaluated_at: Utc::now(),
            futures_symbol: "MESZ6".to_owned(),
            portfolio_delta: 180.0,
            charm_delta_per_day: 10.0,
            projection_seconds: 300,
            gamma_dollars: 25_000.0,
            annualized_variance: 0.04,
            minimum_delta_band: 20.0,
            kappa: 1.5,
            futures_delta_per_contract: 5.0,
            maximum_contracts: 4,
            policy_version: "hedge-v1".to_owned(),
        })
        .unwrap();
        assert_eq!(intent.side, HedgeSide::Sell);
        assert_eq!(intent.quantity, 4);
        assert_eq!(intent.authority, SHADOW_HEDGE_AUTHORITY);
        let fill = simulate_shadow_hedge_fill(
            &intent,
            &ShadowFuturesQuote {
                symbol: "MESZ6".to_owned(),
                bid_micros: 6_000_000_000,
                ask_micros: 6_000_250_000,
                source_timestamp: Utc::now(),
            },
            1_000_000,
        )
        .unwrap()
        .unwrap();
        let pnl = shadow_hedge_pnl_micros(&fill, 5_999_000_000, 5).unwrap();
        assert!(pnl > 0);
    }
}
