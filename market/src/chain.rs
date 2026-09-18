use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EquityOption {
    pub active: bool,
    #[serde(rename = "days-to-expiration")]
    pub days_to_expiration: i32,
    #[serde(rename = "expiration-date")]
    pub expiration_date: NaiveDate,
    #[serde(rename = "is-closing-only", default)]
    pub is_closing_only: bool,
    #[serde(rename = "option-chain-type")]
    pub option_chain_type: String,
    #[serde(rename = "option-type")]
    pub option_type: String,
    #[serde(rename = "streamer-symbol")]
    pub streamer_symbol: String,
    #[serde(rename = "strike-price")]
    pub strike_price: String,
    pub symbol: String,
    #[serde(rename = "underlying-symbol")]
    pub underlying_symbol: String,
}

#[derive(Deserialize)]
struct ChainResponse {
    data: ChainData,
}

#[derive(Deserialize)]
struct ChainData {
    items: Vec<EquityOption>,
}

/// Parses the documented tastytrade detailed-chain response.
///
/// # Errors
///
/// Returns an error without embedding the source payload.
pub fn parse_chain(body: &[u8]) -> Result<Vec<EquityOption>, ChainError> {
    serde_json::from_slice::<ChainResponse>(body)
        .map(|response| response.data.items)
        .map_err(|_| ChainError::InvalidResponse)
}

/// Selects a balanced, deterministic bounded set from the nearest active expiration.
/// Contracts are ordered by distance from the supplied reference price, then strike and side.
#[must_use]
pub fn select_bounded_chain(
    chain: &[EquityOption],
    reference_price: Option<f64>,
    maximum: usize,
) -> Vec<EquityOption> {
    select_bounded_chain_with_minimum_dte(chain, reference_price, maximum, 0)
}

/// Selects a deterministic bounded chain while enforcing a session-aware minimum DTE.
#[must_use]
pub fn select_bounded_chain_with_minimum_dte(
    chain: &[EquityOption],
    reference_price: Option<f64>,
    maximum: usize,
    minimum_days_to_expiration: i32,
) -> Vec<EquityOption> {
    if maximum == 0 {
        return Vec::new();
    }
    let earliest = chain
        .iter()
        .filter(|item| eligible(item) && item.days_to_expiration >= minimum_days_to_expiration)
        .map(|item| item.expiration_date)
        .min();
    let Some(earliest) = earliest else {
        return Vec::new();
    };
    let mut candidates = chain
        .iter()
        .filter(|item| {
            eligible(item)
                && item.days_to_expiration >= minimum_days_to_expiration
                && item.expiration_date == earliest
        })
        .cloned()
        .collect::<Vec<_>>();
    candidates.sort_by(|left, right| compare_contracts(left, right, reference_price));
    candidates.truncate(maximum);
    candidates
}

fn eligible(item: &EquityOption) -> bool {
    item.active
        && !item.is_closing_only
        && item.days_to_expiration >= 0
        && item.option_chain_type == "Standard"
        && matches!(item.option_type.as_str(), "C" | "P")
        && !item.streamer_symbol.trim().is_empty()
}

fn compare_contracts(
    left: &EquityOption,
    right: &EquityOption,
    reference_price: Option<f64>,
) -> Ordering {
    let left_strike = left.strike_price.parse::<f64>().unwrap_or(f64::INFINITY);
    let right_strike = right.strike_price.parse::<f64>().unwrap_or(f64::INFINITY);
    let left_distance = reference_price.map_or(left_strike, |price| (left_strike - price).abs());
    let right_distance = reference_price.map_or(right_strike, |price| (right_strike - price).abs());
    left_distance
        .total_cmp(&right_distance)
        .then_with(|| left_strike.total_cmp(&right_strike))
        .then_with(|| left.option_type.cmp(&right.option_type))
        .then_with(|| left.streamer_symbol.cmp(&right.streamer_symbol))
}

#[derive(Debug, thiserror::Error, Eq, PartialEq)]
pub enum ChainError {
    #[error("option-chain response did not match the documented contract")]
    InvalidResponse,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn option(expiration: &str, strike: &str, side: &str) -> EquityOption {
        EquityOption {
            active: true,
            days_to_expiration: 3,
            expiration_date: NaiveDate::parse_from_str(expiration, "%Y-%m-%d").unwrap(),
            is_closing_only: false,
            option_chain_type: "Standard".to_owned(),
            option_type: side.to_owned(),
            streamer_symbol: format!(".SPY-{expiration}-{side}-{strike}"),
            strike_price: strike.to_owned(),
            symbol: format!("SPY-{expiration}-{side}-{strike}"),
            underlying_symbol: "SPY".to_owned(),
        }
    }

    #[test]
    fn selection_is_bounded_nearest_and_deterministic() {
        let chain = vec![
            option("2026-09-18", "700", "P"),
            option("2026-09-17", "660", "P"),
            option("2026-09-17", "650", "P"),
            option("2026-09-17", "650", "C"),
            option("2026-09-17", "640", "C"),
        ];
        let selected = select_bounded_chain(&chain, Some(650.0), 3);
        assert_eq!(selected.len(), 3);
        assert!(
            selected
                .iter()
                .all(|item| item.expiration_date.to_string() == "2026-09-17")
        );
        assert_eq!(selected[0].option_type, "C");
        assert_eq!(selected[1].option_type, "P");
        assert_eq!(selected[2].strike_price, "640");
    }

    #[test]
    fn parser_rejects_unrecognized_contract_without_echoing_payload() {
        let secret_like = br#"{"access_token":"must-not-leak"}"#;
        let error = parse_chain(secret_like).unwrap_err().to_string();
        assert!(!error.contains("must-not-leak"));
    }

    #[test]
    fn closed_session_selection_excludes_zero_dte_contracts() {
        let mut expiring = option("2026-09-16", "650", "C");
        expiring.days_to_expiration = 0;
        let later = option("2026-09-17", "650", "C");
        let selected =
            select_bounded_chain_with_minimum_dte(&[expiring, later.clone()], Some(650.0), 4, 1);
        assert_eq!(selected, vec![later]);
    }
}
