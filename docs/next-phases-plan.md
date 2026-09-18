# Tasty 6 Next-Phases Execution Plan

## 1. Purpose

This is the execution companion to `Tasty6_MASTER_BUILD.md`. It does not weaken or replace any master acceptance gate.

The plan integrates the Predictive Path / Strike Lab into the backend sequence without allowing the UI to invent forecasts, option economics, fills, or live eligibility.

Current UI authority amendment: the historical fixture bootstrap described below has been retired from production. Fixture-shaped objects are test-only. The application accepts only same-origin authoritative `REPLAY`, `HYBRID_READ_ONLY`, `LIVE_HEALTHY`, `STALE`, or `UNAVAILABLE` projections, performs one initial REST load, consumes coalesced same-origin SSE updates, and renders missing predictive layers as unavailable rather than substituting values.

Progress is gate-based rather than calendar-based. A build advances only when its executable, tests, durable artifacts, and acceptance evidence pass.

## 2. Current position

```text
Build 0A   PASS
Build 0B   PASS
Build 1    IMPLEMENTED / FULL-SESSION GATE PENDING
Build 2A   IMPLEMENTED AHEAD / ACCEPTANCE BLOCKED BY BUILD 1
Build 2B   IMPLEMENTED AHEAD / ACCEPTANCE BLOCKED BY 1 + 2A
Build 3    IMPLEMENTED AHEAD / ACCEPTANCE BLOCKED BY 1 + 2A + 2B
Build 4+   NOT OPEN
```

The immediate dependency is one complete SPY regular-session capture that passes `tasty6-session-audit --require-complete-session`.

## 3. Roadmap

| Wave | Master builds | Primary outcome | Predictive UI outcome |
|---|---:|---|---|
| A — Data Proof | 1 | Complete, qualified market session | No production UI claims |
| B — Deterministic Playback | 2A–2B | Raw and normalized replay equivalence | Static shell driven by an authoritative recorded projection |
| C — Signal Stream | 3–5 | Movers, forecasts, complete ledger, delayed labels | Real replayed movers and forecast cone; option metrics unavailable |
| D — Option Expression and Simulation | 6–9 | Reproducible candidates, fills, positions, full simulation | One underlying forecast plus synchronized call/put P&L paths, POP/EV/Greeks, simulated P&L and exits |
| E — Evidence and Qualification | 10–12 | Research reports, validated registry, production qualification | Population comparison, calibration/evidence views, performance qualification |
| F — Selective Live Layer | 13–15 | Shadow gate, confirmed live gateway, twin analysis | Full stream versus promoted slice, human live ticket, twin divergence |
| G — Controlled Automation | 16 | Optional narrowly authorized automation | Automation status and rollback controls; no new strategy logic |

The master build numbers remain authoritative. UI milestones are companion deliverables, not additional master builds: each may start only after its listed dependency gate passes, and completing a UI milestone never opens a later backend build.

## 4. Rules shared by every wave

Every build must produce:

1. an executable or directly runnable application mode;
2. unit and integration tests;
3. deterministic or tolerance-governed replay evidence;
4. durable output artifacts with lineage and version metadata;
5. a machine-readable acceptance report;
6. an entry in `docs/build-status.md`.

The following remain invariants:

- Raw market input is durable before normalization.
- Replay and live ingestion use the same downstream interfaces.
- No configured observation silently disappears.
- Simulation remains broader than live selection.
- UI interpolation is never an input to models, risk, simulation, or execution.
- Research, replay, simulation, and shadow processes have no broker-write capability.
- A valid result may contain zero promoted setups or zero live trades.

## 5. Wave A — Finish Build 1

### A1. Capture

Run the read-only recorder across the tastytrade-reported SPY regular-session open and close with 12 bounded contracts.

Artifact:

```text
data/recordings/session-YYYYMMDD-SPY/
    raw.t6j
    normalized.t6j
```

### A2. Qualify

Run:

```text
tasty6-session-audit --require-complete-session
```

Required evidence:

```text
LOCAL_GAPS = 0
MALFORMED = 0
ORPHANED = 0
FEED_EVENTS = CANONICAL_MARKET
COMPLETE_SESSION = true
```

DXLink does not provide a global source sequence for this subscription. Therefore, the losslessness claim is explicitly scoped to the recorder acquisition boundary: contiguous local transport sequence, durable raw capture, successful decoding, equal raw-decoded and canonical event counts, and explicit disconnect/reconnect events.

### A3. Freeze the first golden session

Finalize checksum manifests and record:

