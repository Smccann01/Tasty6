# Tasty6 Wave Trader

The Wave Trader is an isolated, deterministic SIM/research path implementing:

```text
SCAN → DETECT → FOCUS → ATTACK → MANAGE → LEARN
```

It does not replace TastyCast and has no broker-write authority. Promotion requires the
chronological multi-session A/B evidence described in the master upgrade program.

## Implemented operating slice

- Frozen identifiers and serializable contracts for action, waves, forecasts, remaining value,
  playbooks, attacks, health, outcomes, failure attribution, and tactical shadow assessments.
- Abnormal-change Action Hunter and bounded focus allocation (20 watch / 5 hot / 3 attack).
- OI terrain construction without hard-coded support, resistance, or magnet semantics.
- Causal 5/15/30/60-second Flow Radar windows for underlying and option participation.
- Stateful WaveState detector with confirmation hysteresis and immutable WaveId lineage.
- Separate deterministic ignition, continuation, and exhaustion/reversal controls.
- 30/60/120/180/300/600-second competing barrier-race forecasts.
- Deterministic playbook routing, after-cost RemainingWaveValue, and real-contract selection.
- Tradeable-move gate that still requires the existing `consider()` result.
- Risk-first Wave Position Manager with a hard 600-second ceiling.
- Post-hoc wave labeler, separate trade-wave outcomes, and diagnostic failure attribution.
- Accelerator selection that requires output equivalence and a valid CPU fallback.
- JSONL replay executable for an end-to-end causal operating pass.
- Horizon-separated factor-residual artifacts that shift the complete return distribution.
- Chronologically trained logistic controls and deterministic GBDT challengers with fixed holdouts.
- Strict read-only OpenAI tactical tooling and a separate post-session analyst/supervisor workflow.
- Identical-opportunity multi-session qualification and content-bound governed SIM activation.
- Session projection attachment and a dedicated Wave workspace in the operator UI.
- A two-clock fast-entry slice: continuously refreshed vertical magazines on the warm path and a
  market-event hot path that never performs forecast inference, chain reconstruction, or structure
  search.

## Fast-entry slice

The operating sequence is deliberately split:

```text
WARM WORKER (coalescing 1–5 s)                HOT (each market event)
Action Hunter focus + cached forecast         250 ms price/flow tape
  → OI terrain + conditional ScenarioSets        → update 20/5/3 acceleration focus
  → primary + protection preclear               → 1 s entry / protected 500 ms reversal
  → STAGED / ARMED / BLOCKED                     → fresh-ticket lookup
  → age-indexed remaining-excursion curve        → cached-veto + bounded dynamic risk
  → immutable 3 s magazine                       → authoritative consider() bind
                                                  → bounded SIM learning submit
```

`StagedCandidate`, `ArmedTicket`, `HotTrigger`, and `FireDecision` have immutable IDs and causal
lineage. Defaults are a 5,000 ms magazine quote TTL, 330,000 ms provider-Greek TTL, 3,000 ms consider/ticket TTL,
250 ms feature buckets, 1,000 ms new-entry persistence, 500 ms eligible loss-protection reversal
persistence, 500 ms release, a 30-second absolute entry-age cap,
an entry in the first 20% of predicted duration, and at least 60 seconds of predicted remainder.
Any stale or future timestamp blocks the candidate; the hot loop never waits for a refresh.
The Greek TTL includes a 30-second buffer over DXLink's observed five-minute authoritative cadence.
The fire tick independently requires every ticket leg's freshest live quote to be at most two
seconds old.
When a direction-matched canonical Wave evaluation exists, its `wave_started_at` drives the
late-entry clock; a later local trigger cannot make an old wave young again.

The executable magazine uses only the four vertical families already supported by the session
engine. Single calls and puts remain research expressions until they have a first-class execution
contract. Both directional shelves are built continuously. An ordinary cached TastyCast `ABSTAIN`
does not close them; a recent forecast is a veto only when it strongly opposes the breakout
direction. Each warm preclear runs `consider()` against a cloned current SIM state with
direction-local evidence. Up and down shelves are valued independently against an explicit
SIM-learning breakout prior: 65% continuation, 25% failure at 65% of the model-derived magnitude,
and 10% stall. TastyCast supplies magnitude and keeps its hard veto; this prior is not a served
forecast. The fire tick runs a small dynamic risk check, then the real state binds the
breakout-selected family through `consider()`. This preserves pause, overlap, slot, loss,
defined-risk, cooldown, teacher, liquidity, fill-uncertainty, positive after-cost economics, and
liquidation-buffer gates without cloning the runtime on the hot path.

The hot trigger is causal and breakout-first. It compares the current price with a pre-ignition
reference range, noise-normalizes the distance outside that range, requires velocity in the same
direction, then blends acceleration and participation as confirmation. Acceleration inside the old
range cannot fire. The default confirmation remains one second so a single noisy print does not
become a trade.

