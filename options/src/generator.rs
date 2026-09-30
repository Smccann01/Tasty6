use crate::STRATEGY_PLAYBOOK;
use crate::types::{
    CandidateGenerationResult, CandidateRejection, LegSide, OptionQuote, OptionRight, PriceEffect,
    SpreadCandidate, SpreadGenerationConfig, SpreadKind, SpreadLeg,
};
use std::collections::{BTreeMap, BTreeSet};
use tasty6_core::{CandidateId, PredictionId, SnapshotId};

/// Generates every configured, valid defined-risk structure as one atomic candidate.
///
/// # Errors
///
/// Returns an error when configuration or quote input is invalid, or fixed-point arithmetic
/// overflows. Market-quality failures are recorded as candidate rejections rather than errors.
pub fn generate_spreads(
    prediction_id: PredictionId,
    snapshot_id: SnapshotId,
    quotes: &[OptionQuote],
    config: &SpreadGenerationConfig,
) -> Result<CandidateGenerationResult, GeneratorError> {
    validate_config(config)?;
    for quote in quotes {
        validate_quote(quote)?;
    }

    let mut groups: BTreeMap<(String, String, OptionRight), Vec<&OptionQuote>> = BTreeMap::new();
    for quote in quotes {
        groups
            .entry((
                quote.underlying_symbol.to_ascii_uppercase(),
                quote.expiration.clone(),
                quote.right,
            ))
            .or_default()
            .push(quote);
    }

    let enabled: BTreeSet<_> = config.enabled_kinds.iter().copied().collect();
    let mut candidates = Vec::new();
    let mut rejections = Vec::new();
    for group in groups.values_mut() {
        group.sort_by_key(|quote| (quote.strike_micros, quote.symbol.clone()));
        for lower_index in 0..group.len() {
            for higher_index in (lower_index + 1)..group.len() {
                let lower = group[lower_index];
                let higher = group[higher_index];
                let kinds: &[SpreadKind] = match lower.right {
                    OptionRight::Call => &[SpreadKind::BullCallDebit, SpreadKind::BearCallCredit],
                    OptionRight::Put => &[SpreadKind::BearPutDebit, SpreadKind::BullPutCredit],
                };
                for kind in kinds.iter().filter(|kind| enabled.contains(kind)) {
                    match build_candidate(prediction_id, snapshot_id, *kind, lower, higher, config)?
                    {
                        Ok(candidate) => candidates.push(candidate),
                        Err(reason_codes) => rejections.push(CandidateRejection {
                            kind: *kind,
                            first_symbol: lower.symbol.clone(),
                            second_symbol: higher.symbol.clone(),
                            reason_codes,
                        }),
                    }
                }
            }
        }
    }
    generate_calendars(
        prediction_id,
        snapshot_id,
        quotes,
        config,
        &enabled,
        &mut candidates,
        &mut rejections,
    )?;
    generate_range_structures(
        prediction_id,
        snapshot_id,
        quotes,
        config,
        &enabled,
        &mut candidates,
        &mut rejections,
    )?;
    candidates.sort_by_key(|candidate| {
        (
            candidate.underlying_symbol.clone(),
            candidate.expiration.clone(),
            candidate.kind,
            candidate.long_leg().strike_micros,
            candidate.short_leg().strike_micros,
        )
    });
    let truncated = candidates.len() > config.maximum_candidates;
    if truncated {
        for candidate in &candidates[config.maximum_candidates..] {
            rejections.push(CandidateRejection {
                kind: candidate.kind,
                first_symbol: candidate
                    .legs
                    .first()
                    .map(|leg| leg.symbol.clone())
                    .unwrap_or_default(),
                second_symbol: candidate
                    .legs
                    .get(1)
                    .map(|leg| leg.symbol.clone())
                    .unwrap_or_default(),
                reason_codes: vec!["CANDIDATE_LIMIT_TRUNCATION".to_owned()],
            });
        }
        candidates.truncate(config.maximum_candidates);
    }
    Ok(CandidateGenerationResult {
        candidates,
        rejections,
        truncated,
    })
}

fn build_candidate(
    prediction_id: PredictionId,
    snapshot_id: SnapshotId,
    kind: SpreadKind,
    lower: &OptionQuote,
    higher: &OptionQuote,
    config: &SpreadGenerationConfig,
) -> Result<Result<SpreadCandidate, Vec<String>>, GeneratorError> {
    let terms = match calculate_terms(kind, lower, higher, config)? {
        Ok(terms) => terms,
        Err(reasons) => return Ok(Err(reasons)),
    };
    let (long_quote, short_quote) = if terms.long_is_lower {
        (lower, higher)
    } else {
        (higher, lower)
    };
    let key = format!(
        "{prediction_id}/{snapshot_id}/{kind:?}/{}/{}/{}/{}/{}",
        long_quote.symbol,
        short_quote.symbol,
        terms.entry_price,
        config.generator_version,
        config.cost_policy_version
    );
    Ok(Ok(SpreadCandidate {
        candidate_id: CandidateId::derived(&key),
        prediction_id,
        snapshot_id,
        kind,
        underlying_symbol: lower.underlying_symbol.to_ascii_uppercase(),
        expiration: lower.expiration.clone(),
        multiplier: lower.multiplier,
        legs: vec![
            spread_leg(long_quote, LegSide::Long, 1),
            spread_leg(short_quote, LegSide::Short, 1),
        ],
        price_effect: terms.price_effect,
        entry_price_micros: terms.entry_price,
        opening_cash_per_share_micros: match terms.price_effect {
            PriceEffect::Debit => -terms.entry_price,
            PriceEffect::Credit => terms.entry_price,
        },
        width_micros: terms.width,
        breakeven_micros: terms.breakeven,
        max_loss_micros: terms.max_loss,
        max_profit_micros: terms.max_profit,
        entry_fees_micros: terms.entry_fees,
        exit_fees_micros: terms.exit_fees,
        fill_uncertainty_micros: terms.fill_uncertainty,
        liquidity_score: terms.liquidity,
        generator_version: config.generator_version.clone(),
        cost_policy_version: config.cost_policy_version.clone(),
    }))
}

