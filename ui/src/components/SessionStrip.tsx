import type { PredictiveTradeView } from '../domain/view'

const money = (value: number) => `${value < 0 ? '−' : value > 0 ? '+' : ''}$${Math.abs(value).toFixed(0)}`

export function SessionStrip({ view }: { view: PredictiveTradeView }) {
  const open = view.positions.filter((position) => position.status !== 'CLOSED')
  const exits = open.filter((position) => position.managerAction === 'EXIT_REQUIRED')
  const blocked = open.filter((position) => position.managerAction === 'MANAGEMENT_BLOCKED')
  const marked = open.filter((position) => position.unrealizedPnl !== null)
  const openPnl = marked.reduce((total, position) => total + (position.unrealizedPnl ?? 0), 0)
  const definedRisk = open
    .filter((position) => position.maxLoss !== null)
    .reduce((total, position) => total + (position.maxLoss ?? 0), 0)
  const alert = primaryAlert(view, exits.length, blocked.length)

  return (
    <section className={`session-strip ${alert.tone}`} aria-label="Session and portfolio status">
      <div className="session-stat"><span>Open</span><strong>{open.length}</strong><small>published positions</small></div>
      <div className="session-stat"><span>Open P&amp;L</span><strong className={openPnl > 0 ? 'positive' : openPnl < 0 ? 'negative' : ''}>{marked.length > 0 ? money(openPnl) : '—'}</strong><small>{marked.length}/{open.length} marked</small></div>
      <div className="session-stat"><span>Defined risk</span><strong>{definedRisk > 0 ? money(definedRisk) : '—'}</strong><small>visible position book</small></div>
      <div className="session-stat"><span>Attention</span><strong>{exits.length + blocked.length}</strong><small>{exits.length} exit · {blocked.length} blocked</small></div>
      <div className="session-alert" role="status">
        <i />
        <span><strong>{alert.title}</strong><small>{alert.detail}</small></span>
      </div>
    </section>
  )
}

function primaryAlert(view: PredictiveTradeView, exits: number, blocked: number): { tone: string; title: string; detail: string } {
  if (view.provenance.dataState === 'UNAVAILABLE' || view.operatingContext.connectionState === 'DISCONNECTED') {
    return { tone: 'critical', title: 'Market authority unavailable', detail: 'New decisions are blocked; retained state remains visible.' }
  }
  if (exits > 0) return { tone: 'critical', title: `${exits} position${exits === 1 ? '' : 's'} require exit`, detail: 'Open the position workspace for the authoritative trigger and policy.' }
  if (blocked > 0) return { tone: 'warning', title: `${blocked} position${blocked === 1 ? '' : 's'} management-blocked`, detail: 'Fresh marks or policy evidence are missing; no replacement values are inferred.' }
  // Freshness authority belongs to the backend source-health policy. A quiet
  // underlying can legitimately go more than five seconds without producing a
  // new projection while the source and engine remain healthy.
  if (view.provenance.dataState === 'STALE') {
    return { tone: 'warning', title: 'Evidence is stale', detail: `Latest projection age ${Math.round(view.freshnessMs / 1_000)}s.` }
  }
  return { tone: 'healthy', title: 'Operating normally', detail: `${view.operatingContext.connectionState} · ${view.freshnessMs}ms projection freshness.` }
}
