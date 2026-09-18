# ADR-0009: Deterministic numeric policy

- **Status:** ACCEPTED
- **Decision:** Money, prices, quantities, fees, and accounting use checked fixed-point representations with explicit scale. Floating point is permitted for model outputs and analytics only with recorded tolerance and deterministic settings.
- **Reason:** Economic state must not drift because of binary floating-point accumulation.
- **Consequence:** Build 7 and Build 8 introduce the concrete fixed-point types before economic state exists.

