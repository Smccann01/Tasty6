//! V4 campaign manifests and anytime-valid promotion evaluation.
//!
//! The compiler may record evidence. It cannot assign `SOFT_AUTHORITY` or `HARD_AUTHORITY`, and it
//! never writes a forecast-compatibility activation. `HARD_AUTHORITY` is forecasting/pruning only.

#![allow(clippy::cast_precision_loss)]

use crate::TastyCastError;
use crate::v4::frozen_v3_controls;
use crate::v4_skill::{
    ResidualCorrelationPair, SkillHierarchyLevel, SkillMatrixCell, SkillObservation,
};
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use tasty6_core::canonical_json;

pub const V4_CAMPAIGN_SCHEMA_VERSION: u16 = 1;
pub const V4_CAMPAIGN_STATE_VERSION: &str = "TASTYCAST_V4_CAMPAIGN_STATE_V1";
pub const V4_CAMPAIGN_STATE_AUTHORITY: &str = "NO_PROMOTION_AUTHORITY";
pub const V4_CAMPAIGN_BETTING_LAMBDA: f64 = 1.0;
const HIGHEST_COMPILER_LIFECYCLE: CampaignLifecycle = CampaignLifecycle::Reviewable;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CampaignDefinitionStatus {
    ExampleNotStarted,
    Experimental,
    Frozen,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CampaignLifecycle {
    Experimental,
    Shadow,
    EvidenceAccumulating,
    Reviewable,
    CalibratedChallenger,
    RouterEligible,
    SoftAuthority,
    HardAuthority,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PrimaryMetric {
    BrierSkillVsBestIncumbent,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SecondaryMetric {
    TouchTimeMae,
    CalibrationError,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum GateStatus {
    Pass,
    Fail,
    NotEvaluated,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct V4CampaignManifest {
    pub schema_version: u16,
    pub campaign_id: String,
    pub status: CampaignDefinitionStatus,
    pub challenger_model_id: String,
    pub challenger_model_version: String,
    pub feature_version: String,
    pub training_cutoff: String,
    pub control_model_ids: Vec<String>,
    pub primary_metric: PrimaryMetric,
    pub minimum_effect_size: f64,
    pub alpha: f64,
    pub secondary_metrics: Vec<SecondaryMetric>,
    pub maximum_false_touch_prune_rate: f64,
    pub maximum_realized_false_economic_prune_rate: f64,
    pub touch_time_noninferiority: f64,
    pub catastrophic_slice_skill_floor: f64,
    pub eligible_populations: Vec<String>,
    pub segments: Vec<String>,
    pub review_checkpoints: Vec<u64>,
    pub minimum_unique_days: u64,
    pub minimum_samples: u64,
    pub latency_ceiling_ms: u64,
    pub rss_ceiling_bytes: u64,
    pub maximum_residual_correlation: f64,
    pub promotion_criteria: String,
    pub code_identity_policy: String,
    pub configuration_identity_policy: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct V4CampaignIdentity {
    pub manifest: V4CampaignManifest,
    pub sha256: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CampaignSafetySnapshot {
    pub false_touch_prune_rate: Option<f64>,
    pub realized_false_economic_prune_rate: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CampaignComplexitySnapshot {
    pub latency_ms: Option<f64>,
    pub rss_bytes: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CampaignGate {
    pub name: String,
    pub status: GateStatus,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SequentialEvidence {
    pub unique_days: u64,
    pub samples: u64,
    pub mean_brier_delta: Option<f64>,
    pub brier_skill_vs_best: Option<f64>,
    pub e_value: f64,
    pub anytime_valid_reject_null: bool,
    pub confidence_sequence_lower: Option<f64>,
    pub confidence_sequence_upper: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CampaignEvaluation {
    pub campaign_id: String,
    pub manifest_sha256: String,
    pub earned_lifecycle: CampaignLifecycle,
    pub assigned_lifecycle: CampaignLifecycle,
    pub sequential: SequentialEvidence,
    pub gates: Vec<CampaignGate>,
    pub blocking_reasons: Vec<String>,
    pub live_trading_authority: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct V4CampaignState {
    pub schema_version: u16,
    pub version: String,
    pub status: String,
    pub authority: String,
    pub generated_at: DateTime<Utc>,
    pub campaign_id: String,
    pub manifest_sha256: String,
    pub assigned_lifecycle: CampaignLifecycle,
    pub earned_lifecycle: CampaignLifecycle,
    pub live_trading_authority: String,
    pub evaluation: CampaignEvaluation,
}

/// Parses and freezes a V4 campaign manifest.
///
/// # Errors
/// Returns [`TastyCastError::InvalidV4Contract`] when the manifest is incomplete or not A0–A5 complete.
pub fn parse_v4_campaign_manifest(bytes: &[u8]) -> Result<V4CampaignIdentity, TastyCastError> {
    let mut manifest: V4CampaignManifest =
        serde_json::from_slice(bytes).map_err(|_| TastyCastError::InvalidV4Contract)?;
    validate_v4_campaign_manifest(&mut manifest)?;
    let sha256 = hex::encode(Sha256::digest(canonical_json(&manifest)?));
    Ok(V4CampaignIdentity { manifest, sha256 })
}

/// Evaluates a challenger against frozen controls. Assigned lifecycle never exceeds `REVIEWABLE`.
#[must_use]
pub fn evaluate_v4_campaign(
    identity: &V4CampaignIdentity,
    observations: &[SkillObservation],
    cells: &[SkillMatrixCell],
    residuals: &[ResidualCorrelationPair],
    safety: &CampaignSafetySnapshot,
    complexity: &CampaignComplexitySnapshot,
) -> CampaignEvaluation {
    let manifest = &identity.manifest;
    let sequential = sequential_evidence(manifest, observations);
    let mut gates = Vec::new();
    push_gate(&mut gates, "LINEAGE", lineage_gate(manifest));
    push_gate(
        &mut gates,
        "SAMPLE_SIZE",
        sample_gate(manifest, &sequential),
    );
    push_gate(
        &mut gates,
        "PRIMARY_SKILL",
        primary_skill_gate(manifest, &sequential),
    );
    push_gate(&mut gates, "CALIBRATION", calibration_gate(manifest, cells));
    push_gate(&mut gates, "TOUCH_TIMING", touch_time_gate(manifest, cells));
    push_gate(
        &mut gates,
        "CATASTROPHIC_SLICE",
        catastrophic_slice_gate(manifest, cells),
    );
    push_gate(
        &mut gates,
        "RESIDUAL_DIVERSITY",
        residual_gate(manifest, residuals),
    );
    push_gate(&mut gates, "SAFETY", safety_gate(manifest, safety));
    push_gate(
        &mut gates,
        "COMPLEXITY",
        complexity_gate(manifest, complexity),
    );
    let earned = earned_lifecycle(&gates, sequential.unique_days);
    let assigned = earned.min(HIGHEST_COMPILER_LIFECYCLE);
    let mut blocking_reasons = gates
        .iter()
        .filter(|gate| gate.status == GateStatus::Fail)
        .map(|gate| format!("{}: {}", gate.name, gate.reason))
        .collect::<Vec<_>>();
    blocking_reasons.push("COMPILER_CANNOT_SELF_PROMOTE".to_owned());
    CampaignEvaluation {
        campaign_id: manifest.campaign_id.clone(),
        manifest_sha256: identity.sha256.clone(),
        earned_lifecycle: earned,
        assigned_lifecycle: assigned,
        sequential,
        gates,
        blocking_reasons,
        live_trading_authority: "NONE".to_owned(),
    }
}

/// Builds the research-only campaign state snapshot. Refuses example manifests.
///
/// # Errors
/// Returns [`TastyCastError::InvalidV4Contract`] when the manifest is not a live campaign.
pub fn campaign_state_from_evaluation(
    identity: &V4CampaignIdentity,
    evaluation: CampaignEvaluation,
    generated_at: DateTime<Utc>,
) -> Result<V4CampaignState, TastyCastError> {
    if identity.manifest.status == CampaignDefinitionStatus::ExampleNotStarted {
        return Err(TastyCastError::InvalidV4Contract);
    }
    Ok(V4CampaignState {
        schema_version: V4_CAMPAIGN_SCHEMA_VERSION,
        version: V4_CAMPAIGN_STATE_VERSION.to_owned(),
        status: "EVIDENCE_ONLY".to_owned(),
        authority: V4_CAMPAIGN_STATE_AUTHORITY.to_owned(),
        generated_at,
        campaign_id: identity.manifest.campaign_id.clone(),
        manifest_sha256: identity.sha256.clone(),
        assigned_lifecycle: evaluation.assigned_lifecycle,
        earned_lifecycle: evaluation.earned_lifecycle,
        live_trading_authority: "NONE".to_owned(),
        evaluation,
    })
}

fn validate_v4_campaign_manifest(manifest: &mut V4CampaignManifest) -> Result<(), TastyCastError> {
    let cutoff = NaiveDate::parse_from_str(&manifest.training_cutoff, "%Y-%m-%d")
        .map_err(|_| TastyCastError::InvalidV4Contract)?;
    let required = frozen_v3_controls()
        .into_iter()
        .map(|control| control.model_id.to_owned())
        .collect::<BTreeSet<_>>();
    let controls = manifest
        .control_model_ids
        .iter()
        .cloned()
        .collect::<BTreeSet<_>>();
    if manifest.schema_version != V4_CAMPAIGN_SCHEMA_VERSION
        || manifest.campaign_id.trim().is_empty()
        || manifest.challenger_model_id.trim().is_empty()
        || manifest.challenger_model_version.trim().is_empty()
        || manifest.feature_version.trim().is_empty()
        || !required.is_subset(&controls)
        || manifest.minimum_effect_size <= 0.0
        || !(0.0..1.0).contains(&manifest.alpha)
        || manifest.touch_time_noninferiority < 1.0
        || manifest.catastrophic_slice_skill_floor >= 0.0
        || manifest.minimum_unique_days == 0
        || manifest.minimum_samples == 0
        || manifest.maximum_residual_correlation <= 0.0
        || manifest.maximum_residual_correlation > 1.0
        || manifest.promotion_criteria != "CONJUNCTIVE_ANYTIME_VALID"
        || manifest.configuration_identity_policy != "CAMPAIGN_MANIFEST_SHA256"
        || cutoff > NaiveDate::from_ymd_opt(2099, 12, 31).unwrap_or(cutoff)
    {
        return Err(TastyCastError::InvalidV4Contract);
    }
    manifest.control_model_ids = required.into_iter().collect();
    manifest.control_model_ids.sort();
    manifest.segments.sort();
    manifest.review_checkpoints.sort_unstable();
    Ok(())
}

fn sequential_evidence(
    manifest: &V4CampaignManifest,
    observations: &[SkillObservation],
) -> SequentialEvidence {
    let mut by_day = BTreeMap::<String, BTreeMap<String, (f64, u64)>>::new();
    for observation in observations {
        if observation.model_id != manifest.challenger_model_id
            && !manifest.control_model_ids.contains(&observation.model_id)
        {
            continue;
        }
        let stats = by_day
            .entry(observation.trading_date.clone())
            .or_default()
            .entry(observation.model_id.clone())
            .or_insert((0.0, 0));
        stats.0 += (observation.probability - observation.outcome).powi(2);
        stats.1 = stats.1.saturating_add(1);
    }
    let mut deltas = Vec::new();
    let mut samples = 0_u64;
    for models in by_day.values() {
        let Some((challenger_sum, challenger_count)) = models.get(&manifest.challenger_model_id)
        else {
            continue;
        };
        let Some((_, best_brier)) = models
            .iter()
            .filter(|(model_id, _)| {
                **model_id != manifest.challenger_model_id
                    && manifest.control_model_ids.contains(model_id)
            })
            .map(|(model_id, (sum, count))| (model_id, *sum / (*count).max(1) as f64))
            .min_by(|left, right| left.1.total_cmp(&right.1))
        else {
            continue;
        };
        let challenger_brier = *challenger_sum / (*challenger_count).max(1) as f64;
        deltas.push(challenger_brier - best_brier);
        samples = samples.saturating_add(*challenger_count);
    }
    let unique_days = u64::try_from(deltas.len()).unwrap_or(u64::MAX);
    let mean_brier_delta =
        (!deltas.is_empty()).then(|| deltas.iter().sum::<f64>() / deltas.len() as f64);
    let brier_skill_vs_best = challenger_skill_from_means(manifest, &by_day);
    let e_value = brier_delta_e_value(&deltas);
    let radius = stitched_hoeffding_radius(unique_days, manifest.alpha);
    let (cs_lower, cs_upper) = mean_brier_delta.map_or((None, None), |mean| {
        (Some(mean - radius), Some(mean + radius))
    });
    SequentialEvidence {
        unique_days,
        samples,
        mean_brier_delta,
        brier_skill_vs_best,
        e_value,
        anytime_valid_reject_null: e_value >= (1.0 / manifest.alpha),
        confidence_sequence_lower: cs_lower,
        confidence_sequence_upper: cs_upper,
    }
}

fn challenger_skill_from_means(
    manifest: &V4CampaignManifest,
    by_day: &BTreeMap<String, BTreeMap<String, (f64, u64)>>,
) -> Option<f64> {
    let mut challenger_sum = 0.0;
    let mut best_sum = 0.0;
    let mut days = 0.0;
    for models in by_day.values() {
        let Some((challenger_loss, challenger_count)) = models.get(&manifest.challenger_model_id)
        else {
            continue;
        };
        let Some(best) = models
            .iter()
            .filter(|(model_id, _)| {
                **model_id != manifest.challenger_model_id
                    && manifest.control_model_ids.contains(model_id)
            })
            .map(|(_, (sum, count))| *sum / (*count).max(1) as f64)
            .min_by(f64::total_cmp)
        else {
            continue;
        };
        challenger_sum += *challenger_loss / (*challenger_count).max(1) as f64;
        best_sum += best;
        days += 1.0;
    }
    if days <= 0.0 || best_sum <= f64::EPSILON {
        return None;
    }
    Some(1.0 - (challenger_sum / days) / (best_sum / days))
}

/// Betting e-process against H0: the challenger Brier score is no better than the best incumbent.
#[must_use]
pub fn brier_delta_e_value(day_deltas: &[f64]) -> f64 {
    let mut wealth = 1.0;
    for delta in day_deltas {
        let bounded = delta.clamp(-1.0, 1.0);
        let probability_challenger_better = ((1.0 - bounded) / 2.0).clamp(0.0, 1.0);
        let factor =
            (1.0 + V4_CAMPAIGN_BETTING_LAMBDA * (probability_challenger_better - 0.5)).max(1e-12);
        wealth = (wealth * factor).min(1e18);
    }
    wealth
}

#[must_use]
pub fn stitched_hoeffding_radius(days: u64, alpha: f64) -> f64 {
    if days == 0 || !(0.0..1.0).contains(&alpha) {
        return 2.0;
    }
    let count = days as f64;
    let alpha_t = (alpha / (count * (count + 1.0))).max(1e-18);
    ((2.0 * (2.0 / alpha_t).ln()) / count).sqrt().min(2.0)
}

fn lineage_gate(manifest: &V4CampaignManifest) -> (GateStatus, String) {
    if matches!(
        manifest.status,
        CampaignDefinitionStatus::Experimental | CampaignDefinitionStatus::Frozen
    ) {
        (
            GateStatus::Pass,
            "live campaign identity is frozen".to_owned(),
        )
    } else {
        (
            GateStatus::Fail,
            "example manifests cannot enter a live campaign".to_owned(),
        )
    }
}

fn sample_gate(
    manifest: &V4CampaignManifest,
    sequential: &SequentialEvidence,
) -> (GateStatus, String) {
    if sequential.unique_days >= manifest.minimum_unique_days
        && sequential.samples >= manifest.minimum_samples
    {
        (
            GateStatus::Pass,
            format!(
                "{} days / {} samples",
                sequential.unique_days, sequential.samples
            ),
        )
    } else {
        (
            GateStatus::Fail,
            format!(
                "need {} days and {} samples, have {} / {}",
                manifest.minimum_unique_days,
                manifest.minimum_samples,
                sequential.unique_days,
                sequential.samples
            ),
        )
    }
}

fn primary_skill_gate(
    manifest: &V4CampaignManifest,
    sequential: &SequentialEvidence,
) -> (GateStatus, String) {
    let skill = sequential.brier_skill_vs_best.unwrap_or(f64::NEG_INFINITY);
    let cs_excludes_zero_from_above = sequential
        .confidence_sequence_upper
        .is_some_and(|upper| upper < 0.0);
    if skill >= manifest.minimum_effect_size
        && sequential.anytime_valid_reject_null
        && cs_excludes_zero_from_above
    {
        (
            GateStatus::Pass,
            format!("bss={skill:.4} e={}", sequential.e_value),
        )
    } else {
        (
            GateStatus::Fail,
            format!(
                "bss={:?} e={} cs_upper={:?}",
                sequential.brier_skill_vs_best,
                sequential.e_value,
                sequential.confidence_sequence_upper
            ),
        )
    }
}

fn calibration_gate(
    manifest: &V4CampaignManifest,
    cells: &[SkillMatrixCell],
) -> (GateStatus, String) {
    if !manifest
        .secondary_metrics
        .contains(&SecondaryMetric::CalibrationError)
    {
        return (
            GateStatus::NotEvaluated,
            "calibration not required".to_owned(),
        );
    }
    let Some(challenger) = model_level_cell(cells, &manifest.challenger_model_id) else {
        return (
            GateStatus::Fail,
            "challenger has no model-level cell".to_owned(),
        );
    };
    let Some(best_other) = best_other_cell(manifest, cells) else {
        return (GateStatus::Fail, "no other incumbent cell".to_owned());
    };
    if challenger.calibration_error
        <= best_other.calibration_error * manifest.touch_time_noninferiority
    {
        (
            GateStatus::Pass,
            format!(
                "challenger={} incumbent={}",
                challenger.calibration_error, best_other.calibration_error
            ),
        )
    } else {
        (
            GateStatus::Fail,
            "challenger calibration error exceeds non-inferiority".to_owned(),
        )
    }
}

fn touch_time_gate(
    manifest: &V4CampaignManifest,
    cells: &[SkillMatrixCell],
) -> (GateStatus, String) {
    if !manifest
        .secondary_metrics
        .contains(&SecondaryMetric::TouchTimeMae)
    {
        return (
            GateStatus::NotEvaluated,
            "touch timing not required".to_owned(),
        );
    }
    let Some(challenger) = model_level_cell(cells, &manifest.challenger_model_id)
        .and_then(|cell| cell.touch_time_mae_seconds)
    else {
        return (
            GateStatus::NotEvaluated,
            "challenger touch MAE unavailable".to_owned(),
        );
    };
    let Some(incumbent) =
        best_other_cell(manifest, cells).and_then(|cell| cell.touch_time_mae_seconds)
    else {
        return (
            GateStatus::NotEvaluated,
            "incumbent touch MAE unavailable".to_owned(),
        );
    };
    if challenger <= incumbent * manifest.touch_time_noninferiority {
        (GateStatus::Pass, format!("mae={challenger} vs {incumbent}"))
    } else {
        (GateStatus::Fail, "touch-time MAE is inferior".to_owned())
    }
}

fn catastrophic_slice_gate(
    manifest: &V4CampaignManifest,
    cells: &[SkillMatrixCell],
) -> (GateStatus, String) {
    let slices = cells.iter().filter(|cell| {
        cell.model_id == manifest.challenger_model_id
            && cell.hierarchy_level == SkillHierarchyLevel::ModelHorizonSideDistance
            && cell.unique_days >= 10
    });
    for slice in slices {
        let Some(best_other) = cells
            .iter()
            .filter(|candidate| {
                candidate.model_id != manifest.challenger_model_id
                    && manifest.control_model_ids.contains(&candidate.model_id)
                    && candidate.hierarchy_level == slice.hierarchy_level
                    && candidate.horizon_seconds == slice.horizon_seconds
                    && candidate.side == slice.side
                    && candidate.normalized_distance == slice.normalized_distance
                    && candidate.unique_days >= 10
            })
            .min_by(|left, right| left.mean_brier.total_cmp(&right.mean_brier))
        else {
            continue;
        };
        if best_other.mean_brier > f64::EPSILON {
            let skill = 1.0 - slice.mean_brier / best_other.mean_brier;
            if skill < manifest.catastrophic_slice_skill_floor {
                return (
                    GateStatus::Fail,
                    format!(
                        "slice {}/{:?} skill {skill:.3} below floor",
                        slice.horizon_seconds.unwrap_or(0),
                        slice.side
                    ),
                );
            }
        }
    }
    (
        GateStatus::Pass,
        "no catastrophic reviewable slice".to_owned(),
    )
}

fn residual_gate(
    manifest: &V4CampaignManifest,
    residuals: &[ResidualCorrelationPair],
) -> (GateStatus, String) {
    let Some(worst) = residuals
        .iter()
        .filter(|pair| {
            pair.model_id_left == manifest.challenger_model_id
                || pair.model_id_right == manifest.challenger_model_id
        })
        .max_by(|left, right| {
            left.residual_correlation
                .abs()
                .total_cmp(&right.residual_correlation.abs())
        })
    else {
        return (
            GateStatus::NotEvaluated,
            "no overlapping residual pairs".to_owned(),
        );
    };
    if worst.residual_correlation.abs() > manifest.maximum_residual_correlation {
        (
            GateStatus::Fail,
            format!(
                "residual correlation {} exceeds {}",
                worst.residual_correlation, manifest.maximum_residual_correlation
            ),
        )
    } else {
        (
            GateStatus::Pass,
            format!("max |rho|={}", worst.residual_correlation.abs()),
        )
    }
}

fn safety_gate(
    manifest: &V4CampaignManifest,
    safety: &CampaignSafetySnapshot,
) -> (GateStatus, String) {
    match (
        safety.false_touch_prune_rate,
        safety.realized_false_economic_prune_rate,
    ) {
        (Some(false_prune), Some(economic))
            if false_prune <= manifest.maximum_false_touch_prune_rate
                && economic <= manifest.maximum_realized_false_economic_prune_rate =>
        {
            (GateStatus::Pass, "safety rates inside ceilings".to_owned())
        }
        (Some(_), Some(_)) => (GateStatus::Fail, "safety rate exceeds ceiling".to_owned()),
        _ => (
            GateStatus::NotEvaluated,
            "false-prune evidence has not matured".to_owned(),
        ),
    }
}

fn complexity_gate(
    manifest: &V4CampaignManifest,
    complexity: &CampaignComplexitySnapshot,
) -> (GateStatus, String) {
    match (complexity.latency_ms, complexity.rss_bytes) {
        (Some(latency), Some(rss))
            if latency <= manifest.latency_ceiling_ms as f64
                && rss <= manifest.rss_ceiling_bytes =>
        {
            (
                GateStatus::Pass,
                "latency and RSS inside ceilings".to_owned(),
            )
        }
        (Some(_), Some(_)) => (GateStatus::Fail, "complexity exceeds ceiling".to_owned()),
        _ => (
            GateStatus::NotEvaluated,
            "latency/RSS have not been measured for this campaign".to_owned(),
        ),
    }
}

fn earned_lifecycle(gates: &[CampaignGate], unique_days: u64) -> CampaignLifecycle {
    let failed = |name: &str| {
        gates
            .iter()
            .any(|gate| gate.name == name && gate.status == GateStatus::Fail)
    };
    let passed = |name: &str| {
        gates
            .iter()
            .any(|gate| gate.name == name && gate.status == GateStatus::Pass)
    };
    if failed("LINEAGE") {
        return CampaignLifecycle::Experimental;
    }
    if unique_days == 0 {
        return CampaignLifecycle::Shadow;
    }
    if failed("CATASTROPHIC_SLICE") {
        return CampaignLifecycle::EvidenceAccumulating;
    }
    if !passed("SAMPLE_SIZE") {
        return CampaignLifecycle::EvidenceAccumulating;
    }
    if !passed("PRIMARY_SKILL") || !passed("CALIBRATION") || failed("TOUCH_TIMING") {
        return CampaignLifecycle::Reviewable;
    }
    if !passed("RESIDUAL_DIVERSITY") {
        return CampaignLifecycle::CalibratedChallenger;
    }
    if !passed("SAFETY") || !passed("COMPLEXITY") {
        return CampaignLifecycle::RouterEligible;
    }
    CampaignLifecycle::RouterEligible
}

fn push_gate(gates: &mut Vec<CampaignGate>, name: &str, result: (GateStatus, String)) {
    gates.push(CampaignGate {
        name: name.to_owned(),
        status: result.0,
        reason: result.1,
    });
}

fn model_level_cell<'a>(
    cells: &'a [SkillMatrixCell],
    model_id: &str,
) -> Option<&'a SkillMatrixCell> {
    cells.iter().find(|cell| {
        cell.model_id == model_id && cell.hierarchy_level == SkillHierarchyLevel::Model
    })
}

fn best_other_cell<'a>(
    manifest: &V4CampaignManifest,
    cells: &'a [SkillMatrixCell],
) -> Option<&'a SkillMatrixCell> {
    cells
        .iter()
        .filter(|cell| {
            cell.model_id != manifest.challenger_model_id
                && manifest.control_model_ids.contains(&cell.model_id)
                && cell.hierarchy_level == SkillHierarchyLevel::Model
        })
        .min_by(|left, right| left.mean_brier.total_cmp(&right.mean_brier))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::v4_skill::{SkillCellStatus, build_residual_correlation, build_skill_matrix};

    fn frozen_manifest() -> V4CampaignManifest {
        V4CampaignManifest {
            schema_version: 1,
            campaign_id: "TASTYCAST_V4_TEST_CAMPAIGN".to_owned(),
            status: CampaignDefinitionStatus::Frozen,
            challenger_model_id: "A1".to_owned(),
            challenger_model_version: "TASTYCAST_EMPIRICAL_DISCRETE_HAZARD_V1".to_owned(),
            feature_version: "TASTYCAST_CAUSAL_MARKET_STATE_V1".to_owned(),
            training_cutoff: "2026-09-01".to_owned(),
            control_model_ids: vec![
                "A0".to_owned(),
                "A1".to_owned(),
                "A2".to_owned(),
                "A3".to_owned(),
                "A4".to_owned(),
                "A5".to_owned(),
            ],
            primary_metric: PrimaryMetric::BrierSkillVsBestIncumbent,
            minimum_effect_size: 0.05,
            alpha: 0.05,
            secondary_metrics: vec![
                SecondaryMetric::TouchTimeMae,
                SecondaryMetric::CalibrationError,
            ],
            maximum_false_touch_prune_rate: 0.01,
            maximum_realized_false_economic_prune_rate: 0.005,
            touch_time_noninferiority: 1.05,
            catastrophic_slice_skill_floor: -0.20,
            eligible_populations: vec!["REGULAR_SESSION_BARRIERS".to_owned()],
            segments: vec![
                "horizon".to_owned(),
                "distance".to_owned(),
                "side".to_owned(),
            ],
            review_checkpoints: vec![10, 20, 40],
            minimum_unique_days: 10,
            minimum_samples: 20,
            latency_ceiling_ms: 100,
            rss_ceiling_bytes: 2 * 1024 * 1024 * 1024,
            maximum_residual_correlation: 0.95,
            promotion_criteria: "CONJUNCTIVE_ANYTIME_VALID".to_owned(),
            code_identity_policy: "RELEASE_BINARY_SHA256_RECORDED_PER_SESSION".to_owned(),
            configuration_identity_policy: "CAMPAIGN_MANIFEST_SHA256".to_owned(),
        }
    }

    fn observation(
        model_id: &str,
        date: &str,
        probability: f64,
        outcome: f64,
        id: &str,
    ) -> SkillObservation {
        SkillObservation {
            forecast_id: id.to_owned(),
            model_id: model_id.to_owned(),
            trading_date: date.to_owned(),
            horizon_seconds: 300,
            regime: "TREND_UP".to_owned(),
            side: "UPSIDE".to_owned(),
            normalized_distance: 1.0,
            session_phase: "OPEN_0_15".to_owned(),
            probability,
            outcome,
            predicted_touch_time_seconds: Some(100.0),
            realized_touch_time_seconds: Some(100.0),
        }
    }

    fn better_challenger_observations() -> Vec<SkillObservation> {
        let mut observations = Vec::new();
        for day in 1..=20 {
            let date = format!("2026-09-{day:02}");
            observations.push(observation("A0", &date, 0.80, 0.0, &format!("{date}-a")));
            observations.push(observation("A0", &date, 0.80, 1.0, &format!("{date}-b")));
            observations.push(observation("A1", &date, 0.05, 0.0, &format!("{date}-a")));
            observations.push(observation("A1", &date, 0.95, 1.0, &format!("{date}-b")));
        }
        observations
    }

    #[test]
    fn example_config_file_parses_and_is_not_a_live_campaign() {
        let identity = parse_v4_campaign_manifest(include_bytes!(
            "../../config/campaign-manifest-v4.example.json"
        ))
        .unwrap();
        assert_eq!(
            identity.manifest.campaign_id,
            "TASTYCAST_V4_CAMPAIGN_EXAMPLE"
        );
        assert_eq!(
            identity.manifest.status,
            CampaignDefinitionStatus::ExampleNotStarted
        );
        assert_eq!(identity.sha256.len(), 64);
    }

    #[test]
    fn example_manifest_cannot_become_campaign_state() {
        let mut manifest = frozen_manifest();
        manifest.status = CampaignDefinitionStatus::ExampleNotStarted;
        let bytes = serde_json::to_vec(&manifest).unwrap();
        let identity = parse_v4_campaign_manifest(&bytes).unwrap();
        let evaluation = evaluate_v4_campaign(
            &identity,
            &[],
            &[],
            &[],
            &CampaignSafetySnapshot {
                false_touch_prune_rate: None,
                realized_false_economic_prune_rate: None,
            },
            &CampaignComplexitySnapshot {
                latency_ms: None,
                rss_bytes: None,
            },
        );
        assert_eq!(
            evaluation.assigned_lifecycle,
            CampaignLifecycle::Experimental
        );
        assert!(campaign_state_from_evaluation(&identity, evaluation, Utc::now()).is_err());
    }

    #[test]
    fn missing_a0_a5_controls_are_rejected() {
        let mut manifest = frozen_manifest();
        manifest.control_model_ids = vec!["A0".to_owned(), "A1".to_owned()];
        let bytes = serde_json::to_vec(&manifest).unwrap();
        assert!(parse_v4_campaign_manifest(&bytes).is_err());
    }

    #[test]
    fn manifest_hash_changes_when_effect_size_changes() {
        let first =
            parse_v4_campaign_manifest(&serde_json::to_vec(&frozen_manifest()).unwrap()).unwrap();
        let mut changed = frozen_manifest();
        changed.minimum_effect_size = 0.10;
        let second = parse_v4_campaign_manifest(&serde_json::to_vec(&changed).unwrap()).unwrap();
        assert_ne!(first.sha256, second.sha256);
    }

    #[test]
    fn better_challenger_grows_an_anytime_valid_e_value() {
        let deltas = vec![-0.4; 20];
        let e_value = brier_delta_e_value(&deltas);
        assert!(e_value >= 20.0);
        assert!(brier_delta_e_value(&[0.0; 20]) < 1.01);
        let prefixes: Vec<f64> = (1..=20)
            .map(|count| brier_delta_e_value(&deltas[..count]))
            .collect();
        assert!(prefixes.windows(2).all(|pair| pair[1] >= pair[0]));
    }

    #[test]
    fn compiler_cannot_assign_soft_or_hard_authority() {
        let identity =
            parse_v4_campaign_manifest(&serde_json::to_vec(&frozen_manifest()).unwrap()).unwrap();
        let observations = better_challenger_observations();
        let cells = build_skill_matrix(&observations);
        let residuals = build_residual_correlation(&observations);
        let evaluation = evaluate_v4_campaign(
            &identity,
            &observations,
            &cells,
            &residuals,
            &CampaignSafetySnapshot {
                false_touch_prune_rate: Some(0.0),
                realized_false_economic_prune_rate: Some(0.0),
            },
            &CampaignComplexitySnapshot {
                latency_ms: Some(10.0),
                rss_bytes: Some(1024),
            },
        );
        assert!(evaluation.sequential.anytime_valid_reject_null);
        assert!(evaluation.earned_lifecycle >= CampaignLifecycle::Reviewable);
        assert!(evaluation.assigned_lifecycle <= CampaignLifecycle::Reviewable);
        assert!(!matches!(
            evaluation.assigned_lifecycle,
            CampaignLifecycle::SoftAuthority | CampaignLifecycle::HardAuthority
        ));
        assert_eq!(evaluation.live_trading_authority, "NONE");
        assert!(
            evaluation
                .blocking_reasons
                .contains(&"COMPILER_CANNOT_SELF_PROMOTE".to_owned())
        );
        let state = campaign_state_from_evaluation(&identity, evaluation, Utc::now()).unwrap();
        assert_eq!(state.authority, V4_CAMPAIGN_STATE_AUTHORITY);
    }

    #[test]
    fn duplicated_residuals_block_router_eligibility() {
        let identity =
            parse_v4_campaign_manifest(&serde_json::to_vec(&frozen_manifest()).unwrap()).unwrap();
        let mut observations = Vec::new();
        for day in 1..=12 {
            let date = format!("2026-09-{day:02}");
            observations.push(observation("A0", &date, 0.2, 0.0, &format!("{date}-a")));
            observations.push(observation("A1", &date, 0.2, 0.0, &format!("{date}-a")));
        }
        let residuals = build_residual_correlation(&observations);
        let evaluation = evaluate_v4_campaign(
            &identity,
            &observations,
            &build_skill_matrix(&observations),
            &residuals,
            &CampaignSafetySnapshot {
                false_touch_prune_rate: None,
                realized_false_economic_prune_rate: None,
            },
            &CampaignComplexitySnapshot {
                latency_ms: None,
                rss_bytes: None,
            },
        );
        assert!(
            evaluation
                .gates
                .iter()
                .any(|gate| gate.name == "RESIDUAL_DIVERSITY" && gate.status == GateStatus::Fail)
        );
        assert!(evaluation.earned_lifecycle < CampaignLifecycle::RouterEligible);
        let _ = SkillCellStatus::Reviewable;
    }
}