Every new root trade requires an already armed opposite-side protection candidate whose maximum
risk is no larger than the root's. One daily-order slot is reserved while that root remains open.
The protection state is persisted with the position and exposed to the cockpit and research ledger.
It watches at −6% adverse excursion from the conservative post-fill liquidation baseline and
becomes eligible only after two healthy one-second marks at or below −10%.

When an eligible losing position receives a persistent opposing signal, confirmation contracts to
500 ms. Management closes the old position before selection; a successfully closed position may be
replaced on the same tick despite the normal symbol cooldown. The replacement must pass with fresh
quotes, equal-or-smaller defined risk, and all other gates. If it cannot, the system stays flat.
The old spread closes atomically before the replacement order exists. Submission leaves the chain
in `REVERSAL_REQUESTED`; it becomes `REVERSED` only after the whole replacement spread fills. A
rejected, cancelled, or expired replacement becomes `FLATTENED`, consumes the one permitted
attempt, and is never retried.

The chain permits exactly one reversal, preventing loss-driven ping-pong or martingale sizing. A
generation-one reversal closes when combined root-plus-child after-cost P&L reaches +2% of the
root's risk, or earlier under ordinary risk management. No other gate is bypassed. The new trade
still needs fresh quotes, after-cost positive economics, capacity, loss and defined-risk headroom,
and the final authoritative `consider()` result.

The entry economics gate is derived from the position stop rather than duplicated configuration:
immediate-liquidation return must exceed `stop + 5% RoR headroom`. The default −20% stop therefore
implies a −15% floor. Completed trade evidence separately records fees, modeled entry slippage,
opening/closing spread cost, initial liquidation return, stop, and exit cause. Attribution reports
preserve explicit missing coverage for older trades.

`<state-dir>/fast-entry.json` publishes the current magazine, Action Hunter focus, blocked rows,
recent trigger/fire decisions, worker health, shadow/submission counts, deliberate confirmation time,
p95 ingest-to-decision, p99 hot evaluation, and p95 decision-to-submit. The same operating summary
is in the browser cockpit. The journal poll default is 50 ms. Fast audit records are queued on the
hot path and drained by the warm publication cycle; every completed magazine, fire, hold-at-fire,
and Wave exit request is durably appended to the run's `fast-entry.t6j` evidence log.

## Why-no-trade decision trace

`fast-entry.json` and the browser control plane publish an authoritative per-symbol decision trace.
It keeps attention, warm construction, hot Wave detection, fire, execution, and position management
as parallel correlated lanes. It does not serialize magazine construction behind ignition and has
no execution authority.

Each lane reports `NOT_REACHED`, `WAITING`, `READY`, `PASSED`, `BLOCKED`, or `TERMINAL`, with stage
entry/evaluation/exit timestamps, exact reason codes, observed/required facts, source IDs, and policy
versions. Candidate rows retain quote, Greek, and consider ages. Trigger holds retain score and
one-second persistence progress. The engine chooses one deterministic primary blocker but publishes
all blockers and a machine-produced next condition; the UI performs no trading inference.

Only trace changes are durably journaled as `FAST_WAVE_DECISION_TRACE`. Diagnostic trace writes run
on the warm publication clock and cannot block the hot actor. Fire decisions and submissions keep
their existing stronger audit semantics. The live projection is bounded to 32 symbols with open
positions and the primary symbol retained first; trace history is pruned with the same roster.

## Replay command

Each non-empty input line must be a serialized `WaveFrame`. Frames must be chronological per
symbol. Output is one `WaveEvaluation` per line.

```bash
cargo run -p tasty6-wave-app --bin tasty6-wave -- frames.jsonl --output wave-evaluations.jsonl
```

The output authority is always `SIM_RESEARCH_ONLY_NO_BROKER_WRITE_AUTHORITY`.

Pass `--state-dir <session>/wave` to write full causal frame/action/evaluation evidence and
atomically publish `latest/<SYMBOL>.json`. The continuous session engine can attach that evidence
with `--wave-state-dir <session>/wave`; it rejects stale, future-dated, oversized, mismatched-symbol,
or excess-authority evidence before adding `waveTrader` to the UI projection.

## Research and qualification commands

```bash
# Replay-only future-derived labels
cargo run -p tasty6-wave-app --bin tasty6-wave-research -- label label-input.json --output wave-outcome.json

# Horizon-specific residual correction
cargo run -p tasty6-wave-app --bin tasty6-wave-research -- compile-residuals residuals.json --output residual-artifact.json

# Logistic control + GBDT challenger, with a strictly later holdout
cargo run -p tasty6-wave-app --bin tasty6-wave-research -- train-specialist training.json --output specialist-report.json

# Identical-opportunity chronological TastyCast/Wave comparison
cargo run -p tasty6-wave-app --bin tasty6-wave-research -- qualify campaign-outcomes.json --output qualification.json

# Available only when the report passed every qualification gate
cargo run -p tasty6-wave-app --bin tasty6-wave-research -- activate activation-input.json --output wave-activation.json
```

