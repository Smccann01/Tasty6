import { useEffect, useMemo, useState } from 'react'
import type { ControlPlaneForecastTradeView, ControlPlaneSensorView, ControlPlaneSimExecutionView, ControlPlaneView, DecisionTraceFactView, DecisionTraceStage, DecisionTraceView, PositionView } from '../domain/view'

const percent = (value: number) => `${(value * 100).toFixed(0)}%`
const money = (value: number) => `$${value.toLocaleString(undefined, { maximumFractionDigits: 0 })}`

interface LearnerReportView {
  learner: string
  eligibleEpisodes: number
  missingEvidenceEpisodes: number
  coverage: number
  segments: Array<{ status: string }>
}

interface LearnerRecommendationView {
  recommendationId: string
  learner: string
  segment: string
  action: string
  activationEligible: boolean
  evidenceSamples: number
  evidenceDays: number
  qualification: {
    disposition: string
    outOfSampleSamples: number
    outOfSampleDays: number
    meanImprovementMicros: number | null
    reasonCodes: string[]
  }
}

interface LearnerEvidenceView {
  authority: string
  artifactSha256: string
  artifact: {
    trainedThrough: string
    generatedAt: string
    episodeCount: number
    authority: string
    learners: LearnerReportView[]
    recommendations: LearnerRecommendationView[]
  }
  activation: null | {
    activationId: string
    effectiveTradingDate: string
    authority: string
    reviewer: string
    rules: Array<{ learner: string; segment: string; action: string }>
  }
}

interface VolatilityEvidenceView {
  authority: string
  surface: {
    underlying_symbol: string
    observed_at: string
    authority: string
    expiries: Array<{
      expiry: string
      weighted_rmse_total_variance: number | null
      fitted_point_count: number
      authority: string
      residuals?: Array<{
        contract_id: string
        strike: number
        residual_total_variance: number
      }>
    }>
  }
  volatilityState: {
    implied_annualized_variance: number
    expected_realized_annualized_variance: number
    raw_vrp: number
    vrp_star: number
    volatility_of_volatility: number
    jump_score: number
    hedge_penalty: number
    reason_codes: string[]
  }
  variancePermission: {
    allow_short_variance: boolean
    allow_long_variance: boolean
    regime: string
    stress: boolean
    reason_codes: string[]
  }
  strategyExpression: null | {
    expression: string
    forecast_bias: string
    reason_codes: string[]
  }
  shadowHedge: null | {
    futures_symbol: string
    side: string
    quantity: number
    projected_portfolio_delta: number
    hedge_band: number
    authority: string
  }
  managementDecision?: null | {
    position_id: string
    action: string
    reason_codes: string[]
    authority: string
  }
  attribution: null | {
    total_pnl_micros: number
    gamma_variance_gap_micros: number
    vega_surface_micros: number
    vanna_charm_micros: number
    hedge_pnl_micros: number
    unexplained_micros: number
    status: string
  }
  projectionStatus: {
    ageSeconds: number
    stale: boolean
    authority: string
  }
  pipelineStatus?: VolatilityPipelineStatus
}

interface VolatilityPipelineStatus {
  schemaVersion: number
  status: 'WARMING' | 'PUBLISHED'
  detail: string
  session: string
  checkedAt: string
  attempts: number
  published: number
  authority: string
  brokerWriteCapability: 'NONE'
}

interface VolatilityPipelineResponse {
  schemaVersion: number
  authority: string
  pipelineStatus: VolatilityPipelineStatus
}

export function Cockpit({
  control,
  positions,
  symbol,
  onClose,
}: {
  control?: ControlPlaneView
  positions: PositionView[]
  symbol?: string
  onClose: () => void
}) {
  if (!control) {
    return (
      <section className="cockpit panel unavailable" aria-label="Session cockpit">
        <header className="cockpit-heading">
          <div>
            <p className="eyebrow">Session cockpit</p>
            <h2>Instruments unavailable</h2>
          </div>
          <button type="button" onClick={onClose}>Close cockpit</button>
        </header>
        <div className="unavailable-state">
          <strong>Control-plane evidence unavailable</strong>
          <span>The active producer predates the consolidated policy contract.</span>
        </div>
        <VolatilityConsole symbol={symbol} />
      </section>
    )
  }

  return (
    <section className="cockpit panel" aria-label="Session cockpit">
      <header className="cockpit-heading">
        <div>
          <p className="eyebrow">Audited operating control plane</p>
          <h2>Cockpit</h2>
          <p>{control.policy.bundleVersion} · {control.policy.bundleHash.slice(0, 12)} · {control.runId}</p>
        </div>
        <SensorStrip sensor={control.sensor} />
        <ModeAnnunciator control={control} />
        <div className={`operator-state state-${control.engine.state.toLowerCase()}`}>
          <i />
          <span>
            <strong>{control.engine.state}</strong>
            <small>
              {control.engine.sourceLagMs.toLocaleString()} ms source lag · {control.engine.performanceMode}
              {control.engine.recovery ? ' · recovering' : ''}
            </small>
          </span>
        </div>
        <button type="button" onClick={onClose}>Back to market</button>
      </header>
      <div className="cockpit-panes">
        <CockpitInstruments control={control} positions={positions} symbol={symbol ?? control.sensor?.symbol} />
        <CockpitControls
          key={control.runId + ':' + (control.policy.overlay?.present ? control.policy.overlay.commandId ?? 'on' : 'off')}
          control={control}
          positions={positions}
        />
      </div>
    </section>
  )
}

export function CockpitDockHint({
  control,
  onOpen,
}: {
  control?: ControlPlaneView
  onOpen: () => void
}) {
  if (!control) {
    return (
      <section className="operator-console panel unavailable" aria-label="Operations">
        <div className="unavailable-state">
          <strong>Control-plane evidence unavailable</strong>
          <span>Open the cockpit after a live producer attaches the operating contract.</span>
        </div>
      </section>
    )
  }
  return (
    <section className="operator-console panel cockpit-dock-hint" aria-label="Operations">
      <header className="operator-heading">
        <div>
          <p className="eyebrow">Session operator</p>
          <h2>Cockpit</h2>
          <p>{control.engine.state} · {control.funnel.selected} selected / {control.funnel.filled} filled / {control.funnel.open} open</p>
        </div>
        <button type="button" onClick={onOpen}>Open cockpit</button>
      </header>
      <p>Instruments, policy versions, the decision funnel, and audited SIM commands live in the full-height cockpit. This dock tab does not keep a second command bar.</p>
    </section>
  )
}

function SensorStrip({ sensor }: { sensor?: ControlPlaneSensorView }) {
  if (!sensor) {
    return (
      <div className="sensor-strip missing" aria-label="Market sensor">
        <span className="sensor-chip missing">SENSOR MISSING</span>
      </div>
    )
  }
  const pick = sensor.noTrade ? 'NO TRADE' : (sensor.primaryTemplateId ?? 'HOLD')
  const tags = [
    ['IV', sensor.evidence.ivRank],
    ['LIQ', sensor.evidence.liquidity],
    ['DAILY', sensor.evidence.dailyTrend],
    ['INDEX', sensor.evidence.indexContext],
    ['VIX', sensor.evidence.vix],
    ['MACRO', sensor.evidence.macro],
  ] as const
  return (
    <div className="sensor-strip" aria-label="Market sensor">
      <span className="sensor-chip">{sensor.symbol} {sensor.direction} · {sensor.volLevel} · {sensor.volTrend} · {sensor.event}</span>
      {tags.map(([label, tag]) => (
        <span key={label} className={`sensor-chip tag-${tag.toLowerCase()}`}>{label} {tag}</span>
      ))}
      <span className={`sensor-chip ${sensor.noTrade ? 'no-trade' : 'pick'}`}>{pick}</span>
    </div>
  )
}

function ModeAnnunciator({ control }: { control: ControlPlaneView }) {
  const flight = control.flightControl
  if (!flight) return <div className="control-annunciator unavailable">FLIGHT CONTROL UNAVAILABLE</div>
  return (
    <div className={`control-annunciator safety-${flight.safetyMode.toLowerCase()}`} aria-label="Fly-by-wire mode">
      <span>{flight.safetyMode}</span>
      <strong>{flight.missionMode.replaceAll('_', ' ')}</strong>
      <small>{flight.activeProfile.profileId.replaceAll('_', ' ')} · {flight.authority.replaceAll('_', ' ')}</small>
    </div>
  )
}

