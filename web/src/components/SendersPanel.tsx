import { useEffect, useState } from 'react'
import { keepPreviousData, useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useTranslation } from 'react-i18next'
import {
  api, ApiError, type Bucket, type KnownSender, type RuleProposal, type SenderRule, type SenderRuleInput, type SenderRuleKind,
} from '../lib/api'
import { useAssistantOn } from '../lib/session'
import { Icon } from './mail/Icons'
import { Alert, Pager, Segmented } from './ui'
import { useConfirm } from './Confirm'
import { useToast } from './Toaster'

const KINDS: SenderRuleKind[] = ['email', 'domain', 'wildcard', 'regex']
const BUCKETS: Bucket[] = ['principal', 'news', 'receipts']
const PAGE = 25

/** Lo que cambia al decidir sobre remitentes: listas, bandejas y contadores. */
function useRefresh() {
  const qc = useQueryClient()
  return () => {
    for (const k of ['senders', 'known-senders', 'flow', 'threads', 'thread']) qc.invalidateQueries({ queryKey: [k] })
  }
}

/** Ajustes › Remitentes: reglas del filtro y lista de aprobados y rechazados. */
export function SendersPanel() {
  const assistant = useAssistantOn()
  return (
    <div className="flex flex-col gap-10">
      {assistant && <Proposals />}
      <Rules />
      <Known />
    </div>
  )
}

function Rules() {
  const { t } = useTranslation()
  const rules = useQuery({ queryKey: ['sender-rules'], queryFn: api.senderRules })
  const [adding, setAdding] = useState(false)
  const list = rules.data ?? []
  return (
    <section className="flex flex-col gap-3">
      <div className="flex items-center justify-between gap-3">
        <h2 className="text-xl font-bold">{t('senderRules.title')}</h2>
        {!adding && <button className="btn" onClick={() => setAdding(true)}>{t('senderRules.add')}</button>}
      </div>
      <p className="text-muted">{t('senderRules.intro')}</p>
      {adding && <RuleForm onDone={() => setAdding(false)} />}
      {rules.isSuccess && list.length === 0 && !adding && <p className="text-muted">{t('senderRules.none')}</p>}
      {list.length > 0 && (
        <ul className="card divide-y divide-line">
          {list.map((r) => <li key={r.id}><RuleRow rule={r} /></li>)}
        </ul>
      )}
    </section>
  )
}

/** Reglas que propone el asistente a partir de lo que ya has decidido. */
function Proposals() {
  const { t } = useTranslation()
  const q = useQuery({ queryKey: ['rule-proposals'], queryFn: api.ruleProposals, retry: false })
  const list = q.data ?? []
  if (!q.isSuccess || list.length === 0) return null
  return (
    <section className="flex flex-col gap-3" aria-labelledby="proposals-title">
      <h2 id="proposals-title" className="flex items-center gap-2 text-xl font-bold">
        <Icon name="sparkle" className="text-accent" /> {t('assistant.proposals')}
      </h2>
      <p className="text-muted">{t('assistant.proposalsIntro')}</p>
      <ul className="card divide-y divide-line">
        {list.map((p) => <li key={`${p.kind}:${p.pattern}`}><ProposalRow p={p} /></li>)}
      </ul>
    </section>
  )
}

