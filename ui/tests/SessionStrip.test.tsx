import { render, screen } from '@testing-library/react'
import { describe, expect, it } from 'vitest'
import { SessionStrip } from '../src/components/SessionStrip'
import { authoritativeConnectedSimTestView } from './support/authoritativeView'

describe('SessionStrip', () => {
  it('uses authoritative source health instead of inventing a five-second stale threshold', () => {
    const view = authoritativeConnectedSimTestView()
    view.provenance.dataState = 'HYBRID_READ_ONLY'
    view.freshnessMs = 6_000

    render(<SessionStrip view={view} />)

    expect(screen.getByText('Operating normally')).toBeInTheDocument()
    expect(screen.queryByText('Evidence is stale')).not.toBeInTheDocument()
  })

  it('warns when the authoritative projection declares itself stale', () => {
    const view = authoritativeConnectedSimTestView()
    view.provenance.dataState = 'STALE'
    view.freshnessMs = 6_000

    render(<SessionStrip view={view} />)

    expect(screen.getByText('Evidence is stale')).toBeInTheDocument()
  })
})
