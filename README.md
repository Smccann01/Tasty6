# Tasty 6

Tasty 6 is a prediction-first options-trading research laboratory. The authoritative design documents are:

- `Tasty6_Architecture.md` — system boundaries and invariants.
- `Tasty6_MASTER_BUILD.md` — implementation order and acceptance gates.
- `docs/next-phases-plan.md` — gated execution roadmap, including the Predictive Path / Strike Lab UI milestones.
- `docs/app-build-plan.md` — application sequence and authoritative replay/live UI boundaries.
- `docs/performance-p1.md` — current performance telemetry, warm-checkpoint, optimization, and qualification contract.
- `docs/programs/TastyCast_V4_Master_Program.md` — frozen V4 research/shadow forecasting program.
- `docs/programs/TastyCast_V4_Skill_Matrix.md` — V4.1 hierarchical skill and residual-correlation memory.
- `docs/programs/TastyCast_V4_Campaign_Manifest.md` — V4.2 campaign identity and sequential promotion.
- `docs/wave-trader.md` — SIM/research-only Wave Trader contracts, operating path, and authority gates.

The implementation is a Rust modular monolith. Python may be introduced later for offline research, but authoritative event processing, replay, risk, and execution state remain in the deterministic Rust core.

The new `tasty6-wave` crate implements the deterministic SCAN → DETECT → FOCUS → ATTACK →
MANAGE → LEARN path as an isolated challenger. It is intentionally not connected to broker writes
or promoted into the continuous session engine. The `tasty6-wave` executable accepts chronological
causal JSONL frames for replay and SIM research; see `docs/wave-trader.md`.

## Current build

Builds 0–16 are implemented behind their intended authority boundaries: deterministic capture and
replay, movers, causal forecasts and labels, option/spread distributions, bounded simulated
execution, position management, research populations, immutable setup registry, shadow gating,
qualification, ARM-protected confirmed-live plumbing, twin analysis, and controlled-automation
checks. Empirical acceptance is deliberately separate: the complete 2026-09-16 session is still
retained and qualified for its stated capture/replay scope, but the combined continuous session
engine still requires a complete regular-session qualification. No setup is validated or promoted,
automation is off, and no live order has been submitted.

The continuous operating producer now connects real market data, movers, TastyCast forecasts,
shared ScenarioSets, fresh option/spread evaluation, a bounded intraday SIM selector, the
deterministic simulated exchange, position management/pins, and in-progress research projections.
It remains simulation-only, uncalibrated, and unvalidated; symbols without fresh option authority
remain reference-only. The complete regular-session closed-loop and performance gates are still
open. See `docs/sim-morning-runbook.md` and `docs/performance-p1.md`; neither infrastructure
readiness nor a simulated fill is evidence of trading edge or LIVE authority.

Run the complete workspace checks with:

```bash
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

See `docs/build-1-runbook.md` for the read-only full-session recorder, `docs/build-2a-runbook.md` for deterministic raw replay, `docs/build-2b-runbook.md` for normalized equivalence, and `docs/build-3-runbook.md` for mover qualification. Credentials are loaded only from GNOME Secret Service; repository files must never contain broker secrets or transient tokens.

## Authoritative market UI

The browser loads only a same-origin authoritative recorded/live projection. There is no fixture
fallback and the replay application has no broker-order capability. It displays `LIVE LOCKED`. The
separate isolated gateway requires the exact typed phrase `Trade-` and a short-lived, single-use,
order-bound server lease before its broker submission path can proceed; it remains disabled in the
default replay projection:

```bash
cd ui
npm ci
npm run build
npm test
npm run test:e2e
../scripts/start-tasty6-ui.sh
```

Open `http://127.0.0.1:4173`. The browser performs one initial same-origin load and then consumes
coalesced SSE updates from the read-only projection server; it rejects cross-origin or invalid
projections. The header can request Normal/Extended hours, SIM/LIVE execution, and PROD/CERT broker
environments. A request is not shown as active until the backend projection confirms it; selecting
LIVE never unlocks or arms trading. Connection status and broker round-trip latency are authoritative
projection fields, so replay reports `REPLAY READY`, a stopped live-read-only session reports
`DISCONNECTED`, and both report `latency n/a` unless a real broker round trip was measured. Forecasts, option
economics, and spread evidence render as unavailable until their authoritative backend inputs
publish them.

