//! Versioned options-strategy playbook imported from the strategy map workbook.
//!
//! Templates are research + construction identity. `simEligible` is the only path into SIM.
//! Undefined, stock-overlay, and arbitrage rows stay in the catalog and cannot arm.

use crate::SpreadKind;
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

const PLAYBOOK_JSON: &str = include_str!("../../config/strategy-playbook-v1.json");

/// Loaded once from `config/strategy-playbook-v1.json`.
pub static STRATEGY_PLAYBOOK: LazyLock<StrategyPlaybook> = LazyLock::new(|| {
    serde_json::from_str(PLAYBOOK_JSON).expect("strategy-playbook-v1.json must parse")
});

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StrategyPlaybook {
    pub version: String,
    pub source: String,
    pub authority: String,
    pub ground_rules: Vec<PlaybookGroundRule>,
    pub templates: Vec<StrategyTemplate>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaybookGroundRule {
    pub rule: String,
    pub guideline: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PlaybookHorizon {
    Intraday,
    Swing,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PlaybookRiskClass {
    Defined,
    Undefined,
    StockOverlay,
    Arbitrage,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PlaybookTrigger {
    FireUp,
    FireDown,
    FireRange,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StrategyTemplate {
    pub template_id: String,
    pub sheet_name: String,
    pub category: String,
    pub horizon: PlaybookHorizon,
    pub sim_eligible: bool,
    pub built: bool,
    pub risk_class: PlaybookRiskClass,
    pub bias: String,
    #[serde(default)]
    pub engine_kinds: Vec<String>,
    pub trigger: Option<PlaybookTrigger>,
    pub legs: String,
    pub max_risk: String,
    pub use_when: String,
    pub entry: String,
    pub exit: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry_spec: Option<TemplateEntrySpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_spec: Option<TemplateExitSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TemplateEntrySpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iv_rank_min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iv_rank_max: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub short_delta: Option<Vec<f64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credit_over_width: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dte: Option<Vec<u32>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dte_near: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dte_far: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TemplateExitSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profit_target_of_max: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_multiple_of_credit: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package_stop_ror: Option<f64>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MatchTrigger {
    FireUp,
    FireDown,
    FireRange,
    Hold,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MatchIvRegime {
    High,
    Mid,
    Low,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MatchArchetype {
    StrongBullish,
    ModerateBullish,
    Neutral,
    ModerateBearish,
    StrongBearish,
    Uncertain,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MatchRun {
    Up,
    Down,
    None,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MarketMatchSnapshot {
    pub trigger: MatchTrigger,
    pub archetype: MatchArchetype,
    pub probability_up: f64,
    pub iv_regime: MatchIvRegime,
    pub dte_days: u32,
    pub put_oi_below: u64,
    pub call_oi_above: u64,
    pub run: MatchRun,
    pub two_expiries: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TemplateMatch {
    pub template_id: String,
    pub engine_kinds: Vec<SpreadKind>,
    pub score: f64,
    pub reasons: Vec<String>,
}

impl TemplateMatch {
    #[must_use]
    pub fn kinds(&self) -> &[SpreadKind] {
        &self.engine_kinds
    }
}

impl StrategyPlaybook {
    #[must_use]
    pub fn template(&self, template_id: &str) -> Option<&StrategyTemplate> {
        self.templates
            .iter()
            .find(|template| template.template_id == template_id)
    }

    /// Prefers an intraday, single-kind SIM-eligible built template for `kind`.
    #[must_use]
    pub fn template_for_kind(&self, kind: SpreadKind) -> Option<&StrategyTemplate> {
        let label = kind.as_label();
        let mut matches = self
            .templates
            .iter()
            .filter(|template| {
                template.sim_eligible
                    && template.built
                    && template
                        .engine_kinds
                        .iter()
                        .any(|engine_kind| engine_kind == label)
            })
            .collect::<Vec<_>>();
        matches.sort_by_key(|template| {
            (
                template.horizon != PlaybookHorizon::Intraday,
                template.engine_kinds.len() != 1,
                template.template_id.as_str(),
            )
        });
        matches.into_iter().next()
    }

    /// Returns every built SIM template whose DTE window applies to this candidate. Entry gates
    /// must be evaluated as complete templates; mixing the delta rule from one row with the credit
    /// rule from another creates combinations that no playbook row actually permits.
    #[must_use]
    pub fn templates_for_kind_and_dte(
        &self,
        kind: SpreadKind,
        days_to_expiration: u32,
    ) -> Vec<&StrategyTemplate> {
        let label = kind.as_label();
        self.templates
            .iter()
            .filter(|template| {
                template.sim_eligible
                    && template.built
                    && template
                        .engine_kinds
                        .iter()
                        .any(|engine_kind| engine_kind == label)
                    && template.entry_spec.as_ref().is_none_or(|spec| {
                        spec.dte.as_ref().is_none_or(|window| {
                            let minimum = window.first().copied().unwrap_or_default();
                            let maximum = window.get(1).copied().unwrap_or(minimum);
                            (minimum..=maximum).contains(&days_to_expiration)
                        })
                    })
            })
            .collect()
    }

    /// Rank SIM-eligible built templates for this tape. Hold returns no matches.
    #[must_use]
    pub fn match_market(&self, snapshot: &MarketMatchSnapshot) -> Vec<TemplateMatch> {
        if snapshot.trigger == MatchTrigger::Hold {
            return Vec::new();
        }
        let mut ranked = self
            .templates
            .iter()
            .filter_map(|template| score_template(template, snapshot))
            .collect::<Vec<_>>();
        ranked.sort_by(|left, right| {
            right
                .score
                .total_cmp(&left.score)
                .then_with(|| left.template_id.cmp(&right.template_id))
        });
        ranked
    }
}

#[allow(clippy::too_many_lines)]
fn score_template(
    template: &StrategyTemplate,
    snapshot: &MarketMatchSnapshot,
) -> Option<TemplateMatch> {
    if !template.sim_eligible || !template.built || template.engine_kinds.is_empty() {
        return None;
    }
    if template.horizon != PlaybookHorizon::Intraday && snapshot.dte_days <= 5 {
        return None;
    }
    let kinds = template
        .engine_kinds
        .iter()
        .filter_map(|label| SpreadKind::from_label(label))
        .collect::<Vec<_>>();
    if kinds.is_empty() {
        return None;
    }
    if snapshot.run == MatchRun::Up && !kinds.iter().all(|kind| *kind == SpreadKind::BullCallDebit)
    {
        return None;
    }
    if snapshot.run == MatchRun::Down && !kinds.iter().all(|kind| *kind == SpreadKind::BearPutDebit)
    {
        return None;
    }
    if let Some(dte) = template
        .entry_spec
        .as_ref()
        .and_then(|spec| spec.dte.as_ref())
    {
        let min = dte.first().copied().unwrap_or(0);
        let max = dte.get(1).copied().unwrap_or(min);
        if snapshot.dte_days < min || snapshot.dte_days > max {
            return None;
        }
    }
    if template
        .entry_spec
        .as_ref()
        .and_then(|spec| spec.dte_far)
        .is_some()
        && !snapshot.two_expiries
    {
        return None;
    }
    let wants_high_iv = template
        .entry_spec
        .as_ref()
        .and_then(|spec| spec.iv_rank_min)
        .is_some();
    let wants_low_iv = template
        .entry_spec
        .as_ref()
        .and_then(|spec| spec.iv_rank_max)
        .is_some();
    if wants_high_iv && snapshot.iv_regime == MatchIvRegime::Low {
        return None;
    }
    if wants_low_iv && snapshot.iv_regime == MatchIvRegime::High {
        return None;
    }
    let trigger_ok = match (snapshot.trigger, template.trigger) {
        (MatchTrigger::FireUp, Some(PlaybookTrigger::FireUp))
        | (MatchTrigger::FireDown, Some(PlaybookTrigger::FireDown))
        | (MatchTrigger::FireRange, Some(PlaybookTrigger::FireRange)) => true,
        (MatchTrigger::FireRange, None) => kinds.iter().any(|kind| kind.is_range_structure()),
        _ => false,
    };
    if !trigger_ok {
        return None;
    }
    let bias = template.bias.as_str();
    let bias_ok = match snapshot.trigger {
        MatchTrigger::FireUp => {
            matches!(bias, "BULLISH")
                || (matches!(bias, "NEUTRAL" | "DIRECTIONAL") && snapshot.probability_up >= 0.5)
        }
        MatchTrigger::FireDown => {
            matches!(bias, "BEARISH")
                || (matches!(bias, "NEUTRAL" | "DIRECTIONAL") && snapshot.probability_up < 0.5)
        }
        MatchTrigger::FireRange => {
            matches!(
                snapshot.archetype,
                MatchArchetype::Neutral | MatchArchetype::Uncertain
            ) || matches!(bias, "NEUTRAL" | "VOLATILE")
        }
        MatchTrigger::Hold => false,
    };
    if !bias_ok && snapshot.trigger != MatchTrigger::FireRange {
        return None;
    }
    if snapshot.trigger == MatchTrigger::FireRange
        && matches!(
            snapshot.archetype,
            MatchArchetype::StrongBullish | MatchArchetype::StrongBearish
        )
    {
        return None;
    }
    let mut score = 1.0;
    let mut reasons = vec!["TRIGGER_MATCH".to_owned()];
    if wants_high_iv && snapshot.iv_regime == MatchIvRegime::High {
        score += 2.0;
        reasons.push("IV_REGIME_HIGH".to_owned());
    }
    if wants_low_iv && snapshot.iv_regime == MatchIvRegime::Low {
        score += 2.0;
        reasons.push("IV_REGIME_LOW".to_owned());
    }
    if snapshot.iv_regime == MatchIvRegime::Mid {
        score += 0.5;
        reasons.push("IV_REGIME_MID".to_owned());
    }
    if template.template_id.contains("IRON_CONDOR") && snapshot.trigger == MatchTrigger::FireRange {
        score += 1.5;
        reasons.push("RANGE_PREFERS_IRON_CONDOR".to_owned());
    }
    if template.template_id.contains("IRON_BUTTERFLY") {
        score += 0.5;
    }
    let put = snapshot.put_oi_below;
    let call = snapshot.call_oi_above;
    if put > call.saturating_mul(2)
        && kinds.iter().any(|kind| {
            matches!(
                kind,
                SpreadKind::BullPutCredit | SpreadKind::IronCondor | SpreadKind::PutButterfly
            )
        })
    {
        score += 0.4;
        reasons.push("OI_PUT_WALL".to_owned());
    }
    if call > put.saturating_mul(2)
        && kinds.iter().any(|kind| {
            matches!(
                kind,
                SpreadKind::BearCallCredit | SpreadKind::IronCondor | SpreadKind::CallButterfly
            )
        })
    {
        score += 0.4;
        reasons.push("OI_CALL_WALL".to_owned());
    }
    Some(TemplateMatch {
        template_id: template.template_id.clone(),
        engine_kinds: kinds,
        score,
        reasons,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playbook_parses_and_tags_defined_risk_only_for_sim() {
        let book = &*STRATEGY_PLAYBOOK;
        assert_eq!(book.version, "strategy-playbook-v1");
        assert_eq!(book.templates.len(), 48);
        assert_eq!(book.ground_rules.len(), 9);
        let ids = book
            .templates
            .iter()
            .map(|template| template.template_id.as_str())
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(ids.len(), book.templates.len());
        for template in &book.templates {
            if template.sim_eligible {
                assert_eq!(template.risk_class, PlaybookRiskClass::Defined);
            }
            if template.risk_class != PlaybookRiskClass::Defined {
                assert!(!template.sim_eligible);
            }
        }
    }

    #[test]
    fn every_live_spread_kind_has_an_intraday_or_swing_template() {
        for kind in [
            SpreadKind::BullCallDebit,
            SpreadKind::BullPutCredit,
            SpreadKind::BearPutDebit,
            SpreadKind::BearCallCredit,
            SpreadKind::CallCalendarDebit,
            SpreadKind::PutCalendarDebit,
            SpreadKind::IronCondor,
            SpreadKind::IronButterfly,
            SpreadKind::CallButterfly,
            SpreadKind::PutButterfly,
        ] {
            let template = STRATEGY_PLAYBOOK
                .template_for_kind(kind)
                .unwrap_or_else(|| panic!("missing template for {}", kind.as_label()));
            assert!(template.sim_eligible);
            assert!(template.built);
            assert!(
                template
                    .engine_kinds
                    .iter()
                    .any(|engine_kind| engine_kind == kind.as_label())
            );
        }
        assert_eq!(
            STRATEGY_PLAYBOOK
                .template_for_kind(SpreadKind::IronCondor)
                .map(|template| template.template_id.as_str()),
            Some("IRON_CONDOR_INTRADAY")
        );
    }

    #[test]
    fn zero_dte_lookup_keeps_all_applicable_credit_templates() {
        let templates = STRATEGY_PLAYBOOK
            .templates_for_kind_and_dte(SpreadKind::BullPutCredit, 0)
            .into_iter()
            .map(|template| template.template_id.as_str())
            .collect::<std::collections::BTreeSet<_>>();
        assert!(templates.contains("BULL_PUT_CREDIT_INTRADAY"));
        assert!(templates.contains("ZERO_DTE_CREDIT_OR_IRON_CONDOR"));
    }

    #[test]
    fn match_quiet_high_iv_prefers_intraday_iron_condor() {
        let matches = STRATEGY_PLAYBOOK.match_market(&MarketMatchSnapshot {
            trigger: MatchTrigger::FireRange,
            archetype: MatchArchetype::Neutral,
            probability_up: 0.5,
            iv_regime: MatchIvRegime::High,
            dte_days: 0,
            put_oi_below: 1_000,
            call_oi_above: 1_000,
            run: MatchRun::None,
            two_expiries: false,
        });
        assert_eq!(matches[0].template_id, "IRON_CONDOR_INTRADAY");
        assert!(
            matches
                .iter()
                .any(|item| item.template_id == "IRON_BUTTERFLY_INTRADAY")
        );
        assert!(matches.iter().all(|item| {
            item.engine_kinds
                .iter()
                .all(|kind| kind.is_range_structure() || item.template_id.contains("ZERO_DTE"))
        }));
    }

    #[test]
    fn match_fire_up_high_iv_selects_bull_put_credit() {
        let matches = STRATEGY_PLAYBOOK.match_market(&MarketMatchSnapshot {
            trigger: MatchTrigger::FireUp,
            archetype: MatchArchetype::ModerateBullish,
            probability_up: 0.62,
            iv_regime: MatchIvRegime::High,
            dte_days: 2,
            put_oi_below: 800,
            call_oi_above: 200,
            run: MatchRun::None,
            two_expiries: false,
        });
        assert_eq!(matches[0].template_id, "BULL_PUT_CREDIT_INTRADAY");
        assert!(
            matches
                .iter()
                .all(|item| item.engine_kinds.contains(&SpreadKind::BullPutCredit))
        );
    }

    #[test]
    fn match_fire_up_low_iv_selects_bull_call_debit() {
        let matches = STRATEGY_PLAYBOOK.match_market(&MarketMatchSnapshot {
            trigger: MatchTrigger::FireUp,
            archetype: MatchArchetype::StrongBullish,
            probability_up: 0.7,
            iv_regime: MatchIvRegime::Low,
            dte_days: 2,
            put_oi_below: 100,
            call_oi_above: 100,
            run: MatchRun::None,
            two_expiries: false,
        });
        assert_eq!(matches[0].template_id, "BULL_CALL_DEBIT_INTRADAY");
    }

    #[test]
    fn match_hold_returns_nothing() {
        let matches = STRATEGY_PLAYBOOK.match_market(&MarketMatchSnapshot {
            trigger: MatchTrigger::Hold,
            archetype: MatchArchetype::Neutral,
            probability_up: 0.5,
            iv_regime: MatchIvRegime::Mid,
            dte_days: 0,
            put_oi_below: 0,
            call_oi_above: 0,
            run: MatchRun::None,
            two_expiries: false,
        });
        assert!(matches.is_empty());
    }

    #[test]
    fn match_run_up_keeps_only_debit_calls() {
        let matches = STRATEGY_PLAYBOOK.match_market(&MarketMatchSnapshot {
            trigger: MatchTrigger::FireUp,
            archetype: MatchArchetype::StrongBullish,
            probability_up: 0.8,
            iv_regime: MatchIvRegime::Low,
            dte_days: 1,
            put_oi_below: 0,
            call_oi_above: 0,
            run: MatchRun::Up,
            two_expiries: false,
        });
        assert!(!matches.is_empty());
        assert!(matches.iter().all(|item| {
            item.engine_kinds
                .iter()
                .all(|kind| *kind == SpreadKind::BullCallDebit)
        }));
    }

    #[test]
    fn undefined_names_stay_in_the_catalog_and_cannot_arm() {
        for id in [
            "SHORT_STRANGLE",
            "SHORT_STRADDLE",
            "SHORT_NAKED_PUT",
            "JADE_LIZARD",
            "COVERED_CALL",
            "BOX_SPREAD",
        ] {
            let template = STRATEGY_PLAYBOOK.template(id).expect(id);
            assert!(!template.sim_eligible);
            assert!(template.engine_kinds.is_empty() || !template.built || !template.sim_eligible);
        }
    }
}
