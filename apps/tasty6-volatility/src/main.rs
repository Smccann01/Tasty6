use anyhow::{Context, Result, bail};
use chrono::{DateTime, NaiveDate, Utc};
use clap::Parser;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use tasty6_core::{
    CURRENT_SCHEMA_VERSION, DerivedOrigin, EventEnvelope, EventId, Origin, SessionId, SnapshotId,
    hash_config,
};
use tasty6_positions::{
    DeltaHedgeInput, HedgeIntent, VarianceExposure, VolAttribution, VolAttributionInput,
    VolatilityManagementDecision, VolatilityManagementInput, VolatilityManagementPolicy,
    calculate_shadow_hedge, evaluate_volatility_management, reconcile_volatility_attribution,
};
use tasty6_structure::{
    DealerSignEstimate, EstimateConfidence, ExposureRow, RegimeTracker, StructureInput,
    StructurePolicy, StructureState, compute_structure_state,
};
use tasty6_variance::{
    ForecastView, StrategyExpressionDecision, VariancePermission, VariancePermissionPolicy,
    evaluate_permission, select_expression,
};
use tasty6_volatility::{
    DataTier, ExpectedRealizedVariance, ExpirySurface, ExpirySurfaceInput, SurfaceFitPolicy,
    SurfaceQuote, VolSurfaceSnapshot, VolatilityState, VrpPenaltyInput, VrpPolicy,
    build_expiry_surface, build_surface_snapshot, compute_vrp_star,
    ewma_expected_realized_variance, volatility_of_volatility,
};

