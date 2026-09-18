//! Isolated tastytrade broker-write adapter. No research, replay, simulation, or shadow binary
//! depends on this type.

use crate::{TastyCredentials, TastyEnvironment};
use chrono::{DateTime, Utc};
use reqwest::StatusCode;
use reqwest::blocking::Client;
use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tasty6_core::canonical_json;
use tasty6_platform::{
    BrokerSubmissionReceipt, BrokerWriteAdapter, DryRunResult, LiveOrderIntent, PlatformError,
};

const USER_AGENT: &str = "tasty6-live-gateway/0.1.0";

/// Broker reconciliation evidence collected before accepting any new live submission.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct BrokerReconciliation {
    pub open_orders_known: bool,
    pub positions_known: bool,
    pub balances_known: bool,
    pub open_orders_sha256: String,
    pub positions_sha256: String,
    pub balances_sha256: String,
    pub live_order_count: u64,
    pub position_count: u64,
    pub captured_at: DateTime<Utc>,
}

impl BrokerReconciliation {
    #[must_use]
    pub const fn healthy(&self) -> bool {
        self.open_orders_known && self.positions_known && self.balances_known
    }

    #[must_use]
    pub fn same_account_state(&self, expected: &Self) -> bool {
        self.healthy()
            && expected.healthy()
            && self.open_orders_sha256 == expected.open_orders_sha256
            && self.positions_sha256 == expected.positions_sha256
            && self.balances_sha256 == expected.balances_sha256
    }
}

/// Sanitized read-only position evidence; account identifiers never leave the broker adapter.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BrokerPositionSnapshot {
    pub symbol: String,
    pub instrument_type: String,
    pub quantity: f64,
    pub quantity_direction: String,
    pub average_open_price: f64,
    pub mark_price: Option<f64>,
    pub multiplier: f64,
    pub opened_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// The only Tasty 6 client type that exposes order-submission endpoints.
pub struct TastyBrokerWriteClient {
    http: Client,
    environment: TastyEnvironment,
    access_token: SecretString,
    account_number: SecretString,
}

impl TastyBrokerWriteClient {
    /// Authenticates a dedicated broker-write client from environment-scoped credentials.
    ///
    /// # Errors
    ///
    /// Returns a sanitized construction, transport, status, or response-contract error.
    pub fn authenticate(
        environment: TastyEnvironment,
        credentials: &TastyCredentials,
    ) -> Result<Self, LiveBrokerError> {
        let http = Client::builder()
            .user_agent(USER_AGENT)
            .https_only(true)
            .build()
            .map_err(|_| LiveBrokerError::ClientConstruction)?;
        let response = http
            .post(format!("{}/oauth/token", environment.api_base_url()))
            .form(&[
                ("grant_type", "refresh_token"),
                ("refresh_token", credentials.refresh_token.expose_secret()),
                ("client_secret", credentials.client_secret.expose_secret()),
            ])
            .send()
            .map_err(|_| LiveBrokerError::Transport("oauth"))?;
        require_status(response.status(), "oauth", StatusCode::OK)?;
        let body: OAuthResponse = response
            .json()
            .map_err(|_| LiveBrokerError::InvalidResponse("oauth"))?;
        if body.access_token.trim().is_empty() || body.expires_in <= 0 {
            return Err(LiveBrokerError::InvalidResponse("oauth"));
        }
        Ok(Self {
            http,
            environment,
            access_token: body.access_token.into(),
            account_number: credentials.account_number.clone(),
        })
    }

