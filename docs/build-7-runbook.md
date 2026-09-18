# Build 7 — Real-Market Simulated Exchange Runbook

## Boundary

Build 7 uses the real Tasty 6 market-data spine and a simulated execution venue:

```text
tastytrade read-only DXLink
        ↓
single-owner tasty6-recorder
        ↓
growing normalized journal
        ↓
tasty6-sim-exchange
        ↓
immutable SIMULATION order/fill journal
        ↓
Build 8 Position Manager
```

The exchange process has no broker credentials, account endpoint, or order adapter. `REAL` means
real market input, not real execution. Replay feeds the exact same exchange interface.

## Live-read-only run

Build the release executables, then run:

```bash
scripts/run-live-simulation.sh <simulation-input.json> 120 SPY
```

The wrapper starts the read-only recorder, waits for stream readiness, tails the journal while it
grows, and stops only after the recorder's final persisted integrity summary. It verifies raw,
normalized, and simulated-execution journals.

The default input has no orders and is intended only to verify the real-time boundary:

```bash
scripts/run-live-simulation.sh
```

## Order source

`spread_order_request` converts one atomic Build 6 `SpreadCandidate` into one atomic Build 7 order.
It preserves candidate, prediction, mover, snapshot, cost-policy, and fill-policy lineage. A spread
is never submitted as unrelated leg orders.

## Conservative fill rules

- BUY legs use ask plus configured slippage.
- SELL legs use bid minus configured slippage.
- A debit fills only when conservative net debit is at or below its limit.
- A credit fills only when conservative net credit is at or above its limit.
- Every leg must have a fresh, non-crossed, authoritative quote.
- `REAL` mode requires tastytrade DXLink provenance and a healthy connected/authorized/subscribed
  stream. A provider quote-side timestamp is preferred. Because tastytrade currently sends zero in
  every Quote time/sequence field, the fallback accepts only a second, later, changed DXLink update
  for the exact symbol and labels its clock `OBSERVED_LIVE_DXLINK_UPDATE_RECEIVE_TIME`. The initial
  cached snapshot and unchanged repeats cannot qualify through this fallback.
- Displayed size is reduced by a configured participation rate and capped per quote, permitting
  deterministic partial fills without assuming front-of-queue priority.
- Commissions, fixed fees, multiplier, latency, time-in-force, cancels, rejects, and quote movement
  are explicit and versioned. Midpoint fills are never used.

## Outputs

Each run writes:

- `execution.t6j`: `CREATED`, `SUBMITTED`, `ACKNOWLEDGED`, `PARTIALLY_FILLED`, `FILLED`, `REJECTED`,
  `CANCEL_PENDING`, `CANCELLED`, and `EXPIRED` events;
- `execution.manifest.json`: journal integrity evidence;
- `sim-exchange-report.json`: source/input/config/executable hashes, quote counts, fills, and complete
  execution reconstruction including signed cash flow, fees, fill event IDs, and upstream lineage.

The executable reads the persisted output back and reconstructs every order before publishing the
final report.

## Current real-system evidence

The regular-session production run `live-sim-20260916T134231Z-SPY` consumed 7,359 normalized events
while the journal was growing. It qualified 3,228 later, changed live DXLink quote updates and
rejected 58 initial/nonqualifying quotes. A simulation-only SPY 759/760 call debit spread traversed
`CREATED → SUBMITTED → ACKNOWLEDGED → FILLED`. Conservative leg prices were $2.21 to buy and $1.70
to sell, producing a $0.51 debit plus $1.40 modeled fees and a $52.40 simulated cash outflow. Both
leg fills persist the observed-live-update timestamp basis.

The normalized journal SHA-256 is
`52d20503b0bff2f3abe13532829ff13a9b0b5edc6d2e774d9cd5637144e24c29`; the execution journal is
`77048dd0b4d6728561565b103fdeced4ccea6089e4e9cacd169d80c3fdfc1d90`; and the tested release
executable is `bb3838179ea8da6ac0fa49de741449d6e0d165582b94c1d3f3608a4ea363c32f`.

## Remaining acceptance gate

Build 7 remains implemented ahead rather than accepted because Build 6 is not yet accepted. The
regular-session full-fill path is qualified, but an accepted point-in-time Build 6 candidate,
real-market partial/cancel/expiry qualification, and automatic downstream Position Manager creation
remain. No live broker order is needed or permitted for this gate.
