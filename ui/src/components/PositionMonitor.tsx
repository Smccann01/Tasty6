import { useMemo, useState } from 'react'
import type { PositionSource, PositionView, PredictiveTradeView } from '../domain/view'

const money = (value: number) => `${value < 0 ? '−' : value > 0 ? '+' : ''}$${Math.abs(value).toFixed(2)}`

export function PositionMonitor({
  view,
  selectedPositionId,
  onPositionSelect,
}: {
  view: PredictiveTradeView
  selectedPositionId?: string
  onPositionSelect?: (positionId: string) => void
}) {
  const [source, setSource] = useState<PositionSource>('SIM')
  const [visibleRows, setVisibleRows] = useState(100)
  const [closingId, setClosingId] = useState<string | null>(null)
  const [reason, setReason] = useState('')
  const [sending, setSending] = useState(false)
  const [commandState, setCommandState] = useState('')
  const control = view.controlPlane
  const canClose = source === 'SIM'
    && control?.operator.authority === 'AUDITED_SIM_OPERATIONS'
    && control.operator.endpoint !== null
    && control.operator.supportedCommands.includes('FORCE_CLOSE_POSITION')
  const sourcePositions = useMemo(
    () => view.positions.filter((position) => position.source === source),
    [source, view.positions],
  )
  const positions = useMemo(
    () => sourcePositions
      .filter((position) => position.status !== 'CLOSED')
      .sort((left, right) => managerPriority(left) - managerPriority(right)
        || (left.returnOnRisk ?? 0) - (right.returnOnRisk ?? 0)
        || left.positionId.localeCompare(right.positionId)),
    [sourcePositions],
  )
  const closing = positions.find((position) => position.positionId === closingId)
  const closedCount = sourcePositions.length - positions.length
  const visiblePositions = positions.slice(0, visibleRows)
  const liveLocked = view.liveControl.brokerWriteCapability === 'NONE'
    || view.liveControl.gatewayState !== 'READY'

  const closePosition = async () => {
    if (!control?.operator.endpoint || !closing || reason.trim().length < 4 || sending || !canClose) return
    if (!window.confirm(`Close ${closing.symbol} at the latest healthy authoritative liquidation mark?`)) return
    setSending(true)
    setCommandState('Queuing audited close…')
    try {
      const response = await fetch(control.operator.endpoint, {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({
          runId: control.runId,
          command: 'FORCE_CLOSE_POSITION',
          targetId: closing.positionId,
          reason: reason.trim(),
          payload: null,
        }),
      })
      const body = await response.text()
      if (!response.ok) throw new Error(body || `HTTP ${response.status}`)
      setCommandState('Close queued. The engine will publish the audited result shortly.')
      setReason('')
      setClosingId(null)
    } catch (error) {
      setCommandState(error instanceof Error ? error.message : 'Command failed')
    } finally {
      setSending(false)
    }
  }

  return (
    <section className="position-monitor panel" aria-label="Open positions monitor">
      <div className="panel-heading position-heading">
        <div>
          <p className="eyebrow">Authoritative lifecycle state</p>
          <h2>Open Positions</h2>
        </div>
        <div className="position-source-tabs" aria-label="Position source">
          <button type="button" className={source === 'SIM' ? 'active' : ''} onClick={() => setSource('SIM')}>
            SIM <span>{view.positions.filter((item) => item.source === 'SIM' && item.status !== 'CLOSED').length}</span>
          </button>
          <button type="button" className={source === 'LIVE' ? 'active live' : 'live'} onClick={() => setSource('LIVE')}>
            LIVE <span>{view.positions.filter((item) => item.source === 'LIVE' && item.status !== 'CLOSED').length}</span>
          </button>
        </div>
      </div>

      {source === 'LIVE' && liveLocked && (
        <div className="position-safety-banner" role="status">
          <strong>LIVE LOCKED</strong>
          <span>Positions appear only after independent broker reconciliation; this panel cannot submit orders.</span>
        </div>
      )}

      {positions.length === 0 ? (
        <div className="unavailable-state position-empty">
          <strong>{source === 'SIM' ? 'No open simulated positions' : 'No reconciled live positions'}</strong>
          <span>{view.availability.positions} · no position records were published for this snapshot</span>
        </div>
      ) : (
        <div className="position-scroll">
          <p className="position-record-summary">
            Watching {positions.length} open {source} positions · {closedCount} closed records retained · showing {visiblePositions.length}
          </p>
          <table>
            <thead>
              <tr>
                <th>Position</th>
                <th>Qty</th>
                <th>Entry</th>
                <th>Mark</th>
                <th>Open P&amp;L</th>
                <th>Max risk</th>
                <th>Exit policy</th>
                <th>Manager</th>
                <th>Health</th>
                {source === 'SIM' && <th>Close</th>}
              </tr>
            </thead>
            <tbody>
              {visiblePositions.map((position) => (
                <PositionRow
                  key={position.positionId}
                  position={position}
                  selected={position.positionId === selectedPositionId}
                  onSelect={onPositionSelect}
                  canClose={canClose}
                  closing={position.positionId === closingId}
                  onClose={() => {
                    setClosingId(position.positionId)
                    setCommandState('')
                  }}
                />
              ))}
            </tbody>
          </table>
          {visibleRows < positions.length && (
            <button type="button" className="position-show-more" onClick={() => setVisibleRows((count) => count + 100)}>
              Show 100 more
            </button>
          )}
        </div>
      )}

      {source === 'SIM' && closing && (
        <div className="position-close-bar" role="region" aria-label="Close SIM position">
          <div>
            <strong>Close {closing.symbol}</strong>
            <span>
              {closing.unrealizedPnl === null
                ? 'Liquidate at the latest healthy mark.'
                : `${closing.unrealizedPnl >= 0 ? 'Take' : 'Cut'} ${money(closing.unrealizedPnl)} at the latest healthy mark.`}
              {' '}Broker write stays NONE.
            </span>
          </div>
          <label>
            Audit reason
            <input
              value={reason}
              onChange={(event) => setReason(event.target.value)}
              maxLength={500}
              placeholder="Required audit reason"
              disabled={sending}
            />
          </label>
          <div className="position-close-actions">
            <button type="button" onClick={() => { setClosingId(null); setReason(''); setCommandState('') }} disabled={sending}>Cancel</button>
            <button
              type="button"
              className="position-close-confirm"
              onClick={() => void closePosition()}
              disabled={!canClose || sending || reason.trim().length < 4}
            >
              Confirm close
            </button>
          </div>
          <small>{commandState || (canClose ? 'Closes this SIM position only. LIVE stays locked.' : 'Audited SIM close is not attached on this producer.')}</small>
        </div>
      )}
    </section>
  )
}

