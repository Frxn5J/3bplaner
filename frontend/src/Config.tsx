import { type ReactNode, useEffect, useId, useState } from 'react'
import { backupFileName, buildBackup, restoreBackup } from './backup'
import { countDemoRecipes, demoEnabled, loadDemoRecipes, removeDemoRecipes } from './demo'
import { NoticeSheet } from './Notice'
import Sheet from './Sheet'
import { DEFAULTS, type Settings, updateSettings, useSettings } from './settings'
import { replaceAllData, startNewWeek, useStore } from './store'

const icon = (children: ReactNode) => (
  <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    {children}
  </svg>
)

const ICONS = {
  download: icon(<><path d="M12 3v12m0 0 4-4m-4 4-4-4" /><path d="M4 17v3h16v-3" /></>),
  upload: icon(<><path d="M12 15V3m0 0 4 4m-4-4L8 7" /><path d="M4 17v3h16v-3" /></>),
  week: icon(<><rect x="3" y="5" width="18" height="16" rx="2" /><path d="M3 10h18M8 3v4m8-4v4" /></>),
  clock: icon(<><circle cx="12" cy="12" r="9" /><path d="M12 7v5l3 2" /></>),
  help: icon(<><circle cx="12" cy="12" r="9" /><path d="M9.5 9a2.5 2.5 0 1 1 3.5 2.3c-.7.4-1 1-1 1.7M12 17h.01" /></>),
  sun: icon(<><circle cx="12" cy="12" r="4" /><path d="M12 2v2m0 16v2M2 12h2m16 0h2M5 5l1.5 1.5m11 11L19 19M5 19l1.5-1.5m11-11L19 5" /></>),
  text: icon(<path d="M4 7V5h16v2M12 5v14m-3 0h6" />),
  box: icon(<><path d="M21 8 12 3 3 8v8l9 5 9-5z" /><path d="m3 8 9 5 9-5M12 13v8" /></>),
  refresh: icon(<><path d="M20 12a8 8 0 1 1-2.3-5.7" /><path d="M20 4v5h-5" /></>),
  shield: icon(<path d="M12 3 5 6v6c0 4.5 3 7.5 7 9 4-1.5 7-4.5 7-9V6z" />),
  disk: icon(<><ellipse cx="12" cy="6" rx="8" ry="3" /><path d="M4 6v6c0 1.7 3.6 3 8 3s8-1.3 8-3V6M4 12v6c0 1.7 3.6 3 8 3s8-1.3 8-3v-6" /></>),
  trash: icon(<><path d="M4 7h16M10 11v6m4-6v6" /><path d="m6 7 1 13h10l1-13M9 7V4h6v3" /></>),
}

const Chevron = () => (
  <svg className="row-chev" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.5" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <path d="m9 6 6 6-6 6" />
  </svg>
)

type RowProps = {
  icon: ReactNode
  title: string
  sub?: string
  value?: string
  danger?: boolean
  disabled?: boolean
  onClick?: () => void
  /** Renders a <label>, so tapping anywhere on the row reaches the control inside. */
  label?: boolean
  children?: ReactNode
}

function Row({ icon, title, sub, value, danger, disabled, onClick, label, children }: RowProps) {
  const className = ['row', danger && 'row-danger', onClick && 'row-tap'].filter(Boolean).join(' ')
  const body = (
    <>
      <span className="row-ico">{icon}</span>
      <span className="row-text">
        <span className="row-title">{title}</span>
        {sub && <small>{sub}</small>}
      </span>
      {value && <span className="row-value">{value}</span>}
      {children}
      {onClick && <Chevron />}
    </>
  )
  if (onClick) {
    return (
      <button className={className} onClick={onClick} disabled={disabled}>
        {body}
      </button>
    )
  }
  return label ? <label className={className}>{body}</label> : <div className={className}>{body}</div>
}

function Group({ title, note, children }: { title: string; note?: string; children: ReactNode }) {
  return (
    <section className="group">
      <h3 className="group-cap">{title}</h3>
      <div className="card">{children}</div>
      {note && <p className="group-note">{note}</p>}
    </section>
  )
}

