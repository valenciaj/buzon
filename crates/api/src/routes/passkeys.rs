//! Llaves de acceso (passkeys): entrar con la huella, la cara o el PIN del dispositivo.
//!
//! Crear una llave: `POST /me/passkeys/options` y, con lo que devuelva el navegador,
//! `POST /me/passkeys`. Entrar: `POST /auth/passkey/options` y `POST /auth/passkey/login`.
//! La llave sustituye a la contraseña y al código 2FA: exige verificar al usuario en el
//! dispositivo (huella, cara o PIN).

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::Json;
use buzon_store::passkeys::{NewPasskey, Passkey};
use buzon_store::{crypto, now, Id};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use utoipa::ToSchema;

use crate::error::{ApiError, ApiResult, ErrorBody};
use crate::models::Me;
use crate::session::{self, CurrentUser};
use crate::webauthn::{self, b64, unb64, Rp};
use crate::{prefs, AppState};

/// Tiempo para usar el reto.
const CHALLENGE_TTL: i64 = 5 * 60;
const TIMEOUT_MS: i64 = 120_000;
/// Llaves por usuario, como mucho.
const MAX_PASSKEYS: usize = 20;

pub(crate) struct Pending {
    /// Usuario que crea la llave; `None` al entrar.
    user: Option<Id>,
    expires: i64,
}

#[derive(Serialize, ToSchema)]
pub struct PasskeyOut {
    #[schema(value_type = String)]
    pub id: Id,
    pub name: String,
    pub created_at: i64,
    pub last_used_at: Option<i64>,
}

impl From<Passkey> for PasskeyOut {
    fn from(p: Passkey) -> Self {
        PasskeyOut {
            id: p.id,
            name: p.name,
            created_at: p.created_at,
            last_used_at: p.last_used_at,
        }
    }
}

/// Lo que devuelve `navigator.credentials.create()`, en base64url.
#[derive(Deserialize, ToSchema)]
pub struct NewPasskeyIn {
    /// Nombre para reconocerla, por ejemplo «Portátil».
    #[serde(default)]
    pub name: String,
    /// `rawId` de la credencial.
    pub id: String,
    pub client_data_json: String,
    /// `response.getAuthenticatorData()`.
    pub authenticator_data: String,
    /// `response.getPublicKey()` (DER).
    pub public_key: String,
    /// `response.getPublicKeyAlgorithm()`.
    pub public_key_algorithm: i64,
}

/// Lo que devuelve `navigator.credentials.get()`, en base64url.
#[derive(Deserialize, ToSchema)]
pub struct PasskeyLogin {
    pub id: String,
    pub client_data_json: String,
    pub authenticator_data: String,
    pub signature: String,
}

/// Dominio de las llaves: el de la URL pública o, si no hay, el de la petición.
async fn rp(st: &AppState, headers: &HeaderMap) -> ApiResult<Rp> {
    let url = st.public_url().await?;
    if let Some(id) = (!url.is_empty()).then(|| webauthn::host_of(&url)).flatten() {
        return Ok(Rp { id, origin: Some(url) });
    }
    let host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .and_then(webauthn::host_of)
        .ok_or_else(|| ApiError::bad_request("Falta la URL pública de Buzón."))?;
    Ok(Rp { id: host, origin: None })
}

fn new_challenge(st: &AppState, user: Option<Id>) -> String {
    let challenge = crypto::random_token();
    let mut p = st.passkey_pending.lock().expect("mutex");
    let t = now();
    p.retain(|_, v| v.expires > t);
    p.insert(
        challenge.clone(),
        Pending {
            user,
            expires: t + CHALLENGE_TTL,
        },
    );
    challenge
}

/// Gasta el reto: solo vale una vez y para quien lo pidió.
fn take_challenge(st: &AppState, challenge: &str, user: Option<Id>) -> bool {
    let mut p = st.passkey_pending.lock().expect("mutex");
    match p.remove(challenge) {
        Some(v) => v.user == user && v.expires > now(),
        None => false,
    }
}

fn field(s: &str) -> ApiResult<Vec<u8>> {
    unb64(s).ok_or_else(|| ApiError::bad_request("Datos de la llave mal codificados."))
}

fn rejected(why: &str) -> ApiError {
    tracing::info!("llave de acceso rechazada: {why}");
    ApiError::new(
        StatusCode::UNAUTHORIZED,
        "invalid_passkey",
        "No se ha podido comprobar la llave de acceso. Inténtalo de nuevo.",
    )
}

