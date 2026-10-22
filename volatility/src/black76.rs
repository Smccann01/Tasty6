use serde::{Deserialize, Serialize};
use std::f64::consts::PI;
use thiserror::Error;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum OptionRight {
    Call,
    Put,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Black76Input {
    pub forward: f64,
    pub strike: f64,
    pub time_years: f64,
    pub discount_factor: f64,
    pub volatility: f64,
    pub right: OptionRight,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Black76Value {
    pub price: f64,
    /// Sensitivity to one absolute volatility unit (1.00 = 100 volatility points).
    pub vega: f64,
    pub forward_delta: f64,
    pub forward_gamma: f64,
    /// Change in forward delta per absolute volatility unit.
    pub forward_vanna: f64,
    /// Change in forward delta per calendar day, holding forward and discount factor fixed.
    pub forward_charm_per_day: f64,
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub enum Black76Error {
    #[error("Black-76 inputs must be finite and economically valid")]
    InvalidInput,
    #[error("option price violates discounted intrinsic/upper bounds")]
    PriceOutsideBounds,
    #[error("implied-volatility inversion did not converge")]
    NoConvergence,
}

/// Prices a European option on a forward under Black-76.
///
/// # Errors
///
/// Returns an error when price, time, discount, or volatility inputs are invalid.
pub fn black76(input: Black76Input) -> Result<Black76Value, Black76Error> {
    validate(input)?;
    let root_t = input.time_years.sqrt();
    let vol_root_t = input.volatility * root_t;
    let d1 = ((input.forward / input.strike).ln()
        + 0.5 * input.volatility * input.volatility * input.time_years)
        / vol_root_t;
    let d2 = d1 - vol_root_t;
    let density = (-0.5 * d1 * d1).exp() / (2.0 * PI).sqrt();
    let (price, forward_delta) = match input.right {
        OptionRight::Call => (
            input.discount_factor
                * (input.forward * normal_cdf(d1) - input.strike * normal_cdf(d2)),
            input.discount_factor * normal_cdf(d1),
        ),
        OptionRight::Put => (
            input.discount_factor
                * (input.strike * normal_cdf(-d2) - input.forward * normal_cdf(-d1)),
            input.discount_factor * (normal_cdf(d1) - 1.0),
        ),
    };
    let d1_time_derivative = -(input.forward / input.strike).ln()
        / (2.0 * input.volatility * input.time_years.powf(1.5))
        + input.volatility / (4.0 * root_t);
    Ok(Black76Value {
        price,
        vega: input.discount_factor * input.forward * density * root_t,
        forward_delta,
        forward_gamma: input.discount_factor * density
            / (input.forward * input.volatility * root_t),
        forward_vanna: -input.discount_factor * density * d2 / input.volatility,
        forward_charm_per_day: -input.discount_factor * density * d1_time_derivative / 365.0,
    })
}

/// Deterministically inverts an observed European option price with bounded bisection.
///
/// # Errors
///
/// Returns an error for invalid inputs, violated arbitrage bounds, or non-convergence.
pub fn implied_volatility(
    price: f64,
    mut input: Black76Input,
    tolerance: f64,
    maximum_iterations: u32,
) -> Result<f64, Black76Error> {
    validate(input)?;
    if !price.is_finite() || !tolerance.is_finite() || tolerance <= 0.0 || maximum_iterations == 0 {
        return Err(Black76Error::InvalidInput);
    }
    let intrinsic = input.discount_factor
        * match input.right {
            OptionRight::Call => (input.forward - input.strike).max(0.0),
            OptionRight::Put => (input.strike - input.forward).max(0.0),
        };
    let upper = input.discount_factor
        * match input.right {
            OptionRight::Call => input.forward,
            OptionRight::Put => input.strike,
        };
    if price < intrinsic - tolerance || price > upper + tolerance {
        return Err(Black76Error::PriceOutsideBounds);
    }
    if (price - intrinsic).abs() <= tolerance {
        return Ok(0.0);
    }
    let mut low = 1.0e-8;
    let mut high = 5.0;
    input.volatility = high;
    while black76(input)?.price < price && high < 20.0 {
        high *= 2.0;
        input.volatility = high;
    }
    if black76(input)?.price < price {
        return Err(Black76Error::NoConvergence);
    }
    for _ in 0..maximum_iterations {
        let mid = f64::midpoint(low, high);
        input.volatility = mid;
        let modeled = black76(input)?.price;
        if (modeled - price).abs() <= tolerance {
            return Ok(mid);
        }
        if modeled < price {
            low = mid;
        } else {
            high = mid;
        }
    }
    let result = f64::midpoint(low, high);
    input.volatility = result;
    ((black76(input)?.price - price).abs() <= tolerance * 4.0)
        .then_some(result)
        .ok_or(Black76Error::NoConvergence)
}

fn validate(input: Black76Input) -> Result<(), Black76Error> {
    let values = [
        input.forward,
        input.strike,
        input.time_years,
        input.discount_factor,
        input.volatility,
    ];
    if values.iter().any(|value| !value.is_finite())
        || input.forward <= 0.0
        || input.strike <= 0.0
        || input.time_years <= 0.0
        || input.discount_factor <= 0.0
        || input.discount_factor > 1.5
        || input.volatility <= 0.0
    {
        return Err(Black76Error::InvalidInput);
    }
    Ok(())
}

// Abramowitz-Stegun 7.1.26; deterministic and sufficiently accurate for inversion seeds/tests.
fn normal_cdf(value: f64) -> f64 {
    let x = value.abs();
    let t = 1.0 / (1.0 + 0.231_641_9 * x);
    let polynomial = t
        * (0.319_381_530
            + t * (-0.356_563_782
                + t * (1.781_477_937 + t * (-1.821_255_978 + t * 1.330_274_429))));
    let tail = (-0.5 * x * x).exp() / (2.0 * PI).sqrt() * polynomial;
    if value >= 0.0 { 1.0 - tail } else { tail }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn price_and_inversion_round_trip() {
        for right in [OptionRight::Call, OptionRight::Put] {
            let input = Black76Input {
                forward: 6_000.0,
                strike: 6_050.0,
                time_years: 14.0 / 365.0,
                discount_factor: 0.998,
                volatility: 0.22,
                right,
            };
            let price = black76(input).unwrap().price;
            let recovered = implied_volatility(price, input, 1.0e-9, 160).unwrap();
            assert!((recovered - input.volatility).abs() < 1.0e-7);
        }
    }

    #[test]
    fn impossible_price_fails_closed() {
        let input = Black76Input {
            forward: 100.0,
            strike: 100.0,
            time_years: 0.1,
            discount_factor: 1.0,
            volatility: 0.2,
            right: OptionRight::Call,
        };
        assert_eq!(
            implied_volatility(200.0, input, 1.0e-8, 100),
            Err(Black76Error::PriceOutsideBounds)
        );
    }
}
