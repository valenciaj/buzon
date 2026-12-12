// Llaves de acceso (passkeys, WebAuthn): de JSON en base64url a lo que pide el navegador y vuelta.
import type { NewPasskey, PasskeyAssertion } from './api'

interface Descriptor { type: 'public-key'; id: string }

export interface CreationOptionsJSON {
  challenge: string
  rp: { id: string; name: string }
  user: { id: string; name: string; displayName: string }
  pubKeyCredParams: { type: 'public-key'; alg: number }[]
  timeout?: number
  excludeCredentials?: Descriptor[]
  authenticatorSelection?: AuthenticatorSelectionCriteria
  attestation?: AttestationConveyancePreference
}

export interface RequestOptionsJSON {
  challenge: string
  rpId: string
  timeout?: number
  userVerification?: UserVerificationRequirement
  allowCredentials?: Descriptor[]
}

export function toB64url(buf: ArrayBuffer | Uint8Array): string {
  const bytes = buf instanceof Uint8Array ? buf : new Uint8Array(buf)
  let s = ''
  for (const b of bytes) s += String.fromCharCode(b)
  return btoa(s).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '')
}

export function fromB64url(s: string): Uint8Array<ArrayBuffer> {
  const b64 = s.replace(/-/g, '+').replace(/_/g, '/') + '==='.slice((s.length + 3) % 4)
  const bin = atob(b64)
  const out = new Uint8Array(bin.length)
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i)
  return out
}

/** ¿El navegador sabe usar llaves de acceso? */
export function passkeysSupported(): boolean {
  return typeof window !== 'undefined' && 'PublicKeyCredential' in window && !!navigator.credentials
}

/** El navegador o la persona han cancelado (o se acabó el tiempo): no es un error que mostrar. */
export function isCancel(e: unknown): boolean {
  return e instanceof DOMException && (e.name === 'NotAllowedError' || e.name === 'AbortError')
}

const descriptors = (list?: Descriptor[]) => list?.map((d) => ({ type: d.type, id: fromB64url(d.id) }))

/** Crea una llave con el navegador. Lanza `Error('unsupported')` si no da la clave pública. */
export async function createPasskey(o: CreationOptionsJSON, name: string): Promise<NewPasskey> {
  const cred = (await navigator.credentials.create({
    publicKey: {
      ...o,
      challenge: fromB64url(o.challenge),
      user: { ...o.user, id: fromB64url(o.user.id) },
      excludeCredentials: descriptors(o.excludeCredentials),
    },
  })) as PublicKeyCredential | null
  if (!cred) throw new DOMException('', 'NotAllowedError')
  const r = cred.response as AuthenticatorAttestationResponse
  const key = r.getPublicKey?.()
  if (!key || !r.getAuthenticatorData) throw new Error('unsupported')
  return {
    name,
    id: toB64url(cred.rawId),
    client_data_json: toB64url(r.clientDataJSON),
    authenticator_data: toB64url(r.getAuthenticatorData()),
    public_key: toB64url(key),
    public_key_algorithm: r.getPublicKeyAlgorithm(),
  }
}

/** Pide al navegador que firme el reto con una de sus llaves. */
export async function getPasskey(o: RequestOptionsJSON): Promise<PasskeyAssertion> {
  const cred = (await navigator.credentials.get({
    publicKey: { ...o, challenge: fromB64url(o.challenge), allowCredentials: descriptors(o.allowCredentials) },
  })) as PublicKeyCredential | null
  if (!cred) throw new DOMException('', 'NotAllowedError')
  const r = cred.response as AuthenticatorAssertionResponse
  return {
    id: toB64url(cred.rawId),
    client_data_json: toB64url(r.clientDataJSON),
    authenticator_data: toB64url(r.authenticatorData),
    signature: toB64url(r.signature),
  }
}

/** Un nombre por defecto para la llave, según el dispositivo. */
export function deviceName(): string {
  const ua = navigator.userAgent
  if (/iPhone/.test(ua)) return 'iPhone'
  if (/iPad/.test(ua)) return 'iPad'
  if (/Android/.test(ua)) return 'Android'
  if (/Mac OS X/.test(ua)) return 'Mac'
  if (/Windows/.test(ua)) return 'Windows'
  if (/Linux/.test(ua)) return 'Linux'
  return ''
}
