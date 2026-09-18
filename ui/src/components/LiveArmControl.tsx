import { useEffect, useMemo, useState } from 'react'
import type { FormEvent } from 'react'
import type { PredictiveTradeView } from '../domain/view'

export const LIVE_ARM_CONFIRMATION = 'Trade-'

interface ArmLeaseResponse {
  leaseId: string
  expiresAt: string
}

export function LiveArmControl({ view }: { view: PredictiveTradeView }) {
  const [open, setOpen] = useState(false)
  const [confirmation, setConfirmation] = useState('')
  const [lease, setLease] = useState<ArmLeaseResponse | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [now, setNow] = useState(() => Date.now())
  const endpoint = useMemo(() => sameOriginEndpoint(view.liveControl.armEndpoint), [view.liveControl.armEndpoint])
  const canRequestArm = view.provenance.dataState === 'LIVE_HEALTHY'
    && view.liveControl.brokerWriteCapability === 'CONFIRMED_ONLY'
    && view.liveControl.gatewayState === 'READY'
    && endpoint !== null
    && view.liveControl.gateDecisionId !== null
    && view.liveControl.orderFingerprint !== null
  const expiresAt = lease ? Date.parse(lease.expiresAt) : 0
  const armed = lease !== null && Number.isFinite(expiresAt) && expiresAt > now && canRequestArm
  const secondsRemaining = armed ? Math.max(0, Math.ceil((expiresAt - now) / 1_000)) : 0

  useEffect(() => {
    if (!armed) return
    const timer = window.setInterval(() => setNow(Date.now()), 250)
    return () => window.clearInterval(timer)
  }, [armed])

  const submit = async (event: FormEvent) => {
    event.preventDefault()
    if (!canRequestArm || confirmation !== LIVE_ARM_CONFIRMATION || endpoint === null) return
    setError(null)
    try {
      const response = await fetch(endpoint, {
        method: 'POST',
        credentials: 'same-origin',
        cache: 'no-store',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          typedConfirmation: confirmation,
          snapshotId: view.snapshotId,
          predictionId: view.predictionId,
          gateDecisionId: view.liveControl.gateDecisionId,
          orderFingerprint: view.liveControl.orderFingerprint,
        }),
      })
      if (!response.ok) throw new Error(`Live ARM request rejected (${response.status})`)
      const candidate: unknown = await response.json()
      const accepted = parseLease(candidate, view.liveControl.armTtlSeconds)
      if (!accepted) throw new Error('Live ARM response failed its runtime contract')
      setNow(Date.now())
      setLease(accepted)
      setConfirmation('')
      setOpen(false)
    } catch (reason: unknown) {
      setLease(null)
      setError(reason instanceof Error ? reason.message : 'Live ARM request failed')
    }
  }

  const disarm = async () => {
    const issuedLease = lease
    setLease(null)
    setOpen(false)
    setConfirmation('')
    setError(null)
    if (issuedLease === null || endpoint === null) return
    try {
      await fetch(endpoint, {
        method: 'DELETE',
        credentials: 'same-origin',
        cache: 'no-store',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ leaseId: issuedLease.leaseId }),
      })
    } catch {
      // Local authority is cleared immediately; the server lease still expires within its TTL.
    }
  }

  return (
    <div className="live-arm-control">
      <button
        type="button"
        className={`live-arm-button${armed ? ' armed' : ''}`}
        disabled={!canRequestArm && !armed}
        onClick={() => setOpen(true)}
        title={canRequestArm ? 'Open live ARM confirmation' : 'Live broker gateway is locked'}
      >
        {armed ? `ARMED ${secondsRemaining}s` : canRequestArm ? 'ARM LIVE' : 'LIVE LOCKED'}
      </button>
      {open && (
        <div className="arm-backdrop" role="presentation" onMouseDown={(event) => {
          if (event.target === event.currentTarget) setOpen(false)
        }}>
          <section className="arm-dialog panel" role="dialog" aria-modal="true" aria-labelledby="arm-title">
            <p className="eyebrow">Money-moving safeguard</p>
            <h2 id="arm-title">ARM live trading</h2>
            {armed ? (
              <>
                <p>One server-issued authorization is armed for this exact order intent. It expires in {secondsRemaining} seconds and is consumed by one submission attempt.</p>
                <div className="arm-actions">
                  <button type="button" className="arm-cancel" onClick={() => setOpen(false)}>Keep armed</button>
                  <button type="button" className="arm-disarm" onClick={() => { void disarm() }}>Disarm now</button>
                </div>
              </>
            ) : (
              <form onSubmit={(event) => { void submit(event) }}>
                <p>Type <code>{LIVE_ARM_CONFIRMATION}</code> exactly. This does not place an order. A separate ticket confirmation, dry run, and independent risk check are still required.</p>
                <label htmlFor="live-arm-confirmation">Confirmation phrase</label>
                <input
                  id="live-arm-confirmation"
                  autoComplete="off"
                  autoCapitalize="off"
                  spellCheck={false}
                  value={confirmation}
                  onPaste={(event) => event.preventDefault()}
                  onChange={(event) => setConfirmation(event.target.value)}
                  autoFocus
                />
                {error && <p className="arm-error" role="alert">{error}</p>}
                <div className="arm-actions">
                  <button type="button" className="arm-cancel" onClick={() => setOpen(false)}>Cancel</button>
                  <button type="submit" className="arm-confirm" disabled={confirmation !== LIVE_ARM_CONFIRMATION}>ARM LIVE TRADING</button>
                </div>
              </form>
            )}
          </section>
        </div>
      )}
    </div>
  )
}

function sameOriginEndpoint(value: string | null): string | null {
  if (value === null) return null
  try {
    const endpoint = new URL(value, window.location.href)
    return endpoint.origin === window.location.origin ? endpoint.toString() : null
  } catch {
    return null
  }
}

function parseLease(value: unknown, maximumSeconds: number): ArmLeaseResponse | null {
  if (typeof value !== 'object' || value === null) return null
  const lease = value as Partial<ArmLeaseResponse>
  if (typeof lease.leaseId !== 'string' || lease.leaseId.trim().length === 0 || typeof lease.expiresAt !== 'string') return null
  const expiresAt = Date.parse(lease.expiresAt)
  const now = Date.now()
  if (!Number.isFinite(expiresAt) || expiresAt <= now || expiresAt > now + maximumSeconds * 1_000 + 1_000) return null
  return { leaseId: lease.leaseId, expiresAt: lease.expiresAt }
}
