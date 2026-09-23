# TastyCast V3.2–V3.7 shadow program

The V3.0–V3.5 models in this program are frozen as TastyCast V4 Phase 0 controls A0–A5.
See [`docs/programs/TastyCast_V4_Master_Program.md`](programs/TastyCast_V4_Master_Program.md)
and ADR-0017. This document is not rewritten; V4 work is additive and cannot silently replace
these incumbents.

The program extends TastyCast without changing the authority of the analytical barrier surface,
the V3.1 campaign, compatibility pruning, SIM selection, or live execution.

## Governing invariant

Current operating models remain authoritative until a separate chronological qualification
artifact promotes a challenger. Merely loading a model artifact can only attach `SHADOW_ONLY_*`
evidence.

## V3.2 — Feature-conditioned hazard

- `MarketStateSnapshot` records timestamped causal values and explicit missingness.
- Initial live features cover underlying returns, velocity, acceleration, realized volatility,
  ensemble agreement, regime confidence, mover rank/velocity/persistence, spread quality, relative
  volume, session-relative time, SPY/QQQ/IWM/DIA/SMH/SOXX context, and the nearest call/put IV
  state when authoritative Greeks are available.
- The learning compiler expands censored barrier episodes into at-risk interval rows and trains a
  deterministic boosted-stump hazard challenger.
- Cumulative time probability is constructed from survival, and barrier-distance monotonicity is
  enforced after inference.

Artifact: `conditional-hazard-shadow.json`

## V3.3 — Competing risks

The compiler pairs same-distance upside and downside barriers and records `TARGET_FIRST`,
`STOP_FIRST`, or `NEITHER` for both trade directions. Equal-observation touches are excluded as
interval-ambiguous. The forecast sidecar attaches the resulting proper three-way probability
partition as research evidence.

Artifact: `competing-risk-shadow.json`

## V3.4 — Barrier router

The router compares analytical, empirical-hazard, and conditional-hazard Brier error inside
regime/side/distance/horizon slices. Sparse slices do not route. Research weights have a 25%
analytical floor and remain unable to affect compatibility or pruning.

Artifact: `barrier-router-shadow.json`

## V3.5 — Joint price and IV

The sidecar captures nearest-strike call/put IV level, 60-second IV change, and skew from causal
Greeks. Matured outcomes retain IV and skew changes. After at least five evidence days and 100
complete rows, the compiler can emit shadow IV-change and skew-change regressors. Missing IV
features fail closed; zero is never substituted for unavailable volatility evidence.

Artifact: `joint-price-iv-shadow.json`

The option ScenarioSet continues to use its existing volatility assumptions. The shadow artifact
does not alter repricing until a separate qualification and activation path is implemented.

## V3.6/V3.7 — Temporal and foundation challengers

Temporal, TimesFM-3, and Chronos-2 workers run outside the latency-critical Rust sidecar. They may
publish bounded `<SYMBOL>.json` handoffs under `data/learning/path-challengers/`. A record is
accepted only when its feature cutoff exactly matches the forecast decision boundary, its
quantiles are ordered, its horizon exists, and its authority is
`SHADOW_ONLY_NO_FORECAST_AUTHORITY`.

These models cannot overwrite TastyCast output. Their evidence is retained beside the forecast for
chronological comparison.

## Uncertainty state

Uncertainty signals are orthogonal flags:

- distribution shift
- low model consensus
- out-of-distribution or stale context
- degraded feature coverage

They derive `NORMAL`, `DEGRADED`, or `ABSTAIN`. Hard pruning is allowed only in `NORMAL`; this does
not itself grant hard-pruning authority.

## Promotion requirements

Every promotion requires a frozen campaign manifest, prior-day-only artifacts, trading-day-block
confidence intervals, positive skill against all incumbent controls, no material worst-slice
regression, bounded false-prune and realized false-economic-prune rates, and qualified latency/RSS.
