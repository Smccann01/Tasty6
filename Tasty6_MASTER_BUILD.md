# Tasty 6 — MASTER BUILD SPECIFICATION

**Status:** Authoritative implementation specification  
**Updated:** September 15, 2026  
**Location:** Workspace beside `Tasty6_Architecture.md`  
**Architecture authority:** `Tasty6_Architecture.md`  
**Supersedes for implementation sequencing:** all prior `Tasty6_BuildPlan.md` variants (archive or mark superseded)

---

## 0. Document Authority and Build Contract

This file is the **master implementation authority** for Tasty 6 build sequencing. It combines the architectural invariants, statistical safeguards, operational controls, and execution-grade build order into one specification.

The relationship between documents is:

```text
Tasty6_Architecture.md
    defines WHAT the system is and the boundaries that must remain true

Tasty6_MASTER_BUILD.md
    defines HOW and IN WHAT ORDER the system is built, tested, and promoted
```

If an implementation detail in this file conflicts with an architectural invariant, the architecture wins and the conflict must be recorded as an Architecture Decision Record (ADR) before coding continues.

### Build execution contract

Every build must:

1. produce an executable, runnable harness, or directly testable library boundary;
2. persist or expose enough evidence to prove its behavior;
3. include unit/integration/fault tests appropriate to that build;
4. satisfy its acceptance gate before the next build begins;
5. preserve replayability and lineage; and
6. **stop at the acceptance gate** unless the next build is explicitly assigned.

Codex or any implementation agent must not silently continue into later builds, widen scope, add broker-write capability, or substitute an unapproved technology choice.

### Required Architecture Decision Records

Build 0A must create ADRs for at least:

- implementation language and runtime;
- supported operating/deployment environment;
- broker/data-provider interface and authentication boundary;
- journal/storage technology and on-disk format;
- metadata/query store, if separate from the journal;
- compression format;
- schema serialization/versioning strategy;
- canonical timestamp precision and timezone convention;
- deterministic numeric policy and floating-point tolerance policy;
- secret-management approach;
- process/service boundary for broker-write capability; and
- snapshot persistence versus deterministic derivation.

**ADR lifecycle rule:** Unresolved choices remain explicit ADRs marked `PROPOSED`; they must not become accidental code defaults.

- Storage, journal format, compression, schema versioning, and snapshot policy ADRs must move from `PROPOSED` to `ACCEPTED` before Build 0B begins.
- Broker/data-provider interface and authentication-boundary ADRs must move from `PROPOSED` to `ACCEPTED` before Build 1 begins.
- All other ADRs must be `ACCEPTED` before the first production capture session that depends on them.

---

## 1. Mission

Build Tasty 6 as a **prediction-first options trading laboratory** with two deliberately separate paths.

### Research / Simulation Path

```text
Market Data
    ↓
Raw Capture
    ↓
Tier-A Raw Journal
    ↓
Adapter / Sequencer / Normalizer
    ↓
Tier-B Canonical Journal
    ↓
Market Snapshots
    ↓
Mover Engine
    ↓
Feature Engine
    ↓
Prediction Engine
    ↓
Option Candidate Engine
    ↓
Simulated Exchange
    ↓
Simulated Positions
    ↓
Outcome Labeling
    ↓
Research / Validation
```

### Selective Live Path

```text
Current Prediction
    +
Current Candidate
    +
Validated Setup Registry
    +
Current Portfolio / Health State
    ↓
Live Trade Gate
    ↓
ARM Request (type exact `Trade-`)
    ↓
Server-Issued, Intent-Bound Lease
    ↓
Human Ticket Approval
    ↓
Broker Dry Run
    ↓
Second Independent Risk Check
    ↓
Broker Adapter
    ↓
Live Order / Position
```

The simulation engine remains broader than live execution. Live acceptance, rejection, expiration, or abstention never changes what the simulation records or evaluates.

---

## 2. Architectural Invariants

These are enforced in code and tests.

1. **Declared-stream completeness**  
   Every configured `symbol × decision frame × horizon` is recorded as predicted, abstained, ineligible, or expired. `missing_observations` must always be zero after recovery; any frame affected by an infrastructure or data-quality incident receives an explicit disposition (`INELIGIBLE` or `EXPIRED_BEFORE_PREDICTION`) with incident ID and reason code.

2. **Point-in-time causality**  
   A decision may use only information available at its recorded decision timestamp.

3. **Replayability**  
   Recorded input plus versioned code and configuration reproduces derived events and decisions.

4. **No silent loss**  
   Missing, duplicate, reordered, malformed, or stale events are detected and surfaced.

5. **Immutable attribution**  
   Every derived event references the exact source snapshot, model, feature set, playbook, cost model, fill policy, risk policy, and configuration version used.

6. **After-cost evaluation**  
   Research includes spread, commissions, fees, slippage, latency, and fill uncertainty.

7. **Abstention is normal**  
   Invalid data, stale forecasts, insufficient evidence, unhealthy services, or breached limits result in no live trade.

8. **Simulation and live state are separate**  
   Separate position stores, order identifiers, fill sources, P&L, and risk budgets. Simulation and live execution attempts share a state-machine contract but live in separate stores.

9. **Live is disabled by capability, not merely by configuration**  
   Replay, research, simulation, and shadow processes do not possess broker-write credentials.

10. **Promotion is versioned**  
    A setup reaches the live gate only through predetermined validation rules applied to completed prior observations.

11. **No silent model mutation**  
    Live observations may inspire offline research, but never silently rewrite historical simulation assumptions.

12. **Live ARM is mandatory**  
    Every broker-write attempt requires a short-lived, single-use server lease issued only after the exact case-sensitive confirmation `Trade-`. The lease is bound to the session, gate decision, and exact order fingerprint. Arming never submits an order and never replaces ticket confirmation, broker dry-run, or the second independent risk check.

---

## 3. Event and Lineage Model

Every important action is represented as an immutable event.

### Core event envelope

```text
EventEnvelope
    event_id
    event_type
    schema_version

    session_id
    causation_id
    correlation_id

    origin
    decision_timestamp

    config_hash
    code_version

    payload
```

`origin` is a typed union. Market-source fields are required only for market events; derived events must not invent broker metadata:

```text
MarketOrigin
    source_id
    channel_id
    source_sequence
    source_timestamp
    receive_timestamp

DerivedOrigin
    producer_component
    producer_sequence
```

`source_sequence` is scoped by `source_id` and `channel_id`; broker sequence numbers are often stream-specific and must not be treated as globally unique without that scope.

**Timestamp semantics (replay):**

- `source_timestamp` and original `receive_timestamp` are preserved during replay.
- Replay delivery time is separate operational metadata only.
- Replay delivery time must not enter features, decisions, golden hashes, or any derived research artifact.

### Canonical identifiers

Define stable IDs for:

