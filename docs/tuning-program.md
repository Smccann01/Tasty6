# Tasty 6 Tuning Program

**Started:** 2026-09-18  
**Authority:** SIM research only; broker write remains `NONE`  
**Rule:** Tune chronologically. Never promote a model, probability, or strategy from same-session
fit or UI appearance.

## Release gates

| Release | State | Gate |
|---|---|---|
| T0 — Truth and safety | Implemented; next-session proof pending | No false calibrated-direction label; no transaction-cost zero-second stop; selector limits visible. |
| T1 — Bounded runtime | Implemented first reduction; soak pending | Source age p95 <500 ms, projection p95 <50 ms, source-to-UI p95 <1 s, flat RSS. |
| T2 — Bounded storage | Implemented; first close proof pending | Verified learning precedes compaction; ordinary completed session compact; root ≤12 GiB. |
| T3 — Forecast skill | Evidence accumulation | Direction Brier skill >5% over baseline, ECE <3%, 80% coverage 77–83%, 50% coverage 47–53%, ≥20 sessions. |
| T4 — Option distributions | Not promoted | Qualified joint price/IV paths, calibrated path events, p95 <50 ms/symbol. |
| T5 — Strategy selection | Shadow qualifier implemented; not promoted | ≥500 completed trades, positive 95% expectancy lower bound, PF >1.15, positive at 1.5× costs, and shadow qualification improves admitted expectancy/tail loss on chronological holdout. |
| T6 — Operator qualification | Partial UI implemented | Health/tuning evidence visible, responsive UI, complete-session and recovery acceptance. |

## Implemented T0 controls

- Conformal interval evidence cannot produce calibrated direction authority.
- New SIM entries must pass forecast acceptance and forecast-compatible strategy eligibility.
- Candidate modeled EV, target/stop directional edge, return/risk, liquidity, fill uncertainty, defined risk, portfolio risk,
  quote freshness, and immediate conservative liquidation are checked before submission.
- Per-symbol cooldown, no same-symbol overlap, maximum five open positions, twelve orders per
  session, $2,000 aggregate defined risk, and $500 realized-loss cutoff are enforced.
- Every selector rejection is counted by reason in `engine-status.json`.
- Position safety continues independently of new-entry eligibility.
- `TASTY6_TRADE_QUALIFICATION_SHADOW_V1` records forecast-setup, net-Greek-response,
  ScenarioSet-economics, cost-stress, freshness, and reachability checks for every expression. The
  independent sidecar verifies deterministic parity and stores bounded latest state. It cannot
  block entries until a chronological promotion report passes.

## Implemented T1 controls

- Machine projections use compact JSON and content hashes.
- Movers, open portfolio state, and research are stored once in the complete base projection.
- Symbol files store local state; the loopback projection server merges shared state before
  validation and SSE delivery.
- Current projections are published through a bounded latest-wins Unix socket and held once in the
  projection server's in-memory cache. Compact JSON under the per-user runtime directory remains a
  temporary failover/diagnostic bridge, not durable evidence.
- Closed trades are removed from live position projection and retained in the research ledger.
- Open chart history is bounded to six minutes of five-second buckets.
- Durably archived closed-position histories and order reconstructions are pruned from checkpoint
  state.
- DEGRADED/OVERLOAD reduce publication frequency; the default checkpoint cadence is three minutes.

## Implemented T2 controls

The end-of-session order is immutable:

```text
stop writers
→ verify raw and normalized journals
→ publish storage report
→ compile forecast/outcome/trade episodes and seven shadow learners
→ generate stable negative-segment proposals
→ run expanding-window, day-blocked walk-forward qualification
→ hash the multi-learner artifact into the verified bundle
→ write matching LEARNING_BUNDLE_VERIFIED marker
→ compact exact transient allowlist
→ enforce root/session/golden bounds
```

Evidence sufficiency means “review may begin,” not “deploy.” Only a proposal marked
`QUALIFIED_FOR_REVIEW` may enter `tasty6-learner-policy promote`; promotion requires a named human,
an audit reason, and a later effective trading date. The V1 activation surface is deliberately
limited to SIM-only structure blocks. Rollback publishes a superseding policy rather than erasing
history.

Compaction refuses unverified, symlinked, escaped, unsupported, or golden paths. Replay does not
train the live forecaster; only deliberately promoted golden sessions retain full replay material.

## Next chronological evidence run

At the next clean regular session:

1. Start the rebuilt session engine and projection server together.
2. Confirm every accepted forecast says direction uncalibrated.
3. Confirm selector-rejection counters include entry-liquidation decisions and that no filled trade
   exits at zero seconds solely from spread/fees.
4. Capture source-age, projection, checkpoint, CPU, RSS, payload, and write-amplification deltas.
5. At close, compile learning and verify current-session compaction.
6. Compare forecast Brier/log loss/coverage with fixed naïve baselines; do not tune thresholds from
   that same day's result.
7. Join shadow qualification decisions to matured trades and report admitted/rejected win rate,
   expectancy, stop frequency, expected shortfall, 1.5×-cost stress, and rejection reasons.

## Promotion boundary

T3–T5 are statistical programs, not code-completion labels. Their implementations remain shadow or
SIM research until the sample counts and chronological gates above pass. A failed result preserves
`ABSTAIN`, `UNCALIBRATED`, or no promoted setup; it never relaxes the gate.
