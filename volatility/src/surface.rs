use crate::{Black76Input, OptionRight, implied_volatility};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tasty6_core::{SnapshotId, VolSurfaceId};
use thiserror::Error;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DataTier {
    Retail,
    Institutional,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SurfaceAuthority {
    HealthyResearch,
    DegradedResearch,
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SviParameters {
    pub a: f64,
    pub b: f64,
    pub rho: f64,
    pub m: f64,
    pub sigma: f64,
}

impl SviParameters {
    #[must_use]
    pub fn total_variance(self, log_moneyness: f64) -> f64 {
        let centered = log_moneyness - self.m;
        self.a
            + self.b
                * (self.rho * centered + (centered * centered + self.sigma * self.sigma).sqrt())
    }

    #[must_use]
    pub fn is_admissible(self) -> bool {
        [self.a, self.b, self.rho, self.m, self.sigma]
            .iter()
            .all(|value| value.is_finite())
            && self.b >= 0.0
            && self.sigma > 0.0
            && self.rho.abs() < 1.0
            && self.a + self.b * self.sigma * (1.0 - self.rho * self.rho).sqrt() >= 0.0
            && self.b * (1.0 + self.rho) <= 2.0
            && self.b * (1.0 - self.rho) <= 2.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SviPoint {
    pub log_moneyness: f64,
    pub total_variance: f64,
    pub weight: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SurfaceQuote {
    pub contract_id: String,
    pub strike: f64,
    pub bid: f64,
    pub ask: f64,
    pub right: OptionRight,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ExpirySurfaceInput {
    pub expiry: String,
    pub observed_at: DateTime<Utc>,
    pub forward: f64,
    pub discount_factor: f64,
    pub time_years: f64,
    pub quotes: Vec<SurfaceQuote>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SurfaceResidual {
    pub contract_id: String,
    pub strike: f64,
    pub market_total_variance: f64,
    pub fitted_total_variance: f64,
    pub residual_total_variance: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExpirySurface {
    pub expiry: String,
    pub observed_at: DateTime<Utc>,
    pub forward: f64,
    pub discount_factor: f64,
    pub time_years: f64,
    pub parameters: Option<SviParameters>,
    pub weighted_rmse_total_variance: Option<f64>,
    pub input_quote_count: usize,
    pub fitted_point_count: usize,
    pub residuals: Vec<SurfaceResidual>,
    pub authority: SurfaceAuthority,
    pub reason_codes: Vec<String>,
    pub fit_version: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VolSurfaceSnapshot {
    pub surface_id: VolSurfaceId,
    pub source_snapshot_id: SnapshotId,
    pub underlying_symbol: String,
    pub observed_at: DateTime<Utc>,
    pub data_tier: DataTier,
    pub authority: SurfaceAuthority,
    pub expiries: Vec<ExpirySurface>,
    pub reason_codes: Vec<String>,
    pub surface_version: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SurfaceFitPolicy {
    pub minimum_points: usize,
    pub maximum_relative_spread: f64,
    pub inversion_tolerance: f64,
    pub maximum_fit_rmse: f64,
    pub fit_version: String,
}

impl Default for SurfaceFitPolicy {
    fn default() -> Self {
        Self {
            minimum_points: 5,
            maximum_relative_spread: 0.50,
            inversion_tolerance: 1.0e-8,
            maximum_fit_rmse: 0.01,
            fit_version: "RAW_SVI_DETERMINISTIC_V1".to_owned(),
        }
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub enum SurfaceFitError {
    #[error("SVI points or policy are invalid")]
    InvalidInput,
    #[error("not enough valid volatility points")]
    InsufficientPoints,
    #[error("no admissible SVI fit was found")]
    NoAdmissibleFit,
}

/// Fits one deterministic raw-SVI slice. It returns no curve when admissibility is not earned.
///
/// # Errors
///
/// Returns an error for invalid/insufficient points or when no admissible fit is found.
pub fn fit_svi(
    points: &[SviPoint],
    minimum_points: usize,
) -> Result<(SviParameters, f64), SurfaceFitError> {
    if minimum_points < 5
        || points.len() < minimum_points
        || points.iter().any(|point| {
            !point.log_moneyness.is_finite()
                || !point.total_variance.is_finite()
                || point.total_variance <= 0.0
                || !point.weight.is_finite()
                || point.weight <= 0.0
        })
    {
        return Err(if points.len() < minimum_points {
            SurfaceFitError::InsufficientPoints
        } else {
            SurfaceFitError::InvalidInput
        });
    }
    let weight_sum = points.iter().map(|point| point.weight).sum::<f64>();
    let mean_k = points
        .iter()
        .map(|point| point.log_moneyness * point.weight)
        .sum::<f64>()
        / weight_sum;
    let min_w = points
        .iter()
        .map(|point| point.total_variance)
        .fold(f64::INFINITY, f64::min);
    let min_k = points
        .iter()
        .map(|point| point.log_moneyness)
        .fold(f64::INFINITY, f64::min);
    let max_k = points
        .iter()
        .map(|point| point.log_moneyness)
        .fold(f64::NEG_INFINITY, f64::max);
    let span = (max_k - min_k).max(0.05);
    let mut best: Option<(SviParameters, f64)> = None;
    for rho in [-0.75, -0.35, 0.0, 0.35, 0.75] {
        for sigma in [0.05, 0.15, 0.35, 0.75] {
            let seed = SviParameters {
                a: (min_w * 0.50).max(0.0),
                b: (min_w / span).clamp(0.01, 1.0),
                rho,
                m: mean_k,
                sigma,
            };
            if let Some(candidate) = coordinate_descent(points, seed)
                && best.is_none_or(|(_, score)| candidate.1 < score)
            {
                best = Some(candidate);
            }
        }
    }
    best.ok_or(SurfaceFitError::NoAdmissibleFit)
}

/// Converts executable quote observations into one fitted expiry slice.
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn build_expiry_surface(
    input: &ExpirySurfaceInput,
    policy: &SurfaceFitPolicy,
) -> ExpirySurface {
    let mut points = Vec::new();
    let mut observations = Vec::new();
    let input_valid = !input.expiry.trim().is_empty()
        && input.forward.is_finite()
        && input.forward > 0.0
        && input.discount_factor.is_finite()
        && input.discount_factor > 0.0
        && input.time_years.is_finite()
        && input.time_years > 0.0
        && policy.minimum_points >= 5
        && policy.maximum_relative_spread.is_finite()
        && policy.maximum_relative_spread > 0.0;
    if input_valid {
        for quote in &input.quotes {
            if quote.contract_id.trim().is_empty()
                || !quote.strike.is_finite()
                || quote.strike <= 0.0
                || !quote.bid.is_finite()
                || !quote.ask.is_finite()
                || quote.bid < 0.0
                || quote.ask <= quote.bid
            {
                continue;
            }
            let mid = f64::midpoint(quote.bid, quote.ask);
            if (quote.ask - quote.bid) / mid > policy.maximum_relative_spread {
                continue;
            }
            let inversion = Black76Input {
                forward: input.forward,
                strike: quote.strike,
                time_years: input.time_years,
                discount_factor: input.discount_factor,
                volatility: 0.2,
                right: quote.right,
            };
            let Ok(volatility) =
                implied_volatility(mid, inversion, policy.inversion_tolerance, 160)
            else {
                continue;
            };
            if volatility <= 0.0 {
                continue;
            }
            let log_moneyness = (quote.strike / input.forward).ln();
            let total_variance = volatility * volatility * input.time_years;
            let relative_spread = (quote.ask - quote.bid) / mid;
            let weight = 1.0 / (relative_spread * relative_spread).max(1.0e-6);
            points.push(SviPoint {
                log_moneyness,
                total_variance,
                weight,
            });
            observations.push((quote, log_moneyness, total_variance));
        }
    }
    let fit = fit_svi(&points, policy.minimum_points);
    let (mut parameters, rmse, mut reasons) = match fit {
        Ok((parameters, rmse)) => (Some(parameters), Some(rmse), Vec::new()),
        Err(SurfaceFitError::InsufficientPoints) => {
            (None, None, vec!["INSUFFICIENT_VALID_IV_POINTS".to_owned()])
        }
        Err(SurfaceFitError::NoAdmissibleFit) => {
            (None, None, vec!["NO_ADMISSIBLE_SVI_FIT".to_owned()])
        }
        Err(SurfaceFitError::InvalidInput) => {
            (None, None, vec!["INVALID_SURFACE_INPUT".to_owned()])
        }
    };
    let mut residuals = Vec::new();
    if let Some(parameters) = parameters {
        residuals.extend(observations.into_iter().map(
            |(quote, log_moneyness, market_total_variance)| {
                let fitted_total_variance = parameters.total_variance(log_moneyness);
                SurfaceResidual {
                    contract_id: quote.contract_id.clone(),
                    strike: quote.strike,
                    market_total_variance,
                    fitted_total_variance,
                    residual_total_variance: market_total_variance - fitted_total_variance,
                }
            },
        ));
    }
    if let Some(fitted) = parameters {
        let bounds = points
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), point| {
                (low.min(point.log_moneyness), high.max(point.log_moneyness))
            });
        if !is_butterfly_arbitrage_free(fitted, bounds.0, bounds.1) {
            parameters = None;
            residuals.clear();
            reasons.push("BUTTERFLY_ARBITRAGE_DETECTED".to_owned());
        }
    }
    let authority = if parameters.is_none() {
        SurfaceAuthority::Unavailable
    } else if rmse.is_some_and(|value| value > policy.maximum_fit_rmse) {
        reasons.push("FIT_RMSE_ABOVE_POLICY".to_owned());
        SurfaceAuthority::DegradedResearch
    } else {
        SurfaceAuthority::HealthyResearch
    };
    ExpirySurface {
        expiry: input.expiry.clone(),
        observed_at: input.observed_at,
        forward: input.forward,
        discount_factor: input.discount_factor,
        time_years: input.time_years,
        parameters,
        weighted_rmse_total_variance: rmse,
        input_quote_count: input.quotes.len(),
        fitted_point_count: points.len(),
        residuals,
        authority,
        reason_codes: reasons,
        fit_version: policy.fit_version.clone(),
    }
}

/// Checks the raw-SVI risk-neutral density condition over and beyond the observed strike range.
/// The padded deterministic grid catches local butterfly arbitrage without extrapolating the
/// surface into trading authority.
#[must_use]
pub fn is_butterfly_arbitrage_free(
    parameters: SviParameters,
    minimum_log_moneyness: f64,
    maximum_log_moneyness: f64,
) -> bool {
    if !parameters.is_admissible()
        || !minimum_log_moneyness.is_finite()
        || !maximum_log_moneyness.is_finite()
        || minimum_log_moneyness >= maximum_log_moneyness
    {
        return false;
    }
    let low = (minimum_log_moneyness - 0.25).max(-5.0);
    let high = (maximum_log_moneyness + 0.25).min(5.0);
    (0..=200).all(|step| {
        let fraction = f64::from(step) / 200.0;
        svi_density_condition(parameters, low + fraction * (high - low)) >= -1.0e-10
    })
}

fn svi_density_condition(parameters: SviParameters, k: f64) -> f64 {
    let centered = k - parameters.m;
    let root = (centered * centered + parameters.sigma * parameters.sigma).sqrt();
    let variance = parameters.total_variance(k);
    if !variance.is_finite() || variance <= 0.0 || root <= 0.0 {
        return f64::NEG_INFINITY;
    }
    let first = parameters.b * (parameters.rho + centered / root);
    let second = parameters.b * parameters.sigma * parameters.sigma / root.powi(3);
    (1.0 - k * first / (2.0 * variance)).powi(2) - first * first * (1.0 / variance + 0.25) / 4.0
        + second / 2.0
}

/// Assembles immutable multi-expiry evidence and rejects calendar inversions on a fixed grid.
#[must_use]
pub fn build_surface_snapshot(
    source_snapshot_id: SnapshotId,
    underlying_symbol: &str,
    observed_at: DateTime<Utc>,
    data_tier: DataTier,
    mut expiries: Vec<ExpirySurface>,
) -> VolSurfaceSnapshot {
    expiries.sort_by(|left, right| left.time_years.total_cmp(&right.time_years));
    let mut reasons = Vec::new();
    for pair in expiries.windows(2) {
        match calendar_check(&pair[0], &pair[1]) {
            CalendarCheck::Consistent | CalendarCheck::Unavailable => {}
            CalendarCheck::Inversion => reasons.push(format!(
                "CALENDAR_VARIANCE_INVERSION:{}:{}",
                pair[0].expiry, pair[1].expiry
            )),
            CalendarCheck::NoOverlap => reasons.push(format!(
                "CALENDAR_CHECK_NO_MONEYNESS_OVERLAP:{}:{}",
                pair[0].expiry, pair[1].expiry
            )),
        }
    }
    let authority = if expiries.is_empty()
        || expiries
            .iter()
            .all(|expiry| expiry.authority == SurfaceAuthority::Unavailable)
    {
        SurfaceAuthority::Unavailable
    } else if !reasons.is_empty()
        || expiries
            .iter()
            .any(|expiry| expiry.authority != SurfaceAuthority::HealthyResearch)
    {
        SurfaceAuthority::DegradedResearch
    } else {
        SurfaceAuthority::HealthyResearch
    };
    let identity = format!(
        "surface/{source_snapshot_id}/{underlying_symbol}/{observed_at}/{}",
        expiries
            .iter()
            .map(|expiry| format!("{}:{:?}", expiry.expiry, expiry.parameters))
            .collect::<Vec<_>>()
            .join("|")
    );
    VolSurfaceSnapshot {
        surface_id: VolSurfaceId::derived(&identity),
        source_snapshot_id,
        underlying_symbol: underlying_symbol.to_owned(),
        observed_at,
        data_tier,
        authority,
        expiries,
        reason_codes: reasons,
        surface_version: "VOL_SURFACE_SNAPSHOT_V1".to_owned(),
    }
}

fn coordinate_descent(points: &[SviPoint], seed: SviParameters) -> Option<(SviParameters, f64)> {
    let mut current = clamp_parameters(seed);
    let mut score = objective(points, current)?;
    let mut steps = [0.02, 0.10, 0.10, 0.05, 0.10];
    for _ in 0..240 {
        let mut improved = false;
        for index in 0..5 {
            for direction in [-1.0, 1.0] {
                let mut values = [current.a, current.b, current.rho, current.m, current.sigma];
                values[index] += direction * steps[index];
                let candidate = clamp_parameters(SviParameters {
                    a: values[0],
                    b: values[1],
                    rho: values[2],
                    m: values[3],
                    sigma: values[4],
                });
                if let Some(candidate_score) = objective(points, candidate)
                    && candidate_score < score
                {
                    current = candidate;
                    score = candidate_score;
                    improved = true;
                }
            }
        }
        if !improved {
            for step in &mut steps {
                *step *= 0.5;
            }
            if steps.iter().all(|step| *step < 1.0e-7) {
                break;
            }
        }
    }
    current.is_admissible().then_some((current, score.sqrt()))
}

fn clamp_parameters(value: SviParameters) -> SviParameters {
    SviParameters {
        a: value.a.clamp(-1.0, 4.0),
        b: value.b.clamp(1.0e-8, 1.999),
        rho: value.rho.clamp(-0.999, 0.999),
        m: value.m.clamp(-3.0, 3.0),
        sigma: value.sigma.clamp(1.0e-5, 5.0),
    }
}

fn objective(points: &[SviPoint], parameters: SviParameters) -> Option<f64> {
    if !parameters.is_admissible() {
        return None;
    }
    let weight_sum = points.iter().map(|point| point.weight).sum::<f64>();
    let squared_error = points
        .iter()
        .map(|point| {
            let residual = parameters.total_variance(point.log_moneyness) - point.total_variance;
            point.weight * residual * residual
        })
        .sum::<f64>();
    let result = squared_error / weight_sum;
    result.is_finite().then_some(result)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum CalendarCheck {
    Consistent,
    Inversion,
    NoOverlap,
    Unavailable,
}

fn calendar_check(shorter: &ExpirySurface, longer: &ExpirySurface) -> CalendarCheck {
    let (Some(short), Some(long)) = (shorter.parameters, longer.parameters) else {
        return CalendarCheck::Unavailable;
    };
    let bounds = |surface: &ExpirySurface| {
        surface
            .residuals
            .iter()
            .map(|residual| (residual.strike / surface.forward).ln())
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), value| {
                (low.min(value), high.max(value))
            })
    };
    let (short_low, short_high) = bounds(shorter);
    let (long_low, long_high) = bounds(longer);
    let low = short_low.max(long_low);
    let high = short_high.min(long_high);
    if !low.is_finite() || !high.is_finite() || low >= high {
        return CalendarCheck::NoOverlap;
    }
    if (0..=20).all(|step| {
        let fraction = f64::from(step) / 20.0;
        let log_moneyness = low + fraction * (high - low);
        long.total_variance(log_moneyness) + 1.0e-8 >= short.total_variance(log_moneyness)
    }) {
        CalendarCheck::Consistent
    } else {
        CalendarCheck::Inversion
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Black76Input, black76};

    #[test]
    fn raw_svi_fit_is_deterministic_and_admissible() {
        let expected = SviParameters {
            a: 0.02,
            b: 0.12,
            rho: -0.35,
            m: 0.01,
            sigma: 0.18,
        };
        let points = (-8..=8)
            .map(|index| {
                let k = f64::from(index) * 0.04;
                SviPoint {
                    log_moneyness: k,
                    total_variance: expected.total_variance(k),
                    weight: 1.0,
                }
            })
            .collect::<Vec<_>>();
        let first = fit_svi(&points, 5).unwrap();
        let second = fit_svi(&points, 5).unwrap();
        assert_eq!(first, second);
        assert!(first.0.is_admissible());
        assert!(first.1 < 0.002);
    }

    #[test]
    fn lee_admissibility_alone_does_not_bypass_butterfly_check() {
        let locally_arbitrageable = SviParameters {
            a: 0.0,
            b: 1.9,
            rho: 0.0,
            m: 0.0,
            sigma: 0.01,
        };
        assert!(locally_arbitrageable.is_admissible());
        assert!(!is_butterfly_arbitrage_free(
            locally_arbitrageable,
            -0.10,
            0.10
        ));
    }

    #[test]
    fn calendar_check_fails_closed_without_overlapping_moneyness() {
        let parameters = SviParameters {
            a: 0.02,
            b: 0.1,
            rho: -0.2,
            m: 0.0,
            sigma: 0.2,
        };
        let slice = |expiry: &str, time_years: f64, strikes: [f64; 2]| ExpirySurface {
            expiry: expiry.to_owned(),
            observed_at: Utc::now(),
            forward: 100.0,
            discount_factor: 1.0,
            time_years,
            parameters: Some(parameters),
            weighted_rmse_total_variance: Some(0.0),
            input_quote_count: 2,
            fitted_point_count: 2,
            residuals: strikes
                .into_iter()
                .enumerate()
                .map(|(index, strike)| SurfaceResidual {
                    contract_id: format!("contract-{index}"),
                    strike,
                    market_total_variance: 0.04,
                    fitted_total_variance: 0.04,
                    residual_total_variance: 0.0,
                })
                .collect(),
            authority: SurfaceAuthority::HealthyResearch,
            reason_codes: Vec::new(),
            fit_version: "test".to_owned(),
        };
        assert_eq!(
            calendar_check(
                &slice("2026-10-01", 0.1, [70.0, 80.0]),
                &slice("2026-11-01", 0.2, [120.0, 130.0])
            ),
            CalendarCheck::NoOverlap
        );
    }

    #[test]
    fn quote_surface_round_trip_produces_residuals() {
        let observed_at = DateTime::parse_from_rfc3339("2026-09-29T15:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let time_years = 30.0 / 365.0;
        let quotes = [90.0, 95.0, 100.0, 105.0, 110.0, 115.0]
            .into_iter()
            .enumerate()
            .map(|(index, strike)| {
                let right = if strike < 100.0 {
                    OptionRight::Put
                } else {
                    OptionRight::Call
                };
                let price = black76(Black76Input {
                    forward: 100.0,
                    strike,
                    time_years,
                    discount_factor: 0.998,
                    volatility: 0.20 + (strike / 100.0 - 1.0).powi(2),
                    right,
                })
                .unwrap()
                .price;
                SurfaceQuote {
                    contract_id: format!("contract-{index}"),
                    strike,
                    bid: price * 0.99,
                    ask: price * 1.01,
                    right,
                }
            })
            .collect();
        let surface = build_expiry_surface(
            &ExpirySurfaceInput {
                expiry: "2026-10-29".to_owned(),
                observed_at,
                forward: 100.0,
                discount_factor: 0.998,
                time_years,
                quotes,
            },
            &SurfaceFitPolicy::default(),
        );
        assert!(surface.parameters.is_some());
        assert_eq!(surface.residuals.len(), 6);
    }
}