- session
- underlying
- option contract
- decision_frame_id
- observation_id
- raw market event
- normalized market event
- snapshot
- mover observation
- feature frame
- prediction
- candidate
- execution_attempt_id
- simulation order
- simulation fill
- simulation position
- prediction outcome
- trade outcome
- experiment
- validated setup
- gate decision
- live order
- live fill
- live position
- evidence_bundle_id

### Required lineage

Predictions reference:

```text
snapshot_id
feature_version
model_version
training_data_cutoff
calibration_version
config_hash
code_version
```

Candidates additionally reference:

```text
prediction_id
playbook_version
cost_model_version
fill_policy_version
```

Live decisions and tickets reference:

```text
validated_setup_id
gate_decision_id
risk_policy_version
```

A gate decision does **not** reference its own `gate_decision_id`. Live tickets and live orders reference the gate decision that authorized them.

### Observation model: authoritative events vs projections

Authoritative records are immutable append-only events. Projections are rebuildable views.

**Authoritative (immutable):**

```text
DecisionFrameDeclared
    observation_id
    decision_frame_id
    session_id
    symbol
    decision_frame
    horizon
    scheduled_decision_timestamp
    config_hash
    code_version
    created_at

PredictionDispositionEvent
    observation_id
    PredictionDisposition
    prediction_id?
    snapshot_id?
    mover_observation_id?
    feature_version?
    model_version?
    incident_id?
    reason_code?
    decision_timestamp
```

**Projection (rebuildable):**

```text
ObservationProjection
    observation_id
    ...derived fields...
    last_extended_at          # allowed here; never on authoritative events
```

`NOT_GENERATED` is a **prediction-level candidate-generation result** (no candidate records were produced for that prediction). It is not the state of a candidate that does not exist.

### Related append-only records (one-to-many)

```text
DecisionFrameDeclared
    → PredictionDispositionEvent
        → Prediction (when PREDICTED)
            → Candidate [many]
                → ExecutionAttempt [many, venue = SIMULATION]
                → GateDecision [zero or many]
                    → ExecutionAttempt [zero or many, venue = LIVE]
```

- Multiple candidates may be generated from one prediction.
- Multiple execution attempts may exist for one candidate (simulation and/or live).
- A candidate may be filled in simulation while never submitted live.
- Historical dispositions are never overwritten; extensions are append-only.
- Prediction outcomes (labels, forecast metrics) are distinct from trade outcomes (simulated or live P&L, exits).

### ExecutionAttempt (chosen model)

Simulation and live share one state-machine contract via `ExecutionAttempt` records. Attempts remain in separate stores by venue but use the same schema:

```text
ExecutionAttemptCreated
    execution_attempt_id
    candidate_id
    venue                    # SIMULATION | LIVE
    policy_version           # fill_policy_version / risk_policy_version as applicable
    intended_submission_time
    created_at

OrderStateTransitioned
    execution_attempt_id
    prior_state
    new_state                # CREATED | SUBMITTED | ACKNOWLEDGED | PARTIALLY_FILLED | FILLED | REJECTED | CANCEL_PENDING | CANCELLED | EXPIRED
    transitioned_at
    reason_code
```

The current order state is a rebuildable projection of `ExecutionAttemptCreated` and `OrderStateTransitioned` events; it is never mutated as an authoritative record.

---

## 4. Lifecycle Dispositions

Do not use a single status field for the entire lifecycle.

### PredictionDisposition

```text
PREDICTED
ABSTAINED
INELIGIBLE
EXPIRED_BEFORE_PREDICTION
```

### CandidateDisposition

```text
GENERATED
FILTERED
SELECTED_FOR_SIMULATION
EXPIRED
```

(`NOT_GENERATED` is recorded on the prediction / observation as a candidate-generation result when zero candidates are produced. It is not a state of a non-existent candidate record.)

### GateDisposition

```text
NOT_EVALUATED
PROMOTED
REJECTED
ABSTAINED
EXPIRED
```

### OrderState (shared by ExecutionAttempt)

```text
CREATED
SUBMITTED
ACKNOWLEDGED
PARTIALLY_FILLED
FILLED
REJECTED
CANCEL_PENDING
CANCELLED
EXPIRED
```

### OutcomeDisposition

```text
PENDING
LABELED
INVALID
```

Distinguish prediction-outcome labeling from trade-outcome labeling.

A single observation may validly be:

```text
PredictionDisposition = PREDICTED
CandidateDisposition  = SELECTED_FOR_SIMULATION
ExecutionAttempt (SIMULATION) order_state = FILLED
GateDisposition       = REJECTED
(no LIVE ExecutionAttempt)
```

while still continuing through the simulated trade path.

---

## 5. Time and Schema-Evolution Contract

### Injected time

No decision component may directly depend on wall-clock calls scattered through business logic. Time is an injected dependency:

```text
Clock
    Now()

LiveClock
ReplayClock
TestClock
```

This clock abstraction controls:

- decision timestamps;
- replay progression;
- signal expiry;
- simulated latency;
- order timeouts;
- session boundaries;
- delayed outcome labeling; and
- deterministic tests.

A replayed event must never acquire a new decision-time meaning merely because the machine clock is different.

### Schema evolution

Every persisted event carries `schema_version`. Build 0B must define the compatibility policy for old data. Supported approaches may include version-specific readers, explicit migrations, or adapters into the current in-memory representation, but the behavior must be deterministic and documented.

Hard rules:

- unknown schema versions fail loudly;
- old fields are never silently reinterpreted with new semantics;
- migrations are versioned and testable;
- the original raw record is preserved when available;
- replay records the schema adapter/migration version used; and
- a historical session remains attributable to the code/config/schema combination that produced its original derived events.

---

## 6. Storage, Retention, and Recovery Policy

Build 0 must define storage rules before production capture begins.

### Storage tiers

#### Tier A — Raw Market Data

Contains broker-native records as received, **before** adapter/normalization.

Characteristics:

- append-only
- compressed
- partitioned by session/date/source
- checksummed
- archive eligible
- high-volume retention policy

Raw capture must occur **before** normalization so that a crash or malformed message cannot be lost before Tier-A persistence.

#### Tier B — Normalized Market Events

Canonical Tasty 6 event representation.

Indexed by:

```text
session_id
symbol
source_id
channel_id
source_sequence
source_timestamp
receive_timestamp
```

#### Tier C — Decision and Lineage Records

Long-retention records including:

- mover observations
- feature frames
- predictions
- abstentions
- candidates
- execution attempts (simulation and live)
- prediction outcomes and trade outcomes
- experiments
- validation decisions
- gate decisions
- live orders / fills

These should generally outlive raw market-retention windows.

### Snapshot policy

Decide explicitly whether snapshots are:

1. persisted, or
2. deterministically derived from normalized events.

If persisted, record the producing schema, code, and configuration version.

### Required storage controls

Define:

- compression format
- partitioning strategy
- retention period by tier
- checksum policy
- corruption detection
- index strategy
- checkpoint frequency
- journal segment rollover
- archive format
- restore process
- restore verification tests
- retention dry-run tests

### Recovery rule

