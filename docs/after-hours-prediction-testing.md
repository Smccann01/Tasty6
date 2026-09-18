# After-Hours Prediction Testing

This workflow measures simple causal baselines against immutable production after-hours replay. It is a research diagnostic, not Build 4 acceptance and not evidence of a tradable edge.

## Safety and data authority

- Acquisition is read-only and uses the existing production recorder.
- The evaluator has no network client, credential access, option candidate generator, or broker-write capability.
- It refuses to run unless the point-in-time broker schedule resolves to a non-open regular-market
  phase and tastytrade marked the symbol overnight-eligible. A startup `Pre-market` label is not
  carried past the recorded `open-at`; premarket, postmarket, and closed phases all use quote-only
  pricing so a cached regular-session trade cannot leak into an extended-hours forecast.
- In the overnight context, the price source is the live bid/ask midpoint. A cached regular-session last trade cannot override that quote.
- Labels use only the first sufficiently fresh observed price at or after the configured future horizon.

## Models

The first diagnostic set is deliberately simple and fixed:

| Version | Forecast |
|---|---|
| `FIXED_PRIOR_V1` | `P(up) = 0.5`, expected return `0` |
| `FIXED_MOMENTUM_60S_V1` | logistic transform of the trailing 60-second return |
| `FIXED_MEAN_REVERSION_60S_V1` | inverse of the momentum probability and return |

These models are not trained. Their fixed mapping makes them useful causal reference points for later logistic, regression, and learned models.

## Decision and label contract

The default stream is every SPY × 5-second wall-clock frame × `{60, 300}` second horizon. Prediction state and outcome state are separate fields:

```text
prediction_disposition = PREDICTED | ABSTAINED | INELIGIBLE | EXPIRED_BEFORE_PREDICTION
outcome_disposition    = PENDING | LABELED | INVALID
```

Momentum and mean-reversion abstain until a fresh 60-second causal lookback exists. Predictions near the end of a capture remain `PENDING` when their horizon has not elapsed. Nothing is silently omitted.

## Run

First capture and replay a bounded production after-hours sample:

```bash
./scripts/run-extended-hours-smoke.sh 900 SPY
```

Then evaluate the resulting replay directory:

```bash
target/release/tasty6-predict evaluate-after-hours \
  data/extended-hours/<session>/replay \
  --output-dir data/extended-hours/<session>/prediction-baselines \
  --symbol SPY
```

The output directory contains:

```text
predictions.jsonl
prediction-report.json
checksums.sha256
```

`prediction-report.json` stores source-journal hashes, exact executable fingerprint, configuration hash, sample span, separate disposition counts, Brier score, log loss, direction accuracy, return MAE, and explicit limitations.

## Interpretation

A single 15-minute overnight capture has strongly overlapping outcomes and a tiny effective sample size. Its results can prove causality, completeness, deterministic replay, and metric plumbing. It cannot establish calibration, regime robustness, after-cost expectancy, or live eligibility. Those claims remain gated behind the complete Build 4–5 ledger and chronological multi-session validation.