- session ID;
- raw and canonical SHA-256 digests;
- code version;
- configuration hash;
- option-chain bound;
- recorder integrity report;
- provider-sequence limitation.

### Gate

Build 2A acceptance remains closed until all three steps pass. Its executable was implemented and smoke-tested ahead of the gate at the user's direction, without opening Build 2B.

## 6. Wave B — Deterministic Playback

### Build 2A — Raw replay

Implemented as the `tasty6-replay` crate and:

```text
tasty6-replay raw
```

The first executable slice is:

```text
Raw Journal
    ↓
RawCapture decoder
    ↓
Existing DXLink/REST adapters
    ↓
Canonical events
    ↓
Snapshot builder
    ↓
Golden hashes
```

Subtasks:

1. Extract a provider-neutral `RawMarketSource` boundary from the recorder path.
2. Implement replay clock modes `1x`, `5x`, `10x`, `50x`, `MAX`, and `STEP`.
3. Preserve original receive timestamps; record replay delivery time separately.
4. Build the first immutable snapshot projection.
5. Add deterministic fault specifications for duplicate, drop, delay, reorder, disconnect, corruption, and restart-at-sequence.
6. Emit a machine-readable golden manifest covering canonical events, snapshots, and data-health transitions.

Gate: repeated raw replay produces identical hashes, except for explicitly documented numeric tolerances.

### Build 2B — Normalized replay

Implement:

```text
tasty6-replay normalized
```

Normalized events enter at the snapshot boundary and are never normalized twice.

Gate: raw and normalized replay generate identical downstream snapshot hashes. Replay delivery time has no effect on outputs.

### UI-0 — Visual contract and static shell

Begin only after the snapshot schema is frozen by Build 2B.

Before implementation, accept a short frontend ADR covering the runtime, build tool, package manager, test framework, and replay-to-UI transport. The React + TypeScript + SVG stack below is a recommendation, not an implicit dependency decision.

Proposed stack:

```text
React + TypeScript
SVG chart layers
requestAnimationFrame animation controller
authoritative replay/live projection adapter
```

Deliver:

- header and system-health strip;
- mover-list shell;
- Predictive Path / Strike Lab shell;
- strike ladder shell;
- responsive layouts for 1920, 1440, 1024, 768, and mobile widths;
- test-only visual-regression objects;
- accessibility and reduced-motion behavior.

Historically, this stage used explicitly labeled fixture fields to bootstrap rendering. Production now renders those fields only when an authoritative backend projection supplies them; otherwise they remain unavailable.

### UI-1 — Animation engine

Implement separately from React rendering:

```text
marketPrice     actual latest value
displayPrice    cosmetic interpolated value
forecastPrice   model output once Build 4 exists
```

Acceptance:

- animation uses time-based interpolation;
- no React render occurs per animation frame;
- stale state freezes movement and fades predictive layers;
- reduced-motion mode updates without interpolation;
- display values never enter backend requests or decisions.

## 7. Wave C — Signal Stream

### Build 3 — Movers

Implement `tasty6-movers` over live and replay snapshots.

Initial supported configuration:

```text
one underlying in the vertical slice
1m / 5m / 15m / session windows
MOVER / NEAR_MOVER / NON_MOVER / INELIGIBLE
```

Gate: live and replay mover observations and rankings match for the same session/configuration.

### UI-2 — Replayed mover panel

Connect the mover panel to `MoverObservation` projections.

Only animate:

- price and percentage values;
- sparkline extension;
- rank transition indicator;
- controlled row reordering at a bounded rate.

Clicking a mover pins its `snapshot_id` as the context for every downstream panel.

### Build 4 — Prediction stream and early ledger

Implement baseline models before advanced ML:

- prior/null;
- momentum;
- mean reversion;
- logistic direction model;
- return regression.

For every configured symbol × frame × horizon, persist exactly one disposition:

```text
PREDICTED
ABSTAINED
INELIGIBLE
EXPIRED_BEFORE_PREDICTION
```

Gate: zero missing observations and deterministic feature/prediction reproduction.

### UI-3 — Authoritative forecast cone

Connect the chart to immutable prediction vintages.

Required view fields:

```text
snapshot_id
prediction_id
decision_timestamp
horizon
P10 / P25 / P50 / P75 / P90
confidence
calibration_version
model_version
data health
```

The chart shows actual history to `NOW`, then the active forecast vintage. Superseded forecasts remain inspectable but are never rewritten.

Strike, breakeven, POP, EV, Greeks, and profitability heat remain `UNAVAILABLE` until Build 6.

