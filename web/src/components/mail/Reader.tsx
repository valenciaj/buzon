import { useEffect, useRef, useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useTranslation } from 'react-i18next'
import { api, type Addr, type Bucket, type FlowChange, type Mailbox, type Message, type Label, type Thread } from '../../lib/api'
import { emailDocument, fileSize, imagePlan, initials, linkify, longDate, shortDate, type MailAction } from '../../lib/mail'
import {
  addrText, emptyCompose, forwardHtml, pickIdentity, prefixSubject, quoteHtml, replyRecipients, signatureHtml,
} from '../../lib/compose'
import { useCompose } from '../compose/ComposerProvider'
import { FONTS } from '../../lib/look'
import { Alert } from '../ui'
import { Icon } from './Icons'
import { ImagesBlocked, ImagesTrusted } from './Images'
import { LabelMenu, MoveMenu, SnoozeMenu } from './Menus'
import { useScreen } from './Screener'
import { LabelChip } from './ThreadList'
import type { MoveTarget } from './useMailActions'

const ACTION_ICONS: Record<MailAction, string> = { archive: 'archive', inbox: 'inbox', trash: 'trash', junk: 'junk', delete: 'trash' }

/** Atajo de teclado para responder al último mensaje del hilo abierto. */
export const REPLY_EVENT = 'buzon:reply'
export type ReplyKind = 'reply' | 'all' | 'forward'

export function Reader(props: ReaderProps) {
  // Cada hilo empieza con su nota abierta solo si tiene.
  return <ReaderView key={props.id ?? ''} {...props} />
}

interface ReaderProps {
  id: string | null
  font: string
  onBack: () => void
  actions: MailAction[]
  mailboxes: Mailbox[]
  onMove: (target: MoveTarget) => void
  onLabel: (add: string[], remove: string[]) => void
  onFlow: (change: FlowChange) => void
  focus: boolean
}

