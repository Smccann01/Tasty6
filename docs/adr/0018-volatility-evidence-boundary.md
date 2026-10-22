# ADR-0018: Volatility intelligence evidence boundary

- **Status:** ACCEPTED
- **Decision:** Volatility surface, realized-variance, VRP, and volatility-of-volatility calculations live in the broker-agnostic `tasty6-volatility` crate. Market adapters convert recorded observations into inputs; the crate cannot fetch data or submit orders.
- **Reason:** Surface evidence must replay identically and must not inherit broker or wall-clock authority.
- **Consequence:** Every output names source snapshot, observation time, data tier, model/policy version, authority, and explicit failure reasons. A failed or inadmissible fit emits no authoritative curve.

Raw SVI uses log-forward moneyness `ln(K/F)` and total variance `IV²T`. Black-76 operates on an explicitly supplied forward and discount factor. Annualized decimal variance is the canonical VRP unit. Money and P&L remain fixed-point micros under ADR-0009.

The existing option-model “surface” remains a contract projection and must not be presented as a fitted volatility surface.