#[derive(Debug)]
struct CandidateTerms {
    long_is_lower: bool,
    price_effect: PriceEffect,
    entry_price: i64,
    width: i64,
    breakeven: i64,
    max_loss: i64,
    max_profit: i64,
    entry_fees: i64,
    exit_fees: i64,
    fill_uncertainty: i64,
    liquidity: f64,
}

#[allow(clippy::cast_precision_loss, clippy::too_many_lines)]
fn calculate_terms(
    kind: SpreadKind,
    lower: &OptionQuote,
    higher: &OptionQuote,
    config: &SpreadGenerationConfig,
) -> Result<Result<CandidateTerms, Vec<String>>, GeneratorError> {
    let width = higher
        .strike_micros
        .checked_sub(lower.strike_micros)
        .ok_or(GeneratorError::ArithmeticOverflow)?;
    let liquidity = lower.liquidity_score.min(higher.liquidity_score);
    let mut reasons = market_rejection_reasons(lower, higher, width, liquidity, config);

    let (long_is_lower, price_effect, entry_price) = entry_terms(kind, lower, higher);
    if entry_price <= 0 {
        reasons.push("NON_POSITIVE_ENTRY_PRICE".to_owned());
    }
    if entry_price >= width {
        reasons.push("ENTRY_PRICE_NOT_INSIDE_WIDTH".to_owned());
    }
    if template_entry_gates(config) && price_effect == PriceEffect::Credit {
        let short = if long_is_lower { higher } else { lower };
        reasons.extend(credit_template_rejection_reasons(
            kind,
            u32::try_from(lower.days_to_expiration.max(0)).unwrap_or_default(),
            entry_price,
            width,
            short.delta.map(f64::abs),
        ));
    }
    if !reasons.is_empty() {
        return Ok(Err(reasons));
    }

    let multiplier = i64::from(lower.multiplier);
    let entry_fees = config
        .entry_fee_micros_per_leg
        .checked_mul(2)
        .ok_or(GeneratorError::ArithmeticOverflow)?;
    let exit_fees = config
        .exit_fee_micros_per_leg
        .checked_mul(2)
        .ok_or(GeneratorError::ArithmeticOverflow)?;
    let total_fees = entry_fees
        .checked_add(exit_fees)
        .ok_or(GeneratorError::ArithmeticOverflow)?;
    let gross_debit_risk = entry_price
        .checked_mul(multiplier)
        .ok_or(GeneratorError::ArithmeticOverflow)?;
    let gross_credit_risk = width
        .checked_sub(entry_price)
        .and_then(|value| value.checked_mul(multiplier))
        .ok_or(GeneratorError::ArithmeticOverflow)?;
    let (max_loss, max_profit) = match price_effect {
        PriceEffect::Debit => (
            gross_debit_risk
                .checked_add(total_fees)
                .ok_or(GeneratorError::ArithmeticOverflow)?,
            gross_credit_risk
                .checked_sub(total_fees)
                .ok_or(GeneratorError::ArithmeticOverflow)?,
        ),
        PriceEffect::Credit => (
            gross_credit_risk
                .checked_add(total_fees)
                .ok_or(GeneratorError::ArithmeticOverflow)?,
            gross_debit_risk
                .checked_sub(total_fees)
                .ok_or(GeneratorError::ArithmeticOverflow)?,
        ),
    };
    if max_loss > config.maximum_loss_micros {
        return Ok(Err(vec!["MAX_LOSS_ABOVE_LIMIT".to_owned()]));
    }
    if max_profit <= 0 {
        return Ok(Err(vec!["NON_POSITIVE_AFTER_COST_MAX_PROFIT".to_owned()]));
    }
    let breakeven = match kind {
        SpreadKind::BullCallDebit | SpreadKind::BearCallCredit => lower
            .strike_micros
            .checked_add(entry_price)
            .ok_or(GeneratorError::ArithmeticOverflow)?,
        SpreadKind::BearPutDebit | SpreadKind::BullPutCredit => higher
            .strike_micros
            .checked_sub(entry_price)
            .ok_or(GeneratorError::ArithmeticOverflow)?,
        SpreadKind::CallCalendarDebit
        | SpreadKind::PutCalendarDebit
        | SpreadKind::IronCondor
        | SpreadKind::IronButterfly
        | SpreadKind::CallButterfly
        | SpreadKind::PutButterfly => lower.strike_micros,
    };
    let fill_uncertainty = (lower.ask_micros - lower.bid_micros)
        .checked_add(higher.ask_micros - higher.bid_micros)
        .and_then(|value| value.checked_mul(multiplier))
        .map(|value| value / 2)
        .ok_or(GeneratorError::ArithmeticOverflow)?;
    Ok(Ok(CandidateTerms {
        long_is_lower,
        price_effect,
        entry_price,
        width,
        breakeven,
        max_loss,
        max_profit,
        entry_fees,
        exit_fees,
        fill_uncertainty,
        liquidity,
    }))
}

