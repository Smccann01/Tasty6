# Tasty 6 Performance Update P1

**State:** implemented instrumentation and bounded optimizations; partial retained-journal proof;
complete-session acceptance remains open.  
**As of:** 2026-09-29
**Authority:** engineering telemetry only. Nothing in this release grants model validation, setup
promotion, LIVE context, or broker-write capability.

## Objective

P1 makes the continuous read-only/SIM path measurable, recoverable, and cheaper without weakening
market capture, durable lifecycle evidence, position safety, or strict option-data authority.

```text
DXLink → normalized journal → session engine → forecast/ScenarioSet
       → option/spread evaluation → SIM/positions → projection → SSE
```

The release has six goals:

1. publish latency tails rather than averages alone;
2. keep telemetry memory bounded;
3. restore compact runtime state and consume only a journal tail;
4. price each option leg once per shared ScenarioSet;
5. suppress unchanged projection writes; and
6. preserve a hard boundary between implemented mechanisms and accepted SLOs.

## Implemented measurement contract

`platform/src/performance.rs` provides fixed-bucket microsecond histograms. Each stage reports:

```text
count
totalMicros
meanMicros
p50Micros
p90Micros
p95Micros
p99Micros
maximumMicros
```

Only fixed bucket counters are retained. The monitor does not keep per-event observations.
`performance-session-report.json` also contains monotonic counters, current gauges, operational
mode, RSS, peak RSS, thread count, and explicit measurement-capability labels.

Session-engine stage names are created only when the relevant work occurs:

| Stage | Boundary |
|---|---|
| `journal_tail_processing_slice` | One bounded journal-consumption slice. |
| `source_tail_catch_up` | Cold/warm recovery start to live-tail boundary. |
| `event_apply` | Entire normalized-event application. |
| `option_surface_update` | Latest bounded quote/Greek/summary state. |
| `simulation_market_update` | Quote/trade update delivered to SIM state. |
| `simulation_evidence_commit` | Pending SIM/position transitions durably appended. |
| `snapshot_update` | Canonical market snapshot application. |
| `mover_update` | Mover/tracker observation work. |
| `baseline_prediction_update` | Configured baseline disposition/prediction work. |
| `option_surface_prepare` | Fresh eligible option set preparation. |
| `scenario_set_build` | Immutable shared ScenarioSet construction. |
| `contract_projection` | Single-contract scenario projection. |
| `spread_generation` | Bounded defined-risk candidate construction. |
| `spread_evaluation` | Batch matrix spread distributions. |
| `strategy_projection` | Strategy-family/rank projection. |
| `candidate_selection` | Bounded SIM eligibility and selection. |
| `projection_serialize_write` | Focus/root/status serialization and deduplicated writes. |
| `projection_publish` | Complete authoritative projection publication pass. |
| `warm_checkpoint_write` | Serialize, hash, and atomically publish checkpoint. |
| `warm_checkpoint_restore` | Read, verify, decode, and install checkpoint state. |

The report does **not** currently count allocations. Its capability field says so explicitly. The
session engine currently performs these measured stages synchronously, so it reports no separate
queue-wait duration for them. Queue-depth/wait telemetry must be added with any later asynchronous
worker pool.

The read-only projection server exposes its own snapshot at:

```text
GET /projection-api/performance
```

It measures `projection_file_load_validate`, `rest_projection_delivery`, and
`sse_projection_emit_prepare`, and counts changed/unchanged SSE inspections, bytes delivered, and
authority errors. This endpoint is observational and read-only.

## Priority and degradation contract

Conceptual priority remains:

```text
position safety
  → ingestion / journal
  → risk
  → snapshots
  → SIM management
  → prediction
  → option scenarios
  → research
  → UI
```

Existing critical lanes return `BACKPRESSURE_REQUIRED`; they do not silently discard committed
work. Existing coalescible lanes may replace only obsolete work for the same key.

P1 adds reported modes:

| Mode | Current trigger | Current effect |
|---|---|---|
| `NORMAL` | source age ≤1 s, no recovery/backpressure | Configured projection cadence. |
| `DEGRADED` | recovery or source age 1–5 s | Projection cadence is no faster than 1.5 s. |
| `OVERLOAD` | source age >5 s or critical backpressure | Projection cadence is no faster than 2.5 s; SIM already fails closed on stale source. |

P1 intentionally does not reduce scenario paths, forecast cadence, or durability based on the mode.
Any adaptive complexity policy must be versioned and qualified before activation. Intelligence may
degrade before safety; market ingestion, journal evidence, position marks/exits, and risk may not.

## Warm checkpoint contract

`tasty6-session-engine` accepts:

```text
--checkpoint-interval-seconds <0..3600>
```

The default is 180 seconds; zero disables periodic and final checkpoints. A checkpoint contains
bounded runtime continuation state, never full historical ticks:

- snapshot builder and latest snapshot;
- mover engine and daily roster tracker;
- bounded price/forecast/UI windows and decision ticks;
- latest option surfaces/history needed for continuity;
- simulated exchange, pending-order, position-manager, and maturity state;
- focused/visible symbols, counters, last source/session state, and recovery buckets;
- exact source byte offset.

The binary envelope is:

```text
magic + schema + payload length + CBOR payload + SHA-256
```

Restore additionally requires exact equality for code-version digest, runtime-config digest,
canonical source path, source device/inode, and primary symbol. The source offset is bounds checked
and used only at a journal frame boundary. Corruption fails the process. Incompatibility increments
a counter and takes the cold path. The maximum accepted payload is 256 MiB.

