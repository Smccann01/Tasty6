import type { ContractPairView, OptionReferencePairView, OptionReferenceView } from '../domain/view'

interface StrikeLadderProps {
  pairs: ContractPairView[]
  selectedPairId: string
  onSelect: (pairId: string) => void
  references?: OptionReferenceView[]
  referencePairs?: OptionReferencePairView[]
  selectedReferencePairId?: string
  onReferenceSelect?: (pairId: string) => void
}

const money = (value: number) => `${value >= 0 ? '+' : '−'}$${Math.abs(value).toFixed(2)}`

export function StrikeLadder({
  pairs,
  selectedPairId,
  onSelect,
  references = [],
  referencePairs = [],
  selectedReferencePairId = '',
  onReferenceSelect = () => undefined,
}: StrikeLadderProps) {
  const referenceRows = chainRows(references)
  return (
    <section className="ladder panel" aria-label="Call and put pair intelligence ladder">
      <div className="panel-heading">
        <div><p className="eyebrow">Synchronized call / put comparisons</p><h2>Pair Intelligence</h2></div>
        <span className="side-chip pair">CALL + PUT</span>
      </div>
      <div className="ladder-scroll">
        {pairs.length === 0 && referenceRows.length === 0 && (
          <div className="unavailable-state wide">
            <strong>No option chain recorded for this symbol</strong>
            <span>Strikes are intentionally not synthesized. Capture the symbol's point-in-time chain to enable this view.</span>
          </div>
        )}
        {pairs.length === 0 && referencePairs.length > 0 && (
          <table aria-label="Captured call and put reference pairs">
            <thead><tr><th>Pair</th><th>Call reference</th><th>Put reference</th><th>Expiration</th><th>Authority</th></tr></thead>
            <tbody>
              {referencePairs.map((pair, index) => (
                <tr
                  key={pair.pairId}
                  className={pair.pairId === selectedReferencePairId ? 'selected' : ''}
                  onClick={() => onReferenceSelect(pair.pairId)}
                >
                  <td><button type="button" aria-pressed={pair.pairId === selectedReferencePairId}>{index === 0 ? 'NEAREST' : `PAIR ${index + 1}`}</button></td>
                  <td className="call-value">{pair.call.strike.toFixed(2)} C</td>
                  <td className="put-value">{pair.put.strike.toFixed(2)} P</td>
                  <td>{pair.call.expiration}</td>
                  <td><span className="side-chip reference">CHAIN ONLY</span></td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
        {pairs.length === 0 && referenceRows.length > 0 && referencePairs.length === 0 && (
          <div className="unavailable-state wide">
            <strong>No complete call/put reference pair</strong>
            <span>The captured chain is visible, but both sides are required before pair comparison is enabled.</span>
          </div>
        )}
        {pairs.length > 0 && <table>
          <thead><tr><th>Pair</th><th>Call</th><th>Call target first</th><th>Call EV</th><th>Put</th><th>Put target first</th><th>Put EV</th><th>Best score</th></tr></thead>
          <tbody>
            {pairs.map((pair, index) => (
              <tr
                key={pair.pairId}
                className={pair.pairId === selectedPairId ? 'selected' : ''}
                onClick={() => onSelect(pair.pairId)}
              >
                <td>
                  <button
                    type="button"
                    onClick={() => onSelect(pair.pairId)}
                    aria-pressed={pair.pairId === selectedPairId}
                    aria-label={`Select pair ${pair.call.strike.toFixed(1)} call and ${pair.put.strike.toFixed(1)} put`}
                  >{index === 0 ? 'NEAREST' : `PAIR ${index + 1}`}</button>
                </td>
                <td className="call-value">{pair.call.strike.toFixed(1)} C</td>
                <td>{pair.call.pTargetBeforeStopAfterCost === null ? '—' : `${(pair.call.pTargetBeforeStopAfterCost * 100).toFixed(1)}%`}</td>
                <td className={pair.call.expectedPnl >= 0 ? 'positive' : 'negative'}>{money(pair.call.expectedPnl)}</td>
                <td className="put-value">{pair.put.strike.toFixed(1)} P</td>
                <td>{pair.put.pTargetBeforeStopAfterCost === null ? '—' : `${(pair.put.pTargetBeforeStopAfterCost * 100).toFixed(1)}%`}</td>
                <td className={pair.put.expectedPnl >= 0 ? 'positive' : 'negative'}>{money(pair.put.expectedPnl)}</td>
                <td><span className="score-pill">{Math.max(pair.call.candidateScore, pair.put.candidateScore)}</span></td>
              </tr>
            ))}
          </tbody>
        </table>}
      </div>
    </section>
  )
}

function chainRows(references: OptionReferenceView[]) {
  const rows = new Map<string, { strike: number; expiration: string; call?: OptionReferenceView; put?: OptionReferenceView }>()
  for (const reference of references) {
    const key = `${reference.expiration}:${reference.strike}`
    const row = rows.get(key) ?? { strike: reference.strike, expiration: reference.expiration }
    if (reference.side === 'CALL') row.call = reference
    else row.put = reference
    rows.set(key, row)
  }
  return [...rows.values()].sort((left, right) => left.expiration.localeCompare(right.expiration) || left.strike - right.strike)
}