fn generate_calendars(
    prediction_id: PredictionId,
    snapshot_id: SnapshotId,
    quotes: &[OptionQuote],
    config: &SpreadGenerationConfig,
    enabled: &BTreeSet<SpreadKind>,
    candidates: &mut Vec<SpreadCandidate>,
    rejections: &mut Vec<CandidateRejection>,
) -> Result<(), GeneratorError> {
    let mut by_strike: BTreeMap<(String, OptionRight, i64), Vec<&OptionQuote>> = BTreeMap::new();
    for quote in quotes {
        by_strike
            .entry((
                quote.underlying_symbol.to_ascii_uppercase(),
                quote.right,
                quote.strike_micros,
            ))
            .or_default()
            .push(quote);
    }
    for group in by_strike.values_mut() {
        group.sort_by_key(|quote| quote.expiration.clone());
        if group.len() < 2 {
            continue;
        }
        let near = group[0];
        let far = group[1];
        if near.expiration == far.expiration {
            continue;
        }
        let kind = match near.right {
            OptionRight::Call => SpreadKind::CallCalendarDebit,
            OptionRight::Put => SpreadKind::PutCalendarDebit,
        };
        if !enabled.contains(&kind) {
            continue;
        }
        match build_calendar(prediction_id, snapshot_id, kind, near, far, config)? {
            Ok(candidate) => candidates.push(candidate),
            Err(reason_codes) => rejections.push(CandidateRejection {
                kind,
                first_symbol: far.symbol.clone(),
                second_symbol: near.symbol.clone(),
                reason_codes,
            }),
        }
    }
    Ok(())
}

#[allow(clippy::unnecessary_wraps)]
fn build_calendar(
    prediction_id: PredictionId,
    snapshot_id: SnapshotId,
    kind: SpreadKind,
    near: &OptionQuote,
    far: &OptionQuote,
    config: &SpreadGenerationConfig,
) -> Result<Result<SpreadCandidate, Vec<String>>, GeneratorError> {
    let mut reasons = Vec::new();
    if near.multiplier != far.multiplier {
        reasons.push("MULTIPLIER_MISMATCH".to_owned());
    }
    let liquidity = near.liquidity_score.min(far.liquidity_score);
    if near.ask_micros - near.bid_micros > config.maximum_leg_quote_width_micros
        || far.ask_micros - far.bid_micros > config.maximum_leg_quote_width_micros
    {
        reasons.push("LEG_QUOTE_TOO_WIDE".to_owned());
    }
    if liquidity < config.minimum_liquidity_score {
        reasons.push("LIQUIDITY_BELOW_LIMIT".to_owned());
    }
    let debit = far.ask_micros.saturating_sub(near.bid_micros);
    if debit <= 0 {
        reasons.push("NON_POSITIVE_ENTRY_PRICE".to_owned());
    }
    if !reasons.is_empty() {
        return Ok(Err(reasons));
    }
    let multiplier = i64::from(near.multiplier);
    let entry_fees = config.entry_fee_micros_per_leg.saturating_mul(2);
    let exit_fees = config.exit_fee_micros_per_leg.saturating_mul(2);
    let total_fees = entry_fees.saturating_add(exit_fees);
    let max_loss = debit.saturating_mul(multiplier).saturating_add(total_fees);
    if max_loss > config.maximum_loss_micros {
        return Ok(Err(vec!["MAX_LOSS_ABOVE_LIMIT".to_owned()]));
    }
    let max_profit = debit.saturating_mul(multiplier).saturating_sub(total_fees);
    if max_profit <= 0 {
        return Ok(Err(vec!["NON_POSITIVE_AFTER_COST_MAX_PROFIT".to_owned()]));
    }
    let key = format!(
        "{prediction_id}/{snapshot_id}/{kind:?}/{}/{}/{}/{}/{}",
        far.symbol, near.symbol, debit, config.generator_version, config.cost_policy_version
    );
    Ok(Ok(SpreadCandidate {
        candidate_id: CandidateId::derived(&key),
        prediction_id,
        snapshot_id,
        kind,
        underlying_symbol: near.underlying_symbol.to_ascii_uppercase(),
        expiration: far.expiration.clone(),
        multiplier: near.multiplier,
        legs: vec![
            spread_leg(far, LegSide::Long, 1),
            spread_leg(near, LegSide::Short, 1),
        ],
        price_effect: PriceEffect::Debit,
        entry_price_micros: debit,
        opening_cash_per_share_micros: -debit,
        width_micros: debit,
        breakeven_micros: near.strike_micros,
        max_loss_micros: max_loss,
        max_profit_micros: max_profit,
        entry_fees_micros: entry_fees,
        exit_fees_micros: exit_fees,
        fill_uncertainty_micros: ((far.ask_micros - far.bid_micros)
            + (near.ask_micros - near.bid_micros))
            .saturating_mul(multiplier)
            / 2,
        liquidity_score: liquidity,
        generator_version: config.generator_version.clone(),
        cost_policy_version: config.cost_policy_version.clone(),
    }))
}

fn entry_terms(
    kind: SpreadKind,
    lower: &OptionQuote,
    higher: &OptionQuote,
) -> (bool, PriceEffect, i64) {
    match kind {
        SpreadKind::BullCallDebit => (
            true,
            PriceEffect::Debit,
            lower.ask_micros - higher.bid_micros,
        ),
        SpreadKind::BearPutDebit => (
            false,
            PriceEffect::Debit,
            higher.ask_micros - lower.bid_micros,
        ),
        SpreadKind::BullPutCredit => (
            true,
            PriceEffect::Credit,
            higher.bid_micros - lower.ask_micros,
        ),
        SpreadKind::BearCallCredit => (
            false,
            PriceEffect::Credit,
            lower.bid_micros - higher.ask_micros,
        ),
        SpreadKind::CallCalendarDebit
        | SpreadKind::PutCalendarDebit
        | SpreadKind::IronCondor
        | SpreadKind::IronButterfly
        | SpreadKind::CallButterfly
        | SpreadKind::PutButterfly => (false, PriceEffect::Debit, 0),
    }
}

