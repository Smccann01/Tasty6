use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tasty6_core::EvidenceAuthorityLevel;

const SECONDS_PER_DAY: f64 = 86_400.0;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ModelAuthority {
    Fresh,
    ResearchOnlyStale,
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OptionAnalyticsSnapshot {
    pub symbol: String,
    pub days_to_expiration: i32,
    pub quote_received_at: DateTime<Utc>,
    pub quote_source_at: Option<DateTime<Utc>>,
    pub quote_timestamp_basis: String,
    pub greeks_received_at: DateTime<Utc>,
    pub greeks_source_at: Option<DateTime<Utc>>,
    pub greeks_timestamp_basis: String,
    pub bid: f64,
    pub ask: f64,
    pub implied_volatility: f64,
    pub delta: f64,
    pub gamma: f64,
    pub theta_per_day: f64,
    pub vega_per_iv_point: f64,
    pub multiplier: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GreekScenario {
    pub underlying_move: f64,
    pub iv_change_points: f64,
    pub elapsed_seconds: u32,
    pub exit_slippage_per_share: f64,
    pub round_trip_fees_per_contract: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OptionModelPolicy {
    pub maximum_quote_age_seconds: u32,
    pub maximum_greeks_age_seconds: u32,
    pub allow_stale_research: bool,
    pub model_version: String,
}

impl OptionModelPolicy {
    #[must_use]
    pub fn strict() -> Self {
        Self {
            maximum_quote_age_seconds: 10,
            maximum_greeks_age_seconds: 75,
            allow_stale_research: false,
            model_version: "anchored_greek_taylor_v1".to_owned(),
        }
    }

    /// Live SIM surfaces: quotes still have to be recent, but `DXLink` Greeks are sparse.
    #[must_use]
    pub fn live_sim() -> Self {
        Self {
            maximum_quote_age_seconds: 20,
            maximum_greeks_age_seconds: 900,
            allow_stale_research: true,
            model_version: "anchored_greek_taylor_v1".to_owned(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OptionProjection {
    pub entry_ask: f64,
    pub initial_liquidation_bid: f64,
    pub delta_change: f64,
    pub gamma_change: f64,
    pub theta_change: f64,
    pub vega_change: f64,
    pub total_modeled_change: f64,
    pub projected_liquidation_bid: f64,
    pub projected_pnl_per_contract: f64,
    pub projected_return_on_debit: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OptionModelEvidence {
    pub symbol: String,
    pub evaluated_at: DateTime<Utc>,
    pub model_version: String,
    pub authority: ModelAuthority,
    /// Present only when current evidence has earned an authoritative stage. Stale research
    /// projections retain their explicit `authority` disposition but cannot claim a ladder level.
    pub authority_level: Option<EvidenceAuthorityLevel>,
    pub reason_codes: Vec<String>,
    pub quote_age_seconds: Option<i64>,
    pub greeks_age_seconds: Option<i64>,
    pub scenario: GreekScenario,
    pub projection: Option<OptionProjection>,
}

/// Projects a long-option liquidation value with a local Delta/Gamma/Theta/Vega approximation.
/// The model is anchored to executable ask/bid prices rather than replacing the market price.
/// Stale or non-source-timed inputs fail closed unless explicitly enabled for research evidence.
#[must_use]
pub fn model_option_scenario(
    snapshot: &OptionAnalyticsSnapshot,
    scenario: &GreekScenario,
    evaluated_at: DateTime<Utc>,
    policy: &OptionModelPolicy,
) -> OptionModelEvidence {
    let mut reasons = validate(snapshot, scenario, policy);
    let quote_age = age_seconds(snapshot.quote_source_at, evaluated_at);
    let greeks_age = age_seconds(snapshot.greeks_source_at, evaluated_at);
    append_freshness_reasons(&mut reasons, quote_age, greeks_age, policy);
    let has_invalid = reasons.iter().any(|reason| reason.starts_with("INVALID_"));
    let has_freshness_issue = !reasons.is_empty();
    let may_project = !has_invalid && (!has_freshness_issue || policy.allow_stale_research);
    let authority = if !may_project {
        ModelAuthority::Unavailable
    } else if has_freshness_issue {
        ModelAuthority::ResearchOnlyStale
    } else {
        ModelAuthority::Fresh
    };
    OptionModelEvidence {
        symbol: snapshot.symbol.clone(),
        evaluated_at,
        model_version: policy.model_version.clone(),
        authority,
        authority_level: (authority == ModelAuthority::Fresh)
            .then_some(EvidenceAuthorityLevel::ModelEligible),
        reason_codes: reasons,
        quote_age_seconds: quote_age,
        greeks_age_seconds: greeks_age,
        scenario: scenario.clone(),
        projection: may_project.then(|| project(snapshot, scenario)),
    }
}

fn validate(
    snapshot: &OptionAnalyticsSnapshot,
    scenario: &GreekScenario,
    policy: &OptionModelPolicy,
) -> Vec<String> {
    let mut reasons = Vec::new();
    if snapshot.symbol.trim().is_empty()
        || !snapshot.bid.is_finite()
        || !snapshot.ask.is_finite()
        || snapshot.bid < 0.0
        || snapshot.ask <= 0.0
        || snapshot.ask < snapshot.bid
        || snapshot.multiplier == 0
    {
        reasons.push("INVALID_QUOTE".to_owned());
    }
    // Zero-DTE contracts remain valid until the session expiration cutoff. The chain capture only
    // supplies a calendar DTE, so the caller excludes post-expiration observations.
    if snapshot.days_to_expiration < 0 {
        reasons.push("INVALID_EXPIRED_CONTRACT".to_owned());
    }
    if !snapshot.implied_volatility.is_finite()
        || snapshot.implied_volatility <= 0.0
        || !snapshot.delta.is_finite()
        || !snapshot.gamma.is_finite()
        || snapshot.gamma < 0.0
        || !snapshot.theta_per_day.is_finite()
        || !snapshot.vega_per_iv_point.is_finite()
    {
        reasons.push("INVALID_GREEKS".to_owned());
    }
    if !scenario.underlying_move.is_finite()
        || !scenario.iv_change_points.is_finite()
        || !scenario.exit_slippage_per_share.is_finite()
        || scenario.exit_slippage_per_share < 0.0
        || !scenario.round_trip_fees_per_contract.is_finite()
        || scenario.round_trip_fees_per_contract < 0.0
    {
        reasons.push("INVALID_SCENARIO".to_owned());
    }
    if policy.maximum_quote_age_seconds == 0
        || policy.maximum_greeks_age_seconds == 0
        || policy.model_version.trim().is_empty()
    {
        reasons.push("INVALID_POLICY".to_owned());
    }
    reasons
}

fn append_freshness_reasons(
    reasons: &mut Vec<String>,
    quote_age: Option<i64>,
    greeks_age: Option<i64>,
    policy: &OptionModelPolicy,
) {
    match quote_age {
        None => reasons.push("QUOTE_SOURCE_TIME_UNAVAILABLE".to_owned()),
        Some(age) if age < 0 => reasons.push("INVALID_QUOTE_SOURCE_TIME".to_owned()),
        Some(age) if age > i64::from(policy.maximum_quote_age_seconds) => {
            reasons.push("STALE_QUOTE".to_owned());
        }
        Some(_) => {}
    }
    match greeks_age {
        None => reasons.push("GREEKS_SOURCE_TIME_UNAVAILABLE".to_owned()),
        Some(age) if age < 0 => reasons.push("INVALID_GREEKS_SOURCE_TIME".to_owned()),
        Some(age) if age > i64::from(policy.maximum_greeks_age_seconds) => {
            reasons.push("STALE_GREEKS".to_owned());
        }
        Some(_) => {}
    }
}

fn age_seconds(source: Option<DateTime<Utc>>, evaluated_at: DateTime<Utc>) -> Option<i64> {
    source.map(|source| (evaluated_at - source).num_seconds())
}

fn project(snapshot: &OptionAnalyticsSnapshot, scenario: &GreekScenario) -> OptionProjection {
    let delta_change = snapshot.delta * scenario.underlying_move;
    let gamma_change = 0.5 * snapshot.gamma * scenario.underlying_move.powi(2);
    let theta_change =
        snapshot.theta_per_day * f64::from(scenario.elapsed_seconds) / SECONDS_PER_DAY;
    let vega_change = snapshot.vega_per_iv_point * scenario.iv_change_points;
    let total_modeled_change = delta_change + gamma_change + theta_change + vega_change;
    let projected_liquidation_bid =
        (snapshot.bid + total_modeled_change - scenario.exit_slippage_per_share).max(0.0);
    let projected_pnl_per_contract = (projected_liquidation_bid - snapshot.ask)
        * f64::from(snapshot.multiplier)
        - scenario.round_trip_fees_per_contract;
    let debit = snapshot.ask * f64::from(snapshot.multiplier);
    OptionProjection {
        entry_ask: snapshot.ask,
        initial_liquidation_bid: snapshot.bid,
        delta_change,
        gamma_change,
        theta_change,
        vega_change,
        total_modeled_change,
        projected_liquidation_bid,
        projected_pnl_per_contract,
        projected_return_on_debit: projected_pnl_per_contract / debit,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration, TimeZone};

    fn snapshot(now: DateTime<Utc>) -> OptionAnalyticsSnapshot {
        OptionAnalyticsSnapshot {
            symbol: ".SPY-C760".to_owned(),
            days_to_expiration: 3,
            quote_received_at: now,
            quote_source_at: Some(now - Duration::seconds(2)),
            quote_timestamp_basis: "PROVIDER_QUOTE_SIDE_TIME".to_owned(),
            greeks_received_at: now,
            greeks_source_at: Some(now - Duration::seconds(3)),
            greeks_timestamp_basis: "PROVIDER_GREEKS_TIME".to_owned(),
            bid: 2.0,
            ask: 2.2,
            implied_volatility: 0.20,
            delta: 0.5,
            gamma: 0.04,
            theta_per_day: -0.10,
            vega_per_iv_point: 0.12,
            multiplier: 100,
        }
    }

    fn scenario() -> GreekScenario {
        GreekScenario {
            underlying_move: 1.0,
            iv_change_points: 1.0,
            elapsed_seconds: 300,
            exit_slippage_per_share: 0.01,
            round_trip_fees_per_contract: 2.0,
        }
    }

    #[test]
    fn fresh_inputs_produce_componentized_after_cost_projection() {
        let now = Utc.with_ymd_and_hms(2026, 9, 16, 15, 0, 0).unwrap();
        let evidence = model_option_scenario(
            &snapshot(now),
            &scenario(),
            now,
            &OptionModelPolicy::strict(),
        );
        assert_eq!(evidence.authority, ModelAuthority::Fresh);
        assert!(evidence.reason_codes.is_empty());
        let projection = evidence.projection.unwrap();
        assert!((projection.delta_change - 0.5).abs() < 1e-12);
        assert!((projection.gamma_change - 0.02).abs() < 1e-12);
        assert!(projection.theta_change < 0.0);
        assert!((projection.vega_change - 0.12).abs() < 1e-12);
        assert!(projection.projected_pnl_per_contract > 0.0);
    }

    #[test]
    fn stale_greeks_fail_closed_under_strict_policy() {
        let now = Utc.with_ymd_and_hms(2026, 9, 16, 15, 0, 0).unwrap();
        let mut input = snapshot(now);
        input.greeks_source_at = Some(now - Duration::hours(4));
        let evidence =
            model_option_scenario(&input, &scenario(), now, &OptionModelPolicy::strict());
        assert_eq!(evidence.authority, ModelAuthority::Unavailable);
        assert!(evidence.projection.is_none());
        assert!(evidence.reason_codes.contains(&"STALE_GREEKS".to_owned()));
    }

    #[test]
    fn live_sim_accepts_greeks_within_three_minutes() {
        let now = Utc.with_ymd_and_hms(2026, 9, 16, 15, 0, 0).unwrap();
        let mut input = snapshot(now);
        input.greeks_source_at = Some(now - Duration::seconds(120));
        let evidence =
            model_option_scenario(&input, &scenario(), now, &OptionModelPolicy::live_sim());
        assert_eq!(evidence.authority, ModelAuthority::Fresh);
        assert!(evidence.projection.is_some());
        let strict = model_option_scenario(&input, &scenario(), now, &OptionModelPolicy::strict());
        assert_eq!(strict.authority, ModelAuthority::Unavailable);
    }

    #[test]
    fn live_sim_keeps_older_greeks_as_research_only() {
        let now = Utc.with_ymd_and_hms(2026, 9, 16, 15, 0, 0).unwrap();
        let mut input = snapshot(now);
        input.greeks_source_at = Some(now - Duration::seconds(1_200));
        let evidence =
            model_option_scenario(&input, &scenario(), now, &OptionModelPolicy::live_sim());
        assert_eq!(evidence.authority, ModelAuthority::ResearchOnlyStale);
        assert!(evidence.projection.is_some());
    }

    #[test]
    fn stale_projection_can_only_be_labeled_research_only() {
        let now = Utc.with_ymd_and_hms(2026, 9, 16, 15, 0, 0).unwrap();
        let mut input = snapshot(now);
        input.quote_source_at = None;
        input.greeks_source_at = Some(now - Duration::hours(4));
        let mut policy = OptionModelPolicy::strict();
        policy.allow_stale_research = true;
        let evidence = model_option_scenario(&input, &scenario(), now, &policy);
        assert_eq!(evidence.authority, ModelAuthority::ResearchOnlyStale);
        assert!(evidence.projection.is_some());
        assert!(
            evidence
                .reason_codes
                .contains(&"QUOTE_SOURCE_TIME_UNAVAILABLE".to_owned())
        );
    }

    #[test]
    fn expired_contract_never_receives_a_projection() {
        let now = Utc.with_ymd_and_hms(2026, 9, 16, 15, 0, 0).unwrap();
        let mut input = snapshot(now);
        input.days_to_expiration = -1;
        let mut policy = OptionModelPolicy::strict();
        policy.allow_stale_research = true;
        let evidence = model_option_scenario(&input, &scenario(), now, &policy);
        assert_eq!(evidence.authority, ModelAuthority::Unavailable);
        assert!(evidence.projection.is_none());
        assert!(
            evidence
                .reason_codes
                .contains(&"INVALID_EXPIRED_CONTRACT".to_owned())
        );
    }
}
