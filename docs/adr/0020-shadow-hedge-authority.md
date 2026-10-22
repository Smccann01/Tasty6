# ADR-0020: Shadow hedge authority

- **Status:** ACCEPTED
- **Decision:** The portfolio engine may calculate versioned futures `HedgeIntent` evidence, but the intent has permanent `SHADOW_ONLY_NO_ORDER_CAPABILITY` authority and cannot be converted to a broker order.
- **Reason:** Hedge mathematics must be validated independently of broker latency, fills, futures basis, contract roll, and reconciliation.
- **Consequence:** Shadow intents record projected delta including charm, gamma/variance band, futures delta conversion, bounded quantity, reasons, and policy version. Actual routing requires the separately isolated live-gateway process, reconciliation, risk approval, live ARM, and exact-ticket confirmation from ADR-0011 and ADR-0014.