    /// Fetches open orders, positions, and balances before the gateway may become ready.
    ///
    /// # Errors
    ///
    /// Returns a sanitized error if any broker truth endpoint is unavailable or malformed.
    pub fn reconcile(&self) -> Result<BrokerReconciliation, LiveBrokerError> {
        let account = self.account_number.expose_secret();
        let paths = [
            format!("/accounts/{account}/orders/live"),
            format!("/accounts/{account}/positions"),
            format!("/accounts/{account}/balances"),
        ];
        let mut known = [false; 3];
        let mut hashes = [String::new(), String::new(), String::new()];
        let mut counts = [0_u64; 3];
        for (index, path) in paths.iter().enumerate() {
            let response = self
                .http
                .get(format!("{}{path}", self.environment.api_base_url()))
                .bearer_auth(self.access_token.expose_secret())
                .send()
                .map_err(|_| LiveBrokerError::Transport("reconciliation"))?;
            if !response.status().is_success() {
                return Err(LiveBrokerError::HttpStatus {
                    endpoint: "reconciliation",
                    status: response.status().as_u16(),
                });
            }
            let body: Value = response
                .json()
                .map_err(|_| LiveBrokerError::InvalidResponse("reconciliation"))?;
            let data = body
                .get("data")
                .ok_or(LiveBrokerError::InvalidResponse("reconciliation"))?;
            known[index] = true;
            counts[index] = data
                .get("items")
                .and_then(Value::as_array)
                .map_or(1, |items| u64::try_from(items.len()).unwrap_or(u64::MAX));
            hashes[index] = hex::encode(Sha256::digest(
                canonical_json(data)
                    .map_err(|_| LiveBrokerError::InvalidResponse("reconciliation"))?,
            ));
        }
        Ok(BrokerReconciliation {
            open_orders_known: known[0],
            positions_known: known[1],
            balances_known: known[2],
            open_orders_sha256: hashes[0].clone(),
            positions_sha256: hashes[1].clone(),
            balances_sha256: hashes[2].clone(),
            live_order_count: counts[0],
            position_count: counts[1],
            captured_at: Utc::now(),
        })
    }

    /// Fetches sanitized open-position evidence for a read-only operating projection.
    ///
    /// # Errors
    ///
    /// Returns a sanitized endpoint or response-contract error.
    pub fn positions(&self) -> Result<Vec<BrokerPositionSnapshot>, LiveBrokerError> {
        let account = self.account_number.expose_secret();
        let response = self
            .http
            .get(format!(
                "{}/accounts/{account}/positions?include-marks=true",
                self.environment.api_base_url()
            ))
            .bearer_auth(self.access_token.expose_secret())
            .send()
            .map_err(|_| LiveBrokerError::Transport("positions"))?;
        if !response.status().is_success() {
            return Err(LiveBrokerError::HttpStatus {
                endpoint: "positions",
                status: response.status().as_u16(),
            });
        }
        let body: Value = response
            .json()
            .map_err(|_| LiveBrokerError::InvalidResponse("positions"))?;
        let items = body
            .pointer("/data/items")
            .and_then(Value::as_array)
            .ok_or(LiveBrokerError::InvalidResponse("positions"))?;
        items.iter().map(parse_position).collect()
    }

    fn post_order(&self, suffix: &str, body: &Value) -> Result<Value, LiveBrokerError> {
        let account = self.account_number.expose_secret();
        let endpoint = format!(
            "{}/accounts/{account}/orders{suffix}",
            self.environment.api_base_url()
        );
        let response = self
            .http
            .post(endpoint)
            .bearer_auth(self.access_token.expose_secret())
            .json(body)
            .send()
            .map_err(|_| LiveBrokerError::Transport("order"))?;
        let status = response.status();
        if !status.is_success() {
            return Err(LiveBrokerError::HttpStatus {
                endpoint: "order",
                status: status.as_u16(),
            });
        }
        response
            .json()
            .map_err(|_| LiveBrokerError::InvalidResponse("order"))
    }
}

fn parse_position(value: &Value) -> Result<BrokerPositionSnapshot, LiveBrokerError> {
    let text = |key: &str| {
        value
            .get(key)
            .and_then(Value::as_str)
            .filter(|item| !item.trim().is_empty())
            .ok_or(LiveBrokerError::InvalidResponse("positions"))
    };
    let decimal = |key: &str| {
        value
            .get(key)
            .and_then(|item| {
                item.as_str()
                    .and_then(|text| text.parse::<f64>().ok())
                    .or_else(|| item.as_f64())
            })
            .filter(|item| item.is_finite())
            .ok_or(LiveBrokerError::InvalidResponse("positions"))
    };
    let timestamp = |key: &str| {
        text(key).and_then(|item| {
            DateTime::parse_from_rfc3339(item)
                .map(|time| time.with_timezone(&Utc))
                .map_err(|_| LiveBrokerError::InvalidResponse("positions"))
        })
    };
    let mark_price = value
        .get("mark")
        .or_else(|| value.get("mark-price"))
        .and_then(|item| {
            item.as_str()
                .and_then(|text| text.parse::<f64>().ok())
                .or_else(|| item.as_f64())
        })
        .filter(|item| item.is_finite());
    Ok(BrokerPositionSnapshot {
        symbol: text("symbol")?.to_owned(),
        instrument_type: text("instrument-type")?.to_owned(),
        quantity: decimal("quantity")?,
        quantity_direction: text("quantity-direction")?.to_owned(),
        average_open_price: decimal("average-open-price")?,
        mark_price,
        multiplier: decimal("multiplier")?,
        opened_at: timestamp("created-at")?,
        updated_at: timestamp("updated-at")?,
    })
}

