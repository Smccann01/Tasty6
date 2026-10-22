# ADR-0021: Strategy-local variance permission

- **Status:** ACCEPTED
- **Decision:** `VariancePermission` controls long- and short-variance strategy families only. It is not a global trade gate and grants no execution authority.
- **Reason:** Negative VRP or volatility stress can reject short convexity while leaving a directional debit spread or long-convexity thesis valid.
- **Consequence:** The forecast remains owned by TastyCast. The volatility engine prices the expression environment. The variance selector emits defined-risk strategy proposals in shadow/SIM authority. Broker submission remains governed exclusively by the existing platform gate and live process boundary.
