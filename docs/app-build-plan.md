# Tasty 6 Application Build Plan

## 1. Purpose

Build a visible, testable Tasty 6 application while preserving the master evidence gates.

The application originally proceeded on two tracks:

1. **Preview track:** fixture-only UI, safe to build before deterministic replay exists.
2. **Authoritative track:** replay, simulation, research, shadow, and live adapters opened only by their master build gates.

The preview track is now retired from production. Its layout and interaction work remains useful history, but fixture data exists only in isolated tests. The running application accepts authoritative same-origin replay/live projections and fails visibly when they are absent or invalid.

## 2. Gate policy

This section records the rules that governed the retired fixture preview before Build 2B.

It was required to enforce:

- a permanent `FIXTURE` banner;
- no broker credentials;
- no market-data connection;
- no order endpoint or order-shaped network request;
- no claim that fixture probabilities, EV, Greeks, or rankings are real;
- a projection adapter boundary that can later accept replay data without changing rendering logic.

At the time, UI-0 could not be accepted until Build 2B froze the snapshot/projection contract. The production cutover has since removed that preview runtime.

## 3. Current state

| Area | State |
|---|---|
| Contracts, permissions, IDs, journal | Implemented and accepted |
| Read-only recorder | Implemented; full-session gate pending |
| Raw/normalized replay and snapshots | Implemented; complete-session gates pending |
| Movers | Implemented; complete-session raw/normalized ranking gate pending |
| Forecasts | Missing |
| Option scenario engine | Missing |
| Simulation and research | Missing |
| Live gate and execution | Missing |
| Frontend project | Authoritative projection client implemented |
| Browser UI | Recorded-data UI implemented and locally runnable; no fixture fallback |
| Replay UI transport | Implemented as a read-only static projection; complete-session acceptance pending |

## 4. Retired Track A — Historical Fixture Preview

The A0–A7 work below describes how the visual shell was bootstrapped. It is retained for audit history and is not a supported production runtime mode.

### A0 — Frontend ADR

Decide and record:

```text
runtime             Node 20
package manager     npm
framework           React + TypeScript
build tool          Vite
chart renderer      SVG
unit/component      Vitest + Testing Library
browser testing     Playwright
styling             repository-owned CSS tokens/components
animation           requestAnimationFrame controller
```

The ADR must also define fixture, replay, stale, unavailable, and future live data states.

### A1 — Frontend skeleton

Create:

```text
ui/
  src/
    app/
    components/
    chart/
    domain/
    fixtures/
    adapters/
    state/
    styles/
  tests/
  package.json
  vite.config.ts
  tsconfig.json
```

Required commands:

```text
npm run dev
npm run build
npm run lint
npm run test
npm run test:e2e
```

### A2 — Frozen preview contract

Define a TypeScript `PredictiveTradeView` preview contract matching the planned backend projection:

- explicit provenance and `FIXTURE` state;
- snapshot, prediction, horizon, and candidate identifiers;
- underlying history and forecast quantiles;
- calls and puts with authoritative comparison-pair IDs, strike, breakeven, after-cost probability fields, EV, Greeks, liquidity, rank, and P10–P90 option-return paths;
- health, freshness, and calibration metadata;
- nullable/unavailable fields rather than invented defaults.

The browser renders this contract. It does not calculate authoritative path events, EV, fills, or eligibility.

### A3 — Static operating shell

Implement:

- header, market state, mode, and health;
- bounded mover list;
- Predictive Path / Strike Lab;
- metric cards;
- synchronized strike ladder;
- fixture disclaimer;
- responsive layouts at 1920, 1440, 1024, 768, and mobile widths.

### A4 — Predictive chart

Implement SVG layers for:

- historical actual path;
- visible `NOW` boundary;
- P10–P90 and P25–P75 forecast regions;
- P50 forecast;
- one neutral underlying forecast on the left price axis;
- synchronized call and put strikes and breakevens;
- green call and purple put P10–P90/P25–P75 profitability fans on a separate right P&L-return axis;
- CALL/PUT-oriented profit regions explicitly labeled as profitability paths rather than market forecasts;
- labels and axes;
- stale/unavailable overlay.

All preview option economics are supplied by fixtures.

### A5 — Interaction state machine

Implement and test:

```text
AUTO
PAUSED
LOCKED

FIXTURE
REPLAY
LIVE_HEALTHY
STALE
UNAVAILABLE
```

Rules:

- deterministic bounded comparison-pair order;
- atomic chart/card/ladder transitions;
- manual pair selection enters `LOCKED`;
- hover creates temporary `PAUSED` only;
- stale state stops cycling;
- reduced-motion mode disables interpolation.

### A6 — Animation controller

Keep these values separate:

```text
marketPrice
displayPrice
forecastPrice
```

Animation runs outside React renders, uses elapsed time, and never feeds decisions or backend requests.

### A7 — Preview quality gate

Require:

- typecheck, lint, unit, component, and production build pass;
- browser tests for AUTO/PAUSED/LOCKED pair transitions and simultaneous call/put rendering;
- stale and reduced-motion tests;
- no React render per animation frame;
- no network request from fixture mode;
- keyboard access and readable focus states;
- screenshots at every supported viewport;
- local preview launcher documented.

Deliverable: a UI that can be opened locally and visually tested, but is unmistakably fixture-only.