### Build 5 — Labels and evaluation

Implement delayed `PredictionOutcome` events, chronological validation, purge/embargo rules, and baseline comparisons.

Gate: predictions and labels reproduce causally with no future leakage.

UI addition: calibration and forecast-quality badges may now be shown, keyed to the exact model and calibration versions.

## 8. Wave D — Option Expression and Simulation

### Build 6 — Option scenario optimizer

Implement reproducible long-call/long-put controls plus atomic bull call debit, bull put credit,
bear put debit, and bear call credit candidates from the exact prediction and point-in-time chain.

The dedicated spread engine consumes versioned underlying, IV/skew, repricer, liquidity/fill, and
path-policy scenarios. It reprices both legs together and publishes immutable after-cost outcome
distributions: raw/calibrated POP, target/stop/invalidation/time probabilities, payoff-zone mass,
P&L quantiles, expected shortfall, expectancy, return on defined risk, and fill uncertainty.

Eligibility gates precede ranking. Ranking is a separate versioned projection with a Pareto
frontier and distinct highest-POP, highest-EV, best-risk-efficiency, best-downside-adjusted, and
best-balanced categories. Components remain visible; the optimizer does not emit a universal
recommendation.

Define probability fields precisely:

```text
p_profit_at_horizon_after_cost
p_profit_at_expiration_after_cost
p_target_before_stop_after_cost   # only when path simulation supports it
```

Never use one ambiguous field named only `pop`.

Gate: candidate generation, every path outcome, calibration result, category, and rejection
reproduce from frozen inputs and versions. Existing evidence is unchanged when ranking weights
change.

### UI-4 — Predictive Path / Strike Lab

This is the first milestone where the signature interface becomes authoritative.

Backend projection:

```text
PredictiveTradeView
    symbol
    snapshot_id
    prediction_id
    decision_timestamp
    horizon
    underlying_price
    forecast_quantiles
    model/calibration versions
    contracts[]
        candidate_id
        contract_id
        comparison_pair_id
        side
        strike
        expiration
        bid / ask
        breakeven
        after-cost probability fields
        expected_pnl
        expected_return
        delta / gamma / theta / vega / iv
        liquidity_score
        candidate_score
        pnl_forecast[]
            minute
            p10 / p25 / p50 / p75 / p90  # after-cost option return
        pricing_model_version
        cost_policy_version
        scenario_policy_version
```

Hard UI rules:

- all displayed contracts share one snapshot and prediction vintage;
- the browser renders backend scenario results and does not derive POP or EV;
- the forecast cone remains an underlying distribution;
- selected call and put candidates are shown together as independent transformations of that one forecast;
- the left axis is underlying price and the right axis is modeled after-cost option P&L return;
- green/purple P10–P90 and P25–P75 option fans come from versioned repricing scenarios, never browser-derived decorative geometry;
- the profit heat layer comes from versioned option repricing, not `underlying > strike`;
- CALL and PUT profit regions have distinct orientation and are labeled profitability paths, never separate market forecasts;
- AUTO, PAUSED, and LOCKED are explicit scan states;
- the backend assigns each `comparison_pair_id` exactly one call and one put from the same snapshot/prediction vintage;
- automatic movement advances complete comparison pairs rather than cycling sides independently;
- manual pair selection always overrides automatic pair cycling;
- hover pauses temporarily but does not create a locked selection;
- metric transitions are atomic across chart, cards, and ladder.

### UI-4B — Defined-Risk Spread Lab

The authoritative view also publishes `spreads[]`. The lab shows both legs, net debit/credit,
width, breakeven, max loss/profit, raw and calibrated POP, calibration sample/error, path-first exit
probabilities, P&L quantiles, expected shortfall, payoff-zone mass, liquidity/fill uncertainty,
Pareto membership, and named category labels. The chart overlays the same neutral underlying
forecast with long strike, short strike, breakeven, and correctly oriented payoff zones.

The browser validates but never derives spread economics. With no authoritative spread array it
shows `Defined-risk optimizer unavailable`; test fixtures never enter the production projection.

### Build 7 — Simulated exchange

Implement the versioned order lifecycle, conservative fills, spreads, fees, latency, partial fills, rejects, cancels, and missing liquidity.

Gate: every simulated execution reconstructs from persisted events.

UI addition: submitted, acknowledged, partial-fill, fill, cancel, and reject markers.

### Build 8 — Position engine

Implement independent position accounting and versioned exit policies.

Gate: accounting reconciles against an independent calculation.

UI addition: entry, current simulated mark, after-cost P&L, target, stop, invalidation, time exit, and close markers.