function ReaderView({ id, font, onBack, actions, mailboxes, onMove, onLabel, onFlow, focus }: {
  id: string | null
  font: string
  onBack: () => void
  /** Lo que se puede hacer con el hilo según la carpeta en la que está. */
  actions: MailAction[]
  mailboxes: Mailbox[]
  onMove: (target: MoveTarget) => void
  onLabel: (add: string[], remove: string[]) => void
  onFlow: (change: FlowChange) => void
  /** Modo Enfoque: filtro de remitentes y bandejas. */
  focus: boolean
}) {
  const { t, i18n } = useTranslation()
  const qc = useQueryClient()
  const q = useQuery({ queryKey: ['thread', id], queryFn: () => api.thread(id!), enabled: !!id })
  const labels = useQuery({ queryKey: ['labels'], queryFn: api.labels })
  const [noteState, setNoteOpen] = useState<boolean | null>(null)
  const noteOpen = noteState ?? !!q.data?.note
  const update = useMutation({
    mutationFn: (change: { seen?: boolean; flagged?: boolean }) => api.updateThread(id!, change),
    onMutate: (change) => {
      // Se ve al momento; el servidor IMAP se entera por detrás.
      qc.setQueryData<Thread>(['thread', id], (old) => old && {
        ...old,
        messages: old.messages.map((m, i) => ({
          ...m,
          seen: change.seen ?? m.seen,
          flagged: change.flagged === undefined ? m.flagged : change.flagged ? m.flagged || i === old.messages.length - 1 : false,
        })),
      })
    },
    onSettled: () => {
      qc.invalidateQueries({ queryKey: ['threads'] })
      qc.invalidateQueries({ queryKey: ['mailboxes'] })
    },
  })

  // Abrir un hilo lo marca como leído, una sola vez.
  const marked = useRef<string | null>(null)
  useEffect(() => {
    if (!q.data || marked.current === q.data.id) return
    marked.current = q.data.id
    if (q.data.messages.some((m) => !m.seen)) update.mutate({ seen: true })
  }, [q.data]) // eslint-disable-line react-hooks/exhaustive-deps

  if (!id) {
    return (
      <div className="m-auto max-w-sm px-6 py-24 text-center text-muted">
        <b className="mb-1 block text-lg text-fg">{t('mail.pick')}</b>
        {t('mail.pickBody')}
      </div>
    )
  }
  if (q.isLoading) return <p className="p-6 text-muted">{t('common.loading')}</p>
  if (q.isError || !q.data) return <div className="p-6"><Alert>{t('mail.missing')}</Alert></div>

  const th = q.data
  const flagged = th.messages.some((m) => m.flagged)
  const snoozed = th.snooze_until !== null && th.snooze_until * 1000 > Date.now()
  const bubbled = th.snooze_until !== null && !snoozed
  return (
    <div className="mx-auto flex w-full max-w-[48rem] flex-col gap-4 px-[var(--pad)] pb-12 sm:px-6">
      <div className="sticky top-0 z-[1] -mx-[var(--pad)] flex flex-wrap gap-0.5 border-b border-line bg-bg px-[var(--pad)] py-2.5 sm:-mx-6 sm:gap-1 sm:px-6">
        <button className="btn btn-ghost mr-auto px-2.5 md:hidden" onClick={onBack} title={t('common.back')}>
          <Icon name="back" /> <span className="max-[400px]:sr-only">{t('common.back')}</span>
        </button>
        {actions.map((a) => (
          <button key={a} className={`btn btn-ghost px-2.5 ${a === 'delete' ? 'text-crit' : ''}`} onClick={() => onMove(a)} title={t(`actions.${a}`)}>
            <Icon name={ACTION_ICONS[a]} /> <span className="sr-only">{t(`actions.${a}`)}</span>
          </button>
        ))}
        <LabelMenu current={th.labels} onChange={onLabel} compact />
        <MoveMenu mailboxes={mailboxes} account={th.account_id} compact
          onMove={(m) => onMove({ mailbox: m.id, name: m.role ? t(`mail.roles.${m.role}`) : m.name })} />
        <button className="btn btn-ghost px-2.5" aria-pressed={th.reply_later} title={th.reply_later ? t('flow.unReplyLater') : t('flow.replyLater')}
          onClick={() => onFlow({ reply_later: !th.reply_later })}>
          <Icon name="later" className={th.reply_later ? 'text-accent' : ''} />
          <span className="sr-only">{th.reply_later ? t('flow.unReplyLater') : t('flow.replyLater')}</span>
        </button>
        <button className="btn btn-ghost px-2.5" aria-pressed={th.aside} title={th.aside ? t('flow.unAside') : t('flow.aside')}
          onClick={() => onFlow({ aside: !th.aside })}>
          <Icon name="pin" className={th.aside ? 'text-accent' : ''} />
          <span className="sr-only">{th.aside ? t('flow.unAside') : t('flow.aside')}</span>
        </button>
        <SnoozeMenu snoozed={th.snooze_until !== null} onSnooze={(until) => onFlow({ snooze_until: until })} compact />
        <button className="btn btn-ghost px-2.5" aria-pressed={noteOpen} title={t('flow.note')} onClick={() => setNoteOpen(!noteOpen)}>
          <Icon name="note" className={th.note ? 'text-accent' : ''} />
          <span className="sr-only">{t('flow.note')}</span>
        </button>
        <button className="btn btn-ghost px-2.5" title={t('mail.markUnread')} onClick={() => { update.mutate({ seen: false }); onBack() }}>
          <Icon name="unread" /> <span className="sr-only">{t('mail.markUnread')}</span>
        </button>
        <button className="btn btn-ghost px-2.5" aria-pressed={flagged} title={flagged ? t('mail.unflag') : t('mail.flag')}
          onClick={() => update.mutate({ flagged: !flagged })}>
          <Icon name="star" filled={flagged} className={flagged ? 'text-warn' : ''} />
          <span className="sr-only">{flagged ? t('mail.unflag') : t('mail.flag')}</span>
        </button>
      </div>
      <div className="flex flex-col gap-2">
        <h2 className="text-2xl font-bold leading-tight sm:text-[1.75rem]">{th.subject || t('mail.noSubject')}</h2>
        {th.labels.length > 0 && (
          <div className="flex flex-wrap gap-1.5">
            {th.labels.flatMap((l) => labels.data?.find((x) => x.id === l) ?? []).map((l) => (
              <LabelChip key={l.id} label={l} onRemove={() => onLabel([], [l.id])} />
            ))}
          </div>
        )}
      </div>
      {th.suggested_label && <LabelHint thread={th} label={labels.data?.find((l) => l.id === th.suggested_label!.label)}
        onAccept={(l) => onLabel([l], [])} />}
      {focus && th.sender && <SenderBanner thread={th} />}
      {(snoozed || bubbled) && (
        <div className="flex flex-wrap items-center gap-x-3 gap-y-2 rounded-lg border border-line bg-surface px-3 py-2 text-sm">
          <Icon name="clock" className="shrink-0 text-muted" />
          <span className="min-w-0 flex-1">
            {snoozed
              ? t('flow.snoozedUntil', { date: longDate(th.snooze_until!, i18n.language) })
              : t('flow.bubbled')}
          </span>
          <button className="btn min-h-8 px-3 py-1 text-sm" onClick={() => onFlow({ snooze_until: 0 })}>
            {snoozed ? t('flow.unsnooze') : t('flow.done')}
          </button>
        </div>
      )}
      {noteOpen && <NoteBox key={th.id} thread={th} />}
      <ReplyKeys message={th.messages[th.messages.length - 1]} thread={th} />
      <ol className="flex flex-col gap-3">
        {th.messages.map((m, i) => (
          <li key={m.id}>
            <MessageView message={m} thread={th} font={font} initiallyOpen={i === th.messages.length - 1 || !m.seen} />
          </li>
        ))}
      </ol>
    </div>
  )
}

