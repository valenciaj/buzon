import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { useNavigate } from 'react-router'
import { api, ApiError } from '../lib/api'
import { useSetMe } from '../lib/session'
import { Alert, Field, Narrow } from '../components/ui'
import { getPasskey, isCancel, passkeysSupported } from '../lib/passkey'

export default function Login() {
  const { t } = useTranslation()
  const navigate = useNavigate()
  const setMe = useSetMe()
  const [form, setForm] = useState({ username: '', password: '', totp: '' })
  const [needTotp, setNeedTotp] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)

  async function submit(e: React.FormEvent) {
    e.preventDefault()
    setBusy(true)
    setError(null)
    try {
      setMe(await api.login({ ...form, totp: needTotp ? form.totp : undefined }))
      navigate('/', { replace: true })
    } catch (e) {
      if (e instanceof ApiError && e.code === 'totp_required') setNeedTotp(true)
      else setError(e instanceof ApiError ? e.message : t('common.error'))
    } finally {
      setBusy(false)
    }
  }

  async function withPasskey() {
    setBusy(true)
    setError(null)
    try {
      setMe(await api.passkeyLogin(await getPasskey(await api.passkeyLoginOptions())))
      navigate('/', { replace: true })
    } catch (e) {
      if (!isCancel(e)) setError(e instanceof ApiError ? e.message : t('common.error'))
    } finally {
      setBusy(false)
    }
  }

  return (
    <Narrow>
      <form onSubmit={submit} className="card flex flex-col gap-5 p-5 sm:p-7">
        <h1 className="text-2xl font-bold">{t('login.title')}</h1>
        {error && <Alert>{error}</Alert>}
        <Field label={t('fields.username')} autoComplete="username" required value={form.username}
          readOnly={needTotp} onChange={(e) => setForm({ ...form, username: e.target.value })} />
        <Field label={t('fields.password')} type="password" autoComplete="current-password" required
          readOnly={needTotp} value={form.password} onChange={(e) => setForm({ ...form, password: e.target.value })} />
        {needTotp && (
          <Field label={t('login.totp')} hint={t('login.totpHint')} inputMode="numeric" autoComplete="one-time-code"
            pattern="[0-9]{6}" maxLength={6} required autoFocus value={form.totp}
            onChange={(e) => setForm({ ...form, totp: e.target.value })} />
        )}
        <button className="btn btn-primary" disabled={busy}>{t('login.submit')}</button>
        {passkeysSupported() && !needTotp && (
          <>
            <div className="flex items-center gap-3 text-sm text-muted" aria-hidden="true">
              <span className="h-px flex-1 bg-line" />{t('login.or')}<span className="h-px flex-1 bg-line" />
            </div>
            <button type="button" className="btn" disabled={busy} onClick={withPasskey}>
              <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8"
                strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
                <circle cx="8" cy="9" r="4" /><path d="M2 20c0-3.3 2.7-6 6-6 1.4 0 2.7.5 3.7 1.3" />
                <circle cx="17.5" cy="13.5" r="2.5" /><path d="M17.5 16v5M17.5 18.5h2" />
              </svg>
              {t('login.passkey')}
            </button>
          </>
        )}
      </form>
    </Narrow>
  )
}
