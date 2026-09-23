# ADR-0017: TastyCast V4 is a multi-model forecasting program, not a served-path rewrite

- **Status:** ACCEPTED
- **Decision:** TastyCast V4 is adopted as a frozen research/shadow superensemble program. Every model, including the analytical first-passage control, emits an immutable `ModelForecast`. Served output is a separate `ServedForecast` and cannot mutate raw model output. The V3 controls A0–A5 are frozen; silent replacement is forbidden.
- **Operator path:** `TastyCastForecast` remains the served operator artifact through V4.7. Session engine, compatibility, SIM selection, and the operator TastyCast panel continue to consume that contract. V4 journals are additive research evidence.
- **Authority:** `HARD_AUTHORITY` means forecasting or pruning rights only. It is never live-order, broker-write, or automation permission. The V3.1 campaign and compatibility activation files stay independent.
- **Promotion:** Router and meta-models are walk-forward. A model enters the ensemble only after demonstrated incremental skill, calibration, diversity of errors, and cost/latency evidence. Promotion uses anytime-valid inference and conjunctive safety gates.
- **Reason:** Weather-center skill comes from diverse assumptions, calibrated combination, and knowing when not to speak. Collapsing every challenger into one served struct made those properties unmeasurable.
- **Consequence:** V4.0 dual-writes lineage-complete model forecasts beside `TASTYCAST_FORECAST`. Later skill-matrix, campaign, and router work consume those artifacts. No V4 type may feed SIM selection, compatibility pruning, or the live gateway until a separate frozen campaign produces an activation that the existing safety machinery already understands.
