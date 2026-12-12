//! Comprobaciones de WebAuthn (llaves de acceso) sin dependencias externas.
//!
//! Se pide al navegador una atestación `none`, así que no hace falta leer CBOR: al crear la
//! llave, la web envía la clave pública en DER (`getPublicKey()`) y los datos del
//! autenticador (`getAuthenticatorData()`). Al entrar se comprueba la firma con `ring`.

use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use base64::Engine;
use ring::signature::{self, UnparsedPublicKey};
use serde::Deserialize;
use sha2::{Digest, Sha256};

/// Algoritmos COSE admitidos: ES256, EdDSA y RS256.
pub const ALGS: [i64; 3] = [-7, -8, -257];

/// Bits de `flags` en los datos del autenticador.
const UP: u8 = 0x01;
const UV: u8 = 0x04;
const AT: u8 = 0x40;

pub fn b64(bytes: &[u8]) -> String {
    B64.encode(bytes)
}

pub fn unb64(s: &str) -> Option<Vec<u8>> {
    B64.decode(s.trim_end_matches('=')).ok()
}

#[derive(Deserialize)]
struct ClientData {
    #[serde(rename = "type")]
    kind: String,
    challenge: String,
    origin: String,
    #[serde(default, rename = "crossOrigin")]
    cross_origin: bool,
}

/// Dónde se usan las llaves: el dominio (`rp_id`) y el origen que debe firmar el navegador.
pub struct Rp {
    pub id: String,
    /// `None`: sin URL pública configurada, vale cualquier origen de ese dominio.
    pub origin: Option<String>,
}

impl Rp {
    fn origin_ok(&self, origin: &str) -> bool {
        match &self.origin {
            Some(o) => o == origin,
            None => host_of(origin).is_some_and(|h| h == self.id),
        }
    }
}

/// Dominio de una URL, sin puerto.
pub fn host_of(url: &str) -> Option<String> {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let host = rest.split(['/', '?', '#']).next()?;
    let host = host.rsplit_once('@').map_or(host, |(_, h)| h);
    let host = if host.starts_with('[') {
        host.split_inclusive(']').next()?
    } else {
        host.split(':').next()?
    };
    (!host.is_empty()).then(|| host.to_ascii_lowercase())
}

/// Lo que se saca de los datos del autenticador.
pub struct AuthData {
    pub flags: u8,
    pub sign_count: u32,
    /// Id de la credencial, si vienen datos de credencial nueva (al crearla).
    pub credential_id: Option<Vec<u8>>,
}

impl AuthData {
    pub fn user_verified(&self) -> bool {
        self.flags & UV != 0
    }
}

/// Comprueba `clientDataJSON` (tipo, reto y origen) y devuelve su reto.
pub fn check_client_data(raw: &[u8], kind: &str, rp: &Rp) -> Result<String, &'static str> {
    let cd: ClientData = serde_json::from_slice(raw).map_err(|_| "clientDataJSON no válido")?;
    if cd.kind != kind {
        return Err("tipo de operación incorrecto");
    }
    if cd.cross_origin || !rp.origin_ok(&cd.origin) {
        return Err("origen no permitido");
    }
    Ok(cd.challenge)
}

/// Lee y comprueba los datos del autenticador: dominio y presencia del usuario.
pub fn check_auth_data(raw: &[u8], rp: &Rp) -> Result<AuthData, &'static str> {
    if raw.len() < 37 {
        return Err("datos del autenticador demasiado cortos");
    }
    if raw[..32] != Sha256::digest(rp.id.as_bytes())[..] {
        return Err("la llave es de otro dominio");
    }
    let flags = raw[32];
    if flags & UP == 0 {
        return Err("falta la presencia del usuario");
    }
    let sign_count = u32::from_be_bytes([raw[33], raw[34], raw[35], raw[36]]);
    let mut credential_id = None;
    if flags & AT != 0 {
        // aaguid (16) + longitud (2) + id
        let len_at = 37 + 16;
        let len = raw
            .get(len_at..len_at + 2)
            .map(|b| u16::from_be_bytes([b[0], b[1]]) as usize)
            .ok_or("datos de credencial incompletos")?;
        let id = raw
            .get(len_at + 2..len_at + 2 + len)
            .ok_or("datos de credencial incompletos")?;
        credential_id = Some(id.to_vec());
    }
    Ok(AuthData {
        flags,
        sign_count,
        credential_id,
    })
}

/// Comprueba la firma de `authenticatorData || SHA-256(clientDataJSON)`.
pub fn verify_signature(alg: i64, spki: &[u8], auth_data: &[u8], client_data: &[u8], sig: &[u8]) -> bool {
    let Some(key) = spki_key(spki) else {
        return false;
    };
    let algorithm: &dyn signature::VerificationAlgorithm = match alg {
        -7 => &signature::ECDSA_P256_SHA256_ASN1,
        -8 => &signature::ED25519,
        -257 => &signature::RSA_PKCS1_2048_8192_SHA256,
        _ => return false,
    };
    let mut msg = auth_data.to_vec();
    msg.extend_from_slice(&Sha256::digest(client_data));
    UnparsedPublicKey::new(algorithm, key).verify(&msg, sig).is_ok()
}

/// Comprueba que la clave pública se puede usar con su algoritmo.
pub fn key_ok(alg: i64, spki: &[u8]) -> bool {
    match (alg, spki_key(spki)) {
        (-7, Some(k)) => k.len() == 65 && k[0] == 0x04,
        (-8, Some(k)) => k.len() == 32,
        (-257, Some(k)) => k.len() > 64,
        _ => false,
    }
}