fn market_rejection_reasons(
    lower: &OptionQuote,
    higher: &OptionQuote,
    width: i64,
    liquidity: f64,
    config: &SpreadGenerationConfig,
) -> Vec<String> {
    let mut reasons = Vec::new();
    if lower.multiplier != higher.multiplier {
        reasons.push("MULTIPLIER_MISMATCH".to_owned());
    }
    if width > config.maximum_width_micros {
        reasons.push("WIDTH_ABOVE_LIMIT".to_owned());
    }
    if lower.ask_micros - lower.bid_micros > config.maximum_leg_quote_width_micros
        || higher.ask_micros - higher.bid_micros > config.maximum_leg_quote_width_micros
    {
        reasons.push("LEG_QUOTE_TOO_WIDE".to_owned());
    }
    if liquidity < config.minimum_liquidity_score {
        reasons.push("LIQUIDITY_BELOW_LIMIT".to_owned());
    }
    reasons
}

fn spread_leg(quote: &OptionQuote, side: LegSide, quantity: u32) -> SpreadLeg {
    SpreadLeg {
        symbol: quote.symbol.clone(),
        side,
        right: quote.right,
        strike_micros: quote.strike_micros,
        quantity,
    }
}

fn generate_range_structures(
    prediction_id: PredictionId,
    snapshot_id: SnapshotId,
    quotes: &[OptionQuote],
    config: &SpreadGenerationConfig,
    enabled: &BTreeSet<SpreadKind>,
    candidates: &mut Vec<SpreadCandidate>,
    rejections: &mut Vec<CandidateRejection>,
) -> Result<(), GeneratorError> {
    let wants_iron =
        enabled.contains(&SpreadKind::IronCondor) || enabled.contains(&SpreadKind::IronButterfly);
    let wants_fly =
        enabled.contains(&SpreadKind::CallButterfly) || enabled.contains(&SpreadKind::PutButterfly);
    if !wants_iron && !wants_fly {
        return Ok(());
    }
    let mut groups: BTreeMap<(String, String), Vec<&OptionQuote>> = BTreeMap::new();
    for quote in quotes {
        groups
            .entry((
                quote.underlying_symbol.to_ascii_uppercase(),
                quote.expiration.clone(),
            ))
            .or_default()
            .push(quote);
    }
    for ((underlying, expiration), group) in &groups {
        let spot = config.underlying_price_micros.or_else(|| infer_spot(group));
        let Some(spot) = spot else {
            continue;
        };
        if enabled.contains(&SpreadKind::IronCondor) {
            push_built(
                build_iron_condor(
                    prediction_id,
                    snapshot_id,
                    underlying,
                    expiration,
                    group,
                    spot,
                    config,
                )?,
                SpreadKind::IronCondor,
                candidates,
                rejections,
            );
        }
        if enabled.contains(&SpreadKind::IronButterfly) {
            push_built(
                build_iron_butterfly(
                    prediction_id,
                    snapshot_id,
                    underlying,
                    expiration,
                    group,
                    spot,
                    config,
                )?,
                SpreadKind::IronButterfly,
                candidates,
                rejections,
            );
        }
        if enabled.contains(&SpreadKind::CallButterfly) {
            push_built(
                build_long_butterfly(
                    prediction_id,
                    snapshot_id,
                    SpreadKind::CallButterfly,
                    OptionRight::Call,
                    underlying,
                    expiration,
                    group,
                    spot,
                    config,
                )?,
                SpreadKind::CallButterfly,
                candidates,
                rejections,
            );
        }
        if enabled.contains(&SpreadKind::PutButterfly) {
            push_built(
                build_long_butterfly(
                    prediction_id,
                    snapshot_id,
                    SpreadKind::PutButterfly,
                    OptionRight::Put,
                    underlying,
                    expiration,
                    group,
                    spot,
                    config,
                )?,
                SpreadKind::PutButterfly,
                candidates,
                rejections,
            );
        }
    }
    Ok(())
}

fn push_built(
    built: Result<SpreadCandidate, Vec<String>>,
    kind: SpreadKind,
    candidates: &mut Vec<SpreadCandidate>,
    rejections: &mut Vec<CandidateRejection>,
) {
    match built {
        Ok(candidate) => candidates.push(candidate),
        Err(reason_codes) => rejections.push(CandidateRejection {
            kind,
            first_symbol: String::new(),
            second_symbol: String::new(),
            reason_codes,
        }),
    }
}

fn infer_spot(quotes: &[&OptionQuote]) -> Option<i64> {
    let mut best: Option<(u64, i64)> = None;
    let mut by_strike: BTreeMap<i64, (Option<&OptionQuote>, Option<&OptionQuote>)> =
        BTreeMap::new();
    for quote in quotes {
        let entry = by_strike.entry(quote.strike_micros).or_default();
        match quote.right {
            OptionRight::Call => entry.0 = Some(*quote),
            OptionRight::Put => entry.1 = Some(*quote),
        }
    }
    for (strike, (call, put)) in by_strike {
        let (Some(call), Some(put)) = (call, put) else {
            continue;
        };
        let call_mid = i64::midpoint(call.bid_micros, call.ask_micros);
        let put_mid = i64::midpoint(put.bid_micros, put.ask_micros);
        let gap = call_mid.abs_diff(put_mid);
        if best.is_none_or(|(best_gap, _)| gap < best_gap) {
            best = Some((gap, strike));
        }
    }
    best.map(|(_, strike)| strike)
}

