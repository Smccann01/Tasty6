# Tasty 6

Tasty 6 is a local-first, event-driven options research and simulation cockpit built around a
short-duration **Wave Trader** operating model. It continuously scans real market data for abnormal
price, volume, option-flow, IV, and liquidity changes; concentrates compute on the few symbols where
action is developing; prebuilds trade expressions before ignition; and then evaluates whether a
5–10 minute market wave still has enough after-cost opportunity to justify a simulated entry.

The browser is an operator view over authoritative backend projections. It does not calculate trades,
invent missing values, or manufacture market state. When data, Greeks, quotes, Wave evidence, or risk
authority are stale or absent, the application stands down and shows the exact blocker.

> **Current authority:** read-only market access plus bounded SIM research. The established SIM path
> is available when its existing gates pass. **Fast Wave remains shadow-only unless a separately
> qualified `FastWaveActivation` is present. Broker-write capability is `NONE`.** TastyCast V4,
> Wave research, OpenAI, replay, and browser components have no broker-write authority.

## How the application works

```text
                          tastytrade REST + DXLink
                                    │
                                    ▼
                     append-only raw + normalized journals
                                    │
                 ┌──────────────────┴──────────────────┐
                 │                                     │
                 ▼                                     ▼
      deterministic replay / learning        live causal market state
                                                       │
                                                       ▼
                                             ACTION HUNTER
                                      broad scan → WATCH → HOT → ATTACK
                                                       │
                             ┌─────────────────────────┴─────────────────────────┐
                             │                                                   │
                             ▼                                                   ▼
                        WARM CLOCK                                           HOT CLOCK
                 TastyCast / Wave context                         250 ms price + flow features
                 option surface + OI terrain                      acceleration + persistence
                 ScenarioSet + structures                                   │
                 static `consider()` preclear                               ▼
                             │                                           FIRE / HOLD
                             ▼                                               │
                     prebuilt magazine                                      │
                  STAGED / ARMED tickets                                    │
                             └──────────────────────┬────────────────────────┘
                                                    ▼
                                     last-look freshness + risk
                                                    │
                                                    ▼
                                         authoritative `consider()`
                                                    │
                                                    ▼
                                             SIM submission
                                                    │
                                                    ▼
                                        Wave / risk position manager
                                                    │
                                                    ▼
                                      outcomes → attribution → learning

                 every lane ─────► WHY NO TRADE? decision trace
                                                    │
                                                    ▼
                              authoritative projections → React cockpit
```
The cockpit includes an authoritative per-symbol **Why no trade?** trace. It shows the independent
attention, warm-magazine, Wave trigger, fire, execution, and position lanes; exact gate facts and
freshness; the primary blocker and next condition; and immutable IDs from snapshot through position.
The trace is a read model only and cannot authorize or modify a trade.

At session close, Tasty 6 compiles every completed SIM trade into a bounded trade episode and runs
seven deterministic shadow learners: ignition, entry timing, structure, execution, management,
gate value, and data reliability. Each learner publishes coverage, missing evidence, conservative
after-cost segment estimates, evidence-day counts, and stable review proposals. Proposals are
tested with an expanding-window, day-blocked walk-forward challenger; completed trades alone never
self-promote. A separate `tasty6-learner-policy` review command can activate only qualified
structure blocks, effective on a later trading date, in SIM. It cannot loosen a gate, alter risk,
authorize broker writes, or use same-day evidence. Every promotion and rollback is append-audited.
The cockpit's learner console shows coverage, missing fields, review status, and active rules.

The continuous session engine follows one growing normalized journal and joins each decision to its
exact market snapshot, forecast, scenario set, option quotes, policy versions, and resulting SIM
lifecycle. Those identities remain attached through replay, research, and the UI so a displayed
result can be traced back to the evidence that produced it.

### Operator cockpit

The React UI provides:

- Wave Chart V2 with a clear actual/forecast split, observed-volume bars, 1m/5m attack horizons,
  15m/30m context, forecast bands, Wave peak/trough, barrier race, OI terrain, lifecycle, and the
  backend-selected attack; the prior option and research chart remains one click away;
- TastyCast paths, horizon probabilities, interval evidence, and model weights;
- a V4 Forecast Center for frozen A0–A5 research controls and campaign evidence;
- a Wave workspace for action, wave state, barrier race, attack, and management evidence;
- captured option pairs, strategy-family comparison, and a two-leg Spread Lab;
- bounded SIM orders, open-position maturity and exit state, and a Daily P&L ledger;
- research populations, strike-model evidence, decision-funnel metrics, runtime health, and audited
  SIM-only operator controls.

The UI consumes same-origin, runtime-validated projections. A visible ticker, transport connection,
or running web server is not market authority by itself. Stale sessions remain inspectable but are
labeled `STALE`, `DISCONNECTED`, and simulation-paused.

