# Tasty 6

Tasty 6 is a local-first options research and simulation cockpit. It captures real market data,
replays it deterministically, produces causal underlying forecasts, evaluates real option contracts
and defined-risk spreads after modeled costs, and runs eligible ideas through bounded simulated
execution and position management.

The browser is an operator view over authoritative backend projections. It does not calculate
trades, fabricate missing values, or fall back to demo fixtures. When evidence is stale or absent,
the application shows that state explicitly.

> **Current authority:** read-only market access and SIM research. No setup is validated for live
> deployment, automation is off, and no live order has been submitted. Forecast, research, Wave,
> OpenAI, replay, and browser components have no broker-write authority.

## How the application works

```text
tastytrade REST + DXLink
          │
          ▼
 append-only raw and normalized journals
          │
          ├──────────────► deterministic replay and post-session learning
          │
          ▼
 movers + TastyCast forecasts + optional Wave evidence
          │
          ▼
 warm path: shared ScenarioSet → option/spread evaluation → pre-cleared magazine
          │                                      │
          │                         immutable ARMED tickets (3 s TTL)
          │                                      ▼
 market ticks → 250 ms hot features → 1 s entry / protected 500 ms reversal → last-look risk → SIM
                                                        │
                                                        ▼
                                              position manager → research ledger
          │
          ▼
 authoritative projections → loopback SSE server → React operator UI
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
- visible one-shot protection state, direction, trigger, generation, and reversal usage on each
  protected SIM position;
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
independent warm worker. The worker owns direction-conditioned breakout ScenarioSets, four-family
spread generation, evaluation, and static `consider()` preclear. The conditional 65/25/10
continuation/failure/stall mixture is an explicit SIM-learning prior; TastyCast supplies its move
magnitude and retains hard-veto authority. Ordinary TastyCast abstention no longer blocks a
directional ticket; only a fresh cached forecast that strongly opposes the breakout can veto it.
The market-event hot path requires an actual break beyond a causal pre-ignition range, aligned
velocity, and one second of persistence. It never waits for forecast inference, chain crawling,
structure search, or audit writes. At fire time fresh quotes, remaining excursion, positive
after-cost economics, and bounded portfolio risk must still pass before the authoritative
`consider()` binds the exact candidate for SIM submission.

Every new hot-path trade must begin with a fresh opposite-side protection shelf and one reserved
daily-order slot. Protection watches adverse excursion from the post-fill liquidation baseline at
−6%; after two healthy one-second marks at or below −10%, it becomes eligible. Only then can a
500 ms opposite breakout close the original first and attempt one same-or-smaller-risk reversal.
The chain may reverse exactly once: the child is generation one and cannot spawn another child.
If its fresh ticket or any final gate fails, the system remains flat instead of reopening the
original. A submitted replacement remains `REVERSAL_REQUESTED` until its complete spread fill is
confirmed; rejection, cancellation, or expiry records `FLATTENED` and cannot retry. The reversal
targets total chain P&L of +2% of the root risk; stop, daily-loss, capacity,
freshness, liquidity, `consider()`, and the −40% absolute circuit breaker remain dominant. Normal
stops use adverse excursion from the immediate post-fill conservative liquidation value, so
bid/ask friction cannot arm protection or stop a trade by itself.

Entry economics are coupled to that stop: immediate-liquidation return must be greater than the
configured stop plus 5% return-on-risk headroom. The default −20% stop therefore produces a −15%
entry floor automatically. New ledger rows separately retain fees, entry slippage, opening and
closing spread cost, initial liquidation return, and exit cause; old rows expose missing coverage
instead of receiving reconstructed values.

The compiled session limit is 12 selected orders. Its selected/filled counts and realized losses
are atomically persisted against the America/Chicago trading date, so restarting a process cannot
reset an intraday limit.

The retired profitability-probability metric is no longer computed, stored, ranked, calibrated,
or rendered. Directional breakout SIM trades supply the learner with completed-trade evidence,
target/stop path events, excursion, costs, liquidity, and management outcomes directly.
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

The deterministic software path is implemented from capture through replay, forecasting, option
evaluation, simulated execution, position management, research, qualification tooling, and guarded
live plumbing. The V4 Forecast Center and Wave Trader are integrated as research views without
changing the TastyCast control or broker boundary.

Empirical promotion remains deliberately separate from implementation. Complete regular-session
qualification, multi-session Wave A/B evidence, forecast/strategy validation, and live setup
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

Inspect the scheduled session and its two readiness levels:

```bash
./scripts/sim-morning-readiness.sh --infrastructure-only
./scripts/sim-morning-readiness.sh --strict
./scripts/market-session-status.sh
```

The strict check intentionally fails unless the projection reports
`ACTIVE_SIMULATION_EXECUTION`. Systemd units for the UI, projection server, scheduled market
session, and qualified pipeline are under [`ops/systemd`](ops/systemd). Install them from any
checkout location with:

```bash
./scripts/install-user-services.sh
```

The installer writes the resolved checkout to `~/.config/tasty6/environment`; checked-in units do
not embed a Desktop, Downloads, username, or repository path.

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
