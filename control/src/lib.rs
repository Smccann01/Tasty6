//! Deterministic, broker-independent fly-by-wire supervision for Tasty6.
//!
//! The supervisor never submits orders and never grants broker authority. It converts an
//! authoritative control snapshot into bounded SIM setpoints chosen from reviewed profiles.

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use thiserror::Error;

pub const CONTROL_SCHEMA_VERSION: u16 = 1;
pub const CONTROL_POLICY_VERSION: &str = "TASTY6_FLY_BY_WIRE_V1";
const TRANSITION_HISTORY_LIMIT: usize = 32;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ControlAuthority {
    #[default]
    Advisory,
    BoundedSim,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum OperatorIntent {
    CapitalPreservation,
    #[default]
    Balanced,
    OpportunityCapture,
    Research,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SafetyMode {
    #[default]
    Nominal,
    Degraded,
    Halt,
    Recovery,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum MissionMode {
    #[default]
    Standby,
    Search,
    TrendAttack,
    RangeHarvest,
    LongConvexity,
    ManageOnly,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum EntryStyle {
    Disabled,
    RestingLimit,
    BoundedMarketableLimit,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum HedgeMode {
    Off,
    Shadow,
    Sim,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum StrategyFamily {
    DirectionalDebit,
    DirectionalCredit,
    DefinedRiskVariance,
    LongConvexity,
    Calendar,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttentionSetpoints {
    pub watch_capacity: usize,
    pub hot_capacity: usize,
    pub attack_capacity: usize,
    pub watch_minimum_score: f64,
    pub hot_minimum_score: f64,
    pub attack_minimum_score: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActuatorSetpoints {
    pub allowed_strategy_families: Vec<StrategyFamily>,
    pub size_multiplier: f64,
    pub minimum_expected_pnl: f64,
    pub minimum_return_on_risk: f64,
    pub minimum_fill_probability: f64,
    pub entry_style: EntryStyle,
    pub order_ttl_seconds: u32,
    pub maximum_reprices: u8,
    pub attention: AttentionSetpoints,
    pub management_policy: String,
    pub hedge_mode: HedgeMode,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ControlProfile {
    pub profile_id: String,
    pub profile_hash: String,
    pub safety_mode: SafetyMode,
    pub mission_mode: MissionMode,
    pub setpoints: ActuatorSetpoints,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[allow(clippy::struct_excessive_bools)]
pub struct VolatilityControlInput {
    pub available: bool,
    pub stale: bool,
    pub surface_healthy: bool,
    pub stress: bool,
    pub allow_short_variance: bool,
    pub allow_long_variance: bool,
    pub vrp_star: Option<f64>,
    pub regime: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[allow(clippy::struct_excessive_bools)]
pub struct ControlInput {
    pub observed_at: DateTime<Utc>,
    pub engine_running: bool,
    pub source_lag_ms: u64,
    pub performance_mode: String,
    pub recovering: bool,
    pub entries_paused: bool,
    pub audit_backpressure: bool,
    pub metrics_fresh: bool,
    pub tradable: bool,
    pub shock: bool,
    pub event: String,
    pub direction: String,
    pub direction_score: f64,
    pub vol_level: String,
    pub vol_trend: String,
    pub sensor_no_trade: bool,
    pub positive_executable_candidates: usize,
    pub open_positions: usize,
    pub pending_orders: usize,
    pub session_pnl: f64,
    pub volatility: VolatilityControlInput,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SafetyInterlock {
    pub code: String,
    pub engaged: bool,
    pub hard: bool,
    pub detail: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ControlTransition {
    pub transitioned_at: DateTime<Utc>,
    pub from_safety: SafetyMode,
    pub to_safety: SafetyMode,
    pub from_mission: MissionMode,
    pub to_mission: MissionMode,
    pub from_profile_id: String,
    pub to_profile_id: String,
    pub reason_codes: Vec<String>,
    pub emergency: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ControlDecision {
    pub schema_version: u16,
    pub policy_version: String,
    pub authority: ControlAuthority,
    pub operator_intent: OperatorIntent,
    pub observed_at: DateTime<Utc>,
    pub safety_mode: SafetyMode,
    pub mission_mode: MissionMode,
    pub commanded_safety_mode: SafetyMode,
    pub commanded_mission_mode: MissionMode,
    pub active_profile: ControlProfile,
    pub commanded_profile: ControlProfile,
    pub applied: bool,
    pub transition_pending: bool,
    pub confirmation_frames: u8,
    pub reason_codes: Vec<String>,
    pub next_condition: String,
    pub interlocks: Vec<SafetyInterlock>,
    pub recent_transitions: Vec<ControlTransition>,
    pub broker_write_capability: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SupervisorPolicy {
    pub maximum_source_lag_ms: u64,
    pub confirmation_frames: u8,
    pub recovery_confirmation_frames: u8,
    pub minimum_dwell_seconds: i64,
    pub maximum_session_loss: f64,
}

impl Default for SupervisorPolicy {
    fn default() -> Self {
        Self {
            maximum_source_lag_ms: 5_000,
            confirmation_frames: 3,
            recovery_confirmation_frames: 5,
            minimum_dwell_seconds: 15,
            maximum_session_loss: 500.0,
        }
    }
}

#[derive(Clone, Debug)]
pub struct ControlSupervisor {
    authority: ControlAuthority,
    operator_intent: OperatorIntent,
    policy: SupervisorPolicy,
    active_safety: SafetyMode,
    active_mission: MissionMode,
    active_profile: ControlProfile,
    pending: Option<(SafetyMode, MissionMode, String)>,
    pending_frames: u8,
    last_transition_at: Option<DateTime<Utc>>,
    transitions: VecDeque<ControlTransition>,
    last_decision: Option<ControlDecision>,
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub enum ControlError {
    #[error("invalid control input or policy")]
    InvalidInput,
    #[error("control profile violates the immutable envelope")]
    EnvelopeViolation,
}

impl ControlSupervisor {
    #[must_use]
    pub fn new(authority: ControlAuthority, operator_intent: OperatorIntent) -> Self {
        let mut active_profile = profile_for(
            SafetyMode::Recovery,
            MissionMode::ManageOnly,
            "LOW",
            "STEADY",
        );
        apply_intent(&mut active_profile, operator_intent);
        Self {
            authority,
            operator_intent,
            policy: SupervisorPolicy::default(),
            active_safety: SafetyMode::Recovery,
            active_mission: MissionMode::ManageOnly,
            active_profile,
            pending: None,
            pending_frames: 0,
            last_transition_at: None,
            transitions: VecDeque::new(),
            last_decision: None,
        }
    }

    #[must_use]
    pub fn with_policy(mut self, policy: SupervisorPolicy) -> Self {
        self.policy = policy;
        self
    }

    #[must_use]
    pub fn decision(&self) -> Option<&ControlDecision> {
        self.last_decision.as_ref()
    }

    pub fn set_operator_intent(&mut self, intent: OperatorIntent) {
        self.operator_intent = intent;
        self.pending = None;
        self.pending_frames = 0;
    }

    pub fn set_authority(&mut self, authority: ControlAuthority) {
        self.authority = authority;
        self.pending = None;
        self.pending_frames = 0;
    }

    /// Observe one authoritative snapshot. Emergency transitions are immediate; opportunity
    /// transitions require confirmation and dwell time to prevent control chatter.
    ///
    /// # Errors
    ///
    /// Returns [`ControlError::InvalidInput`] when the observation or supervisor policy contains
    /// invalid numeric bounds, and [`ControlError::EnvelopeViolation`] when the selected profile
    /// falls outside the immutable control envelope.
    pub fn observe(&mut self, input: &ControlInput) -> Result<&ControlDecision, ControlError> {
        validate_input(input, self.policy)?;
        let (commanded_safety, commanded_mission, reasons, next_condition, interlocks) =
            command_for(input, self.policy);
        let mut commanded_profile = profile_for(
            commanded_safety,
            commanded_mission,
            &input.vol_level,
            &input.vol_trend,
        );
        apply_intent(&mut commanded_profile, self.operator_intent);
        validate_profile(&commanded_profile)?;
        let emergency = commanded_safety == SafetyMode::Halt;
        let target_differs = commanded_safety != self.active_safety
            || commanded_mission != self.active_mission
            || commanded_profile.profile_hash != self.active_profile.profile_hash;
        let dwell_satisfied = self.last_transition_at.is_none_or(|at| {
            input.observed_at - at >= Duration::seconds(self.policy.minimum_dwell_seconds)
        });
        if target_differs {
            let key = commanded_profile.profile_hash.clone();
            if self.pending.as_ref().is_some_and(|pending| {
                pending.0 == commanded_safety && pending.1 == commanded_mission && pending.2 == key
            }) {
                self.pending_frames = self.pending_frames.saturating_add(1);
            } else {
                self.pending = Some((commanded_safety, commanded_mission, key));
                self.pending_frames = 1;
            }
            let required = if self.active_safety == SafetyMode::Halt
                || commanded_safety == SafetyMode::Recovery
            {
                self.policy.recovery_confirmation_frames
            } else {
                self.policy.confirmation_frames
            };
            if emergency || (dwell_satisfied && self.pending_frames >= required) {
                let transition = ControlTransition {
                    transitioned_at: input.observed_at,
                    from_safety: self.active_safety,
                    to_safety: commanded_safety,
                    from_mission: self.active_mission,
                    to_mission: commanded_mission,
                    from_profile_id: self.active_profile.profile_id.clone(),
                    to_profile_id: commanded_profile.profile_id.clone(),
                    reason_codes: reasons.clone(),
                    emergency,
                };
                self.active_safety = commanded_safety;
                self.active_mission = commanded_mission;
                self.active_profile = commanded_profile.clone();
                self.last_transition_at = Some(input.observed_at);
                self.pending = None;
                self.pending_frames = 0;
                self.transitions.push_front(transition);
                self.transitions.truncate(TRANSITION_HISTORY_LIMIT);
            }
        } else {
            self.pending = None;
            self.pending_frames = 0;
        }
        let applied = self.authority == ControlAuthority::BoundedSim;
        self.last_decision = Some(ControlDecision {
            schema_version: CONTROL_SCHEMA_VERSION,
            policy_version: CONTROL_POLICY_VERSION.to_owned(),
            authority: self.authority,
            operator_intent: self.operator_intent,
            observed_at: input.observed_at,
            safety_mode: self.active_safety,
            mission_mode: self.active_mission,
            commanded_safety_mode: commanded_safety,
            commanded_mission_mode: commanded_mission,
            active_profile: self.active_profile.clone(),
            commanded_profile,
            applied,
            transition_pending: target_differs && self.pending.is_some(),
            confirmation_frames: self.pending_frames,
            reason_codes: reasons,
            next_condition,
            interlocks,
            recent_transitions: self.transitions.iter().cloned().collect(),
            broker_write_capability: "NONE".to_owned(),
        });
        self.last_decision
            .as_ref()
            .ok_or(ControlError::InvalidInput)
    }
}

fn validate_input(input: &ControlInput, policy: SupervisorPolicy) -> Result<(), ControlError> {
    if !input.direction_score.is_finite()
        || !input.session_pnl.is_finite()
        || input
            .volatility
            .vrp_star
            .is_some_and(|value| !value.is_finite())
        || policy.maximum_source_lag_ms == 0
        || policy.confirmation_frames == 0
        || policy.recovery_confirmation_frames == 0
        || policy.minimum_dwell_seconds < 0
        || !policy.maximum_session_loss.is_finite()
        || policy.maximum_session_loss <= 0.0
    {
        return Err(ControlError::InvalidInput);
    }
    Ok(())
}

#[allow(clippy::too_many_lines)]
fn command_for(
    input: &ControlInput,
    policy: SupervisorPolicy,
) -> (
    SafetyMode,
    MissionMode,
    Vec<String>,
    String,
    Vec<SafetyInterlock>,
) {
    let source_stale = input.source_lag_ms > policy.maximum_source_lag_ms;
    let loss_breach = input.session_pnl < -policy.maximum_session_loss;
    let overload = input.performance_mode == "OVERLOAD";
    let operator_halt = input.entries_paused || input.audit_backpressure;
    let hard_halt =
        !input.engine_running || source_stale || overload || loss_breach || operator_halt;
    let interlocks = vec![
        interlock(
            "SOURCE_FRESHNESS",
            source_stale,
            true,
            format!("{} ms", input.source_lag_ms),
        ),
        interlock(
            "ENGINE_RUNNING",
            !input.engine_running,
            true,
            input.engine_running.to_string(),
        ),
        interlock(
            "PERFORMANCE_OVERLOAD",
            overload,
            true,
            input.performance_mode.clone(),
        ),
        interlock(
            "SESSION_LOSS",
            loss_breach,
            true,
            format!("{:.2}", input.session_pnl),
        ),
        interlock(
            "ENTRY_PAUSE",
            operator_halt,
            true,
            operator_halt.to_string(),
        ),
        interlock(
            "METRICS_FRESH",
            !input.metrics_fresh,
            false,
            input.metrics_fresh.to_string(),
        ),
        interlock(
            "TRADABILITY",
            !input.tradable,
            false,
            input.tradable.to_string(),
        ),
        interlock(
            "VOLATILITY_SURFACE",
            input.volatility.available
                && (input.volatility.stale || !input.volatility.surface_healthy),
            false,
            if input.volatility.available {
                "observed"
            } else {
                "unavailable"
            }
            .to_owned(),
        ),
        interlock(
            "VOLATILITY_STRESS",
            input.volatility.stress,
            false,
            input.volatility.stress.to_string(),
        ),
    ];
    if hard_halt {
        let mut reasons = Vec::new();
        if !input.engine_running {
            reasons.push("ENGINE_NOT_RUNNING".to_owned());
        }
        if source_stale {
            reasons.push("SOURCE_STALE".to_owned());
        }
        if overload {
            reasons.push("PERFORMANCE_OVERLOAD".to_owned());
        }
        if loss_breach {
            reasons.push("SESSION_LOSS_LIMIT".to_owned());
        }
        if operator_halt {
            reasons.push("ENTRIES_PAUSED".to_owned());
        }
        return (
            SafetyMode::Halt,
            MissionMode::ManageOnly,
            reasons,
            "CLEAR_HARD_INTERLOCK_AND_COMPLETE_RECOVERY".to_owned(),
            interlocks,
        );
    }
    if input.recovering {
        return (
            SafetyMode::Recovery,
            MissionMode::ManageOnly,
            vec!["SOURCE_RECOVERY".to_owned()],
            "WAIT_FOR_STABLE_RECOVERY_WINDOW".to_owned(),
            interlocks,
        );
    }
    let degraded = input.performance_mode == "DEGRADED"
        || !input.metrics_fresh
        || !input.tradable
        || input.shock;
    if degraded {
        let mut reasons = vec!["CONTROL_ENVELOPE_DEGRADED".to_owned()];
        if input.shock {
            reasons.push("MARKET_SHOCK".to_owned());
        }
        if !input.tradable {
            reasons.push("MARKET_NOT_TRADABLE".to_owned());
        }
        if !input.metrics_fresh {
            reasons.push("SENSOR_METRICS_STALE".to_owned());
        }
        return (
            SafetyMode::Degraded,
            MissionMode::ManageOnly,
            reasons,
            "RESTORE_HEALTHY_AUTHORITATIVE_EVIDENCE".to_owned(),
            interlocks,
        );
    }
    let neutral = matches!(
        input.direction.as_str(),
        "Neutral" | "NEUTRAL" | "Unclear" | "UNCLEAR"
    );
    let directional = matches!(
        input.direction.as_str(),
        "StrongUp" | "STRONG_UP" | "Up" | "UP" | "StrongDown" | "STRONG_DOWN" | "Down" | "DOWN"
    );
    if input.event != "None" && input.event != "NONE" {
        return (
            SafetyMode::Nominal,
            MissionMode::ManageOnly,
            vec!["EVENT_WINDOW".to_owned()],
            "WAIT_FOR_EVENT_WINDOW_TO_CLEAR".to_owned(),
            interlocks,
        );
    }
    if input.volatility.available
        && !input.volatility.stale
        && input.volatility.surface_healthy
        && !input.volatility.stress
        && input.volatility.allow_short_variance
        && input.volatility.vrp_star.is_some_and(|vrp| vrp > 0.0)
        && neutral
    {
        return (
            SafetyMode::Nominal,
            MissionMode::RangeHarvest,
            vec!["POSITIVE_VRP_RANGE".to_owned()],
            "FIND_POSITIVE_EXECUTABLE_DEFINED_RISK_VARIANCE".to_owned(),
            interlocks,
        );
    }
    if input.volatility.available
        && !input.volatility.stale
        && input.volatility.surface_healthy
        && !input.volatility.stress
        && input.volatility.allow_long_variance
        && input.volatility.vrp_star.is_some_and(|vrp| vrp < 0.0)
    {
        return (
            SafetyMode::Nominal,
            MissionMode::LongConvexity,
            vec!["CHEAP_VARIANCE".to_owned()],
            "FIND_POSITIVE_EXECUTABLE_CONVEXITY".to_owned(),
            interlocks,
        );
    }
    if directional && !input.sensor_no_trade {
        let mut reasons = vec!["DIRECTIONAL_REGIME".to_owned()];
        if input.volatility.available
            && (input.volatility.stale
                || !input.volatility.surface_healthy
                || input.volatility.stress)
        {
            reasons.push("VOLATILITY_PERMISSION_STRATEGY_LOCAL".to_owned());
        }
        return (
            SafetyMode::Nominal,
            MissionMode::TrendAttack,
            reasons,
            if input.positive_executable_candidates > 0 {
                "EXECUTE_BEST_QUALIFIED_CANDIDATE"
            } else {
                "BUILD_POSITIVE_EXECUTABLE_DIRECTIONAL_CANDIDATE"
            }
            .to_owned(),
            interlocks,
        );
    }
    if input.sensor_no_trade {
        return (
            SafetyMode::Nominal,
            MissionMode::Standby,
            vec!["SENSOR_STAND_DOWN".to_owned()],
            "WAIT_FOR_QUALIFIED_SENSOR_STATE".to_owned(),
            interlocks,
        );
    }
    (
        SafetyMode::Nominal,
        MissionMode::Search,
        vec!["SEARCH_FOR_EDGE".to_owned()],
        "DISCOVER_POSITIVE_EXECUTABLE_EDGE".to_owned(),
        interlocks,
    )
}

fn interlock(code: &str, engaged: bool, hard: bool, detail: String) -> SafetyInterlock {
    SafetyInterlock {
        code: code.to_owned(),
        engaged,
        hard,
        detail,
    }
}

#[allow(clippy::too_many_lines)]
fn profile_for(
    safety: SafetyMode,
    mission: MissionMode,
    vol_level: &str,
    vol_trend: &str,
) -> ControlProfile {
    let high_vol = matches!(vol_level, "High" | "HIGH" | "Elevated" | "ELEVATED")
        || matches!(vol_trend, "Rich" | "RICH" | "Expanding" | "EXPANDING");
    let (id, setpoints) = match (safety, mission) {
        (SafetyMode::Halt, _) => ("HALT_V1", disabled_setpoints("EMERGENCY_PROTECTION_V1")),
        (SafetyMode::Recovery, _) => (
            "RECOVERY_PROBATION_V1",
            disabled_setpoints("RECOVERY_MANAGEMENT_V1"),
        ),
        (SafetyMode::Degraded, _) => (
            "DATA_DEGRADED_V1",
            disabled_setpoints("DEGRADED_MANAGEMENT_V1"),
        ),
        (_, MissionMode::Standby) => ("STANDBY_V1", disabled_setpoints("STANDARD_MANAGEMENT_V1")),
        (_, MissionMode::ManageOnly) => (
            "MANAGE_ONLY_V1",
            disabled_setpoints("ACTIVE_RISK_MANAGEMENT_V1"),
        ),
        (_, MissionMode::Search) => (
            "BALANCED_SEARCH_V1",
            setpoints(
                vec![
                    StrategyFamily::DirectionalDebit,
                    StrategyFamily::DirectionalCredit,
                    StrategyFamily::Calendar,
                ],
                0.50,
                2.0,
                0.02,
                0.55,
                EntryStyle::RestingLimit,
                25,
                2,
                20,
                5,
                2,
                "STANDARD_MANAGEMENT_V1",
                HedgeMode::Shadow,
            ),
        ),
        (_, MissionMode::TrendAttack) if high_vol => (
            "TREND_HIGH_IV_CREDIT_V1",
            setpoints(
                vec![StrategyFamily::DirectionalCredit],
                0.65,
                3.0,
                0.03,
                0.62,
                EntryStyle::BoundedMarketableLimit,
                8,
                1,
                20,
                5,
                3,
                "FAST_TREND_MANAGEMENT_V1",
                HedgeMode::Shadow,
            ),
        ),
        (_, MissionMode::TrendAttack) => (
            "TREND_LOW_IV_DEBIT_V1",
            setpoints(
                vec![StrategyFamily::DirectionalDebit, StrategyFamily::Calendar],
                0.75,
                2.0,
                0.02,
                0.60,
                EntryStyle::BoundedMarketableLimit,
                8,
                1,
                20,
                5,
                3,
                "FAST_TREND_MANAGEMENT_V1",
                HedgeMode::Shadow,
            ),
        ),
        (_, MissionMode::RangeHarvest) => (
            "RANGE_POSITIVE_VRP_V1",
            setpoints(
                vec![
                    StrategyFamily::DefinedRiskVariance,
                    StrategyFamily::DirectionalCredit,
                ],
                0.50,
                4.0,
                0.04,
                0.68,
                EntryStyle::RestingLimit,
                30,
                2,
                20,
                5,
                2,
                "VARIANCE_DECAY_MANAGEMENT_V1",
                HedgeMode::Shadow,
            ),
        ),
        (_, MissionMode::LongConvexity) => (
            "LONG_CONVEXITY_CHEAP_IV_V1",
            setpoints(
                vec![
                    StrategyFamily::LongConvexity,
                    StrategyFamily::DirectionalDebit,
                ],
                0.50,
                3.0,
                0.03,
                0.60,
                EntryStyle::RestingLimit,
                20,
                2,
                20,
                5,
                2,
                "CONVEXITY_MANAGEMENT_V1",
                HedgeMode::Shadow,
            ),
        ),
    };
    let mut profile = ControlProfile {
        profile_id: id.to_owned(),
        profile_hash: String::new(),
        safety_mode: safety,
        mission_mode: mission,
        setpoints,
    };
    profile.profile_hash = profile_hash(&profile);
    profile
}

#[allow(clippy::too_many_arguments)]
fn setpoints(
    families: Vec<StrategyFamily>,
    size: f64,
    pnl: f64,
    ror: f64,
    fill: f64,
    style: EntryStyle,
    ttl: u32,
    reprices: u8,
    watch: usize,
    hot: usize,
    attack: usize,
    management: &str,
    hedge: HedgeMode,
) -> ActuatorSetpoints {
    ActuatorSetpoints {
        allowed_strategy_families: families,
        size_multiplier: size,
        minimum_expected_pnl: pnl,
        minimum_return_on_risk: ror,
        minimum_fill_probability: fill,
        entry_style: style,
        order_ttl_seconds: ttl,
        maximum_reprices: reprices,
        attention: AttentionSetpoints {
            watch_capacity: watch,
            hot_capacity: hot,
            attack_capacity: attack,
            watch_minimum_score: 18.0,
            hot_minimum_score: 22.0,
            attack_minimum_score: 40.0,
        },
        management_policy: management.to_owned(),
        hedge_mode: hedge,
    }
}

fn disabled_setpoints(management: &str) -> ActuatorSetpoints {
    setpoints(
        Vec::new(),
        0.0,
        0.0,
        0.0,
        1.0,
        EntryStyle::Disabled,
        0,
        0,
        20,
        5,
        0,
        management,
        HedgeMode::Shadow,
    )
}

fn apply_intent(profile: &mut ControlProfile, intent: OperatorIntent) {
    if profile.setpoints.entry_style != EntryStyle::Disabled {
        match intent {
            OperatorIntent::CapitalPreservation => {
                profile.profile_id.push_str("_CAPITAL");
                profile.setpoints.size_multiplier *= 0.5;
                profile.setpoints.minimum_expected_pnl += 2.0;
                profile.setpoints.minimum_return_on_risk += 0.02;
                profile.setpoints.minimum_fill_probability =
                    (profile.setpoints.minimum_fill_probability + 0.10).min(0.90);
                profile.setpoints.attention.attack_capacity =
                    profile.setpoints.attention.attack_capacity.min(1);
            }
            OperatorIntent::Balanced => {}
            OperatorIntent::OpportunityCapture => {
                profile.profile_id.push_str("_OPPORTUNITY");
                profile.setpoints.size_multiplier =
                    (profile.setpoints.size_multiplier * 1.20).min(1.0);
                profile.setpoints.minimum_fill_probability =
                    (profile.setpoints.minimum_fill_probability - 0.05).max(0.50);
            }
            OperatorIntent::Research => {
                profile.profile_id.push_str("_RESEARCH");
                profile.setpoints.size_multiplier = profile.setpoints.size_multiplier.min(0.25);
                profile.setpoints.hedge_mode = HedgeMode::Shadow;
                "RESEARCH_ATTRIBUTION_V1".clone_into(&mut profile.setpoints.management_policy);
            }
        }
    }
    profile.profile_hash = profile_hash(profile);
}

fn profile_hash(profile: &ControlProfile) -> String {
    let mut canonical = profile.clone();
    canonical.profile_hash.clear();
    let bytes = serde_json::to_vec(&canonical).expect("control profile is serializable");
    format!("{:x}", Sha256::digest(bytes))
}

fn validate_profile(profile: &ControlProfile) -> Result<(), ControlError> {
    let setpoints = &profile.setpoints;
    if !setpoints.size_multiplier.is_finite()
        || !(0.0..=1.0).contains(&setpoints.size_multiplier)
        || !setpoints.minimum_expected_pnl.is_finite()
        || setpoints.minimum_expected_pnl < 0.0
        || !setpoints.minimum_return_on_risk.is_finite()
        || setpoints.minimum_return_on_risk < 0.0
        || !setpoints.minimum_fill_probability.is_finite()
        || !(0.0..=1.0).contains(&setpoints.minimum_fill_probability)
        || (setpoints.entry_style == EntryStyle::Disabled && setpoints.size_multiplier != 0.0)
        || (setpoints.entry_style != EntryStyle::Disabled
            && setpoints.allowed_strategy_families.is_empty())
        || profile.profile_hash.len() != 64
    {
        return Err(ControlError::EnvelopeViolation);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(now: DateTime<Utc>) -> ControlInput {
        ControlInput {
            observed_at: now,
            engine_running: true,
            source_lag_ms: 100,
            performance_mode: "NORMAL".to_owned(),
            recovering: false,
            entries_paused: false,
            audit_backpressure: false,
            metrics_fresh: true,
            tradable: true,
            shock: false,
            event: "None".to_owned(),
            direction: "Up".to_owned(),
            direction_score: 42.0,
            vol_level: "Low".to_owned(),
            vol_trend: "Steady".to_owned(),
            sensor_no_trade: false,
            positive_executable_candidates: 1,
            open_positions: 0,
            pending_orders: 0,
            session_pnl: 0.0,
            volatility: VolatilityControlInput::default(),
        }
    }

    #[test]
    fn opportunity_transition_requires_confirmation() {
        let now = Utc::now();
        let policy = SupervisorPolicy {
            minimum_dwell_seconds: 0,
            ..SupervisorPolicy::default()
        };
        let mut supervisor =
            ControlSupervisor::new(ControlAuthority::BoundedSim, OperatorIntent::Balanced)
                .with_policy(policy);
        for frame in 0..2 {
            let decision = supervisor
                .observe(&input(now + Duration::seconds(frame)))
                .unwrap();
            assert_eq!(decision.mission_mode, MissionMode::ManageOnly);
            assert!(decision.transition_pending);
        }
        let decision = supervisor
            .observe(&input(now + Duration::seconds(3)))
            .unwrap();
        assert_eq!(decision.mission_mode, MissionMode::TrendAttack);
        assert!(!decision.transition_pending);
        assert_eq!(decision.active_profile.profile_id, "TREND_LOW_IV_DEBIT_V1");
    }

    #[test]
    fn stale_source_halts_immediately_and_disables_entry() {
        let now = Utc::now();
        let mut supervisor =
            ControlSupervisor::new(ControlAuthority::BoundedSim, OperatorIntent::Balanced);
        let mut observed = input(now);
        observed.source_lag_ms = 10_000;
        let decision = supervisor.observe(&observed).unwrap();
        assert_eq!(decision.safety_mode, SafetyMode::Halt);
        assert_eq!(
            decision.active_profile.setpoints.entry_style,
            EntryStyle::Disabled
        );
        assert_eq!(decision.broker_write_capability, "NONE");
    }

    #[test]
    fn positive_vrp_selects_defined_risk_range_profile() {
        let now = Utc::now();
        let policy = SupervisorPolicy {
            confirmation_frames: 1,
            minimum_dwell_seconds: 0,
            ..SupervisorPolicy::default()
        };
        let mut supervisor =
            ControlSupervisor::new(ControlAuthority::BoundedSim, OperatorIntent::Balanced)
                .with_policy(policy);
        let mut observed = input(now);
        observed.direction = "Neutral".to_owned();
        observed.volatility = VolatilityControlInput {
            available: true,
            stale: false,
            surface_healthy: true,
            stress: false,
            allow_short_variance: true,
            allow_long_variance: false,
            vrp_star: Some(0.02),
            regime: Some("LONG_G_STABLE".to_owned()),
        };
        let decision = supervisor.observe(&observed).unwrap();
        assert_eq!(decision.mission_mode, MissionMode::RangeHarvest);
        assert!(
            decision
                .active_profile
                .setpoints
                .allowed_strategy_families
                .contains(&StrategyFamily::DefinedRiskVariance)
        );
    }

    #[test]
    fn stale_volatility_blocks_variance_but_not_directional_control() {
        let now = Utc::now();
        let policy = SupervisorPolicy {
            confirmation_frames: 1,
            minimum_dwell_seconds: 0,
            ..SupervisorPolicy::default()
        };
        let mut supervisor =
            ControlSupervisor::new(ControlAuthority::BoundedSim, OperatorIntent::Balanced)
                .with_policy(policy);
        let mut observed = input(now);
        observed.volatility = VolatilityControlInput {
            available: true,
            stale: true,
            surface_healthy: true,
            stress: false,
            allow_short_variance: true,
            allow_long_variance: false,
            vrp_star: Some(0.02),
            regime: Some("UNKNOWN".to_owned()),
        };
        let decision = supervisor.observe(&observed).unwrap();
        assert_eq!(decision.safety_mode, SafetyMode::Nominal);
        assert_eq!(decision.mission_mode, MissionMode::TrendAttack);
        assert!(
            !decision
                .active_profile
                .setpoints
                .allowed_strategy_families
                .contains(&StrategyFamily::DefinedRiskVariance)
        );
        assert!(
            decision
                .reason_codes
                .contains(&"VOLATILITY_PERMISSION_STRATEGY_LOCAL".to_owned())
        );
    }

    #[test]
    fn every_profile_keeps_positive_expectancy_floor_and_bounded_size() {
        for safety in [
            SafetyMode::Nominal,
            SafetyMode::Degraded,
            SafetyMode::Halt,
            SafetyMode::Recovery,
        ] {
            for mission in [
                MissionMode::Standby,
                MissionMode::Search,
                MissionMode::TrendAttack,
                MissionMode::RangeHarvest,
                MissionMode::LongConvexity,
                MissionMode::ManageOnly,
            ] {
                let profile = profile_for(safety, mission, "HIGH", "RICH");
                validate_profile(&profile).unwrap();
                assert!(profile.setpoints.minimum_expected_pnl >= 0.0);
                assert!((0.0..=1.0).contains(&profile.setpoints.size_multiplier));
            }
        }
    }
}
