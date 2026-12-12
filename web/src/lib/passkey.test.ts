import { describe, expect, it } from 'vitest'
import { fromB64url, toB64url } from './passkey'

describe('base64url', () => {
  it('ida y vuelta sin relleno', () => {
    for (const n of [0, 1, 2, 3, 31, 32, 65]) {
      const bytes = Uint8Array.from({ length: n }, (_, i) => (i * 37 + 251) % 256)
      const s = toB64url(bytes)
      expect(s).not.toMatch(/[+/=]/)
      expect(Array.from(fromB64url(s))).toEqual(Array.from(bytes))
    }
  })
})
