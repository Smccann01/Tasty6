# TastyCast V4 Master Program

**Document type:** Governing research and architecture program  
**Status:** Frozen  
**Authority scope:** Research / Shadow only. `HARD_AUTHORITY` grants forecasting and pruning rights only — never live trading authority.

TastyCast is a **multi-model probabilistic forecasting system**, not a stock prediction model. It continuously measures, combines, calibrates, and challenges independent views of future market paths — with explicit uncertainty, model disagreement, and calibrated abstention.

Tasty6 remains a separate economic-expression and risk layer that consumes only served, accepted forecasts.

---

## 1. Non-negotiable rules

1. Every model emits a lineage-complete `ModelForecast`.
2. Raw model output is immutable. Served output is a separate artifact.
3. Training and feature cutoffs are explicit and enforced.
4. Router and meta-models are strictly walk-forward.
5. Every significant model or upgrade begins with a frozen campaign manifest.
6. Promotion uses anytime-valid / sequential inference.
7. Ablation and residual-correlation evidence are required.
8. The router must beat the **best individual component**, not merely the analytical control.
9. Abstention is a first-class, measurable product.
10. Models must also earn their compute, latency, and operational complexity.
11. Catastrophic regression on any high-use slice blocks promotion.
12. `HARD_AUTHORITY` never implies live trading authority.

---

## 2. Phase 0 — Frozen V3 controls

Silent replacement of any control is forbidden.

| ID | Control | Version | Authority |
|----|---------|---------|-----------|
| A0 | Analytical first-passage | `TASTYCAST_BARRIER_ANALYTICAL_V1` | `ANALYTICAL_BASELINE_UNCALIBRATED` |
| A1 | Empirical discrete hazard | `TASTYCAST_EMPIRICAL_DISCRETE_HAZARD_V1` | `SHADOW_ONLY_UNCALIBRATED` |
| A2 | Conditional stump hazard | `TASTYCAST_FEATURE_CONDITIONED_STUMP_HAZARD_V1` | `SHADOW_ONLY_NO_PRUNING_AUTHORITY` |
| A3 | Current shadow router | `TASTYCAST_HIERARCHICAL_BARRIER_ROUTER_V1` | `SHADOW_ONLY_NO_PRUNING_AUTHORITY` |
| A4 | Current competing-risk model | `TASTYCAST_COMPETING_RISK_EMPIRICAL_V1` | `SHADOW_ONLY_NO_EXECUTION_AUTHORITY` |
| A5 | Current joint price/IV challenger | `TASTYCAST_JOINT_PRICE_IV_STUMP_V1` | `SHADOW_ONLY_NO_SCENARIO_AUTHORITY` |

The V3.1 campaign `TASTYCAST_V3_1_CAMPAIGN_001` remains frozen. V4 campaigns are siblings.

---

## 3. Forecast artifacts

`ModelForecast` is the raw, immutable, lineage-complete model output. `ServedForecast` is produced only by routing and calibration and never mutates any `ModelForecast`.

Primary options-native outputs:

- \( P(\text{touch strike by } T) \)
- \( P(\text{cross and remain beyond strike}) \)
- Time-to-first-touch distribution
- \( P(\text{target first} / \text{stop first} / \text{neither}) \)
- Supporting joint evidence on price path, IV, and skew
- Aleatoric + epistemic uncertainty and OOD state
- Explicit decision to speak (`NORMAL` / `DEGRADED` / `ABSTAIN`)

---

## 4. Data flow

```text
Independent models
        ↓
ModelForecast[]          (raw, immutable, lineage-complete)
        ↓
Skill Matrix
+ Residual-Correlation Matrix
        ↓
Walk-forward Router
        ↓
SuperensembleForecast
        ↓
Calibration Layer
        ↓
ServedForecast
        ↓
Acceptance / Abstention Gate
        ↓
Tasty6 Expression Engine
```

Until V4.7/V4.8, the operator-served object remains `TastyCastForecast`. V4 artifacts are dual-written research evidence.

---

## 5. Skill matrix and error diversity

Hierarchical cells fall back when evidence is insufficient:

```text
model × horizon × regime × side × distance × session_phase
  → model × horizon × regime × side × distance
  → model × horizon × side × distance
  → model × horizon
  → model
```

A separate residual-correlation matrix tracks pairwise error correlation. High skill with highly correlated residuals may justify exclusion or near-zero weight.

---

## 6. Router, uncertainty, and promotion

- Router training is strictly chronological and regularized (analytical floor, per-model cap, minimum evidence, smoothing).
- Aleatoric and epistemic uncertainty are published separately. Abstention is measured as a product.
- Every campaign begins with a frozen manifest. Promotion is conjunctive and anytime-valid.
- Lifecycle ends at `HARD_AUTHORITY` (forecasting / pruning only).

---

## 7. Build sequence

```text
V4.0   Common ModelForecast + ServedForecast contracts + freeze V3 controls
V4.1   Skill Matrix + residual-correlation matrix
V4.2   Campaign manifest schema + anytime-valid promotion framework
V4.3   Historical Analog model
V4.4   State-space + regime specialists under contract
V4.5   External GBDT hazard trainer
V4.6   Perturbed ensembles + epistemic uncertainty
V4.7   Walk-forward router
V4.8   Superensemble calibration
V4.9   Competing-risk superensemble
V4.10  Joint price–IV–skew (gated on first-passage quality)
V4.11  Temporal / TimesFM / Chronos campaigns (isolated workers)
V4.12  Ablation automation + authority lifecycle automation
```

---

## 8. Non-goals

- Live trading or order authority
- Same-session weight updates
- Unbounded model proliferation
- Claiming a single universal best model
- Overwriting raw model outputs
- Treating `HARD_AUTHORITY` as execution permission
- Replacing the analytical control

---

## 9. Success criterion

When TastyCast assigns a 70% probability that a strike will be reached within a stated horizon, approximately 70% of comparable causal situations realize that event — and the system reliably detects when the current situation is not comparable enough to make the claim.

This must hold under chronological evaluation, hierarchical evidence, anytime-valid statistics, and catastrophic-slice protection.