function Segmented<T extends string>({
  label,
  icon,
  value,
  options,
  onChange,
}: {
  label: string
  icon: ReactNode
  value: T
  options: { value: T; text: string }[]
  onChange: (v: T) => void
}) {
  const labelId = useId()
  return (
    <div className="row row-stack">
      <span className="row-head">
        <span className="row-ico">{icon}</span>
        <span className="row-title" id={labelId}>
          {label}
        </span>
      </span>
      <div className="seg seg-3" role="radiogroup" aria-labelledby={labelId}>
        {options.map((o) => (
          <button key={o.value} role="radio" aria-checked={value === o.value} onClick={() => onChange(o.value)}>
            {o.text}
          </button>
        ))}
      </div>
    </div>
  )
}

// ---- backup ----------------------------------------------------------------

function Backup() {
  const [message, setMessage] = useState<{ text: string; error: boolean } | null>(null)
  const [busy, setBusy] = useState(false)

  const exportData = async () => {
    setBusy(true)
    try {
      const blob = await buildBackup()
      const file = new File([blob], backupFileName(), { type: 'application/json' })
      if (navigator.canShare?.({ files: [file] })) {
        await navigator.share({ files: [file], title: 'Respaldo de 3bPlaner' })
      } else {
        const url = URL.createObjectURL(blob)
        const a = document.createElement('a')
        a.href = url
        a.download = file.name
        a.click()
        setTimeout(() => URL.revokeObjectURL(url), 10_000)
      }
      setMessage({ text: 'Respaldo listo. Guárdalo en un lugar seguro.', error: false })
    } catch (e) {
      // The user closing the share sheet is not an error.
      if (!(e instanceof DOMException && e.name === 'AbortError')) {
        setMessage({ text: 'No se pudo crear el respaldo.', error: true })
      }
    } finally {
      setBusy(false)
    }
  }

  const importData = async (file: File | undefined) => {
    if (!file) return
    if (!window.confirm('Esto reemplazará tus recetas, tu lista y tus ajustes actuales por los del respaldo. ¿Continuar?')) return
    setBusy(true)
    try {
      const result = await restoreBackup(file)
      setMessage(
        result.ok
          ? { text: `Respaldo restaurado: ${result.recipes} recetas y ${result.items} artículos en la lista.`, error: false }
          : { text: result.reason, error: true },
      )
    } catch {
      setMessage({ text: 'No se pudo restaurar el respaldo. No se cambió nada.', error: true })
    } finally {
      setBusy(false)
    }
  }

  return (
    <Group title="Respaldo" note="Tus recetas, fotos y lista viven solo en este dispositivo.">
      <Row icon={ICONS.download} title="Exportar respaldo" sub="Guárdalo en un archivo" disabled={busy} onClick={exportData} />
      <Row icon={ICONS.upload} title="Importar respaldo" sub="Restaura desde un archivo" label>
        <input
          className="row-overlay"
          type="file"
          accept="application/json,.json"
          disabled={busy}
          aria-label="Importar respaldo"
          onChange={(e) => {
            importData(e.target.files?.[0])
            e.target.value = ''
          }}
        />
        <Chevron />
      </Row>
      {message && (
        <p className={message.error ? 'row-msg row-msg-error' : 'row-msg'} role="status">
          {message.text}
        </p>
      )}
    </Group>
  )
}

// ---- sample data -----------------------------------------------------------

function Demo() {
  const { recipes } = useStore()
  const count = countDemoRecipes(recipes)
  const [message, setMessage] = useState<string | null>(null)

  return (
    <Group
      title="Datos de ejemplo"
      note="Solo se ve mientras se desarrolla. Agrega recetas y una lista de compras de ejemplo para ver la app con contenido; se pueden quitar cuando quieras."
    >
      <Row
        icon={ICONS.box}
        title="Cargar recetas de ejemplo"
        sub="Recetas con pasos, dos en la semana y su lista"
        onClick={() => {
          const added = loadDemoRecipes()
          setMessage(added > 0 ? `Se agregaron ${added} recetas de ejemplo.` : 'Las recetas de ejemplo ya están cargadas.')
        }}
      />
      <Row
        icon={ICONS.trash}
        title="Quitar los datos de ejemplo"
        sub={count > 0 ? `${count} recetas de ejemplo` : 'No hay ninguna'}
        danger
        disabled={count === 0}
        onClick={() => {
          const removed = removeDemoRecipes()
          setMessage(`Se quitaron ${removed} recetas de ejemplo y lo que pusieron en la lista.`)
        }}
      />
      {message && (
        <p className="row-msg" role="status">
          {message}
        </p>
      )}
    </Group>
  )
}

// ---- new week --------------------------------------------------------------

