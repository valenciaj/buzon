import { useEffect, useRef, useState, type ReactNode } from 'react'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { useTranslation } from 'react-i18next'
import { api, ApiError, type Mailbox } from '../../lib/api'
import { customFolders, LABEL_COLORS, ROLE_ORDER, snoozeOptions } from '../../lib/mail'
import { Icon } from './Icons'

/** Botón con un menú desplegable. Se cierra al pulsar fuera o con Escape. */
export function Popover({ label, icon, children, align = 'left', compact, labelled, up, active, fromParent }: {
  label: string
  icon: string
  children: (close: () => void) => ReactNode
  align?: 'left' | 'right'
  /** Se abre hacia arriba (para botones al pie de la pantalla). */
  up?: boolean
  /** Resalta el botón (hay algo elegido). */
  active?: boolean
  /** El menú se coloca respecto al contenedor (que debe ser `relative`), no al botón. */
  fromParent?: boolean
  /** Solo el icono (el nombre queda como título y para lectores de pantalla). */
  compact?: boolean
  /** El nombre se ve también en pantallas estrechas. */
  labelled?: boolean
}) {
  const [open, setOpen] = useState(false)
  const ref = useRef<HTMLDivElement>(null)
  useEffect(() => {
    if (!open) return
    const out = (e: MouseEvent) => { if (!ref.current?.contains(e.target as Node)) setOpen(false) }
    const esc = (e: KeyboardEvent) => { if (e.key === 'Escape') { e.stopPropagation(); setOpen(false) } }
    document.addEventListener('mousedown', out)
    document.addEventListener('keydown', esc, true)
    return () => {
      document.removeEventListener('mousedown', out)
      document.removeEventListener('keydown', esc, true)
    }
  }, [open])
  return (
    <div ref={ref} className={fromParent ? '' : 'relative'}>
      <button type="button" className={`btn btn-ghost px-2.5 ${active ? 'text-accent' : ''}`} aria-expanded={open} aria-haspopup="menu" title={label}
        onClick={() => setOpen(!open)}>
        <Icon name={icon} /> <span className={compact ? 'sr-only' : labelled ? '' : 'max-sm:sr-only'}>{label}</span>
      </button>
      {open && (
        <div role="menu" className={`absolute z-20 ${up ? 'bottom-full mb-1' : 'top-full mt-1'} max-h-[60vh] w-64 max-w-[calc(100vw-1.5rem)] overflow-y-auto rounded-lg border border-line bg-surface py-1 shadow-lg ${align === 'right' ? 'right-0' : fromParent ? 'left-3' : 'left-0'}`}>
          {children(() => setOpen(false))}
        </div>
      )}
    </div>
  )
}

/** Poner y quitar etiquetas. `current` son las que ya tienen todos los hilos. */
export function LabelMenu({ current, onChange, compact }: {
  current: string[]
  onChange: (add: string[], remove: string[]) => void
  compact?: boolean
}) {
  const { t } = useTranslation()
  const qc = useQueryClient()
  const labels = useQuery({ queryKey: ['labels'], queryFn: api.labels })
  const [name, setName] = useState('')
  const [error, setError] = useState<string | null>(null)

  async function create() {
    if (!name.trim()) return
    try {
      const color = LABEL_COLORS[(labels.data?.length ?? 0) % LABEL_COLORS.length]
      const l = await api.createLabel(name.trim(), color)
      setName('')
      setError(null)
      qc.invalidateQueries({ queryKey: ['labels'] })
      onChange([l.id], [])
    } catch (e) {
      setError(e instanceof ApiError ? e.message : t('common.error'))
    }
  }

  return (
    <Popover label={t('actions.labels')} icon="tag" compact={compact}>
      {() => (
        <>
          {(labels.data ?? []).map((l) => {
            const on = current.includes(l.id)
            return (
              <button key={l.id} role="menuitemcheckbox" aria-checked={on}
                className="flex w-full items-center gap-2.5 px-3 py-2 text-left hover:bg-surface-2"
                onClick={() => (on ? onChange([], [l.id]) : onChange([l.id], []))}>
                <span className={`grid size-4 shrink-0 place-items-center rounded border ${on ? 'border-accent bg-accent text-on-accent' : 'border-line'}`}>
                  {on && <Icon name="check" className="size-3" />}
                </span>
                <span className="size-2.5 shrink-0 rounded-full" style={{ background: l.color }} />
                <span className="min-w-0 truncate">{l.name}</span>
              </button>
            )
          })}
          <form className="flex gap-1 border-t border-line p-2" onSubmit={(e) => { e.preventDefault(); create() }}>
            <input className="input min-h-9 py-1 text-sm" placeholder={t('actions.newLabel')} aria-label={t('actions.newLabel')}
              value={name} onChange={(e) => setName(e.target.value)} />
            <button className="btn min-h-9 px-2.5 py-1 text-sm" disabled={!name.trim()}>{t('actions.create')}</button>
          </form>
          {error && <p className="px-3 pb-2 text-sm text-crit">{error}</p>}
        </>
      )}
    </Popover>
  )
}