fn quotes_for<'a>(group: &'a [&'a OptionQuote], right: OptionRight) -> Vec<&'a OptionQuote> {
    let mut selected = group
        .iter()
        .copied()
        .filter(|quote| quote.right == right)
        .collect::<Vec<_>>();
    selected.sort_by_key(|quote| (quote.strike_micros, quote.symbol.clone()));
    selected
}

fn pick_below<'a>(quotes: &'a [&'a OptionQuote], ceiling: i64) -> Option<&'a OptionQuote> {
    quotes
        .iter()
        .copied()
        .rev()
        .find(|quote| quote.strike_micros < ceiling)
}

fn pick_above<'a>(quotes: &'a [&'a OptionQuote], floor: i64) -> Option<&'a OptionQuote> {
    quotes
        .iter()
        .copied()
        .find(|quote| quote.strike_micros > floor)
}

fn pick_nearest<'a>(quotes: &'a [&'a OptionQuote], spot: i64) -> Option<&'a OptionQuote> {
    quotes
        .iter()
        .copied()
        .min_by_key(|quote| (quote.strike_micros - spot).unsigned_abs())
}

fn template_entry_gates(config: &SpreadGenerationConfig) -> bool {
    config.generator_version.contains("live_") || config.generator_version.contains("structure")
}

fn short_delta_band_for_dte(kind: SpreadKind, days_to_expiration: u32) -> Option<(f64, f64)> {
    let template = STRATEGY_PLAYBOOK
        .templates_for_kind_and_dte(kind, days_to_expiration)
        .into_iter()
        .filter(|template| {
            template
                .entry_spec
                .as_ref()
                .and_then(|spec| spec.short_delta.as_ref())
                .is_some()
        })
        .min_by_key(|template| {
            let dte_width = template
                .entry_spec
                .as_ref()
                .and_then(|spec| spec.dte.as_ref())
                .map_or(u32::MAX, |window| {
                    let minimum = window.first().copied().unwrap_or_default();
                    let maximum = window.get(1).copied().unwrap_or(minimum);
                    maximum.saturating_sub(minimum)
                });
            (dte_width, template.engine_kinds.len())
        })?;
    let band = template.entry_spec.as_ref()?.short_delta.as_ref()?;
    let minimum = *band.first()?;
    let maximum = band.get(1).copied().unwrap_or(minimum);
    Some((minimum.min(maximum), minimum.max(maximum)))
}

#[allow(clippy::cast_precision_loss)]
fn credit_template_rejection_reasons(
    kind: SpreadKind,
    days_to_expiration: u32,
    entry_price: i64,
    width: i64,
    short_delta: Option<f64>,
) -> Vec<String> {
    let templates = STRATEGY_PLAYBOOK.templates_for_kind_and_dte(kind, days_to_expiration);
    if templates.is_empty() {
        return Vec::new();
    }
    let credit_fraction = (width > 0).then(|| entry_price as f64 / width as f64);
    let checks = templates
        .iter()
        .map(|template| {
            let spec = template.entry_spec.as_ref();
            let delta_passes = spec
                .and_then(|entry| entry.short_delta.as_ref())
                .zip(short_delta)
                .is_none_or(|(band, delta)| {
                    let minimum = band.first().copied().unwrap_or_default();
                    let maximum = band.get(1).copied().unwrap_or(minimum);
                    (minimum.min(maximum)..=minimum.max(maximum)).contains(&delta)
                });
            let credit_passes = spec
                .and_then(|entry| entry.credit_over_width)
                .zip(credit_fraction)
                .is_none_or(|(minimum, fraction)| fraction >= minimum);
            (delta_passes, credit_passes)
        })
        .collect::<Vec<_>>();
    if checks.iter().any(|(delta, credit)| *delta && *credit) {
        return Vec::new();
    }
    let mut reasons = Vec::new();
    if !checks.iter().any(|(delta, _)| *delta) {
        reasons.push("SHORT_DELTA_OUTSIDE_TEMPLATE".to_owned());
    }
    if !checks.iter().any(|(_, credit)| *credit) {
        reasons.push("CREDIT_FRACTION_BELOW_TEMPLATE".to_owned());
    }
    if reasons.is_empty() {
        reasons.push("CREDIT_TEMPLATE_COMBINATION_MISMATCH".to_owned());
    }
    reasons
}

#[allow(clippy::cast_precision_loss)]
fn pick_short_delta<'a>(
    quotes: &'a [&'a OptionQuote],
    spot: i64,
    below_spot: bool,
    band: Option<(f64, f64)>,
) -> Option<&'a OptionQuote> {
    let (lo, hi) = band?;
    let mid = f64::midpoint(lo, hi);
    quotes
        .iter()
        .copied()
        .filter(|quote| {
            if below_spot {
                quote.strike_micros < spot
            } else {
                quote.strike_micros > spot
            }
        })
        .filter_map(|quote| {
            let delta = quote.delta?.abs();
            (delta >= lo && delta <= hi).then_some((quote, (delta - mid).abs()))
        })
        .min_by(|left, right| left.1.total_cmp(&right.1))
        .map(|(quote, _)| quote)
}

#[allow(clippy::too_many_arguments, clippy::unnecessary_wraps)]
fn build_iron_condor(
    prediction_id: PredictionId,
    snapshot_id: SnapshotId,
    underlying: &str,
    expiration: &str,
    group: &[&OptionQuote],
    spot: i64,
    config: &SpreadGenerationConfig,
) -> Result<Result<SpreadCandidate, Vec<String>>, GeneratorError> {
    let puts = quotes_for(group, OptionRight::Put);
    let calls = quotes_for(group, OptionRight::Call);
    let days_to_expiration = group.first().map_or(0, |quote| {
        u32::try_from(quote.days_to_expiration.max(0)).unwrap_or_default()
    });
    let band = short_delta_band_for_dte(SpreadKind::IronCondor, days_to_expiration);
    let Some(short_put) =
        pick_short_delta(&puts, spot, true, band).or_else(|| pick_below(&puts, spot))
    else {
        return Ok(Err(vec!["IRON_CONDOR_SHORT_PUT_MISSING".to_owned()]));
    };
    let Some(long_put) = pick_below(&puts, short_put.strike_micros) else {
        return Ok(Err(vec!["IRON_CONDOR_LONG_PUT_MISSING".to_owned()]));
    };
    let Some(short_call) =
        pick_short_delta(&calls, spot, false, band).or_else(|| pick_above(&calls, spot))
    else {
        return Ok(Err(vec!["IRON_CONDOR_SHORT_CALL_MISSING".to_owned()]));
    };
    let Some(long_call) = pick_above(&calls, short_call.strike_micros) else {
        return Ok(Err(vec!["IRON_CONDOR_LONG_CALL_MISSING".to_owned()]));
    };
    finish_iron(
        prediction_id,
        snapshot_id,
        SpreadKind::IronCondor,
        underlying,
        expiration,
        long_put,
        short_put,
        short_call,
        long_call,
        config,
    )
}

#[allow(clippy::too_many_arguments, clippy::unnecessary_wraps)]
fn build_iron_butterfly(
    prediction_id: PredictionId,
    snapshot_id: SnapshotId,
    underlying: &str,
    expiration: &str,
    group: &[&OptionQuote],
    spot: i64,
    config: &SpreadGenerationConfig,
) -> Result<Result<SpreadCandidate, Vec<String>>, GeneratorError> {
    let puts = quotes_for(group, OptionRight::Put);
    let calls = quotes_for(group, OptionRight::Call);
    let Some(short_put) = pick_nearest(&puts, spot) else {
        return Ok(Err(vec!["IRON_BUTTERFLY_SHORT_PUT_MISSING".to_owned()]));
    };
    let Some(short_call) = pick_nearest(&calls, spot) else {
        return Ok(Err(vec!["IRON_BUTTERFLY_SHORT_CALL_MISSING".to_owned()]));
    };
    let Some(long_put) = pick_below(&puts, short_put.strike_micros) else {
        return Ok(Err(vec!["IRON_BUTTERFLY_LONG_PUT_MISSING".to_owned()]));
    };
    let Some(long_call) = pick_above(&calls, short_call.strike_micros) else {
        return Ok(Err(vec!["IRON_BUTTERFLY_LONG_CALL_MISSING".to_owned()]));
    };
    finish_iron(
        prediction_id,
        snapshot_id,
        SpreadKind::IronButterfly,
        underlying,
        expiration,
        long_put,
        short_put,
        short_call,
        long_call,
        config,
    )
}

#[allow(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    clippy::unnecessary_wraps
)]
#[allow(clippy::cast_precision_loss)]
fn finish_iron(
    prediction_id: PredictionId,
    snapshot_id: SnapshotId,
    kind: SpreadKind,
    underlying: &str,
    expiration: &str,
    long_put: &OptionQuote,
    short_put: &OptionQuote,
    short_call: &OptionQuote,
    long_call: &OptionQuote,
    config: &SpreadGenerationConfig,
) -> Result<Result<SpreadCandidate, Vec<String>>, GeneratorError> {
    let put_width = short_put
        .strike_micros
        .saturating_sub(long_put.strike_micros);
    let call_width = long_call
        .strike_micros
        .saturating_sub(short_call.strike_micros);
    let width = put_width.max(call_width);
    let mut reasons = Vec::new();
    for quote in [long_put, short_put, short_call, long_call] {
        if quote.ask_micros - quote.bid_micros > config.maximum_leg_quote_width_micros {
            reasons.push("LEG_QUOTE_TOO_WIDE".to_owned());
            break;
        }
    }
    if put_width <= 0 || call_width <= 0 {
        reasons.push("NON_POSITIVE_WING_WIDTH".to_owned());
    }
    if width > config.maximum_width_micros {
        reasons.push("WIDTH_ABOVE_LIMIT".to_owned());
    }
    if long_put.multiplier != short_put.multiplier
        || short_put.multiplier != short_call.multiplier
        || short_call.multiplier != long_call.multiplier
    {
        reasons.push("MULTIPLIER_MISMATCH".to_owned());
    }
    let liquidity = long_put
        .liquidity_score
        .min(short_put.liquidity_score)
        .min(short_call.liquidity_score)
        .min(long_call.liquidity_score);
    if liquidity < config.minimum_liquidity_score {
        reasons.push("LIQUIDITY_BELOW_LIMIT".to_owned());
    }
    let put_credit = short_put.bid_micros.saturating_sub(long_put.ask_micros);
    let call_credit = short_call.bid_micros.saturating_sub(long_call.ask_micros);
    let credit = put_credit.saturating_add(call_credit);
    if credit <= 0 {
        reasons.push("NON_POSITIVE_ENTRY_PRICE".to_owned());
    }
    if credit >= width {
        reasons.push("ENTRY_PRICE_NOT_INSIDE_WIDTH".to_owned());
    }
    if template_entry_gates(config) {
        reasons.extend(credit_template_rejection_reasons(
            kind,
            u32::try_from(long_put.days_to_expiration.max(0)).unwrap_or_default(),
            credit,
            width,
            None,
        ));
    }
    if !reasons.is_empty() {
        return Ok(Err(reasons));
    }
    let multiplier = i64::from(long_put.multiplier);
    let entry_fees = config.entry_fee_micros_per_leg.saturating_mul(4);
    let exit_fees = config.exit_fee_micros_per_leg.saturating_mul(4);
    let total_fees = entry_fees.saturating_add(exit_fees);
    let max_loss = width
        .saturating_sub(credit)
        .saturating_mul(multiplier)
        .saturating_add(total_fees);
    if max_loss > config.maximum_loss_micros {
        return Ok(Err(vec!["MAX_LOSS_ABOVE_LIMIT".to_owned()]));
    }
    let max_profit = credit.saturating_mul(multiplier).saturating_sub(total_fees);
    if max_profit <= 0 {
        return Ok(Err(vec!["NON_POSITIVE_AFTER_COST_MAX_PROFIT".to_owned()]));
    }
    let fill_uncertainty = [
        long_put.ask_micros - long_put.bid_micros,
        short_put.ask_micros - short_put.bid_micros,
        short_call.ask_micros - short_call.bid_micros,
        long_call.ask_micros - long_call.bid_micros,
    ]
    .into_iter()
    .sum::<i64>()
    .saturating_mul(multiplier)
        / 2;
    let key = format!(
        "{prediction_id}/{snapshot_id}/{kind:?}/{}/{}/{}/{}/{credit}/{}/{}",
        long_put.symbol,
        short_put.symbol,
        short_call.symbol,
        long_call.symbol,
        config.generator_version,
        config.cost_policy_version
    );
    Ok(Ok(SpreadCandidate {
        candidate_id: CandidateId::derived(&key),
        prediction_id,
        snapshot_id,
        kind,
        underlying_symbol: underlying.to_owned(),
        expiration: expiration.to_owned(),
        multiplier: long_put.multiplier,
        legs: vec![
            spread_leg(long_put, LegSide::Long, 1),
            spread_leg(short_put, LegSide::Short, 1),
            spread_leg(short_call, LegSide::Short, 1),
            spread_leg(long_call, LegSide::Long, 1),
        ],
        price_effect: PriceEffect::Credit,
        entry_price_micros: credit,
        opening_cash_per_share_micros: credit,
        width_micros: width,
        breakeven_micros: short_put.strike_micros.saturating_sub(credit),
        max_loss_micros: max_loss,
        max_profit_micros: max_profit,
        entry_fees_micros: entry_fees,
        exit_fees_micros: exit_fees,
        fill_uncertainty_micros: fill_uncertainty,
        liquidity_score: liquidity,
        generator_version: config.generator_version.clone(),
        cost_policy_version: config.cost_policy_version.clone(),
    }))
}

