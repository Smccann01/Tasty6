//! Deterministic, distribution-first evaluation of bounded defined-risk option structures.
//!
//! This crate has no broker adapter and cannot submit orders. Scenario paths arrive after the
//! underlying, volatility, repricing, and fill models; the evaluator converts them into complete
//! spread outcome distributions. Ranking is a separate, versioned policy layer.

mod compatibility;
mod evaluator;
mod generator;
mod playbook;
mod ranking;
mod repricing;
mod sensor;
mod sensor_feeds;
mod strategy_projection;
mod trade_qualification;
mod types;
mod ui_projection;

pub use compatibility::*;
pub use evaluator::{EvaluationError, evaluate_spread, evaluate_spreads};
pub use generator::{GeneratorError, generate_spreads};
pub use playbook::{
    MarketMatchSnapshot, MatchArchetype, MatchIvRegime, MatchRun, MatchTrigger, PlaybookGroundRule,
    PlaybookHorizon, PlaybookRiskClass, PlaybookTrigger, STRATEGY_PLAYBOOK, StrategyPlaybook,
    StrategyTemplate, TemplateEntrySpec, TemplateExitSpec, TemplateMatch,
};
pub use ranking::{RankingError, rank_spreads};
pub use repricing::{
    GreekScenario, ModelAuthority, OptionAnalyticsSnapshot, OptionModelEvidence, OptionModelPolicy,
    OptionProjection, model_option_scenario,
};
pub use sensor::{
    EvidenceTag, SELECTOR_VERSION, SENSOR_CACHE_TTL_SECS, SENSOR_VERSION, SelectorChoice,
    SensorDirection, SensorEvent, SensorEvidence, SensorHysteresis, SensorInputs, SensorReading,
    SensorVolLevel, SensorVolTrend, observe_sensor, select_strategy,
};
pub use sensor_feeds::{
    DailyBar, DailyBarCache, DailyTrendSnapshot, EconomicCalendar, EconomicEvent, SensorCache,
    SensorReplayContext, SensorReplayFrame, SensorReplayPick, SensorReplayReport, SymbolMetrics,
    compute_daily_trend, earnings_inside_window, index_agreement_score,
    iv_5d_change_to_acceleration_z, load_daily_bar_cache, load_economic_calendar,
    load_sensor_cache, merge_daily_bars, replay_sensor_frames,
    sensor_frame_from_tastycast_forecast, upsert_daily_bar,
};
pub use strategy_projection::*;
pub use trade_qualification::*;
pub use types::*;
pub use ui_projection::*;

/// Runs deterministic spread generation, distribution evaluation, and policy ranking.
///
/// # Errors
///
/// Returns an error for inconsistent lineage or any generation, evaluation, or ranking failure.
pub fn run_candidate_lab(
    input: &CandidateRunInput,
) -> Result<CandidateRunOutput, CandidateRunError> {
    if input.scenario_set.prediction_id != input.prediction_id
        || input.scenario_set.snapshot_id != input.snapshot_id
    {
        return Err(CandidateRunError::InputLineageMismatch);
    }
    let generation = generate_spreads(
        input.prediction_id,
        input.snapshot_id,
        &input.quotes,
        &input.generation_config,
    )?;
    let evaluations = evaluate_spreads(
        &generation.candidates,
        &input.scenario_set,
        &input.exit_policy,
    )?;
    let mut rankings = rank_spreads(&evaluations, &input.ranking_policy)?;
    if input.authority == CandidateInputAuthority::ResearchOnlyStale {
        for candidate_id in std::mem::take(&mut rankings.eligible_candidate_ids) {
            rankings.rejected.push(RankingRejection {
                candidate_id,
                reason_codes: vec!["RESEARCH_ONLY_OPTION_INPUTS".to_owned()],
            });
        }
        rankings.pareto_frontier.clear();
        rankings.highest_expected_value = None;
        rankings.best_risk_efficiency = None;
        rankings.best_downside_adjusted = None;
        rankings.best_balanced = None;
        rankings.balanced_scores.clear();
    }
    Ok(CandidateRunOutput {
        generation,
        evaluations,
        rankings,
    })
}

