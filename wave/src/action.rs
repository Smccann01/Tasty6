use crate::{ActionScore, ActionSnapshot, ActionState, Direction, WAVE_AUTHORITY};
use tasty6_core::ActionSnapshotId;
use thiserror::Error;

#[derive(Clone, Debug, PartialEq)]
pub struct ActionHunterPolicy {
    pub building_threshold: f64,
    pub surging_threshold: f64,
    pub direction_threshold: f64,
    pub minimum_liquidity_score: f64,
    pub scoring_version: String,
}

impl Default for ActionHunterPolicy {
    fn default() -> Self {
        Self {
            building_threshold: 22.0,
            surging_threshold: 50.0,
            direction_threshold: 0.18,
            minimum_liquidity_score: 35.0,
            scoring_version: "ACTION_HUNTER_DETERMINISTIC_V2".to_owned(),
        }
    }
}

#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum ActionError {
    #[error("action snapshot symbol is empty")]
    EmptySymbol,
    #[error("action snapshot contains a non-finite feature")]
    NonFiniteFeature,
    #[error("action hunter policy is invalid")]
    InvalidPolicy,
    #[error("action snapshot identity does not match its immutable causal lineage")]
    InvalidLineage,
    #[error("action snapshot feature is outside its frozen domain")]
    FeatureOutOfRange,
}

#[must_use]
pub fn action_snapshot_id(snapshot: &ActionSnapshot) -> ActionSnapshotId {
    ActionSnapshotId::derived(&format!(
        "action-snapshot/{}/{}/{}/{}",
        snapshot.symbol.to_ascii_uppercase(),
        snapshot.observed_at,
        snapshot.source_snapshot_id,
        snapshot.feature_version
    ))
}

/// Scores abnormal participation. This score allocates attention and carries no trade authority.
///
/// # Errors
///
/// Rejects malformed snapshots and invalid policy bounds instead of silently normalizing them.
pub fn score_action(
    snapshot: &ActionSnapshot,
    policy: &ActionHunterPolicy,
) -> Result<ActionScore, ActionError> {
    validate(snapshot, policy)?;
    let u = &snapshot.underlying;
    let o = &snapshot.options;
    let underlying_activity = mean(&[
        magnitude(u.price_velocity_z),
        magnitude(u.price_acceleration_z),
        magnitude(u.trade_count_velocity_z),
        magnitude(u.trade_count_acceleration_z),
        magnitude(u.share_volume_velocity_z),
        magnitude(u.share_volume_acceleration_z),
        magnitude(u.relative_volume_z),
        magnitude(u.realized_volatility_acceleration_z),
    ]);
    let option_activity = mean(&[
        magnitude(o.trade_count_velocity_z),
        magnitude(o.volume_velocity_z),
        magnitude(o.volume_acceleration_z),
        magnitude(o.premium_flow_velocity_z),
        magnitude(o.delta_weighted_flow_z),
        magnitude(o.iv_acceleration_z),
    ]);
    let relative_dislocation = mean(&[
        bps_magnitude(u.short_return_bps),
        bps_magnitude(u.market_relative_return_bps),
        bps_magnitude(u.sector_relative_return_bps),
        bps_magnitude(u.peer_relative_return_bps),
    ]);
    let liquidity_score = liquidity_score(
        o.bid_ask_width_bps,
        o.quote_depth_score,
        o.quote_stability_score,
    );
    let liquidity_factor = (liquidity_score / 100.0).mul_add(0.35, 0.65);
    let raw = (underlying_activity * 0.42
        + option_activity * 0.38
        + relative_dislocation * 0.15
        + magnitude(o.gamma_weighted_concentration_z) * 0.05)
        * liquidity_factor;
    let score = (raw * 100.0).clamp(0.0, 100.0);
    let direction_signal = mean(&[
        signed_z(u.price_velocity_z),
        signed_z(u.price_acceleration_z),
        signed_bps(u.short_return_bps),
        signed_bps(u.market_relative_return_bps),
        signed_bps(u.sector_relative_return_bps),
        o.call_put_imbalance.clamp(-1.0, 1.0),
        signed_z(o.delta_weighted_flow_z),
        o.trade_aggression.clamp(-1.0, 1.0),
    ]);
    let direction_bias = if direction_signal >= policy.direction_threshold {
        Direction::Up
    } else if direction_signal <= -policy.direction_threshold {
        Direction::Down
    } else {
        Direction::None
    };
    let state = if score >= policy.surging_threshold {
        ActionState::Surging
    } else if score >= policy.building_threshold {
        ActionState::Building
    } else {
        ActionState::Quiet
    };
    let mut reason_codes = Vec::new();
    if underlying_activity >= 0.5 {
        reason_codes.push("UNDERLYING_ACTIVITY_ABNORMAL".to_owned());
    }
    if option_activity >= 0.5 {
        reason_codes.push("OPTION_ACTIVITY_ABNORMAL".to_owned());
    }
    if relative_dislocation >= 0.5 {
        reason_codes.push("RELATIVE_MOVE_ABNORMAL".to_owned());
    }
    if liquidity_score < policy.minimum_liquidity_score {
        reason_codes.push("LIQUIDITY_WEAK".to_owned());
    }
    if direction_bias == Direction::None {
        reason_codes.push("DIRECTION_UNRESOLVED".to_owned());
    }
    reason_codes.push(
        match state {
            ActionState::Quiet => "ACTION_QUIET",
            ActionState::Building => "ACTION_BUILDING",
            ActionState::Surging => "ACTION_SURGING",
        }
        .to_owned(),
    );
    Ok(ActionScore {
        action_snapshot_id: snapshot.action_snapshot_id,
        symbol: snapshot.symbol.to_ascii_uppercase(),
        observed_at: snapshot.observed_at,
        score,
        state,
        direction_bias,
        liquidity_score,
        reason_codes,
        scoring_version: policy.scoring_version.clone(),
        authority: WAVE_AUTHORITY.to_owned(),
    })
}