A restored session must be replayable and produce the same downstream outputs as the original retained session, subject only to documented numeric tolerances. Archive restoration and retention dry-run tests are required in Build 0B.

---

## 7. Repository Strategy

Start as a **modular monolith**, not dozens of empty packages or network services.

### Initial repository

```text
tasty6/
├── apps/
│   ├── recorder/
│   └── replay/
├── core/
├── market/
├── journal/
├── tests/
├── config/
└── docs/
```

Add modules only when their first executable slice requires them:

```text
prediction/
options/
simulation/
research/
live/
observability/
```

Split network services only when one of these justifies it:

- security isolation
- broker-write capability separation
- independent scaling
- measured latency bottleneck
- fault containment
- deployment ownership

---

# 8. Master Build Output Matrix

Each row names the minimum artifact that must exist before the build can be considered complete.

| Build | Primary executable/testable artifact | Core proof before proceeding |
|---|---|---|
| **0A** | `tasty6-validate` or equivalent contract/config test CLI | schemas, IDs, dispositions, config hashes, ADRs, and permission model are deterministic |
| **0B** | `tasty6-journal` test harness / library CLI | append/read/reopen/checksum/schema handling/recovery/archive-restore/retention dry-run round-trip |
| **1** | `tasty6-recorder` | one-underlying + bounded-chain capture with no silent loss; raw persisted before normalization |
| **2A** | `tasty6-replay raw` | golden-session deterministic raw-path replay, fault injection, restart recovery |
| **2B** | `tasty6-replay normalized` | normalized-path downstream snapshots match raw-path snapshots; original receive_timestamp preserved; delivery time excluded from features/decisions/hashes |
| **3** | `tasty6-movers` (via recorder/replay CLI) | live and replay mover rankings agree |
| **4** | `tasty6-predict` + durable observation ledger | every configured observation receives exactly one prediction disposition |
| **5** | `tasty6-label` / evaluation runner | delayed labels and forecast metrics reproduce without lookahead |
| **6** | `tasty6-candidates` / option-scenario evaluator | candidates are point-in-time, after-cost, lineage-complete |
| **7** | `tasty6-sim-exchange` harness | order state machine survives duplicates, reordering, rejects, partial fills |
| **8** | `tasty6-positions` engine | P&L and lifecycle reconcile independently |
| **9** | `tasty6-engine --mode simulation` | full session runs end-to-end with reconstructable P&L |
| **10** | `tasty6-research` | frozen evidence regenerates the same research result |
| **11** | `tasty6-registry` | immutable setup promotion/review/retirement is reproducible |
| **12** | `tasty6-qualify` load/recovery harness | bounded memory/queues/lanes, latency targets, deterministic restart/recovery; reproduces accepted Build 10 evidence under load |
| **13** | `tasty6-shadow-gate` | shadow decisions replay exactly and process has no broker-write permission |
| **14** | `tasty6-live-gateway` | exact typed ARM, dry-run, human-confirmed minimum-size orders, and independent risk recheck reconcile exactly with broker truth; twin created for every live order |
| **15** | `tasty6-twin-analyze` | every live order has completed twin comparison or explicit unresolved reason; no silent fill-assumption mutation |
| **16** | controlled automation mode of live gateway | one-dimensional expansion, sufficient evidence, predefined limits, and demonstrated rollback |

---

# BUILD SEQUENCE

---

## Build 0A — Architecture Decisions, Contracts, IDs, and Config Hashing

### Objective

Make the architecture compile before implementing broker integration or prediction logic.

### Build

- repository skeleton
- operating modes
- event envelope
- canonical identifiers (including `decision_frame_id`, `observation_id`, `execution_attempt_id`, `evidence_bundle_id`)
- schema versioning
- configuration schema
- deterministic configuration hashing
- code-version convention
- lifecycle dispositions (Prediction, Candidate, Gate, OrderState, Outcome)
- ExecutionAttempt model (venue = SIMULATION | LIVE)
- storage/retention decisions
- observation model: authoritative immutable events vs rebuildable projections
- injected `Clock` interface contract
- schema-evolution policy
- ADR set for language/runtime/storage/broker/deployment choices
- first-slice scope
- permission model

### Operating modes

```text
REPLAY
RESEARCH
SIMULATION
SHADOW
LIVE_CONFIRMED
LIVE_AUTOMATED
```

Permissions must remain separate from mode names.

### Tests

- serialization / deserialization
- schema-version compatibility
- duplicate IDs
- unknown schema versions
- timestamp ordering
- deterministic configuration hashing
- disposition validation
- lineage validation

### Executable artifact

```text
tasty6-validate
```

This CLI validates schemas, IDs, configuration hashes, disposition compatibility, ADR presence, and permission-mode constraints.

### Acceptance gate

**Stop boundary:** Do not begin the next build until this gate is demonstrated and recorded.

An event can be:

```text
created
→ serialized
→ validated
→ deserialized
→ reconstructed
```

with identical identity, version, and payload.

Storage/journal ADRs must be `ACCEPTED` before Build 0B.

---

## Build 0B — Append-Only Journal Prototype

### Objective

Prove durable event recording before connecting to a live broker feed.

### Build

- append-only writer
- journal reader
- segment format
- segment checksums
- schema-version handling plus historical-reader / migration adapters
- persisted observation-ledger storage contract, without prediction records yet
- checkpoint metadata
- corruption detection
- journal scan / verify command
- archive restore path
- retention dry-run tests

### Tests

- round-trip persistence
- process interruption during write
- truncated segment
- corrupt checksum
- duplicate event append
- restart recovery
- unknown schema version
- historical schema read/migration determinism
- observation-ledger storage-contract round trip
- archive restoration verification
- retention dry-run

### Executables

```text
tasty6-journal-verify
tasty6-journal-dump
```

### Acceptance gate

**Stop boundary:** Do not begin the next build until this gate is demonstrated and recorded.

Committed records survive restart and are recovered exactly once, while corrupt or incomplete journal data fails loudly. Archive restore and retention dry-runs pass.

---

## Build 1 — Read-Only Broker Adapter and Recorder

### Objective

Capture one real market session safely and durably.

### Initial scope

- one underlying
- underlying quotes/trades
- bounded option chain
- session state
- required reference data

### Pipeline

```text
Broker
  ↓
Raw Capture
  ↓
Tier-A Raw Journal
  ↓
Adapter / Sequencer / Normalizer
  ↓
Tier-B Canonical Journal
  ↓
Snapshot Builder
```

Raw broker records are persisted **before** adapter/normalization. Never discard the raw record simply because normalization succeeded or failed.

### Detect

- gaps
- duplicates
- reordered events
- stale events
- timestamp drift
- crossed markets
- malformed payloads
- missing reference data
- disconnect / reconnect
- session transitions

### Executable

```text
tasty6-recorder
```

### Acceptance gate

**Stop boundary:** Do not begin the next build until this gate is demonstrated and recorded.

A complete supported session is captured with:

