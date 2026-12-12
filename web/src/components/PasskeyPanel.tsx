import { useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useTranslation } from 'react-i18next'
import { api, ApiError } from '../lib/api'
import { createPasskey, deviceName, isCancel, passkeysSupported } from '../lib/passkey'
import { Alert, Field } from './ui'
import { useConfirm } from './Confirm'

/** Llaves de acceso: entrar con la huella, la cara o el PIN del dispositivo. */
export function PasskeyPanel() {
  const { t, i18n } = useTranslation()
  const confirm = useConfirm()
  const qc = useQueryClient()
  const list = useQuery({ queryKey: ['passkeys'], queryFn: api.passkeys })
  const [adding, setAdding] = useState(false)
  const [name, setName] = useState('')
  const [busy, setBusy] = useState(false)
  const [msg, setMsg] = useState<{ kind: 'ok' | 'error' | 'info'; text: string } | null>(null)
  const supported = passkeysSupported()
  const date = (s: number) => new Date(s * 1000).toLocaleString(i18n.language, { dateStyle: 'medium', timeStyle: 'short' })

  const remove = useMutation({
    mutationFn: api.deletePasskey,
    onSuccess: () => qc.invalidateQueries({ queryKey: ['passkeys'] }),
    onError: (e) => setMsg({ kind: 'error', text: e instanceof ApiError ? e.message : t('common.error') }),
  })

  async function add(e: React.FormEvent) {
    e.preventDefault()
    setBusy(true)
    setMsg(null)
    try {
      const options = await api.passkeyOptions()
      await api.addPasskey(await createPasskey(options, name.trim()))
      await qc.invalidateQueries({ queryKey: ['passkeys'] })
      setAdding(false)
      setMsg({ kind: 'ok', text: t('passkeys.added') })
    } catch (e) {
      if (isCancel(e)) setMsg({ kind: 'info', text: t('passkeys.cancelled') })
      else if (e instanceof DOMException && e.name === 'InvalidStateError') setMsg({ kind: 'info', text: t('passkeys.exists') })
      else if (e instanceof Error && e.message === 'unsupported') setMsg({ kind: 'error', text: t('passkeys.unsupported') })
      else setMsg({ kind: 'error', text: e instanceof ApiError ? e.message : t('common.error') })
    } finally {
      setBusy(false)
    }
  }

  const keys = list.data ?? []
  return (
    <section className="flex flex-col gap-4">
      <h2 className="text-lg font-bold">{t('passkeys.title')}</h2>
      <p className="text-muted">{t('passkeys.body')}</p>
      {msg && <Alert kind={msg.kind}>{msg.text}</Alert>}
      {!supported && <Alert kind="info">{t('passkeys.unsupported')}</Alert>}

      {keys.length > 0 && (
        <ul className="card divide-y divide-line">
          {keys.map((k) => (
            <li key={k.id} className="flex flex-wrap items-center gap-x-3 gap-y-1 p-3.5">
              <div className="flex min-w-0 flex-1 flex-col">
                <span className="truncate font-semibold">{k.name}</span>
                <span className="text-sm text-muted">
                  {t('passkeys.created', { date: date(k.created_at) })}
                  {' · '}
                  {k.last_used_at ? t('passkeys.used', { date: date(k.last_used_at) }) : t('passkeys.never')}
                </span>
              </div>
              <button className="btn btn-ghost text-crit" disabled={remove.isPending}
                onClick={async () => {
                  if (await confirm({ text: t('passkeys.removeConfirm', { name: k.name }), ok: t('passkeys.remove'), danger: true }))
                    remove.mutate(k.id)
                }}>
                {t('passkeys.remove')}
              </button>
            </li>
          ))}
        </ul>
      )}
      {list.isSuccess && keys.length === 0 && <p className="text-muted">{t('passkeys.none')}</p>}

      {supported && !adding && (
        <button className="btn btn-primary self-start" onClick={() => { setName(deviceName()); setAdding(true); setMsg(null) }}>
          {t('passkeys.add')}
        </button>
      )}
      {adding && (
        <form onSubmit={add} className="card flex flex-col gap-4 p-4">
          <Field label={t('passkeys.name')} hint={t('passkeys.nameHint')} maxLength={60} autoFocus
            value={name} onChange={(e) => setName(e.target.value)} />
          <div className="flex flex-wrap gap-2">
            <button className="btn btn-primary" disabled={busy}>{t('passkeys.create')}</button>
            <button type="button" className="btn btn-ghost" onClick={() => setAdding(false)}>{t('common.cancel')}</button>
          </div>
        </form>
      )}
    </section>
  )
}