/** Mover a una carpeta concreta (las propias de la cuenta y las especiales). */
export function MoveMenu({ mailboxes, account, onMove, compact }: {
  mailboxes: Mailbox[]
  /** Cuenta de los hilos; sin ella, carpetas de todas. */
  account?: string
  onMove: (m: Mailbox) => void
  compact?: boolean
}) {
  const { t } = useTranslation()
  const mine = mailboxes.filter((m) => !account || m.account_id === account)
  const special = ROLE_ORDER.flatMap((r) => (r === 'sent' || r === 'drafts' ? [] : mine.filter((m) => m.role === r)))
  const list = [...special, ...customFolders(mailboxes, account)]
  return (
    <Popover label={t('actions.moveTo')} icon="folder" compact={compact}>
      {(close) => list.map((m) => (
        <button key={m.id} role="menuitem" className="flex w-full items-center gap-2.5 px-3 py-2 text-left hover:bg-surface-2"
          onClick={() => { close(); onMove(m) }}>
          <Icon name={m.role ?? 'folder'} className="shrink-0 text-muted" />
          <span className="min-w-0 truncate">{m.role ? t(`mail.roles.${m.role}`) : m.name}</span>
        </button>
      ))}
    </Popover>
  )
}

/** Posponer: el hilo desaparece y vuelve arriba en la fecha elegida. */
export function SnoozeMenu({ snoozed, onSnooze, compact }: {
  /** Ya está pospuesto: se ofrece quitarlo. */
  snoozed?: boolean
  /** Segundos Unix; 0 quita lo pospuesto. */
  onSnooze: (until: number) => void
  compact?: boolean
}) {
  const { t, i18n } = useTranslation()
  const [pick, setPick] = useState('')
  const fmt = (d: Date) => d.toLocaleString(i18n.language, { weekday: 'short', hour: '2-digit', minute: '2-digit' })
  return (
    <Popover label={t('flow.snooze')} icon="clock" compact={compact}>
      {(close) => (
        <>
          {snoozeOptions().map((o) => (
            <button key={o.key} role="menuitem" className="flex w-full items-center justify-between gap-3 px-3 py-2 text-left hover:bg-surface-2"
              onClick={() => { close(); onSnooze(Math.floor(o.at.getTime() / 1000)) }}>
              <span>{t(`flow.snoozeOptions.${o.key}`)}</span>
              <span className="text-sm text-muted">{fmt(o.at)}</span>
            </button>
          ))}
          <form className="flex gap-1 border-t border-line p-2"
            onSubmit={(e) => {
              e.preventDefault()
              const at = new Date(pick).getTime()
              if (!Number.isFinite(at) || at <= Date.now()) return
              close()
              onSnooze(Math.floor(at / 1000))
            }}>
            <input type="datetime-local" className="input min-h-9 min-w-0 flex-1 py-1 text-sm" aria-label={t('flow.snoozeOptions.pick')}
              value={pick} onChange={(e) => setPick(e.target.value)} />
            <button className="btn min-h-9 px-2.5 py-1 text-sm" disabled={!pick}>OK</button>
          </form>
          {snoozed && (
            <button role="menuitem" className="w-full border-t border-line px-3 py-2 text-left hover:bg-surface-2"
              onClick={() => { close(); onSnooze(0) }}>
              {t('flow.unsnooze')}
            </button>
          )}
        </>
      )}
    </Popover>
  )
}