/// Saca la clave del `SubjectPublicKeyInfo` (el contenido del BIT STRING), que es lo que
/// espera `ring`: el punto sin comprimir (P-256), los 32 bytes (Ed25519) o `RSAPublicKey`.
fn spki_key(der: &[u8]) -> Option<&[u8]> {
    let (tag, body, rest) = der_item(der)?;
    if tag != 0x30 || !rest.is_empty() {
        return None;
    }
    let (tag, _alg, rest) = der_item(body)?;
    if tag != 0x30 {
        return None;
    }
    let (tag, bits, rest) = der_item(rest)?;
    if tag != 0x03 || !rest.is_empty() || bits.first() != Some(&0) {
        return None;
    }
    Some(&bits[1..])
}

/// Un elemento DER: (etiqueta, contenido, lo que queda).
fn der_item(b: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let tag = *b.first()?;
    let first = *b.get(1)? as usize;
    let (len, head) = if first < 0x80 {
        (first, 2)
    } else {
        let n = first & 0x7f;
        if n == 0 || n > 3 {
            return None;
        }
        let mut len = 0usize;
        for i in 0..n {
            len = (len << 8) | *b.get(2 + i)? as usize;
        }
        (len, 2 + n)
    };
    let body = b.get(head..head + len)?;
    Some((tag, body, &b[head + len..]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::rand::SystemRandom;
    use ring::signature::{EcdsaKeyPair, Ed25519KeyPair, KeyPair, ECDSA_P256_SHA256_ASN1_SIGNING};

    const P256_SPKI_HEAD: [u8; 26] = [
        0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08, 0x2a, 0x86, 0x48,
        0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00,
    ];
    const ED_SPKI_HEAD: [u8; 12] = [0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00];

    fn rp() -> Rp {
        Rp {
            id: "correo.test".into(),
            origin: Some("https://correo.test".into()),
        }
    }

    fn auth_data(flags: u8, count: u32) -> Vec<u8> {
        let mut a = Sha256::digest(b"correo.test").to_vec();
        a.push(flags);
        a.extend_from_slice(&count.to_be_bytes());
        a
    }

    #[test]
    fn p256_signatures_verify() {
        let rng = SystemRandom::new();
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &rng).unwrap();
        let kp = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8.as_ref(), &rng).unwrap();
        let mut spki = P256_SPKI_HEAD.to_vec();
        spki.extend_from_slice(kp.public_key().as_ref());
        assert!(key_ok(-7, &spki));
        let ad = auth_data(UP | UV, 3);
        let cd = br#"{"type":"webauthn.get","challenge":"abc","origin":"https://correo.test"}"#;
        let mut msg = ad.clone();
        msg.extend_from_slice(&Sha256::digest(cd));
        let sig = kp.sign(&rng, &msg).unwrap();
        assert!(verify_signature(-7, &spki, &ad, cd, sig.as_ref()));
        assert!(!verify_signature(-7, &spki, &auth_data(UP, 3), cd, sig.as_ref()));
        assert!(!verify_signature(-8, &spki, &ad, cd, sig.as_ref()));
    }

    #[test]
    fn ed25519_signatures_verify() {
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
        let kp = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
        let mut spki = ED_SPKI_HEAD.to_vec();
        spki.extend_from_slice(kp.public_key().as_ref());
        assert!(key_ok(-8, &spki));
        let ad = auth_data(UP, 0);
        let cd = b"{}";
        let mut msg = ad.clone();
        msg.extend_from_slice(&Sha256::digest(cd));
        assert!(verify_signature(-8, &spki, &ad, cd, kp.sign(&msg).as_ref()));
    }

    #[test]
    fn client_and_auth_data_are_checked() {
        let ok = br#"{"type":"webauthn.get","challenge":"abc","origin":"https://correo.test"}"#;
        assert_eq!(check_client_data(ok, "webauthn.get", &rp()).unwrap(), "abc");
        assert!(check_client_data(ok, "webauthn.create", &rp()).is_err());
        let evil = br#"{"type":"webauthn.get","challenge":"abc","origin":"https://malo.test"}"#;
        assert!(check_client_data(evil, "webauthn.get", &rp()).is_err());

        let loose = Rp {
            id: "localhost".into(),
            origin: None,
        };
        let dev = br#"{"type":"webauthn.get","challenge":"x","origin":"http://localhost:5173"}"#;
        assert!(check_client_data(dev, "webauthn.get", &loose).is_ok());

        assert!(check_auth_data(&auth_data(UP, 1), &rp()).is_ok());
        assert!(check_auth_data(&auth_data(UV, 1), &rp()).is_err());
        let mut other = auth_data(UP, 1);
        other[0] ^= 1;
        assert!(check_auth_data(&other, &rp()).is_err());

        let mut with_cred = auth_data(UP | AT, 0);
        with_cred.extend_from_slice(&[0; 16]);
        with_cred.extend_from_slice(&[0, 3, 7, 8, 9]);
        assert_eq!(
            check_auth_data(&with_cred, &rp()).unwrap().credential_id,
            Some(vec![7, 8, 9])
        );
    }

    #[test]
    fn hosts() {
        assert_eq!(host_of("https://Correo.Test:8443/x").as_deref(), Some("correo.test"));
        assert_eq!(host_of("http://localhost:5173").as_deref(), Some("localhost"));
        assert_eq!(host_of("localhost:3000").as_deref(), Some("localhost"));
    }
}
