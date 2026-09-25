use std::collections::{BTreeMap, BTreeSet, VecDeque};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::FAST_WAVE_AUTHORITY;

pub const DECISION_TRACE_SCHEMA_VERSION: u16 = 1;
pub const DECISION_TRACE_POLICY_VERSION: &str = "FAST_WAVE_DECISION_TRACE_V1";

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DecisionTraceLane {
    System,
    Attention,
    Warm,
    Wave,
    Fire,
    Execution,
    Position,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DecisionTraceStage {
    SourceHealth,
    Discovered,
    Watched,
    Hot,
    Attack,
    CandidateBuilt,
    Staged,
    Armed,
    WaveDetected,
    Triggered,
    FireEligible,
    Submitted,
    Filled,
    Managed,
    Closed,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DecisionTraceStatus {
    NotReached,
    Waiting,
    Ready,
    Passed,
    Blocked,
    Terminal,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DecisionBlockerClass {
    System,
    Data,
    Attention,
    Warm,
    Policy,
    Trigger,
    Fire,
    Risk,
    Execution,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DecisionTraceFact {
    pub name: String,
    pub observed: Option<f64>,
    pub required: Option<f64>,
    pub unit: Option<String>,
    pub value: Option<String>,
}

impl DecisionTraceFact {
    #[must_use]
    pub fn numeric(name: impl Into<String>, observed: f64, required: f64, unit: &str) -> Self {
        Self {
            name: name.into(),
            observed: Some(observed),
            required: Some(required),
            unit: Some(unit.to_owned()),
            value: None,
        }
    }

    #[must_use]
    pub fn text(name: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            observed: None,
            required: None,
            unit: None,
            value: Some(value.into()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DecisionTraceBlocker {
    pub code: String,
    pub class: DecisionBlockerClass,
    pub lane: DecisionTraceLane,
    pub stage: DecisionTraceStage,
    pub facts: Vec<DecisionTraceFact>,
    pub retry_condition: Option<String>,
    pub source_id: Option<String>,
    pub policy_version: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DecisionTraceStageView {
    pub lane: DecisionTraceLane,
    pub stage: DecisionTraceStage,
    pub status: DecisionTraceStatus,
    pub entered_at: DateTime<Utc>,
    pub last_evaluated_at: DateTime<Utc>,
    pub exited_at: Option<DateTime<Utc>>,
    pub reason_codes: Vec<String>,
    pub facts: Vec<DecisionTraceFact>,
    pub source_ids: Vec<String>,
    pub policy_version: String,
}

impl DecisionTraceStageView {
    #[must_use]
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        lane: DecisionTraceLane,
        stage: DecisionTraceStage,
        status: DecisionTraceStatus,
        observed_at: DateTime<Utc>,
        reason_codes: Vec<String>,
        facts: Vec<DecisionTraceFact>,
        source_ids: Vec<String>,
        policy_version: impl Into<String>,
    ) -> Self {
        Self {
            lane,
            stage,
            status,
            entered_at: observed_at,
            last_evaluated_at: observed_at,
            exited_at: None,
            reason_codes,
            facts,
            source_ids,
            policy_version: policy_version.into(),
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DecisionTraceLineage {
    pub source_snapshot_id: Option<String>,
    pub action_snapshot_id: Option<String>,
    pub wave_id: Option<String>,
    pub magazine_generation_id: Option<String>,
    pub staged_candidate_id: Option<String>,
    pub armed_ticket_id: Option<String>,
    pub hot_trigger_id: Option<String>,
    pub fire_decision_id: Option<String>,
    pub candidate_id: Option<String>,
    pub order_id: Option<String>,
    pub position_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DecisionCandidateTrace {
    pub staged_candidate_id: String,
    pub armed_ticket_id: Option<String>,
    pub direction: String,
    pub structure: String,
    pub state: String,
    pub quote_age_ms: Option<i64>,
    pub greeks_age_ms: Option<i64>,
    pub consider_age_ms: i64,
    pub expected_net_edge: f64,
    pub blockers: Vec<DecisionTraceBlocker>,
    pub primary_blocker: Option<DecisionTraceBlocker>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DecisionTraceView {
    pub schema_version: u16,
    pub symbol: String,
    pub observed_at: DateTime<Utc>,
    pub disposition: String,
    pub stages: Vec<DecisionTraceStageView>,
    pub recent_transitions: Vec<DecisionTraceStageView>,
    pub candidates: Vec<DecisionCandidateTrace>,
    pub blockers: Vec<DecisionTraceBlocker>,
    pub primary_blocker: Option<DecisionTraceBlocker>,
    pub next_condition: String,
    pub lineage: DecisionTraceLineage,
    pub policy_versions: BTreeMap<String, String>,
    pub trace_complete: bool,
    pub authority: String,
}

impl DecisionTraceView {
    #[must_use]
    pub fn empty(symbol: impl Into<String>, observed_at: DateTime<Utc>) -> Self {
        Self {
            schema_version: DECISION_TRACE_SCHEMA_VERSION,
            symbol: symbol.into(),
            observed_at,
            disposition: "WAITING".to_owned(),
            stages: Vec::new(),
            recent_transitions: Vec::new(),
            candidates: Vec::new(),
            blockers: Vec::new(),
            primary_blocker: None,
            next_condition: "WAIT_FOR_EVIDENCE".to_owned(),
            lineage: DecisionTraceLineage::default(),
            policy_versions: BTreeMap::new(),
            trace_complete: true,
            authority: format!("{FAST_WAVE_AUTHORITY}_DIAGNOSTIC_READ_MODEL"),
        }
    }
}

/// Retains transition clocks while accepting a newly derived authoritative stage snapshot.
#[derive(Clone, Debug, Default)]
pub struct DecisionTraceReducer {
    stages: BTreeMap<(String, DecisionTraceLane, DecisionTraceStage), DecisionTraceStageView>,
    history: BTreeMap<String, VecDeque<DecisionTraceStageView>>,
}

impl DecisionTraceReducer {
    pub fn retain_symbols(&mut self, symbols: &BTreeSet<String>) {
        self.stages
            .retain(|(symbol, _, _), _| symbols.contains(symbol));
        self.history.retain(|symbol, _| symbols.contains(symbol));
    }

    #[must_use]
    pub fn reduce_stage(
        &mut self,
        symbol: &str,
        mut incoming: DecisionTraceStageView,
    ) -> DecisionTraceStageView {
        let key = (symbol.to_owned(), incoming.lane, incoming.stage);
        if let Some(prior) = self.stages.get(&key) {
            if incoming.last_evaluated_at < prior.last_evaluated_at {
                return prior.clone();
            }
            if incoming.status == prior.status {
                incoming.entered_at = prior.entered_at;
                incoming.exited_at = None;
            } else {
                let mut completed = prior.clone();
                completed.exited_at = Some(incoming.last_evaluated_at);
                let history = self.history.entry(symbol.to_owned()).or_default();
                if history.len() == 128 {
                    let _ = history.pop_front();
                }
                history.push_back(completed);
                incoming.entered_at = incoming.last_evaluated_at;
            }
        }
        self.stages.insert(key, incoming.clone());
        incoming
    }

    #[must_use]
    pub fn recent_transitions(&self, symbol: &str) -> Vec<DecisionTraceStageView> {
        self.history
            .get(symbol)
            .map_or_else(Vec::new, |items| items.iter().cloned().collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn stage(at: DateTime<Utc>, status: DecisionTraceStatus) -> DecisionTraceStageView {
        DecisionTraceStageView::new(
            DecisionTraceLane::Warm,
            DecisionTraceStage::Armed,
            status,
            at,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            DECISION_TRACE_POLICY_VERSION,
        )
    }

    #[test]
    fn reducer_preserves_entry_time_until_status_changes() {
        let start = Utc.timestamp_opt(1_750_000_000, 0).unwrap();
        let mut reducer = DecisionTraceReducer::default();
        let first = reducer.reduce_stage("SPY", stage(start, DecisionTraceStatus::Waiting));
        let same = reducer.reduce_stage(
            "SPY",
            stage(
                start + chrono::Duration::seconds(1),
                DecisionTraceStatus::Waiting,
            ),
        );
        assert_eq!(same.entered_at, first.entered_at);
        let changed = reducer.reduce_stage(
            "SPY",
            stage(
                start + chrono::Duration::seconds(2),
                DecisionTraceStatus::Ready,
            ),
        );
        assert_eq!(changed.entered_at, start + chrono::Duration::seconds(2));
        let history = reducer.recent_transitions("SPY");
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].entered_at, start);
        assert_eq!(
            history[0].exited_at,
            Some(start + chrono::Duration::seconds(2))
        );
    }

    #[test]
    fn reducer_ignores_out_of_order_observations() {
        let start = Utc.timestamp_opt(1_750_000_000, 0).unwrap();
        let mut reducer = DecisionTraceReducer::default();
        let current = reducer.reduce_stage("SPY", stage(start, DecisionTraceStatus::Ready));
        let older = reducer.reduce_stage(
            "SPY",
            stage(
                start - chrono::Duration::seconds(1),
                DecisionTraceStatus::Blocked,
            ),
        );
        assert_eq!(older, current);
    }
}