- zero unexplained sequence loss
- integrity metrics available
- durable raw (Tier A) and normalized (Tier B) data
- restart-safe recording

Broker ADRs must be `ACCEPTED` before this build.

---

## Build 2A — Raw Replay, Fault Injection, and Golden Session (Raw Path)

### Objective

Validate the complete ingestion path from raw broker records.

### Raw replay

```text
Raw Broker Records
    ↓
Adapter
    ↓
Sequencer
    ↓
Normalizer
    ↓
Snapshots
    ↓
Downstream
```

Purpose:

- validate the complete ingestion path
- validate broker adapter changes
- validate normalization and sequencing

### Replay clock

Support:

```text
1x
5x
10x
50x
MAX
STEP
```

### Fault injection

Support at minimum:

```text
--duplicate-event
--drop-event
--delay-event
--reorder-events
--disconnect
--corrupt-segment
--restart-at=<sequence>
```

### Golden session

Select the first retained complete session and persist expected hashes for:

- normalized events
- snapshots
- data-health transitions

Later builds extend the golden-session hash set.

### Timestamp rule

Original `receive_timestamp` is preserved. Replay delivery time is operational metadata only and must not enter features, decisions, or golden hashes.

### Executable

```text
tasty6-replay raw
```

### Acceptance gate

**Stop boundary:** Do not begin Build 2B until this gate is demonstrated and recorded.

Repeated raw-path replay of the same input with the same versions and configuration produces identical downstream outputs or documented numeric tolerances.

---

## Build 2B — Normalized Replay

### Objective

Provide a faster research path that does not re-test adapter logic, while remaining equivalent to the raw path for downstream results.

### Normalized replay

```text
Normalized Events
    ↓
Snapshot Builder
    ↓
Downstream
```

Purpose:

- faster model research
- faster strategy research
- avoid repeatedly testing adapter logic

### Hard rules

1. A normalized event must never pass through normalization a second time.
2. **Replay equivalence:** Normalized replay must produce the same downstream snapshots (and subsequent golden hashes) as raw replay of the same session, within documented numeric tolerances. Internal stability alone is insufficient.
3. Original `receive_timestamp` is preserved. Replay delivery time is operational metadata only and must not enter features, decisions, or golden hashes.

### Executable

```text
tasty6-replay normalized
```

### Acceptance gate

**Stop boundary:** Do not begin the next build until this gate is demonstrated and recorded.

Normalized-path downstream snapshots match raw-path snapshots for the golden session. Golden-session hashes remain stable. Delivery time is excluded from all research artifacts.

---

## Build 3 — Market Mover Engine

### Objective

Add the first point-in-time research signal.

### Executable

```text
tasty6-movers
```

(Exposed via recorder/replay CLI and as a library boundary.)

### Compute

Per underlying and configured window:

```text
absolute_return
relative_return
volume_ratio
realized_vol_change
iv_change
rank
rank_velocity
rank_persistence
spread_quality
data_freshness
```

### Initial windows

Configurable, for example:

```text
1 minute
5 minutes
15 minutes
session-to-date
```

### Emit

```text
MoverObservation
```

with explicit point-in-time inputs, reason codes, and snapshot lineage.

### Mover status

```text
MOVER
NEAR_MOVER
NON_MOVER
INELIGIBLE
```

### Acceptance gate

**Stop boundary:** Do not begin the next build until this gate is demonstrated and recorded.

Live-generated and replay-generated mover rankings match deterministically for the same session and configuration.

---

## Build 4 — Prediction Engine, Outcome Scheduling, and Early Candidate Ledger

### Objective

Begin the declared predictive stream and start the durable observation ledger immediately.

### Executable

```text
tasty6-predict
```

### Observation / candidate ledger begins writing here

The ledger schema is defined in Build 0A and its persistence contract is exercised in Build 0B. Build 4 is the first point at which production observation records are written.

Authoritative records are immutable:

```text
DecisionFrameDeclared
    observation_id
    decision_frame_id
    session_id
    symbol
    decision_frame
    horizon
    scheduled_decision_timestamp
    config_hash
    code_version
    created_at

PredictionDispositionEvent
    observation_id
    PredictionDisposition
    prediction_id?
    snapshot_id?
    mover_observation_id?
    feature_version?
    model_version?
    incident_id?          # if INELIGIBLE / EXPIRED_BEFORE_PREDICTION due to infra/data incident
    reason_code?
    decision_timestamp
```

`ObservationProjection` (including `last_extended_at`) is rebuildable and must never be treated as the source of truth.

Candidates, execution attempts, gate decisions, and live attempts are separate append-only records linked by lineage IDs. Historical dispositions must never be overwritten or made ambiguous.

### Baselines first

Start with simple predictors:

- prior / null baseline
- momentum baseline
- mean-reversion baseline
- logistic model
- simple return regression

Complex models must demonstrate incremental value over the baselines.

### Prediction event

Record:

```text
prediction_id
symbol
decision_timestamp
horizon
p_up
p_down
expected_return
return_quantiles
expected_iv_change
iv_quantiles
confidence
uncertainty
PredictionDisposition
mover_observation_id
feature_version
model_version
training_data_cutoff
calibration_version
config_hash
code_version
```

### Complete-stream rule

For every configured symbol × decision frame × horizon, persist exactly one prediction disposition:

```text
PREDICTED
ABSTAINED
INELIGIBLE
EXPIRED_BEFORE_PREDICTION
```

Track completeness explicitly:

```text
expected_observations
actual_observations
missing_observations
```

`missing_observations` must always be zero for a qualified session. After recovery, any frame affected by an infrastructure or data-quality incident receives `INELIGIBLE` or `EXPIRED_BEFORE_PREDICTION` with an incident ID and reason code. Silent disappearance of a configured frame is forbidden.

When a prediction produces zero candidates, record candidate-generation result `NOT_GENERATED` at the prediction/observation level; do not invent a candidate record in state `NOT_GENERATED`.

### Acceptance gate

**Stop boundary:** Do not begin the next build until this gate is demonstrated and recorded.

No configured decision frame silently disappears, and replay reproduces feature frames and predictions within documented tolerances.

---

## Build 5 — Outcome Labeler and Forecast Evaluation

### Objective

Generate future labels as separate delayed events without mutating original predictions.

### Executable

```text
tasty6-label
```

### Example

```text
Prediction @ 10:05
1m label @ 10:06
5m label @ 10:10
15m label @ 10:20
```

Prediction outcomes are distinct from trade outcomes.

### Measure

- Brier score
- log loss
- direction accuracy
- calibration
- MAE
- quantile coverage
- IV prediction error
- confidence buckets
- mover-rank buckets
- rank velocity
- persistence
- regime
- time of day

### Validation rules

- chronological partitions
- purge / embargo for overlapping labels
- training cutoff recorded
- no same-day future leakage

### Acceptance gate

**Stop boundary:** Do not begin the next build until this gate is demonstrated and recorded.

Predictions and labels are causally reproducible and baseline comparisons are available.

---

## Build 6 — Option Scenario Optimizer

