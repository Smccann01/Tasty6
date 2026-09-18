import { useState } from 'react'
import type { ReactNode } from 'react'

export interface WorkspaceDockTab {
  id: string
  label: string
  count?: number
  content: ReactNode
}

export function WorkspaceDock({ tabs }: { tabs: WorkspaceDockTab[] }) {
  const [selectedId, setSelectedId] = useState(tabs[0]?.id ?? '')
  const selected = tabs.find((tab) => tab.id === selectedId) ?? tabs[0]

  if (!selected) return null

  return (
    <section className="workspace-dock" aria-label="Market analysis workspace">
      <div className="workspace-dock-tabs" role="tablist" aria-label="Market analysis sections">
        {tabs.map((tab) => (
          <button
            key={tab.id}
            type="button"
            role="tab"
            id={`workspace-tab-${tab.id}`}
            aria-controls={`workspace-panel-${tab.id}`}
            aria-selected={selected.id === tab.id}
            className={selected.id === tab.id ? 'active' : ''}
            onClick={() => setSelectedId(tab.id)}
          >
            {tab.label}
            {tab.count !== undefined && <span>{tab.count}</span>}
          </button>
        ))}
      </div>
      {tabs.map((tab) => (
        <div
          key={tab.id}
          className={`workspace-dock-content dock-${tab.id.toLowerCase()}`}
          role="tabpanel"
          id={`workspace-panel-${tab.id}`}
          aria-labelledby={`workspace-tab-${tab.id}`}
          hidden={selected.id !== tab.id}
        >
          {tab.content}
        </div>
      ))}
    </section>
  )
}
