use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tasty6_core::{
    ActionSnapshotId, AttackCandidateId, ConfigHash, SnapshotId, TacticalAssessmentId,
    TradeWaveOutcomeId, WaveId, WaveOutcomeId,
};

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Direction {
    Down,
    None,
    Up,
}

impl Direction {
    #[must_use]
    pub const fn sign(self) -> f64 {
        match self {
            Self::Down => -1.0,
            Self::None => 0.0,
            Self::Up => 1.0,
        }
    }

    #[must_use]
    pub const fn opposite(self) -> Self {
        match self {
            Self::Down => Self::Up,
            Self::None => Self::None,
            Self::Up => Self::Down,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ActionState {
    Quiet,
    Building,
    Surging,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnderlyingFeatures {
    pub price_velocity_z: f64,
    pub price_acceleration_z: f64,
    pub short_return_bps: f64,
    pub realized_volatility_z: f64,
    pub realized_volatility_acceleration_z: f64,
    pub trade_count_velocity_z: f64,
    pub trade_count_acceleration_z: f64,
    pub share_volume_velocity_z: f64,
    pub share_volume_acceleration_z: f64,
    pub relative_volume_z: f64,
    pub spread_change_z: f64,
    pub distance_from_vwap_bps: f64,
    pub distance_from_opening_range_bps: f64,
    pub market_relative_return_bps: f64,
    pub sector_relative_return_bps: f64,
    pub peer_relative_return_bps: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OptionFlowFeatures {
    pub volume_to_open_interest: f64,
    pub trade_count_velocity_z: f64,
    pub volume_velocity_z: f64,
    pub volume_acceleration_z: f64,
    pub premium_flow_velocity_z: f64,
    pub trade_aggression: f64,
    pub call_put_imbalance: f64,
    pub delta_weighted_flow_z: f64,
    pub gamma_weighted_concentration_z: f64,
    pub iv_change_z: f64,
    pub iv_acceleration_z: f64,
    pub skew_movement_z: f64,
    pub bid_ask_width_bps: f64,
    pub quote_depth_score: f64,
    pub quote_stability_score: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OiCluster {
    pub expiration: String,
    pub strike_micros: i64,
    pub open_interest: u64,
    pub distance_from_spot_bps: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OiLandscape {
    pub spot_micros: i64,
    pub nearest_call_cluster: Option<OiCluster>,
    pub nearest_put_cluster: Option<OiCluster>,
    pub call_oi_above_spot: u64,
    pub put_oi_below_spot: u64,
    pub local_call_put_oi_ratio: Option<f64>,
    pub oi_density_near_spot: f64,
    pub gamma_weighted_oi_near_spot: f64,
    pub landscape_version: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ActionSnapshot {
    pub action_snapshot_id: ActionSnapshotId,
    pub source_snapshot_id: SnapshotId,
    pub symbol: String,
    pub observed_at: DateTime<Utc>,
    pub underlying: UnderlyingFeatures,
    pub options: OptionFlowFeatures,
    pub oi_landscape: Option<OiLandscape>,
    pub feature_version: String,
    pub config_hash: ConfigHash,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ActionScore {
    pub action_snapshot_id: ActionSnapshotId,
    pub symbol: String,
    pub observed_at: DateTime<Utc>,
    pub score: f64,
    pub state: ActionState,
    pub direction_bias: Direction,
    pub liquidity_score: f64,
    pub reason_codes: Vec<String>,
    pub scoring_version: String,
    pub authority: String,
}

/// Immutable journal event emitted from an `ActionScore`. It allocates attention only.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ActionEvent {
    pub action_snapshot_id: ActionSnapshotId,
    pub symbol: String,
    pub observed_at: DateTime<Utc>,
    pub score: f64,
    pub state: ActionState,
    pub direction_bias: Direction,
    pub reason_codes: Vec<String>,
    pub scoring_version: String,
    pub authority: String,
}

impl From<&ActionScore> for ActionEvent {
    fn from(score: &ActionScore) -> Self {
        Self {
            action_snapshot_id: score.action_snapshot_id,
            symbol: score.symbol.clone(),
            observed_at: score.observed_at,
            score: score.score,
            state: score.state,
            direction_bias: score.direction_bias,
            reason_codes: score.reason_codes.clone(),
            scoring_version: score.scoring_version.clone(),
            authority: score.authority.clone(),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum WaveState {
    Dormant,
    IgnitionUp,
    IgnitionDown,
    ExpansionUp,
    ExpansionDown,
    ContinuationUp,
    ContinuationDown,
    ExhaustionUp,
    ExhaustionDown,
    ReversalUp,
    ReversalDown,
    Chop,
    Terminated,
}

impl WaveState {
    #[must_use]
    pub const fn direction(self) -> Direction {
        match self {
            Self::IgnitionUp
            | Self::ExpansionUp
            | Self::ContinuationUp
            | Self::ExhaustionUp
            | Self::ReversalUp => Direction::Up,
            Self::IgnitionDown
            | Self::ExpansionDown
            | Self::ContinuationDown
            | Self::ExhaustionDown
            | Self::ReversalDown => Direction::Down,
            Self::Dormant | Self::Chop | Self::Terminated => Direction::None,
        }
    }

    #[must_use]
    pub const fn is_active(self) -> bool {
        !matches!(self, Self::Dormant | Self::Chop | Self::Terminated)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum MarketCondition {
    Ignition,
    BreakoutExpansion,
    MomentumContinuation,
    SqueezeExpansion,
    ExhaustionReversal,
    ChopNoEdge,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WaveSignals {
    /// Signed directional conviction in [-1, 1].
    pub directional_strength: f64,
    pub expansion_score: f64,
    pub flow_persistence: f64,
    pub exhaustion_score: f64,
    pub reversal_score: f64,
    pub volatility_compression_release: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WaveObservation {
    pub wave_id: Option<WaveId>,
    pub symbol: String,
    pub observed_at: DateTime<Utc>,
    pub wave_started_at: Option<DateTime<Utc>>,
    pub state: WaveState,
    pub direction: Direction,
    pub condition: MarketCondition,
    pub state_age_ticks: u32,
    pub reason_codes: Vec<String>,
    pub detector_version: String,
    pub config_hash: ConfigHash,
    pub source_snapshot_id: SnapshotId,
    pub authority: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HorizonProbability {
    pub horizon_seconds: u32,
    pub probability: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SpecialistPredictions {
    pub ignition_up: f64,
    pub ignition_down: f64,
    pub no_wave: f64,
    pub continuation: Vec<HorizonProbability>,
    pub exhaustion: Vec<HorizonProbability>,
    pub reversal: Vec<HorizonProbability>,
    pub predictor_version: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BarrierRace {
    pub horizon_seconds: u32,
    pub target_bps: u32,
    pub adverse_bps: u32,
    pub probability_target_first: f64,
    pub probability_adverse_first: f64,
    pub probability_neither: f64,
    pub expected_target_touch_seconds: Option<f64>,
    pub expected_adverse_touch_seconds: Option<f64>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum WaveQuality {
    Low,
    Medium,
    High,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WaveForecast {
    pub wave_id: WaveId,
    pub symbol: String,
    pub forecast_at: DateTime<Utc>,
    pub wave_started_at: DateTime<Utc>,
    pub wave_age_seconds: u32,
    pub state: WaveState,
    pub direction: Direction,
    pub continuation: Vec<HorizonProbability>,
    pub exhaustion: Vec<HorizonProbability>,
    pub reversal: Vec<HorizonProbability>,
    pub expected_remaining_mfe_bps: f64,
    pub expected_remaining_mae_bps: f64,
    pub predicted_peak_seconds: u32,
    pub expected_remaining_seconds: u32,
    pub barrier_races: Vec<BarrierRace>,
    pub quality: WaveQuality,
    pub confidence: f64,
    pub calibration_version: String,
    pub reason_codes: Vec<String>,
    pub forecast_version: String,
    pub authority: String,
}

impl WaveForecast {
    #[must_use]
    pub fn probability_at(values: &[HorizonProbability], horizon_seconds: u32) -> Option<f64> {
        values
            .iter()
            .find(|value| value.horizon_seconds == horizon_seconds)
            .map(|value| value.probability)
    }

    #[must_use]
    pub fn continuation_at(&self, horizon_seconds: u32) -> Option<f64> {
        Self::probability_at(&self.continuation, horizon_seconds)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RemainingWaveValue {
    pub wave_id: WaveId,
    pub gross_favorable_capture_micros: i64,
    pub spread_cost_micros: i64,
    pub slippage_micros: i64,
    pub commission_micros: i64,
    pub adverse_excursion_cost_micros: i64,
    pub uncertainty_penalty_micros: i64,
    pub net_attack_edge_micros: i64,
    pub expected_remaining_seconds: u32,
    pub value_policy_version: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Playbook {
    IgnitionMomentum,
    Continuation,
    ReversalWatch,
    NoTrade,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlaybookDecision {
    pub wave_id: Option<WaveId>,
    pub playbook: Playbook,
    pub eligible: bool,
    pub reason_codes: Vec<String>,
    pub router_version: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum OptionStructure {
    SingleLeg,
    Vertical,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ContractEconomics {
    pub contract_key: String,
    pub structure: OptionStructure,
    pub direction: Direction,
    pub bid_micros: i64,
    pub ask_micros: i64,
    pub liquidity_score: f64,
    pub delta: f64,
    pub gamma: f64,
    pub theta_per_day_micros: f64,
    pub vega_per_point_micros: f64,
    pub expected_mark_change_micros: i64,
    pub expected_mfe_capture_micros: i64,
    pub expected_mae_micros: i64,
    pub slippage_micros: i64,
    pub commission_micros: i64,
    pub expected_hold_seconds: u32,
    pub time_to_breakeven_seconds: Option<u32>,
    pub quote_age_ms: u64,
    pub model_version: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AttackCandidate {
    pub attack_candidate_id: AttackCandidateId,
    pub wave_id: WaveId,
    pub symbol: String,
    pub selected_at: DateTime<Utc>,
    pub playbook: Playbook,
    pub contract: ContractEconomics,
    pub remaining_wave_value: RemainingWaveValue,
    pub reason_codes: Vec<String>,
    pub selector_version: String,
    pub authority: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AttackDisposition {
    SimEligible,
    ObserveOnly,
    Rejected,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AttackDecision {
    pub wave_id: Option<WaveId>,
    pub disposition: AttackDisposition,
    pub candidate: Option<AttackCandidate>,
    pub reason_codes: Vec<String>,
    pub gate_version: String,
    pub authority: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum FlowPersistence {
    Falling,
    Stable,
    High,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WaveHealth {
    pub wave_id: WaveId,
    pub observed_at: DateTime<Utc>,
    pub wave_strength: f64,
    pub continuation_probability: f64,
    pub remaining_mfe_bps: f64,
    pub reversal_probability: f64,
    pub flow_persistence: FlowPersistence,
    pub exhaustion_probability: f64,
    pub regime_intact: bool,
    pub source_forecast_version: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum WaveManagerAction {
    Hold,
    Exit,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WaveManagementDecision {
    pub wave_id: WaveId,
    pub decided_at: DateTime<Utc>,
    pub action: WaveManagerAction,
    pub risk_exit: bool,
    pub reason_codes: Vec<String>,
    pub manager_version: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HorizonExcursion {
    pub horizon_seconds: u32,
    pub mfe_bps: Option<f64>,
    pub mae_bps: Option<f64>,
    pub time_to_mfe_seconds: Option<u32>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum FirstTouch {
    Target,
    Adverse,
    Neither,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BarrierOutcome {
    pub target_bps: u32,
    pub adverse_bps: u32,
    pub first_touch: FirstTouch,
    pub touch_seconds: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WaveOutcome {
    pub wave_outcome_id: WaveOutcomeId,
    pub wave_id: WaveId,
    pub symbol: String,
    pub candidate_timestamp: DateTime<Utc>,
    pub direction: Direction,
    pub ignition_timestamp: DateTime<Utc>,
    pub peak_timestamp: Option<DateTime<Utc>>,
    pub termination_timestamp: DateTime<Utc>,
    pub wave_duration_seconds: u32,
    pub time_to_peak_seconds: Option<u32>,
    pub excursions: Vec<HorizonExcursion>,
    pub barrier_outcomes: Vec<BarrierOutcome>,
    pub reversal_timestamp: Option<DateTime<Utc>>,
    pub real_wave: bool,
    pub false_ignition: bool,
    pub underlying_capture_possible: bool,
    pub option_capture_possible: Option<bool>,
    pub label_policy_version: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TradeWaveOutcome {
    pub trade_wave_outcome_id: TradeWaveOutcomeId,
    pub wave_id: WaveId,
    pub candidate_id: AttackCandidateId,
    pub entry_timestamp: DateTime<Utc>,
    pub exit_timestamp: DateTime<Utc>,
    pub option_mfe_micros: i64,
    pub option_mae_micros: i64,
    pub realized_after_cost_pnl_micros: i64,
    pub maximum_available_option_pnl_micros: Option<i64>,
    pub capture_ratio: Option<f64>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum FailureAttribution {
    GoodWaveGoodTrade,
    GoodWaveLateEntry,
    GoodWaveBadContract,
    GoodWaveEarlyExit,
    GoodWaveLateExit,
    FalseIgnition,
    CorrectDirectionInsufficientExcursion,
    WrongDirection,
    SpreadConsumedEdge,
    SlippageConsumedEdge,
    CommissionConsumedEdge,
    IvCollapse,
    ReversalTooFast,
    LiquidityReject,
    LateWaveNoTrade,
    InsufficientRemainingEdge,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FailureAttributionRecord {
    pub wave_id: WaveId,
    pub candidate_id: Option<AttackCandidateId>,
    pub attribution: FailureAttribution,
    pub reason_codes: Vec<String>,
    pub attribution_version: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TacticalDisposition {
    Supports,
    Contradicts,
    Uncertain,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TacticalAssessment {
    pub tactical_assessment_id: TacticalAssessmentId,
    pub symbol: String,
    pub wave_id: WaveId,
    pub detected_condition: MarketCondition,
    pub evidence_supporting: Vec<String>,
    pub evidence_contradicting: Vec<String>,
    pub continuation_context: String,
    pub reversal_context: String,
    pub late_wave_risk: String,
    pub matching_playbook: Playbook,
    pub disposition: TacticalDisposition,
    pub reason_codes: Vec<String>,
    pub authority: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TacticalAssessmentDraft {
    pub detected_condition: MarketCondition,
    pub evidence_supporting: Vec<String>,
    pub evidence_contradicting: Vec<String>,
    pub continuation_context: String,
    pub reversal_context: String,
    pub late_wave_risk: String,
    pub matching_playbook: Playbook,
    pub disposition: TacticalDisposition,
    pub reason_codes: Vec<String>,
}