#[derive(Debug, Parser)]
#[command(name = "tasty6-volatility")]
#[command(
    about = "Build replayable volatility, structure, permission, hedge, and attribution evidence"
)]
struct Arguments {
    input: PathBuf,
    #[arg(long)]
    output: PathBuf,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ResearchInput {
    schema_version: u16,
    session_key: String,
    source_snapshot_key: String,
    #[serde(default)]
    source_snapshot_id: Option<SnapshotId>,
    underlying_symbol: String,
    observed_at: DateTime<Utc>,
    data_tier: DataTier,
    expiries: Vec<ExpiryRequest>,
    log_returns: Vec<f64>,
    periods_per_year: f64,
    rv_decay: f64,
    horizon_seconds: u32,
    volatility_history: Vec<f64>,
    jump_score: f64,
    hedge_cost_variance: f64,
    structure: Option<StructureRequest>,
    forecast: Option<ForecastRequest>,
    hedge: Option<HedgeRequest>,
    management: Option<ManagementRequest>,
    attribution: Option<AttributionRequest>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExpiryRequest {
    expiry: String,
    forward: f64,
    discount_factor: f64,
    time_years: f64,
    quotes: Vec<SurfaceQuote>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StructureRequest {
    open_interest_as_of: NaiveDate,
    spot: f64,
    rows: Vec<ExposureRow>,
    dealer_sign: DealerSignEstimate,
    sign_confidence: EstimateConfidence,
    #[serde(default)]
    prior_tracker: RegimeTracker,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ForecastRequest {
    prediction_key: String,
    #[serde(default)]
    prediction_id: Option<tasty6_core::PredictionId>,
    probability_up: f64,
    expected_absolute_move_fraction: f64,
    accepted: bool,
    directional_threshold: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HedgeRequest {
    futures_symbol: String,
    portfolio_delta: f64,
    charm_delta_per_day: f64,
    projection_seconds: u32,
    gamma_dollars: f64,
    minimum_delta_band: f64,
    kappa: f64,
    futures_delta_per_contract: f64,
    maximum_contracts: u32,
    policy_version: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AttributionRequest {
    trade_id: String,
    total_pnl_micros: i64,
    directional_delta_micros: i64,
    gamma_variance_gap_micros: i64,
    vega_surface_micros: i64,
    vanna_charm_micros: i64,
    theta_carry_micros: i64,
    hedge_pnl_micros: i64,
    slippage_and_fees_micros: i64,
    reconciliation_tolerance_micros: i64,
    model_version: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ManagementRequest {
    position_id: String,
    exposure: VarianceExposure,
    entry_surface_id: tasty6_core::VolSurfaceId,
    entry_vrp_star: f64,
    projected_delta_error: f64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ResearchReport {
    schema_version: u16,
    authority: &'static str,
    input_config_sha256: String,
    surface: VolSurfaceSnapshot,
    expected_realized_variance: ExpectedRealizedVariance,
    volatility_state: VolatilityState,
    structure_state: Option<StructureState>,
    variance_permission: VariancePermission,
    strategy_expression: Option<StrategyExpressionDecision>,
    shadow_hedge: Option<HedgeIntent>,
    management_decision: Option<VolatilityManagementDecision>,
    attribution: Option<VolAttribution>,
    events: Vec<EventEnvelope>,
}

fn main() -> Result<()> {
    let arguments = Arguments::parse();
    if arguments.output.exists() {
        bail!("refusing to overwrite volatility evidence output")
    }
    let bytes = fs::read(&arguments.input)
        .with_context(|| format!("cannot read {}", arguments.input.display()))?;
    let input: ResearchInput =
        serde_json::from_slice(&bytes).context("volatility research input is invalid")?;
    validate_input(&input)?;
    let report = run(&input)?;
    atomic_write(&arguments.output, &serde_json::to_vec_pretty(&report)?)?;
    println!(
        "volatility evidence: {:?} | VRP* {:.6} | short={} long={} | {}",
        report.surface.authority,
        report.volatility_state.vrp_star,
        report.variance_permission.allow_short_variance,
        report.variance_permission.allow_long_variance,
        arguments.output.display()
    );
    Ok(())
}

fn validate_input(input: &ResearchInput) -> Result<()> {
    if input.schema_version != 1
        || input.session_key.trim().is_empty()
        || input.source_snapshot_key.trim().is_empty()
        || input.underlying_symbol.trim().is_empty()
        || input.expiries.is_empty()
    {
        bail!("volatility research input fails identity or schema requirements")
    }
    Ok(())
}

#[allow(clippy::too_many_lines)]
fn run(input: &ResearchInput) -> Result<ResearchReport> {
    let source_snapshot_id = input
        .source_snapshot_id
        .unwrap_or_else(|| SnapshotId::derived(&input.source_snapshot_key));
    let fit_policy = SurfaceFitPolicy::default();
    let expiry_surfaces = input
        .expiries
        .iter()
        .map(|expiry| {
            build_expiry_surface(
                &ExpirySurfaceInput {
                    expiry: expiry.expiry.clone(),
                    observed_at: input.observed_at,
                    forward: expiry.forward,
                    discount_factor: expiry.discount_factor,
                    time_years: expiry.time_years,
                    quotes: expiry.quotes.clone(),
                },
                &fit_policy,
            )
        })
        .collect::<Vec<_>>();
    let surface = build_surface_snapshot(
        source_snapshot_id,
        &input.underlying_symbol,
        input.observed_at,
        input.data_tier,
        expiry_surfaces,
    );
    let realized = ewma_expected_realized_variance(
        &input.log_returns,
        input.periods_per_year,
        input.rv_decay,
        input.horizon_seconds,
    )?;
    let vov = volatility_of_volatility(&input.volatility_history)?;
    let implied_variance = matched_implied_variance(&surface.expiries, input.horizon_seconds)
        .context("no fitted expiry can supply matched implied variance")?;
    let volatility_state = compute_vrp_star(
        surface.surface_id,
        &input.underlying_symbol,
        input.observed_at,
        surface.authority,
        implied_variance,
        &realized,
        VrpPenaltyInput {
            volatility_of_volatility: vov,
            jump_score: input.jump_score,
            hedge_cost_variance: input.hedge_cost_variance,
        },
        VrpPolicy::default(),
    )?;
    let structure_state = input
        .structure
        .as_ref()
        .map(|request| {
            let mut tracker = request.prior_tracker.clone();
            compute_structure_state(
                &StructureInput {
                    source_surface_id: surface.surface_id,
                    underlying_symbol: input.underlying_symbol.clone(),
                    evaluated_at: input.observed_at,
                    open_interest_as_of: request.open_interest_as_of,
                    spot: request.spot,
                    rows: request.rows.clone(),
                    dealer_sign: request.dealer_sign,
                    sign_confidence: request.sign_confidence,
                    data_tier: input.data_tier,
                    volatility_of_volatility: vov,
                    jump_score: input.jump_score,
                },
                StructurePolicy::default(),
                &mut tracker,
            )
        })
        .transpose()?;
    let variance_permission = evaluate_permission(
        &volatility_state,
        surface.authority,
        structure_state.as_ref(),
        input.observed_at,
        VariancePermissionPolicy::default(),
    )?;
    let strategy_expression = input
        .forecast
        .as_ref()
        .map(|forecast| {
            select_expression(
                &ForecastView {
                    prediction_id: forecast.prediction_id.unwrap_or_else(|| {
                        tasty6_core::PredictionId::derived(&forecast.prediction_key)
                    }),
                    probability_up: forecast.probability_up,
                    expected_absolute_move_fraction: forecast.expected_absolute_move_fraction,
                    accepted: forecast.accepted,
                },
                &volatility_state,
                &variance_permission,
                input.observed_at,
                forecast.directional_threshold,
            )
        })
        .transpose()?;
    let shadow_hedge = input
        .hedge
        .as_ref()
        .map(|hedge| {
            calculate_shadow_hedge(&DeltaHedgeInput {
                source_snapshot_id,
                evaluated_at: input.observed_at,
                futures_symbol: hedge.futures_symbol.clone(),
                portfolio_delta: hedge.portfolio_delta,
                charm_delta_per_day: hedge.charm_delta_per_day,
                projection_seconds: hedge.projection_seconds,
                gamma_dollars: hedge.gamma_dollars,
                annualized_variance: volatility_state.expected_realized_annualized_variance,
                minimum_delta_band: hedge.minimum_delta_band,
                kappa: hedge.kappa,
                futures_delta_per_contract: hedge.futures_delta_per_contract,
                maximum_contracts: hedge.maximum_contracts,
                policy_version: hedge.policy_version.clone(),
            })
        })
        .transpose()?;
    let management_decision = input
        .management
        .as_ref()
        .map(|management| {
            evaluate_volatility_management(
                &VolatilityManagementInput {
                    position_id: management.position_id.clone(),
                    underlying_symbol: input.underlying_symbol.clone(),
                    evaluated_at: input.observed_at,
                    entry_surface_id: management.entry_surface_id,
                    current_surface_id: surface.surface_id,
                    volatility_state_id: volatility_state.volatility_state_id,
                    permission_id: variance_permission.permission_id,
                    exposure: management.exposure,
                    surface_healthy: surface.authority
                        == tasty6_volatility::SurfaceAuthority::HealthyResearch,
                    stress: variance_permission.stress,
                    allow_short_variance: variance_permission.allow_short_variance,
                    allow_long_variance: variance_permission.allow_long_variance,
                    entry_vrp_star: management.entry_vrp_star,
                    current_vrp_star: volatility_state.vrp_star,
                    volatility_of_volatility: volatility_state.volatility_of_volatility,
                    jump_score: volatility_state.jump_score,
                    projected_delta_error: management.projected_delta_error,
                },
                VolatilityManagementPolicy::default(),
            )
        })
        .transpose()?;
    let attribution = input
        .attribution
        .as_ref()
        .map(|value| {
            reconcile_volatility_attribution(&VolAttributionInput {
                trade_id: value.trade_id.clone(),
                evaluated_at: input.observed_at,
                total_pnl_micros: value.total_pnl_micros,
                directional_delta_micros: value.directional_delta_micros,
                gamma_variance_gap_micros: value.gamma_variance_gap_micros,
                vega_surface_micros: value.vega_surface_micros,
                vanna_charm_micros: value.vanna_charm_micros,
                theta_carry_micros: value.theta_carry_micros,
                hedge_pnl_micros: value.hedge_pnl_micros,
                slippage_and_fees_micros: value.slippage_and_fees_micros,
                reconciliation_tolerance_micros: value.reconciliation_tolerance_micros,
                model_version: value.model_version.clone(),
            })
        })
        .transpose()?;
    let config_hash = hash_config(input)?;
    let events = evidence_events(
        input,
        &surface,
        &realized,
        &volatility_state,
        structure_state.as_ref(),
        &variance_permission,
        strategy_expression.as_ref(),
        shadow_hedge.as_ref(),
        management_decision.as_ref(),
        attribution.as_ref(),
        &config_hash,
    )?;
    Ok(ResearchReport {
        schema_version: 1,
        authority: "REPLAY_SHADOW_SIM_ONLY_NO_BROKER_WRITE_AUTHORITY",
        input_config_sha256: config_hash.0,
        surface,
        expected_realized_variance: realized,
        volatility_state,
        structure_state,
        variance_permission,
        strategy_expression,
        shadow_hedge,
        management_decision,
        attribution,
        events,
    })
}

fn matched_implied_variance(expiries: &[ExpirySurface], horizon_seconds: u32) -> Option<f64> {
    let target_years = f64::from(horizon_seconds) / (365.0 * 86_400.0);
    expiries
        .iter()
        .filter_map(|expiry| {
            let parameters = expiry.parameters?;
            let variance = parameters.total_variance(0.0) / expiry.time_years;
            (variance.is_finite() && variance > 0.0)
                .then_some(((expiry.time_years - target_years).abs(), variance))
        })
        .min_by(|left, right| left.0.total_cmp(&right.0))
        .map(|(_, variance)| variance)
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn evidence_events(
    input: &ResearchInput,
    surface: &VolSurfaceSnapshot,
    realized: &ExpectedRealizedVariance,
    volatility: &VolatilityState,
    structure: Option<&StructureState>,
    permission: &VariancePermission,
    expression: Option<&StrategyExpressionDecision>,
    hedge: Option<&HedgeIntent>,
    management: Option<&VolatilityManagementDecision>,
    attribution: Option<&VolAttribution>,
    config_hash: &tasty6_core::ConfigHash,
) -> Result<Vec<EventEnvelope>> {
    let mut payloads = vec![
        ("VOL_SURFACE_SNAPSHOT", serde_json::to_value(surface)?),
        (
            "EXPECTED_REALIZED_VARIANCE",
            serde_json::to_value(realized)?,
        ),
        ("VOLATILITY_STATE", serde_json::to_value(volatility)?),
    ];
    if let Some(value) = structure {
        payloads.push(("STRUCTURE_STATE", serde_json::to_value(value)?));
    }
    payloads.push(("VARIANCE_PERMISSION", serde_json::to_value(permission)?));
    if let Some(value) = expression {
        payloads.push(("STRATEGY_EXPRESSION_DECISION", serde_json::to_value(value)?));
    }
    if let Some(value) = hedge {
        payloads.push(("SHADOW_HEDGE_INTENT", serde_json::to_value(value)?));
    }
    if let Some(value) = management {
        payloads.push((
            "VOLATILITY_MANAGEMENT_DECISION",
            serde_json::to_value(value)?,
        ));
    }
    if let Some(value) = attribution {
        payloads.push(("VOLATILITY_PNL_ATTRIBUTION", serde_json::to_value(value)?));
    }
    let session_id = SessionId::derived(&input.session_key);
    let correlation_id = EventId::derived(&format!(
        "volatility-correlation/{}/{}",
        input.session_key, input.observed_at
    ));
    let mut prior = None;
    let events = payloads
        .into_iter()
        .enumerate()
        .map(|(index, (event_type, payload))| {
            let event_id = EventId::derived(&format!(
                "{}/{}/{}/{}",
                input.session_key, input.observed_at, event_type, index
            ));
            let event = EventEnvelope {
                event_id,
                event_type: event_type.to_owned(),
                schema_version: CURRENT_SCHEMA_VERSION,
                session_id,
                causation_id: prior,
                correlation_id,
                origin: Origin::Derived(DerivedOrigin {
                    producer_component: "tasty6-volatility".to_owned(),
                    producer_sequence: u64::try_from(index + 1).unwrap_or(u64::MAX),
                }),
                decision_timestamp: input.observed_at,
                config_hash: config_hash.clone(),
                code_version: env!("CARGO_PKG_VERSION").to_owned(),
                payload,
            };
            prior = Some(event_id);
            event
        })
        .collect::<Vec<_>>();
    for event in &events {
        event.validate()?;
    }
    Ok(events)
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let temporary = path.with_extension("tmp");
    fs::write(&temporary, bytes)?;
    fs::rename(temporary, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frozen_research_fixture_is_deterministic_and_shadow_only() {
        let input: ResearchInput =
            serde_json::from_str(include_str!("../tests/fixtures/research-input-v1.json")).unwrap();
        let first = run(&input).unwrap();
        let second = run(&input).unwrap();
        assert_eq!(
            serde_json::to_value(&first).unwrap(),
            serde_json::to_value(&second).unwrap()
        );
        assert_eq!(first.events[0].event_type, "VOL_SURFACE_SNAPSHOT");
        assert_eq!(
            first.authority,
            "REPLAY_SHADOW_SIM_ONLY_NO_BROKER_WRITE_AUTHORITY"
        );
        assert!(first.variance_permission.allow_short_variance);
        assert!(first.shadow_hedge.is_some());
        assert!(first.attribution.is_some());
    }

    #[test]
    fn position_context_emits_advisory_without_order_authority() {
        let mut input: ResearchInput =
            serde_json::from_str(include_str!("../tests/fixtures/research-input-v1.json")).unwrap();
        input.management = Some(ManagementRequest {
            position_id: "SIM/variance-1".to_owned(),
            exposure: VarianceExposure::ShortVariance,
            entry_surface_id: tasty6_core::VolSurfaceId::derived("entry-surface"),
            entry_vrp_star: 0.06,
            projected_delta_error: 25.0,
        });
        let report = run(&input).unwrap();
        let decision = report.management_decision.unwrap();
        assert_eq!(
            decision.authority,
            "SHADOW_MANAGEMENT_ADVISORY_NO_ORDER_CAPABILITY"
        );
        assert!(
            report
                .events
                .iter()
                .any(|event| event.event_type == "VOLATILITY_MANAGEMENT_DECISION")
        );
    }
}