function NewWeek() {
  const { recipes } = useStore()
  const weekly = recipes.filter((r) => r.weekly).length
  const [open, setOpen] = useState(false)
  const [clearBought, setClearBought] = useState(true)
  const [done, setDone] = useState(false)

  return (
    <Group title="Semana">
      <Row
        icon={ICONS.week}
        title="Empezar nueva semana"
        sub={weekly === 0 ? 'No hay recetas en la semana' : 'Vacía "De la semana"; tus recetas no se borran'}
        value={weekly === 0 ? undefined : String(weekly)}
        disabled={weekly === 0}
        onClick={() => {
          setDone(false)
          setOpen(true)
        }}
      />
      {done && (
        <p className="row-msg" role="status">
          Listo, la semana está vacía.
        </p>
      )}
      {open && (
        <Sheet
          compact
          title="Empezar nueva semana"
          onClose={() => setOpen(false)}
          footer={
            <button
              className="btn-primary"
              onClick={() => {
                startNewWeek(clearBought)
                setOpen(false)
                setDone(true)
              }}
            >
              Empezar nueva semana
            </button>
          }
        >
          <p className="hint-left">
            {weekly} {weekly === 1 ? 'receta saldrá' : 'recetas saldrán'} de "De la semana". Seguirán en Todas.
          </p>
          <label className="choice-row">
            <input type="checkbox" checked={clearBought} onChange={(e) => setClearBought(e.target.checked)} />
            <span>También quitar de la lista los artículos ya comprados</span>
          </label>
        </Sheet>
      )}
    </Group>
  )
}

// ---- list + appearance -----------------------------------------------------

const AUTO_CLEAR_LABEL: Record<Settings['autoClearDays'], string> = {
  0: 'Nunca',
  1: 'A 1 día',
  3: 'A 3 días',
  7: 'A 7 días',
}

function ListSettings({ s }: { s: Settings }) {
  return (
    <Group title="Lista de compras">
      <Row icon={ICONS.clock} title="Quitar comprados solos" value={AUTO_CLEAR_LABEL[s.autoClearDays]} label>
        <select
          className="row-overlay"
          value={s.autoClearDays}
          aria-label="Quitar comprados solos"
          onChange={(e) => updateSettings({ autoClearDays: Number(e.target.value) as Settings['autoClearDays'] })}
        >
          <option value={0}>Nunca</option>
          <option value={1}>A 1 día</option>
          <option value={3}>A 3 días</option>
          <option value={7}>A 7 días</option>
        </select>
        <Chevron />
      </Row>
      <Row icon={ICONS.help} title="Preguntar antes de quitar" sub="Pide confirmación al quitar un artículo" label>
        <input
          className="switch"
          type="checkbox"
          role="switch"
          checked={s.confirmRemove}
          onChange={(e) => updateSettings({ confirmRemove: e.target.checked })}
        />
      </Row>
    </Group>
  )
}

function Appearance({ s }: { s: Settings }) {
  return (
    <Group title="Apariencia">
      <Segmented
        label="Tema"
        icon={ICONS.sun}
        value={s.theme}
        options={[
          { value: 'auto', text: 'Automático' },
          { value: 'light', text: 'Claro' },
          { value: 'dark', text: 'Oscuro' },
        ]}
        onChange={(theme) => updateSettings({ theme })}
      />
      <Segmented
        label="Tamaño de letra"
        icon={ICONS.text}
        value={s.textSize}
        options={[
          { value: 'normal', text: 'Normal' },
          { value: 'large', text: 'Grande' },
          { value: 'xlarge', text: 'Muy grande' },
        ]}
        onChange={(textSize) => updateSettings({ textSize })}
      />
    </Group>
  )
}

// ---- catalog ---------------------------------------------------------------

type Status = {
  active_products: number
  last_run: { status: string; finished_at: string | null; products_new: number | null; error: string | null } | null
}

function ago(iso: string): string {
  const minutes = Math.round((Date.parse(iso) - Date.now()) / 60000)
  const rtf = new Intl.RelativeTimeFormat('es', { numeric: 'auto' })
  if (Math.abs(minutes) < 60) return rtf.format(minutes, 'minute')
  if (Math.abs(minutes) < 60 * 24) return rtf.format(Math.round(minutes / 60), 'hour')
  return rtf.format(Math.round(minutes / 60 / 24), 'day')
}

