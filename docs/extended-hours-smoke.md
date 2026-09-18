# Extended-Hours Readiness Smoke

This workflow uses tastytrade production market data to exercise the real read-only path outside the regular session. It is a readiness check, not Build 1 acceptance and not evidence of strategy performance.

Official tastytrade contracts used by the implementation:

- equity market-data snapshots expose `last-ext`, the last trade including extended-hours activity;
- equity instrument metadata exposes `overnight-trading-permitted` and `streamer-symbol`;
- DXLink supplies the streaming Quote and Trade events.

Run a two-minute bounded check:

```bash
./scripts/run-extended-hours-smoke.sh 120 SPY
```

The script refuses to continue unless tastytrade identifies the equity as overnight eligible. It then:

1. loads credentials from GNOME Secret Service;
2. records four bounded option contracts plus the underlying through the existing read-only recorder;
3. verifies the raw and normalized journals;
4. replays the raw journal deterministically;
5. requires at least two real DXLink-derived underlying price points;
6. exports and validates a replay-authority browser projection;
7. atomically publishes it to `ui/public/replay-view.json` and the built UI, when present.

The UI continues to label the result as recorded replay. It does not call broker APIs, expose credentials, invent forecasts, or enable orders. Equity-option quotes may remain unchanged outside their trading session; this smoke test proves the acquisition, journal, replay, projection, and browser paths using the underlying extended-hours feed.
