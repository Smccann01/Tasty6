use crate::{ActionScore, ActionState};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const MAXIMUM_WATCH_SYMBOLS: usize = 20;
pub const MAXIMUM_HOT_SYMBOLS: usize = 5;
pub const MAXIMUM_ATTACK_SYMBOLS: usize = 3;

#[derive(Clone, Debug, PartialEq)]
pub struct FocusPolicy {
    pub watch_capacity: usize,
    pub hot_capacity: usize,
    pub attack_capacity: usize,
    pub watch_minimum_score: f64,
    pub hot_minimum_score: f64,
    pub attack_minimum_score: f64,
    pub allocator_version: String,
}

impl Default for FocusPolicy {
    fn default() -> Self {
        Self {
            watch_capacity: 20,
            hot_capacity: 5,
            attack_capacity: 3,
            watch_minimum_score: 18.0,
            hot_minimum_score: 22.0,
            attack_minimum_score: 40.0,
            allocator_version: "FOCUS_ALLOCATOR_DIRECTIONAL_BREAKOUT_V3".to_owned(),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct FocusAllocation {
    pub watch: Vec<String>,
    pub hot: Vec<String>,
    pub attack: Vec<String>,
    pub allocator_version: String,
}

/// Deterministically concentrates compute. Open positions are always retained in the hot set.
#[must_use]
pub fn allocate_focus(
    scores: &[ActionScore],
    open_position_symbols: &BTreeSet<String>,
    policy: &FocusPolicy,
) -> FocusAllocation {
    let mut ranked = scores.iter().collect::<Vec<_>>();
    ranked.sort_by(|left, right| {
        right
            .score
            .total_cmp(&left.score)
            .then_with(|| left.symbol.cmp(&right.symbol))
    });
    let select = |minimum: f64, capacity: usize, allow_quiet: bool| {
        ranked
            .iter()
            .filter(|score| {
                score.score >= minimum && (allow_quiet || score.state != ActionState::Quiet)
            })
            .take(capacity)
            .map(|score| score.symbol.clone())
            .collect::<Vec<_>>()
    };
    let watch = select(
        policy.watch_minimum_score,
        policy.watch_capacity.min(MAXIMUM_WATCH_SYMBOLS),
        true,
    );
    let mut hot = select(
        policy.hot_minimum_score,
        policy.hot_capacity.min(MAXIMUM_HOT_SYMBOLS),
        false,
    )
    .into_iter()
    .filter(|symbol| watch.contains(symbol))
    .collect::<Vec<_>>();
    for symbol in open_position_symbols {
        let symbol = symbol.to_ascii_uppercase();
        if !hot.contains(&symbol) {
            hot.push(symbol);
        }
    }
    let attack = select(
        policy.attack_minimum_score,
        policy.attack_capacity.min(MAXIMUM_ATTACK_SYMBOLS),
        false,
    )
    .into_iter()
    .filter(|symbol| hot.contains(symbol))
    .collect();
    FocusAllocation {
        watch,
        hot,
        attack,
        allocator_version: policy.allocator_version.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Direction;
    use chrono::Utc;
    use tasty6_core::ActionSnapshotId;

    fn score(symbol: &str, value: f64) -> ActionScore {
        ActionScore {
            action_snapshot_id: ActionSnapshotId::derived(symbol),
            symbol: symbol.to_owned(),
            observed_at: Utc::now(),
            score: value,
            state: ActionState::Surging,
            direction_bias: Direction::Up,
            liquidity_score: 90.0,
            reason_codes: Vec::new(),
            scoring_version: "v1".to_owned(),
            authority: crate::WAVE_AUTHORITY.to_owned(),
        }
    }

    #[test]
    fn allocation_is_bounded_and_open_positions_stay_hot() {
        let policy = FocusPolicy {
            attack_capacity: 1,
            ..FocusPolicy::default()
        };
        let scores = vec![score("A", 90.0), score("B", 80.0), score("C", 70.0)];
        let allocation = allocate_focus(&scores, &BTreeSet::from(["PINNED".to_owned()]), &policy);
        assert_eq!(allocation.attack, vec!["A"]);
        assert!(allocation.hot.contains(&"PINNED".to_owned()));
    }

    fn quiet_score(symbol: &str, value: f64) -> ActionScore {
        ActionScore {
            action_snapshot_id: ActionSnapshotId::derived(symbol),
            symbol: symbol.to_owned(),
            observed_at: Utc::now(),
            score: value,
            state: ActionState::Quiet,
            direction_bias: Direction::Up,
            liquidity_score: 90.0,
            reason_codes: Vec::new(),
            scoring_version: "v2".to_owned(),
            authority: crate::WAVE_AUTHORITY.to_owned(),
        }
    }

    #[test]
    fn quieter_relative_leaders_still_enter_watch() {
        let allocation = allocate_focus(
            &[
                quiet_score("A", 22.0),
                quiet_score("B", 18.0),
                quiet_score("C", 5.0),
            ],
            &BTreeSet::new(),
            &FocusPolicy::default(),
        );
        assert_eq!(allocation.watch, vec!["A".to_owned(), "B".to_owned()]);
        assert!(allocation.hot.is_empty());
        assert!(allocation.attack.is_empty());
    }
}