### Objective

Separate market prediction from option expression.

### Executable

```text
tasty6-candidates
```

### Input

```text
Prediction
+
Point-in-Time Option Chain
+
Liquidity State
```

### Initial candidate structures

Keep generation bounded. Single-leg structures may remain research controls, but defined-risk
verticals are first-class atomic candidates:

- long call
- long put
- bull call debit spread
- bull put credit spread
- bear put debit spread
- bear call credit spread

Each spread contains exactly one long and one short leg with the same underlying, expiration,
option right, multiplier, prediction, and chain snapshot. It is evaluated and, later, submitted as
one structure rather than two independent option choices.

### Probability stack

```text
underlying path distribution
        +
IV / skew paths
        +
side-aware liquidity and fill paths
        ↓
reprice both legs at every step
        ↓
versioned target / stop / invalidation / time policy
        ↓
after-cost spread P&L distribution
        ↓
calibration
```

Terminal-price POP is not a substitute for path-first probabilities. When a trade policy is
configured, the evaluator must record which condition occurred first with documented same-step
precedence.

### Evaluate

```text
expected_PnL
maximum_loss
probability_of_profit
expected_slippage
spread_cost
commission
theta
delta
gamma
vega
liquidity_quality
risk_reward
```

Defined-risk spread evaluations additionally record:

```text
raw_probability_profit
calibrated_probability_profit
calibration_version / sample_size / error
probability_target / stop / invalidation / time_exit
probability_max_profit / max_loss
payoff_zone_probability_mass
P05 / P25 / P50 / P75 / P95
expected_shortfall
expected_return_on_defined_risk
fill_uncertainty
underlying / volatility / repricer / fill / scenario / exit versions
```

The optimizer returns immutable distributions. A separate ranking policy applies hard eligibility
gates first, then exposes a Pareto frontier and distinct `HIGHEST_POP`,
`HIGHEST_EXPECTED_VALUE`, `BEST_RISK_EFFICIENCY`, `BEST_DOWNSIDE_ADJUSTED`, and
`BEST_BALANCED` categories. Every balanced-score component and signed contribution is stored; no
opaque magic score or single universal recommendation is permitted.

### Candidate ledger

Write generated, filtered, selected-for-simulation, and expired candidate dispositions as append-only related records linked to the prediction. When zero candidates are produced, the prediction records candidate-generation result `NOT_GENERATED`.

### Acceptance gate

**Stop boundary:** Do not begin the next build until this gate is demonstrated and recorded.

Candidate generation and every scenario outcome are reproducible from the exact prediction, chain
snapshot, scenario set, cost policy, exit policy, and calibration version. All four vertical
families pass fixed-point risk arithmetic tests; malformed lineage/scenarios fail closed; every
generation or ranking rejection has explicit reason codes; rankings can be regenerated without
changing evaluation evidence.

---

## Build 7 — Simulated Exchange

### Objective

Create a realistic order-state machine rather than optimistic midpoint fills.

### Executable

```text
tasty6-sim-exchange
```

### Order states

```text
CREATED
SUBMITTED
ACKNOWLEDGED
PARTIALLY_FILLED
FILLED
REJECTED
CANCEL_PENDING
CANCELLED
EXPIRED
```

Simulated fills are recorded as `ExecutionAttempt` records with `venue = SIMULATION`.

### Model

- bid/ask spread
- marketable limit behavior
- conservative queue/fill assumptions
- slippage
- fees
- commissions
- latency
- partial fills
- missing liquidity
- quote movement
- rejects
- cancels

### Acceptance gate

**Stop boundary:** Do not begin the next build until this gate is demonstrated and recorded.

Every simulated order/fill can be reconstructed from persisted events, and cost/fill assumptions are versioned.

---

## Build 8 — Position Engine

### Objective

Manage simulated positions independently and at higher priority than replaceable model work.

### Executable

```text
tasty6-positions
```

### Position lineage

Every position references:

```text
prediction_id
candidate_id
mover_observation_id
entry_snapshot_id
fill_events
exit_policy_version
```

### Initial exits

```text
PROFIT_TARGET
STOP_LOSS
SIGNAL_INVALIDATION
TIME_EXIT
EXPIRATION_POLICY
RISK_EXIT
```

### Acceptance gate

**Stop boundary:** Do not begin the next build until this gate is demonstrated and recorded.

Position accounting reconciles against an independent P&L calculation, including partial fills and fees.

---

## Build 9 — Full Simulation Machine

### Objective

Operate the complete declared research stream end to end.

### Executable/testable artifact

```text
tasty6-engine --mode simulation
```

It must consume live-read-only or replay input through the same downstream interfaces.

### Flow

```text
MARKET
  ↓
MOVERS
  ↓
PREDICTIONS
  ↓
OPTION CANDIDATES
  ↓
FULL SIMULATION
  ↓
OUTCOMES
  ↓
CANDIDATE LEDGER
```

Multiple primary and shadow trades may originate from one prediction without modifying the original prediction.

### Acceptance gate

**Stop boundary:** Do not begin the next build until this gate is demonstrated and recorded.

A complete session replays through the full simulation stack with reconstructable P&L and no silent observation loss.

---

## Build 10 — Research Engine and Reporting

### Objective

Analyze the ledger that has already been accumulating since Build 4.

### Executable/testable artifact

```text
tasty6-research
```

The CLI/reporting surface must regenerate named experiments from frozen evidence without requiring the UI.

### Reporting populations

Maintain distinct views for:

1. full declared prediction stream
2. candidate-generated population
3. simulation-selected population
4. rejected / abstained / expired observations

Later, shadow/live populations are added without rewriting these earlier sets.

### Metrics

- expectancy
- uncertainty interval
- win rate
- average win / loss
- payoff distribution
- drawdown
- tail loss
- turnover
- exposure
- slippage
- fees
- calibration
- performance by regime
- mover characteristics
- model
- horizon
- playbook
- contract policy
- fill policy

### Experiment inventory

Every tested configuration remains recorded, including losing and rejected experiments.

### Acceptance gate

**Stop boundary:** Do not begin the next build until this gate is demonstrated and recorded.

A research result can be regenerated from frozen data, code, configuration, cost-model, and fill-policy versions.

---

## Build 11 — Validated Setup Registry

### Objective

Create the immutable promotion authority for live eligibility.

### Executable/testable artifact

```text
tasty6-registry
```

It must support validate, publish, inspect, review, expire, retire, and rebuild operations without editing an existing setup version in place.

### ValidatedSetup must include

```text
setup_id
setup_version

model_version
feature_version
playbook_version
mover_definition
prediction_horizon

minimum_confidence
minimum_expected_return

liquidity_policy
contract_policy
exit_policy

code_version
config_hash
training_data_cutoff
validation_dataset_hash
cost_model_version
fill_policy_version
calibration_version
risk_policy_version
label_policy_version
universe_version
validation_policy_version
evidence_bundle_id

sample_size
expectancy
uncertainty_interval
regime_stability

approval_timestamp
approval_provenance
effective_timestamp
review_date
expiry_date
retirement_date
retirement_reason
```

