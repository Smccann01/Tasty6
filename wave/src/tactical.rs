use crate::{
    ActionSnapshot, BarrierRace, ContractEconomics, OiLandscape, OptionFlowFeatures,
    TACTICAL_AUTHORITY, TacticalAssessment, TacticalAssessmentDraft, WAVE_AUTHORITY, WaveForecast,
    WaveObservation, WaveOutcome, action_snapshot_id,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use tasty6_core::TacticalAssessmentId;
use thiserror::Error;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MarketContext {
    pub observed_at: DateTime<Utc>,
    pub regime: String,
    pub summary: String,
    pub reason_codes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SectorContext {
    pub symbol: String,
    pub sector: String,
    pub observed_at: DateTime<Utc>,
    pub relative_strength_bps: f64,
    pub summary: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TacticalEvidenceBundle {
    pub symbol: String,
    pub published_at: DateTime<Utc>,
    pub action_snapshot: ActionSnapshot,
    pub wave_state: WaveObservation,
    pub wave_forecast: WaveForecast,
    pub option_flow: OptionFlowFeatures,
    pub oi_landscape: Option<OiLandscape>,
    pub barrier_races: Vec<BarrierRace>,
    pub contract_economics: Vec<ContractEconomics>,
    pub recent_wave_outcomes: Vec<WaveOutcome>,
    pub market_context: MarketContext,
    pub sector_context: SectorContext,
    pub evidence_version: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TacticalEvidenceSet {
    pub bundles: Vec<TacticalEvidenceBundle>,
    pub maximum_symbols: usize,
    pub maximum_recent_outcomes_per_symbol: usize,
}

#[derive(Clone, Debug)]
pub struct TacticalToolRegistry {
    bundles: BTreeMap<String, TacticalEvidenceBundle>,
    maximum_recent_outcomes_per_symbol: usize,
}

#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum TacticalError {
    #[error("tactical evidence set violates its bounds")]
    EvidenceBounds,
    #[error("tactical evidence has inconsistent symbol, wave, or causal timestamps")]
    InconsistentEvidence,
    #[error("unknown tactical symbol")]
    UnknownSymbol,
    #[error("unknown or non-read-only tactical tool")]
    UnknownTool,
    #[error("tactical assessment draft is malformed")]
    InvalidAssessment,
}

impl TacticalToolRegistry {
    /// Builds a bounded immutable tool registry from already-published causal evidence.
    ///
    /// # Errors
    ///
    /// Rejects over-broad, inconsistent, future-dated, or duplicate evidence.
    pub fn new(evidence: TacticalEvidenceSet) -> Result<Self, TacticalError> {
        if evidence.maximum_symbols == 0
            || evidence.maximum_recent_outcomes_per_symbol == 0
            || evidence.bundles.len() > evidence.maximum_symbols
        {
            return Err(TacticalError::EvidenceBounds);
        }
        let mut bundles = BTreeMap::new();
        for mut bundle in evidence.bundles {
            validate_bundle(&bundle, evidence.maximum_recent_outcomes_per_symbol)?;
            bundle.symbol.make_ascii_uppercase();
            if bundles.insert(bundle.symbol.clone(), bundle).is_some() {
                return Err(TacticalError::InconsistentEvidence);
            }
        }
        Ok(Self {
            bundles,
            maximum_recent_outcomes_per_symbol: evidence.maximum_recent_outcomes_per_symbol,
        })
    }

    /// Executes one allowlisted read-only evidence lookup.
    ///
    /// # Errors
    ///
    /// Rejects unknown symbols and every tool name outside the frozen read-only allowlist.
    pub fn execute(&self, tool_name: &str, symbol: &str) -> Result<Value, TacticalError> {
        let bundle = self
            .bundles
            .get(&symbol.to_ascii_uppercase())
            .ok_or(TacticalError::UnknownSymbol)?;
        let value = match tool_name {
            "get_action_snapshot" => serde_json::to_value(&bundle.action_snapshot),
            "get_wave_state" => serde_json::to_value(&bundle.wave_state),
            "get_wave_forecast" => serde_json::to_value(&bundle.wave_forecast),
            "get_option_flow" => serde_json::to_value(&bundle.option_flow),
            "get_oi_landscape" => serde_json::to_value(&bundle.oi_landscape),
            "get_barrier_race" => serde_json::to_value(&bundle.barrier_races),
            "get_contract_economics" => serde_json::to_value(&bundle.contract_economics),
            "get_recent_wave_outcomes" => serde_json::to_value(
                bundle
                    .recent_wave_outcomes
                    .iter()
                    .rev()
                    .take(self.maximum_recent_outcomes_per_symbol)
                    .collect::<Vec<_>>(),
            ),
            "get_market_context" => serde_json::to_value(&bundle.market_context),
            "get_sector_context" => serde_json::to_value(&bundle.sector_context),
            _ => return Err(TacticalError::UnknownTool),
        };
        value.map_err(|_| TacticalError::InconsistentEvidence)
    }

    /// Returns strict Responses API function definitions. Every function is read-only and accepts
    /// only a required symbol; there is no order, configuration, ARM, or risk-override tool.
    #[must_use]
    pub fn openai_tool_definitions() -> Value {
        Value::Array(
            [
                ("get_action_snapshot", "Read causal scan evidence."),
                (
                    "get_wave_state",
                    "Read the deterministic wave lifecycle state.",
                ),
                (
                    "get_wave_forecast",
                    "Read the deterministic short-horizon wave forecast.",
                ),
                (
                    "get_option_flow",
                    "Read bounded approximate option-flow evidence.",
                ),
                ("get_oi_landscape", "Read structural open-interest terrain."),
                (
                    "get_barrier_race",
                    "Read target/adverse competing-risk probabilities.",
                ),
                (
                    "get_contract_economics",
                    "Read after-cost real-contract economics.",
                ),
                (
                    "get_recent_wave_outcomes",
                    "Read bounded post-hoc wave outcomes.",
                ),
                ("get_market_context", "Read published market context."),
                (
                    "get_sector_context",
                    "Read published sector-relative context.",
                ),
            ]
            .into_iter()
            .map(|(name, description)| {
                json!({
                    "type": "function",
                    "name": name,
                    "description": description,
                    "strict": true,
                    "parameters": {
                        "type": "object",
                        "properties": {
                            "symbol": {"type": "string", "description": "Exact underlying symbol"}
                        },
                        "required": ["symbol"],
                        "additionalProperties": false
                    }
                })
            })
            .collect(),
        )
    }

    #[must_use]
    pub fn bundle(&self, symbol: &str) -> Option<&TacticalEvidenceBundle> {
        self.bundles.get(&symbol.to_ascii_uppercase())
    }
}

/// Strict structured-output schema for a model-produced draft. Identity and authority are added by
/// deterministic application code after validation, never accepted from model output.
#[must_use]
pub fn tactical_assessment_schema() -> Value {
    json!({
        "type": "json_schema",
        "name": "tactical_assessment_draft",
        "strict": true,
        "schema": {
            "type": "object",
            "properties": {
                "detected_condition": {"type": "string", "enum": ["IGNITION", "BREAKOUT_EXPANSION", "MOMENTUM_CONTINUATION", "SQUEEZE_EXPANSION", "EXHAUSTION_REVERSAL", "CHOP_NO_EDGE"]},
                "evidence_supporting": {"type": "array", "items": {"type": "string"}},
                "evidence_contradicting": {"type": "array", "items": {"type": "string"}},
                "continuation_context": {"type": "string"},
                "reversal_context": {"type": "string"},
                "late_wave_risk": {"type": "string"},
                "matching_playbook": {"type": "string", "enum": ["IGNITION_MOMENTUM", "CONTINUATION", "REVERSAL_WATCH", "NO_TRADE"]},
                "disposition": {"type": "string", "enum": ["SUPPORTS", "CONTRADICTS", "UNCERTAIN"]},
                "reason_codes": {"type": "array", "items": {"type": "string"}}
            },
            "required": ["detected_condition", "evidence_supporting", "evidence_contradicting", "continuation_context", "reversal_context", "late_wave_risk", "matching_playbook", "disposition", "reason_codes"],
            "additionalProperties": false
        }
    })
}

/// Binds a validated language-model draft to deterministic identity and shadow-only authority.
///
/// # Errors
///
/// Rejects empty explanations, over-broad evidence lists, or a condition mismatch with the
/// published evidence. Contradiction is allowed; identity mutation is not.
pub fn materialize_tactical_assessment(
    bundle: &TacticalEvidenceBundle,
    draft: TacticalAssessmentDraft,
) -> Result<TacticalAssessment, TacticalError> {
    if draft.continuation_context.trim().is_empty()
        || draft.reversal_context.trim().is_empty()
        || draft.late_wave_risk.trim().is_empty()
        || draft.reason_codes.is_empty()
        || draft.evidence_supporting.len() > 16
        || draft.evidence_contradicting.len() > 16
        || draft.reason_codes.len() > 16
        || draft.detected_condition != bundle.wave_state.condition
        || draft
            .evidence_supporting
            .iter()
            .chain(&draft.evidence_contradicting)
            .chain(&draft.reason_codes)
            .any(|value| value.trim().is_empty())
    {
        return Err(TacticalError::InvalidAssessment);
    }
    let assessment_id = TacticalAssessmentId::derived(&format!(
        "tactical-assessment/{}/{}/{}",
        bundle.wave_forecast.wave_id, bundle.published_at, bundle.evidence_version
    ));
    Ok(TacticalAssessment {
        tactical_assessment_id: assessment_id,
        symbol: bundle.symbol.clone(),
        wave_id: bundle.wave_forecast.wave_id,
        detected_condition: draft.detected_condition,
        evidence_supporting: draft.evidence_supporting,
        evidence_contradicting: draft.evidence_contradicting,
        continuation_context: draft.continuation_context,
        reversal_context: draft.reversal_context,
        late_wave_risk: draft.late_wave_risk,
        matching_playbook: draft.matching_playbook,
        disposition: draft.disposition,
        reason_codes: draft.reason_codes,
        authority: TACTICAL_AUTHORITY.to_owned(),
    })
}

fn validate_bundle(
    bundle: &TacticalEvidenceBundle,
    maximum_recent_outcomes: usize,
) -> Result<(), TacticalError> {
    let symbol = bundle.symbol.to_ascii_uppercase();
    if symbol.is_empty()
        || bundle.action_snapshot.symbol.to_ascii_uppercase() != symbol
        || bundle.wave_state.symbol.to_ascii_uppercase() != symbol
        || bundle.wave_forecast.symbol.to_ascii_uppercase() != symbol
        || bundle.sector_context.symbol.to_ascii_uppercase() != symbol
        || bundle.wave_state.wave_id != Some(bundle.wave_forecast.wave_id)
        || bundle.action_snapshot.action_snapshot_id != action_snapshot_id(&bundle.action_snapshot)
        || bundle.wave_state.source_snapshot_id != bundle.action_snapshot.source_snapshot_id
        || bundle.wave_forecast.forecast_at != bundle.wave_state.observed_at
        || bundle.wave_state.authority != WAVE_AUTHORITY
        || bundle.wave_forecast.authority != WAVE_AUTHORITY
        || bundle.action_snapshot.observed_at > bundle.published_at
        || bundle.wave_state.observed_at > bundle.published_at
        || bundle.wave_forecast.forecast_at > bundle.published_at
        || bundle.market_context.observed_at > bundle.published_at
        || bundle.sector_context.observed_at > bundle.published_at
        || bundle.recent_wave_outcomes.len() > maximum_recent_outcomes
        || bundle.barrier_races.len() > 6
        || bundle.contract_economics.len() > 64
        || bundle.recent_wave_outcomes.iter().any(|outcome| {
            outcome.symbol.to_ascii_uppercase() != symbol
                || outcome.termination_timestamp > bundle.published_at
        })
        || bundle.market_context.regime.trim().is_empty()
        || bundle.market_context.summary.trim().is_empty()
        || bundle.sector_context.sector.trim().is_empty()
        || bundle.sector_context.summary.trim().is_empty()
        || !bundle.sector_context.relative_strength_bps.is_finite()
        || bundle.evidence_version.trim().is_empty()
    {
        return Err(TacticalError::InconsistentEvidence);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_surface_contains_no_mutating_capability() {
        let tools = TacticalToolRegistry::openai_tool_definitions();
        let encoded = serde_json::to_string(&tools).unwrap();
        assert!(encoded.contains("get_wave_forecast"));
        for forbidden in ["submit_order", "arm_live", "set_threshold", "override_risk"] {
            assert!(!encoded.contains(forbidden));
        }
        for tool in tools.as_array().unwrap() {
            assert_eq!(tool.get("strict"), Some(&Value::Bool(true)));
            assert_eq!(
                tool.pointer("/parameters/additionalProperties"),
                Some(&Value::Bool(false))
            );
        }
    }
}
