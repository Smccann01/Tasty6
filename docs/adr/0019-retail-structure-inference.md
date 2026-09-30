# ADR-0019: Retail structure inference

- **Status:** ACCEPTED
- **Decision:** GEX, VEX, and CHEX are point-in-time estimates with an explicit dealer-sign hypothesis and confidence. Retail data never silently implies known dealer inventory.
- **Reason:** Open interest does not identify the owner or direction of a position, and retail OI can be delayed.
- **Consequence:** Unknown sign produces unsigned exposure only. Retail evidence carries the OI as-of date and `RETAIL_SIGN_INFERENCE_LIMITED`. `LONG_G_PIN` is not an emitted regime. Gamma-regime changes require repeated observations; jump and volatility-of-volatility stress may latch immediately.

Wave OI terrain remains non-directional and is not relabeled as dealer exposure.