fn validate(snapshot: &ActionSnapshot, policy: &ActionHunterPolicy) -> Result<(), ActionError> {
    if snapshot.symbol.trim().is_empty() {
        return Err(ActionError::EmptySymbol);
    }
    if snapshot.feature_version.trim().is_empty()
        || snapshot.config_hash.0.trim().is_empty()
        || snapshot.action_snapshot_id != action_snapshot_id(snapshot)
    {
        return Err(ActionError::InvalidLineage);
    }
    if !(0.0..=100.0).contains(&policy.building_threshold)
        || !(0.0..=100.0).contains(&policy.surging_threshold)
        || policy.building_threshold > policy.surging_threshold
        || !(0.0..=1.0).contains(&policy.direction_threshold)
        || !(0.0..=100.0).contains(&policy.minimum_liquidity_score)
        || policy.scoring_version.trim().is_empty()
    {
        return Err(ActionError::InvalidPolicy);
    }
    let u = &snapshot.underlying;
    let o = &snapshot.options;
    if ![
        u.price_velocity_z,
        u.price_acceleration_z,
        u.short_return_bps,
        u.realized_volatility_z,
        u.realized_volatility_acceleration_z,
        u.trade_count_velocity_z,
        u.trade_count_acceleration_z,
        u.share_volume_velocity_z,
        u.share_volume_acceleration_z,
        u.relative_volume_z,
        u.spread_change_z,
        u.distance_from_vwap_bps,
        u.distance_from_opening_range_bps,
        u.market_relative_return_bps,
        u.sector_relative_return_bps,
        u.peer_relative_return_bps,
        o.volume_to_open_interest,
        o.trade_count_velocity_z,
        o.volume_velocity_z,
        o.volume_acceleration_z,
        o.premium_flow_velocity_z,
        o.trade_aggression,
        o.call_put_imbalance,
        o.delta_weighted_flow_z,
        o.gamma_weighted_concentration_z,
        o.iv_change_z,
        o.iv_acceleration_z,
        o.skew_movement_z,
        o.bid_ask_width_bps,
        o.quote_depth_score,
        o.quote_stability_score,
    ]
    .into_iter()
    .all(f64::is_finite)
        || snapshot.oi_landscape.as_ref().is_some_and(|landscape| {
            ![
                landscape.oi_density_near_spot,
                landscape.gamma_weighted_oi_near_spot,
            ]
            .into_iter()
            .all(f64::is_finite)
                || landscape
                    .local_call_put_oi_ratio
                    .is_some_and(|value| !value.is_finite())
                || landscape
                    .nearest_call_cluster
                    .as_ref()
                    .is_some_and(|cluster| !cluster.distance_from_spot_bps.is_finite())
                || landscape
                    .nearest_put_cluster
                    .as_ref()
                    .is_some_and(|cluster| !cluster.distance_from_spot_bps.is_finite())
        })
    {
        return Err(ActionError::NonFiniteFeature);
    }
    if snapshot.options.volume_to_open_interest < 0.0
        || !(-1.0..=1.0).contains(&snapshot.options.trade_aggression)
        || !(-1.0..=1.0).contains(&snapshot.options.call_put_imbalance)
        || snapshot.options.bid_ask_width_bps < 0.0
        || !(0.0..=100.0).contains(&snapshot.options.quote_depth_score)
        || !(0.0..=100.0).contains(&snapshot.options.quote_stability_score)
        || snapshot.oi_landscape.as_ref().is_some_and(|landscape| {
            landscape.spot_micros <= 0
                || landscape.oi_density_near_spot < 0.0
                || landscape.gamma_weighted_oi_near_spot < 0.0
                || landscape.landscape_version.trim().is_empty()
        })
    {
        return Err(ActionError::FeatureOutOfRange);
    }
    Ok(())
}

