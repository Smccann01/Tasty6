# Position Manager

## Responsibility

The position manager evaluates every open position before replaceable prediction or scenario work.
It consumes an authoritative, conservative liquidation mark and the immutable exit policy assigned
when the position opened. It does not change a policy after seeing the trade's outcome.

Every new `PositionUpdate` includes the exact policy evaluated for that mark. During replay
management, updates are coalesced into five-second buckets and bounded to the most recent 120
observations per position. This preserves up to ten minutes of causal maturity evidence without
persisting every quote or allowing session-sized HOLD history to grow without limit.

## Exit checks

Checks have deterministic precedence:

1. portfolio risk exit;
2. stop loss, measured either as total after-cost return or (for fast SIM) adverse excursion from
   the conservative liquidation value captured immediately after entry;
3. signal or underlying-level invalidation;
4. profit target;
5. expiration-risk deadline;
6. time exit;
7. hold.

The policy contains independently optional profit and stop thresholds, an optional underlying
invalidation rule, time and expiration deadlines, maximum mark age, and a required version. Entry
and close values are signed cash flows, so debit and credit structures use the same accounting.
Exit fees are included before the thresholds are evaluated.

The current fast directional policy keeps actual accounting fully after-cost while using the
post-fill liquidation baseline for its ordinary −20% stop. This prevents opening bid/ask friction
from manufacturing a stop. Two consecutive fresh marks confirm the ordinary stop with no grace
delay, so genuine adverse movement can exit quickly. A separate −40% total after-cost stop is
absolute and does not use the baseline.

## Data-health behavior

A stale, disconnected, unavailable, or over-age mark produces `MANAGEMENT_BLOCKED` and an urgent
data-health reason. Tasty 6 does not fabricate an exit fill from an old price. New entries should
remain blocked while any managed position lacks a healthy mark.

## SIM and LIVE behavior

- A SIM `EXIT_REQUIRED` decision closes the simulated position at the supplied conservative mark.
- A LIVE `EXIT_REQUIRED` decision changes the local state to `EXIT_PENDING` and produces
  `PROPOSE_LIVE_EXIT_REQUIRES_ARM`.
- It does not submit an order. The isolated live gateway must reconcile the broker position,
  recheck account/market risk, bind the exact closing order to an ARM lease, and require the exact
  case-sensitive `Trade-` confirmation.

## Artifacts

- Library: `positions/` (`tasty6-positions`)
- Executable: `tasty6-positions evaluate <input> --output <report>`
- Executable fixture: `positions/tests/fixtures/profit-target.json`
- UI: Open Positions renders manager action, exit trigger, policy version, and return on risk.
  Selecting a row overlays its legs, after-cost risk path, target, and stop on the predictive chart.
  The maturity strip can render target-first, stop-first, and directional-edge evidence, but only when a separate
  authoritative ScenarioSet re-evaluation producer publishes those optional fields.

## Build 8 closure and remaining acceptance dependency

Build 7 fill events now create positions automatically; partial-fill aggregation, immutable
open/mark/decision/close evidence, journal reconstruction, independent research accounting, and the
500-position priority soak are implemented. The real full-stream checkpoint managed 2,517 filled
positions and persisted 1,217 policy exits. Build 8 remains empirically unaccepted only until the
retained complete-session upstream chain is accepted and its accounting evidence is independently
replayed. Live broker reconciliation belongs to the isolated Build 14 gateway.
