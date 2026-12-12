import { useId, useState, type InputHTMLAttributes, type ReactNode } from 'react'
import { useTranslation } from 'react-i18next'
import { Icon } from './mail/Icons'

export function Logo({ size = 22 }: { size?: number }) {
  return (
    <span className="flex items-center gap-2 text-lg font-bold tracking-tight">
      <svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8"
        strokeLinecap="round" strokeLinejoin="round" className="text-accent" aria-hidden="true">
        <rect x="3" y="5" width="18" height="14" rx="2.5" />
        <path d="M3.5 7l8.5 6 8.5-6" />
      </svg>
      Buzón
    </span>
  )
}

type FieldProps = InputHTMLAttributes<HTMLInputElement> & { label: string; hint?: ReactNode }

export function Field({ label, hint, id, ...rest }: FieldProps) {
  const auto = useId()
  const fid = id ?? auto
  return (
    <div className="flex flex-col gap-1.5">
      <label htmlFor={fid} className="label">{label}</label>
      {rest.type === 'password' ? <PasswordInput id={fid} {...rest} /> : <input id={fid} className="input" {...rest} />}
      {hint && <p className="hint">{hint}</p>}
    </div>
  )
}

/** Campo de contraseña con un botón de ojo para ver u ocultar lo escrito. */
function PasswordInput(props: InputHTMLAttributes<HTMLInputElement>) {
  const { t } = useTranslation()
  const [shown, setShown] = useState(false)
  const label = shown ? t('fields.hidePassword') : t('fields.showPassword')
  return (
    <div className="relative">
      <input {...props} type={shown ? 'text' : 'password'} className="input pr-12"
        autoCapitalize="off" autoCorrect="off" spellCheck={false} />
      <button type="button" onClick={() => setShown(!shown)} aria-label={label} title={label} aria-pressed={shown}
        aria-controls={props.id}
        className="absolute inset-y-0 right-0 flex w-11 items-center justify-center rounded-r-lg text-muted hover:text-fg">
        <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8"
          strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
          <path d="M2 12s3.6-7 10-7 10 7 10 7-3.6 7-10 7S2 12 2 12z" />
          <circle cx="12" cy="12" r="3" />
          {shown && <path d="M4 4l16 16" />}
        </svg>
      </button>
    </div>
  )
}

export function Segmented<T extends string>({ label, value, options, onChange, hint }: {
  label: string
  value: T
  options: { value: T; label: string }[]
  onChange: (v: T) => void
  hint?: string
}) {
  return (
    <fieldset className="flex flex-col gap-1.5">
      <legend className="label mb-1.5">{label}</legend>
      <div className="flex flex-wrap gap-1.5">
        {options.map((o) => (
          <button key={o.value} type="button" aria-pressed={value === o.value} onClick={() => onChange(o.value)}
            className={`min-h-10 rounded-lg border px-3.5 py-1.5 ${value === o.value
              ? 'border-accent bg-[color-mix(in_srgb,var(--accent)_12%,var(--surface))] font-semibold'
              : 'border-line bg-bg'}`}>
            {o.label}
          </button>
        ))}
      </div>
      {hint && <p className="hint">{hint}</p>}
    </fieldset>
  )
}

export function Alert({ kind = 'error', children }: { kind?: 'error' | 'ok' | 'info'; children: ReactNode }) {
  const tone = {
    error: 'border-[color-mix(in_srgb,var(--crit)_45%,var(--line))] text-crit',
    ok: 'border-[color-mix(in_srgb,var(--good)_45%,var(--line))] text-good',
    info: 'border-line text-muted',
  }[kind]
  return (
    <div role={kind === 'error' ? 'alert' : 'status'} className={`rounded-lg border bg-surface px-3.5 py-2.5 text-sm ${tone}`}>
      {children}
    </div>
  )
}

/** Página centrada para asistente, login e invitación. */
export function Narrow({ children }: { children: ReactNode }) {
  return (
    <main className="mx-auto flex min-h-full w-full max-w-xl flex-col gap-6 px-4 py-8 sm:py-14">
      <Logo />
      {children}
    </main>
  )
}

/** Paginación: «21–40 de 85» y botones de página anterior y siguiente. `page` empieza en 0. */
export function Pager({ page, size, total, onChange, className = '' }: {
  page: number
  size: number
  total: number
  onChange: (page: number) => void
  className?: string
}) {
  const { t } = useTranslation()
  const pages = Math.max(1, Math.ceil(total / size))
  if (total <= size && page === 0) return null
  const from = Math.min(total, page * size + 1)
  const to = Math.min(total, (page + 1) * size)
  return (
    <nav className={`flex items-center justify-between gap-3 ${className}`} aria-label={t('pager.label')}>
      <span className="text-sm text-muted tabular-nums" aria-live="polite">{t('pager.range', { from, to, total })}</span>
      <span className="flex items-center gap-1.5">
        <button type="button" className="btn btn-ghost px-2.5" disabled={page <= 0} onClick={() => onChange(page - 1)}
          aria-label={t('pager.prev')} title={t('pager.prev')}>
          <Icon name="back" />
        </button>
        <span className="text-sm tabular-nums">{t('pager.page', { page: page + 1, pages })}</span>
        <button type="button" className="btn btn-ghost px-2.5" disabled={page >= pages - 1} onClick={() => onChange(page + 1)}
          aria-label={t('pager.next')} title={t('pager.next')}>
          <Icon name="next" />
        </button>
      </span>
    </nav>
  )
}