On this workstation a persistent weekday timer starts the seven-hour production read-only market
session at 08:15 America/Chicago. Inspect both readiness levels with:

```bash
./scripts/sim-morning-readiness.sh --infrastructure-only
./scripts/sim-morning-readiness.sh --strict
./scripts/market-session-status.sh
```

The strict check intentionally fails until `availability.simulation` is
`ACTIVE_SIMULATION_EXECUTION`.

For a UI that survives shell closure and restarts after failure, the repository supplies
`ops/systemd/tasty6-ui.service`. On this workstation it is linked into the user service manager and
enabled; inspect it with `systemctl --user status tasty6-ui.service`.

The isolated gateway can also perform a read-only production/certification reconciliation and
create a hybrid projection that preserves recorded market/model evidence while attaching current
broker positions. External positions are deliberately labeled `MANAGEMENT_BLOCKED` until they have
Tasty 6 prediction/candidate lineage and an explicit exit policy; this workflow has no order call:

```bash
target/release/tasty6-live-gateway reconcile-broker \
  --environment prod \
  --output /tmp/tasty6-reconciliation.json

target/release/tasty6-live-gateway project-live-positions \
  ui/public/replay-view.json \
  --environment prod \
  --output /tmp/tasty6-hybrid-view.json
```

The projection is a timestamped snapshot, not a continuously connected market feed. Publish or
refresh it only through an operator-controlled read-only workflow; never infer an exit policy for
an external broker position.

The guarded one-shot publisher performs that archive/validate/atomic-publish sequence and restarts
the local UI:

```bash
./scripts/refresh-live-positions.sh prod
```

It always preserves `SIM`, broker-write `NONE`, and the recorded market/model evidence. Run it again
to refresh account truth; it deliberately does not poll the broker indefinitely.

The spread executable consumes one frozen JSON input containing prediction/snapshot lineage,
point-in-time option quotes, versioned scenario paths, exit policy, calibration curve, and ranking
policy. It can atomically publish both full research evidence and a strict UI fragment:

```bash
cargo run --release --bin tasty6-candidates -- \
  --input candidate-run.json \
  --output candidate-evidence.json \
  --ui-output spread-ui-fragment.json
```

It has no market-fetch or broker-write capability and supplies no default or fake inputs.

Outside regular hours, the real read-only acquisition and UI path can be checked with an overnight-eligible equity:

```bash
./scripts/run-extended-hours-smoke.sh 120 SPY
```

See `docs/extended-hours-smoke.md`. This smoke workflow is separate from—and cannot satisfy—the complete-session Build 1 acceptance gate.

The continuous read-only operating path can be launched for a bounded session with:

```bash
./scripts/run-read-only-market-session.sh 28800 SPY
```

This starts one production read-only recorder plus `tasty6-session-engine`. The engine follows the
growing normalized journal, runs bounded mover tracking and unvalidated causal baselines, and
atomically publishes focused views into the existing SSE UI. It always reports PROD/SIM and broker
write `NONE`; it does not start ARM or the live gateway. Fresh option contracts and spreads remain
unavailable until the captured quote/Greek evidence satisfies the strict ScenarioSet authority
contract.

The Wave Trader upgrade is an isolated SIM/research challenger. Its deterministic replay, model
research, OpenAI shadow analysis, identical-tape qualification, and governed SIM activation commands
are documented in [`docs/wave-trader.md`](docs/wave-trader.md). A Wave sidecar can publish bounded
latest evidence for the session engine and dedicated UI workspace; it cannot grant broker-write
authority or bypass the existing `consider()`/risk path.

