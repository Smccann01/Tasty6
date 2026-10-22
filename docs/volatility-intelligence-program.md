# Tasty6 volatility intelligence program

## Authority

All components in this program are replay, research, shadow, or SIM only. They have no broker-write capability. A qualification pass means `PASS_FOR_SIM_REVIEW`; it never promotes itself or creates a live activation.

## Implemented topology

```text
recorded Quote/Greeks/Summary + chain metadata
                    │
                    ▼
         deterministic multi-expiry roster
                    │
                    ▼
 Black-76 inversion → raw SVI → residuals/arbitrage diagnostics
                    │
     causal expected RV + VoV + jump + hedge-cost penalty
                    │
                    ▼
                 VRP*
                    │
        OI + gamma/vanna/charm + sign confidence
                    │
                    ▼
            structure/regime state
                    │
        TastyCast forecast + variance permission
                    │
                    ▼
        shadow strategy-expression decision
                    │
     existing defined-risk candidate lab and SIM exchange
                    │
        shadow hedge + fixed-point P&L attribution
                    │
            bounded learning evidence
```

## Phase gates

| Phase | Deliverable | Current implementation |
|---|---|---|
| 0 | Contracts, units, authority ADRs, separate experiment IDs | Implemented |
| 1 | Black-76, inversion, raw SVI, parity forward, butterfly/calendar checks, RV, VoV, VRP* | Implemented with deterministic tests |
| 2 | Multi-expiry capture, journal adapter, replay sidecar, immutable evidence chain | Continuous read-only service is operational and publishes atomically after causal warmup; incremental journal checkpointing remains open |
| 3 | Strategy-local permission and counterfactual expression selector | Continuous forecast-aware shadow selection and read-only cockpit projection are operational; exact candidate/execution authority remains deliberately separate |
| 4 | Defined-risk variance mapping, management advisory, and shadow futures hedge intent | Implemented by `tasty6-variance-sim` and the volatility report; no hedge or exit routing |
| 5 | Reconciled volatility P&L attribution and candidate feature lineage | Contracts and ledger projection implemented; close/learner integration remains open |
| 6 | Frozen-population qualification | Evaluator implemented; no independent real-data campaign has passed yet |
| 7 | Sandbox/live review boundary | Not activated; existing gateway controls remain intact |

## Required operating sequence

1. Record a complete multi-expiry surface population.
2. Produce replay reports and immutable evidence events.
3. Run the new selector beside the control without changing control decisions.
4. Use `tasty6-variance-sim` to bind matching prediction/snapshot lineage and run only the permitted defined-risk structures through the existing candidate lab and SIM path.
5. Record shadow hedge intents and hypothetical futures fills.
6. Reconcile attribution and compile delayed outcomes.
7. Freeze the campaign population and run qualification.
8. Review any `PASS_FOR_SIM_REVIEW` artifact manually. Live consideration remains a separate future campaign.

## Commands

Capture one dedicated retail research surface without changing the mover roster or enabling writes:

```bash
cargo run -p tasty6-recorder -- \
  --symbol SPY \
  --surface-research \
  --dynamic-mover-options=false \
  --surface-max-expirations 4 \
  --surface-contracts-per-expiration 12 \
  --duration-seconds 1800
```

Convert that canonical journal into a causal, freshness-checked research input. The adapter derives
fixed-interval returns, a fixed-contract VoV history, and per-expiry forwards from put/call parity:

```bash
cargo run -p tasty6-volatility-app --bin tasty6-volatility-journal -- \
  data/recordings/SESSION/normalized.t6j \
  --underlying SPY \
  --candidate-input candidate-input.json \
  --output volatility-input.json
```

`--candidate-input` is optional for surface-only research. When present, its decision timestamp is
the causal journal cutoff, its exact prediction/snapshot IDs are preserved, and the forecast view is
derived from its probability-weighted scenario paths. This is the supported lineage into
`tasty6-variance-sim`.

For continuous surface research, `--forecast-projection` accepts the current read-only projection.
It preserves forecast identity and bias for shadow strategy selection but never supplies candidate or
execution authority. The two inputs are mutually exclusive.

An optional `--management-context management.json` attaches a shadow-only position-management
advisory. The file contract is:

```json
{
  "positionId": "SIM/example",
  "exposure": "SHORT_VARIANCE",
  "entrySurfaceId": "00000000-0000-0000-0000-000000000000",
  "entryVrpStar": 0.02,
  "projectedDeltaError": 25.0
}
```

The resulting `managementDecision` can only emit an advisory such as `HOLD`, `HEDGE_REVIEW`,
`RISK_EXIT_REVIEW`, or `MANAGEMENT_BLOCKED`; it cannot mutate the position manager or create an
order.

The operating position projection separately publishes `exitDeadline` as the soft scratch-review
time and `hardExitDeadline` as the unconditional maximum hold. A losing position may intentionally
remain `HOLD` after the scratch review while it waits for a stop, reversal, or hard ceiling; the UI
labels these timestamps separately.

Build a complete research evidence bundle from a frozen input:

```bash
cargo run -p tasty6-volatility-app --bin tasty6-volatility -- \
  input.json --output volatility-report.json
```

Run the journal adapter, evidence engine, and—when a candidate is supplied—the lineage-checked SIM
bridge as one fail-closed batch:

```bash
scripts/run-volatility-shadow.sh \
  data/recordings/SESSION/normalized.t6j SPY data/volatility/SESSION \
  candidate-input.json
```

Run the continuous multi-expiry, read-only shadow service:

```bash
systemctl --user enable --now tasty6-volatility-shadow.service
```

The service records a fixed 4-expiry roster, waits for 20 causal return observations and 10
fixed-contract volatility observations, and then atomically publishes the latest valid report. Its
status is written separately to `data/operations/volatility-shadow-status.json`; a warming or failed
attempt never overwrites the last valid report.

Bind that report to a lineage-matching candidate input and run only supported, permitted structures:

```bash
cargo run -p tasty6-volatility-app --bin tasty6-variance-sim -- \
  candidate-input.json volatility-report.json \
  --evidence-ledger candidate-evidence.sqlite \
  --output variance-sim-report.json
```

Evaluate a frozen population against a preregistered policy:

```bash
cargo run -p tasty6-volatility-app --bin tasty6-volatility-qualify -- \
  qualification-input.json --output qualification-report.json
```

Verify the broker boundary:

```bash
scripts/check-volatility-boundary.sh
```

The projection service exposes a configured latest report at
`/projection-api/volatility?symbol=SPY`. The cockpit loads this independently, so unavailable or
stale volatility evidence does not blank the underlying market view. When the live producer has not
yet published its first frame, the endpoint returns `425 Too Early` with a validated pipeline-status
body and the cockpit displays `WARMING` instead of presenting an older report as current.

## Product separation

- `SPEC_REPLICATION_SPX_ES`: European-style, cash-settled SPX research with ES shadow hedging.
- `PLUMBING_RETAIL_SPY_MES`: retail plumbing experiment; American exercise and dividend behavior remain explicit limitations.

Evidence from the two campaigns must never be pooled.

## Failure semantics

- Missing is never zero.
- No admissible SVI fit means `UNAVAILABLE`.
- Excess fit error or calendar inversion means degraded research authority.
- Unknown dealer sign produces no signed exposure.
- One gamma observation cannot flip a confirmed regime.
- Surface or stress failure can block short variance but cannot block unrelated directional strategies.
- Attribution residual above tolerance remains visible and fails its gate.
- Qualification never writes policy or execution authority.