### Promotion rules

Define before final holdout evaluation.

Require at minimum:

- minimum sample size
- positive after-cost expectancy with stated uncertainty
- calibration requirements
- regime stability
- sensitivity to cost assumptions
- multiple-testing awareness
- reproducibility

### Review / expiry triggers

A setup enters review or expires when predetermined limits are breached for:

- calibration drift
- live slippage divergence
- regime deterioration
- feature/input distribution drift
- data-source behavior change
- material model/configuration change

### Acceptance gate

**Stop boundary:** Do not begin the next build until this gate is demonstrated and recorded.

Registry entries are immutable, reproducible, versioned, and may legitimately remain empty.

---

## Build 12 — Performance, Resilience, and Recovery Hardening

### Objective

Qualify the production-style engine before shadow gating begins.

### Executable/testable artifact

```text
tasty6-qualify
```

A repeatable qualification harness must produce machine-readable latency, queue, memory, failure, restart, and recovery reports.

Instrumentation starts in Build 0; this build performs formal qualification.

### Isolated capacity lanes

Protect critical paths with **independent bounded lanes**. Each lane has its own capacity reservation and service-level objectives. Lanes do **not** share a global numeric priority ranking that allows one path to starve another.

Required independent lanes (at minimum):

- market ingestion
- journal persistence
- position management / reconciliation
- live risk / gate path (when live exists)
- snapshot generation
- prediction work
- option-scenario work
- research projections
- UI

Within a lane, work may be ordered by urgency; across lanes, capacity and SLOs are independent.

### Overload behavior

Discard or coalesce **obsolete prediction/scenario work**, never:

- committed market integrity records
- state transitions
- position-management work
- reconciliation work

Discarded work must have an explicit disposition and reason code.

### Qualification tests

- full-session soak
- >=500 concurrent simulated positions
- bursty mover periods
- option-chain expansion
- slow persistence
- worker failure
- UI disconnection
- queue saturation
- process restart
- journal recovery
- checkpoint recovery
- deterministic replay under concurrency

### Initial engineering targets

```text
Unexplained stream sequence loss     0
Event → snapshot p95                 < 10 ms
Snapshot → prediction p95            < 250 ms
Position management p95              < 20 ms
Concurrent simulated positions       >= 500
UI update                             2–4 Hz
```

These are engineering targets, not evidence of trading edge.

### Revalidation rule

Qualification must reproduce the accepted Build 10 evidence under supported load. Any material output difference (predictions, candidates, fills, or research metrics outside documented tolerances) invalidates affected setup versions and returns the project to Builds 10–11 for revalidation before proceeding.

### Acceptance gate

**Stop boundary:** Do not begin the next build until this gate is demonstrated and recorded.

Queues and memory remain bounded; recovery is deterministic; overload does not compromise ingestion or position-state correctness; isolated lanes prevent cross-path starvation; Build 10 evidence is reproduced under load.

---

## Build 13 — Shadow Live Trade Gate

### Objective

Run live-selection logic against the production-hardened stream without broker-write capability.

### Executable/testable artifact

```text
tasty6-shadow-gate
```

The executable must be built/deployed without broker-write credentials or order-submission capability.

### Inputs

```text
Current Prediction
+
Current Candidate
+
Validated Setup Registry
+
Current Market State
+
Current Portfolio State
+
Current System Health
```

### Gate checks

#### Setup

- active validated setup match

#### Forecast

- confidence threshold
- expected after-cost return threshold

#### Market

- fresh quote
- acceptable spread
- acceptable liquidity
- contract still valid

#### Portfolio

- position size
- total exposure
- concentration
- correlated exposure
- maximum simultaneous positions
- frequency limits
- daily loss limits

#### Infrastructure

- feed healthy
- journal healthy
- clock healthy
- risk state healthy
- broker status known
- kill switch inactive

Any uncertainty results in abstention.

### Four research populations

Always report separately:

1. full simulated stream
2. gate-eligible simulated stream
3. would-be-live promoted stream
4. rejected / abstained counterfactuals

### Acceptance gate

**Stop boundary:** Do not begin the next build until this gate is demonstrated and recorded.

Shadow operation is stable across predefined sessions and market conditions, every decision is replayable, and the process has no broker-write permission.

---

## Build 14 — Human-Confirmed Live Gateway

### Objective

Introduce the first broker-write-capable process under strict operational isolation.

### Executable/testable artifact

```text
tasty6-live-gateway
```

This is the first artifact permitted to possess broker-write capability, and only in the explicitly enabled live environment.

### Separate state and credentials

- broker credentials
- live orders
- live positions
- live P&L
- live risk state
- kill switch
- reconciliation state

### Required operational controls (must be implemented and tested before any capital)

- Separate operational go/no-go approval (distinct from setup validation)
- Mandatory ARM control requiring the exact case-sensitive phrase `Trade-`
- Server-issued ARM lease: memory-only, 120-second default TTL, 300-second maximum, single-use, and bound to session + gate decision + exact order fingerprint
- Automatic ARM revocation on expiry, use, order change, stale/unhealthy state, reconciliation uncertainty, kill switch, and gateway restart
- Broker dry-run using the identical order body before a live submission
- Minimum size and initially defined-risk structures only
- Live exit and protective-order ownership (who owns cancels, replaces, stops)
- Approval and signal expiration (stale approvals must not submit)
- Kill-switch modes (see below)
- Broker sandbox / paper testing before production credentials
- Operator runbook drills (rejected order, disconnect, restart mid-order)
- Restart during every order state with exact recovery behavior
- Eventual reconciliation deadlines (hard time bounds to reach healthy state)
- Blocking when broker truth is uncertain (no new orders until reconciled)

### Kill-switch modes

```text
BLOCK_NEW          # refuse new submissions; leave open orders untouched
CANCEL_OPEN        # cancel open orders; no new submissions
MANAGED_FLATTEN    # separately authorized; flatten positions under controlled policy
```

`MANAGED_FLATTEN` requires distinct operational authorization beyond ordinary kill-switch activation.

### Workflow

```text
Gate Promotion
    ↓
Live Ticket
    ↓
Human Reviews
    symbol
    contract
    side
    quantity
    limit
    maximum loss
    exit policy
    signal expiry
    ↓
ARM LIVE (type exact `Trade-`)
    ↓
SERVER ISSUES SHORT-LIVED, SINGLE-USE,
INTENT-BOUND LEASE
    ↓
FINAL TICKET CONFIRMATION
    ↓
BROKER DRY RUN
    ↓
SECOND INDEPENDENT RISK CHECK
    ↓
Broker Submission
```

The UI never grants submission authority. It only requests a server lease, and typing the phrase never places an order. The isolated gateway consumes that lease before one submission attempt. The broker dry-run uses the intended order body, and the second risk check is mandatory because account and market state may change while approval is pending. Retries require a new submission attempt identifier and must not reuse a consumed ARM lease.

