use crate::{OiCluster, OiLandscape};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use thiserror::Error;

pub const MAXIMUM_OI_STRIKES: usize = 4_096;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OiStrike {
    pub expiration: String,
    pub strike_micros: i64,
    pub call_open_interest: u64,
    pub put_open_interest: u64,
    /// Absolute gamma per contract. OI remains terrain; this value is not an entry trigger.
    pub call_absolute_gamma: f64,
    pub put_absolute_gamma: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct OiLandscapePolicy {
    pub near_spot_bps: u32,
    pub minimum_cluster_open_interest: u64,
    pub landscape_version: String,
}

impl Default for OiLandscapePolicy {
    fn default() -> Self {
        Self {
            near_spot_bps: 200,
            minimum_cluster_open_interest: 100,
            landscape_version: "OI_LANDSCAPE_V1".to_owned(),
        }
    }
}

#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum OiError {
    #[error("spot and strikes must be positive")]
    InvalidPrice,
    #[error("OI policy is invalid")]
    InvalidPolicy,
    #[error("gamma must be finite and non-negative")]
    InvalidGamma,
    #[error("OI rows exceed bounds or duplicate one expiration/strike")]
    InvalidRows,
}

/// Builds structural option-interest context without assigning support/resistance semantics.
///
/// # Errors
///
/// Rejects invalid prices, policy bounds, or gamma values.
#[allow(clippy::cast_precision_loss)]
pub fn build_oi_landscape(
    spot_micros: i64,
    rows: &[OiStrike],
    policy: &OiLandscapePolicy,
) -> Result<OiLandscape, OiError> {
    if spot_micros <= 0 || rows.iter().any(|row| row.strike_micros <= 0) {
        return Err(OiError::InvalidPrice);
    }
    let unique = rows
        .iter()
        .map(|row| (&row.expiration, row.strike_micros))
        .collect::<BTreeSet<_>>();
    if rows.len() > MAXIMUM_OI_STRIKES
        || unique.len() != rows.len()
        || rows.iter().any(|row| row.expiration.trim().is_empty())
    {
        return Err(OiError::InvalidRows);
    }
    if policy.near_spot_bps == 0 || policy.landscape_version.trim().is_empty() {
        return Err(OiError::InvalidPolicy);
    }
    if rows.iter().any(|row| {
        !row.call_absolute_gamma.is_finite()
            || !row.put_absolute_gamma.is_finite()
            || row.call_absolute_gamma < 0.0
            || row.put_absolute_gamma < 0.0
    }) {
        return Err(OiError::InvalidGamma);
    }
    let mut call_oi_above_spot = 0_u64;
    let mut put_oi_below_spot = 0_u64;
    let mut local_call = 0_u64;
    let mut local_put = 0_u64;
    let mut gamma_weighted = 0.0;
    let mut nearest_call = None;
    let mut nearest_put = None;
    let mut call_key: Option<(f64, u64)> = None;
    let mut put_key: Option<(f64, u64)> = None;
    for row in rows {
        let distance_bps = distance_bps(row.strike_micros, spot_micros);
        if row.strike_micros >= spot_micros {
            call_oi_above_spot = call_oi_above_spot.saturating_add(row.call_open_interest);
        }
        if row.strike_micros <= spot_micros {
            put_oi_below_spot = put_oi_below_spot.saturating_add(row.put_open_interest);
        }
        if distance_bps.abs() <= f64::from(policy.near_spot_bps) {
            local_call = local_call.saturating_add(row.call_open_interest);
            local_put = local_put.saturating_add(row.put_open_interest);
            gamma_weighted += row.call_absolute_gamma * row.call_open_interest as f64
                + row.put_absolute_gamma * row.put_open_interest as f64;
        }
        if row.call_open_interest >= policy.minimum_cluster_open_interest {
            let key = (distance_bps.abs(), row.call_open_interest);
            if call_key.as_ref().is_none_or(|existing| {
                let ordering = key.0.total_cmp(&existing.0);
                ordering.is_lt() || (ordering.is_eq() && key.1 > existing.1)
            }) {
                call_key = Some(key);
                nearest_call = Some(cluster(row, row.call_open_interest, spot_micros));
            }
        }
        if row.put_open_interest >= policy.minimum_cluster_open_interest {
            let key = (distance_bps.abs(), row.put_open_interest);
            if put_key.as_ref().is_none_or(|existing| {
                let ordering = key.0.total_cmp(&existing.0);
                ordering.is_lt() || (ordering.is_eq() && key.1 > existing.1)
            }) {
                put_key = Some(key);
                nearest_put = Some(cluster(row, row.put_open_interest, spot_micros));
            }
        }
    }
    let local_total = local_call.saturating_add(local_put);
    if !gamma_weighted.is_finite() {
        return Err(OiError::InvalidGamma);
    }
    Ok(OiLandscape {
        spot_micros,
        nearest_call_cluster: nearest_call,
        nearest_put_cluster: nearest_put,
        call_oi_above_spot,
        put_oi_below_spot,
        local_call_put_oi_ratio: (local_put > 0).then(|| local_call as f64 / local_put as f64),
        oi_density_near_spot: local_total as f64,
        gamma_weighted_oi_near_spot: gamma_weighted,
        landscape_version: policy.landscape_version.clone(),
    })
}

#[allow(clippy::cast_precision_loss)]
fn distance_bps(strike_micros: i64, spot_micros: i64) -> f64 {
    (strike_micros - spot_micros) as f64 / spot_micros as f64 * 10_000.0
}

fn cluster(row: &OiStrike, open_interest: u64, spot_micros: i64) -> OiCluster {
    OiCluster {
        expiration: row.expiration.clone(),
        strike_micros: row.strike_micros,
        open_interest,
        distance_from_spot_bps: distance_bps(row.strike_micros, spot_micros),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_terrain_without_directional_claims() {
        let rows = vec![
            OiStrike {
                expiration: "2026-10-02".to_owned(),
                strike_micros: 99_000_000,
                call_open_interest: 50,
                put_open_interest: 600,
                call_absolute_gamma: 0.01,
                put_absolute_gamma: 0.02,
            },
            OiStrike {
                expiration: "2026-10-02".to_owned(),
                strike_micros: 101_000_000,
                call_open_interest: 800,
                put_open_interest: 40,
                call_absolute_gamma: 0.02,
                put_absolute_gamma: 0.01,
            },
        ];
        let landscape =
            build_oi_landscape(100_000_000, &rows, &OiLandscapePolicy::default()).unwrap();
        assert_eq!(landscape.call_oi_above_spot, 800);
        assert_eq!(landscape.put_oi_below_spot, 600);
        assert!(landscape.nearest_call_cluster.is_some());
        assert!(landscape.nearest_put_cluster.is_some());
    }
}