#[derive(Debug, thiserror::Error)]
pub enum CandidateRunError {
    #[error("candidate-run prediction/snapshot lineage is inconsistent")]
    InputLineageMismatch,
    #[error(transparent)]
    Generation(#[from] GeneratorError),
    #[error(transparent)]
    Evaluation(#[from] EvaluationError),
    #[error(transparent)]
    Ranking(#[from] RankingError),
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use std::collections::BTreeMap;
    use tasty6_core::{ConfigHash, PredictionId, ScenarioSetId, SnapshotId};

    fn quote(symbol: &str, right: OptionRight, strike: i64, bid: i64, ask: i64) -> OptionQuote {
        OptionQuote {
            symbol: symbol.to_owned(),
            underlying_symbol: "AMD".to_owned(),
            expiration: "2026-10-16".to_owned(),
            days_to_expiration: 3,
            right,
            strike_micros: strike * MICROS_PER_DOLLAR,
            bid_micros: bid,
            ask_micros: ask,
            multiplier: 100,
            liquidity_score: 90.0,
            delta: None,
        }
    }

    fn generation_config() -> SpreadGenerationConfig {
        SpreadGenerationConfig {
            enabled_kinds: vec![
                SpreadKind::BullCallDebit,
                SpreadKind::BullPutCredit,
                SpreadKind::BearPutDebit,
                SpreadKind::BearCallCredit,
                SpreadKind::CallCalendarDebit,
                SpreadKind::PutCalendarDebit,
            ],
            maximum_width_micros: 10 * MICROS_PER_DOLLAR,
            maximum_loss_micros: 1000 * MICROS_PER_DOLLAR,
            maximum_leg_quote_width_micros: MICROS_PER_DOLLAR,
            minimum_liquidity_score: 50.0,
            entry_fee_micros_per_leg: 1_000_000,
            exit_fee_micros_per_leg: 1_000_000,
            maximum_candidates: 100,
            generator_version: "spread-gen-v1".to_owned(),
            cost_policy_version: "cost-v1".to_owned(),
            underlying_price_micros: None,
        }
    }

    fn candidate_fixture() -> SpreadCandidate {
        let prediction = PredictionId::derived("spread-test-prediction");
        let snapshot = SnapshotId::derived("spread-test-snapshot");
        let quotes = vec![
            quote("AMD-C185", OptionRight::Call, 185, 4_200_000, 4_300_000),
            quote("AMD-C190", OptionRight::Call, 190, 1_820_000, 1_900_000),
        ];
        generate_spreads(prediction, snapshot, &quotes, &generation_config())
            .unwrap()
            .candidates
            .into_iter()
            .find(|candidate| candidate.kind == SpreadKind::BullCallDebit)
            .unwrap()
    }

    fn scenario(
        candidate: &SpreadCandidate,
        scenario_id: &str,
        probability: f64,
        values: &[(u32, i64, i64, i64)],
    ) -> ScenarioPath {
        ScenarioPath {
            scenario_id: scenario_id.to_owned(),
            probability,
            steps: values
                .iter()
                .map(
                    |(minute, underlying, long_close, short_close)| ScenarioStep {
                        elapsed_minutes: *minute,
                        underlying_price_micros: *underlying,
                        iv_change: 0.0,
                        skew_change: 0.0,
                        liquidity_regime: "NORMAL".to_owned(),
                        leg_sell_fill_micros: BTreeMap::from([
                            (candidate.long_leg().symbol.clone(), *long_close),
                            (candidate.short_leg().symbol.clone(), *short_close),
                        ]),
                        leg_buy_fill_micros: BTreeMap::from([
                            (candidate.long_leg().symbol.clone(), *long_close),
                            (candidate.short_leg().symbol.clone(), *short_close),
                        ]),
                    },
                )
                .collect(),
        }
    }

    fn scenario_set(candidate: &SpreadCandidate) -> ScenarioSet {
        let config_hash = ConfigHash("0".repeat(64));
        let decision_timestamp = Utc::now();
        ScenarioSet {
            scenario_set_id: ScenarioSetId::derived(&format!(
                "scenario-set/{}/{}/{}",
                candidate.prediction_id, candidate.snapshot_id, config_hash.0
            )),
            prediction_id: candidate.prediction_id,
            snapshot_id: candidate.snapshot_id,
            underlying_symbol: candidate.underlying_symbol.clone(),
            decision_timestamp,
            horizon_seconds: 900,
            config_hash,
            generated_at: decision_timestamp,
            underlying_model_version: "underlying-v1".to_owned(),
            volatility_model_version: "vol-v1".to_owned(),
            repricer_version: "repricer-v1".to_owned(),
            fill_model_version: "fill-v1".to_owned(),
            scenario_set_version: "scenarios-v1".to_owned(),
            paths: vec![
                scenario(
                    candidate,
                    "target",
                    0.6,
                    &[
                        (1, 186 * MICROS_PER_DOLLAR, 5_000_000, 2_000_000),
                        (5, 190 * MICROS_PER_DOLLAR, 7_000_000, 2_500_000),
                    ],
                ),
                scenario(
                    candidate,
                    "stop",
                    0.25,
                    &[(1, 183 * MICROS_PER_DOLLAR, 2_000_000, 1_000_000)],
                ),
                scenario(
                    candidate,
                    "time",
                    0.15,
                    &[(15, 187 * MICROS_PER_DOLLAR, 5_000_000, 2_200_000)],
                ),
            ],
        }
    }

    fn exit_policy() -> ExitPolicy {
        ExitPolicy {
            profit_target_return_on_risk: Some(0.30),
            stop_loss_return_on_risk: Some(0.20),
            invalidation: None,
            time_stop_minutes: 15,
            policy_version: "exit-v1".to_owned(),
            grace_seconds: 0,
            stop_confirmation_steps: 1,
        }
    }

    #[test]
    fn generator_creates_all_four_vertical_families_as_atomic_candidates() {
        let prediction = PredictionId::derived("all-spreads");
        let snapshot = SnapshotId::derived("all-spreads-snapshot");
        let quotes = vec![
            quote("C185", OptionRight::Call, 185, 4_200_000, 4_300_000),
            quote("C190", OptionRight::Call, 190, 1_820_000, 1_900_000),
            quote("P180", OptionRight::Put, 180, 1_000_000, 1_100_000),
            quote("P185", OptionRight::Put, 185, 2_900_000, 3_000_000),
        ];
        let result = generate_spreads(prediction, snapshot, &quotes, &generation_config()).unwrap();
        let kinds: BTreeMap<_, _> = result
            .candidates
            .iter()
            .map(|candidate| (candidate.kind, candidate))
            .collect();
        assert_eq!(kinds.len(), 4);
        let bull_call = kinds[&SpreadKind::BullCallDebit];
        assert_eq!(bull_call.long_leg().symbol, "C185");
        assert_eq!(bull_call.short_leg().symbol, "C190");
        assert_eq!(bull_call.legs.len(), 2);
        assert_eq!(bull_call.entry_price_micros, 2_480_000);
        assert_eq!(bull_call.breakeven_micros, 187_480_000);
        assert_eq!(bull_call.max_loss_micros, 252_000_000);
        assert_eq!(bull_call.max_profit_micros, 248_000_000);

        let bull_put = kinds[&SpreadKind::BullPutCredit];
        assert_eq!(bull_put.long_leg().symbol, "P180");
        assert_eq!(bull_put.short_leg().symbol, "P185");
        assert_eq!(bull_put.price_effect, PriceEffect::Credit);
        assert_eq!(bull_put.entry_price_micros, 1_800_000);
        assert_eq!(bull_put.max_loss_micros, 324_000_000);
        assert_eq!(bull_put.max_profit_micros, 176_000_000);

        let bear_put = kinds[&SpreadKind::BearPutDebit];
        assert_eq!(bear_put.long_leg().symbol, "P185");
        assert_eq!(bear_put.short_leg().symbol, "P180");
        assert_eq!(bear_put.max_loss_micros, 204_000_000);
        assert_eq!(bear_put.max_profit_micros, 296_000_000);

        let bear_call = kinds[&SpreadKind::BearCallCredit];
        assert_eq!(bear_call.long_leg().symbol, "C190");
        assert_eq!(bear_call.short_leg().symbol, "C185");
        assert_eq!(bear_call.max_loss_micros, 274_000_000);
        assert_eq!(bear_call.max_profit_micros, 226_000_000);
    }

    #[test]
    fn generator_builds_iron_condor_as_one_four_leg_candidate() {
        let prediction = PredictionId::derived("iron-condor");
        let snapshot = SnapshotId::derived("iron-condor-snapshot");
        let quotes = vec![
            quote("P175", OptionRight::Put, 175, 400_000, 500_000),
            quote("P180", OptionRight::Put, 180, 2_200_000, 2_300_000),
            quote("C190", OptionRight::Call, 190, 1_200_000, 1_300_000),
            quote("C195", OptionRight::Call, 195, 400_000, 500_000),
        ];
        let mut config = generation_config();
        config.enabled_kinds = vec![SpreadKind::IronCondor];
        config.underlying_price_micros = Some(185 * MICROS_PER_DOLLAR);
        let result = generate_spreads(prediction, snapshot, &quotes, &config).unwrap();
        assert_eq!(result.candidates.len(), 1);
        let condor = &result.candidates[0];
        assert_eq!(condor.kind, SpreadKind::IronCondor);
        assert_eq!(condor.legs.len(), 4);
        assert_eq!(condor.legs[0].symbol, "P175");
        assert_eq!(condor.legs[0].side, LegSide::Long);
        assert_eq!(condor.legs[1].symbol, "P180");
        assert_eq!(condor.legs[1].side, LegSide::Short);
        assert_eq!(condor.legs[2].symbol, "C190");
        assert_eq!(condor.legs[2].side, LegSide::Short);
        assert_eq!(condor.legs[3].symbol, "C195");
        assert_eq!(condor.legs[3].side, LegSide::Long);
        assert_eq!(condor.price_effect, PriceEffect::Credit);
        assert_eq!(condor.entry_price_micros, 2_400_000);
        assert_eq!(condor.max_loss_micros, 268_000_000);
        assert_eq!(condor.max_profit_micros, 232_000_000);
        assert_eq!(condor.contract_count(), 4);
    }

    #[test]
    fn generator_rejects_iron_condor_credit_below_template_fraction() {
        let prediction = PredictionId::derived("iron-skinny");
        let snapshot = SnapshotId::derived("iron-skinny-snapshot");
        let quotes = vec![
            quote("P175", OptionRight::Put, 175, 400_000, 500_000),
            quote("P180", OptionRight::Put, 180, 900_000, 1_000_000),
            quote("C190", OptionRight::Call, 190, 900_000, 1_000_000),
            quote("C195", OptionRight::Call, 195, 400_000, 500_000),
        ];
        let mut config = generation_config();
        config.enabled_kinds = vec![SpreadKind::IronCondor];
        config.underlying_price_micros = Some(185 * MICROS_PER_DOLLAR);
        config.generator_version = "live_structure_generator_v2".to_owned();
        let result = generate_spreads(prediction, snapshot, &quotes, &config).unwrap();
        assert!(result.candidates.is_empty());
        assert!(result.rejections.iter().any(|rejection| {
            rejection
                .reason_codes
                .iter()
                .any(|code| code == "CREDIT_FRACTION_BELOW_TEMPLATE")
        }));
    }

    #[test]
    fn generator_builds_call_butterfly_as_one_one_two_one_candidate() {
        let prediction = PredictionId::derived("call-fly");
        let snapshot = SnapshotId::derived("call-fly-snapshot");
        let quotes = vec![
            quote("C180", OptionRight::Call, 180, 4_200_000, 4_300_000),
            quote("C185", OptionRight::Call, 185, 2_000_000, 2_100_000),
            quote("C190", OptionRight::Call, 190, 800_000, 900_000),
        ];
        let mut config = generation_config();
        config.enabled_kinds = vec![SpreadKind::CallButterfly];
        config.underlying_price_micros = Some(185 * MICROS_PER_DOLLAR);
        let result = generate_spreads(prediction, snapshot, &quotes, &config).unwrap();
        assert_eq!(result.candidates.len(), 1);
        let fly = &result.candidates[0];
        assert_eq!(fly.kind, SpreadKind::CallButterfly);
        assert_eq!(fly.legs.len(), 3);
        assert_eq!(fly.legs[1].quantity, 2);
        assert_eq!(fly.contract_count(), 4);
        assert_eq!(fly.price_effect, PriceEffect::Debit);
        assert_eq!(fly.entry_price_micros, 1_200_000);
    }

    #[test]
    fn spread_evaluation_measures_path_first_exits_and_distribution() {
        let candidate = candidate_fixture();
        let evaluation =
            evaluate_spread(&candidate, &scenario_set(&candidate), &exit_policy()).unwrap();
        assert_eq!(evaluation.outcomes.len(), 3);
        assert!((evaluation.probability_target - 0.6).abs() < f64::EPSILON);
        assert!((evaluation.probability_stop - 0.25).abs() < f64::EPSILON);
        assert!((evaluation.probability_time_exit - 0.15).abs() < f64::EPSILON);
        assert!(evaluation.probability_max_profit <= 1.0);
        assert!(evaluation.probability_max_loss <= 1.0);
        assert!(evaluation.expected_pnl_micros > 0.0);
        assert!(evaluation.expected_shortfall_05_micros < 0.0);
    }

    fn credit_candidate_fixture() -> SpreadCandidate {
        let prediction = PredictionId::derived("credit-grace-prediction");
        let snapshot = SnapshotId::derived("credit-grace-snapshot");
        let quotes = vec![
            quote("AMD-P180", OptionRight::Put, 180, 1_000_000, 1_100_000),
            quote("AMD-P185", OptionRight::Put, 185, 2_900_000, 3_000_000),
        ];
        generate_spreads(prediction, snapshot, &quotes, &generation_config())
            .unwrap()
            .candidates
            .into_iter()
            .find(|candidate| candidate.kind == SpreadKind::BullPutCredit)
            .unwrap()
    }

    #[test]
    fn live_grace_and_confirm_hold_a_credit_through_the_first_minute_hole() {
        let candidate = credit_candidate_fixture();
        let mut scenarios = scenario_set(&candidate);
        scenarios.paths = vec![scenario(
            &candidate,
            "early-hole-then-green",
            1.0,
            &[
                (1, 184 * MICROS_PER_DOLLAR, 0, 8_000_000),
                (5, 186 * MICROS_PER_DOLLAR, 2_000_000, 1_500_000),
            ],
        )];
        let harsh = evaluate_spread(&candidate, &scenarios, &exit_policy()).unwrap();
        assert_eq!(harsh.outcomes[0].exit_reason, ExitReason::StopLoss);
        assert!((harsh.probability_stop - 1.0).abs() < f64::EPSILON);

        let mut live = exit_policy();
        live.grace_seconds = 90;
        live.stop_confirmation_steps = 2;
        let held = evaluate_spread(&candidate, &scenarios, &live).unwrap();
        assert_ne!(held.outcomes[0].exit_reason, ExitReason::StopLoss);
        assert!(held.probability_stop < 1.0);
        assert!(held.expected_pnl_micros > harsh.expected_pnl_micros);
    }

    #[test]
    #[allow(clippy::cast_precision_loss)]
    fn profit_target_cash_is_capped_at_max_profit() {
        let prediction = PredictionId::derived("credit-cap-prediction");
        let snapshot = SnapshotId::derived("credit-cap-snapshot");
        let quotes = vec![
            quote("AMD-P170", OptionRight::Put, 170, 200_000, 300_000),
            quote("AMD-P180", OptionRight::Put, 180, 500_000, 600_000),
        ];
        let candidate = generate_spreads(prediction, snapshot, &quotes, &generation_config())
            .unwrap()
            .candidates
            .into_iter()
            .find(|candidate| candidate.kind == SpreadKind::BullPutCredit)
            .unwrap();
        assert!(
            (0.30 * candidate.max_loss_micros as f64) > candidate.max_profit_micros as f64,
            "fixture must be a credit whose 30% max-loss target exceeds max profit"
        );
        let mut scenarios = scenario_set(&candidate);
        scenarios.paths = vec![scenario(
            &candidate,
            "full-credit",
            1.0,
            &[(5, 190 * MICROS_PER_DOLLAR, 2_000_000, 0)],
        )];
        let evaluation = evaluate_spread(&candidate, &scenarios, &exit_policy()).unwrap();
        assert_eq!(evaluation.outcomes[0].exit_reason, ExitReason::ProfitTarget);
        assert!((evaluation.probability_target - 1.0).abs() < f64::EPSILON);
    }

    #[test]
    fn batch_matrix_matches_single_candidate_evaluation() {
        let candidate = candidate_fixture();
        let scenarios = scenario_set(&candidate);
        let single = evaluate_spread(&candidate, &scenarios, &exit_policy()).unwrap();
        let batch =
            evaluate_spreads(&[candidate.clone(), candidate], &scenarios, &exit_policy()).unwrap();
        assert_eq!(batch, vec![single.clone(), single]);
    }

    #[test]
    fn evaluation_rejects_negative_or_non_finite_scenario_economics() {
        let candidate = candidate_fixture();
        let mut negative_fill = scenario_set(&candidate);
        negative_fill.paths[0].steps[0]
            .leg_sell_fill_micros
            .insert(candidate.long_leg().symbol.clone(), -1);
        assert_eq!(
            evaluate_spread(&candidate, &negative_fill, &exit_policy()),
            Err(EvaluationError::InvalidScenarioSet)
        );

        let mut non_finite_iv = scenario_set(&candidate);
        non_finite_iv.paths[0].steps[0].iv_change = f64::NAN;
        assert_eq!(
            evaluate_spread(&candidate, &non_finite_iv, &exit_policy()),
            Err(EvaluationError::InvalidScenarioSet)
        );
    }

    #[test]
    fn evaluation_rejects_prediction_or_snapshot_mismatch() {
        let candidate = candidate_fixture();
        let mut scenarios = scenario_set(&candidate);
        scenarios.snapshot_id = SnapshotId::derived("wrong-snapshot");
        assert_eq!(
            evaluate_spread(&candidate, &scenarios, &exit_policy()),
            Err(EvaluationError::LineageMismatch)
        );
    }

    #[test]
    fn ranking_filters_before_scoring_and_preserves_components() {
        let candidate = candidate_fixture();
        let evaluation =
            evaluate_spread(&candidate, &scenario_set(&candidate), &exit_policy()).unwrap();
        let policy = RankingPolicy {
            minimum_expected_pnl_micros: 0.0,
            minimum_return_on_risk: 0.05,
            minimum_liquidity_score: 60.0,
            maximum_loss_micros: 500 * MICROS_PER_DOLLAR,
            maximum_fill_uncertainty_micros: 50 * MICROS_PER_DOLLAR,
            weights: RankingWeights {
                expected_value: 1.0,
                return_on_risk: 1.0,
                target_probability: 1.0,
                tail_risk_penalty: 1.0,
                fill_uncertainty_penalty: 1.0,
                liquidity_penalty: 1.0,
            },
            policy_version: "rank-v1".to_owned(),
        };
        let rankings = rank_spreads(std::slice::from_ref(&evaluation), &policy).unwrap();
        assert_eq!(
            rankings.eligible_candidate_ids,
            vec![candidate.candidate_id]
        );
        assert_eq!(rankings.best_balanced, Some(candidate.candidate_id));
        assert_eq!(rankings.pareto_frontier, vec![candidate.candidate_id]);
        assert_eq!(rankings.balanced_scores[0].weighted_contributions.len(), 6);

        let output = CandidateRunOutput {
            generation: CandidateGenerationResult {
                candidates: vec![candidate.clone()],
                rejections: Vec::new(),
                truncated: false,
            },
            evaluations: vec![evaluation],
            rankings,
        };
        let projection = project_spreads_for_ui(
            candidate.prediction_id,
            candidate.snapshot_id,
            &output,
            "forecast-acceptance-test",
        )
        .unwrap();
        assert_eq!(projection.spreads.len(), 1);
        assert_eq!(
            projection.spreads[0].forecast_acceptance_id,
            "forecast-acceptance-test"
        );
        assert!(
            projection.spreads[0]
                .ranking_labels
                .contains(&"BEST_BALANCED".to_owned())
        );
        let json = serde_json::to_value(projection).unwrap();
        assert!(json.pointer("/spreads/0/probabilityTarget").is_some());
        assert!(json.pointer("/spreads/0/probabilityStop").is_some());
    }

    #[test]
    fn fresh_scenario_spreads_publish_directional_economics() {
        let candidate = candidate_fixture();
        let evaluation =
            evaluate_spread(&candidate, &scenario_set(&candidate), &exit_policy()).unwrap();
        let projection = project_scenario_spreads_for_ui(
            candidate.prediction_id,
            candidate.snapshot_id,
            &[evaluation],
            "forecast-acceptance-test",
        );
        assert_eq!(projection.spreads.len(), 1);
        let spread = &projection.spreads[0];
        assert_eq!(spread.forecast_acceptance_id, "forecast-acceptance-test");
        assert_eq!(spread.authority_level, "SCENARIO_EVALUATED");
        assert!(spread.probability_target > spread.probability_stop);
        assert!(spread.ranking_labels.contains(&"BEST_BALANCED".to_owned()));
    }

    #[test]
    fn research_only_option_inputs_can_be_simulated_but_never_ranked_for_promotion() {
        let candidate = candidate_fixture();
        let mut generation = generation_config();
        generation.enabled_kinds = vec![SpreadKind::BullCallDebit];
        let input = CandidateRunInput {
            prediction_id: candidate.prediction_id,
            snapshot_id: candidate.snapshot_id,
            mover_observation_id: None,
            decision_timestamp: Utc::now(),
            authority: CandidateInputAuthority::ResearchOnlyStale,
            quotes: vec![
                quote("AMD-C185", OptionRight::Call, 185, 4_200_000, 4_300_000),
                quote("AMD-C190", OptionRight::Call, 190, 1_820_000, 1_900_000),
            ],
            generation_config: generation,
            scenario_set: scenario_set(&candidate),
            exit_policy: exit_policy(),
            ranking_policy: RankingPolicy {
                minimum_expected_pnl_micros: f64::MIN,
                minimum_return_on_risk: f64::MIN,
                minimum_liquidity_score: 0.0,
                maximum_loss_micros: i64::MAX,
                maximum_fill_uncertainty_micros: i64::MAX,
                weights: RankingWeights {
                    expected_value: 1.0,
                    return_on_risk: 1.0,
                    target_probability: 1.0,
                    tail_risk_penalty: 1.0,
                    fill_uncertainty_penalty: 1.0,
                    liquidity_penalty: 1.0,
                },
                policy_version: "rank-v1".to_owned(),
            },
        };

        let output = run_candidate_lab(&input).unwrap();
        assert!(!output.evaluations.is_empty());
        assert!(output.rankings.eligible_candidate_ids.is_empty());
        assert!(output.rankings.pareto_frontier.is_empty());
        assert!(output.rankings.best_balanced.is_none());
        assert_eq!(output.rankings.rejected.len(), output.evaluations.len());
        assert!(output.rankings.rejected.iter().all(|rejection| {
            rejection.reason_codes == ["RESEARCH_ONLY_OPTION_INPUTS".to_owned()]
        }));
    }
}
