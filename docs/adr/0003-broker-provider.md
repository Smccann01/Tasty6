# ADR-0003: Broker and market-data provider

- **Status:** ACCEPTED
- **Decision:** tastytrade is the initial broker and market-data provider behind a provider-neutral read-only `BrokerMarketSource` boundary.
- **Authentication:** OAuth2 refresh grant using `client_secret` and `refresh_token` loaded from GNOME Secret Service (`service=io.chainhunter.tastytrade`, usernames `prod` and `cert`). Access tokens exist only in memory and are refreshed before their 15-minute expiry.
- **Market stream:** Production REST mints a 24-hour quote token, then the recorder connects to the returned DXLink WebSocket and follows the ordered SETUP → AUTH → CHANNEL_REQUEST → FEED_SETUP → FEED_SUBSCRIPTION protocol.
- **Reference data:** Option instruments come from `GET /option-chains/{symbol}` and use each instrument's `streamer-symbol`; symbols are never synthesized when an authoritative streamer symbol exists.
- **Environments:** Production is the source for live market data. Certification is separate and cannot supply market data; its credentials are reserved for later order-path testing.
- **Evidence:** On September 15, 2026, production OAuth, quote-token, SPY option-chain, and SPY market-snapshot read-only calls all returned HTTP 200. No token or account value was printed or persisted.
- **Official contracts:** <https://developer.tastytrade.com/docs/authentication/oauth2>, <https://developer.tastytrade.com/docs/guides/stream-market-data/>, and <https://developer.tastytrade.com/reference/instruments/getOptionChainsSymbol/>.
- **Constraint:** No credentials or transient tokens may enter source control, configuration snapshots, journals, logs, metrics, errors, or test fixtures.