/// Llaves de acceso del usuario.
#[utoipa::path(get, path = "/api/v1/me/passkeys", tag = "me",
    responses((status = 200, body = Vec<PasskeyOut>), (status = 401, body = ErrorBody)))]
pub async fn list(State(st): State<Arc<AppState>>, cu: CurrentUser) -> ApiResult<Json<Vec<PasskeyOut>>> {
    Ok(Json(
        st.db.passkeys(cu.user.id).await?.into_iter().map(Into::into).collect(),
    ))
}

/// Opciones para `navigator.credentials.create()` (formato JSON de WebAuthn, en base64url).
#[utoipa::path(post, path = "/api/v1/me/passkeys/options", tag = "me",
    responses((status = 200, body = Object), (status = 401, body = ErrorBody)))]
pub async fn register_options(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    cu: CurrentUser,
) -> ApiResult<Json<Value>> {
    let rp = rp(&st, &headers).await?;
    let existing = st.db.passkeys(cu.user.id).await?;
    if existing.len() >= MAX_PASSKEYS {
        return Err(ApiError::conflict(
            "too_many",
            format!("Como mucho {MAX_PASSKEYS} llaves de acceso."),
        ));
    }
    let challenge = new_challenge(&st, Some(cu.user.id));
    let exclude: Vec<Value> = existing
        .iter()
        .map(|p| json!({"type": "public-key", "id": b64(&p.credential_id)}))
        .collect();
    Ok(Json(json!({
        "challenge": challenge,
        "rp": {"id": rp.id, "name": "Buzón"},
        "user": {
            "id": b64(cu.user.id.as_bytes()),
            "name": cu.user.username,
            "displayName": cu.user.username,
        },
        "pubKeyCredParams": webauthn::ALGS.iter().map(|a| json!({"type": "public-key", "alg": a})).collect::<Vec<_>>(),
        "timeout": TIMEOUT_MS,
        "excludeCredentials": exclude,
        "authenticatorSelection": {"residentKey": "required", "requireResidentKey": true, "userVerification": "required"},
        "attestation": "none",
    })))
}

/// Guarda la llave que ha creado el navegador.
#[utoipa::path(post, path = "/api/v1/me/passkeys", tag = "me", request_body = NewPasskeyIn,
    responses((status = 200, body = PasskeyOut), (status = 400, body = ErrorBody), (status = 401, body = ErrorBody)))]
pub async fn register(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    cu: CurrentUser,
    Json(req): Json<NewPasskeyIn>,
) -> ApiResult<Json<PasskeyOut>> {
    let rp = rp(&st, &headers).await?;
    let raw_id = field(&req.id)?;
    let client_data = field(&req.client_data_json)?;
    let auth_data = field(&req.authenticator_data)?;
    let public_key = field(&req.public_key)?;
    let bad = |why: &str| {
        tracing::info!("llave de acceso no guardada: {why}");
        ApiError::bad_request("El navegador ha devuelto una llave de acceso no válida.")
    };
    let challenge = webauthn::check_client_data(&client_data, "webauthn.create", &rp).map_err(bad)?;
    if !take_challenge(&st, &challenge, Some(cu.user.id)) {
        return Err(bad("reto desconocido o caducado"));
    }
    let ad = webauthn::check_auth_data(&auth_data, &rp).map_err(bad)?;
    if !ad.user_verified() {
        return Err(bad("sin verificación del usuario"));
    }
    if ad.credential_id.as_deref() != Some(raw_id.as_slice()) {
        return Err(bad("el id de la credencial no coincide"));
    }
    if !webauthn::key_ok(req.public_key_algorithm, &public_key) {
        return Err(ApiError::bad_request(
            "Este dispositivo usa un tipo de llave que Buzón no admite.",
        ));
    }
    if st.db.passkey_by_credential(&raw_id).await?.is_some() {
        return Err(ApiError::conflict(
            "passkey_exists",
            "Esa llave de acceso ya está guardada.",
        ));
    }
    let name: String = req.name.trim().chars().take(60).collect();
    let name = if name.is_empty() {
        "Llave de acceso".to_string()
    } else {
        name
    };
    let p = st
        .db
        .create_passkey(NewPasskey {
            user: cu.user.id,
            credential_id: &raw_id,
            public_key: &public_key,
            alg: req.public_key_algorithm,
            sign_count: ad.sign_count as i64,
            name: &name,
        })
        .await?;
    st.db.audit(Some(cu.user.id), "passkey.created", Some(&name)).await?;
    Ok(Json(p.into()))
}