During the regular session, twenty seconds without actual DXLink market data forces the recorder to
close and reconnect the socket with bounded backoff. The complete current subscription is restored
in chunks of at most 200 event topics. Mover discovery and option-chain hydration consume the
durable normalized journal independently, so slow REST work cannot backpressure the sole market
socket reader. SIM remains paused until the restored feed produces fresh evidence.

### TastyCast

TastyCast is the operating forecast control. It publishes causal multi-horizon price distributions,
direction probabilities, uncertainty intervals, barrier races, model membership, and structure
advice before option economics are considered.

The V4 Forecast Center compares frozen analytical and empirical controls, retains hierarchical
skill and residual-correlation evidence, and evaluates campaigns with sequential statistics. It is
`RESEARCH_ONLY_NO_PROMOTION_AUTHORITY`: it cannot silently replace the served forecast, prune
candidates, select SIM orders, or authorize live trading.

### Wave Trader

Wave Trader is an isolated challenger implementing:

```text
SCAN → DETECT → FOCUS → ATTACK → MANAGE → LEARN
```

It combines bounded action scanning, causal flow windows, OI terrain, stateful wave detection,
short-horizon barrier races, real-contract selection, risk-first management, and post-hoc labels.
The fast-entry slice keeps up to four exact vertical candidates per symbol and side staged on an
independent warm worker. The worker owns ScenarioSet construction, four-family spread generation,
evaluation, and static `consider()` preclear. Ordinary TastyCast abstention no longer blocks a
directional ticket; only a fresh cached forecast that strongly opposes the breakout can veto it.
The market-event hot path requires an actual break beyond a causal pre-ignition range, aligned
velocity, and one second of persistence. It never waits for forecast inference, chain crawling,
structure search, or audit writes. At fire time fresh quotes, remaining excursion, positive
after-cost economics, and bounded portfolio risk must still pass before the authoritative
`consider()` binds the exact candidate for SIM submission.

Modeled POP remains recorded for calibration and trade attribution, but it has no entry-gate or
ranking authority. The former POP-floor admission-exploration sampler is retired; directional
breakout SIM trades now supply the learner with the relevant completed-trade evidence directly.
Missing fast qualification activates the bounded `SIM_LEARNING_ACTIVE` lane rather than a no-op
shadow lane. A valid `FastWaveActivation` marks the same broker-disabled path as
`QUALIFIED_SIM_ACTIVE`; neither state grants live broker-write authority. See
[`docs/wave-trader.md`](docs/wave-trader.md).

OpenAI tactical and post-session research workflows are optional, read-only, schema-constrained,
and invoked with `store: false`. They can assess evidence or propose replay experiments; they have no
policy, promotion, risk, execution, or broker tools.

## Authority and safety model

- Market acquisition is bounded and read-only. Broker credentials are loaded from GNOME Secret
  Service and must never be committed to the repository.
- Replay, research, forecasts, the browser, simulated execution, and shadow policies always publish
  broker-write capability `NONE`.
- Future observations enter only delayed-label and outcome paths; they cannot flow backward into a
  causal decision.
- Missing, stale, mismatched, oversized, or excess-authority evidence fails closed instead of being
  estimated in the browser.
- Research challengers cannot self-promote. Activation artifacts are versioned, evidence-bound, and
  restricted to their qualified SIM scope.
- Live submission is physically isolated in a separate gateway. It requires an active validated
  setup, health and risk gates, an exact order fingerprint, the typed phrase `Trade-`, and a
  short-lived single-use order-bound ARM lease.
- Selecting LIVE in the UI changes only a requested context; it never unlocks or arms trading.

## Current status

The deterministic software path is implemented from capture through replay, forecasting, bounded
focus, Wave detection, prebuilt candidate staging, fast trigger evaluation, simulated execution,
position management, research, qualification tooling, and guarded live plumbing.

The current operator stack includes:

- **Wave Chart V2** as the default live visualization, with 1m/5m operating views and 15m/30m
  context views;
- an authoritative per-symbol **Why no trade?** trace covering source health, attention, warm
  magazine, Wave trigger, fire, execution, and position stages;
- bounded 20-watch / 5-hot / 3-attack focus allocation;
- live OI terrain from DXLink Summary data;
- a two-clock fast-entry design with prebuilt magazines and a 250 ms hot feature path;
- fail-closed quote, Greek, POP, EV, liquidity, risk, remaining-excursion, and final `consider()`
  gates;
- automatic DXLink stale/protocol recovery with subscription restoration;
- change-only durable decision-trace evidence for replay and qualification.

Fast Wave software is **implemented but empirically unqualified by default**. It must pass its own
chronological multi-session qualification before a content-bound SIM activation can be issued.
Broker-write capability remains `NONE`.

Empirical promotion remains deliberately separate from implementation. Complete regular-session
evidence, multi-session Wave/Fast-Wave qualification, forecast/strategy validation, and live setup
promotion remain open. A simulated fill or healthy service proves plumbing, not trading edge.
Detailed acceptance history is maintained in [`docs/build-status.md`](docs/build-status.md).
## Run locally