function ProposalRow({ p }: { p: RuleProposal }) {
  const { t } = useTranslation()
  const qc = useQueryClient()
  const toast = useToast()
  const refresh = useRefresh()
  const done = () => qc.invalidateQueries({ queryKey: ['rule-proposals'] })
  const accept = useMutation({
    mutationFn: () => api.createSenderRule({ kind: p.kind, pattern: p.pattern, status: p.status, bucket: p.bucket }),
    onSuccess: (r) => {
      qc.invalidateQueries({ queryKey: ['sender-rules'] })
      if (r.applied > 0) refresh()
      toast({ text: t('senderRules.created', { count: r.applied }), ms: 5000 })
      done()
    },
    onError: (e) => toast({ text: e instanceof ApiError ? e.message : t('common.error') }),
  })
  const dismiss = useMutation({ mutationFn: () => api.dismissRuleProposal(p.kind, p.pattern), onSuccess: done })
  const blocked = p.status === 'blocked'
  const action = blocked
    ? t('senderRules.blockShort')
    : `${t('senderRules.approveShort')} · ${p.bucket ? t(`flow.buckets.${p.bucket}`) : t('senderRules.auto')}`
  const busy = accept.isPending || dismiss.isPending
  return (
    <div className="flex flex-wrap items-center gap-3 px-4 py-3">
      <div className="min-w-0 flex-1 basis-60">
        <p className="flex flex-wrap items-center gap-x-2 gap-y-1">
          <span className="rounded bg-surface-2 px-2 py-0.5 text-xs font-semibold text-muted">{t(`senderRules.kinds.${p.kind}`)}</span>
          <code className="font-mono text-sm [overflow-wrap:anywhere]">{p.pattern}</code>
        </p>
        <p className={`mt-1 text-sm ${blocked ? 'text-crit' : 'text-good'}`}>→ {action}</p>
        <p className="mt-1 text-sm text-muted [overflow-wrap:anywhere]">
          {t('assistant.because', { count: p.count, examples: p.examples.join(', ') })}
        </p>
      </div>
      <div className="flex shrink-0 gap-1.5">
        <button className="btn btn-primary min-h-9 px-3 py-1" disabled={busy} onClick={() => accept.mutate()}>{t('assistant.createRule')}</button>
        <button className="btn btn-ghost min-h-9 px-3 py-1" disabled={busy} onClick={() => dismiss.mutate()}>{t('assistant.dismiss')}</button>
      </div>
    </div>
  )
}

function RuleRow({ rule }: { rule: SenderRule }) {
  const { t } = useTranslation()
  const confirm = useConfirm()
  const qc = useQueryClient()
  const remove = useMutation({
    mutationFn: () => api.deleteSenderRule(rule.id),
    onSuccess: () => qc.invalidateQueries({ queryKey: ['sender-rules'] }),
  })
  const blocked = rule.status === 'blocked'
  const action = blocked
    ? t('senderRules.blockShort')
    : `${t('senderRules.approveShort')} · ${rule.bucket ? t(`flow.buckets.${rule.bucket}`) : t('senderRules.auto')}`
  return (
    <div className="flex items-center gap-3 px-4 py-3">
      <div className="min-w-0 flex-1">
        <p className="flex flex-wrap items-center gap-x-2 gap-y-1">
          <span className="rounded bg-surface-2 px-2 py-0.5 text-xs font-semibold text-muted">{t(`senderRules.kinds.${rule.kind}`)}</span>
          <code className="font-mono text-sm [overflow-wrap:anywhere]">{rule.pattern}</code>
        </p>
        <p className={`mt-1 text-sm ${blocked ? 'text-crit' : 'text-good'}`}>→ {action}</p>
      </div>
      <button className="btn btn-ghost shrink-0 px-2.5 text-crit" disabled={remove.isPending}
        onClick={async () => (await confirm({ text: t('senderRules.deleteConfirm', { pattern: rule.pattern }), ok: t('common.delete'), danger: true })) && remove.mutate()}>
        {t('senderRules.delete')}
      </button>
    </div>
  )
}

