//! V4 skill matrix and residual-correlation memory.
//!
//! These artifacts are research-only. They cannot change routing, pruning, SIM selection, or LIVE
//! authority.

#![allow(clippy::cast_precision_loss)]

use crate::TastyCastError;
use crate::v4::frozen_v3_controls;
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

pub const SKILL_MATRIX_VERSION: &str = "TASTYCAST_V4_SKILL_MATRIX_V1";
pub const SKILL_MATRIX_AUTHORITY: &str = "RESEARCH_ONLY_NO_PROMOTION_AUTHORITY";
pub const RESIDUAL_CORRELATION_VERSION: &str = "TASTYCAST_V4_RESIDUAL_CORRELATION_V1";
pub const RESIDUAL_CORRELATION_AUTHORITY: &str = "RESEARCH_ONLY_NO_PROMOTION_AUTHORITY";
pub const SKILL_MATRIX_BOOTSTRAP_REPLICATES: usize = 2_000;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SkillHierarchyLevel {
    ModelHorizonRegimeSideDistanceSessionPhase,
    ModelHorizonRegimeSideDistance,
    ModelHorizonSideDistance,
    ModelHorizon,
    Model,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SkillCellStatus {
    Insufficient,
    Warming,
    Reviewable,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillObservation {
    pub forecast_id: String,
    pub model_id: String,
    pub trading_date: String,
    pub horizon_seconds: u32,
    pub regime: String,
    pub side: String,
    pub normalized_distance: f64,
    pub session_phase: String,
    pub probability: f64,
    pub outcome: f64,
    pub predicted_touch_time_seconds: Option<f64>,
    pub realized_touch_time_seconds: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillMatrixCell {
    pub model_id: String,
    pub hierarchy_level: SkillHierarchyLevel,
    pub horizon_seconds: Option<u32>,
    pub regime: Option<String>,
    pub side: Option<String>,
    pub normalized_distance: Option<f64>,
    pub session_phase: Option<String>,
    pub sample_count: u64,
    pub unique_days: u64,
    pub mean_brier: f64,
    pub mean_log_loss: f64,
    pub calibration_error: f64,
    pub touch_time_mae_seconds: Option<f64>,
    pub best_incumbent_model_id: String,
    pub brier_skill_vs_best_incumbent: Option<f64>,
    pub brier_delta_vs_best_ci95_lower: Option<f64>,
    pub brier_delta_vs_best_ci95_upper: Option<f64>,
    pub status: SkillCellStatus,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResidualCorrelationPair {
    pub model_id_left: String,
    pub model_id_right: String,
    pub sample_count: u64,
    pub unique_days: u64,
    pub residual_correlation: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillMatrixArtifact {
    pub schema_version: u16,
    pub version: String,
    pub status: String,
    pub authority: String,
    pub generated_at: DateTime<Utc>,
    pub training_cutoff_date: String,
    pub evidence_days: u64,
    pub bootstrap_replicates: u64,
    pub cells: Vec<SkillMatrixCell>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResidualCorrelationArtifact {
    pub schema_version: u16,
    pub version: String,
    pub status: String,
    pub authority: String,
    pub generated_at: DateTime<Utc>,
    pub training_cutoff_date: String,
    pub pairs: Vec<ResidualCorrelationPair>,
}

#[must_use]
pub fn skill_cell_status(unique_days: u64) -> SkillCellStatus {
    match unique_days {
        0..=4 => SkillCellStatus::Insufficient,
        5..=9 => SkillCellStatus::Warming,
        _ => SkillCellStatus::Reviewable,
    }
}

/// Aggregates observations into the hierarchical skill matrix.
#[must_use]
pub fn build_skill_matrix(observations: &[SkillObservation]) -> Vec<SkillMatrixCell> {
    let mut grouped = BTreeMap::<CellKey, BTreeMap<String, DayStats>>::new();
    for observation in observations {
        if !observation.probability.is_finite()
            || !(0.0..=1.0).contains(&observation.probability)
            || !observation.outcome.is_finite()
        {
            continue;
        }
        for key in hierarchy_keys(observation) {
            grouped
                .entry(key)
                .or_default()
                .entry(observation.trading_date.clone())
                .or_default()
                .add(observation);
        }
    }
    let mut by_slice =
        BTreeMap::<SliceKey, BTreeMap<String, (SliceAggregate, BTreeMap<String, DayStats>)>>::new();
    for (key, days) in &grouped {
        let aggregate = SliceAggregate::from_days(days);
        by_slice
            .entry(key.slice())
            .or_default()
            .insert(key.model_id.clone(), (aggregate, days.clone()));
    }
    let mut cells = Vec::new();
    for (key, days) in grouped {
        let aggregate = SliceAggregate::from_days(&days);
        let slice = by_slice.get(&key.slice()).cloned().unwrap_or_default();
        let best = best_incumbent(&slice);
        let best_id = best.as_ref().map(|(id, _, _)| id.clone());
        let (skill, delta_ci) = match &best {
            Some((id, best_brier, best_days)) => {
                let skill =
                    (*best_brier > f64::EPSILON).then(|| 1.0 - aggregate.mean_brier / best_brier);
                let ci = if *id == key.model_id {
                    (Some(0.0), Some(0.0))
                } else {
                    day_block_delta_ci(&days, best_days)
                };
                (skill, ci)
            }
            None => (None, (None, None)),
        };
        cells.push(SkillMatrixCell {
            model_id: key.model_id,
            hierarchy_level: key.level,
            horizon_seconds: key.horizon_seconds,
            regime: none_if_empty(&key.regime),
            side: none_if_empty(&key.side),
            normalized_distance: (!key.distance_label.is_empty())
                .then(|| key.distance_label.parse().unwrap_or(f64::NAN)),
            session_phase: none_if_empty(&key.session_phase),
            sample_count: aggregate.sample_count,
            unique_days: aggregate.unique_days,
            mean_brier: aggregate.mean_brier,
            mean_log_loss: aggregate.mean_log_loss,
            calibration_error: aggregate.calibration_error,
            touch_time_mae_seconds: aggregate.touch_time_mae_seconds,
            best_incumbent_model_id: best_id.unwrap_or_else(|| "NONE".to_owned()),
            brier_skill_vs_best_incumbent: skill,
            brier_delta_vs_best_ci95_lower: delta_ci.0,
            brier_delta_vs_best_ci95_upper: delta_ci.1,
            status: skill_cell_status(aggregate.unique_days),
        });
    }
    cells.sort_by(|left, right| {
        left.model_id
            .cmp(&right.model_id)
            .then(left.hierarchy_level.cmp(&right.hierarchy_level))
            .then(left.horizon_seconds.cmp(&right.horizon_seconds))
            .then(left.regime.cmp(&right.regime))
            .then(left.side.cmp(&right.side))
            .then(
                left.normalized_distance
                    .partial_cmp(&right.normalized_distance)
                    .unwrap_or(Ordering::Equal),
            )
            .then(left.session_phase.cmp(&right.session_phase))
    });
    cells
}

/// Pairwise residual correlation on overlapping matured barriers.
#[must_use]
pub fn build_residual_correlation(
    observations: &[SkillObservation],
) -> Vec<ResidualCorrelationPair> {
    let mut by_event = BTreeMap::<EventKey, BTreeMap<String, (f64, String)>>::new();
    for observation in observations {
        if !observation.probability.is_finite() || !observation.outcome.is_finite() {
            continue;
        }
        by_event
            .entry(EventKey::from(observation))
            .or_default()
            .insert(
                observation.model_id.clone(),
                (
                    observation.probability - observation.outcome,
                    observation.trading_date.clone(),
                ),
            );
    }
    let mut pairs = BTreeMap::<(String, String), PairStats>::new();
    for models in by_event.values() {
        let ids = models.keys().cloned().collect::<Vec<_>>();
        for left_index in 0..ids.len() {
            for right_index in (left_index + 1)..ids.len() {
                let left_id = &ids[left_index];
                let right_id = &ids[right_index];
                let (left_residual, left_date) = &models[left_id];
                let (right_residual, _) = &models[right_id];
                pairs
                    .entry((left_id.clone(), right_id.clone()))
                    .or_default()
                    .add(*left_residual, *right_residual, left_date);
            }
        }
    }
    pairs
        .into_iter()
        .filter_map(|((left, right), stats)| {
            (stats.count >= 2).then(|| ResidualCorrelationPair {
                model_id_left: left,
                model_id_right: right,
                sample_count: stats.count,
                unique_days: u64::try_from(stats.days.len()).unwrap_or(u64::MAX),
                residual_correlation: stats.pearson(),
            })
        })
        .collect()
}

/// Resolves the finest cell that is not `INSUFFICIENT`.
#[must_use]
pub fn resolve_skill_cell<'a>(
    cells: &'a [SkillMatrixCell],
    model_id: &str,
    horizon_seconds: u32,
    regime: &str,
    side: &str,
    normalized_distance: f64,
    session_phase: &str,
) -> Option<&'a SkillMatrixCell> {
    let distance = format!("{normalized_distance:.1}");
    let candidates = [
        (
            SkillHierarchyLevel::ModelHorizonRegimeSideDistanceSessionPhase,
            Some(horizon_seconds),
            Some(regime),
            Some(side),
            Some(distance.as_str()),
            Some(session_phase),
        ),
        (
            SkillHierarchyLevel::ModelHorizonRegimeSideDistance,
            Some(horizon_seconds),
            Some(regime),
            Some(side),
            Some(distance.as_str()),
            None,
        ),
        (
            SkillHierarchyLevel::ModelHorizonSideDistance,
            Some(horizon_seconds),
            None,
            Some(side),
            Some(distance.as_str()),
            None,
        ),
        (
            SkillHierarchyLevel::ModelHorizon,
            Some(horizon_seconds),
            None,
            None,
            None,
            None,
        ),
        (SkillHierarchyLevel::Model, None, None, None, None, None),
    ];
    let mut fallback = None;
    for (level, horizon, regime, side, distance, phase) in candidates {
        if let Some(cell) = cells.iter().find(|cell| {
            cell.model_id == model_id
                && cell.hierarchy_level == level
                && cell.horizon_seconds == horizon
                && cell.regime.as_deref() == regime
                && cell.side.as_deref() == side
                && match (cell.normalized_distance, distance) {
                    (Some(value), Some(expected)) => {
                        (value - expected.parse::<f64>().unwrap_or(f64::NAN)).abs() < 1e-9
                    }
                    (None, None) => true,
                    _ => false,
                }
                && cell.session_phase.as_deref() == phase
        }) {
            fallback = Some(cell);
            if cell.status != SkillCellStatus::Insufficient {
                return Some(cell);
            }
        }
    }
    fallback
}

/// Rejects a matrix that could be mistaken for promotion authority or a same-day artifact.
///
/// # Errors
/// Returns [`TastyCastError::InvalidV4Contract`] when identity, authority, or cutoff is invalid.
pub fn validate_skill_matrix_artifact(
    artifact: &SkillMatrixArtifact,
    decision_date: NaiveDate,
) -> Result<(), TastyCastError> {
    let cutoff = NaiveDate::parse_from_str(&artifact.training_cutoff_date, "%Y-%m-%d")
        .map_err(|_| TastyCastError::InvalidV4Contract)?;
    if artifact.schema_version != 1
        || artifact.version != SKILL_MATRIX_VERSION
        || artifact.status != "RESEARCH_ONLY"
        || artifact.authority != SKILL_MATRIX_AUTHORITY
        || cutoff >= decision_date
    {
        return Err(TastyCastError::InvalidV4Contract);
    }
    Ok(())
}

fn incumbent_ids() -> BTreeSet<&'static str> {
    frozen_v3_controls()
        .into_iter()
        .map(|control| control.model_id)
        .collect()
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct CellKey {
    model_id: String,
    level: SkillHierarchyLevel,
    horizon_seconds: Option<u32>,
    regime: String,
    side: String,
    distance_label: String,
    session_phase: String,
}

impl CellKey {
    fn slice(&self) -> SliceKey {
        SliceKey {
            level: self.level,
            horizon_seconds: self.horizon_seconds,
            regime: self.regime.clone(),
            side: self.side.clone(),
            distance_label: self.distance_label.clone(),
            session_phase: self.session_phase.clone(),
        }
    }
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct SliceKey {
    level: SkillHierarchyLevel,
    horizon_seconds: Option<u32>,
    regime: String,
    side: String,
    distance_label: String,
    session_phase: String,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct EventKey {
    forecast_id: String,
    horizon_seconds: u32,
    side: String,
    distance_label: String,
}

impl EventKey {
    fn from(observation: &SkillObservation) -> Self {
        Self {
            forecast_id: observation.forecast_id.clone(),
            horizon_seconds: observation.horizon_seconds,
            side: observation.side.clone(),
            distance_label: format!("{:.1}", observation.normalized_distance),
        }
    }
}

#[derive(Clone, Debug, Default)]
struct DayStats {
    brier_sum: f64,
    log_loss_sum: f64,
    probability_sum: f64,
    outcome_sum: f64,
    count: u64,
    touch_error_sum: f64,
    touch_count: u64,
}

impl DayStats {
    fn add(&mut self, observation: &SkillObservation) {
        let probability = observation.probability.clamp(1e-15, 1.0 - 1e-15);
        self.brier_sum += (observation.probability - observation.outcome).powi(2);
        self.log_loss_sum += -(observation.outcome * probability.ln()
            + (1.0 - observation.outcome) * (1.0 - probability).ln());
        self.probability_sum += observation.probability;
        self.outcome_sum += observation.outcome;
        self.count = self.count.saturating_add(1);
        if let Some((actual, predicted)) = observation
            .realized_touch_time_seconds
            .zip(observation.predicted_touch_time_seconds)
        {
            self.touch_error_sum += (actual - predicted).abs();
            self.touch_count = self.touch_count.saturating_add(1);
        }
    }
}

#[derive(Clone, Debug, Default)]
struct SliceAggregate {
    sample_count: u64,
    unique_days: u64,
    mean_brier: f64,
    mean_log_loss: f64,
    calibration_error: f64,
    touch_time_mae_seconds: Option<f64>,
}

impl SliceAggregate {
    fn from_days(days: &BTreeMap<String, DayStats>) -> Self {
        let mut aggregate = DayStats::default();
        for day in days.values() {
            aggregate.brier_sum += day.brier_sum;
            aggregate.log_loss_sum += day.log_loss_sum;
            aggregate.probability_sum += day.probability_sum;
            aggregate.outcome_sum += day.outcome_sum;
            aggregate.count = aggregate.count.saturating_add(day.count);
            aggregate.touch_error_sum += day.touch_error_sum;
            aggregate.touch_count = aggregate.touch_count.saturating_add(day.touch_count);
        }
        let samples = aggregate.count.max(1) as f64;
        Self {
            sample_count: aggregate.count,
            unique_days: u64::try_from(days.len()).unwrap_or(u64::MAX),
            mean_brier: aggregate.brier_sum / samples,
            mean_log_loss: aggregate.log_loss_sum / samples,
            calibration_error: (aggregate.probability_sum / samples
                - aggregate.outcome_sum / samples)
                .abs(),
            touch_time_mae_seconds: (aggregate.touch_count > 0)
                .then(|| aggregate.touch_error_sum / aggregate.touch_count as f64),
        }
    }
}

#[derive(Clone, Debug, Default)]
struct PairStats {
    count: u64,
    sum_left: f64,
    sum_right: f64,
    sum_left_sq: f64,
    sum_right_sq: f64,
    sum_product: f64,
    days: BTreeSet<String>,
}

impl PairStats {
    fn add(&mut self, left: f64, right: f64, date: &str) {
        self.count = self.count.saturating_add(1);
        self.sum_left += left;
        self.sum_right += right;
        self.sum_left_sq += left * left;
        self.sum_right_sq += right * right;
        self.sum_product += left * right;
        self.days.insert(date.to_owned());
    }

    fn pearson(&self) -> f64 {
        let count = self.count as f64;
        if count < 2.0 {
            return 0.0;
        }
        let numerator = count * self.sum_product - self.sum_left * self.sum_right;
        let denominator = ((count * self.sum_left_sq - self.sum_left.powi(2))
            * (count * self.sum_right_sq - self.sum_right.powi(2)))
        .sqrt();
        if denominator <= f64::EPSILON {
            0.0
        } else {
            (numerator / denominator).clamp(-1.0, 1.0)
        }
    }
}

fn hierarchy_keys(observation: &SkillObservation) -> [CellKey; 5] {
    let distance_label = format!("{:.1}", observation.normalized_distance);
    [
        CellKey {
            model_id: observation.model_id.clone(),
            level: SkillHierarchyLevel::ModelHorizonRegimeSideDistanceSessionPhase,
            horizon_seconds: Some(observation.horizon_seconds),
            regime: observation.regime.clone(),
            side: observation.side.clone(),
            distance_label: distance_label.clone(),
            session_phase: observation.session_phase.clone(),
        },
        CellKey {
            model_id: observation.model_id.clone(),
            level: SkillHierarchyLevel::ModelHorizonRegimeSideDistance,
            horizon_seconds: Some(observation.horizon_seconds),
            regime: observation.regime.clone(),
            side: observation.side.clone(),
            distance_label: distance_label.clone(),
            session_phase: String::new(),
        },
        CellKey {
            model_id: observation.model_id.clone(),
            level: SkillHierarchyLevel::ModelHorizonSideDistance,
            horizon_seconds: Some(observation.horizon_seconds),
            regime: String::new(),
            side: observation.side.clone(),
            distance_label: distance_label.clone(),
            session_phase: String::new(),
        },
        CellKey {
            model_id: observation.model_id.clone(),
            level: SkillHierarchyLevel::ModelHorizon,
            horizon_seconds: Some(observation.horizon_seconds),
            regime: String::new(),
            side: String::new(),
            distance_label: String::new(),
            session_phase: String::new(),
        },
        CellKey {
            model_id: observation.model_id.clone(),
            level: SkillHierarchyLevel::Model,
            horizon_seconds: None,
            regime: String::new(),
            side: String::new(),
            distance_label: String::new(),
            session_phase: String::new(),
        },
    ]
}

fn best_incumbent(
    slice: &BTreeMap<String, (SliceAggregate, BTreeMap<String, DayStats>)>,
) -> Option<(String, f64, BTreeMap<String, DayStats>)> {
    let incumbents = incumbent_ids();
    slice
        .iter()
        .filter(|(model_id, _)| incumbents.contains(model_id.as_str()))
        .min_by(|left, right| left.1.0.mean_brier.total_cmp(&right.1.0.mean_brier))
        .map(|(model_id, (aggregate, days))| (model_id.clone(), aggregate.mean_brier, days.clone()))
}

fn day_block_delta_ci(
    model_days: &BTreeMap<String, DayStats>,
    best_days: &BTreeMap<String, DayStats>,
) -> (Option<f64>, Option<f64>) {
    let mut blocks = Vec::new();
    for (date, model) in model_days {
        let Some(best) = best_days.get(date) else {
            continue;
        };
        let model_brier = model.brier_sum / model.count.max(1) as f64;
        let best_brier = best.brier_sum / best.count.max(1) as f64;
        blocks.push(model_brier - best_brier);
    }
    if blocks.len() < 2 {
        return (None, None);
    }
    let mut state = 0x6a09_e667_f3bc_c909_u64;
    let mut deltas = Vec::with_capacity(SKILL_MATRIX_BOOTSTRAP_REPLICATES);
    for _ in 0..SKILL_MATRIX_BOOTSTRAP_REPLICATES {
        let mut sum = 0.0;
        for _ in 0..blocks.len() {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            let index = usize::try_from(state >> 32).unwrap_or_default() % blocks.len();
            sum += blocks[index];
        }
        deltas.push(sum / blocks.len() as f64);
    }
    deltas.sort_by(f64::total_cmp);
    (quantile_f64(&deltas, 0.025), quantile_f64(&deltas, 0.975))
}

fn quantile_f64(values: &[f64], quantile: f64) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let index = ((values.len() - 1) as f64 * quantile)
        .round()
        .clamp(0.0, (values.len() - 1) as f64) as usize;
    values.get(index).copied()
}

fn none_if_empty(value: &str) -> Option<String> {
    (!value.is_empty()).then(|| value.to_owned())
}

/// Builds the published research artifact from scored cells.
#[must_use]
pub fn skill_matrix_artifact(
    cells: Vec<SkillMatrixCell>,
    training_cutoff_date: String,
    generated_at: DateTime<Utc>,
) -> SkillMatrixArtifact {
    let evidence_days = cells.iter().map(|cell| cell.unique_days).max().unwrap_or(0);
    SkillMatrixArtifact {
        schema_version: 1,
        version: SKILL_MATRIX_VERSION.to_owned(),
        status: "RESEARCH_ONLY".to_owned(),
        authority: SKILL_MATRIX_AUTHORITY.to_owned(),
        generated_at,
        training_cutoff_date,
        evidence_days,
        bootstrap_replicates: u64::try_from(SKILL_MATRIX_BOOTSTRAP_REPLICATES).unwrap_or(0),
        cells,
    }
}

/// Builds the published residual-correlation artifact.
#[must_use]
pub fn residual_correlation_artifact(
    pairs: Vec<ResidualCorrelationPair>,
    training_cutoff_date: String,
    generated_at: DateTime<Utc>,
) -> ResidualCorrelationArtifact {
    ResidualCorrelationArtifact {
        schema_version: 1,
        version: RESIDUAL_CORRELATION_VERSION.to_owned(),
        status: "RESEARCH_ONLY".to_owned(),
        authority: RESIDUAL_CORRELATION_AUTHORITY.to_owned(),
        generated_at,
        training_cutoff_date,
        pairs,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn observation(
        model_id: &str,
        date: &str,
        probability: f64,
        outcome: f64,
        forecast: &str,
    ) -> SkillObservation {
        SkillObservation {
            forecast_id: forecast.to_owned(),
            model_id: model_id.to_owned(),
            trading_date: date.to_owned(),
            horizon_seconds: 300,
            regime: "TREND_UP".to_owned(),
            side: "UPSIDE".to_owned(),
            normalized_distance: 1.0,
            session_phase: "OPEN_0_15".to_owned(),
            probability,
            outcome,
            predicted_touch_time_seconds: Some(120.0),
            realized_touch_time_seconds: Some(100.0),
        }
    }

    #[test]
    fn better_challenger_has_positive_skill_against_the_best_incumbent() {
        let mut observations = Vec::new();
        for day in 1..=12 {
            let date = format!("2026-09-{day:02}");
            observations.push(observation("A0", &date, 0.80, 0.0, &format!("f-{day}-a")));
            observations.push(observation("A0", &date, 0.80, 1.0, &format!("f-{day}-b")));
            observations.push(observation("A1", &date, 0.10, 0.0, &format!("f-{day}-a")));
            observations.push(observation("A1", &date, 0.90, 1.0, &format!("f-{day}-b")));
        }
        let cells = build_skill_matrix(&observations);
        let a0 = cells
            .iter()
            .find(|cell| {
                cell.model_id == "A0" && cell.hierarchy_level == SkillHierarchyLevel::Model
            })
            .unwrap();
        let a1 = cells
            .iter()
            .find(|cell| {
                cell.model_id == "A1" && cell.hierarchy_level == SkillHierarchyLevel::Model
            })
            .unwrap();
        assert_eq!(a1.status, SkillCellStatus::Reviewable);
        assert_eq!(a1.best_incumbent_model_id, "A1");
        assert_eq!(a1.brier_skill_vs_best_incumbent, Some(0.0));
        assert!(a0.mean_brier > a1.mean_brier);
        assert!(a0.brier_skill_vs_best_incumbent.unwrap() < 0.0);
    }

    #[test]
    fn insufficient_fine_cells_fall_back_to_reviewable_model_level() {
        let mut observations = vec![observation("A0", "2026-09-18", 0.4, 0.0, "fine")];
        for day in 1..=12 {
            observations.push(observation(
                "A0",
                &format!("2026-09-{day:02}"),
                0.4,
                0.0,
                &format!("coarse-{day}"),
            ));
        }
        observations[0].session_phase = "POWER_HOUR".to_owned();
        let cells = build_skill_matrix(&observations);
        let resolved =
            resolve_skill_cell(&cells, "A0", 300, "TREND_UP", "UPSIDE", 1.0, "POWER_HOUR").unwrap();
        assert_eq!(
            resolved.hierarchy_level,
            SkillHierarchyLevel::ModelHorizonRegimeSideDistance
        );
        assert_eq!(resolved.status, SkillCellStatus::Reviewable);
    }

    #[test]
    fn identical_residuals_are_perfectly_correlated() {
        let observations = vec![
            observation("A0", "2026-09-17", 0.7, 1.0, "one"),
            observation("A1", "2026-09-17", 0.7, 1.0, "one"),
            observation("A0", "2026-09-18", 0.2, 0.0, "two"),
            observation("A1", "2026-09-18", 0.2, 0.0, "two"),
        ];
        let pairs = build_residual_correlation(&observations);
        assert_eq!(pairs.len(), 1);
        assert!((pairs[0].residual_correlation - 1.0).abs() < 1e-9);
        assert_eq!(pairs[0].model_id_left, "A0");
        assert_eq!(pairs[0].model_id_right, "A1");
    }

    #[test]
    fn skill_matrix_artifact_is_research_only_and_prior_day() {
        let generated = Utc.with_ymd_and_hms(2026, 9, 20, 21, 0, 0).unwrap();
        let artifact = skill_matrix_artifact(Vec::new(), "2026-09-19".to_owned(), generated);
        assert_eq!(artifact.authority, SKILL_MATRIX_AUTHORITY);
        assert!(
            validate_skill_matrix_artifact(
                &artifact,
                NaiveDate::from_ymd_opt(2026, 9, 20).unwrap()
            )
            .is_ok()
        );
        assert!(
            validate_skill_matrix_artifact(
                &artifact,
                NaiveDate::from_ymd_opt(2026, 9, 19).unwrap()
            )
            .is_err()
        );
    }
}
