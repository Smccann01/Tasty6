# TastyCast V4 campaign manifest and sequential promotion

**Status:** Implemented as V4.2 research machinery  
**Authority:** `NO_PROMOTION_AUTHORITY`  
**Live trading:** never

A V4 campaign freezes the question before evidence is generated. Changing any field after start
creates a new campaign identity (`CAMPAIGN_MANIFEST_SHA256`).

The example file is `config/campaign-manifest-v4.example.json`. It is `EXAMPLE_NOT_STARTED` and
cannot write `campaign-state-v4.json`. Do not replace `config/strike-campaign-v3.1.json`.

## Manifest

Required fields include challenger identity, feature/training cutoffs, the frozen A0–A5 control
set, primary metric `BRIER_SKILL_VS_BEST_INCUMBENT`, minimum effect size, α, secondary and safety
ceilings, eligible populations, segments, review checkpoints, minimum days/samples, latency/RSS
ceilings, residual-correlation cap, and identity policies.

## Lifecycle

```text
EXPERIMENTAL → SHADOW → EVIDENCE_ACCUMULATING → REVIEWABLE
  → CALIBRATED_CHALLENGER → ROUTER_ELIGIBLE → SOFT_AUTHORITY → HARD_AUTHORITY
```

The learning compiler may *earn* states through `ROUTER_ELIGIBLE`. The assigned state it writes is
capped at `REVIEWABLE`. `SOFT_AUTHORITY` and `HARD_AUTHORITY` require a later immutable activation
that this program does not produce. `HARD_AUTHORITY` is forecasting/pruning only.

State file: `data/learning/campaign-state-v4.json`. The compiler refuses to run a V4 evaluation
if `forecast-compatibility-activation.json` exists, and it never writes that file.

## Anytime-valid primary test

Day-level paired Brier deltas (`challenger − best other incumbent`) feed:

1. A betting e-process against H0: the challenger is not better.
2. A stitched Hoeffding confidence sequence on the mean delta.

The V3.1 day-40 bootstrap remains diagnostic. Interim looks are valid under the e-process.

## Conjunctive gates

Promotion evidence fails if any of these fail: lineage, sample size, primary skill, calibration,
touch timing, catastrophic high-use slice regression, residual-correlation “no diversity,”
false-prune / economic safety, or complexity. Missing safety or complexity measurements are
`NOT_EVALUATED` and block `ROUTER_ELIGIBLE` and above.