function RuleForm({ onDone }: { onDone: () => void }) {
  const { t } = useTranslation()
  const qc = useQueryClient()
  const toast = useToast()
  const refresh = useRefresh()
  const [value, setValue] = useState<SenderRuleInput>({ kind: 'domain', pattern: '', status: 'approved', bucket: '' })
  const set = (p: Partial<SenderRuleInput>) => setValue((v) => ({ ...v, ...p }))
  const save = useMutation({
    mutationFn: () => api.createSenderRule({ ...value, bucket: value.status === 'approved' ? value.bucket : '' }),
    onSuccess: (r) => {
      qc.invalidateQueries({ queryKey: ['sender-rules'] })
      if (r.applied > 0) refresh()
      toast({ text: t('senderRules.created', { count: r.applied }), ms: 5000 })
      onDone()
    },
  })
  const error = save.error instanceof ApiError
    ? (t(`senderRules.errors.${save.error.code}`, { defaultValue: '' }) || save.error.message) +
      (save.error.code === 'bad_regex' ? ` (${save.error.message.split(': ').slice(1).join(': ')})` : '')
    : save.error && t('common.error')
  const mono = value.kind === 'regex' || value.kind === 'wildcard'
  return (
    <form className="card flex flex-col gap-5 p-4" onSubmit={(e) => { e.preventDefault(); save.mutate() }}>
      <h3 className="font-bold">{t('senderRules.new')}</h3>
      {error && <Alert>{error}</Alert>}
      <Segmented label={t('senderRules.kind')} value={value.kind}
        options={KINDS.map((k) => ({ value: k, label: t(`senderRules.kinds.${k}`) }))}
        onChange={(kind) => { set({ kind }); save.reset() }} />
      <div className="flex flex-col gap-1.5">
        <label htmlFor="sr-pattern" className="label">{t('senderRules.pattern')}</label>
        <input id="sr-pattern" className={`input ${mono ? 'font-mono' : ''}`} required autoFocus maxLength={256}
          autoCapitalize="off" autoCorrect="off" spellCheck={false}
          placeholder={t(`senderRules.placeholders.${value.kind}`)}
          value={value.pattern} onChange={(e) => set({ pattern: e.target.value })} />
        <p className="hint">{t(`senderRules.hints.${value.kind}`)}</p>
      </div>
      <div className="grid gap-4 sm:grid-cols-2">
        <Segmented label={t('senderRules.then')} value={value.status}
          options={[
            { value: 'approved' as const, label: t('senderRules.approve') },
            { value: 'blocked' as const, label: t('senderRules.block') },
          ]}
          onChange={(status) => set({ status })} />
        {value.status === 'approved' && (
          <div className="flex flex-col gap-1.5">
            <label className="label" htmlFor="sr-bucket">{t('flow.goesTo')}</label>
            <select id="sr-bucket" className="input" value={value.bucket}
              onChange={(e) => set({ bucket: e.target.value as Bucket | '' })}>
              <option value="">{t('senderRules.auto')}</option>
              {BUCKETS.map((b) => <option key={b} value={b}>{t(`flow.buckets.${b}`)}</option>)}
            </select>
          </div>
        )}
      </div>
      <div className="flex gap-2">
        <button className="btn btn-primary" disabled={save.isPending || !value.pattern.trim()}>{t('senderRules.save')}</button>
        <button type="button" className="btn btn-ghost" onClick={onDone}>{t('common.cancel')}</button>
      </div>
    </form>
  )
}

function Known() {
  const { t } = useTranslation()
  const accounts = useQuery({ queryKey: ['accounts'], queryFn: api.accounts })
  const [status, setStatus] = useState<'approved' | 'blocked'>('approved')
  const [bucket, setBucket] = useState<Bucket | ''>('')
  const [account, setAccount] = useState('')
  const [q, setQ] = useState('')
  const [page, setPage] = useState(0)
  const search = q.trim()
  const filter = { status, bucket: status === 'approved' ? bucket || undefined : undefined, account: account || undefined, q: search }
  const list = useQuery({
    queryKey: ['known-senders', filter, page],
    queryFn: () => api.knownSenders({ ...filter, offset: page * PAGE, limit: PAGE }),
    placeholderData: keepPreviousData,
  })
  const senders = list.data?.senders ?? []
  const total = list.data?.total ?? 0
  // Si la página se queda vacía (por rechazar u olvidar al último), a la anterior.
  const emptyPage = list.isSuccess && !list.isPlaceholderData && senders.length === 0 && page > 0
  useEffect(() => {
    if (emptyPage) setPage(Math.max(0, Math.ceil(total / PAGE) - 1))
  }, [emptyPage, total])
  const reset = <T,>(set: (v: T) => void) => (v: T) => { set(v); setPage(0) }
  const filtered = !!(search || filter.bucket || filter.account)
  return (
    <section className="flex flex-col gap-3">
      <h2 className="text-xl font-bold">{t('knownSenders.title')}</h2>
      <p className="text-muted">{t('knownSenders.intro')}</p>
      <Segmented label={t('knownSenders.show')} value={status}
        options={[
          { value: 'approved' as const, label: t('knownSenders.approved') },
          { value: 'blocked' as const, label: t('knownSenders.blocked') },
        ]}
        onChange={reset(setStatus)} />
      <div className="grid gap-3 sm:grid-cols-[minmax(0,1fr)_auto_auto]">
        <input type="search" className="input" aria-label={t('knownSenders.search')} placeholder={t('knownSenders.search')}
          value={q} onChange={(e) => reset(setQ)(e.target.value)} />
        {status === 'approved' && (
          <select className="input sm:w-auto" aria-label={t('flow.goesTo')} value={bucket}
            onChange={(e) => reset(setBucket)(e.target.value as Bucket | '')}>
            <option value="">{t('knownSenders.anyBucket')}</option>
            {BUCKETS.map((b) => <option key={b} value={b}>{t(`flow.buckets.${b}`)}</option>)}
          </select>
        )}
        {(accounts.data?.length ?? 0) > 1 && (
          <select className="input sm:w-auto" aria-label={t('rules.account')} value={account}
            onChange={(e) => reset(setAccount)(e.target.value)}>
            <option value="">{t('rules.anyAccount')}</option>
            {accounts.data?.map((a) => <option key={a.id} value={a.id}>{a.name}</option>)}
          </select>
        )}
      </div>
      {list.isSuccess && total <= PAGE && (
        <p className="text-sm text-muted" aria-live="polite">{t('knownSenders.count', { count: total })}</p>
      )}
      {list.isSuccess && senders.length === 0 && (
        <p className="text-muted">{filtered ? t('knownSenders.noMatch') : t(`knownSenders.none.${status}`)}</p>
      )}
      {senders.length > 0 && (
        <ul className={`card divide-y divide-line ${list.isPlaceholderData ? 'opacity-60' : ''}`}>
          {senders.map((s) => <li key={s.email}><SenderRow sender={s} /></li>)}
        </ul>
      )}
      <Pager page={page} size={PAGE} total={total} onChange={setPage} />
    </section>
  )
}

