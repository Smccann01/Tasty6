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
WARM (1–5 s)                                  HOT (each market event)
roster + forecast + option surface            250 ms price/flow tape
  → exact two-leg verticals                     → price/volume/flow/IV acceleration
  → cloned consider() preflight                 → 1 s persistence
  → STAGED / ARMED / BLOCKED                     → fresh-ticket lookup
  → immutable 3 s magazine                       → cached-veto + live consider/risk
                                                  → governed SIM submit or shadow record
```

`StagedCandidate`, `ArmedTicket`, `HotTrigger`, and `FireDecision` have immutable IDs and causal
lineage. Defaults are a 2,000 ms quote TTL, 75,000 ms Greek TTL, 3,000 ms consider/ticket TTL,
250 ms feature buckets, 1,000 ms persistence, 500 ms release, a 30-second absolute entry-age cap,
an entry in the first 20% of predicted duration, and at least 60 seconds of predicted remainder.
Any stale or future timestamp blocks the candidate; the hot loop never waits for a refresh.

The executable magazine uses only the four vertical families already supported by the session
engine. Single calls and puts remain research expressions until they have a first-class execution
contract. Each warm preflight runs the unchanged `consider()` against a cloned current SIM state;
the real state runs `consider()` again on the fire tick. This preserves pause, overlap, slot, loss,
defined-risk, cooldown, teacher, liquidity, fill-uncertainty, and liquidation-buffer gates.

`<state-dir>/fast-entry.json` publishes the current magazine, blocked rows, recent trigger/fire
decisions, shadow-eligible count, submissions, median ignition-to-decision latency, and p95
decision-to-submit latency. The engine status also publishes armed/blocked counts. The journal poll
default is 50 ms so journal availability does not consume the original 250 ms budget. Every
completed magazine, fire, hold-at-fire, and Wave exit request is durably appended to the run's
`fast-entry.t6j` evidence log.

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

Fast timing is a different component and cannot reuse that authority by accident. A campaign for
fast entry must freeze the exact hot-trigger, magazine, and fire-policy versions in its
`WaveActivation`; pass it separately with `--fast-wave-activation <artifact>`. Runtime validation
rejects any artifact whose detector, selector, or cost-policy version differs. Until such a campaign
qualifies, the magazine and fire decisions run in shadow while the original selection path remains
the control.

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
