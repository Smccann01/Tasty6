use crate::{TastyCredentials, TastyEnvironment};
use chrono::{DateTime, Duration, Utc};
use reqwest::{Client, StatusCode};
use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};
use serde_json::Value;

const USER_AGENT: &str = "tasty6-recorder/0.1.0";

#[derive(Clone, Debug)]
pub struct AccessToken {
    value: SecretString,
    expires_at: DateTime<Utc>,
}

impl AccessToken {
    #[must_use]
    pub fn expires_at(&self) -> DateTime<Utc> {
        self.expires_at
    }

    pub(crate) fn expose(&self) -> &str {
        self.value.expose_secret()
    }
}

#[derive(Clone, Debug)]
pub struct QuoteToken {
    value: SecretString,
    pub dxlink_url: String,
    pub expires_at: Option<DateTime<Utc>>,
    pub level: String,
}

impl QuoteToken {
    pub(crate) fn expose(&self) -> &str {
        self.value.expose_secret()
    }
}

#[derive(Clone, Debug)]
pub struct PublicResponse {
    pub endpoint: &'static str,
    pub received_at: DateTime<Utc>,
    pub body: Vec<u8>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EquitySessionInfo {
    pub state: String,
    pub open_at: DateTime<Utc>,
    pub close_at: DateTime<Utc>,
    /// DXLink stale-reconnect window. For a closed, overnight-eligible equity this spans
    /// the previous extended close through the next session start, not the next regular open.
    pub feed_activity_start: DateTime<Utc>,
    pub feed_activity_end: DateTime<Utc>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EquityTradingInfo {
    pub streamer_symbol: String,
    pub overnight_trading_permitted: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[allow(clippy::struct_excessive_bools)]
pub struct ActiveEquityInfo {
    pub symbol: String,
    pub streamer_symbol: String,
    pub active: bool,
    pub illiquid: bool,
    pub options_closing_only: bool,
    pub index: bool,
    pub etf: bool,
}

#[derive(Clone)]
pub struct ReadOnlyTastyClient {
    http: Client,
    environment: TastyEnvironment,
}

impl ReadOnlyTastyClient {
    /// Creates an HTTP client exposing only authentication and read-only market endpoints.
    ///
    /// # Errors
    ///
    /// Returns a sanitized error if the TLS HTTP client cannot be constructed.
    pub fn new(environment: TastyEnvironment) -> Result<Self, TastyApiError> {
        let http = Client::builder()
            .user_agent(USER_AGENT)
            .https_only(true)
            .build()
            .map_err(|_| TastyApiError::ClientConstruction)?;
        Ok(Self { http, environment })
    }

    /// Mints an in-memory OAuth access token using a refresh grant.
    ///
    /// # Errors
    ///
    /// Returns a sanitized status or response-contract error. Response bodies are never retained.
    pub async fn authenticate(
        &self,
        credentials: &TastyCredentials,
    ) -> Result<AccessToken, TastyApiError> {
        let endpoint = format!("{}/oauth/token", self.environment.api_base_url());
        let form = [
            ("grant_type", "refresh_token"),
            ("refresh_token", credentials.refresh_token.expose_secret()),
            ("client_secret", credentials.client_secret.expose_secret()),
        ];
        let response = self
            .http
            .post(endpoint)
            .form(&form)
            .send()
            .await
            .map_err(|_| TastyApiError::Transport("oauth"))?;
        ensure_success(response.status(), "oauth")?;
        let body: OAuthResponse = response
            .json()
            .await
            .map_err(|_| TastyApiError::InvalidResponse("oauth"))?;
        if body.access_token.trim().is_empty() || body.expires_in <= 0 {
            return Err(TastyApiError::InvalidResponse("oauth"));
        }
        Ok(AccessToken {
            value: body.access_token.into(),
            expires_at: Utc::now() + Duration::seconds(body.expires_in),
        })
    }

    /// Retrieves a `DXLink` token. The returned token remains an in-memory secret.
    ///
    /// # Errors
    ///
    /// Returns a sanitized status or response-contract error.
    pub async fn quote_token(&self, token: &AccessToken) -> Result<QuoteToken, TastyApiError> {
        let response = self
            .authorized_get(token, "/api-quote-tokens", "quote-token")
            .await?;
        let body: QuoteTokenResponse = response
            .json()
            .await
            .map_err(|_| TastyApiError::InvalidResponse("quote-token"))?;
        if body.data.token.trim().is_empty()
            || !body.data.dxlink_url.starts_with("wss://")
            || body.data.level.trim().is_empty()
        {
            return Err(TastyApiError::InvalidResponse("quote-token"));
        }
        Ok(QuoteToken {
            value: body.data.token.into(),
            dxlink_url: body.data.dxlink_url,
            expires_at: body.data.expires_at,
            level: body.data.level,
        })
    }

    /// Retrieves the detailed option chain as recordable public/reference bytes.
    ///
    /// # Errors
    ///
    /// Returns a sanitized status or transport error.
    pub async fn option_chain(
        &self,
        token: &AccessToken,
        symbol: &str,
    ) -> Result<PublicResponse, TastyApiError> {
        validate_symbol(symbol)?;
        let path = format!("/option-chains/{symbol}");
        self.public_bytes(token, &path, "option-chain").await
    }

    /// Retrieves the current equity-session state as recordable reference bytes.
    ///
    /// # Errors
    ///
    /// Returns a sanitized status or transport error.
    pub async fn equity_session(
        &self,
        token: &AccessToken,
    ) -> Result<PublicResponse, TastyApiError> {
        self.public_bytes(
            token,
            "/market-time/equities/sessions/current",
            "equity-session",
        )
        .await
    }

    /// Retrieves equity metadata needed to determine overnight eligibility and the `DXLink` symbol.
    ///
    /// # Errors
    ///
    /// Returns a sanitized status or transport error.
    pub async fn equity_instrument(
        &self,
        token: &AccessToken,
        symbol: &str,
    ) -> Result<PublicResponse, TastyApiError> {
        validate_symbol(symbol)?;
        let path = format!("/instruments/equities/{symbol}");
        self.public_bytes(token, &path, "equity-instrument").await
    }

    /// Retrieves one bounded page of active equity metadata for discovery-universe validation.
    /// This endpoint is read-only and does not expose account or order capabilities.
    ///
    /// # Errors
    ///
    /// Returns a sanitized error when pagination is outside the broker-tested bounds.
    pub async fn active_equities(
        &self,
        token: &AccessToken,
        per_page: usize,
        page_offset: usize,
    ) -> Result<PublicResponse, TastyApiError> {
        if per_page == 0 || per_page > 2_000 || page_offset > 100_000 {
            return Err(TastyApiError::InvalidPagination);
        }
        let path =
            format!("/instruments/equities/active?per-page={per_page}&page-offset={page_offset}");
        self.public_bytes(token, &path, "active-equities").await
    }

    /// Retrieves a current underlying quote as recordable market-data bytes.
    ///
    /// # Errors
    ///
    /// Returns a sanitized status or transport error.
    pub async fn underlying_quote(
        &self,
        token: &AccessToken,
        symbol: &str,
    ) -> Result<PublicResponse, TastyApiError> {
        validate_symbol(symbol)?;
        let endpoint = format!("{}/market-data/by-type", self.environment.api_base_url());
        let response = self
            .http
            .get(endpoint)
            .bearer_auth(token.expose())
            .query(&[("equity[]", symbol)])
            .send()
            .await
            .map_err(|_| TastyApiError::Transport("underlying-quote"))?;
        ensure_success(response.status(), "underlying-quote")?;
        let received_at = Utc::now();
        let body = response
            .bytes()
            .await
            .map_err(|_| TastyApiError::Transport("underlying-quote"))?
            .to_vec();
        Ok(PublicResponse {
            endpoint: "underlying-quote",
            received_at,
            body,
        })
    }

    /// Retrieves a current index quote (VIX, SPX) as recordable market-data bytes.
    ///
    /// # Errors
    ///
    /// Returns a sanitized status or transport error.
    pub async fn index_quote(
        &self,
        token: &AccessToken,
        symbol: &str,
    ) -> Result<PublicResponse, TastyApiError> {
        validate_symbol(symbol)?;
        let endpoint = format!("{}/market-data/by-type", self.environment.api_base_url());
        let response = self
            .http
            .get(endpoint)
            .bearer_auth(token.expose())
            .query(&[("index[]", symbol)])
            .send()
            .await
            .map_err(|_| TastyApiError::Transport("index-quote"))?;
        ensure_success(response.status(), "index-quote")?;
        let received_at = Utc::now();
        let body = response
            .bytes()
            .await
            .map_err(|_| TastyApiError::Transport("index-quote"))?
            .to_vec();
        Ok(PublicResponse {
            endpoint: "index-quote",
            received_at,
            body,
        })
    }

    /// Retrieves volatility, liquidity, and earnings metrics for the requested underlyings.
    ///
    /// # Errors
    ///
    /// Returns a sanitized status or transport error. At most 100 symbols are accepted.
    pub async fn market_metrics(
        &self,
        token: &AccessToken,
        symbols: &[String],
    ) -> Result<PublicResponse, TastyApiError> {
        if symbols.is_empty() || symbols.len() > 100 {
            return Err(TastyApiError::InvalidPagination);
        }
        for symbol in symbols {
            validate_symbol(symbol)?;
        }
        let joined = symbols.join(",");
        let response = self
            .http
            .get(format!(
                "{}/market-metrics",
                self.environment.api_base_url()
            ))
            .bearer_auth(token.expose())
            .query(&[("symbols", joined.as_str())])
            .send()
            .await
            .map_err(|_| TastyApiError::Transport("market-metrics"))?;
        ensure_success(response.status(), "market-metrics")?;
        let received_at = Utc::now();
        let body = response
            .bytes()
            .await
            .map_err(|_| TastyApiError::Transport("market-metrics"))?
            .to_vec();
        Ok(PublicResponse {
            endpoint: "market-metrics",
            received_at,
            body,
        })
    }

    async fn public_bytes(
        &self,
        token: &AccessToken,
        path: &str,
        endpoint_name: &'static str,
    ) -> Result<PublicResponse, TastyApiError> {
        let response = self.authorized_get(token, path, endpoint_name).await?;
        let received_at = Utc::now();
        let body = response
            .bytes()
            .await
            .map_err(|_| TastyApiError::Transport(endpoint_name))?
            .to_vec();
        Ok(PublicResponse {
            endpoint: endpoint_name,
            received_at,
            body,
        })
    }

    async fn authorized_get(
        &self,
        token: &AccessToken,
        path: &str,
        endpoint_name: &'static str,
    ) -> Result<reqwest::Response, TastyApiError> {
        let response = self
            .http
            .get(format!("{}{path}", self.environment.api_base_url()))
            .bearer_auth(token.expose())
            .send()
            .await
            .map_err(|_| TastyApiError::Transport(endpoint_name))?;
        ensure_success(response.status(), endpoint_name)?;
        Ok(response)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketMetric {
    pub symbol: String,
    pub iv_rank: Option<f64>,
    pub implied_volatility: Option<f64>,
    pub historical_volatility_30d: Option<f64>,
    pub iv_minus_hv: Option<f64>,
    pub iv_5d_change: Option<f64>,
    pub liquidity_rating: Option<f64>,
    pub next_earnings: Option<chrono::NaiveDate>,
}

/// Parses `/market-metrics` into IV rank (0–100), IV−HV, liquidity rating, and next earnings.
///
/// # Errors
///
/// Returns a sanitized contract error. Response bodies are never retained in the error.
pub fn parse_market_metrics(body: &[u8]) -> Result<Vec<MarketMetric>, TastyApiError> {
    let response: MarketMetricsResponse = serde_json::from_slice(body)
        .map_err(|_| TastyApiError::InvalidResponse("market-metrics"))?;
    let mut metrics = Vec::with_capacity(response.data.items.len());
    for item in response.data.items {
        let Some(symbol) = item.get("symbol").and_then(Value::as_str) else {
            continue;
        };
        if validate_symbol(symbol).is_err() {
            continue;
        }
        let iv_rank = json_ratio_as_percent(item.get("tw-implied-volatility-index-rank"))
            .or_else(|| json_ratio_as_percent(item.get("implied-volatility-index-rank")))
            .or_else(|| json_ratio_as_percent(item.get("implied-volatility-rank")))
            .or_else(|| json_ratio_as_percent(item.get("tos-implied-volatility-index-rank")));
        let implied_volatility = json_number(item.get("implied-volatility-index"))
            .or_else(|| json_number(item.get("implied-volatility-30-day")));
        let historical_volatility_30d = json_number(item.get("historical-volatility-30-day"));
        let iv_minus_hv = json_number(item.get("iv-hv-30-day-difference")).or(
            match (implied_volatility, historical_volatility_30d) {
                (Some(iv), Some(hv)) => Some(iv - hv),
                _ => None,
            },
        );
        let iv_5d_change = json_number(item.get("implied-volatility-index-5-day-change"));
        let liquidity_rating = json_number(item.get("liquidity-rating"));
        let next_earnings = item
            .get("earnings")
            .and_then(Value::as_object)
            .and_then(|earnings| earnings.get("expected-report-date"))
            .and_then(Value::as_str)
            .and_then(|value| chrono::NaiveDate::parse_from_str(value, "%Y-%m-%d").ok());
        metrics.push(MarketMetric {
            symbol: symbol.to_ascii_uppercase(),
            iv_rank,
            implied_volatility,
            historical_volatility_30d,
            iv_minus_hv,
            iv_5d_change,
            liquidity_rating,
            next_earnings,
        });
    }
    Ok(metrics)
}

fn json_number(value: Option<&Value>) -> Option<f64> {
    let value = value?;
    value
        .as_f64()
        .or_else(|| value.as_str().and_then(|item| item.parse().ok()))
        .or_else(|| {
            value.as_i64().and_then(|item| {
                let converted = f64::from(i32::try_from(item).ok()?);
                converted.is_finite().then_some(converted)
            })
        })
        .filter(|item| item.is_finite())
}

fn json_ratio_as_percent(value: Option<&Value>) -> Option<f64> {
    let raw = json_number(value)?;
    if (0.0..=1.5).contains(&raw) {
        Some(raw * 100.0)
    } else {
        Some(raw)
    }
}

/// Extracts a finite positive reference price from a documented market-data response.
///
/// # Errors
///
/// Returns an error without embedding the response payload.
pub fn parse_reference_price(body: &[u8]) -> Result<f64, TastyApiError> {
    let response: MarketDataResponse =
        serde_json::from_slice(body).map_err(|_| TastyApiError::InvalidResponse("market-data"))?;
    let item = response
        .data
        .items
        .first()
        .ok_or(TastyApiError::InvalidResponse("market-data"))?;
    for candidate in [&item.last_ext, &item.mark, &item.last, &item.mid] {
        if let Some(value) = candidate.as_deref().and_then(parse_decimal)
            && value.is_finite()
            && value > 0.0
        {
            return Ok(value);
        }
    }
    if let (Some(bid), Some(ask)) = (
        item.bid.as_deref().and_then(parse_decimal),
        item.ask.as_deref().and_then(parse_decimal),
    ) {
        let midpoint = f64::midpoint(bid, ask);
        if midpoint.is_finite() && midpoint > 0.0 {
            return Ok(midpoint);
        }
    }
    Err(TastyApiError::InvalidResponse("market-data-price"))
}

/// Extracts the documented overnight permission and `DXLink` symbol for an equity.
///
/// # Errors
///
/// Returns an error without embedding the response payload.
pub fn parse_equity_trading_info(body: &[u8]) -> Result<EquityTradingInfo, TastyApiError> {
    let response: EquityInstrumentResponse = serde_json::from_slice(body)
        .map_err(|_| TastyApiError::InvalidResponse("equity-instrument"))?;
    if response.data.streamer_symbol.trim().is_empty() {
        return Err(TastyApiError::InvalidResponse("equity-instrument"));
    }
    Ok(EquityTradingInfo {
        streamer_symbol: response.data.streamer_symbol,
        overnight_trading_permitted: response.data.overnight_trading_permitted,
    })
}

/// Extracts validated active-equity metadata without retaining the broker response body.
///
/// # Errors
///
/// Returns a sanitized contract error when the documented response shape is absent.
pub fn parse_active_equities(body: &[u8]) -> Result<Vec<ActiveEquityInfo>, TastyApiError> {
    let response: ActiveEquitiesResponse = serde_json::from_slice(body)
        .map_err(|_| TastyApiError::InvalidResponse("active-equities"))?;
    Ok(response
        .data
        .items
        .into_iter()
        .filter(|item| validate_symbol(&item.symbol).is_ok() && !item.streamer_symbol.is_empty())
        .map(|item| ActiveEquityInfo {
            symbol: item.symbol,
            streamer_symbol: item.streamer_symbol,
            active: item.active,
            illiquid: item.illiquid,
            options_closing_only: item.options_closing_only,
            index: item.index,
            etf: item.etf,
        })
        .collect())
}

/// Extracts the required current-session state from a tastytrade response.
///
/// # Errors
///
/// Returns an error without embedding the response payload.
pub fn parse_session_state(body: &[u8]) -> Result<String, TastyApiError> {
    Ok(parse_equity_session(body)?.state)
}

/// Extracts the current equity-session state and regular activity window.
///
/// When the venue is between regular sessions the current payload omits top-level
/// `open-at`/`close-at` and nests those times on `next-session` / `previous-session`.
///
/// # Errors
///
/// Returns an error without embedding the response payload.
pub fn parse_equity_session(body: &[u8]) -> Result<EquitySessionInfo, TastyApiError> {
    let response: SessionResponse =
        serde_json::from_slice(body).map_err(|_| TastyApiError::InvalidResponse("session"))?;
    if response.data.state.trim().is_empty() {
        return Err(TastyApiError::InvalidResponse("session"));
    }
    let (open_at, close_at) = session_activity_window(&response.data)?;
    let (feed_activity_start, feed_activity_end) =
        session_feed_activity_window(&response.data, open_at, close_at)?;
    Ok(EquitySessionInfo {
        state: response.data.state,
        open_at,
        close_at,
        feed_activity_start,
        feed_activity_end,
    })
}

fn session_feed_activity_window(
    data: &SessionData,
    regular_open: DateTime<Utc>,
    regular_close: DateTime<Utc>,
) -> Result<(DateTime<Utc>, DateTime<Utc>), TastyApiError> {
    if let (Some(previous), Some(next)) = (data.previous_session.as_ref(), data.next_session.as_ref())
    {
        let start = previous.close_at_ext.unwrap_or(previous.close_at);
        let end = next.start_at.unwrap_or(next.open_at);
        if start < end {
            return Ok((start, end));
        }
    }
    valid_session_window(regular_open, regular_close)
}

fn session_activity_window(
    data: &SessionData,
) -> Result<(DateTime<Utc>, DateTime<Utc>), TastyApiError> {
    if let (Some(open_at), Some(close_at)) = (data.open_at, data.close_at) {
        return valid_session_window(open_at, close_at);
    }
    let nested = data
        .next_session
        .as_ref()
        .or(data.previous_session.as_ref())
        .ok_or(TastyApiError::InvalidResponse("session"))?;
    valid_session_window(nested.open_at, nested.close_at)
}

fn valid_session_window(
    open_at: DateTime<Utc>,
    close_at: DateTime<Utc>,
) -> Result<(DateTime<Utc>, DateTime<Utc>), TastyApiError> {
    if open_at < close_at {
        Ok((open_at, close_at))
    } else {
        Err(TastyApiError::InvalidResponse("session"))
    }
}

fn parse_decimal(value: &str) -> Option<f64> {
    value.parse::<f64>().ok()
}

fn validate_symbol(symbol: &str) -> Result<(), TastyApiError> {
    if symbol.is_empty()
        || symbol.len() > 16
        || !symbol
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'.' | b'-'))
    {
        return Err(TastyApiError::InvalidSymbol);
    }
    Ok(())
}

fn ensure_success(status: StatusCode, endpoint: &'static str) -> Result<(), TastyApiError> {
    if status.is_success() {
        Ok(())
    } else {
        Err(TastyApiError::HttpStatus {
            endpoint,
            status: status.as_u16(),
        })
    }
}

#[derive(Deserialize)]
struct OAuthResponse {
    access_token: String,
    expires_in: i64,
}

#[derive(Deserialize)]
struct QuoteTokenResponse {
    data: QuoteTokenData,
}

#[derive(Deserialize)]
struct QuoteTokenData {
    token: String,
    #[serde(rename = "dxlink-url")]
    dxlink_url: String,
    #[serde(rename = "expires-at")]
    expires_at: Option<DateTime<Utc>>,
    level: String,
}

#[derive(Deserialize)]
struct MarketMetricsResponse {
    data: MarketMetricsData,
}

#[derive(Deserialize)]
struct MarketMetricsData {
    items: Vec<Value>,
}

#[derive(Deserialize)]
struct MarketDataResponse {
    data: MarketData,
}

#[derive(Deserialize)]
struct MarketData {
    items: Vec<MarketDataItem>,
}

#[derive(Deserialize)]
struct MarketDataItem {
    #[serde(rename = "last-ext")]
    last_ext: Option<String>,
    mark: Option<String>,
    last: Option<String>,
    mid: Option<String>,
    bid: Option<String>,
    ask: Option<String>,
}

#[derive(Deserialize)]
struct EquityInstrumentResponse {
    data: EquityInstrumentData,
}

#[derive(Deserialize)]
struct EquityInstrumentData {
    #[serde(rename = "streamer-symbol")]
    streamer_symbol: String,
    #[serde(rename = "overnight-trading-permitted")]
    overnight_trading_permitted: bool,
}

#[derive(Deserialize)]
struct ActiveEquitiesResponse {
    data: ActiveEquitiesData,
}

#[derive(Deserialize)]
struct ActiveEquitiesData {
    items: Vec<ActiveEquityData>,
}

#[derive(Deserialize)]
#[allow(clippy::struct_excessive_bools)]
struct ActiveEquityData {
    symbol: String,
    #[serde(rename = "streamer-symbol")]
    streamer_symbol: String,
    #[serde(default)]
    active: bool,
    #[serde(default, rename = "is-illiquid")]
    illiquid: bool,
    #[serde(default, rename = "is-options-closing-only")]
    options_closing_only: bool,
    #[serde(default, rename = "is-index")]
    index: bool,
    #[serde(default, rename = "is-etf")]
    etf: bool,
}

#[derive(Deserialize)]
struct SessionResponse {
    data: SessionData,
}

#[derive(Deserialize)]
struct SessionData {
    state: String,
    #[serde(rename = "open-at")]
    open_at: Option<DateTime<Utc>>,
    #[serde(rename = "close-at")]
    close_at: Option<DateTime<Utc>>,
    #[serde(rename = "next-session")]
    next_session: Option<SessionWindow>,
    #[serde(rename = "previous-session")]
    previous_session: Option<SessionWindow>,
}

#[derive(Deserialize)]
struct SessionWindow {
    #[serde(rename = "open-at")]
    open_at: DateTime<Utc>,
    #[serde(rename = "close-at")]
    close_at: DateTime<Utc>,
    #[serde(rename = "close-at-ext")]
    close_at_ext: Option<DateTime<Utc>>,
    #[serde(rename = "start-at")]
    start_at: Option<DateTime<Utc>>,
}

#[derive(Debug, thiserror::Error, Eq, PartialEq)]
pub enum TastyApiError {
    #[error("could not construct the HTTPS client")]
    ClientConstruction,
    #[error("transport failed for read-only endpoint {0}")]
    Transport(&'static str),
    #[error("read-only endpoint {endpoint} returned HTTP {status}")]
    HttpStatus { endpoint: &'static str, status: u16 },
    #[error("response from {0} did not match the documented contract")]
    InvalidResponse(&'static str),
    #[error("symbol is invalid")]
    InvalidSymbol,
    #[error("active-equity pagination is outside the bounded range")]
    InvalidPagination,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reference_price_prefers_mark() {
        let body = br#"{"data":{"items":[{"mark":"650.25","bid":"650.0","ask":"651.0"}]}}"#;
        assert!((parse_reference_price(body).unwrap() - 650.25).abs() < f64::EPSILON);
    }

    #[test]
    fn reference_price_prefers_extended_last_when_available() {
        let body = br#"{"data":{"items":[{"last-ext":"651.25","mark":"650.25","last":"650.0"}]}}"#;
        assert!((parse_reference_price(body).unwrap() - 651.25).abs() < f64::EPSILON);
    }

    #[test]
    fn reference_price_falls_back_to_midpoint() {
        let body = br#"{"data":{"items":[{"bid":"650.0","ask":"651.0"}]}}"#;
        assert!((parse_reference_price(body).unwrap() - 650.5).abs() < f64::EPSILON);
    }

    #[test]
    fn invalid_response_does_not_echo_body() {
        let body = br#"{"refresh_token":"must-not-leak"}"#;
        let error = parse_reference_price(body).unwrap_err().to_string();
        assert!(!error.contains("must-not-leak"));
    }

    #[test]
    fn symbol_validation_rejects_path_injection() {
        assert_eq!(
            validate_symbol("SPY?bad=true"),
            Err(TastyApiError::InvalidSymbol)
        );
    }

    #[test]
    fn market_metrics_parse_iv_rank_percent_and_earnings() {
        let body = br#"{
            "data": {
                "items": [{
                    "symbol": "SPY",
                    "implied-volatility-index": "0.16",
                    "tw-implied-volatility-index-rank": "0.42",
                    "historical-volatility-30-day": "0.13",
                    "iv-hv-30-day-difference": "0.03",
                    "implied-volatility-index-5-day-change": "0.021",
                    "liquidity-rating": "4",
                    "earnings": { "expected-report-date": "2026-10-15" }
                }]
            }
        }"#;
        let parsed = parse_market_metrics(body).unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].symbol, "SPY");
        assert!((parsed[0].iv_rank.unwrap() - 42.0).abs() < f64::EPSILON);
        assert!((parsed[0].iv_minus_hv.unwrap() - 0.03).abs() < f64::EPSILON);
        assert!((parsed[0].iv_5d_change.unwrap() - 0.021).abs() < f64::EPSILON);
        assert!((parsed[0].liquidity_rating.unwrap() - 4.0).abs() < f64::EPSILON);
        assert_eq!(
            parsed[0].next_earnings,
            chrono::NaiveDate::from_ymd_opt(2026, 10, 15)
        );
    }

    #[test]
    fn current_session_requires_a_nonempty_state() {
        let body = br#"{"data":{"state":"Closed","open-at":"2026-09-15T13:30:00Z","close-at":"2026-09-15T20:00:00Z"}}"#;
        assert_eq!(parse_session_state(body).unwrap(), "Closed");
        assert!(parse_session_state(br#"{"data":{"state":""}}"#).is_err());
    }

    #[test]
    fn closed_current_session_uses_nested_next_window() {
        let body = br#"{"data":{"instrument-collection":"Equity","next-session":{"close-at":"2026-09-28T20:00:00.000+00:00","close-at-ext":"2026-09-29T00:00:00.000+00:00","instrument-collection":"Equity","open-at":"2026-09-28T13:30:00.000+00:00","session-date":"2026-09-28","start-at":"2026-09-28T12:15:00.000+00:00"},"previous-session":{"close-at":"2026-09-25T20:00:00.000+00:00","close-at-ext":"2026-09-26T00:00:00.000+00:00","instrument-collection":"Equity","open-at":"2026-09-25T13:30:00.000+00:00","session-date":"2026-09-25","start-at":"2026-09-25T12:15:00.000+00:00"},"state":"Closed"},"context":"/market-time/equities/sessions/current"}"#;
        let session = parse_equity_session(body).unwrap();
        assert_eq!(session.state, "Closed");
        assert_eq!(
            session.open_at.to_rfc3339(),
            "2026-09-28T13:30:00+00:00"
        );
        assert_eq!(
            session.close_at.to_rfc3339(),
            "2026-09-28T20:00:00+00:00"
        );
        assert_eq!(
            session.feed_activity_start.to_rfc3339(),
            "2026-09-26T00:00:00+00:00"
        );
        assert_eq!(
            session.feed_activity_end.to_rfc3339(),
            "2026-09-28T12:15:00+00:00"
        );
    }

    #[test]
    fn equity_metadata_exposes_overnight_permission_and_streamer_symbol() {
        let body = br#"{"data":{"streamer-symbol":"SPY","overnight-trading-permitted":true}}"#;
        assert_eq!(
            parse_equity_trading_info(body).unwrap(),
            EquityTradingInfo {
                streamer_symbol: "SPY".to_owned(),
                overnight_trading_permitted: true,
            }
        );
    }

    #[test]
    fn active_equities_preserve_broker_to_streamer_mapping_and_flags() {
        let body = br#"{"data":{"items":[
            {"symbol":"SPY","streamer-symbol":"SPY","active":true,"is-illiquid":false,"is-options-closing-only":false,"is-index":false,"is-etf":true},
            {"symbol":"BAD SPACE","streamer-symbol":"BAD SPACE","active":true,"is-illiquid":false,"is-options-closing-only":false,"is-index":false,"is-etf":false}
        ]}}"#;
        assert_eq!(
            parse_active_equities(body).unwrap(),
            vec![ActiveEquityInfo {
                symbol: "SPY".to_owned(),
                streamer_symbol: "SPY".to_owned(),
                active: true,
                illiquid: false,
                options_closing_only: false,
                index: false,
                etf: true,
            }]
        );
    }
}
