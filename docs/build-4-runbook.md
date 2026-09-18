# Build 4 — Immutable Prediction Stream Runbook

## Boundary

Build 4 consumes paired deterministic replay journals and writes prediction evidence. It has no
broker connection, option-selection authority, gate authority, or order capability.

```text
canonical.t6j + snapshots.t6j
        ↓
tasty6-predict stream
        ↓
DECISION_FRAME_DECLARED
PREDICTION_DISPOSITION
PREDICTION (only when disposition is PREDICTED)
        ↓
observations.t6j + evidence.sqlite + completeness report
```

Every configured symbol × decision frame × horizon × baseline model receives exactly one terminal
disposition. The stream records prior, momentum, mean-reversion, fixed logistic-direction, and fixed
return-regression baselines. These are causal engineering baselines, not trained or validated
trading models.

## Produce a stream

```bash
target/release/tasty6-predict stream <replay-dir> \
  --output-dir <prediction-output-dir> \
  --symbol SPY \
  --lookback-seconds 30 \
  --active-model logistic \
  --active-horizon-seconds 300
```

The command refuses to overwrite an existing output directory. Outputs are:

- `observations.t6j`: immutable frame, disposition, and prediction events;
- `observations.manifest.json`: segment integrity metadata;
- `evidence.sqlite`: rebuildable decision/disposition projection;
- `prediction-stream-report.json`: source hashes, executable identity, configuration, and
  completeness counts.

`PREDICTION` events include the immutable source snapshot, feature-frame identity, probability,
expected return, terminal return quantiles, a P10/P25/P50/P75/P90 chart curve, confidence,
uncertainty, model version, and explicit `UNCALIBRATED_BUILD4_BASELINE_V1` status. Prediction events
do not contain future outcomes.

## Publish to the read-only UI

```bash
target/release/tasty6-replay project-ui <replay-dir> \
  --symbol SPY \
  --movers-journal <movers.t6j> \
  --predictions-journal <observations.t6j> \
  --prediction-model-version FIXED_LOGISTIC_DIRECTION_V1 \
  --prediction-horizon-seconds 300 \
  --output ui/public/replay-view.json
```

The projection selects one model/horizon vintage for the operating chart while every baseline
remains preserved in the observation journal. The UI labels this layer as an unvalidated replay
forecast. Options, spreads, positions, gate decisions, and live execution remain unavailable unless
their own authoritative inputs are attached.

## Current evidence

The regular-session production capture `live-sim-20260916T134231Z-SPY` produced:

- 165 expected and 165 actual observations;
- 93 `PREDICTED` and 72 `ABSTAINED` dispositions;
- zero `INELIGIBLE`, zero `EXPIRED_BEFORE_PREDICTION`, and zero missing observations;
- 165 immutable decision frames and 165 immutable disposition rows in SQLite;
- 423 verified observation-journal events.

Two independent runs produced the identical observation SHA-256:

```text
186f4bb9a1e5d61ce964095d6991bd9ae84ad1158d12e31f62e7b3686b26338c
```

The selected five-minute fixed-logistic vintage publishes 51.73% probability up and 3.46%
confidence. The narrow confidence is shown rather than promoted away.

## Remaining acceptance gate

This vertical slice is implemented and deterministic but Build 4 is not accepted. Acceptance still
requires accepted Build 3 prerequisites, mover-conditioned feature lineage, trained chronological
logistic/return-regression baselines with recorded training cutoffs, multi-symbol runtime scheduling,
incident recovery qualification, and a retained complete-session run. Build 5 owns delayed labels,
calibration, and forecast validation.