The activation command has no force/manual-bypass option. It binds the frozen configuration and
qualification-report SHA-256 into a SIM-only artifact. Supplying that artifact to
`tasty6-session-engine --wave-activation <artifact>` enables only the qualified SIM selection gate:
the Wave candidate key must match an existing spread evaluation and the unchanged `consider()` and
risk checks still run. Without the artifact, Wave evidence is display/shadow only. Position-manager
promotion remains a separately qualifiable component; the activation does not silently replace the
fixed management control.

Fast timing is a different component and cannot reuse that authority by accident. Produce its
dedicated report and optional activation with:

```bash
cargo run -p tasty6-wave-app --bin tasty6-fast-qualify -- \
  fast-campaign.json fast-entry-outcomes.jsonl fast-entry-qualification.json \
  --activation-output fast-wave-activation.json
```

The `FastEntryQualificationReport` gates p95 ingest-to-decision, p99 hot evaluation, p95
qualified-to-submit, first-20%-of-wave fill rate, capture improvement versus control, false fires,
MAE, expectancy, and tail loss. Its content-bound `FastWaveActivation` must freeze
`FAST_WAVE_DIRECTIONAL_BREAKOUT_TRIGGER_V2`, `FAST_WAVE_MAGAZINE_V2`, and `FAST_WAVE_FIRE_V2`; pass
it separately with `--fast-wave-activation <artifact>`. Generic `WaveActivation` JSON does not
deserialize as this authority. Without the artifact the engine is `SIM_LEARNING_ACTIVE` and may
submit bounded SIM breakout trades. With a valid artifact it is `QUALIFIED_SIM_ACTIVE`. Both modes
remain broker-disabled; qualification changes evidence status, not live-write capability.

The OpenAI workflows read `OPENAI_API_KEY` only from the environment and use the Responses API with
`store: false` and strict schemas:

```bash
cargo run -p tasty6-wave-app --bin tasty6-wave-tactical -- tactical-evidence.json --symbol AMD --output assessment.json
cargo run -p tasty6-wave-app --bin tasty6-wave-research-agents -- post-session-evidence.json --output research-program.json
```

Tactical tools are an exact read-only allowlist. Research agents receive immutable post-session
evidence and can propose only single-component chronological replay experiments.

## Authority boundaries

- ActionScore allocates attention only.
- OI is structural context only.
- A WaveForecast does not authorize an order.
- The attack gate requires action, a confirmed wave, an approved playbook, continuation, remaining
  opportunity, acceptable MAE/barrier race, liquid option economics, and the existing safety gate.
- OpenAI `TacticalAssessment` is frozen as `SHADOW_ONLY_NO_EXECUTION_AUTHORITY`.
- Future prices are accepted only by the post-hoc labeler.
- Wave exits can force an exit but cannot override a risk exit.

## Still gated by evidence

All required software paths exist, but the Wave challenger is not claimed qualified. Representative
identical chronological tapes must still be run through M18. Until a report passes those empirical
gates and produces a matching governed activation, TastyCast remains the comparison control and
Wave evidence remains SIM/research-only. OpenAI remains shadow/hypothesis-only in either case.

## Master-program status

| Milestone | Status |
|---|---|
| M0 control freeze / learner audit | Control unchanged; horizon/factor residual compiler added and full return distributions shift together. |
| M1 contracts and identity | Implemented. |
| M2 causal wave labeler | Implemented as a replay-only contract and research CLI; future samples cannot enter the live engine. |
| M3 OI landscape | Implemented. |
| M4 Flow Radar | Implemented for 5/15/30/60-second causal windows. |
| M5 Action Hunter | Implemented. |
| M6 Focus Allocator | Implemented with bounded defaults. |
| M7 WaveState detector | Implemented with hysteresis and immutable identity. |
| M8 specialist predictors | Horizon-specific targets, deterministic logistic controls, GBDT challengers, and chronological holdout validation implemented. Temporal/foundation models remain optional research challengers. |
| M9 short-horizon barrier race | Deterministic control implemented. |
| M10–M15 forecast through attribution | Deterministic contracts and policies implemented. |
| M16 tactical intelligence | Strict Responses API tool host, immutable evidence registry, schema validation, and shadow-only materialization implemented. |
| M17 research agents | Ignition, contract, exit, and supervisor workflow implemented with hypothesis-only authority. |
| M18 chronological A/B | Runner/metrics implemented; no representative campaign result is claimed yet. |
| M19 promotion | Governed, content-bound SIM activation implemented; unavailable unless M18 returns eligible evidence. |