function people(list: Addr[]): string {
  return list.map((a) => a.name || a.email).join(', ')
}

/** Prepara una respuesta o un reenvío de un mensaje. */
function useReply(m: Message, th: Thread) {
  const { t, i18n } = useTranslation()
  const compose = useCompose()
  const identities = useQuery({ queryKey: ['identities'], queryFn: api.identities })
  return (kind: ReplyKind) => {
    const list = identities.data ?? []
    const identity = pickIdentity(list, m, th.account_id)
    const base = emptyCompose(identity)
    const sig = signatureHtml(identity?.signature ?? '')
    const date = longDate(m.date, i18n.language)
    if (kind === 'forward') {
      const lines: [string, string][] = [
        [t('compose.fwdFrom'), m.from ? addrText(m.from) : ''],
        [t('compose.fwdDate'), date],
        [t('compose.fwdSubject'), m.subject],
        [t('compose.fwdTo'), m.to.map(addrText).join(', ')],
      ]
      compose({
        ...base,
        subject: prefixSubject('Fwd', m.subject),
        html: `<p></p>${sig}${forwardHtml(t('compose.forwarded'), lines, m)}`,
        forwardOf: m.id,
        forwarded: m.attachments.filter((a) => !a.inline),
      })
      return
    }
    const { to, cc } = replyRecipients(m, kind === 'all', list.map((i) => i.email))
    const who = m.from?.name || m.from?.email || '?'
    compose({
      ...base,
      to,
      cc,
      subject: prefixSubject('Re', m.subject),
      html: `<p></p>${sig}${quoteHtml(t('compose.wrote', { date, name: who }), m)}`,
      replyTo: m.id,
    })
  }
}

const BUCKETS: Bucket[] = ['principal', 'news', 'receipts']

/** Quién escribe y qué se ha decidido: aprobar o rechazar, o cambiarlo de bandeja. */
/** Etiqueta que propone el asistente: ponerla o descartarla. */
function LabelHint({ thread, label, onAccept }: { thread: Thread; label?: Label; onAccept: (id: string) => void }) {
  const { t } = useTranslation()
  const qc = useQueryClient()
  if (!label) return null
  const dismiss = async () => {
    qc.setQueryData<Thread>(['thread', thread.id], (old) => old && { ...old, suggested_label: null })
    await api.dismissLabelSuggestion(thread.id).catch(() => undefined)
  }
  return (
    <div className="flex flex-wrap items-center gap-x-3 gap-y-2 rounded-lg border border-line bg-surface px-3 py-2 text-sm">
      <Icon name="sparkle" className="shrink-0 text-accent" />
      <span className="flex min-w-0 flex-1 flex-wrap items-center gap-1.5">
        {t('assistant.labelHint')} <LabelChip label={label} />
      </span>
      <span className="flex gap-1.5">
        <button className="btn btn-primary min-h-8 px-3 py-1 text-sm" onClick={() => onAccept(label.id)}>{t('assistant.addLabel')}</button>
        <button className="btn btn-ghost min-h-8 px-2.5 py-1 text-sm" onClick={dismiss}>{t('assistant.dismiss')}</button>
      </span>
    </div>
  )
}