function FlightControlPanel({ control }: { control: ControlPlaneView }) {
  const flight = control.flightControl
  if (!flight) return null
  const setpoints = flight.activeProfile.setpoints
  const engaged = flight.interlocks.filter((item) => item.engaged)
  return (
    <section className="flight-control-panel">
      <header>
        <div>
          <h3>Fly-by-wire flight director</h3>
          <strong>{flight.safetyMode} / {flight.missionMode.replaceAll('_', ' ')}</strong>
        </div>
        <span className={`trace-status status-${flight.transitionPending ? 'waiting' : flight.applied ? 'passed' : 'ready'}`}>
          {flight.transitionPending ? `CONFIRMING ${flight.confirmationFrames}` : flight.applied ? 'APPLIED' : 'ADVISORY'}
        </span>
      </header>
      <div className="flight-director-command">
        <b>{flight.nextCondition.replaceAll('_', ' ')}</b>
        <span>Commanded: {flight.commandedSafetyMode} / {flight.commandedMissionMode.replaceAll('_', ' ')}</span>
      </div>
      <dl>
        <Row label="Profile / hash" value={`${flight.activeProfile.profileId} / ${flight.activeProfile.profileHash.slice(0, 10)}`} />
        <Row label="Intent / authority" value={`${flight.operatorIntent.replaceAll('_', ' ')} / ${flight.authority.replaceAll('_', ' ')}`} />
        <Row label="Strategy families" value={setpoints.allowedStrategyFamilies.length > 0 ? setpoints.allowedStrategyFamilies.map((item) => item.replaceAll('_', ' ')).join(', ') : 'MANAGE ONLY'} />
        <Row label="Size / entry" value={`${percent(setpoints.sizeMultiplier)} / ${setpoints.entryStyle.replaceAll('_', ' ')}`} />
        <Row label="EV / RoR / fill" value={`≥ $${setpoints.minimumExpectedPnl.toFixed(0)} / ${percent(setpoints.minimumReturnOnRisk)} / ${percent(setpoints.minimumFillProbability)}`} />
        <Row label="Order control" value={`${setpoints.orderTtlSeconds}s TTL · ${setpoints.maximumReprices} reprices`} />
        <Row label="Attention W/H/A" value={`${setpoints.attention.watchCapacity} / ${setpoints.attention.hotCapacity} / ${setpoints.attention.attackCapacity}`} />
        <Row label="Management / hedge" value={`${setpoints.managementPolicy.replaceAll('_', ' ')} / ${setpoints.hedgeMode}`} />
      </dl>
      <div className="operator-reasons" aria-label="Flight-control reasons">
        {flight.reasonCodes.map((reason) => <span key={reason}>{reason.replaceAll('_', ' ')}</span>)}
        {engaged.map((item) => <span className={item.hard ? 'hard-interlock' : undefined} key={item.code}>{item.code.replaceAll('_', ' ')}</span>)}
      </div>
      {flight.recentTransitions.length > 0 ? (
        <div className="control-transition-log">
          {flight.recentTransitions.slice(0, 4).map((transition) => (
            <span key={`${transition.transitionedAt}:${transition.toProfileId}`}>
              {new Date(transition.transitionedAt).toLocaleTimeString()} · {transition.fromMission.replaceAll('_', ' ')} → {transition.toMission.replaceAll('_', ' ')}{transition.emergency ? ' · EMERGENCY' : ''}
            </span>
          ))}
        </div>
      ) : null}
      <footer>{flight.policyVersion} · broker write capability {flight.brokerWriteCapability}</footer>
    </section>
  )
}

