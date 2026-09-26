# Daily Mover Tracking and Open Positions

## Purpose

Discovery observes a broad, bounded universe. Detailed prediction and option work is deliberately
limited to a smaller daily tracking roster. This protects quote capacity and prevents rank noise
from constantly tearing down and rebuilding option subscriptions.

## Daily roster policy

The default detailed roster contains ten advancers and ten decliners.

- Entry requires a session-window directional rank of 1–10 for three consecutive 30-second frames.
- A newly tracked symbol remains for at least five minutes.
- After that hold, it remains tracked while it is fresh, eligible, and ranked 1–20 on its side.
- A replacement must independently satisfy the entry rule; a single rank tick cannot rotate it in.
- The broker `EQUITY_SESSION_STATE.data.open-at` date is the authoritative trading-session key.
  Premarket, regular hours, and postmarket therefore belong to the same daily roster.
- A new trading-session key clears rank history, persistence, and all non-position roster entries.
- Every symbol with an open SIM or LIVE position is pinned. Position pins survive session rollover
  and rank loss and may temporarily expand the roster beyond 20 symbols.

The executable `tasty6-movers compute` writes the latest `tracking-roster.json` plus the full compact
`tracking.t6j` lifecycle beside its mover report.
The state machine is implemented by `DailyMoverTracker`. The complete pipeline consumes that roster
and exports every admitted symbol under `ui/views/` in the same replay pass as the primary symbol;
clicking a mover therefore opens current recorded underlying data without repeated replay or fake
option economics. Dynamic option-chain subscription changes must still consume the roster's
admitted/released sets before non-primary symbols can receive detailed option projections.

The recorder can hydrate a frozen daily roster at startup through `--option-underlyings-file` and
now enables in-process dynamic rotation by default. Canonical events reach the mover engine only
after durable journal append. Admitted roots are hydrated from raw-first read-only REST quote/chain
responses, selected under the 20-root × 12-contract limit, and applied as non-reset DXLink deltas.
Chains refresh every 15 minutes by default, and reconnects restore the current subscription.
`--position-pins-file` reloads an atomically published open-symbol set on every mover frame and fails
closed if configured input is missing or malformed. A replay or continuous read-only projection
publishes exact captured contract IDs, sides, expirations, and strikes as `optionChain[]`. The UI
renders those levels as **chain reference only** until fresh option-model evidence produces EV,
expected value, Greeks, and P&L paths; it never manufactures missing strikes.

## Open-position contract

The UI projection contains a distinct `positions[]` population and a separate
`availability.positions` state. Each position carries:

- immutable position ID and source (`SIM` or `LIVE`);
- symbol, structure, quantity, open time, prediction ID, and candidate ID;
- entry value, authoritative mark, unrealized P&L, and maximum loss;
- exact policy-derived target, stop, time exit, status, and mark freshness;
- the two atomic option legs and a bounded, ordered mark/P&L/underlying trail; and
- optional entry/current scenario probability, target/stop ordering probabilities, authority, and
  timestamp when a position-level ScenarioSet producer has actually published them.

The Open Positions panel never merges SIM and LIVE. Replay now publishes recoverable Build 8 SIM
positions from conservative Build 7 fills, excludes closed positions from the active table, and
retains closed records in the evidence projection. It initially renders 100 rows to keep the browser
bounded. Selecting an open row focuses the predictive chart on that trade: its leg strikes,
after-cost return-on-risk history, target/stop, time progress, and any authoritative probability
history. The browser explicitly waits when ongoing probability evidence is absent rather than
deriving trade economics from the underlying move. LIVE positions may only be published from the isolated gateway's broker reconciliation.
Selecting the LIVE tab cannot arm or submit an order, and the exact `Trade-` ARM lease remains
required for any write.

## Next integration gates

1. Qualify admission, release, refresh, and reconnect behavior over a complete regular session. The
   short production/overnight smoke proved connectivity but generated no persistent mover rotation.
2. Connect the SIM position manager and isolated LIVE reconciliation publisher to the recorder's
   shared pin file. The runtime input contract is now wired, but the all-session launcher initializes
   it empty until a position authority updates it.
3. In controlled Build 14 operation, publish LIVE positions only after startup and periodic broker
   reconciliation; replay and shadow remain physically unable to do so.
