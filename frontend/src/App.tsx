import { useEffect, useState, type ReactNode } from 'react'
import './features.css'
import Products from './Products'
import Recipes from './Recipes'
import Shopping from './Shopping'
import Community from './Community'
import Config from './Config'
import { NoticeGate } from './Notice'
import { hasAccepted, useNotice } from './noticeState'
import { initStore, purgeOldChecked } from './store'

type TabId = 'recetas' | 'lista' | 'comunidad' | 'productos' | 'config'

const icon = (children: ReactNode) => (
  <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    {children}
  </svg>
)

const tabs: { id: TabId; label: string; title: string; icon: ReactNode }[] = [
  {
    id: 'recetas',
    label: 'Recetas',
    title: 'Recetas',
    icon: icon(<><path d="M6 13.9V9a6 6 0 0 1 12 0v4.9" /><path d="M6 14h12v6H6z" /></>),
  },
  {
    id: 'lista',
    label: 'Lista',
    title: 'Lista de compras',
    icon: icon(<><circle cx="9" cy="20" r="1" /><circle cx="18" cy="20" r="1" /><path d="M2 3h3l2.7 12.4a2 2 0 0 0 2 1.6h7.7a2 2 0 0 0 2-1.5L21 8H6" /></>),
  },
  {
    id: 'comunidad',
    label: 'Comunidad',
    title: 'Comunidad',
    icon: icon(<><circle cx="9" cy="8" r="3.5" /><path d="M2.5 20a6.5 6.5 0 0 1 13 0" /><circle cx="17" cy="9" r="2.5" /><path d="M17 14.5a5 5 0 0 1 4.5 5" /></>),
  },
  {
    id: 'productos',
    label: 'Productos',
    title: 'Productos',
    icon: icon(<><path d="M21 8 12 3 3 8v8l9 5 9-5z" /><path d="m3 8 9 5 9-5M12 13v8" /></>),
  },
  {
    id: 'config',
    label: 'Config',
    title: 'Configuración',
    icon: icon(<><circle cx="12" cy="12" r="3" /><path d="M19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.5 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1.1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.8.3H9a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.8V9a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1z" /></>),
  },
]

function App() {
  const [active, setActive] = useState<TabId>('recetas')
  const current = tabs.find((t) => t.id === active)!

  useEffect(() => {
    initStore()
    // Ask the system not to evict our data when the device is short on space.
    navigator.storage?.persist?.().catch(() => {})
    const onVisible = () => document.visibilityState === 'visible' && purgeOldChecked()
    document.addEventListener('visibilitychange', onVisible)
    return () => document.removeEventListener('visibilitychange', onVisible)
  }, [])

  const accepted = hasAccepted(useNotice())

  return (
    <>
      <NoticeGate />
      {/* Until the notice is accepted, nothing behind it can be reached, not even by keyboard. */}
      <div className="app" inert={!accepted}>
      <header className="app-header">
        <h1>{current.title}</h1>
      </header>

      <main className="app-main">
        {active === 'recetas' && <Recipes onOpenList={() => setActive('lista')} />}
        {active === 'lista' && <Shopping />}
        {active === 'comunidad' && <Community onOpenMyRecipes={() => setActive('recetas')} />}
        {active === 'productos' && <Products />}
        {active === 'config' && <Config />}
      </main>

      <nav className="app-nav" aria-label="Secciones">
        {tabs.map((t) =>
          t.id === 'comunidad' ? (
            <button
              key={t.id}
              className="nav-center"
              aria-label={t.label}
              aria-current={t.id === active ? 'page' : undefined}
              onClick={() => setActive(t.id)}
            >
              <span className="nav-circle" aria-hidden="true">
                {t.icon}
                {t.label}
              </span>
            </button>
          ) : (
            <button
              key={t.id}
              className="nav-item"
              aria-current={t.id === active ? 'page' : undefined}
              onClick={() => setActive(t.id)}
            >
              {t.icon}
              {t.label}
            </button>
          ),
        )}
      </nav>
      </div>
    </>
  )
}

export default App
