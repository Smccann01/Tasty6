import { render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { LIVE_ARM_CONFIRMATION, LiveArmControl } from '../src/components/LiveArmControl'
import { authoritativeTestView } from './support/authoritativeView'

afterEach(() => {
  vi.restoreAllMocks()
})

function liveView() {
  const view = structuredClone(authoritativeTestView)
  view.provenance.dataState = 'LIVE_HEALTHY'
  view.liveControl = {
    brokerWriteCapability: 'CONFIRMED_ONLY',
    gatewayState: 'READY',
    armRequired: true,
    armTtlSeconds: 120,
    armEndpoint: '/live/arm',
    gateDecisionId: 'test-gate-decision',
    orderFingerprint: 'a'.repeat(64),
  }
  return view
}

describe('live ARM control', () => {
  it('stays locked when the projection has no broker-write capability', () => {
    render(<LiveArmControl view={structuredClone(authoritativeTestView)} />)

    expect(screen.getByRole('button', { name: 'LIVE LOCKED' })).toBeDisabled()
  })

  it('requires the exact case-sensitive phrase and a server-issued lease', async () => {
    const fetchSpy = vi.spyOn(globalThis, 'fetch').mockResolvedValue({
      ok: true,
      json: async () => ({
        leaseId: 'test-live-arm-lease',
        expiresAt: new Date(Date.now() + 60_000).toISOString(),
      }),
    } as Response)
    const user = userEvent.setup()
    render(<LiveArmControl view={liveView()} />)

    await user.click(screen.getByRole('button', { name: 'ARM LIVE' }))
    const input = screen.getByLabelText('Confirmation phrase')
    const submit = screen.getByRole('button', { name: 'ARM LIVE TRADING' })
    await user.type(input, 'trade-')
    expect(submit).toBeDisabled()
    await user.clear(input)
    await user.type(input, LIVE_ARM_CONFIRMATION)
    expect(submit).toBeEnabled()
    await user.click(submit)

    expect(await screen.findByRole('button', { name: /ARMED \d+s/ })).toBeInTheDocument()
    expect(fetchSpy).toHaveBeenCalledOnce()
    expect(JSON.parse(String(fetchSpy.mock.calls[0][1]?.body))).toMatchObject({
      typedConfirmation: LIVE_ARM_CONFIRMATION,
      gateDecisionId: 'test-gate-decision',
      orderFingerprint: 'a'.repeat(64),
    })
  })

  it('does not arm when the server rejects the request', async () => {
    vi.spyOn(globalThis, 'fetch').mockResolvedValue({ ok: false, status: 409 } as Response)
    const user = userEvent.setup()
    render(<LiveArmControl view={liveView()} />)

    await user.click(screen.getByRole('button', { name: 'ARM LIVE' }))
    await user.type(screen.getByLabelText('Confirmation phrase'), LIVE_ARM_CONFIRMATION)
    await user.click(screen.getByRole('button', { name: 'ARM LIVE TRADING' }))

    expect(await screen.findByRole('alert')).toHaveTextContent('rejected (409)')
    expect(screen.queryByRole('button', { name: /ARMED/ })).not.toBeInTheDocument()
  })
})