impl BrokerWriteAdapter for TastyBrokerWriteClient {
    fn dry_run(&mut self, order: &LiveOrderIntent) -> Result<DryRunResult, PlatformError> {
        validate_order_body(&order.order_body)?;
        let response = self
            .post_order("/dry-run", &order.order_body)
            .map_err(|_| PlatformError::BrokerAdapter("DRY_RUN_FAILED"))?;
        let data = response
            .get("data")
            .ok_or(PlatformError::BrokerAdapter("DRY_RUN_CONTRACT"))?;
        let errors_empty = data
            .get("errors")
            .and_then(Value::as_array)
            .is_none_or(Vec::is_empty);
        let warnings_empty = data
            .get("warnings")
            .and_then(Value::as_array)
            .is_none_or(Vec::is_empty);
        Ok(DryRunResult {
            accepted: errors_empty && warnings_empty,
            exact_order_fingerprint: order.fingerprint()?,
            reason: (!(errors_empty && warnings_empty))
                .then(|| "BROKER_PREFLIGHT_ERRORS_OR_WARNINGS".to_owned()),
        })
    }

    fn submit(
        &mut self,
        order: &LiveOrderIntent,
        submission_attempt_id: &str,
    ) -> Result<BrokerSubmissionReceipt, PlatformError> {
        validate_order_body(&order.order_body)?;
        let external = order
            .order_body
            .get("external-identifier")
            .and_then(Value::as_str);
        if external != Some(submission_attempt_id) {
            return Err(PlatformError::BrokerAdapter(
                "EXTERNAL_IDENTIFIER_MUST_MATCH_ATTEMPT",
            ));
        }
        let response = self.post_order("", &order.order_body).map_err(|_| {
            PlatformError::BrokerAdapter("SUBMISSION_FAILED_RECONCILE_BEFORE_RETRY")
        })?;
        let order_id = response
            .pointer("/data/order/id")
            .and_then(|value| {
                value
                    .as_str()
                    .map(str::to_owned)
                    .or_else(|| value.as_i64().map(|number| number.to_string()))
            })
            .ok_or(PlatformError::BrokerAdapter("SUBMISSION_RESPONSE_CONTRACT"))?;
        Ok(BrokerSubmissionReceipt {
            broker_order_id: order_id,
            accepted_at: Utc::now(),
        })
    }
}

fn validate_order_body(body: &Value) -> Result<(), PlatformError> {
    let object = body
        .as_object()
        .ok_or(PlatformError::BrokerAdapter("ORDER_BODY_NOT_OBJECT"))?;
    let required = [
        "order-type",
        "time-in-force",
        "price-effect",
        "external-identifier",
        "legs",
    ];
    if required.iter().any(|key| !object.contains_key(*key))
        || object
            .get("external-identifier")
            .and_then(Value::as_str)
            .is_none_or(str::is_empty)
    {
        return Err(PlatformError::BrokerAdapter("ORDER_BODY_CONTRACT"));
    }
    let legs = object
        .get("legs")
        .and_then(Value::as_array)
        .ok_or(PlatformError::BrokerAdapter("ORDER_BODY_CONTRACT"))?;
    if legs.len() != 2 || object.contains_key("orders") {
        return Err(PlatformError::BrokerAdapter(
            "DEFINED_RISK_VERTICAL_MUST_BE_ONE_TWO_LEG_ORDER",
        ));
    }
    let parsed = legs
        .iter()
        .map(|leg| {
            let leg = leg
                .as_object()
                .ok_or(PlatformError::BrokerAdapter("ORDER_LEG_CONTRACT"))?;
            let action = leg
                .get("action")
                .and_then(Value::as_str)
                .ok_or(PlatformError::BrokerAdapter("ORDER_LEG_CONTRACT"))?;
            let symbol = leg
                .get("symbol")
                .and_then(Value::as_str)
                .filter(|value| !value.trim().is_empty())
                .ok_or(PlatformError::BrokerAdapter("ORDER_LEG_CONTRACT"))?;
            let instrument_type = leg
                .get("instrument-type")
                .and_then(Value::as_str)
                .ok_or(PlatformError::BrokerAdapter("ORDER_LEG_CONTRACT"))?;
            let quantity = leg
                .get("quantity")
                .and_then(|value| {
                    value
                        .as_u64()
                        .or_else(|| value.as_str().and_then(|text| text.parse().ok()))
                })
                .filter(|value| *value > 0)
                .ok_or(PlatformError::BrokerAdapter("ORDER_LEG_CONTRACT"))?;
            Ok((action, symbol, instrument_type, quantity))
        })
        .collect::<Result<Vec<_>, PlatformError>>()?;
    let actions = parsed
        .iter()
        .map(|row| row.0)
        .collect::<std::collections::BTreeSet<_>>();
    if actions != std::collections::BTreeSet::from(["Buy to Open", "Sell to Open"])
        || parsed[0].1 == parsed[1].1
        || parsed[0].2 != "Equity Option"
        || parsed[1].2 != "Equity Option"
        || parsed[0].3 != parsed[1].3
    {
        return Err(PlatformError::BrokerAdapter(
            "DEFINED_RISK_VERTICAL_LEGS_INVALID",
        ));
    }
    Ok(())
}

