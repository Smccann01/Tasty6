import { useMemo, useState } from 'react'
import type { ControlPlaneView, PositionView } from '../domain/view'

const percent = (value: number) => `${(value * 100).toFixed(0)}%`
const money = (value: number) => `$${value.toLocaleString(undefined, { maximumFractionDigits: 0 })}`

export function OperatorConsole({ control, positions }: { control?: ControlPlaneView; positions: PositionView[] }) {
  const [reason, setReason] = useState('')
  const [selectedOrder, setSelectedOrder] = useState('')
  const [selectedPosition, setSelectedPosition] = useState('')
  const [commandState, setCommandState] = useState('')
  const [sending, setSending] = useState(false)
  const openPositions = useMemo(() => positions.filter((position) => position.source === 'SIM' && position.status !== 'CLOSED'), [positions])
  if (!control) {
    return (
      <section className="operator-console panel unavailable" aria-label="Operator console">
        <div className="unavailable-state"><strong>Control-plane evidence unavailable</strong><span>The active producer predates the consolidated policy contract.</span></div>
      </section>
    )
  }
  const commandEnabled = control.operator.authority === 'AUDITED_SIM_OPERATIONS' && control.operator.endpoint !== null
  const supports = (command: string) => commandEnabled && control.operator.supportedCommands.includes(command)
  const send = async (command: string, targetId?: string) => {
    if (!control.operator.endpoint || reason.trim().length < 4 || sending) return
    if (command === 'FORCE_CLOSE_POSITION' && !window.confirm('Force-close this SIM position at the latest healthy authoritative liquidation mark?')) return
    setSending(true)
    setCommandState('Queuing audited command…')
    try {
      const response = await fetch(control.operator.endpoint, {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({ runId: control.runId, command, targetId: targetId || null, reason: reason.trim() }),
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
  const policy = control.policy.simExecution
  const reasons = Object.entries(control.funnel.rejectionReasons).sort((left, right) => right[1] - left[1])
  return (
    <section className="operator-console panel" aria-label="Operator console">
      <header className="operator-heading">
        <div><p className="eyebrow">Audited operating control plane</p><h2>Operator Console</h2><p>{control.policy.bundleVersion} · {control.policy.bundleHash.slice(0, 12)}</p></div>
        <div className={`operator-state state-${control.engine.state.toLowerCase()}`}><i /><span><strong>{control.engine.state}</strong><small>{control.engine.sourceLagMs.toLocaleString()} ms source lag · {control.engine.performanceMode}</small></span></div>
      </header>

      <div className="operator-actions">
        <label>Reason<input value={reason} onChange={(event) => setReason(event.target.value)} maxLength={500} placeholder="Required audit reason" disabled={!commandEnabled || sending} /></label>
        <button type="button" onClick={() => void send(control.engine.newEntriesPaused ? 'RESUME_NEW_ENTRIES' : 'PAUSE_NEW_ENTRIES')} disabled={!supports(control.engine.newEntriesPaused ? 'RESUME_NEW_ENTRIES' : 'PAUSE_NEW_ENTRIES') || reason.trim().length < 4 || sending}>{control.engine.newEntriesPaused ? 'Resume New SIM Entries' : 'Pause New SIM Entries'}</button>
        <label>Pending order<select value={selectedOrder} onChange={(event) => setSelectedOrder(event.target.value)} disabled={!commandEnabled || sending}><option value="">Select order</option>{control.pendingOrders.map((order) => <option key={order.orderId} value={order.orderId}>{order.symbol} · {order.state}</option>)}</select></label>
        <button type="button" onClick={() => void send('CANCEL_PENDING_ORDER', selectedOrder)} disabled={!supports('CANCEL_PENDING_ORDER') || !selectedOrder || reason.trim().length < 4 || sending}>Cancel Pending</button>
        <label>Open SIM position<select value={selectedPosition} onChange={(event) => setSelectedPosition(event.target.value)} disabled={!commandEnabled || sending}><option value="">Select position</option>{openPositions.map((position) => <option key={position.positionId} value={position.positionId}>{position.symbol} · {position.structure}</option>)}</select></label>
        <button className="danger" type="button" onClick={() => void send('FORCE_CLOSE_POSITION', selectedPosition)} disabled={!supports('FORCE_CLOSE_POSITION') || !selectedPosition || reason.trim().length < 4 || sending}>Force-Close SIM</button>
        <span>{commandState || (commandEnabled ? 'SIM-only commands require a reason and produce immutable audit events.' : 'Read-only console · audited command service is not attached.')}</span>
      </div>

      <div className="operator-grid">
        <section><h3>SIM risk policy</h3><dl>
          <Row label="Modeled POP" value={`≥ ${percent(policy.minimumModeledProbabilityProfit)}`} />
          <Row label="EV / risk" value={`≥ ${percent(policy.minimumReturnOnRisk)}`} />
          <Row label="Liquidity" value={`≥ ${policy.minimumLiquidityScore.toFixed(0)}`} />
          <Row label="Fill uncertainty" value={`≤ ${(policy.maximumFillUncertaintyBps / 100).toFixed(0)}%`} />
          <Row label="Candidate / portfolio risk" value={`${money(policy.maximumCandidateLoss)} / ${money(policy.maximumTotalDefinedRisk)}`} />
          <Row label="Positions / daily entries" value={`${policy.maximumOpenPositions} / ${policy.maximumDailySelectedOrders}`} />
          <Row label="Daily loss / cooldown" value={`−${money(policy.maximumDailyLoss)} / ${Math.round(policy.symbolCooldownSeconds / 60)}m`} />
        </dl></section>

        <section><h3>Decision funnel</h3><dl>
          <Row label="Forecast accepted / rejected" value={`${control.funnel.forecastAccepted.toLocaleString()} / ${control.funnel.forecastRejected.toLocaleString()}`} />
          <Row label="Option evaluations" value={control.funnel.optionEvaluations.toLocaleString()} />
          <Row label="Selected / filled" value={`${control.funnel.selected} / ${control.funnel.filled}`} />
          <Row label="Open / closed" value={`${control.funnel.open} / ${control.funnel.closed}`} />
        </dl></section>

        <section><h3>Policy counterfactuals</h3><table><thead><tr><th>Policy</th><th>POP</th><th>EV/R</th><th>Eligible now</th></tr></thead><tbody>
          {control.counterfactuals.map((item) => <tr key={item.policy}><td>{item.policy}</td><td>{percent(item.minimumPop)}</td><td>{percent(item.minimumReturnOnRisk)}</td><td>{item.eligibleNow}</td></tr>)}
        </tbody></table></section>
      </div>

      <div className="operator-lower">
        <section><h3>Top rejection reasons</h3><div className="operator-reasons">{reasons.length === 0 ? <span>No rejections published</span> : reasons.slice(0, 12).map(([reason, count]) => <span key={reason}><b>{count.toLocaleString()}</b>{reason.replaceAll('_', ' ')}</span>)}</div></section>
        <section><h3>Forecast-aware management · shadow</h3>{control.managementShadow.length === 0 ? <p>No open positions.</p> : <table><thead><tr><th>Position</th><th>Entry POP</th><th>Now POP</th><th>Change</th><th>Shadow decision</th></tr></thead><tbody>{control.managementShadow.map((item) => <tr key={item.positionId}><td>{item.positionId.slice(0, 16)}</td><td>{item.entryProbabilityProfit === null ? '—' : percent(item.entryProbabilityProfit)}</td><td>{item.currentProbabilityProfit === null ? '—' : percent(item.currentProbabilityProfit)}</td><td>{item.probabilityChange === null ? '—' : `${item.probabilityChange >= 0 ? '+' : ''}${(item.probabilityChange * 100).toFixed(1)} pts`}</td><td>{item.disposition.replaceAll('_', ' ')}</td></tr>)}</tbody></table>}</section>
      </div>
    </section>
  )
}

function Row({ label, value }: { label: string; value: string }) {
  return <div><dt>{label}</dt><dd>{value}</dd></div>
}