function CockpitInstruments({
  control,
  positions,
  symbol,
}: {
  control: ControlPlaneView
  positions: PositionView[]
  symbol?: string
}) {
  const policy = control.policy.simExecution
  const trade = control.policy.forecastTrade
  const reasons = Object.entries(control.funnel.rejectionReasons).sort((left, right) => right[1] - left[1])
  const fastBlockReasons = Object.entries(control.fastEntry?.blockReasons ?? {}).sort((left, right) => right[1] - left[1])
  const traces = control.fastEntry?.decisionTraces ?? []
  const [selectedTraceSymbol, setSelectedTraceSymbol] = useState(traces[0]?.symbol ?? '')
  const selectedTrace = traces.find((trace) => trace.symbol === selectedTraceSymbol) ?? traces[0]
  const openSim = positions.filter((position) => position.source === 'SIM' && position.status !== 'CLOSED')
  const overlay = control.policy.overlay
  return (
    <div className="cockpit-instruments">
      <FlightControlPanel control={control} />
      <section>
        <h3>Engine</h3>
        <dl>
          <Row label="Run" value={control.runId} />
          <Row label="Broker write" value={control.engine.brokerWriteCapability} />
          <Row label="New entries" value={control.engine.newEntriesPaused ? 'PAUSED' : 'ARMED'} />
          <Row label="Operator" value={control.operator.authority.replaceAll('_', ' ')} />
        </dl>
      </section>
      {control.sensor ? (
        <section>
          <h3>Sensor</h3>
          <dl>
            <Row label="Symbol" value={control.sensor.symbol} />
            <Row label="Direction" value={`${control.sensor.direction} ${control.sensor.directionScore.toFixed(0)}`} />
            <Row label="Vol" value={`${control.sensor.volLevel} / ${control.sensor.volTrend}`} />
            <Row label="Event" value={control.sensor.event} />
            <Row label="Pick" value={control.sensor.noTrade ? 'NO TRADE' : (control.sensor.primaryTemplateId ?? 'HOLD')} />
            <Row label="Metrics" value={control.sensor.metricsFresh ? 'FRESH' : 'STALE'} />
          </dl>
        </section>
      ) : null}
      <section>
        <h3>Policy versions</h3>
        <dl>
          <Row label="Acceptance" value={control.policy.forecastAcceptanceVersion} />
          <Row label="SIM execution" value={control.policy.simExecutionVersion} />
          <Row label="Forecast trade" value={control.policy.forecastTradeVersion ?? 'unpublished'} />
          <Row label="Position" value={control.policy.positionVersion} />
          <Row label="Fill" value={control.policy.fillVersion} />
          <Row label="Qualification" value={control.policy.qualificationVersion} />
        </dl>
      </section>
      <LearnerConsole />
      <VolatilityConsole symbol={symbol} />
      <section>
        <h3>SIM risk policy</h3>
        <dl>
          <Row label="EV / risk" value={`≥ ${percent(policy.minimumReturnOnRisk)}`} />
          {policy.minimumExpectedPnl !== undefined && (
            <Row label="Expected P&L" value={`≥ ${money(policy.minimumExpectedPnl)}`} />
          )}
          <Row label="Liquidity" value={`≥ ${policy.minimumLiquidityScore.toFixed(0)}`} />
          <Row label="Fill uncertainty" value={`≤ ${(policy.maximumFillUncertaintyBps / 100).toFixed(0)}%`} />
          <Row label="Candidate / book" value={`${money(policy.maximumCandidateLoss)} / ${money(policy.maximumTotalDefinedRisk)}`} />
          <Row label="Positions / daily" value={`${policy.maximumOpenPositions} / ${policy.maximumDailySelectedOrders}`} />
          <Row label="Daily loss / cooldown" value={`−${money(policy.maximumDailyLoss)} / ${Math.round(policy.symbolCooldownSeconds / 60)}m`} />
          {policy.minimumEntryStopHeadroomReturnOnRisk !== undefined && (
            <Row label="Entry / stop headroom" value={`≥ ${percent(policy.minimumEntryStopHeadroomReturnOnRisk)}`} />
          )}
          {policy.effectiveMinimumEntryLiquidationReturnOnRisk !== undefined && (
            <Row label="Effective entry floor" value={`> ${percent(policy.effectiveMinimumEntryLiquidationReturnOnRisk)}`} />
          )}
        </dl>
      </section>
      <section>
        <h3>Forecast-trade policy</h3>
        {trade ? (
          <dl>
            <Row label="Version" value={trade.version} />
            <Row label="Target / stop" value={`+${percent(trade.profitTargetReturnOnRisk)} / ${percent(trade.stopLossReturnOnRisk)}`} />
            <Row label="Hold window" value={`${trade.holdFloorSeconds}–${trade.holdCeilingSeconds}s`} />
            <Row
              label="Invalidation"
              value={`${trade.invalidationMarks} marks${trade.invalidationGraceSeconds !== undefined ? ` after ${trade.invalidationGraceSeconds}s grace` : ''}`}
            />
            <Row
              label="Rank EV / direction / RoR / liq"
              value={`${percent(trade.ranking.expectedValue)} / ${percent(trade.ranking.directionalEdge)} / ${percent(trade.ranking.returnOnRisk)} / ${percent(trade.ranking.liquidity)}`}
            />
          </dl>
        ) : <p>Forecast-trade knobs were not published by this producer.</p>}
      </section>
      <section>
        <h3>Teacher</h3>
        {control.teacher && control.teacher.activeLessons.length > 0 ? (
          <table>
            <thead><tr><th>Kind</th><th>Issuer</th><th>Detail</th></tr></thead>
            <tbody>
              {control.teacher.activeLessons.map((lesson) => (
                <tr key={lesson.lessonId}>
                  <td>{lesson.kind.replaceAll('_', ' ')}</td>
                  <td>{lesson.issuer}</td>
                  <td>{lesson.symbol || lesson.structure || lesson.note || (lesson.preferCredit ? 'prefer credit' : lesson.minTargetEdge != null ? `target edge ${percent(lesson.minTargetEdge)}` : lesson.seekWeight != null ? `seek ${percent(lesson.seekWeight)}` : lesson.reason)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        ) : <p>No active teacher lessons. I translate English into RECORD_LESSON; the engine does not parse chat.</p>}
      </section>
      <section>
        <h3>Overlay</h3>
        <p>
          {overlay?.present
            ? `Session overlay attached${overlay.reason ? ` · ${overlay.reason}` : ''}. Dies on restart. Open positions keep fill-time exits.`
            : 'No session overlay. Compiled defaults are in force for new SIM entries.'}
        </p>
      </section>
      <section>
        <h3>Decision funnel</h3>
        <dl>
          <Row label="Forecast accepted / rejected" value={`${control.funnel.forecastAccepted.toLocaleString()} / ${control.funnel.forecastRejected.toLocaleString()}`} />
          <Row label="Option evaluations" value={control.funnel.optionEvaluations.toLocaleString()} />
          <Row label="Selected / filled" value={`${control.funnel.selected} / ${control.funnel.filled}`} />
          <Row label="Open / closed" value={`${control.funnel.open} / ${control.funnel.closed}`} />
          <Row
            label="Run armed / idle"
            value={`${(control.funnel.rejectionReasons.RUN_ARMED ?? 0).toLocaleString()} / ${(control.funnel.rejectionReasons.RUN_NOT_ARMED ?? 0).toLocaleString()}`}
          />
        </dl>
      </section>
      {control.fastEntry ? (
        <section>
          <h3>Wave Attack · prebuilt magazine</h3>
          <dl>
            <Row label="Authority" value={control.fastEntry.activationState.replaceAll('_', ' ')} />
            <Row label="Watch / hot / attack" value={`${control.fastEntry.focus?.watch.length ?? 0} / ${control.fastEntry.focus?.hot.length ?? 0} / ${control.fastEntry.focus?.attack.length ?? 0}`} />
            <Row label="OI terrain" value={control.fastEntry.oiLandscapeSymbols.length > 0 ? `${control.fastEntry.oiLandscapeSymbols.length} symbols live` : 'awaiting option summaries'} />
            <Row label="Armed / staged / blocked" value={`${control.fastEntry.armed} / ${control.fastEntry.staged} / ${control.fastEntry.blocked}`} />
            <Row label="Warm builder" value={control.fastEntry.warmBuildInFlight ? 'REFRESHING' : control.fastEntry.warmBuildFailures > 0 ? `${control.fastEntry.warmBuildFailures} FAILURES` : 'READY'} />
            <Row label="Trace audit" value={control.fastEntry.auditMode === 'DISCARD_AFTER_DECISION' ? 'DISCARD AFTER DECISION' : control.fastEntry.traceAuditOverflows > 0 ? `${control.fastEntry.traceAuditOverflows} OVERFLOWS` : control.fastEntry.pendingTraceAudits > 0 ? `${control.fastEntry.pendingTraceAudits} QUEUED` : 'RAM JOURNAL'} />
            <Row label="Raw → qualified" value={control.fastEntry.medianRawCrossingToQualifiedMs == null ? 'awaiting evidence' : `${control.fastEntry.medianRawCrossingToQualifiedMs} ms median`} />
            <Row label="Ingest → decision" value={control.fastEntry.p95IngestToDecisionMs == null ? 'awaiting evidence' : `${control.fastEntry.p95IngestToDecisionMs} ms p95`} />
            <Row label="Hot evaluation" value={control.fastEntry.p99HotEvaluationMicros == null ? 'awaiting evidence' : `${control.fastEntry.p99HotEvaluationMicros.toLocaleString()} µs p99`} />
            <Row label="Decision → submit" value={control.fastEntry.p95DecisionToSubmitMs == null ? 'awaiting evidence' : `${control.fastEntry.p95DecisionToSubmitMs} ms p95`} />
          </dl>
          <p>
            {(control.fastEntry.focus?.attack ?? []).length > 0
              ? `Attack lane: ${control.fastEntry.focus?.attack.join(', ')}`
              : 'No symbol has earned the attack lane.'}
          </p>
          <div className="operator-reasons" aria-label="Wave magazine block reasons">
            {fastBlockReasons.length === 0
              ? <span>No magazine blocks published</span>
              : fastBlockReasons.slice(0, 8).map(([reason, count]) => (
                <span key={reason}><b>{count.toLocaleString()}</b>{reason.replaceAll('_', ' ')}</span>
              ))}
          </div>
        </section>
      ) : null}
      {control.fastEntry ? (
        <section className="decision-trace-panel">
          <h3>Why no trade? · authoritative decision trace</h3>
          {traces.length === 0 ? (
            <p>No per-symbol decision trace has been published yet.</p>
          ) : (
            <>
              <div className="decision-trace-table-wrap">
                <table className="decision-trace-table">
                  <thead>
                    <tr><th>Symbol</th><th>Attention</th><th>Wave</th><th>Magazine</th><th>Fire</th><th>Submit</th><th>Fill</th><th>Why / next</th></tr>
                  </thead>
                  <tbody>
                    {traces.map((trace) => (
                      <tr key={trace.symbol} className={trace.symbol === selectedTrace?.symbol ? 'selected' : undefined}>
                        <td><button type="button" onClick={() => setSelectedTraceSymbol(trace.symbol)}>{trace.symbol}</button></td>
                        <td><TraceStatus trace={trace} stage="ATTACK" /></td>
                        <td><TraceStatus trace={trace} stage="TRIGGERED" /></td>
                        <td><TraceStatus trace={trace} stage="ARMED" /></td>
                        <td><TraceStatus trace={trace} stage="FIRE_ELIGIBLE" /></td>
                        <td><TraceStatus trace={trace} stage="SUBMITTED" /></td>
                        <td><TraceStatus trace={trace} stage="FILLED" /></td>
                        <td className="trace-next">
                          <b>{trace.primaryBlocker?.code.replaceAll('_', ' ') ?? trace.disposition.replaceAll('_', ' ')}</b>
                          <small>{trace.nextCondition.replaceAll('_', ' ')}</small>
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
              {selectedTrace ? <DecisionTraceDetail trace={selectedTrace} /> : null}
            </>
          )}
        </section>
      ) : null}
      <section>
        <h3>Eligible now · research comparison</h3>
        <table>
          <thead><tr><th>Policy</th><th>Direction edge</th><th>EV/R</th><th>Eligible</th></tr></thead>
          <tbody>
            {control.counterfactuals.map((item) => (
              <tr key={item.policy}>
                <td>{item.policy}</td>
                <td>{percent(item.minimumDirectionalEdge)}</td>
                <td>{percent(item.minimumReturnOnRisk)}</td>
                <td>{item.eligibleNow}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </section>
      <section>
        <h3>Top rejection reasons</h3>
        <div className="operator-reasons">
          {reasons.length === 0
            ? <span>No rejections published</span>
            : reasons.slice(0, 12).map(([reason, count]) => (
              <span key={reason}><b>{count.toLocaleString()}</b>{reason.replaceAll('_', ' ')}</span>
            ))}
        </div>
      </section>
      <section>
        <h3>Pending SIM orders</h3>
        {control.pendingOrders.length === 0 ? <p>None.</p> : (
          <table>
            <thead><tr><th>Order</th><th>Symbol</th><th>State</th></tr></thead>
            <tbody>
              {control.pendingOrders.map((order) => (
                <tr key={order.orderId}>
                  <td>{order.orderId.slice(0, 16)}</td>
                  <td>{order.symbol}</td>
                  <td>{order.state.replaceAll('_', ' ')}</td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </section>
      <section>
        <h3>Open SIM book</h3>
        {openSim.length === 0 ? <p>No open simulated positions.</p> : (
          <table>
            <thead><tr><th>Symbol</th><th>Structure</th><th>Status</th></tr></thead>
            <tbody>
              {openSim.map((position) => (
                <tr key={position.positionId}>
                  <td>{position.symbol}</td>
                  <td>{position.structure.replaceAll('_', ' ')}</td>
                  <td>{position.status.replaceAll('_', ' ')}</td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </section>
      {control.compatibilityCounterfactualPopulation && (
        <section>
          <h3>Compatibility counterfactuals</h3>
          <dl>
            <Row label="Authority" value={control.compatibilityCounterfactualPopulation.authority.replaceAll('_', ' ')} />
            <Row
              label="Submitted / filled / done"
              value={`${control.compatibilityCounterfactualPopulation.submitted} / ${control.compatibilityCounterfactualPopulation.filled} / ${control.compatibilityCounterfactualPopulation.completed}`}
            />
            <Row
              label="Open / pending"
              value={`${control.compatibilityCounterfactualPopulation.open} / ${control.compatibilityCounterfactualPopulation.pending}`}
            />
          </dl>
        </section>
      )}
      {control.admissionExplorationPopulation && (
        <section>
          <h3>Motion learning lab · RAM only</h3>
          <dl>
            <Row label="Authority" value={control.admissionExplorationPopulation.authority.replaceAll('_', ' ')} />
            <Row
              label="Submitted / filled / learned"
              value={`${control.admissionExplorationPopulation.submitted} / ${control.admissionExplorationPopulation.filled} / ${control.admissionExplorationPopulation.completed}`}
            />
            <Row
              label="Open / pending / censored"
              value={`${control.admissionExplorationPopulation.open} / ${control.admissionExplorationPopulation.pending} / ${control.admissionExplorationPopulation.censored}`}
            />
            <Row
              label="Raw outcomes written / discarded"
              value={`${control.admissionExplorationPopulation.rawOutcomesPersisted ?? '—'} / ${control.admissionExplorationPopulation.onlineLearner?.rawOutcomesDiscarded ?? '—'}`}
            />
            <Row
              label="Mirror pairs launched / filled / final"
              value={`${control.admissionExplorationPopulation.pairsSubmitted ?? '—'} / ${control.admissionExplorationPopulation.pairsFilled ?? '—'} / ${control.admissionExplorationPopulation.onlineLearner?.pairsCompleted ?? '—'}`}
            />
            <Row
              label="Fast checkpoints learned"
              value={String(control.admissionExplorationPopulation.onlineLearner?.pairCheckpointsCompleted ?? '—')}
            />
            <Row
              label="Checkpoint horizons"
              value={(control.admissionExplorationPopulation.checkpointHorizonsSeconds ?? []).map((seconds) => `${seconds}s`).join(' / ') || '—'}
            />
            <Row
              label="Profitable primary / mirror"
              value={`${control.admissionExplorationPopulation.onlineLearner?.primaryProfitable ?? '—'} / ${control.admissionExplorationPopulation.onlineLearner?.mirrorProfitable ?? '—'}`}
            />
            <Row
              label="Both lost / neither profitable"
              value={`${control.admissionExplorationPopulation.onlineLearner?.bothLost ?? '—'} / ${control.admissionExplorationPopulation.onlineLearner?.neitherProfitable ?? '—'}`}
            />
            <Row
              label="Relative primary / mirror / ties"
              value={`${control.admissionExplorationPopulation.onlineLearner?.primaryRelativeWins ?? '—'} / ${control.admissionExplorationPopulation.onlineLearner?.mirrorRelativeWins ?? '—'} / ${control.admissionExplorationPopulation.onlineLearner?.relativeTies ?? '—'}`}
            />
            <Row
              label="Learned profiles"
              value={String(Object.keys(control.admissionExplorationPopulation.onlineLearner?.cells ?? {}).length)}
            />
            <Row
              label="Hierarchical evidence cells"
              value={`${Object.keys(control.admissionExplorationPopulation.onlineLearner?.hierarchicalCells ?? {}).length} / ${control.admissionExplorationPopulation.maximumCellsPerLayer ?? '—'}`}
            />
          </dl>
          <p>Exact reversed-leg pairs share one fixed horizon. Relative winners remain distinct from profitable trades; both-loser pairs teach no-trade. The lab cannot submit broker orders or relax portfolio gates.</p>
        </section>
      )}
      <section>
        <h3>Forecast-aware management · shadow</h3>
        {control.managementShadow.length === 0 ? <p>No open positions.</p> : (
          <table>
            <thead><tr><th>Position</th><th>Target first</th><th>Stop first</th><th>Edge</th><th>Shadow</th></tr></thead>
            <tbody>
              {control.managementShadow.map((item) => (
                <tr key={item.positionId}>
                  <td>{item.positionId.slice(0, 16)}</td>
                  <td>{item.probabilityTargetBeforeStop === null ? '—' : percent(item.probabilityTargetBeforeStop)}</td>
                  <td>{item.probabilityStopBeforeTarget === null ? '—' : percent(item.probabilityStopBeforeTarget)}</td>
                  <td>{item.directionalEdge === null ? '—' : percent(item.directionalEdge)}</td>
                  <td>{item.disposition.replaceAll('_', ' ')}</td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </section>
    </div>
  )
}

function VolatilityConsole({ symbol }: { symbol?: string }) {
  const [requested, setRequested] = useState(false)
  const [evidence, setEvidence] = useState<VolatilityEvidenceView | null>(null)
  const [pipeline, setPipeline] = useState<VolatilityPipelineStatus | null>(null)
  const [error, setError] = useState<string | null>(null)

  useEffect(() => {
    if (!requested) return undefined
    const controller = new AbortController()
    const query = symbol ? `?symbol=${encodeURIComponent(symbol)}` : ''
    const load = async () => {
      try {
        const response = await fetch(`/projection-api/volatility${query}`, { signal: controller.signal, cache: 'no-store' })
        const value = await response.json() as VolatilityEvidenceView | VolatilityPipelineResponse
        if (!response.ok) {
          if (validVolatilityPipelineResponse(value)) {
            setPipeline(value.pipelineStatus)
            setEvidence(null)
            setError(null)
            return
          }
          throw new Error(`HTTP ${response.status}`)
        }
        if (!validVolatilityEvidence(value as VolatilityEvidenceView)) throw new Error('Volatility evidence contract is invalid')
        const evidenceValue = value as VolatilityEvidenceView
        setEvidence(evidenceValue)
        setPipeline(evidenceValue.pipelineStatus ?? null)
        setError(null)
      } catch (reason: unknown) {
        if (!controller.signal.aborted) setError(reason instanceof Error ? reason.message : 'Volatility evidence unavailable')
      }
    }
    void load()
    const refresh = window.setInterval(() => { void load() }, 30_000)
    return () => {
      window.clearInterval(refresh)
      controller.abort()
    }
  }, [requested, symbol])

  if (!requested) {
    return (
      <section className="volatility-console">
        <h3>Volatility intelligence · shadow</h3>
        <p>Inspect SVI, VRP*, variance permission, shadow hedge, and attribution evidence.</p>
        <button type="button" onClick={() => setRequested(true)}>Load volatility evidence</button>
      </section>
    )
  }
  if (error) {
    return (
      <section className="volatility-console unavailable">
        <h3>Volatility intelligence · unavailable</h3>
        <p>{error}</p>
        <p>Directional market data remains available; missing volatility evidence cannot blank the cockpit.</p>
      </section>
    )
  }
  if (pipeline && pipeline.published === 0) {
    return (
      <section className="volatility-console unavailable">
        <h3>Volatility intelligence · warming</h3>
        <p>{pipeline.detail}</p>
        <dl>
          <Row label="Pipeline" value={`${pipeline.status} · attempt ${pipeline.attempts}`} />
          <Row label="Checked" value={pipeline.checkedAt} />
          <Row label="Authority" value="SHADOW ONLY · broker write capability NONE" />
        </dl>
        <p>Directional market data remains available while the fixed-contract history warms.</p>
      </section>
    )
  }
  if (!evidence) {
    return <section className="volatility-console"><h3>Volatility intelligence · shadow</h3><p>Loading evidence…</p></section>
  }
  const state = evidence.volatilityState
  const permission = evidence.variancePermission
  const largestResiduals = evidence.surface.expiries
    .flatMap((expiry) => (expiry.residuals ?? []).map((residual) => ({ ...residual, expiry: expiry.expiry })))
    .sort((left, right) => Math.abs(right.residual_total_variance) - Math.abs(left.residual_total_variance))
    .slice(0, 6)
  const annualVol = (variance: number) => `${(Math.sqrt(Math.max(0, variance)) * 100).toFixed(2)}%`
  const variancePoints = (variance: number) => `${(variance * 100).toFixed(3)}`
  const micros = (value: number) => `$${(value / 1_000_000).toLocaleString(undefined, { maximumFractionDigits: 2 })}`
  return (
    <section className={`volatility-console${evidence.projectionStatus.stale ? ' unavailable' : ''}`}>
      <h3>Volatility intelligence · shadow</h3>
      <dl>
        {pipeline ? <Row label="Pipeline" value={`${pipeline.status} · ${pipeline.published} published frame${pipeline.published === 1 ? '' : 's'}`} /> : null}
        <Row label="Underlying / surface" value={`${evidence.surface.underlying_symbol} · ${evidence.surface.authority.replaceAll('_', ' ')}`} />
        <Row label="Observed / age" value={`${evidence.surface.observed_at} · ${evidence.projectionStatus.ageSeconds}s${evidence.projectionStatus.stale ? ' · STALE' : ''}`} />
        <Row label="Expiry slices" value={`${evidence.surface.expiries.length} · ${evidence.surface.expiries.reduce((sum, expiry) => sum + expiry.fitted_point_count, 0)} fitted points`} />
        <Row label="Implied / expected RV" value={`${annualVol(state.implied_annualized_variance)} / ${annualVol(state.expected_realized_annualized_variance)}`} />
        <Row label="Raw VRP / VRP*" value={`${variancePoints(state.raw_vrp)} / ${variancePoints(state.vrp_star)} variance pts`} />
        <Row label="VoV / jump" value={`${(state.volatility_of_volatility * 100).toFixed(2)} / ${(state.jump_score * 100).toFixed(1)}%`} />
        <Row label="Regime / stress" value={`${permission.regime.replaceAll('_', ' ')} / ${permission.stress ? 'YES' : 'NO'}`} />
        <Row label="Short / long variance" value={`${permission.allow_short_variance ? 'ALLOW' : 'BLOCK'} / ${permission.allow_long_variance ? 'ALLOW' : 'BLOCK'}`} />
        <Row label="Expression" value={evidence.strategyExpression ? `${evidence.strategyExpression.expression.replaceAll('_', ' ')} · ${evidence.strategyExpression.forecast_bias.replaceAll('_', ' ')}` : 'SURFACE ONLY'} />
        <Row label="Shadow hedge" value={evidence.shadowHedge ? `${evidence.shadowHedge.side} ${evidence.shadowHedge.quantity} ${evidence.shadowHedge.futures_symbol} · Δ ${evidence.shadowHedge.projected_portfolio_delta.toFixed(1)} / band ${evidence.shadowHedge.hedge_band.toFixed(1)}` : 'NOT CALCULATED'} />
        <Row label="Management" value={evidence.managementDecision ? `${evidence.managementDecision.action.replaceAll('_', ' ')} · ${evidence.managementDecision.position_id}` : 'NO POSITION CONTEXT'} />
      </dl>
      <div className="operator-reasons" aria-label="Volatility decision reasons">
        {[...permission.reason_codes, ...state.reason_codes].length === 0
          ? <span>No volatility blocks</span>
          : [...new Set([...permission.reason_codes, ...state.reason_codes])].map((reason) => <span key={reason}>{reason.replaceAll('_', ' ')}</span>)}
      </div>
      {largestResiduals.length > 0 ? (
        <table aria-label="Largest SVI residuals">
          <thead><tr><th>Expiry</th><th>Strike</th><th>Contract</th><th>Residual variance</th></tr></thead>
          <tbody>{largestResiduals.map((residual) => (
            <tr key={`${residual.expiry}:${residual.contract_id}`}>
              <td>{residual.expiry}</td>
              <td>{residual.strike.toFixed(2)}</td>
              <td>{residual.contract_id}</td>
              <td>{(residual.residual_total_variance * 100).toFixed(4)}</td>
            </tr>
          ))}</tbody>
        </table>
      ) : null}
      {evidence.attribution ? (
        <table>
          <thead><tr><th>Total</th><th>Variance</th><th>Vega</th><th>Vanna/charm</th><th>Hedge</th><th>Residual</th></tr></thead>
          <tbody><tr>
            <td>{micros(evidence.attribution.total_pnl_micros)}</td>
            <td>{micros(evidence.attribution.gamma_variance_gap_micros)}</td>
            <td>{micros(evidence.attribution.vega_surface_micros)}</td>
            <td>{micros(evidence.attribution.vanna_charm_micros)}</td>
            <td>{micros(evidence.attribution.hedge_pnl_micros)}</td>
            <td>{micros(evidence.attribution.unexplained_micros)} · {evidence.attribution.status.replaceAll('_', ' ')}</td>
          </tr></tbody>
        </table>
      ) : <p>Close-time volatility attribution is not available for this frame.</p>}
      <p>{evidence.authority.replaceAll('_', ' ')} · broker write capability NONE</p>
    </section>
  )
}

function validVolatilityEvidence(value: VolatilityEvidenceView): boolean {
  return value?.authority === 'REPLAY_SHADOW_SIM_ONLY_NO_BROKER_WRITE_AUTHORITY'
    && typeof value.surface?.underlying_symbol === 'string'
    && Array.isArray(value.surface?.expiries)
    && Number.isFinite(value.volatilityState?.vrp_star)
    && typeof value.variancePermission?.allow_short_variance === 'boolean'
    && typeof value.variancePermission?.allow_long_variance === 'boolean'
    && typeof value.projectionStatus?.stale === 'boolean'
}

function validVolatilityPipelineResponse(value: VolatilityEvidenceView | VolatilityPipelineResponse): value is VolatilityPipelineResponse {
  const candidate = value as VolatilityPipelineResponse
  return candidate?.authority === 'READ_ONLY_VOLATILITY_PIPELINE_NO_EXECUTION_AUTHORITY'
    && candidate.pipelineStatus?.schemaVersion === 1
    && ['WARMING', 'PUBLISHED'].includes(candidate.pipelineStatus.status)
    && Number.isInteger(candidate.pipelineStatus.attempts)
    && Number.isInteger(candidate.pipelineStatus.published)
    && candidate.pipelineStatus.brokerWriteCapability === 'NONE'
}

function LearnerConsole() {
  const [requested, setRequested] = useState(false)
  const [evidence, setEvidence] = useState<LearnerEvidenceView | null>(null)
  const [error, setError] = useState<string | null>(null)

  useEffect(() => {
    if (!requested) return undefined
    const controller = new AbortController()
    void fetch('/projection-api/learners', { signal: controller.signal, cache: 'no-store' })
      .then(async (response) => {
        if (!response.ok) throw new Error(await response.text() || `HTTP ${response.status}`)
        return response.json() as Promise<LearnerEvidenceView>
      })
      .then((value) => {
        if (!value.artifact || !Array.isArray(value.artifact.learners) || !Array.isArray(value.artifact.recommendations)) {
          throw new Error('Learner evidence contract is invalid')
        }
        setEvidence(value)
      })
      .catch((reason: unknown) => {
        if (!controller.signal.aborted) setError(reason instanceof Error ? reason.message : 'Learner evidence unavailable')
      })
    return () => controller.abort()
  }, [requested])

  if (!requested) {
    return (
      <section className="learner-console">
        <h3>Trade learners · governed shadow</h3>
        <p>Inspect completed-trade evidence, walk-forward qualifications, and any human-reviewed SIM-only policy.</p>
        <button type="button" onClick={() => setRequested(true)}>Load learner evidence</button>
      </section>
    )
  }

  if (error) {
    return (
      <section className="learner-console unavailable">
        <h3>Trade learners · shadow</h3>
        <p>{error}</p>
      </section>
    )
  }
  if (!evidence) {
    return (
      <section className="learner-console">
        <h3>Trade learners · shadow</h3>
        <p>Loading bounded learner evidence…</p>
      </section>
    )
  }
  const readySegments = evidence.artifact.learners.reduce(
    (total, learner) => total + learner.segments.filter((segment) => segment.status === 'EVIDENCE_SUFFICIENT_FOR_REVIEW').length,
    0,
  )
  const qualified = evidence.artifact.recommendations.filter(
    (item) => item.qualification.disposition === 'QUALIFIED_FOR_REVIEW',
  ).length
  return (
    <section className="learner-console">
      <h3>Trade learners · governed shadow</h3>
      <p>Completed trades and rejected counterfactuals generate proposals. Only chronological walk-forward winners can reach human review; nothing self-promotes.</p>
      <dl>
        <Row label="Trained through" value={evidence.artifact.trainedThrough} />
        <Row label="Episodes" value={evidence.artifact.episodeCount.toLocaleString()} />
        <Row label="Evidence / qualified" value={`${readySegments} segments / ${qualified} proposals`} />
        <Row label="Active policy" value={evidence.activation ? `${evidence.activation.rules.length} SIM block rule(s)` : 'NONE · SHADOW ONLY'} />
        <Row label="Artifact" value={evidence.artifactSha256.slice(0, 12)} />
      </dl>
      <table>
        <thead><tr><th>Learner</th><th>Coverage</th><th>Eligible</th><th>Missing</th></tr></thead>
        <tbody>
          {evidence.artifact.learners.map((learner) => (
            <tr key={learner.learner}>
              <td>{learner.learner.replaceAll('_', ' ')}</td>
              <td>{percent(learner.coverage)}</td>
              <td>{learner.eligibleEpisodes}</td>
              <td>{learner.missingEvidenceEpisodes}</td>
            </tr>
          ))}
        </tbody>
      </table>
      {evidence.artifact.recommendations.length === 0 ? (
        <p>No negative segment has enough evidence to propose a change.</p>
      ) : (
        <div className="learner-recommendations">
          <h4>Review queue</h4>
          {evidence.artifact.recommendations.map((item) => (
            <article key={item.recommendationId}>
              <strong>{item.learner.replaceAll('_', ' ')} · {item.action.replaceAll('_', ' ')}</strong>
              <span>{item.segment.replaceAll('_', ' ')}</span>
              <small>{item.evidenceSamples} samples / {item.evidenceDays} days · {item.qualification.outOfSampleSamples} OOS / {item.qualification.outOfSampleDays} days</small>
              <b>{item.qualification.disposition.replaceAll('_', ' ')}</b>
            </article>
          ))}
        </div>
      )}
      {evidence.activation && (
        <p className="learner-active-policy">
          Active {evidence.activation.authority.replaceAll('_', ' ')} policy · effective {evidence.activation.effectiveTradingDate} · reviewed by {evidence.activation.reviewer}
        </p>
      )}
    </section>
  )
}

function traceStage(trace: DecisionTraceView, stage: DecisionTraceStage) {
  return trace.stages.find((item) => item.stage === stage)
}

function TraceStatus({ trace, stage }: { trace: DecisionTraceView; stage: DecisionTraceStage }) {
  const item = traceStage(trace, stage)
  const status = item?.status ?? 'NOT_REACHED'
  return <span className={`trace-status status-${status.toLowerCase().replaceAll('_', '-')}`}>{status.replaceAll('_', ' ')}</span>
}

function traceFact(fact: DecisionTraceFactView): string {
  if (fact.value !== null) return `${fact.name}: ${fact.value}`
  if (fact.observed === null) return fact.name
  const observed = Number.isInteger(fact.observed) ? fact.observed.toLocaleString() : fact.observed.toFixed(2)
  const required = fact.required === null
    ? ''
    : ` / ${Number.isInteger(fact.required) ? fact.required.toLocaleString() : fact.required.toFixed(2)}`
  return `${fact.name}: ${observed}${required}${fact.unit ? ` ${fact.unit}` : ''}`
}

function DecisionTraceDetail({ trace }: { trace: DecisionTraceView }) {
  const primaryFacts = trace.primaryBlocker?.facts ?? []
  return (
    <div className="decision-trace-detail">
      <header>
        <div>
          <strong>{trace.symbol} · {trace.disposition.replaceAll('_', ' ')}</strong>
          <span>{trace.traceComplete ? 'complete authoritative trace' : 'partial trace · evidence still warming'}</span>
        </div>
        <div className="trace-primary">
          <b>{trace.primaryBlocker?.code.replaceAll('_', ' ') ?? 'NO ACTIVE BLOCKER'}</b>
          <small>{trace.nextCondition.replaceAll('_', ' ')}</small>
          {primaryFacts.map((fact) => <small key={fact.name}>{traceFact(fact)}</small>)}
        </div>
      </header>
      <div className="trace-stage-strip" aria-label={`${trace.symbol} decision stages`}>
        {trace.stages.map((stage) => (
          <div key={`${stage.lane}-${stage.stage}`} className={`trace-stage status-${stage.status.toLowerCase().replaceAll('_', '-')}`}>
            <span>{stage.lane}</span>
            <b>{stage.stage.replaceAll('_', ' ')}</b>
            <small>{stage.status.replaceAll('_', ' ')}</small>
          </div>
        ))}
      </div>
      {trace.candidates.length > 0 ? (
        <div className="trace-candidates">
          <h4>Candidate shelves</h4>
          <table>
            <thead><tr><th>Side</th><th>Structure</th><th>State</th><th>Quote age</th><th>Greek age</th><th>Why</th></tr></thead>
            <tbody>
              {trace.candidates.slice(0, 16).map((candidate) => (
                <tr key={candidate.stagedCandidateId}>
                  <td>{candidate.direction}</td>
                  <td>{candidate.structure.replaceAll('_', ' ')}</td>
                  <td><span className={`trace-status status-${candidate.state.toLowerCase()}`}>{candidate.state}</span></td>
                  <td>{candidate.quoteAgeMs === null ? '—' : `${Math.max(0, candidate.quoteAgeMs).toLocaleString()} ms`}</td>
                  <td>{candidate.greeksAgeMs === null ? '—' : `${Math.max(0, Math.round(candidate.greeksAgeMs / 1000)).toLocaleString()} s`}</td>
                  <td>{candidate.primaryBlocker?.code.replaceAll('_', ' ') ?? 'READY'}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      ) : <p>No candidate shelf has been built for this symbol.</p>}
      <footer>
        <span>Wave {trace.lineage.waveId?.slice(0, 12) ?? '—'}</span>
        <span>Ticket {trace.lineage.armedTicketId?.slice(0, 12) ?? '—'}</span>
        <span>Order {trace.lineage.orderId?.slice(0, 12) ?? '—'}</span>
        <span>Position {trace.lineage.positionId?.slice(0, 12) ?? '—'}</span>
      </footer>
    </div>
  )
}

type OverlayDraft = Record<(typeof OVERLAY_SLIDERS)[number]['key'], number>

const OVERLAY_SLIDERS = [
  { key: 'minimumReturnOnRisk', label: 'Min EV / risk', min: -0.50, max: 0.20, step: 0.01, kind: 'percent' },
  { key: 'minimumExpectedPnl', label: 'Min expected P&L', min: -100, max: 50, step: 5, kind: 'money' },
  { key: 'minimumLiquidityScore', label: 'Min liquidity', min: 20, max: 80, step: 1, kind: 'number' },
  { key: 'maximumFillUncertaintyBps', label: 'Max fill uncertainty', min: 500, max: 1500, step: 50, kind: 'bps' },
  { key: 'maximumCandidateLoss', label: 'Max candidate loss', min: 50, max: 500, step: 10, kind: 'money' },
  { key: 'maximumTotalDefinedRisk', label: 'Max book risk', min: 200, max: 10_000, step: 50, kind: 'money' },
  { key: 'maximumOpenPositions', label: 'Max open', min: 1, max: 20, step: 1, kind: 'number' },
  { key: 'maximumDailySelectedOrders', label: 'Max daily entries', min: 1, max: 10_000, step: 1, kind: 'number' },
  { key: 'maximumDailyLoss', label: 'Max daily loss', min: 50, max: 10_000, step: 50, kind: 'money' },
  { key: 'symbolCooldownSeconds', label: 'Symbol cooldown', min: 60, max: 900, step: 30, kind: 'seconds' },
  { key: 'minimumEntryStopHeadroomReturnOnRisk', label: 'Entry / stop headroom', min: 0.05, max: 0.20, step: 0.01, kind: 'percent' },
] as const

const CAP_KEYS = new Set<(typeof OVERLAY_SLIDERS)[number]['key']>([
  'maximumFillUncertaintyBps',
  'maximumCandidateLoss',
  'maximumTotalDefinedRisk',
  'maximumOpenPositions',
  'maximumDailySelectedOrders',
  'maximumDailyLoss',
  'symbolCooldownSeconds',
])

function overlayDraftFrom(policy: ControlPlaneSimExecutionView): OverlayDraft {
  return {
    minimumReturnOnRisk: policy.minimumReturnOnRisk,
    minimumExpectedPnl: policy.minimumExpectedPnl ?? 0,
    minimumLiquidityScore: policy.minimumLiquidityScore,
    maximumFillUncertaintyBps: policy.maximumFillUncertaintyBps,
    maximumCandidateLoss: policy.maximumCandidateLoss,
    maximumTotalDefinedRisk: policy.maximumTotalDefinedRisk,
    maximumOpenPositions: policy.maximumOpenPositions,
    maximumDailySelectedOrders: policy.maximumDailySelectedOrders,
    maximumDailyLoss: policy.maximumDailyLoss,
    symbolCooldownSeconds: policy.symbolCooldownSeconds,
    minimumEntryStopHeadroomReturnOnRisk: policy.minimumEntryStopHeadroomReturnOnRisk ?? 0.05,
  }
}

function formatOverlayValue(kind: (typeof OVERLAY_SLIDERS)[number]['kind'], value: number): string {
  if (kind === 'percent') return percent(value)
  if (kind === 'money') return money(value)
  if (kind === 'bps') return `${(value / 100).toFixed(0)}%`
  if (kind === 'seconds') return `${Math.round(value / 60)}m`
  return String(value)
}

function sliderCeiling(
  key: (typeof OVERLAY_SLIDERS)[number]['key'],
  tableMax: number,
  compiled?: ControlPlaneSimExecutionView,
): number {
  if (!compiled || !CAP_KEYS.has(key)) return tableMax
  const compiledValue = compiled[key]
  return typeof compiledValue === 'number' ? Math.min(tableMax, compiledValue) : tableMax
}

type TradeDraft = {
  profitTargetReturnOnRisk: number
  stopLossReturnOnRisk: number
  holdFloorSeconds: number
  holdCeilingSeconds: number
  invalidationMarks: number
  invalidationGraceSeconds: number
  rankingExpectedValue: number
  rankingDirectionalEdge: number
  rankingReturnOnRisk: number
  rankingLiquidity: number
}

const TRADE_SLIDERS = [
  { key: 'profitTargetReturnOnRisk', label: 'Profit target', min: 0.15, max: 0.50, step: 0.01, kind: 'percent' },
  { key: 'stopLossReturnOnRisk', label: 'Stop', min: -0.30, max: -0.10, step: 0.01, kind: 'percent' },
  { key: 'holdFloorSeconds', label: 'Hold floor', min: 60, max: 300, step: 30, kind: 'seconds' },
  { key: 'holdCeilingSeconds', label: 'Hold ceiling', min: 300, max: 900, step: 30, kind: 'seconds' },
  { key: 'invalidationMarks', label: 'Invalidation marks', min: 1, max: 4, step: 1, kind: 'number' },
  { key: 'invalidationGraceSeconds', label: 'Invalidation grace', min: 0, max: 300, step: 15, kind: 'seconds' },
] as const

const RANKING_SLIDERS = [
  { key: 'rankingExpectedValue', label: 'Rank EV', min: 0, max: 1, step: 0.01 },
  { key: 'rankingDirectionalEdge', label: 'Rank directional edge', min: 0, max: 1, step: 0.01 },
  { key: 'rankingReturnOnRisk', label: 'Rank RoR', min: 0, max: 1, step: 0.01 },
  { key: 'rankingLiquidity', label: 'Rank liquidity', min: 0, max: 1, step: 0.01 },
] as const

function tradeDraftFrom(trade?: ControlPlaneForecastTradeView): TradeDraft {
  return {
    profitTargetReturnOnRisk: trade?.profitTargetReturnOnRisk ?? 0.30,
    stopLossReturnOnRisk: trade?.stopLossReturnOnRisk ?? -0.20,
    holdFloorSeconds: trade?.holdFloorSeconds ?? 180,
    holdCeilingSeconds: trade?.holdCeilingSeconds ?? 900,
    invalidationMarks: trade?.invalidationMarks ?? 2,
    invalidationGraceSeconds: trade?.invalidationGraceSeconds ?? 90,
    rankingExpectedValue: trade?.ranking.expectedValue ?? 0.45,
    rankingDirectionalEdge: trade?.ranking.directionalEdge ?? 0.20,
    rankingReturnOnRisk: trade?.ranking.returnOnRisk ?? 0.25,
    rankingLiquidity: trade?.ranking.liquidity ?? 0.10,
  }
}

function overlayPayload(draft: OverlayDraft, trade: TradeDraft) {
  return {
    ...draft,
    forecastTrade: {
      profitTargetReturnOnRisk: trade.profitTargetReturnOnRisk,
      stopLossReturnOnRisk: trade.stopLossReturnOnRisk,
      holdFloorSeconds: trade.holdFloorSeconds,
      holdCeilingSeconds: trade.holdCeilingSeconds,
      invalidationMarks: trade.invalidationMarks,
      invalidationGraceSeconds: trade.invalidationGraceSeconds,
      ranking: {
        expectedValue: trade.rankingExpectedValue,
        directionalEdge: trade.rankingDirectionalEdge,
        returnOnRisk: trade.rankingReturnOnRisk,
        liquidity: trade.rankingLiquidity,
      },
    },
  }
}

function CockpitControls({
  control,
  positions,
}: {
  control: ControlPlaneView
  positions: PositionView[]
}) {
  const [reason, setReason] = useState('')
  const [selectedOrder, setSelectedOrder] = useState('')
  const [selectedPosition, setSelectedPosition] = useState('')
  const [selectedLesson, setSelectedLesson] = useState('')
  const [commandState, setCommandState] = useState('')
  const [sending, setSending] = useState(false)
  const [controlIntent, setControlIntent] = useState(control.flightControl?.operatorIntent ?? 'BALANCED')
  const [controlAuthority, setControlAuthority] = useState(control.flightControl?.authority ?? 'ADVISORY')
  const [draft, setDraft] = useState(() => overlayDraftFrom(control.policy.simExecution))
  const [trade, setTrade] = useState(() => tradeDraftFrom(control.policy.forecastTrade))
  const compiled = control.policy.compiledSimExecution
  const rankingSum = trade.rankingExpectedValue + trade.rankingDirectionalEdge + trade.rankingReturnOnRisk + trade.rankingLiquidity
  const overlayValid = Math.abs(rankingSum - 1) <= 1e-9
    && trade.holdFloorSeconds <= trade.holdCeilingSeconds
    && trade.profitTargetReturnOnRisk > Math.abs(trade.stopLossReturnOnRisk)
  const openPositions = useMemo(
    () => positions.filter((position) => position.source === 'SIM' && position.status !== 'CLOSED'),
    [positions],
  )
  const commandEnabled = control.operator.authority === 'AUDITED_SIM_OPERATIONS' && control.operator.endpoint !== null
  const supports = (command: string) => commandEnabled && control.operator.supportedCommands.includes(command)
  const send = async (command: string, options?: { targetId?: string; payload?: unknown }) => {
    if (!control.operator.endpoint || reason.trim().length < 4 || sending) return
    if (command === 'FORCE_CLOSE_POSITION' && !window.confirm('Force-close this SIM position at the latest healthy authoritative liquidation mark?')) return
    setSending(true)
    setCommandState('Queuing audited command…')
    try {
      const response = await fetch(control.operator.endpoint, {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({
          runId: control.runId,
          command,
          targetId: options?.targetId || null,
          reason: reason.trim(),
          payload: options?.payload ?? null,
        }),
      })
      const body = await response.text()
      if (!response.ok) throw new Error(body || `HTTP ${response.status}`)
      setCommandState('Command queued. The engine will publish its audited result shortly.')
      setReason('')
    } catch (error) {
      setCommandState(error instanceof Error ? error.message : 'Command failed')
    } finally {
      setSending(false)
    }
  }
  return (
    <aside className="cockpit-controls">
      <h3>Controls</h3>
      <p>SIM-only session overlay. Caps cannot exceed compiled defaults. Overlay dies on restart. Restart remains a supervisor action.</p>
      <label>
        Reason
        <input
          value={reason}
          onChange={(event) => setReason(event.target.value)}
          maxLength={500}
          placeholder="Required audit reason"
          disabled={!commandEnabled || sending}
        />
      </label>
      <fieldset className="control-mode-controls">
        <legend>Fly-by-wire mode control panel</legend>
        <label>
          Operator intent
          <select value={controlIntent} onChange={(event) => setControlIntent(event.target.value as typeof controlIntent)} disabled={!commandEnabled || sending}>
            <option value="CAPITAL_PRESERVATION">Capital preservation</option>
            <option value="BALANCED">Balanced</option>
            <option value="OPPORTUNITY_CAPTURE">Opportunity capture</option>
            <option value="RESEARCH">Research</option>
          </select>
        </label>
        <button
          type="button"
          onClick={() => void send('SET_CONTROL_INTENT', { payload: { intent: controlIntent } })}
          disabled={!supports('SET_CONTROL_INTENT') || reason.trim().length < 4 || sending || controlIntent === control.flightControl?.operatorIntent}
        >
          Apply intent
        </button>
        <label>
          Controller authority
          <select value={controlAuthority} onChange={(event) => setControlAuthority(event.target.value as typeof controlAuthority)} disabled={!commandEnabled || sending}>
            <option value="ADVISORY">Advisory</option>
            <option value="BOUNDED_SIM">Bounded SIM</option>
          </select>
        </label>
        <button
          type="button"
          onClick={() => void send('SET_CONTROL_AUTHORITY', { payload: { authority: controlAuthority } })}
          disabled={!supports('SET_CONTROL_AUTHORITY') || reason.trim().length < 4 || sending || controlAuthority === control.flightControl?.authority}
        >
          Apply authority
        </button>
        <p>Only reviewed profiles can be selected. Hard interlocks and broker lock cannot be overridden.</p>
      </fieldset>
      <div className="cockpit-sliders" aria-label="SIM execution overlay">
        {OVERLAY_SLIDERS.map((slider) => {
          const max = sliderCeiling(slider.key, slider.max, compiled)
          return (
            <label key={slider.key}>
              <span>{slider.label}<b>{formatOverlayValue(slider.kind, draft[slider.key])}</b></span>
              <input
                type="range"
                min={slider.min}
                max={max}
                step={slider.step}
                value={draft[slider.key]}
                disabled={!commandEnabled || sending}
                onChange={(event) => {
                  const next = Number(event.target.value)
                  setDraft((current) => ({ ...current, [slider.key]: next }))
                }}
              />
            </label>
          )
        })}
      </div>
      <div className="cockpit-sliders" aria-label="Forecast-trade overlay">
        {TRADE_SLIDERS.map((slider) => (
          <label key={slider.key}>
            <span>{slider.label}<b>{formatOverlayValue(slider.kind, trade[slider.key])}</b></span>
            <input
              type="range"
              min={slider.min}
              max={slider.max}
              step={slider.step}
              value={trade[slider.key]}
              disabled={!commandEnabled || sending}
              onChange={(event) => {
                const next = Number(event.target.value)
                setTrade((current) => ({ ...current, [slider.key]: next }))
              }}
            />
          </label>
        ))}
        {RANKING_SLIDERS.map((slider) => (
          <label key={slider.key}>
            <span>{slider.label}<b>{percent(trade[slider.key])}</b></span>
            <input
              type="range"
              min={slider.min}
              max={slider.max}
              step={slider.step}
              value={trade[slider.key]}
              disabled={!commandEnabled || sending}
              onChange={(event) => {
                const next = Number(event.target.value)
                setTrade((current) => ({ ...current, [slider.key]: next }))
              }}
            />
          </label>
        ))}
        <p className={overlayValid ? undefined : 'cockpit-overlay-warning'}>
          {overlayValid
            ? `Rank weights ${percent(rankingSum)}. Target must beat |stop|. New fills only.`
            : `Rank weights ${percent(rankingSum)} must sum to 100%, hold floor ≤ ceiling, and target > |stop|.`}
        </p>
      </div>
      <button
        type="button"
        onClick={() => void send('SET_SIM_OVERLAY', { payload: overlayPayload(draft, trade) })}
        disabled={!supports('SET_SIM_OVERLAY') || reason.trim().length < 4 || sending || !overlayValid}
      >
        Apply SIM overlay
      </button>
      <button
        type="button"
        onClick={() => void send('CLEAR_SIM_OVERLAY')}
        disabled={!supports('CLEAR_SIM_OVERLAY') || !control.policy.overlay?.present || reason.trim().length < 4 || sending}
      >
        Clear overlay
      </button>
      <label>
        Active lesson
        <select value={selectedLesson} onChange={(event) => setSelectedLesson(event.target.value)} disabled={!commandEnabled || sending}>
          <option value="">Select lesson</option>
          {(control.teacher?.activeLessons ?? []).map((lesson) => (
            <option key={lesson.lessonId} value={lesson.lessonId}>{lesson.kind} · {lesson.issuer}</option>
          ))}
        </select>
      </label>
      <button
        type="button"
        onClick={() => void send('RETRACT_LESSON', { targetId: selectedLesson })}
        disabled={!supports('RETRACT_LESSON') || !selectedLesson || reason.trim().length < 4 || sending}
      >
        Retract lesson
      </button>
      <button
        type="button"
        onClick={() => void send((control.engine.operatorPaused ?? control.engine.newEntriesPaused) ? 'RESUME_NEW_ENTRIES' : 'PAUSE_NEW_ENTRIES')}
        disabled={!supports((control.engine.operatorPaused ?? control.engine.newEntriesPaused) ? 'RESUME_NEW_ENTRIES' : 'PAUSE_NEW_ENTRIES') || reason.trim().length < 4 || sending}
      >
        {(control.engine.operatorPaused ?? control.engine.newEntriesPaused) ? 'Resume New SIM Entries' : 'Pause New SIM Entries'}
      </button>
      <label>
        Pending order
        <select value={selectedOrder} onChange={(event) => setSelectedOrder(event.target.value)} disabled={!commandEnabled || sending}>
          <option value="">Select order</option>
          {control.pendingOrders.map((order) => (
            <option key={order.orderId} value={order.orderId}>{order.symbol} · {order.state}</option>
          ))}
        </select>
      </label>
      <button
        type="button"
        onClick={() => void send('CANCEL_PENDING_ORDER', { targetId: selectedOrder })}
        disabled={!supports('CANCEL_PENDING_ORDER') || !selectedOrder || reason.trim().length < 4 || sending}
      >
        Cancel Pending
      </button>
      <label>
        Open SIM position
        <select value={selectedPosition} onChange={(event) => setSelectedPosition(event.target.value)} disabled={!commandEnabled || sending}>
          <option value="">Select position</option>
          {openPositions.map((position) => (
            <option key={position.positionId} value={position.positionId}>{position.symbol} · {position.structure}</option>
          ))}
        </select>
      </label>
      <button
        className="danger"
        type="button"
        onClick={() => void send('FORCE_CLOSE_POSITION', { targetId: selectedPosition })}
        disabled={!supports('FORCE_CLOSE_POSITION') || !selectedPosition || reason.trim().length < 4 || sending}
      >
        Force-Close SIM
      </button>
      <span>
        {commandState
          || (commandEnabled
            ? 'Commands require a reason and produce immutable audit events. Broker write stays NONE.'
            : 'Read-only cockpit · audited command service is not attached.')}
      </span>
    </aside>
  )
}

function Row({ label, value }: { label: string; value: string }) {
  return <div><dt>{label}</dt><dd>{value}</dd></div>
}