An experimental causal-baseline evaluator can score a sufficiently long recorded after-hours replay without inventing UI forecasts or opening the formal Build 4 gate:

```bash
target/release/tasty6-predict evaluate-after-hours \
  data/extended-hours/<session>/replay \
  --output-dir data/extended-hours/<session>/prediction-baselines \
  --symbol SPY
```

See `docs/after-hours-prediction-testing.md`. Its fixed prior, momentum, and mean-reversion results are research diagnostics only; one short overnight session is not validation or evidence of trading edge.

The forecast-to-option diagnostic links one recorded causal forecast to exact option Quote and Greeks events while enforcing provider-source freshness:

```bash
target/release/tasty6-option-model \
  data/extended-hours/<session>/replay/canonical.t6j \
  --prediction-records data/extended-hours/<session>/prediction-baselines/predictions.jsonl \
  --output data/extended-hours/<session>/option-model-strict.json \
  --model momentum \
  --horizon-seconds 60
```

See `docs/option-model-testing.md`. Strict mode fails closed on stale or non-source-timed inputs. The
single-projection stale-research flag is diagnostic only. The separate bounded full-stream bridge may
feed explicitly labeled simulation experiments, while the candidate policy clears every promotion
ranking and prevents gate or live execution authority.

The complete read-only research/simulation chain can be run over a finished recorder session with:

```bash
./scripts/run-complete-simulation-pipeline.sh \
  data/recordings/session-YYYYMMDD-SPY \
  data/pipeline/session-YYYYMMDD-SPY
```

See `docs/complete-simulation-pipeline.md`. The workflow is non-overwriting and stops at any stale,
incomplete, inconsistent, or uncalibrated authority boundary.

For a broad finished recording, the daily top-up/top-down roster can be projected with a causal
forecast and delayed-label stream for every admitted symbol, rather than only the primary SPY
slice:

```bash
./scripts/run-multi-mover-predictions.sh \
  data/recordings/full-YYYYMMDD-SPY \
  data/multi-mover/full-YYYYMMDD-SPY
```

This stage replays and ranks once, then runs the same deterministic prediction contract separately
for every symbol admitted during the session. Frames before admission or after release are retained
as `INELIGIBLE_NOT_IN_ROSTER`, not predictions. It emits checksum-verified
`ui/views/<SYMBOL>.json` files and requires zero missing configured decision frames. It remains
read-only and publishes broker-write capability `NONE`. It does not attach option/spread evidence for a mover unless that recording
actually contains the mover's point-in-time option quotes and Greeks; missing option inputs remain
visibly unavailable.

The next read-only recorder can hydrate real bounded option subscriptions for that daily roster
through the same single feed owner:

```bash
target/release/tasty6-recorder \
  --symbol SPY \
  --max-contracts 4 \
  --max-mover-symbols 100 \
  --option-underlyings-file data/multi-mover/full-YYYYMMDD-SPY/movers/tracking-roster.json \
  --duration-seconds 24000 \
  --session-name roster-options-YYYYMMDD-SPY
```

SPY is always retained, roots are deduplicated, and the option-root count is capped at 20. The
contract bound applies per root. The recorder captures every REST response before parsing and uses
one DXLink connection for the mover universe plus all selected option contracts. This input is
explicit and restart-bound: changing the roster creates a new session/config hash rather than
silently mutating a running evidence stream.

For a retained qualified session, `scripts/run-qualified-complete-pipeline.sh YYYYMMDD` first
verifies the Build 3 acceptance marker, then runs the complete non-routing pipeline and atomically
publishes its validated read-only projection. The matching
`tasty6-qualified-pipeline@.path` user unit can perform that handoff automatically after the closing
qualification chain finishes. Existing UI projections are moved into dated history before publish;
the script refuses any projection whose broker-write capability is not `NONE`.