Checkpoint publication is refused while a simulation/position transition is still pending durable
commit. It uses `.partial` plus atomic rename. A restart creates a fresh derived run directory even
when runtime state is restored, preserving evidence-run isolation.

## Shared option computation

`ContractScenarioMatrix` uses a contiguous row-major layout:

```text
rows    = unique option contracts
columns = ScenarioSet path × time step
```

Each eligible contract's scenario values are materialized once. A vertical is composed from cached
long/short rows, so overlapping candidates do not repeatedly decode and reprice the same leg. The
same frozen `ScenarioSet`, after-cost exit policy, weights, and lineage checks remain authoritative.
An equivalence test proves batch evaluation matches single-candidate evaluation.

This is not an unbounded all-chain matrix: upstream focused-root, contract, candidate, and scenario
bounds still apply.

## Projection deduplication and shared transport

The session engine compact-serializes authoritative JSON, computes SHA-256, and skips the file write
when the exact content digest has not changed. Changed content retains the atomic file boundary.
One complete base view owns shared movers, open portfolio positions, and research; per-symbol files
contain local state. The read-only projection server merges shared fields before validating and
delivering a symbol view. This keeps the public browser contract unchanged while preventing the
same global ledger from being rewritten once per published symbol. The server still coalesces
identical content before SSE.

The SSE loop always waits between authority checks. Repeated authority failures use bounded
exponential backoff (up to 16 times the configured interval), preventing a missing symbol or
invalid context from becoming a tight error loop. When the browser intentionally falls back to a
recorded per-symbol view, it closes that symbol's live stream instead of continuing requests that
cannot produce a live projection.

Production UI builds do not copy the session-generated `public/views` archive. They contain only
the explicit replay seed plus compiled application assets; the development server can still expose
local recorded symbol views for investigation.

## Compressed fast-magazine evidence

Warm fast-wave magazine snapshots remain append-only and byte-reconstructable, but are written as
`FAST_WAVE_MAGAZINE_ZSTD_V1` events. Each event contains versioned codec metadata, generation and
authority fields, population counts, compressed and uncompressed lengths, the SHA-256 of the
canonical uncompressed JSON, and its zstd payload encoded as base64. Tests prove lossless recovery
and fail closed on integrity mismatch. Fast decisions and decision traces retain their existing
independent journal records.

## Position availability telemetry

Reports include:

```text
position_management_blocked
position_management_blocked_duration_seconds
position_management_blocked_reason.<reason>
```

Mark authority and forecast authority remain conceptually separate. Fresh two-leg quotes may be
sufficient for conservative mark/exit handling under a policy even when Greeks are too old for a
new trade economics. Stale forecast evidence never becomes a fabricated probability.

## Retained cold/warm proof

An isolated release smoke used:

```text
source records          32,939
source checkpoint byte  56,009,101
checkpoint payload      2,115,092 bytes
cold historical reads   32,939
warm historical reads   0
cold wall time           1.11 s
warm wall time           1.09 s
cold RSS                 21,757,952 bytes
warm RSS                 27,619,328 bytes
```

The warm process printed `WARM_CHECKPOINT RESTORED @ 56009101`, published cleanly, and exited
without replaying historical records. The source was intentionally old, so both reports correctly
classified the process as `OVERLOAD` from source age. This test did not touch the active UI/session.

This proves serialization, integrity, compatibility, state installation, exact seek, and zero
historical reread for that retained journal. It does **not** prove a live-tail catch-up bound,
full-day checkpoint stability, or post-warm-up RSS slope.

## Provisional performance objectives

These are observation targets until complete qualification promotes them:

| Boundary | Objective |
|---|---:|
| event → snapshot | p95 <10 ms; p99 <25 ms |
| snapshot → baseline prediction | p95 <250 ms |
| current TastyCast forecast tick | p95 <100 ms |
| ScenarioSet + 12 contracts | p95 <50 ms |
| full vertical generation/ranking | p95 <100 ms |
| position policy evaluation | p95 <20 ms |
| projection generation | p95 <50 ms |
| authoritative SSE update age | p95 <500 ms |
| source → UI | p95 <1 s |
| warm restart | <5 s |
| 500 positions | bounded RSS |
| complete session | no positive RSS slope after warm-up |

The cold retained-journal sample observed event/snapshot p95 within its provisional threshold, but
the sample was not a live full-load session and is not an accepted SLO result.

## Open acceptance work

P1 is not complete until all of the following evidence exists:

1. Run 6–8 hours with 100 discovery underlyings, 20 focused roots, 240 contracts, 500 positions,
   4 Hz UI inspection, 15-second forecasts, and forced mover churn.
2. Demonstrate bounded RSS/file growth and no increasing p95/p99 trend after warm-up.
3. Restart while the source journal is growing; restore in <5 seconds and catch the tail in <2
   seconds under normal load.
4. Correlate provider-receive → journal → engine → projection → SSE timestamps across processes.
5. Profile allocations before adding an allocator counter to production telemetry.
6. Measure flushes/second, bytes/flush, and `sync_data` latency before defining separate durability
   policies. SIM/POSITION transitions remain strongly durable until that evidence exists.
7. Convert repeated TastyCast feature scans to bounded O(1) rolling updates and measure them.
8. If asynchronous model/scenario workers are added, implement per-symbol/horizon generation
   cancellation and report queue wait/depth/replacements. The current synchronous option pass does
   not build a stale work queue and therefore has nothing safe to cancel mid-flight.
9. Run one complete regular session and retain the performance report, storage report, checkpoint
   report, restart evidence, and every rejection/expiry/fill lineage.

No threshold is to be relaxed because a run fails. A failure changes the implementation or leaves
the gate open; it does not rewrite the acceptance criterion.
