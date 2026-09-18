# Complete Simulation Pipeline

`scripts/run-complete-simulation-pipeline.sh` is the hard-gated Build 2B through Build 10 runner.
It consumes one immutable recorder directory and produces a new, non-overwritable evidence bundle.
It has no broker-write capability.

```bash
./scripts/run-complete-simulation-pipeline.sh \
  data/recordings/session-YYYYMMDD-SPY \
  data/pipeline/session-YYYYMMDD-SPY
```

The runner executes, in order:

1. compact normalized replay;
2. multi-symbol mover observations and the daily tracking roster;
3. complete prediction frames with causal five-minute mover lineage;
4. delayed outcome labeling;
5. a point-in-time option surface selected early enough to retain the full future horizon;
6. side-aware two-leg scenario distributions and candidate lifecycle persistence;
7. conservative simulated execution for a bounded, diversified set of spread experiments from
   each frame while retaining every generated candidate in the research ledger;
8. reconstructable simulated-position handoff and exit-policy management;
9. the immutable research-population ledger and metrics;
10. a browser projection containing the available forecast, spreads, and managed positions;
11. checksum verification of the complete evidence chain.

Every stage refuses to overwrite prior evidence. The runner stops immediately if a prerequisite is
missing or unsafe. Fresh option inputs use live-quality authority. Bounded stale inputs may enter only
as `RESEARCH_ONLY_STALE`: they can generate governed simulation experiments but the candidate layer
forcibly clears every promotion/ranking category. Missing calibration remains explicit and likewise
blocks promotion.

The default completeness and capacity envelope is measurable: every configured symbol × 30-second
decision frame × horizon is declared, every usable frame evaluates its full candidate distribution,
at most eight diversified orders are opened per frame, and open positions are evaluated at a
deterministic one-second replay cadence. These values can be changed only through the explicit
`TASTY6_DECISION_INTERVAL_SECONDS`, `TASTY6_MAX_SIMULATION_ORDERS_PER_FRAME`, and
`TASTY6_POSITION_EVALUATION_INTERVAL_MS` environment settings; the resulting values are recorded in
stage reports.

## Position capacity soak

The independently executable position-manager soak measures the highest-priority path with at least
500 concurrent positions:

```bash
target/release/tasty6-positions soak \
  --output data/qualification/position-soak.json \
  --positions 500 \
  --iterations 100
```

This proves only position-manager capacity and latency. It does not substitute for full-session
event-to-snapshot, snapshot-to-prediction, memory, sequence-integrity, or recovery evidence.

## Accepted-session handoff

`scripts/run-qualified-complete-pipeline.sh YYYYMMDD [SYMBOL]` is the guarded closing-session
handoff. It refuses to run until the Build 3 marker is a checksum-verified `PASS`, reuses an already
complete non-overwritable output when safely restarted, verifies the Build 9 and Build 10 reports,
and atomically publishes only a `brokerWriteCapability=NONE` browser projection. If the currently
published UI has a broader daily mover roster than a focused qualification capture, the handoff
retains that broader default and records `RETAINED_BROADER_DEFAULT`; the accepted focused projection
remains in its immutable pipeline bundle. The systemd path
unit `tasty6-qualified-pipeline@.path` watches for that marker so the chain survives terminal or UI
process restarts. After replacing the immutable per-symbol view directory, the handoff restarts the
local UI service so Vite refreshes its startup-time public-file index.

## Safety boundary

The complete simulation runner cannot submit broker orders. Shadow gating, the ARM server, and the
live gateway are separate executables. The UI ARM endpoint can issue only a short-lived, exact-order,
memory-only lease after the operator types `Trade-`; it exposes no broker-submission route. Direct
broker submission additionally requires the explicit broker-write switch, final fingerprint, final
ticket confirmation, independent risk approval, dry run, reconciliation, and (in production) the
second exact approval phrase.