function SenderBanner({ thread }: { thread: Thread }) {
  const { t } = useTranslation()
  const screen = useScreen()
  const s = thread.sender!
  const name = s.name || s.email
  if (s.status === 'pending' || s.status === 'blocked') {
    return (
      <div className="flex flex-wrap items-center gap-x-3 gap-y-2 rounded-lg border border-[color-mix(in_srgb,var(--accent)_40%,var(--line))] bg-[color-mix(in_srgb,var(--accent)_8%,var(--surface))] px-3 py-2.5">
        <Icon name="screener" className="shrink-0 text-accent" />
        <span className="min-w-0 flex-1">
          {s.status === 'pending' ? <><b>{t('flow.ask', { name })}</b> <span className="text-sm text-muted">{t('flow.askBody')}</span></> : t('flow.blockedInfo', { name })}
        </span>
        <span className="flex gap-1.5">
          <button className="btn btn-primary min-h-9 px-3 py-1" onClick={() => screen(s, true)}>
            {s.status === 'pending' ? t('flow.yes') : t('flow.approve')}
          </button>
          {s.status === 'pending' && <button className="btn min-h-9 px-3 py-1" onClick={() => screen(s, false)}>{t('flow.no')}</button>}
        </span>
      </div>
    )
  }
  return (
    <div className="flex flex-wrap items-center gap-2 text-sm text-muted">
      <span>{t('flow.goesTo')}</span>
      <div className="flex rounded-lg border border-line p-0.5" role="radiogroup" aria-label={t('flow.goesTo')}>
        {BUCKETS.map((b) => (
          <button key={b} role="radio" aria-checked={s.bucket === b} onClick={() => s.bucket !== b && screen(s, true, b)}
            className={`rounded-md px-2 py-0.5 ${s.bucket === b ? 'bg-surface-2 font-semibold text-fg' : ''}`}>
            {t(`flow.buckets.${b}`)}
          </button>
        ))}
      </div>
    </div>
  )
}

/** Nota privada del hilo; se guarda al salir del campo. */
function NoteBox({ thread }: { thread: Thread }) {
  const { t } = useTranslation()
  const qc = useQueryClient()
  const [text, setText] = useState(thread.note)
  const saved = useRef(thread.note)
  async function save() {
    if (text.trim() === saved.current) return
    saved.current = text.trim()
    await api.setNote(thread.id, text).catch(() => undefined)
    qc.invalidateQueries({ queryKey: ['thread', thread.id] })
    qc.invalidateQueries({ queryKey: ['threads'] })
  }
  return (
    <label className="flex flex-col gap-1.5 rounded-lg border border-[color-mix(in_srgb,var(--warn)_45%,var(--line))] bg-[color-mix(in_srgb,var(--warn)_8%,var(--surface))] p-3">
      <span className="flex items-center gap-1.5 text-sm font-semibold"><Icon name="note" className="size-4" /> {t('flow.noteLabel')}</span>
      <textarea className="min-h-20 w-full resize-y bg-transparent outline-none" value={text} autoFocus={!thread.note}
        placeholder={t('flow.notePlaceholder')} maxLength={10000}
        onChange={(e) => setText(e.target.value)} onBlur={save} />
    </label>
  )
}

function ReplyKeys({ message, thread }: { message?: Message; thread: Thread }) {
  if (!message) return null
  return <ReplyListener message={message} thread={thread} />
}

function ReplyListener({ message, thread }: { message: Message; thread: Thread }) {
  const reply = useReply(message, thread)
  const latest = useRef(reply)
  latest.current = reply
  useEffect(() => {
    const on = (e: Event) => latest.current((e as CustomEvent<ReplyKind>).detail)
    window.addEventListener(REPLY_EVENT, on)
    return () => window.removeEventListener(REPLY_EVENT, on)
  }, [])
  return null
}