Build the Rust workspace and install the locked UI dependencies:

```bash
cargo build --release --workspace

cd ui
npm ci
npm run build
npm test
cd ..
```

With an authoritative projection present, start the loopback UI:

```bash
./scripts/start-tasty6-ui.sh
```

Open `http://127.0.0.1:4173`.

Run a bounded production read-only/SIM session for SPY:

```bash
./scripts/run-read-only-market-session.sh 28800 SPY
```

This starts the recorder, forecast sidecar, continuous session engine, and qualification sidecar.
It requires the release executables, configured read-only credentials, and at least 20 GiB of free
space. It does not start ARM or the live gateway and always publishes PROD/SIM with broker write
`NONE`.

Before a scheduled session, use the consolidated morning startup/readiness gate:

```bash
# Static readiness only
./scripts/tasty6-morning-startup.sh

# Readiness + start the user-level market session
./scripts/tasty6-morning-startup.sh --start-session
```

The morning gate verifies source/release identity, disk headroom, broker-write isolation, read-only
projection health, V3.1 preflight, runtime source state, Fast Wave activation state, focus,
magazine health, decision-trace audit health, and the primary symbol's exact blocker/next condition.

The lower-level readiness/status tools remain available:

```bash
./scripts/sim-morning-readiness.sh --infrastructure-only
./scripts/sim-morning-readiness.sh --strict
./scripts/market-session-status.sh
```

The strict check intentionally fails unless the projection reports
`ACTIVE_SIMULATION_EXECUTION`. Systemd units for the UI, projection server, scheduled market
session, and qualified pipeline are under [`ops/systemd`](ops/systemd).
### Replay the Wave path

Each JSONL input line is one chronological `WaveFrame`; output is one `WaveEvaluation` per line:

```bash
cargo run -p tasty6-wave-app --bin tasty6-wave -- \
  frames.jsonl --output wave-evaluations.jsonl
```

The output authority is always `SIM_RESEARCH_ONLY_NO_BROKER_WRITE_AUTHORITY`. Research training,
labeling, qualification, activation, tactical assessment, and analyst commands are documented in
[`docs/wave-trader.md`](docs/wave-trader.md).

## Verification

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --all-targets

cd ui
npm run typecheck
npm run lint
npm test -- --run
npm run build
```

## Repository map

| Path | Purpose |
|---|---|
| [`core`](core) | Identity, authority, permissions, lifecycle, and configuration contracts |
| [`journal`](journal) | Append-only framed evidence, manifests, archives, and storage reports |
| [`market`](market) | tastytrade/DXLink acquisition, normalization, subscriptions, and credentials |
| [`movers`](movers) | Session-relative mover ranking and bounded focus rotation |
| [`prediction`](prediction) | Deterministic baseline predictions and evaluation dispositions |
| [`tastycast`](tastycast) | Served ensemble, barrier forecasts, V4 research, and campaign evidence |
| [`wave`](wave) | Wave Trader domain, models, gates, management, learning, and qualification |
| [`options`](options) | Scenario repricing, contracts, spreads, ranking, and shadow qualification |
| [`simulation`](simulation) | Conservative atomic simulated execution |
| [`positions`](positions) | Deterministic position lifecycle and risk-first exits |
| [`replay`](replay) | Deterministic reconstruction and authoritative projections |
| [`apps`](apps) | Recorder, sidecars, session engine, gateways, compilers, and CLI applications |
| [`ui`](ui) | React/TypeScript operator cockpit and runtime projection adapter |
| [`scripts`](scripts) | Bounded operating, replay, readiness, and qualification workflows |

## Documentation

- [`Tasty6_Architecture.md`](Tasty6_Architecture.md) — as-built architecture, data flow, and
  operational truth.
- [`Tasty6_MASTER_BUILD.md`](Tasty6_MASTER_BUILD.md) — implementation sequence and acceptance
  gates.
- [`docs/build-status.md`](docs/build-status.md) — chronological implementation and verification
  record.
- [`docs/sim-morning-runbook.md`](docs/sim-morning-runbook.md) — continuous SIM operating runbook.
- [`docs/performance-p1.md`](docs/performance-p1.md) — runtime telemetry and performance contract.
- [`docs/storage-policy.md`](docs/storage-policy.md) — bounded retention and verified compaction.
- [`docs/complete-simulation-pipeline.md`](docs/complete-simulation-pipeline.md) — finished-session
  research pipeline.
- [`docs/wave-trader.md`](docs/wave-trader.md) — Wave contracts, commands, qualification, and
  authority boundaries.
- [`docs/programs/TastyCast_V4_Master_Program.md`](docs/programs/TastyCast_V4_Master_Program.md) —
  frozen V4 research program.
