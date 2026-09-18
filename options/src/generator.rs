use crate::types::{
    CandidateGenerationResult, CandidateRejection, LegSide, OptionQuote, OptionRight, PriceEffect,
    SpreadCandidate, SpreadGenerationConfig, SpreadKind, SpreadLeg,
};
use std::collections::{BTreeMap, BTreeSet};
use tasty6_core::{CandidateId, PredictionId, SnapshotId};

/// Generates every configured, valid two-leg vertical as one atomic candidate.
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
    candidates.sort_by_key(|candidate| {
        (
            candidate.underlying_symbol.clone(),
            candidate.expiration.clone(),
            candidate.kind,
            candidate.long_leg.strike_micros,
            candidate.short_leg.strike_micros,
        )
    });
    let truncated = candidates.len() > config.maximum_candidates;
    if truncated {
        for candidate in &candidates[config.maximum_candidates..] {
            rejections.push(CandidateRejection {
                kind: candidate.kind,
                first_symbol: candidate.long_leg.symbol.clone(),
                second_symbol: candidate.short_leg.symbol.clone(),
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
        long_leg: spread_leg(long_quote, LegSide::Long),
        short_leg: spread_leg(short_quote, LegSide::Short),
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

fn spread_leg(quote: &OptionQuote, side: LegSide) -> SpreadLeg {
    SpreadLeg {
        symbol: quote.symbol.clone(),
        side,
        right: quote.right,
        strike_micros: quote.strike_micros,
        quantity: 1,
    }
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
