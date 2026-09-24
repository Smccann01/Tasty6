use crate::{
    ActionHunterPolicy, ActionScore, ActionSnapshot, AttackDecision, AttackDisposition,
    AttackGateInput, AttackGatePolicy, BarrierModelInput, ForecastEstimate,
    SpecialistFeatureVector, WAVE_AUTHORITY, WaveDetectorError, WaveDetectorPolicy, WaveForecast,
    WaveObservation, WaveSignals, WaveStateDetector, barrier_races, build_wave_forecast,
    evaluate_attack, predict_specialists, score_action,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WaveFrame {
    pub action_snapshot: ActionSnapshot,
    pub wave_signals: WaveSignals,
    pub specialist_features: SpecialistFeatureVector,
    pub barrier_model: BarrierModelInput,
    pub forecast_estimate: ForecastEstimate,
    pub contracts: Vec<crate::ContractEconomics>,
    pub existing_consider_passed: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WaveEvaluation {
    pub action: ActionScore,
    pub wave: WaveObservation,
    pub forecast: Option<WaveForecast>,
    pub attack: AttackDecision,
    pub authority: String,
}

#[derive(Clone, Debug)]
pub struct WaveTrader {
    action_policy: ActionHunterPolicy,
    detector: WaveStateDetector,
    attack_policy: AttackGatePolicy,
}

#[derive(Clone, Debug, Error)]
pub enum WaveEngineError {
    #[error(transparent)]
    Action(#[from] crate::ActionError),
    #[error(transparent)]
    Detector(#[from] WaveDetectorError),
    #[error(transparent)]
    Forecast(#[from] crate::ForecastError),
    #[error(transparent)]
    Attack(#[from] crate::AttackError),
}

impl WaveTrader {
    /// Creates a SIM/research-only Wave Trader with frozen campaign policies.
    ///
    /// # Errors
    ///
    /// Returns an error if the detector policy is invalid.
    pub fn new(
        action_policy: ActionHunterPolicy,
        detector_policy: WaveDetectorPolicy,
        attack_policy: AttackGatePolicy,
    ) -> Result<Self, WaveEngineError> {
        Ok(Self {
            action_policy,
            detector: WaveStateDetector::new(detector_policy)?,
            attack_policy,
        })
    }

    /// Runs SCAN → DETECT → ATTACK for one causal frame. Focus allocation is performed across
    /// the resulting `ActionScores` with [`crate::allocate_focus`].
    ///
    /// # Errors
    ///
    /// Rejects malformed evidence or model outputs; no partial trade decision is emitted.
    pub fn evaluate(&mut self, frame: &WaveFrame) -> Result<WaveEvaluation, WaveEngineError> {
        let action = score_action(&frame.action_snapshot, &self.action_policy)?;
        let wave = self.detector.observe(
            &action,
            &frame.wave_signals,
            frame.action_snapshot.source_snapshot_id,
            &frame.action_snapshot.config_hash,
        )?;
        if !wave.state.is_active() || wave.wave_id.is_none() {
            return Ok(WaveEvaluation {
                action,
                wave,
                forecast: None,
                attack: AttackDecision {
                    wave_id: None,
                    disposition: AttackDisposition::ObserveOnly,
                    candidate: None,
                    reason_codes: vec!["NO_CONFIRMED_WAVE_OBSERVE_ONLY".to_owned()],
                    gate_version: self.attack_policy.gate_version.clone(),
                    authority: WAVE_AUTHORITY.to_owned(),
                },
                authority: WAVE_AUTHORITY.to_owned(),
            });
        }
        let predictions = predict_specialists(&frame.specialist_features);
        let races = barrier_races(&frame.barrier_model);
        let forecast = build_wave_forecast(&wave, &predictions, races, &frame.forecast_estimate)?;
        let attack = evaluate_attack(
            &AttackGateInput {
                action: &action,
                forecast: &forecast,
                contracts: &frame.contracts,
                existing_consider_passed: frame.existing_consider_passed,
                evaluated_at: frame.action_snapshot.observed_at,
            },
            &self.attack_policy,
        )?;
        Ok(WaveEvaluation {
            action,
            wave,
            forecast: Some(forecast),
            attack,
            authority: WAVE_AUTHORITY.to_owned(),
        })
    }
}

impl Default for WaveTrader {
    fn default() -> Self {
        Self::new(
            ActionHunterPolicy::default(),
            WaveDetectorPolicy::default(),
            AttackGatePolicy::default(),
        )
        .expect("default Wave Trader policies are valid")
    }
}
