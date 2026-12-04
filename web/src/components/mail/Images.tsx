import { useQueryClient } from '@tanstack/react-query'
import { useTranslation } from 'react-i18next'
import { api, ApiError, type ImageTrustKind, type Message } from '../../lib/api'
import { useToast } from '../Toaster'
import { Icon } from './Icons'
import { Popover } from './Menus'

/** El dominio de una dirección, en minúsculas. */
export function domainOf(email: string): string | null {
  const at = email.lastIndexOf('@')
  const d = at < 0 ? '' : email.slice(at + 1).trim().toLowerCase()
  return d.includes('.') ? d : null
}

/** Lo que se nombra en los avisos: «este mensaje», la dirección, el dominio o los servidores. */
function useWhat() {
  const { t } = useTranslation()
  return (kind: ImageTrustKind, values: string[]) =>
    kind === 'message' ? t('images.thisMessage')
      : kind === 'domain' ? t('images.domainOf', { domain: values[0] })
        : values.join(', ')
}

/** Recordar (o olvidar) qué imágenes remotas se cargan solas. */
export function useImageTrust() {
  const { t } = useTranslation()
  const qc = useQueryClient()
  const toast = useToast()
  const what = useWhat()
  const refresh = () => {
    // Un remitente, un dominio o un servidor afectan a otros hilos: se piden de nuevo.
    qc.invalidateQueries({ queryKey: ['thread'] })
    qc.invalidateQueries({ queryKey: ['imageRules'] })
  }
  async function change(on: boolean, kind: ImageTrustKind, values: string[], undo = true): Promise<void> {
    try {
      await (on ? api.trustImages(kind, values) : api.untrustImages(kind, values))
      toast({
        text: t(on ? 'images.remembered' : 'images.forgotten', { what: what(kind, values) }),
        undo: undo ? () => void change(!on, kind, values, false) : undefined,
        ms: 6000,
      })
    } catch (e) {
      toast({ text: e instanceof ApiError ? e.message : t('common.error') })
    }
    refresh()
  }
  return {
    trust: (kind: ImageTrustKind, values: string[]) => change(true, kind, values),
    untrust: (kind: ImageTrustKind, values: string[]) => change(false, kind, values),
  }
}

/** Aviso de imágenes bloqueadas: verlas ahora o que se carguen siempre. */
export function ImagesBlocked({ message: m, blocked, onShow }: { message: Message; blocked: number; onShow: () => void }) {
  const { t } = useTranslation()
  const { trust } = useImageTrust()
  const from = m.from?.email.trim().toLowerCase()
  const domain = from ? domainOf(from) : null
  const hosts = m.images.hosts.filter((h) => !h.trusted).map((h) => h.host)
  const options: { kind: ImageTrustKind; values: string[]; label: string; detail?: string }[] = [
    { kind: 'message', values: [m.id], label: t('images.optMessage') },
    ...(from ? [{ kind: 'sender' as const, values: [from], label: t('images.optSender'), detail: from }] : []),
    ...(domain ? [{ kind: 'domain' as const, values: [domain], label: t('images.optDomain'), detail: t('images.domainOf', { domain }) }] : []),
    ...(hosts.length ? [{ kind: 'host' as const, values: hosts, label: t('images.optHosts', { count: hosts.length }), detail: hosts.join(', ') }] : []),
  ]
  return (
    <div className="mx-4 mt-3 flex flex-wrap items-center gap-x-3 gap-y-2 rounded-lg border border-[color-mix(in_srgb,var(--good)_40%,var(--line))] bg-[color-mix(in_srgb,var(--good)_8%,var(--surface))] px-3 py-2 text-sm">
      <Icon name="shield" className="shrink-0 text-good" />
      <span className="min-w-0 flex-1 basis-52">{t('mail.imagesBlocked', { count: blocked })}</span>
      <span className="flex flex-wrap items-center gap-1">
        <button className="btn min-h-8 px-3 py-1 text-sm" onClick={onShow}>{t('mail.showImages')}</button>
        <Popover label={t('images.always')} icon="check" align="right" labelled>
          {(close) => (
            <>
              <p className="px-3 pb-1 pt-2 text-xs font-semibold uppercase tracking-wide text-muted">{t('images.alwaysFrom')}</p>
              {options.map((o) => (
                <button key={o.kind} role="menuitem" className="flex w-full flex-col px-3 py-2 text-left hover:bg-surface-2"
                  onClick={() => { close(); void trust(o.kind, o.values) }}>
                  <span>{o.label}</span>
                  {o.detail && <span className="line-clamp-2 text-sm text-muted [overflow-wrap:anywhere]" title={o.detail}>{o.detail}</span>}
                </button>
              ))}
            </>
          )}
        </Popover>
      </span>
    </div>
  )
}

/** Las imágenes se cargan solas por algo que pediste recordar: se dice por qué y se puede deshacer. */
export function ImagesTrusted({ message: m }: { message: Message }) {
  const { t } = useTranslation()
  const { untrust } = useImageTrust()
  const what = useWhat()
  const by = m.images.trusted_by
  const hosts = m.images.hosts.filter((h) => h.trusted).map((h) => h.host)
  const rule: { kind: ImageTrustKind; values: string[] } | null = by
    ? { kind: by.kind, values: [by.kind === 'message' ? m.id : by.value] }
    : hosts.length ? { kind: 'host', values: hosts } : null
  if (!rule) return null
  const shown = by ? [by.value] : hosts
  return (
    <p className="mx-4 mt-3 flex flex-wrap items-start gap-x-2 gap-y-1 text-sm text-muted">
      <Icon name="check" className="mt-0.5 size-4 shrink-0 text-good" />
      <span className="min-w-0 flex-1 [overflow-wrap:anywhere]">
        {t(`images.loaded.${rule.kind}`, { what: what(rule.kind, shown), count: shown.length })}
      </span>
      <button className="shrink-0 text-accent underline" onClick={() => void untrust(rule.kind, rule.values)}>
        {t('images.stop')}
      </button>
    </p>
  )
}
