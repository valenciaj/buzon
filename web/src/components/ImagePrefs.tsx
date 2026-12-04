import { useQuery } from '@tanstack/react-query'
import { useTranslation } from 'react-i18next'
import { api } from '../lib/api'
import { useImageTrust } from './mail/Images'

/** Ajustes › Apariencia: remitentes, dominios y servidores cuyas imágenes se cargan solas. */
export function ImagePrefs() {
  const { t } = useTranslation()
  const rules = useQuery({ queryKey: ['imageRules'], queryFn: api.imageRules })
  const { untrust } = useImageTrust()
  const list = rules.data ?? []
  return (
    <section className="flex flex-col gap-3 border-t border-line pt-6">
      <h2 className="text-lg font-bold">{t('images.title')}</h2>
      <p className="hint">{t('images.hint')}</p>
      {rules.isSuccess && list.length === 0 && <p className="text-muted">{t('images.none')}</p>}
      {list.length > 0 && (
        <ul className="card divide-y divide-line">
          {list.map((r) => (
            <li key={`${r.kind}:${r.value}`} className="flex items-center gap-3 px-4 py-2.5">
              <span className="min-w-0 flex-1">
                <span className="block truncate font-semibold" title={r.value}>{r.value}</span>
                <span className="text-sm text-muted">{t(`images.kinds.${r.kind}`)}</span>
              </span>
              <button className="btn btn-ghost px-2.5 text-crit" onClick={() => void untrust(r.kind, [r.value])}>
                {t('images.remove')}
              </button>
            </li>
          ))}
        </ul>
      )}
    </section>
  )
}