### Simulated twin requirement

For every live order, create a corresponding simulated twin at submission time. The twin must use:

- the same originating prediction
- the same candidate
- the intended submission time
- the pre-live market state

The twin must **never** be seeded from the actual live fill. Twin creation begins with the first live order; Build 15 adds divergence analysis and governed fill-model research.

Live fills are recorded as `ExecutionAttempt` records with `venue = LIVE`.

### Startup reconciliation

```text
Connect Broker
    ↓
Fetch Open Orders
    ↓
Fetch Positions
    ↓
Fetch Balances
    ↓
Reconcile Local State
    ↓
Healthy?
  ↙     ↘
No      Yes
Block   Enable
```

### Acceptance gate

**Stop boundary:** Do not begin the next build until this gate is demonstrated and recorded.

Broker orders, positions, and balances reconcile exactly; duplicate orders cannot be created through retry/restart; uncertainty blocks new orders; every live order has a simulated twin built from pre-live state; kill-switch modes and restart-under-load behavior are proven. Exact phrase, near-match rejection, expiry, single use, order/gate/session mismatch, operator revocation, gateway restart, stale state, and replay/shadow refusal tests all pass. No broker submission API is callable without a matching consumed ARM authorization, successful dry-run, final confirmation, and independent risk approval.

---

## Build 15 — Live / Simulation Twin Analysis

### Objective

Continue the simulated twin beside every live trade and measure divergence.

### Executable/testable artifact

```text
tasty6-twin-analyze
```

It must generate a reproducible divergence report keyed to live order/fill IDs, simulated twins, and the exact fill-policy/cost-model versions.

Twin creation itself is required from Build 14; this build adds analysis and governance of fill-model changes.

### Completeness rule

Every live order must have either:

- a completed twin comparison, or
- an explicit unresolved reason (with incident ID / reason code).

No live order may be silently omitted from twin accounting.

### Compare

- simulated fill vs actual fill
- simulated slippage vs actual slippage
- expected vs actual fees
- simulated exit vs actual exit
- expected vs actual P&L
- order-state divergence
- latency divergence

### Governance rule

The simulator does **not** automatically learn from live fills.

Use:

```text
Live Comparison
    ↓
Offline Fill-Model Experiment
    ↓
Versioned Validation
    ↓
New Fill-Policy Version
```

Historical research remains tied to its original fill-policy version. A new fill-policy version never retroactively changes historical results; comparisons across versions must be reported as distinct experiments.

### Acceptance gate

**Stop boundary:** Do not begin the next build until this gate is demonstrated and recorded.

Any simulator change from live evidence is explicit, versioned, reproducible, and independently validated. Every live order is accounted for in twin analysis.

---

## Build 16 — Optional Controlled Automation

### Objective

Treat automated broker submission as a new operational privilege, not a normal feature toggle.

### Executable/testable artifact

Controlled automation is an explicitly authorized mode of `tasty6-live-gateway`, protected by a distinct capability boundary, rollout configuration, and rollback path.

### Progression

```text
LIVE_CONFIRMED
    ↓
Evidence Threshold
    ↓
Automation Approval
    ↓
LIVE_AUTOMATED
```

### Expansion rule

Expand **one dimension at a time**:

- eligible setup count
- universe
- frequency
- position size

Never widen all dimensions simultaneously.

### Required acceptance conditions

Automation mode may be enabled only when all of the following are true:

1. expansion is one-dimensional;
2. sufficient evidence exists under predetermined criteria;
3. predefined limits (exposure, loss, operational-error, fill-divergence, calibration) are configured;
4. rollback to the prior safe mode has been demonstrated (not merely available).

### Required rollback

Every expansion defines:

- rollback trigger
- prior safe mode
- maximum exposure
- maximum loss
- operational-error threshold
- fill-divergence threshold
- calibration threshold

### Acceptance gate

**Stop boundary:** Do not begin the next build until this gate is demonstrated and recorded.

One-dimensional expansion, evidence thresholds, predefined limits, and demonstrated rollback are all proven. The prior safe mode remains tested and immediately available.

---

# 9. Master Milestone Summary

| Milestone | Builds | Demonstrable outcome | Broker-write capability |
|---|---|---|---|
| **M0 — Contracts** | 0A | ADRs, schemas, IDs, dispositions, config/time/storage contracts | None |
| **M1 — Durable Evidence Spine** | 0B–2B | raw capture, append-only journal, dual replay, recovery, first golden session | None |
| **M2 — Market Context** | 3 | causal mover rankings reproducible live/replay | None |
| **M3 — Predictive Stream** | 4–5 | complete scheduled predictions, ledger, delayed labels, honest forecast scoring | None |
| **M4 — Option Simulation** | 6–9 | point-in-time candidates, simulated exchange, positions, reconstructable after-cost P&L | None |
| **M5 — Research Authority** | 10–11 | reproducible experiments and immutable validated-setup registry, possibly empty | None |
| **M6 — Production Qualification** | 12 | bounded queues/memory/lanes, latency/fault/recovery qualification; Build 10 evidence reproduced under load | None |
| **M7 — Shadow Selection** | 13 | would-be-live decisions and counterfactuals under production-style load | None |
| **M8 — Supervised Live** | 14–15 | human-confirmed minimum-size trading plus live/sim twin evidence | Human-confirmed only |
| **M9 — Controlled Automation** | 16 | separately authorized, reversible evidence-gated automation | Explicitly enabled only |

---

# 10. Golden Session Expansion by Build

The golden session begins in Build 2A/2B and gains additional expected outputs as the engine grows.

### Build 2A / 2B

- normalized events
- snapshots
- data-health transitions

### Build 3

- mover observations
- mover rankings

### Build 4

- feature frames
- predictions
- prediction dispositions

### Build 5

- outcome labels
- forecast metrics

### Build 6

- option candidates
- candidate dispositions

### Build 7–9

- simulated orders
- simulated fills
- position transitions
- exits
- P&L

### Build 13

- gate decisions
- gate dispositions

Golden-session hashes become part of CI regression testing. Replay delivery time is excluded from all golden hashes.

---

# 11. Continuous Workstreams

These begin early and continue throughout the project.

## Observability

- structured logs
- metrics
- traces
- queue depth
- event lag
- data freshness
- health state
- reason codes
- decision traces

Every decision path should answer:

> Why was this prediction, candidate, rejection, trade, exit, or abstention produced?

## Testing

- unit tests
- property/invariant tests
- golden-session replay
- fault injection
- load tests
- soak tests
- restart tests
- recovery tests
- broker-adapter contract tests
- reconciliation tests

## Security

- least-privilege credentials
- environment separation
- no secrets in journal/config snapshots/UI
- auditable permission changes
- isolated broker-write capability

## Operations

Runbooks for:

- degraded feed
- stale market data
- broker outage
- rejected order
- inconsistent positions
- journal corruption
- restart recovery
- emergency shutdown
- kill-switch activation (BLOCK_NEW / CANCEL_OPEN / MANAGED_FLATTEN)