function Catalog() {
  const [status, setStatus] = useState<Status | null>(null)
  const [failed, setFailed] = useState(false)

  useEffect(() => {
    const ctrl = new AbortController()
    fetch('/api/status', { signal: ctrl.signal })
      .then((r) => (r.ok ? (r.json() as Promise<Status>) : Promise.reject(new Error())))
      .then(setStatus)
      .catch((e) => e.name !== 'AbortError' && setFailed(true))
    return () => ctrl.abort()
  }, [])

  const run = status?.last_run
  return (
    <Group title="Catálogo" note="Se actualiza solo cada 3 horas.">
      {failed && (
        <Row icon={ICONS.box} title="Productos disponibles" value="Sin conexión" />
      )}
      {!failed && !status && <Row icon={ICONS.box} title="Productos disponibles" value="Consultando…" />}
      {status && (
        <>
          <Row icon={ICONS.box} title="Productos disponibles" value={String(status.active_products)} />
          <Row
            icon={ICONS.refresh}
            title="Última actualización"
            value={run?.status === 'running' ? 'Actualizando…' : run?.finished_at ? ago(run.finished_at) : 'Pendiente'}
            sub={run?.status === 'failed' ? 'La última falló; se muestran los productos anteriores' : undefined}
          />
        </>
      )}
    </Group>
  )
}

// ---- data on the device ----------------------------------------------------

const formatBytes = (n: number) =>
  n < 1024 * 1024 ? `${Math.max(1, Math.round(n / 1024))} KB` : `${(n / 1024 / 1024).toFixed(1)} MB`

const WORD = 'BORRAR'

function WipeSheet({ onClose, onDone }: { onClose: () => void; onDone: () => void }) {
  const [text, setText] = useState('')
  const ok = text.trim().toUpperCase() === WORD
  return (
    <Sheet
      compact
      title="Borrar todos mis datos"
      onClose={onClose}
      footer={
        <button
          className="btn-primary"
          disabled={!ok}
          onClick={() => {
            replaceAllData([], [])
            updateSettings(DEFAULTS)
            onDone()
          }}
        >
          Borrar todo
        </button>
      }
    >
      <p className="hint-left">
        Se borrarán tus recetas, fotos, lista de compras y ajustes de este dispositivo. No se puede deshacer. Si no tienes un respaldo, exporta uno primero.
      </p>
      <label className="field">
        <span>Escribe {WORD} para confirmar</span>
        <input className="search" value={text} onChange={(e) => setText(e.target.value)} autoCapitalize="characters" />
      </label>
    </Sheet>
  )
}

function MyData() {
  const [persisted, setPersisted] = useState<boolean | null>(null)
  const [used, setUsed] = useState<number | null>(null)
  const [wiping, setWiping] = useState(false)

  const refresh = () => {
    navigator.storage?.persisted?.().then(setPersisted).catch(() => setPersisted(null))
    navigator.storage?.estimate?.().then((e) => setUsed(e.usage ?? null)).catch(() => setUsed(null))
  }
  useEffect(refresh, [])

  const protect = async () => {
    try {
      await navigator.storage?.persist?.()
    } finally {
      refresh()
    }
  }

  return (
    <Group title="Mis datos">
      {persisted === false ? (
        <Row
          icon={ICONS.shield}
          title="Proteger mis datos"
          sub="Podrían borrarse si el dispositivo se queda sin espacio"
          onClick={protect}
        />
      ) : (
        <Row
          icon={ICONS.shield}
          title="Protección contra borrado"
          value={persisted === null ? 'No disponible' : 'Activa'}
        />
      )}
      {used !== null && <Row icon={ICONS.disk} title="Espacio usado" value={formatBytes(used)} />}
      <Row icon={ICONS.trash} title="Borrar todos mis datos" danger onClick={() => setWiping(true)} />
      {wiping && (
        <WipeSheet
          onClose={() => setWiping(false)}
          onDone={() => {
            setWiping(false)
            refresh()
          }}
        />
      )}
    </Group>
  )
}

// ---- about ------------------------------------------------------------------

function About() {
  const [open, setOpen] = useState(false)
  return (
    <Group title="Acerca de">
      <Row
        icon={ICONS.help}
        title="Aviso de independencia"
        sub="Qué es esta app y qué no es"
        onClick={() => setOpen(true)}
      />
      {open && <NoticeSheet onClose={() => setOpen(false)} />}
    </Group>
  )
}

export default function Config() {
  const settings = useSettings()
  return (
    <div className="config">
      <Backup />
      <NewWeek />
      <ListSettings s={settings} />
      <Appearance s={settings} />
      <Catalog />
      <MyData />
      <About />
      {demoEnabled && <Demo />}
    </div>
  )
}