function MessageView({ message: m, thread, font, initiallyOpen }: { message: Message; thread: Thread; font: string; initiallyOpen: boolean }) {
  const { t, i18n } = useTranslation()
  const reply = useReply(m, thread)
  const many = m.to.length + m.cc.length > 1
  const [open, setOpen] = useState(initiallyOpen)
  const [shown, setShown] = useState(false)
  const images = imagePlan(m, shown)
  const name = m.from?.name || m.from?.email || '?'
  const files = m.attachments.filter((a) => !a.inline)
  const preview = (m.text ?? '').replace(/\s+/g, ' ').trim().slice(0, 140)

  return (
    <article className="card overflow-hidden">
      <button className="flex w-full items-center gap-3 px-4 py-3 text-left" aria-expanded={open} onClick={() => setOpen(!open)}>
        <span className="grid size-10 shrink-0 place-items-center rounded-full bg-surface-2 text-sm font-bold" aria-hidden="true">
          {initials(name)}
        </span>
        <span className="flex min-w-0 flex-1 flex-col">
          <span className="truncate font-semibold">{name}</span>
          <span className="truncate text-sm text-muted">
            {open ? <>{m.from?.email}{m.to.length > 0 && <> · {t('mail.to')} {people(m.to)}</>}</> : preview}
          </span>
        </span>
        {m.answered && <span className="shrink-0 self-start pt-0.5 text-muted" title={t('compose.answered')}>
          <Icon name="reply" className="size-4" /><span className="sr-only">{t('compose.answered')}</span>
        </span>}
        <time className="shrink-0 self-start text-sm text-muted tabular-nums" dateTime={new Date(m.date * 1000).toISOString()}>
          {open ? longDate(m.date, i18n.language) : shortDate(m.date, i18n.language)}
        </time>
      </button>
      {open && (
        <div className="flex flex-col gap-3 border-t border-line">
          {m.cc.length > 0 && <p className="px-4 pt-3 text-sm text-muted">{t('mail.cc')} {people(m.cc)}</p>}
          {m.trackers.length > 0 && (
            <p className="mx-4 mt-3 flex items-start gap-2 text-sm text-muted">
              <Icon name="shield" className="mt-0.5 size-4 shrink-0 text-good" />
              <span>{t('flow.trackers', { count: m.trackers.length, list: m.trackers.join(', ') })}</span>
            </p>
          )}
          {m.html && m.remote_images > 0 && <ImagesTrusted message={m} />}
          {m.html && images.blocked > 0 && <ImagesBlocked message={m} blocked={images.blocked} onShow={() => setShown(true)} />}
          {m.html ? (
            <EmailFrame html={m.html} images={images.load} font={font} title={m.subject} />
          ) : (
            <div className="whitespace-pre-wrap px-4 pb-4 pt-1 [overflow-wrap:anywhere]">
              {linkify(m.text ?? '').map((p, i) => p.href
                ? <a key={i} href={p.href} target="_blank" rel="noopener noreferrer" className="text-accent underline">{p.text}</a>
                : <span key={i}>{p.text}</span>)}
            </div>
          )}
          {files.length > 0 && (
            <ul className="flex flex-wrap gap-2 px-4 pb-4" aria-label={t('mail.attachments')}>
              {files.map((a) => (
                <li key={a.index}>
                  <a href={a.url} download={a.name} className="flex max-w-full items-center gap-2 rounded-lg border border-line bg-bg px-3 py-2 text-sm hover:border-muted">
                    <Icon name="clip" className="shrink-0 text-muted" />
                    <span className="min-w-0 truncate">{a.name}</span>
                    <small className="shrink-0 text-muted">{fileSize(a.size, i18n.language)}</small>
                    <Icon name="download" className="shrink-0 text-muted" />
                  </a>
                </li>
              ))}
            </ul>
          )}
          <div className="flex flex-wrap gap-1.5 border-t border-line px-3 py-2">
            <button className="btn btn-ghost px-3" onClick={() => reply('reply')}>
              <Icon name="reply" /> {t('compose.replyAction')}
            </button>
            {many && (
              <button className="btn btn-ghost px-3" onClick={() => reply('all')}>
                <Icon name="replyAll" /> {t('compose.replyAll')}
              </button>
            )}
            <button className="btn btn-ghost px-3" onClick={() => reply('forward')}>
              <Icon name="forward" /> {t('compose.forwardAction')}
            </button>
          </div>
        </div>
      )}
    </article>
  )
}

/**
 * Muestra el HTML de un correo aislado: iframe con sandbox (sin scripts) y CSP que
 * bloquea lo remoto. Se ajusta a la altura del contenido.
 */
function EmailFrame({ html, images, font, title }: { html: string; images: true | string[]; font: string; title: string }) {
  const ref = useRef<HTMLIFrameElement>(null)
  const [height, setHeight] = useState(200)
  const stack = FONTS[font as keyof typeof FONTS]?.stack ?? FONTS.atkinson.stack
  // La lista de servidores llega nueva en cada render: el efecto depende de su contenido.
  const loaded = images === true ? '*' : images.join(' ')

  useEffect(() => {
    const frame = ref.current
    if (!frame) return
    let ro: ResizeObserver | undefined
    const fit = () => {
      const doc = frame.contentDocument
      if (!doc?.documentElement) return
      setHeight(Math.max(60, doc.documentElement.scrollHeight))
      if (!ro && typeof ResizeObserver !== 'undefined') {
        ro = new ResizeObserver(() => setHeight(Math.max(60, doc.documentElement.scrollHeight)))
        ro.observe(doc.body)
      }
    }
    frame.addEventListener('load', fit)
    return () => {
      frame.removeEventListener('load', fit)
      ro?.disconnect()
    }
  }, [html, loaded])

  return (
    <div className="mx-4 mb-4 overflow-hidden rounded-lg border border-line bg-white">
      <iframe ref={ref} title={title} className="block w-full" style={{ height }}
        sandbox="allow-same-origin allow-popups allow-popups-to-escape-sandbox"
        srcDoc={emailDocument(html, { images, font: stack.replace(/"/g, "'") })} />
    </div>
  )
}