/// Borra una llave de acceso.
#[utoipa::path(delete, path = "/api/v1/me/passkeys/{id}", tag = "me",
    responses((status = 204), (status = 404, body = ErrorBody)))]
pub async fn remove(State(st): State<Arc<AppState>>, cu: CurrentUser, Path(id): Path<String>) -> ApiResult<StatusCode> {
    let missing = || ApiError::not_found("Esa llave de acceso no existe.");
    let id: Id = id.parse().map_err(|_| missing())?;
    if !st.db.delete_passkey(cu.user.id, id).await? {
        return Err(missing());
    }
    st.db.audit(Some(cu.user.id), "passkey.deleted", None).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Opciones para `navigator.credentials.get()`: un reto para entrar con una llave.
#[utoipa::path(post, path = "/api/v1/auth/passkey/options", tag = "auth",
    responses((status = 200, body = Object)))]
pub async fn login_options(State(st): State<Arc<AppState>>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let rp = rp(&st, &headers).await?;
    Ok(Json(json!({
        "challenge": new_challenge(&st, None),
        "rpId": rp.id,
        "timeout": TIMEOUT_MS,
        "userVerification": "required",
        "allowCredentials": [],
    })))
}

/// Entra con una llave de acceso. No pide contraseña ni código 2FA.
#[utoipa::path(post, path = "/api/v1/auth/passkey/login", tag = "auth", request_body = PasskeyLogin,
    responses(
        (status = 200, body = Me, description = "Sesión iniciada; se envía la cookie `buzon_session`"),
        (status = 401, body = ErrorBody, description = "`invalid_passkey`"),
        (status = 423, body = ErrorBody, description = "Cuenta bloqueada por demasiados intentos"),
    ))]
pub async fn login(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<PasskeyLogin>,
) -> ApiResult<(HeaderMap, Json<Me>)> {
    let rp = rp(&st, &headers).await?;
    let raw_id = field(&req.id)?;
    let client_data = field(&req.client_data_json)?;
    let auth_data = field(&req.authenticator_data)?;
    let sig = field(&req.signature)?;

    let challenge = webauthn::check_client_data(&client_data, "webauthn.get", &rp).map_err(rejected)?;
    if !take_challenge(&st, &challenge, None) {
        return Err(rejected("reto desconocido o caducado"));
    }
    let Some(pk) = st.db.passkey_by_credential(&raw_id).await? else {
        return Err(ApiError::new(
            StatusCode::UNAUTHORIZED,
            "unknown_passkey",
            "Esa llave de acceso no está guardada en Buzón. Entra con tu contraseña.",
        ));
    };
    let ad = webauthn::check_auth_data(&auth_data, &rp).map_err(rejected)?;
    if !ad.user_verified() {
        return Err(rejected("sin verificación del usuario"));
    }
    if !webauthn::verify_signature(pk.alg, &pk.public_key, &auth_data, &client_data, &sig) {
        return Err(rejected("firma incorrecta"));
    }
    let count = ad.sign_count as i64;
    // Un contador que no avanza puede ser una llave clonada (si el autenticador lo usa).
    if (count != 0 || pk.sign_count != 0) && count <= pk.sign_count {
        return Err(rejected("contador de firmas repetido"));
    }
    let user = st
        .db
        .user_by_id(pk.user_id)
        .await?
        .ok_or_else(|| rejected("usuario borrado"))?;
    if let Some(until) = user.locked_until.filter(|t| *t > now()) {
        let mins = (until - now() + 59) / 60;
        return Err(ApiError::new(
            StatusCode::LOCKED,
            "locked",
            format!("Demasiados intentos fallidos. Prueba de nuevo en {mins} min."),
        ));
    }
    st.db.touch_passkey(pk.id, count).await?;
    st.db.reset_failed_logins(user.id).await?;
    st.db.audit(Some(user.id), "auth.login.passkey", Some(&pk.name)).await?;
    let cookie = session::start(&st, &user, &headers).await?;
    let udb = st.user_db(user.id).await?;
    Ok((cookie, Json(Me::new(&user, prefs::load(&udb).await?, st.jev.is_some()))))
}