## 5. Track B — Tomorrow's Data Gate

### B0 — Complete Build 1

The scheduled recorder must produce:

- complete raw and canonical journals;
- `acceptance-report.json` with `passed: true`;
- zero local gaps, malformed frames, and orphaned events;
- reconciled bounded-contract evidence;
- verified manifests and relative checksums;
- `qualification-complete.json` with `result: PASS`.

If any item fails, Build 1 remains open and the production UI retains its last accepted authoritative projection.

### B1 — Build 2A raw replay

Implementation and smoke testing are complete. Qualify the raw replay executable, clock modes, snapshots, deterministic faults, and golden hashes against the first accepted complete session.

### B2 — Build 2B normalized replay

Implementation and real-journal smoke equivalence are complete. Prove raw and normalized input produce identical downstream hashes on the accepted complete session.

### B3 — Replay UI adapter

Add a read-only projection transport and adapter:

```text
replay engine → UI projection → browser adapter → existing components
```

The adapter must preserve snapshot and lineage identifiers. Fixture and replay data cannot be mixed in one view.

Implemented for smoke testing. Replay mode renders recorded market history and explicitly unavailable predictive layers; fixture data is never merged into a replay projection.

### B4 — Replay application test

Test a complete session at multiple replay speeds and in step mode:

- timeline advances deterministically;
- stale/disconnect health appears correctly;
- displayed actual prices match snapshot projections;
- browser refresh does not alter backend results;
- the UI cannot mutate replay state except through explicit playback controls.

This opens authoritative UI-0/UI-1 acceptance. It does not open predictive or option claims.

## 6. Track C — Authoritative Intelligence

These backend builds replace unavailable preview layers in order:

1. Build 3 supplies real mover observations and opens the mover adapter.
2. Build 4 supplies immutable forecasts and opens the forecast cone.
3. Build 5 supplies outcome/calibration evidence.
4. Build 6 supplies contract scenarios and makes the Strike Lab authoritative.
   Its dedicated two-leg engine also supplies atomic defined-risk spread distributions and opens
   the Spread Lab; ranking labels remain separate from immutable evaluation evidence.
5. Builds 7–9 supply simulated orders, fills, positions, exits, and full-stream inspection.
6. Builds 10–12 supply research, setup evidence, resilience, and performance qualification.

Each adapter must fail closed to `UNAVAILABLE` if its required lineage or version fields are absent.

## 7. Track D — Selective Live Layer

1. Build 13 adds shadow gate decisions only.
2. Build 14 adds the isolated human-confirmed live gateway after operational approval.
3. Build 15 adds live/simulation twin comparison.
4. Build 16 adds optional controlled automation after separate approval.

Fixture and replay frontend processes never receive broker-write credentials.

## 8. What Is Missing

### Retired preview work completed before authoritative cutover

- [x] frontend ADR;
- [x] frontend project and dependency lockfile;
- [x] preview data contract and test-only objects (removed from the production bundle);
- [x] application shell and styling;
- [x] SVG predictive chart;
- [x] synchronized call/put pair ladder and scan state machine;
- [x] animation controller;
- [x] requested-versus-active Normal/Extended, SIM/LIVE, and PROD/CERT controls;
- [x] authoritative connection state and broker-round-trip latency display;
- [x] unit, browser, accessibility, and visual tests;
- [x] local start script and documentation.

### Recorded-market replay status

- [ ] accepted full-session Build 1 bundle (scheduled qualification pending);
- [x] raw and normalized replay implementations;
- [x] immutable snapshot builder;
- [x] replay projection transport;
- [x] authoritative projection adapter and recorded-data browser tests;
- [ ] raw/normalized equivalence and UI acceptance on the retained complete session.

### Needed for the real predictive options interface

- [x] mover engine implementation and replay UI adapter (acceptance pending);
- feature and prediction engine;
- candidate ledger and outcome labeler;
- option-chain snapshots and upstream path/volatility/repricing/fill scenario producers;
- candidate-ledger integration for the implemented defined-risk spread optimizer;
- versioned cost/probability/Greeks calculations;
- simulated exchange and position engine;
- research and validation evidence.

### Needed before capital is possible

- validated setup registry;
- performance/recovery qualification;
- shadow gate evidence;
- isolated live gateway and independent risk state;
- broker reconciliation, kill switch, supervised-live approval;
- twin analysis and optional automation approval.

## 9. Execution Order

```text
IMPLEMENTED / VERIFIED ON SMOKE DATA
  A0 → A1 → A2 → A3 → A4 → A5 → A6 → A7
  B1 → B2 → B3 → Build 3 implementation

SCHEDULED COMPLETE-SESSION CHAIN
  B0 → B1 qualification → B2 qualification → B4 → Build 3 qualification

AFTER THAT CHAIN PASSES
  Builds 3–12 with UI adapters opened at their matching gates

LAST
  Builds 13–16 under separate shadow/live/automation authority
```

The immediate assignment is the unattended complete-session chain. Build 3 acceptance remains closed until its prerequisite marker records normalized/raw replay and mover-ranking equivalence on that retained session; Build 4 remains unopened. When that marker verifies, the qualification harness atomically publishes its accepted projection to the UI; the browser discovers the new data through polling without a rebuild.
