use crate::OptionRight;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use thiserror::Error;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ParityQuote {
    pub contract_id: String,
    pub strike: f64,
    pub bid: f64,
    pub ask: f64,
    pub right: OptionRight,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ForwardEstimate {
    pub forward: f64,
    pub discount_factor: f64,
    pub paired_strike_count: usize,
    pub maximum_relative_deviation: f64,
    pub estimator_version: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ForwardEstimationPolicy {
    pub minimum_paired_strikes: usize,
    pub maximum_relative_deviation: f64,
}

impl Default for ForwardEstimationPolicy {
    fn default() -> Self {
        Self {
            minimum_paired_strikes: 2,
            maximum_relative_deviation: 0.01,
        }
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub enum ForwardEstimationError {
    #[error("put-call parity inputs are invalid")]
    InvalidInput,
    #[error("not enough paired call/put strikes")]
    InsufficientPairs,
    #[error("put-call parity estimates disagree beyond policy")]
    InconsistentPairs,
}

/// Estimates the option forward from executable call/put mids using
/// `C - P = discount_factor * (forward - strike)`.
///
/// # Errors
///
/// Fails closed for invalid quotes, too few paired strikes, or excessive cross-strike dispersion.
pub fn estimate_forward_from_parity(
    quotes: &[ParityQuote],
    discount_factor: f64,
    policy: ForwardEstimationPolicy,
) -> Result<ForwardEstimate, ForwardEstimationError> {
    if !discount_factor.is_finite()
        || !(0.0..=1.0).contains(&discount_factor)
        || discount_factor == 0.0
        || policy.minimum_paired_strikes == 0
        || !policy.maximum_relative_deviation.is_finite()
        || policy.maximum_relative_deviation <= 0.0
    {
        return Err(ForwardEstimationError::InvalidInput);
    }
    let mut by_strike = BTreeMap::<u64, (f64, Option<f64>, Option<f64>)>::new();
    for quote in quotes {
        if quote.contract_id.trim().is_empty()
            || !quote.strike.is_finite()
            || quote.strike <= 0.0
            || !quote.bid.is_finite()
            || !quote.ask.is_finite()
            || quote.bid < 0.0
            || quote.ask < quote.bid
        {
            continue;
        }
        let mid = f64::midpoint(quote.bid, quote.ask);
        let entry = by_strike
            .entry(quote.strike.to_bits())
            .or_insert((quote.strike, None, None));
        match quote.right {
            OptionRight::Call => entry.1 = Some(mid),
            OptionRight::Put => entry.2 = Some(mid),
        }
    }
    let mut estimates = by_strike
        .into_values()
        .filter_map(|(strike, call, put)| {
            let estimate = strike + (call? - put?) / discount_factor;
            (estimate.is_finite() && estimate > 0.0).then_some(estimate)
        })
        .collect::<Vec<_>>();
    if estimates.len() < policy.minimum_paired_strikes {
        return Err(ForwardEstimationError::InsufficientPairs);
    }
    estimates.sort_by(f64::total_cmp);
    let midpoint = estimates.len() / 2;
    let forward = if estimates.len().is_multiple_of(2) {
        f64::midpoint(estimates[midpoint - 1], estimates[midpoint])
    } else {
        estimates[midpoint]
    };
    let maximum_relative_deviation = estimates
        .iter()
        .map(|estimate| (estimate - forward).abs() / forward)
        .fold(0.0, f64::max);
    if maximum_relative_deviation > policy.maximum_relative_deviation {
        return Err(ForwardEstimationError::InconsistentPairs);
    }
    Ok(ForwardEstimate {
        forward,
        discount_factor,
        paired_strike_count: estimates.len(),
        maximum_relative_deviation,
        estimator_version: "PUT_CALL_PARITY_MEDIAN_V1".to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quote(strike: f64, mid: f64, right: OptionRight) -> ParityQuote {
        ParityQuote {
            contract_id: format!("{strike}-{right:?}"),
            strike,
            bid: mid - 0.05,
            ask: mid + 0.05,
            right,
        }
    }

    #[test]
    fn parity_estimator_uses_multiple_strikes() {
        let discount = 0.99;
        let quotes = vec![
            quote(95.0, 10.0, OptionRight::Call),
            quote(95.0, 5.05, OptionRight::Put),
            quote(100.0, 7.0, OptionRight::Call),
            quote(100.0, 7.0, OptionRight::Put),
            quote(105.0, 5.05, OptionRight::Call),
            quote(105.0, 10.0, OptionRight::Put),
        ];
        let estimate =
            estimate_forward_from_parity(&quotes, discount, ForwardEstimationPolicy::default())
                .unwrap();
        assert!((estimate.forward - 100.0).abs() < 1.0e-12);
        assert_eq!(estimate.paired_strike_count, 3);
    }

    #[test]
    fn inconsistent_pairs_fail_closed() {
        let quotes = vec![
            quote(100.0, 8.0, OptionRight::Call),
            quote(100.0, 8.0, OptionRight::Put),
            quote(110.0, 20.0, OptionRight::Call),
            quote(110.0, 1.0, OptionRight::Put),
        ];
        assert_eq!(
            estimate_forward_from_parity(&quotes, 1.0, ForwardEstimationPolicy::default()),
            Err(ForwardEstimationError::InconsistentPairs)
        );
    }
}
