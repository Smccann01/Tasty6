# Storage and Learning Retention Policy

The source-controlled policy is [`config/storage-policy.json`](../config/storage-policy.json).
Tasty 6 treats ordinary market events as transient observations and preserves their compact causal
interpretation instead of accumulating a permanent tick archive.

| Store | Purpose | Bound |
|---|---|---|
| Live session | Transient recorder, engine, TastyCast, and UI working state in tmpfs | ≤ 1 GiB RAM per session; zero ordinary SSD evidence |
| Online calibration | Bounded conformal, direction, model-skill, and residual sufficient state | Compact checkpoint at clean shutdown; unchanged files are not rewritten |
| Safety ledger | Fly-by-wire, kill, order, fill, and position transitions | ≤ 10 MiB per session target |
| Session summary | Status, performance counters, and learner checksums | ≤ 10 MiB per session target |
| Legacy learning database | Optional offline research artifact, absent from normal operation | 0 bytes in the live policy |
| Golden replay | Deliberately selected regression fixtures | At most five, compressed and restore-verified |
| UI projections | Current operating read models | Single-owner in-memory `SQLite`; socket fan-out; no live JSON files |

## End-of-session lifecycle

`scripts/run-read-only-market-session.sh` executes this RAM-first order:

```text
consume the bounded live stream into tmpfs
        ↓
resolve each matured forecast/trade outcome online
        ↓
update bounded learner state in RAM and discard the lesson
        ↓
stop engines and verify the transient normalized bus
        ↓
persist changed compact learner state and the safety ledger
        ↓
publish a small session summary, then delete the tmpfs session
```

Raw provider payloads are not written in normal live operation. A payload exists only long enough
to normalize its events. Forecasts and delayed outcomes are paired in bounded memory; when an
outcome matures, the sidecar updates conformal calibration, direction calibration, model skill,
and factor-residual state immediately, then drops the pending lesson. The historical SQLite
compiler is not invoked by the normal market-session runner.

The normalized journal remains a transitional inter-process bus, but it lives under
`$XDG_RUNTIME_DIR/tasty6/sessions`, which must be tmpfs. Engine research journals, logs, status,
and checkpoints are also tmpfs-only. The browser projection and independent qualification path use
the single-owner `tasty6-live-state` in-memory database and private Unix-socket fan-out; they do not
poll or rewrite projection JSON. The projection server fails closed if that RAM owner is absent.
A one-GiB per-session watchdog fails SIM closed rather than
spilling to persistent storage. The systemd units prohibit swap for the session cgroups and expose
network and I/O accounting when supported by the host. Recorder integrity output independently
reports accepted application payload frames and bytes, excluding TLS/transport overhead, so stream
volume remains observable when user-service kernel byte counters are unavailable.

Only four safety journals are eligible for durable copying: simulation execution, position
updates, operator commands, and fly-by-wire control. Header-only journals are skipped. Compact
status/performance summaries and learner hashes are written under `data/operations`; all remaining
session files are deleted from tmpfs at shutdown.

Legacy disk-backed sessions supplied explicitly by an operator can still be recovered manually by
`scripts/learn-and-compact-backlog.sh --apply`.
It verifies both market journals, creates the checksum-backed storage report, compiles the bounded
learning bundle without attributing the session to the frozen V3.1 campaign, and only then invokes
the guarded storage controller. The RAM-first runner does not invoke this legacy recovery path.
A failed verification or compilation leaves that older session intact and
fails the maintenance step rather than deleting its source evidence.

Volatility shadow capture uses the same RAM-first rule. It subscribes only to the configured
underlying and its bounded surface roster, never writes raw frames, keeps normalized working data
and per-frame reports in tmpfs, publishes only the latest compact operating report, and discards
the transient session at shutdown. Its provider feed is aggregated at five seconds, matching its
five-second return interval instead of requesting 0.1-second updates that the model does not use.

The legacy backlog tool supplies an explicit post-learning UTC cutoff to
`--dispose-uncompiled-before`.
This removes only older aborted smoke-session shells with no TastyCast forecast journal; the
current session, golden sessions, and every forecast-bearing session remain protected. One-time
migration plans are retained under `data/learning/migration-retention-report-*.json`.

## Optional offline learning record

The normal live policy retains no example database. For an explicitly staged offline research
campaign, `tasty6-learning-compiler` can join
immutable forecast vintages to delayed outcomes and stores compact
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

An intraday RAM-first restart loads the last compact online-calibration checkpoint, including
same-day matured outcomes. This is deliberate continuity for the online learner; immutable policy
and model activation files remain prior-day-only and cannot self-promote.
The compiler's `--rebuild-trade-learners-only` maintenance mode can regenerate this derived
artifact when an operator has explicitly staged an offline database after taxonomy/compiler
upgrades; it does not need or reopen deleted raw market journals.

The compiler uses deterministic bounded sampling for the research population and a separate recent
window for calibration. It atomically rebuilds
`data/learning/calibration/adaptive-conformal-state.json`; the sidecar loads this shared state in
future sessions. This is learning continuity, not validation or promotion authority.

An offline database is fail-closed above its explicit research budget. The live policy sets that
budget to zero, so ordinary sessions cannot recreate it. Daily compact JSON reports are capped at
366.

## Replay policy

Replay does not feed the live forecaster and is not required for normal daily learning. It is an
engineering facility for deterministic regression, fault injection, and reproducing selected
cases. Ordinary raw and normalized journals and other allowlisted runtime caches are deleted after
verified learning compilation. An explicitly staged offline campaign may retain its compact
database while it is under review; the normal live policy retains only bounded learner state and
small operational/safety summaries.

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
retained the two newest full sessions. The 2026-09-30 post-learning purge then removed all remaining
legacy session/replay copies and the historical example database after preserving bounded learner
state. Those deletions are not recoverable from the workspace; compact calibration, policy/skill
artifacts, and audit summaries remain.
