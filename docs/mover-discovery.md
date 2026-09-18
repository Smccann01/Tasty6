# Bounded Mover Discovery

Tasty 6 can subscribe to a bounded, broker-validated underlying universe and track independent top-up and top-down rankings. This is read-only market-data acquisition; option subscriptions remain limited to the focused underlying.

## Universe contract

- The versioned default universe is `config/mover-universe.txt`.
- The recorder validates requested names against tastytrade's active-equities metadata.
- Inactive, illiquid, index, and options-closing-only names are omitted and recorded in `MOVER_UNIVERSE_SELECTED`.
- At most 100 discovery underlyings are ranked. Detailed option roots are independently bounded to
  20 symbols, with the existing 12-contract-per-root acquisition limit.
- The UI labels this a bounded universe. It does not claim to represent every listed US equity.

For a short discovery capture:

```bash
target/release/tasty6-recorder \
  --symbol SPY \
  --max-contracts 4 \
  --max-mover-symbols 100 \
  --duration-seconds 120 \
  --data-dir data/extended-hours
```

`scripts/run-extended-hours-smoke.sh 120 SPY` runs capture, raw replay, mover computation, UI projection validation, checksums, and atomic publication.

## Ranking contract

Market events continuously update latest state, but complete rankings are produced only every 30
seconds. The hot history is coalesced to one close sample per symbol per second and retains only two
times the longest non-session window (currently 30 minutes). Session return uses previous close or a
single session anchor and never requires a day-long tick queue.

Every decision frame preserves an overall research score rank plus independent directional fields:

```text
direction
direction_rank
previous_direction_rank
direction_rank_velocity
rank_persistence
```

Gainers rank by descending session return. Losers rank by ascending session return. Session return uses the point-in-time `prevDayClosePrice` from the broker Summary event, so it does not require 390 minutes of locally accumulated history. Intraday 1m, 5m, and 15m returns remain strictly causal and require their respective history.

Discovery freshness is 30 seconds to accommodate sparse extended-hours quotes. Prediction, option-candidate, live-gate, and execution paths must independently enforce their tighter freshness policies; discovery eligibility never implies trade eligibility.

## Capacity boundary

The broad universe is intended for bounded discovery captures. Compact delta/checkpoint snapshot
evidence is now implemented, and broad frozen-prefix pipeline runs are used for capacity testing.
The already-started retained 2026-09-16 qualification remains intentionally focused on SPY because
its capture envelope was frozen before that storage change; future full-session qualifications may
widen only after the broad run's memory, replay-time, and checksum evidence passes.

## UI behavior

The rail displays up to ten fresh advancers and ten fresh decliners with separate `#1` ranks. It
tracks freshness, sparkline history, and prior directional rank. The pipeline exports admitted daily
roster symbols in one pass, so their underlying histories are selectable. Detailed options remain
explicitly unavailable until the subscription/option pipeline has hydrated that symbol; the UI does
not invent those economics.

The durable mover journal contains only the top 10 gainers and top 10 decliners per window. A small
`tracking.t6j` records every roster admission, retention, release, and daily reset. Prediction still
declares every configured decision/model/horizon disposition, but frames outside causal roster
membership are stored as `INELIGIBLE_NOT_IN_ROSTER`; no forecast is emitted for them.