function SenderRow({ sender }: { sender: KnownSender }) {
  const { t } = useTranslation()
  const confirm = useConfirm()
  const toast = useToast()
  const refresh = useRefresh()
  const who = sender.name || sender.email
  const decide = useMutation({
    mutationFn: (p: { status: 'approved' | 'blocked'; bucket?: Bucket }) => api.decideSender(sender.email, p.status, p.bucket),
    onSuccess: (s) => {
      refresh()
      toast({
        text: s.status === 'blocked'
          ? t('flow.toast.blocked', { name: who })
          : t('flow.toast.approved', { name: who, bucket: t(`flow.buckets.${s.bucket}`) }),
        ms: 4000,
      })
    },
  })
  const forget = useMutation({
    mutationFn: () => api.forgetSender(sender.email),
    onSuccess: () => {
      refresh()
      toast({ text: t('knownSenders.forgotten', { name: who }), ms: 4000 })
    },
  })
  const busy = decide.isPending || forget.isPending
  const approved = sender.status === 'approved'
  return (
    <div className="flex flex-wrap items-center gap-x-3 gap-y-2 px-4 py-3">
      <div className="min-w-0 flex-1 basis-56">
        <p className="truncate font-semibold">{who}</p>
        <p className="truncate text-sm text-muted">
          {sender.name && <>{sender.email} · </>}{t('flow.threads', { count: sender.threads })}
        </p>
      </div>
      <div className="flex flex-wrap items-center gap-1.5">
        {approved && (
          <select className="input min-h-10 w-auto py-1.5" aria-label={t('flow.goesTo')} value={sender.bucket} disabled={busy}
            onChange={(e) => decide.mutate({ status: 'approved', bucket: e.target.value as Bucket })}>
            {BUCKETS.map((b) => <option key={b} value={b}>{t(`flow.buckets.${b}`)}</option>)}
          </select>
        )}
        {approved
          ? <button className="btn btn-ghost px-2.5 text-crit" disabled={busy} onClick={() => decide.mutate({ status: 'blocked' })}>{t('knownSenders.block')}</button>
          : <button className="btn btn-ghost px-2.5" disabled={busy} onClick={() => decide.mutate({ status: 'approved' })}>{t('flow.approve')}</button>}
        <button className="btn btn-ghost px-2.5" disabled={busy}
          onClick={async () => (await confirm({ text: t('knownSenders.forgetConfirm', { name: who }), ok: t('knownSenders.forget') })) && forget.mutate()}>
          {t('knownSenders.forget')}
        </button>
      </div>
    </div>
  )
}