#[allow(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    clippy::unnecessary_wraps
)]
fn build_long_butterfly(
    prediction_id: PredictionId,
    snapshot_id: SnapshotId,
    kind: SpreadKind,
    right: OptionRight,
    underlying: &str,
    expiration: &str,
    group: &[&OptionQuote],
    spot: i64,
    config: &SpreadGenerationConfig,
) -> Result<Result<SpreadCandidate, Vec<String>>, GeneratorError> {
    let quotes = quotes_for(group, right);
    let Some(short) = pick_nearest(&quotes, spot) else {
        return Ok(Err(vec!["BUTTERFLY_BODY_MISSING".to_owned()]));
    };
    let Some(long_low) = pick_below(&quotes, short.strike_micros) else {
        return Ok(Err(vec!["BUTTERFLY_LOWER_WING_MISSING".to_owned()]));
    };
    let low_width = short.strike_micros.saturating_sub(long_low.strike_micros);
    let Some(long_high) = quotes
        .iter()
        .copied()
        .find(|quote| quote.strike_micros == short.strike_micros.saturating_add(low_width))
    else {
        return Ok(Err(vec!["BUTTERFLY_UNEQUAL_WINGS".to_owned()]));
    };
    let mut reasons = Vec::new();
    for quote in [long_low, short, long_high] {
        if quote.ask_micros - quote.bid_micros > config.maximum_leg_quote_width_micros {
            reasons.push("LEG_QUOTE_TOO_WIDE".to_owned());
            break;
        }
    }
    if low_width <= 0 || low_width > config.maximum_width_micros {
        reasons.push("WIDTH_ABOVE_LIMIT".to_owned());
    }
    if long_low.multiplier != short.multiplier || short.multiplier != long_high.multiplier {
        reasons.push("MULTIPLIER_MISMATCH".to_owned());
    }
    let liquidity = long_low
        .liquidity_score
        .min(short.liquidity_score)
        .min(long_high.liquidity_score);
    if liquidity < config.minimum_liquidity_score {
        reasons.push("LIQUIDITY_BELOW_LIMIT".to_owned());
    }
    let debit = long_low
        .ask_micros
        .saturating_add(long_high.ask_micros)
        .saturating_sub(short.bid_micros.saturating_mul(2));
    if debit <= 0 {
        reasons.push("NON_POSITIVE_ENTRY_PRICE".to_owned());
    }
    if debit >= low_width {
        reasons.push("ENTRY_PRICE_NOT_INSIDE_WIDTH".to_owned());
    }
    if !reasons.is_empty() {
        return Ok(Err(reasons));
    }
    let multiplier = i64::from(short.multiplier);
    let entry_fees = config.entry_fee_micros_per_leg.saturating_mul(4);
    let exit_fees = config.exit_fee_micros_per_leg.saturating_mul(4);
    let total_fees = entry_fees.saturating_add(exit_fees);
    let max_loss = debit.saturating_mul(multiplier).saturating_add(total_fees);
    if max_loss > config.maximum_loss_micros {
        return Ok(Err(vec!["MAX_LOSS_ABOVE_LIMIT".to_owned()]));
    }
    let max_profit = low_width
        .saturating_sub(debit)
        .saturating_mul(multiplier)
        .saturating_sub(total_fees);
    if max_profit <= 0 {
        return Ok(Err(vec!["NON_POSITIVE_AFTER_COST_MAX_PROFIT".to_owned()]));
    }
    let fill_uncertainty = [
        long_low.ask_micros - long_low.bid_micros,
        short.ask_micros - short.bid_micros,
        long_high.ask_micros - long_high.bid_micros,
    ]
    .into_iter()
    .sum::<i64>()
    .saturating_mul(multiplier)
        / 2;
    let key = format!(
        "{prediction_id}/{snapshot_id}/{kind:?}/{}/{}/{}/{debit}/{}/{}",
        long_low.symbol,
        short.symbol,
        long_high.symbol,
        config.generator_version,
        config.cost_policy_version
    );
    Ok(Ok(SpreadCandidate {
        candidate_id: CandidateId::derived(&key),
        prediction_id,
        snapshot_id,
        kind,
        underlying_symbol: underlying.to_owned(),
        expiration: expiration.to_owned(),
        multiplier: short.multiplier,
        legs: vec![
            spread_leg(long_low, LegSide::Long, 1),
            spread_leg(short, LegSide::Short, 2),
            spread_leg(long_high, LegSide::Long, 1),
        ],
        price_effect: PriceEffect::Debit,
        entry_price_micros: debit,
        opening_cash_per_share_micros: -debit,
        width_micros: low_width,
        breakeven_micros: long_low.strike_micros.saturating_add(debit),
        max_loss_micros: max_loss,
        max_profit_micros: max_profit,
        entry_fees_micros: entry_fees,
        exit_fees_micros: exit_fees,
        fill_uncertainty_micros: fill_uncertainty,
        liquidity_score: liquidity,
        generator_version: config.generator_version.clone(),
        cost_policy_version: config.cost_policy_version.clone(),
    }))
}

