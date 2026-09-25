# Storage and Learning Retention Policy

The source-controlled policy is [`config/storage-policy.json`](../config/storage-policy.json).
Tasty 6 treats ordinary market events as transient observations and preserves their compact causal
interpretation instead of accumulating a permanent tick archive.

| Store | Purpose | Bound |
|---|---|---|
| Current session | Recorder, engine, TastyCast, UI, and audit evidence | Current plus one previous session; live-session root ≤ 12 GiB |
| Learning database | Joined forecast/outcome and completed-SIM-trade examples | ≤ 250,000 forecasts, ≤ 5,000 per horizon/regime, ≤ 100,000 trades, ≤ 2 GiB |
| Conformal state | Recent matured residual/coverage observations | 512 observations per horizon |
| Daily reports | Human-readable forecast and trade summaries | 366 dates |
| Golden replay | Deliberately selected regression fixtures | At most five, compressed and restore-verified |
| UI projections | Current operating read models | Latest state; ordinary projection retention two days |

## End-of-session lifecycle

`scripts/run-read-only-market-session.sh` now executes this order:

```text
finish capture and engines
        ↓
verify raw + normalized journals
        ↓
publish checksum-backed storage report
        ↓
compile forecasts + matured outcomes + closed SIM trades
        ↓
rebuild skill maps and shared conformal state
        ↓
write LEARNING_BUNDLE_VERIFIED marker
        ↓
compact the verified current session's exact transient allowlist
        ↓
retain current + previous session; remove older verified transient sessions
```

Deletion cannot precede compilation. `tasty6-storage-controller` accepts only exact direct
`read-only-*` children, refuses symlinks and path escapes, protects the named current session and
newest retention window, and never removes a golden session. Normal operation deletes an older
session only when its marker names that exact session and says `LEARNING_BUNDLE_VERIFIED`.
The current session is compacted only when the daily runner explicitly supplies
`--compact-current-after-learning`. The controller refuses unverified or golden sessions and
removes only its source-coded allowlist; it does not recursively infer disposable evidence.

The one-time `--dispose-uncompiled-before` migration switch is intentionally absent from the daily
runner. It can dispose of old smoke sessions only when they are strictly older than the explicit
UTC cutoff and contain no TastyCast forecast journal. Its applied plan is retained in
`data/learning/migration-retention-report.json`.

## Durable learning record

`tasty6-learning-compiler` joins immutable forecast vintages to delayed outcomes and stores compact
Zstandard-compressed causal payloads in `data/learning/learning.sqlite`. It keeps direction,
terminal-return and distribution scores, coverage, MFE, MAE, realized path volatility, regime,
quality, agreement, and lineage. Completed SIM trades are stored separately with structure,
candidate/prediction lineage, realized P&L, and return on defined risk. New trade episodes also
retain the compact decision facts needed by seven specialized learners: ignition, entry timing,
structure, execution, management, gate value, and reliability. The gate learner uses matured
rejected-trade counterfactuals; it never treats an executed trade as proof of a rejected outcome.

The compiler atomically publishes `data/learning/trade-multi-learner-shadow.json`. Every learner
reports evidence coverage and conservative, prior-shrunk after-cost segment results. Missing
historical fields remain gaps. Evidence sufficiency is named
`EVIDENCE_SUFFICIENT_FOR_REVIEW`, not “ready,” because it grants no authority. Negative segments
produce stable recommendations and an expanding-window, day-blocked walk-forward comparison. The
artifact is permanently `SHADOW_ONLY_NO_EXECUTION_AUTHORITY`; it cannot rewrite an operating
threshold or policy.

`tasty6-learner-policy promote` requires a recommendation with positive, non-concentrated
out-of-sample improvement and an explicit reviewer/reason. Its separately identity-bound
`trade-learner-activation.json` becomes effective on a later weekday and can only add a
SIM-selection structure block. It cannot lower admission floors, extend freshness, increase risk,
change exits, or authorize a broker write. `rollback` creates a superseding activation and both
operations append to `trade-learner-policy-audit.jsonl`. The scheduled runner reads the activation
only at session start; the cockpit reads learner evidence through a bounded read-only endpoint.
That endpoint and morning preflight require `trade-multi-learner-shadow.marker.json` to match the
artifact SHA-256, learner version, authority, cutoff, and episode count. Rebuilding the derived
learner report therefore does not silently invalidate or rewrite an older verified session bundle.

An intraday restart after learning compilation does not consume evidence from that same trading
date. The runner attaches shadow models and V4 skill evidence only when their cutoff is before the
current date. If the bounded calibration database contains current-date forecasts, the restarted
sidecar uses an isolated empty calibration state for that session. Same-day artifacts remain on disk
for the next trading date; they are neither deleted nor allowed to block market-data startup.
The compiler's `--rebuild-trade-learners-only` maintenance mode regenerates this derived artifact
from the bounded database after taxonomy/compiler upgrades; it does not need or reopen deleted raw
market journals.

The compiler uses deterministic bounded sampling for the research population and a separate recent
window for calibration. It atomically rebuilds
`data/learning/calibration/adaptive-conformal-state.json`; the sidecar loads this shared state in
future sessions. This is learning continuity, not validation or promotion authority.

The database is fail-closed above 2 GiB. Row bounds mean it converges to a fixed maximum instead of
growing with every trading day. Daily JSON reports are similarly capped at 366.

## Replay policy

Replay does not feed the live forecaster and is not required for normal daily learning. It is an
engineering facility for deterministic regression, fault injection, and reproducing selected
cases. Ordinary raw and normalized journals and other allowlisted runtime caches are deleted after
verified learning compilation. Status, reports, logs, checksums, the verified-learning marker, and
the compact learning database remain.

Only an operator may promote a session with `scripts/promote-golden-session.sh`. Promotion requires
an existing verified learning bundle, builds manifests for raw and normalized journals, writes
Zstandard archives, restores and verifies both byte-for-byte, hashes the golden bundle, and enforces
the five-session limit. The compressed golden copy is independent of the transient source session.

## Safety and capacity

Before starting a market session, the runner requires at least 20 GiB free. Runtime journals remain
append-only and checksum-framed. SHA-256 verification streams in 64 KiB chunks; hot writers and
readers do not retain session-sized ID maps. The storage controller reports its exact deletion set
and bytes before or during application; it never infers that an unknown artifact is safe to remove.

The 2026-09-18 migration compiled 74,552 retained forecast examples, more than 64,000 matured
outcomes, and nineteen completed SIM trades from the available sessions, created four active
512-observation conformal buckets, and removed 8,912,357,372 bytes of verified or no-forecast
transient session data. It
retained the two newest full sessions. That deletion is not recoverable from the workspace; its
compact learning evidence and audit report remain.
