use crate::{FailureAttributionRecord, QualificationReport, TradeWaveOutcome, WaveOutcome};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use thiserror::Error;

pub const RESEARCH_AGENT_AUTHORITY: &str = "HYPOTHESIS_ONLY_REPLAY_QUALIFICATION_REQUIRED";

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ResearchAgentRole {
    IgnitionAnalyst,
    ContractAnalyst,
    ExitAnalyst,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PostSessionEvidence {
    pub session_ids: Vec<String>,
    pub wave_outcomes: Vec<WaveOutcome>,
    pub trade_outcomes: Vec<TradeWaveOutcome>,
    pub failure_attributions: Vec<FailureAttributionRecord>,
    pub qualification: Option<QualificationReport>,
    pub evidence_version: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ResearchFindingDraft {
    pub role: ResearchAgentRole,
    pub finding: String,
    pub evidence_supporting: Vec<String>,
    pub evidence_contradicting: Vec<String>,
    pub hypothesis: String,
    pub proposed_experiment: String,
    pub success_metric: String,
    pub reason_codes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ResearchFinding {
    pub role: ResearchAgentRole,
    pub finding: String,
    pub evidence_supporting: Vec<String>,
    pub evidence_contradicting: Vec<String>,
    pub hypothesis: String,
    pub proposed_experiment: String,
    pub success_metric: String,
    pub reason_codes: Vec<String>,
    pub authority: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExperimentProposalDraft {
    pub title: String,
    pub hypothesis: String,
    pub changed_component: String,
    pub frozen_control: String,
    pub evaluation_metric: String,
    pub expected_direction: String,
    pub replay_protocol: String,
    pub safety_constraints: Vec<String>,
    pub priority: u8,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ResearchProgramDraft {
    pub synthesis: String,
    pub proposals: Vec<ExperimentProposalDraft>,
    pub reason_codes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ResearchProgram {
    pub evidence_version: String,
    pub findings: Vec<ResearchFinding>,
    pub synthesis: String,
    pub proposals: Vec<ExperimentProposalDraft>,
    pub reason_codes: Vec<String>,
    pub authority: String,
}

#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum ResearchAgentError {
    #[error("post-session evidence exceeds its immutable bounds")]
    EvidenceBounds,
    #[error("research finding is malformed or has the wrong role")]
    InvalidFinding,
    #[error("supervisor research program is malformed")]
    InvalidProgram,
}

/// Enforces the bounded immutable evidence contract before any model request is made.
///
/// # Errors
///
/// Rejects empty identity fields or evidence collections beyond their fixed limits.
pub fn validate_post_session_evidence(
    evidence: &PostSessionEvidence,
) -> Result<(), ResearchAgentError> {
    if evidence.session_ids.is_empty()
        || evidence.session_ids.len() > 64
        || evidence
            .session_ids
            .iter()
            .any(|value| value.trim().is_empty())
        || evidence.evidence_version.trim().is_empty()
        || evidence.wave_outcomes.len() > 2_000
        || evidence.trade_outcomes.len() > 2_000
        || evidence.failure_attributions.len() > 2_000
    {
        return Err(ResearchAgentError::EvidenceBounds);
    }
    let sessions = evidence.session_ids.iter().collect::<BTreeSet<_>>();
    let wave_ids = evidence
        .wave_outcomes
        .iter()
        .map(|outcome| outcome.wave_id)
        .collect::<BTreeSet<_>>();
    let candidate_ids = evidence
        .trade_outcomes
        .iter()
        .map(|outcome| outcome.candidate_id)
        .collect::<BTreeSet<_>>();
    if sessions.len() != evidence.session_ids.len()
        || wave_ids.len() != evidence.wave_outcomes.len()
        || candidate_ids.len() != evidence.trade_outcomes.len()
        || evidence
            .trade_outcomes
            .iter()
            .any(|outcome| !wave_ids.contains(&outcome.wave_id))
        || evidence.failure_attributions.iter().any(|record| {
            !wave_ids.contains(&record.wave_id)
                || record
                    .candidate_id
                    .is_some_and(|candidate| !candidate_ids.contains(&candidate))
                || record.attribution_version.trim().is_empty()
                || record.reason_codes.is_empty()
                || record
                    .reason_codes
                    .iter()
                    .any(|reason| reason.trim().is_empty())
        })
    {
        return Err(ResearchAgentError::EvidenceBounds);
    }
    Ok(())
}

#[must_use]
pub fn research_finding_schema(role: ResearchAgentRole) -> Value {
    json!({
        "type": "json_schema",
        "name": "wave_research_finding",
        "strict": true,
        "schema": {
            "type": "object",
            "properties": {
                "role": {"type": "string", "enum": [role_name(role)]},
                "finding": {"type": "string"},
                "evidence_supporting": {"type": "array", "items": {"type": "string"}},
                "evidence_contradicting": {"type": "array", "items": {"type": "string"}},
                "hypothesis": {"type": "string"},
                "proposed_experiment": {"type": "string"},
                "success_metric": {"type": "string"},
                "reason_codes": {"type": "array", "items": {"type": "string"}}
            },
            "required": ["role", "finding", "evidence_supporting", "evidence_contradicting", "hypothesis", "proposed_experiment", "success_metric", "reason_codes"],
            "additionalProperties": false
        }
    })
}

#[must_use]
pub fn research_program_schema() -> Value {
    json!({
        "type": "json_schema",
        "name": "wave_research_program",
        "strict": true,
        "schema": {
            "type": "object",
            "properties": {
                "synthesis": {"type": "string"},
                "proposals": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "title": {"type": "string"},
                            "hypothesis": {"type": "string"},
                            "changed_component": {"type": "string", "enum": ["ACTION_HUNTER", "WAVE_DETECTOR", "SPECIALIST_PREDICTOR", "OPTION_SELECTOR", "POSITION_MANAGER"]},
                            "frozen_control": {"type": "string"},
                            "evaluation_metric": {"type": "string"},
                            "expected_direction": {"type": "string"},
                            "replay_protocol": {"type": "string"},
                            "safety_constraints": {"type": "array", "items": {"type": "string"}},
                            "priority": {"type": "integer", "minimum": 1, "maximum": 5}
                        },
                        "required": ["title", "hypothesis", "changed_component", "frozen_control", "evaluation_metric", "expected_direction", "replay_protocol", "safety_constraints", "priority"],
                        "additionalProperties": false
                    }
                },
                "reason_codes": {"type": "array", "items": {"type": "string"}}
            },
            "required": ["synthesis", "proposals", "reason_codes"],
            "additionalProperties": false
        }
    })
}

/// Adds immutable hypothesis-only authority after deterministic validation of all four outputs.
///
/// # Errors
///
/// Rejects missing/duplicate analyst roles, malformed findings, or an invalid experiment program.
pub fn materialize_research_program(
    evidence: &PostSessionEvidence,
    drafts: Vec<ResearchFindingDraft>,
    program: ResearchProgramDraft,
) -> Result<ResearchProgram, ResearchAgentError> {
    validate_post_session_evidence(evidence)?;
    let required = [
        ResearchAgentRole::IgnitionAnalyst,
        ResearchAgentRole::ContractAnalyst,
        ResearchAgentRole::ExitAnalyst,
    ];
    if drafts.len() != required.len()
        || required
            .into_iter()
            .any(|role| drafts.iter().filter(|draft| draft.role == role).count() != 1)
        || drafts.iter().any(invalid_finding)
    {
        return Err(ResearchAgentError::InvalidFinding);
    }
    if program.synthesis.trim().is_empty()
        || program.proposals.is_empty()
        || program.proposals.len() > 12
        || program.reason_codes.is_empty()
        || program.reason_codes.len() > 16
        || program.proposals.iter().any(invalid_proposal)
    {
        return Err(ResearchAgentError::InvalidProgram);
    }
    let findings = drafts
        .into_iter()
        .map(|draft| ResearchFinding {
            role: draft.role,
            finding: draft.finding,
            evidence_supporting: draft.evidence_supporting,
            evidence_contradicting: draft.evidence_contradicting,
            hypothesis: draft.hypothesis,
            proposed_experiment: draft.proposed_experiment,
            success_metric: draft.success_metric,
            reason_codes: draft.reason_codes,
            authority: RESEARCH_AGENT_AUTHORITY.to_owned(),
        })
        .collect();
    Ok(ResearchProgram {
        evidence_version: evidence.evidence_version.clone(),
        findings,
        synthesis: program.synthesis,
        proposals: program.proposals,
        reason_codes: program.reason_codes,
        authority: RESEARCH_AGENT_AUTHORITY.to_owned(),
    })
}

const fn role_name(role: ResearchAgentRole) -> &'static str {
    match role {
        ResearchAgentRole::IgnitionAnalyst => "IGNITION_ANALYST",
        ResearchAgentRole::ContractAnalyst => "CONTRACT_ANALYST",
        ResearchAgentRole::ExitAnalyst => "EXIT_ANALYST",
    }
}

fn invalid_finding(value: &ResearchFindingDraft) -> bool {
    value.finding.trim().is_empty()
        || value.hypothesis.trim().is_empty()
        || value.proposed_experiment.trim().is_empty()
        || value.success_metric.trim().is_empty()
        || value.reason_codes.is_empty()
        || value.reason_codes.len() > 16
        || value.evidence_supporting.len() > 16
        || value.evidence_contradicting.len() > 16
}

fn invalid_proposal(value: &ExperimentProposalDraft) -> bool {
    value.title.trim().is_empty()
        || value.hypothesis.trim().is_empty()
        || value.frozen_control.trim().is_empty()
        || value.evaluation_metric.trim().is_empty()
        || value.expected_direction.trim().is_empty()
        || value.replay_protocol.trim().is_empty()
        || value.safety_constraints.is_empty()
        || value.safety_constraints.len() > 16
        || !(1..=5).contains(&value.priority)
        || ![
            "ACTION_HUNTER",
            "WAVE_DETECTOR",
            "SPECIALIST_PREDICTOR",
            "OPTION_SELECTOR",
            "POSITION_MANAGER",
        ]
        .contains(&value.changed_component.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schemas_are_strict_and_have_no_tools_or_authority_fields() {
        let schemas = [
            research_finding_schema(ResearchAgentRole::IgnitionAnalyst),
            research_program_schema(),
        ];
        for schema in schemas {
            let encoded = serde_json::to_string(&schema).unwrap();
            assert!(encoded.contains("additionalProperties\":false"));
            assert!(!encoded.contains("broker"));
            assert!(!encoded.contains("promotion"));
        }
    }
}