fn validate_config(config: &SpreadGenerationConfig) -> Result<(), GeneratorError> {
    let kinds: BTreeSet<_> = config.enabled_kinds.iter().collect();
    if config.enabled_kinds.is_empty()
        || kinds.len() != config.enabled_kinds.len()
        || config.maximum_width_micros <= 0
        || config.maximum_loss_micros <= 0
        || config.maximum_leg_quote_width_micros <= 0
        || !config.minimum_liquidity_score.is_finite()
        || !(0.0..=100.0).contains(&config.minimum_liquidity_score)
        || config.entry_fee_micros_per_leg < 0
        || config.exit_fee_micros_per_leg < 0
        || config.maximum_candidates == 0
        || config.generator_version.trim().is_empty()
        || config.cost_policy_version.trim().is_empty()
    {
        return Err(GeneratorError::InvalidConfig);
    }
    Ok(())
}

fn validate_quote(quote: &OptionQuote) -> Result<(), GeneratorError> {
    if quote.symbol.trim().is_empty()
        || quote.underlying_symbol.trim().is_empty()
        || quote.expiration.trim().is_empty()
        || quote.days_to_expiration < 0
        || quote.strike_micros <= 0
        || quote.bid_micros < 0
        || quote.ask_micros < quote.bid_micros
        || quote.multiplier == 0
        || !quote.liquidity_score.is_finite()
        || !(0.0..=100.0).contains(&quote.liquidity_score)
    {
        return Err(GeneratorError::InvalidQuote(quote.symbol.clone()));
    }
    Ok(())
}

#[derive(Debug, thiserror::Error, Eq, PartialEq)]
pub enum GeneratorError {
    #[error("spread generation configuration is invalid")]
    InvalidConfig,
    #[error("option quote is invalid: {0}")]
    InvalidQuote(String),
    #[error("fixed-point spread arithmetic overflowed")]
    ArithmeticOverflow,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_dte_credit_template_is_evaluated_as_a_complete_alternative() {
        assert!(
            credit_template_rejection_reasons(
                SpreadKind::BullPutCredit,
                0,
                150_000,
                1_000_000,
                Some(0.10),
            )
            .is_empty()
        );
        assert!(
            credit_template_rejection_reasons(
                SpreadKind::BullPutCredit,
                3,
                150_000,
                1_000_000,
                Some(0.10),
            )
            .contains(&"SHORT_DELTA_OUTSIDE_TEMPLATE".to_owned())
        );
    }

    #[test]
    fn template_constraints_cannot_be_mixed_across_rows() {
        let reasons = credit_template_rejection_reasons(
            SpreadKind::BullPutCredit,
            0,
            150_000,
            1_000_000,
            Some(0.30),
        );
        assert_eq!(reasons, vec!["CREDIT_TEMPLATE_COMBINATION_MISMATCH"]);
    }
}
