import { describe, expect, it } from 'vitest'
import type { Mailbox } from './api'
import { actionsFor, boxKey, customFolders, snoozeOptions, dayGroup, emailDocument, fileSize, imagePlan, initials, linkify, parseBox, shortDate, unreadByRole } from './mail'

const mb = (p: Partial<Mailbox>): Mailbox => ({
  id: 'x', account_id: 'a', name: 'INBOX', delimiter: '/', role: null, total: 0, unread: 0, ...p,
})

describe('carpetas', () => {
  it('lee y escribe la carpeta de la URL', () => {
    expect(parseBox(null)).toEqual({ role: 'inbox' })
    expect(parseBox('sent')).toEqual({ role: 'sent' })
    expect(parseBox('m:abc')).toEqual({ mailbox: 'abc' })
    expect(parseBox('nada')).toEqual({ role: 'inbox' })
    expect(boxKey({ mailbox: 'abc' })).toBe('m:abc')
    expect(parseBox('l:xyz')).toEqual({ label: 'xyz' })
    expect(boxKey({ label: 'xyz' })).toBe('l:xyz')
    expect(parseBox('v:screener')).toEqual({ view: 'screener' })
    expect(boxKey({ view: 'reply_later' })).toBe('v:reply_later')
    expect(parseBox('v:nada')).toEqual({ role: 'inbox' })
    expect(parseBox('p:today')).toEqual({ page: 'today' })
    expect(boxKey({ page: 'followups' })).toBe('p:followups')
    expect(parseBox('p:nada')).toEqual({ role: 'inbox' })
  })
  it('propone cuándo posponer', () => {
    const keys = (d: Date) => snoozeOptions(d).map((o) => o.key)
    // Martes por la mañana: esta tarde, mañana, el sábado y el lunes.
    const tue = new Date(2026, 9, 27, 10, 0)
    expect(keys(tue)).toEqual(['tonight', 'tomorrow', 'weekend', 'nextWeek'])
    const o = snoozeOptions(tue)
    expect(o[0].at).toEqual(new Date(2026, 9, 27, 18, 0))
    expect(o[2].at).toEqual(new Date(2026, 9, 31, 9, 0))
    expect(o[3].at).toEqual(new Date(2026, 10, 2, 8, 0))
    // Viernes por la noche: sin «esta tarde» ni «fin de semana».
    expect(keys(new Date(2026, 9, 30, 21, 0))).toEqual(['tomorrow', 'nextWeek'])
    // Domingo: el lunes es mañana y también «la semana que viene».
    expect(snoozeOptions(new Date(2026, 10, 1, 20, 0)).at(-1)!.at).toEqual(new Date(2026, 10, 2, 8, 0))
  })
  it('ofrece las acciones que tienen sentido en cada carpeta', () => {
    expect(actionsFor('inbox')).toEqual(['archive', 'trash', 'junk'])
    expect(actionsFor(null)).toEqual(['archive', 'trash', 'junk'])
    expect(actionsFor('archive')).toEqual(['inbox', 'trash', 'junk'])
    expect(actionsFor('trash')).toEqual(['inbox', 'delete'])
    expect(actionsFor('junk')).toEqual(['inbox', 'delete'])
    expect(actionsFor('sent')).toEqual(['trash'])
  })
  it('suma no leídos por tipo y lista las carpetas propias', () => {
    const list = [
      mb({ id: '1', role: 'inbox', unread: 2 }),
      mb({ id: '2', role: 'inbox', unread: 3, account_id: 'b' }),
      mb({ id: '3', name: 'Viajes' }),
      mb({ id: '4', name: 'Facturas' }),
    ]
    expect(unreadByRole(list).inbox).toBe(5)
    expect(unreadByRole(list, 'b').inbox).toBe(3)
    expect(customFolders(list).map((m) => m.name)).toEqual(['Facturas', 'Viajes'])
  })
})

describe('textos', () => {
  it('iniciales', () => {
    expect(initials('María López García')).toBe('MG')
    expect(initials('ana')).toBe('A')
    expect(initials('')).toBe('?')
  })
  it('fechas cortas y grupos por día', () => {
    const now = new Date(2026, 9, 28, 12, 0)
    const ts = (d: Date) => d.getTime() / 1000
    expect(shortDate(ts(new Date(2026, 9, 28, 9, 5)), 'es', now)).toBe('09:05')
    expect(shortDate(ts(new Date(2026, 9, 27, 9, 5)), 'es', now)).toBe('ayer')
    expect(shortDate(ts(new Date(2026, 2, 3)), 'es', now)).toBe('3 mar')
    expect(dayGroup(ts(new Date(2026, 9, 28, 1)), now)).toBe('today')
    expect(dayGroup(ts(new Date(2026, 9, 24)), now)).toBe('week')
    expect(dayGroup(ts(new Date(2026, 5, 1)), now)).toBe('older')
  })
  it('tamaños', () => {
    expect(fileSize(900, 'es')).toBe('900 B')
    expect(fileSize(1536, 'es')).toBe('1,5 KB')
  })
  it('enlaces en texto plano', () => {
    expect(linkify('Mira https://ejemplo.es/a. O escribe a yo@ejemplo.es')).toEqual([
      { text: 'Mira ' },
      { text: 'https://ejemplo.es/a', href: 'https://ejemplo.es/a' },
      { text: '. O escribe a ' },
      { text: 'yo@ejemplo.es', href: 'mailto:yo@ejemplo.es' },
    ])
  })
})

describe('lector', () => {
  it('bloquea lo remoto salvo que se pidan las imágenes', () => {
    const blocked = emailDocument('<p>hola</p>', { images: false, font: 'serif' })
    expect(blocked).toContain("img-src 'self' data:;")
    expect(blocked).toContain("default-src 'none'")
    expect(emailDocument('', { images: true, font: 'serif' })).toContain('https: http:')
    const some = emailDocument('', { images: ['img.x.es', 'mal host', "x.es'; script-src *"], font: 'serif' })
    expect(some).toContain("img-src 'self' data: https://img.x.es:* http://img.x.es:*;")
    expect(some).not.toContain('script-src')
    expect(emailDocument('', { images: [], font: 'serif' })).toContain("img-src 'self' data:;")
  })

  it('decide qué imágenes remotas se cargan', () => {
    const hosts = [
      { host: 'img.x.es', images: 2, trusted: true },
      { host: 'cdn.y.es', images: 1, trusted: false },
    ]
    const m = { remote_images: 3, images: { trusted_by: null, hosts } }
    expect(imagePlan(m, false)).toEqual({ load: ['img.x.es'], blocked: 1 })
    expect(imagePlan(m, true)).toEqual({ load: true, blocked: 0 })
    const sender = { ...m, images: { trusted_by: { kind: 'sender' as const, value: 'a@x.es' }, hosts } }
    expect(imagePlan(sender, false)).toEqual({ load: true, blocked: 0 })
    expect(imagePlan({ remote_images: 2, images: { trusted_by: null, hosts: [] } }, false)).toEqual({ load: [], blocked: 2 })
  })
})