fn require_status(
    actual: StatusCode,
    endpoint: &'static str,
    expected: StatusCode,
) -> Result<(), LiveBrokerError> {
    if actual == expected {
        Ok(())
    } else {
        Err(LiveBrokerError::HttpStatus {
            endpoint,
            status: actual.as_u16(),
        })
    }
}

#[derive(Deserialize)]
struct OAuthResponse {
    access_token: String,
    expires_in: i64,
}

#[derive(Debug, thiserror::Error, Eq, PartialEq)]
pub enum LiveBrokerError {
    #[error("could not construct the HTTPS broker-write client")]
    ClientConstruction,
    #[error("transport failed for live broker endpoint {0}")]
    Transport(&'static str),
    #[error("live broker endpoint {endpoint} returned HTTP {status}")]
    HttpStatus { endpoint: &'static str, status: u16 },
    #[error("response from live broker endpoint {0} failed its contract")]
    InvalidResponse(&'static str),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_order_requires_external_identifier_and_legs() {
        assert!(validate_order_body(&serde_json::json!({})).is_err());
        assert!(
            validate_order_body(&serde_json::json!({
                "order-type": "Limit",
                "time-in-force": "Day",
                "price-effect": "Debit",
                "external-identifier": "attempt-1",
                "legs": [
                    {"action": "Buy to Open", "symbol": ".SPY-C760", "instrument-type": "Equity Option", "quantity": 1},
                    {"action": "Sell to Open", "symbol": ".SPY-C765", "instrument-type": "Equity Option", "quantity": 1}
                ]
            }))
            .is_ok()
        );
    }

    #[test]
    fn live_vertical_rejects_one_leg_and_leg_by_leg_containers() {
        let base = serde_json::json!({
            "order-type": "Limit",
            "time-in-force": "Day",
            "price-effect": "Debit",
            "external-identifier": "attempt-1",
            "legs": [{"action": "Buy to Open", "symbol": ".SPY-C760", "instrument-type": "Equity Option", "quantity": 1}]
        });
        assert!(matches!(
            validate_order_body(&base),
            Err(PlatformError::BrokerAdapter(
                "DEFINED_RISK_VERTICAL_MUST_BE_ONE_TWO_LEG_ORDER"
            ))
        ));
        let mut split = base;
        split["orders"] = serde_json::json!([{}, {}]);
        assert!(validate_order_body(&split).is_err());
    }

    #[test]
    fn broker_position_parser_preserves_direction_prices_multiplier_and_time() {
        let position = parse_position(&serde_json::json!({
            "symbol": ".SPY260918C760",
            "instrument-type": "Equity Option",
            "quantity": "2.0",
            "quantity-direction": "Short",
            "average-open-price": "1.25",
            "mark": "1.10",
            "multiplier": 100,
            "created-at": "2026-09-16T14:00:00Z",
            "updated-at": "2026-09-16T14:01:00Z"
        }))
        .unwrap();
        assert_eq!(position.symbol, ".SPY260918C760");
        assert!((position.quantity - 2.0).abs() < f64::EPSILON);
        assert_eq!(position.quantity_direction, "Short");
        assert_eq!(position.mark_price, Some(1.10));
        assert!((position.multiplier - 100.0).abs() < f64::EPSILON);
    }
}
