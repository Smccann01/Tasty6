# TastyCast V4 skill matrix and residual correlation

**Status:** Implemented as research-only V4.1 infrastructure  
**Authority:** `RESEARCH_ONLY_NO_PROMOTION_AUTHORITY`  
**Learning schema:** 10

The skill matrix is chronological memory for every model that emits a `ModelForecast`. It does not
replace `barrier_skill`, the V3.1 `strike-model-evidence.json` report, or the V3.4 router.

## Storage

- SQLite tables `skill_matrix_v4`, `residual_correlation_v4`, and `model_forecast_examples`
  in `data/learning/learning.sqlite`
- Published artifacts `data/learning/skill-matrix-v4.json` and `data/learning/residual-correlation-v4.json`
- Sidecar journal `tastycast/model-forecasts.t6j` is imported when present; older sessions still
  compile.

A0–A3 first-passage probabilities come from matured `barrier_examples`. A4 scores
`P(target first)` on 1.0σ UPSIDE competing-risk labels (ambiguous equal-time touches are
dropped). A5 scores the sign of ATM IV change (`P(IV up)` as a hard/neutral direction call)
against `realized_iv_change_points`. Additional AVAILABLE `ModelForecast` families with a
barrier surface join the same touch labels. Missing models are omitted, not invented.

## Hierarchy

Fine cells fall back when `INSUFFICIENT` (0–4 unique days):

```text
model × horizon × regime × side × distance × session_phase
  → model × horizon × regime × side × distance
  → model × horizon × side × distance
  → model × horizon
  → model
```

`WARMING` is 5–9 unique days. `REVIEWABLE` is 10 or more. Fallback never grants promotion.

Each cell stores sample count, unique days, Brier, log loss, calibration error
`|mean(p) − mean(y)|`, touch-time MAE when both times exist, Brier skill versus the **best frozen
incumbent in that cell**, and a trading-day-block 95% interval on the Brier delta.

## Residual correlation

Pairwise Pearson correlation of residuals `(p − y)` on overlapping
`(forecast_id, horizon, side, distance)` events. High skill with highly correlated residuals is
grounds for near-zero future router weight, not automatic inclusion.

## Sidecar

The forecast sidecar may load a prior-day matrix as research identity in `status.json`. Loading it
cannot change analytical surface authority, A3 router weights, compatibility, SIM, or LIVE.