## Research Governance

- frozen evaluation windows
- chronological validation
- purge / embargo
- experiment inventory
- multiple-testing awareness
- survivorship-bias controls
- predetermined promotion criteria
- predetermined retirement criteria

---

# 12. First MVP

The first useful Tasty 6 does not require live trading.

```text
1 underlying
    +
bounded option chain
    ↓
market recorder
    ↓
raw + normalized journal
    ↓
raw + normalized replay
    ↓
mover classification
    ↓
1m + 5m forecasts
    ↓
outcome labels
    ↓
small option candidate set
    ↓
simulated exchange
    ↓
position engine
    ↓
candidate ledger
    ↓
research
    ↓
validation
    ↓
validated setup registry
    ↓
performance qualification
    ↓
shadow gate
```

No live broker writes are required to prove the research system. Formal validation and the setup registry precede the shadow gate.

---

# 13. Build Dependency Graph

```text
BUILD 0A
Architecture / Contracts
      ↓
BUILD 0B
Journal Prototype
      ↓
BUILD 1
Recorder (raw before normalize)
      ↓
BUILD 2A
Raw Replay
      ↓
BUILD 2B
Normalized Replay (equiv. to raw downstream)
      ↓
BUILD 3
Mover Engine
      ↓
BUILD 4
Predictions + Early Ledger
      ↓
BUILD 5
Outcome Labels
      ↓
BUILD 6
Option Scenario Optimizer
      ↓
BUILD 7
Simulated Exchange
      ↓
BUILD 8
Position Engine
      ↓
BUILD 9
Full Simulation
      ↓
BUILD 10
Research Engine
      ↓
BUILD 11
Validated Setup Registry
      ↓
BUILD 12
Performance / Recovery Hardening
(+ revalidate Build 10 evidence under load)
      ↓
BUILD 13
Shadow Gate
      ↓
BUILD 14
Human-Confirmed Live (+ twin from pre-live state)
      ↓
BUILD 15
Live / Simulation Twin Analysis
      ↓
BUILD 16
Optional Automation
```

---

# 14. Initial Codex Assignment Sequence

Do not give Codex Builds 0–2 as one assignment.

Use five independent implementation tasks for the foundation.

## Assignment 1 — Build 0A

Deliver:

- architecture decisions
- minimal repository skeleton
- event contracts
- canonical IDs (including decision_frame_id, observation_id, execution_attempt_id, evidence_bundle_id)
- lifecycle dispositions
- ExecutionAttempt model
- authoritative vs projection observation model
- config hashing
- storage-policy document
- injected Clock contract
- schema-evolution policy
- required ADR set
- tests

Stop at the acceptance gate. Storage ADRs must be ACCEPTED before Assignment 2.

## Assignment 2 — Build 0B

Deliver:

- append-only journal
- reader
- checksum handling
- schema-version handling and migration/reader compatibility
- observation-ledger persistence contract
- journal verification tool
- corruption/restart tests
- archive restoration and retention dry-run tests

Stop at the acceptance gate.

## Assignment 3 — Build 1

Deliver:

- read-only broker adapter
- recorder
- one underlying
- bounded option chain
- raw persistence **before** normalization
- normalized persistence
- integrity metrics

Stop at the acceptance gate. Broker ADRs must be ACCEPTED before this assignment.

## Assignment 4 — Build 2A

Deliver:

- raw replay
- replay clock
- fault injection
- restart recovery
- first golden session (raw path)
- original receive_timestamp preserved; delivery time excluded from research artifacts

Stop at the acceptance gate.

## Assignment 5 — Build 2B

Deliver:

- normalized replay
- hard rule that normalized events are never re-normalized
- downstream snapshot equivalence with raw path
- golden-session stability for normalized path

Stop at the acceptance gate.

Do not begin mover/prediction work until these five assignments pass.

---

# 15. What Codex Must Not Do

Codex must not:

- start with the ML model
- start with automated live orders
- start with a large UI
- optimize latency before correctness
- collapse prediction and trade construction into one object
- let rejected opportunities disappear
- use final/future prices in historical features
- mutate an old prediction after the outcome arrives
- use simulation positions as live positions
- let the live gate alter the simulation stream
- silently skip bad market data
- assume midpoint fills
- create unbounded worker queues
- give broker-write credentials to research/shadow processes
- promote a setup from a handful of winners
- pass normalized events through normalization again
- silently change fill assumptions from live observations
- rewrite an existing validated setup in place
- allow missing_observations > 0 without an explicit INELIGIBLE/EXPIRED disposition and incident ID
- journal only after normalization (raw must be persisted first)
- collapse multiple candidates or execution attempts into a single mutable observation record
- treat ObservationProjection as authoritative source of truth
- seed a simulated twin from the actual live fill
- enter replay delivery time into features, decisions, or golden hashes
- rank independent capacity lanes with a single global numeric priority

---

# 16. Definition of Tasty 6 V1

Tasty 6 V1 is complete for its initial scope when:

```text
REAL MARKET
    ↓
RECORDED (raw before normalize)
    ↓
RAW + NORMALIZED REPLAYABLE
    ↓
MOVERS IDENTIFIED
    ↓
PREDICTIONS GENERATED
    ↓
OUTCOMES LABELED
    ↓
OPTIONS EVALUATED
    ↓
TRADES SIMULATED
    ↓
COMPLETE LEDGER MAINTAINED
    ↓
EDGE MEASURED
    ↓
SETUPS VALIDATED OR HONESTLY REJECTED
    ↓
ENGINE LOAD/RECOVERY QUALIFIED
    ↓
LIVE GATE SHADOWED
```

A result of:

```text
Validated setups = 0
```

is acceptable and correct.

The system must never be designed to force itself to discover a profitable strategy.

---

# 17. Governing Rule

**Data before models.**  
**Journal before broker complexity.**  
**Raw before normalize.**  
**Replay before optimization.**  
**Prediction before option construction.**  
**Ledger from the first prediction onward.**  
**Simulation before validation.**  
**Validation before promotion.**  
**Performance qualification before shadow gating.**  
**Shadow before capital.**  
**Human confirmation before automation.**  
**Live evidence informs offline research, never silent simulator mutation.**  
**Twin created with every live order from pre-live state.**

And throughout all of it:

> **Preserve the complete declared predictive stream and its lineage.**

---

# 18. Master Implementation Rule

No build earns promotion because code exists. A build earns promotion only when its **artifact runs, evidence is persisted, failure behavior is tested, replay remains trustworthy, and the acceptance gate is recorded**.

The system must remain comfortable producing any of these outcomes:

- no prediction because data is invalid;
- no candidate because no option expression is attractive after costs;
- no validated setup because research did not establish sufficient evidence;
- no shadow promotion because current conditions fail the gate; or
- no live order because risk, reconciliation, health, or human approval is uncertain.

Tasty 6 is successful when it preserves truth and controls risk—not when it maximizes the number of trades.