fn liquidity_score(width_bps: f64, depth: f64, stability: f64) -> f64 {
    let width_component = (1.0 - width_bps.max(0.0) / 100.0).clamp(0.0, 1.0);
    mean(&[
        width_component,
        (depth / 100.0).clamp(0.0, 1.0),
        (stability / 100.0).clamp(0.0, 1.0),
    ]) * 100.0
}

fn magnitude(value: f64) -> f64 {
    (value.abs() / 2.0).clamp(0.0, 1.0)
}

fn bps_magnitude(value: f64) -> f64 {
    (value.abs() / 50.0).clamp(0.0, 1.0)
}

fn signed_z(value: f64) -> f64 {
    (value / 2.0).clamp(-1.0, 1.0)
}

fn signed_bps(value: f64) -> f64 {
    (value / 50.0).clamp(-1.0, 1.0)
}

#[allow(clippy::cast_precision_loss)]
fn mean(values: &[f64]) -> f64 {
    values.iter().sum::<f64>() / values.len() as f64
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{OptionFlowFeatures, UnderlyingFeatures};
    use chrono::{TimeZone, Utc};
    use tasty6_core::{ConfigHash, SnapshotId};

    fn snapshot(z: f64) -> ActionSnapshot {
        let mut snapshot = ActionSnapshot {
            action_snapshot_id: ActionSnapshotId::derived("pending"),
            source_snapshot_id: SnapshotId::derived("source"),
            symbol: "amd".to_owned(),
            observed_at: Utc.timestamp_opt(1_800_000_000, 0).unwrap(),
            underlying: UnderlyingFeatures {
                price_velocity_z: z,
                price_acceleration_z: z,
                short_return_bps: z * 20.0,
                realized_volatility_z: z,
                realized_volatility_acceleration_z: z,
                trade_count_velocity_z: z,
                trade_count_acceleration_z: z,
                share_volume_velocity_z: z,
                share_volume_acceleration_z: z,
                relative_volume_z: z,
                spread_change_z: 0.0,
                distance_from_vwap_bps: 0.0,
                distance_from_opening_range_bps: 0.0,
                market_relative_return_bps: z * 20.0,
                sector_relative_return_bps: z * 20.0,
                peer_relative_return_bps: z * 20.0,
            },
            options: OptionFlowFeatures {
                volume_to_open_interest: 1.2,
                trade_count_velocity_z: z,
                volume_velocity_z: z,
                volume_acceleration_z: z,
                premium_flow_velocity_z: z,
                trade_aggression: z.signum(),
                call_put_imbalance: z.signum(),
                delta_weighted_flow_z: z,
                gamma_weighted_concentration_z: z.abs(),
                iv_change_z: z.abs(),
                iv_acceleration_z: z.abs(),
                skew_movement_z: z,
                bid_ask_width_bps: 8.0,
                quote_depth_score: 90.0,
                quote_stability_score: 90.0,
            },
            oi_landscape: None,
            feature_version: "features-v1".to_owned(),
            config_hash: ConfigHash("config".to_owned()),
        };
        snapshot.action_snapshot_id = action_snapshot_id(&snapshot);
        snapshot
    }

    #[test]
    fn abnormal_change_allocates_attention_but_not_trade_authority() {
        let result = score_action(&snapshot(3.8), &ActionHunterPolicy::default()).unwrap();
        assert_eq!(result.state, ActionState::Surging);
        assert_eq!(result.direction_bias, Direction::Up);
        assert_eq!(result.authority, WAVE_AUTHORITY);
    }

    #[test]
    fn moderate_250ms_z_reaches_building() {
        let result = score_action(&snapshot(1.0), &ActionHunterPolicy::default()).unwrap();
        assert_eq!(result.state, ActionState::Building);
        assert!(result.score >= 22.0);
    }

    #[test]
    fn signed_evidence_detects_downside_action() {
        let result = score_action(&snapshot(-3.8), &ActionHunterPolicy::default()).unwrap();
        assert_eq!(result.state, ActionState::Surging);
        assert_eq!(result.direction_bias, Direction::Down);
    }

    #[test]
    fn non_finite_evidence_fails_closed() {
        let mut malformed = snapshot(3.8);
        malformed.options.iv_acceleration_z = f64::NAN;
        assert_eq!(
            score_action(&malformed, &ActionHunterPolicy::default()),
            Err(ActionError::NonFiniteFeature)
        );
    }

    #[test]
    fn snapshot_identity_is_bound_to_causal_lineage() {
        let mut malformed = snapshot(3.8);
        malformed.feature_version = "changed-after-id".to_owned();
        assert_eq!(
            score_action(&malformed, &ActionHunterPolicy::default()),
            Err(ActionError::InvalidLineage)
        );
    }
}