### Build 9 — Full simulation machine

Run the entire declared stream through:

```text
market → movers → predictions → candidates → simulation → outcomes → ledger
```

Gate: a complete session reproduces with no missing observations and reconstructable P&L.

UI-5 acceptance: the Strike Lab can inspect any simulated candidate without changing which candidates the simulation processes.

## 9. Wave E — Evidence and Production Qualification

### Build 10 — Research engine

Produce frozen, regenerable reports across the full declared, candidate-generated, simulation-selected, and rejected/abstained populations.

UI-6 adds population comparisons, calibration, expectancy, drawdown, costs, regimes, movers, playbooks, and experiment inventory.

### Build 11 — Validated setup registry

Implement immutable setup publication, review, expiry, retirement, and evidence-bundle reconstruction.

The registry may remain empty.

UI additions are read-only setup evidence and lifecycle status. The UI cannot edit an existing setup version.

### Build 12 — Performance and recovery qualification

Run bounded-lane, soak, overload, restart, and deterministic concurrency qualification.

Include UI-specific tests:

- backend projection rate of 2–4 Hz;
- 60 fps cosmetic animation target on a representative desktop;
- bounded browser memory over a full-session replay;
- UI disconnect/reconnect without engine backpressure;
- stale state displayed within one projection interval;
- no React render loop tied to market-event rate.

Gate: production-style load preserves accepted Build 10 evidence and all critical-path correctness.

## 10. Wave F — Selective Live Layer

### Build 13 — Shadow gate

Run promotion logic without broker-write capability.

UI-7 must show four populations separately:

1. full simulated stream;
2. gate-eligible stream;
3. would-be-live promoted stream;
4. rejected/abstained counterfactuals.

The Strike Lab may highlight a promoted candidate, but gate selection never changes the complete simulation stream.

### Build 14 — Human-confirmed live gateway

Introduce the separately deployed broker-write process only after operational approval.

UI-8 adds a live ticket with:

```text
symbol / contract / side
quantity / limit / maximum loss
prediction and setup lineage
exit policy
signal expiry
current data health
ARM status and expiry
human ticket confirmation
broker dry-run result
second independent risk-check result
```

The ARM control requires the exact case-sensitive phrase `Trade-`. The browser cannot arm itself: it requests a memory-only server lease that is single-use, defaults to 120 seconds, never exceeds 300 seconds, and is bound to the live session, gate decision, and exact order fingerprint. Changing the order, expiry, use, stale/unhealthy state, reconciliation uncertainty, kill-switch activation, operator disarm, or gateway restart revokes it.

The approval screen is not an order-submission implementation. Arming does not place an order. The screen calls the isolated live gateway, which performs an identical-body broker dry-run, requires final ticket confirmation, rechecks risk, consumes the matching ARM lease before one submission attempt, and otherwise fails closed.

### Build 15 — Live/simulation twin analysis

Add fill, slippage, fees, exit, P&L, order-state, and latency divergence reports. Simulator changes remain offline, versioned research decisions.

## 11. Wave G — Optional controlled automation

Build 16 opens only after a separate automation approval.

Expand one dimension at a time:

```text
eligible setups
or symbols
or frequency
or size
```

The UI exposes the active automation envelope, kill switch, rollback state, and audit trail. It does not widen privileges.

## 12. UI state model

```text
ScanMode
    AUTO
    PAUSED
    LOCKED

DataState
    REPLAY
    LIVE_HEALTHY
    STALE
    UNAVAILABLE

SelectedContext
    snapshot_id
    prediction_id
    horizon
    comparison_pair_id?
    call_candidate_id?
    put_candidate_id?
```

Auto-cycle policy:

- only backend-declared pairs drawn from ATM ± configured bounded strikes;
- every visible state contains one call and one put together;
- 2.5–4 seconds per pair;
- selected row, both strikes, both breakevens, both P&L fans, and metrics transition atomically;
- manual selection enters `LOCKED`;
- hover enters temporary `PAUSED` and resumes after a delay;
- stale or inconsistent lineage immediately suspends cycling.

## 13. Immediate next assignment after Build 1 passes

Run the already-built Build 2A qualification only:

1. re-verify the Build 1 completion and artifact checksums;
2. replay the accepted session twice with the frozen release executable;
3. verify both canonical and snapshot journals against their manifests;
4. require byte-identical deterministic replay reports;
5. freeze the golden hashes and publish the Build 2A completion marker.

Do not begin normalized replay, movers, prediction models, or the production UI adapter until this assignment passes.
