import type {
  BrokerEnvironment,
  ExecutionMode,
  MarketHours,
  OperatingContextSelection,
  OperatingContextView,
} from '../domain/view'

interface OperatingContextControlProps {
  active: OperatingContextView
  requested: OperatingContextSelection | null
  onRequest: (selection: OperatingContextSelection) => void
  onReset: () => void
}

export function OperatingContextControl({ active, requested, onRequest, onReset }: OperatingContextControlProps) {
  const selection = requested ?? active
  const pending = selection.marketHours !== active.marketHours
    || selection.executionMode !== active.executionMode
    || selection.brokerEnvironment !== active.brokerEnvironment
  const request = (change: Partial<OperatingContextSelection>) => onRequest({ ...selection, ...change })
  const connectionLabel = {
    CONNECTED: 'CONNECTED',
    RECONNECTING: 'RECONNECTING',
    DISCONNECTED: 'DISCONNECTED',
    REPLAY: 'REPLAY READY',
  }[active.connectionState]
  const latency = active.latencyMs === null ? 'latency n/a' : `${active.latencyMs.toFixed(0)} ms`
  const followsProducer = active.connectionState === 'DISCONNECTED'

  return (
    <div className="operating-context" aria-label="Operating context controls">
      <ContextSelect<MarketHours>
        label="View session"
        ariaLabel="Market hours"
        value={selection.marketHours}
        options={[['NORMAL', 'Normal hours'], ['EXTENDED', 'Extended hours']]}
        onChange={(marketHours) => request({ marketHours })}
        disabled={followsProducer}
        title={followsProducer ? 'Hours follow the live producer. Reconnect to request a different session.' : undefined}
      />
      <ContextSelect<ExecutionMode>
        label="View book"
        ariaLabel="Execution mode"
        value={selection.executionMode}
        options={[['SIM', 'SIM'], ['LIVE', 'LIVE']]}
        onChange={(executionMode) => request({ executionMode })}
        alert={selection.executionMode === 'LIVE'}
        disabled={followsProducer}
      />
      <ContextSelect<BrokerEnvironment>
        label="Evidence"
        ariaLabel="Broker environment"
        value={selection.brokerEnvironment}
        options={[['PROD', 'PROD'], ['CERT', 'CERT']]}
        onChange={(brokerEnvironment) => request({ brokerEnvironment })}
        disabled={followsProducer}
      />
      <div className={`connection-state connection-${active.connectionState.toLowerCase()}`} role="status">
        <i />
        <span><strong>{connectionLabel}</strong><small>{latency}</small></span>
      </div>
      {pending && (
        <button type="button" className={`context-pending${selection.executionMode === 'LIVE' ? ' live' : ''}`} onClick={onReset} title="The active backend has not confirmed this requested context. Click to reset.">
          <strong>{selection.executionMode === 'LIVE' ? 'LIVE REQUESTED · LOCKED' : 'SWITCH REQUESTED'}</strong>
          <small>active {active.marketHours} · {active.executionMode} · {active.brokerEnvironment} · reset</small>
        </button>
      )}
    </div>
  )
}

function ContextSelect<T extends string>({
  label,
  ariaLabel,
  value,
  options,
  onChange,
  alert = false,
  disabled = false,
  title,
}: {
  label: string
  ariaLabel: string
  value: T
  options: [T, string][]
  onChange: (value: T) => void
  alert?: boolean
  disabled?: boolean
  title?: string
}) {
  return (
    <label className={`context-select${alert ? ' alert' : ''}${disabled ? ' disabled' : ''}`} title={title}>
      <span>{label}</span>
      <select aria-label={ariaLabel} value={value} disabled={disabled} onChange={(event) => onChange(event.target.value as T)}>
        {options.map(([option, display]) => <option key={option} value={option}>{display}</option>)}
      </select>
    </label>
  )
}