function managerPriority(position: PositionView): number {
  if (position.managerAction === 'EXIT_REQUIRED') return 0
  if (position.managerAction === 'MANAGEMENT_BLOCKED') return 1
  return 2
}

function PositionRow({
  position,
  selected,
  onSelect,
  canClose,
  closing,
  onClose,
}: {
  position: PositionView
  selected: boolean
  onSelect?: (positionId: string) => void
  canClose: boolean
  closing: boolean
  onClose: () => void
}) {
  const pnlClass = position.unrealizedPnl === null
    ? ''
    : position.unrealizedPnl >= 0 ? 'positive' : 'negative'
  const freshness = position.freshnessMs === null ? 'mark unavailable' : `${position.freshnessMs}ms`
  const exitPolicy = [
    position.targetValue === null ? null : `T ${money(position.targetValue)}`,
    position.stopValue === null ? null : `S ${money(position.stopValue)}`,
    (position.hardExitDeadline ?? position.exitDeadline) === null
      ? null
      : `${position.hardExitDeadline ? 'X' : 'R'} ${new Date((position.hardExitDeadline ?? position.exitDeadline)!).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })}`,
  ].filter(Boolean).join(' · ')

  return (
    <tr
      className={selected ? 'selected-position' : ''}
      aria-selected={selected}
      tabIndex={onSelect ? 0 : undefined}
      onClick={() => onSelect?.(position.positionId)}
      onKeyDown={(event) => {
        if (onSelect && (event.key === 'Enter' || event.key === ' ')) {
          event.preventDefault()
          onSelect(position.positionId)
        }
      }}
    >
      <td>
        <strong>{position.symbol}</strong>
        <small>{position.structure}</small>
        {position.legs && position.legs.length > 0 && (
          <small>
            {position.legs.map((leg) => {
              const marked = leg.liquidationValue
              return `${leg.action} ${leg.side} ${leg.strike}${marked == null ? '' : ` ${money(marked)}`}`
            }).join(' · ')}
          </small>
        )}
        {position.lossProtection && (
          <small className="position-protection">
            Protection {position.lossProtection.state.replace(/([a-z])([A-Z])/g, '$1 $2')}
            {' · '}{position.lossProtection.reversalsUsed}/{position.lossProtection.maximumReversals}
            {' · '}{position.lossProtection.oppositeDirection}
            {' @ '}{(position.lossProtection.triggerReturnOnRisk * 100).toFixed(0)}%
          </small>
        )}
        <code>{position.positionId}</code>
      </td>
      <td>{position.quantity}</td>
      <td>{money(position.entryValue)}</td>
      <td>{position.markValue === null ? '—' : money(position.markValue)}</td>
      <td className={pnlClass}>{position.unrealizedPnl === null ? '—' : money(position.unrealizedPnl)}</td>
      <td>{position.maxLoss === null ? '—' : `$${position.maxLoss.toFixed(2)}`}</td>
      <td>{exitPolicy || 'Not published'}</td>
      <td>
        <span className={`manager-action manager-${position.managerAction.toLowerCase().replace('_', '-')}`}>{position.managerAction.replaceAll('_', ' ')}</span>
        <small>{position.exitTrigger?.replaceAll('_', ' ') ?? `${position.policyVersion}${position.returnOnRisk === null ? '' : ` · ${(position.returnOnRisk * 100).toFixed(1)}% RoR`}`}</small>
      </td>
      <td><span className="position-status">{position.status}</span><small>{freshness}</small></td>
      {position.source === 'SIM' && (
        <td>
          <button
            type="button"
            className="position-close-button"
            aria-pressed={closing}
            disabled={!canClose}
            onClick={(event) => {
              event.stopPropagation()
              onClose()
            }}
          >
            Close
          </button>
        </td>
      )}
    </tr>
  )
}
