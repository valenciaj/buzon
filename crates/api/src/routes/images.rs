//! Imágenes remotas que se cargan solas: por mensaje, remitente, dominio o servidor.

use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use buzon_store::images::{normalize, KINDS};
use buzon_store::{Id, UserDb};

use crate::error::{ApiError, ApiResult, ErrorBody};
use crate::models::{ImageRuleOut, ImageTrustInput};
use crate::routes::compose::valid_email;
use crate::session::CurrentUser;
use crate::AppState;

/// Un mensaje no tiene tantos servidores de imágenes.
const MAX_VALUES: usize = 100;

/// Comprueba lo pedido y lo deja como se guarda. Los mensajes pasan de su id en Buzón a
/// su Message-ID, que no cambia aunque se muevan de carpeta.
async fn values(udb: &UserDb, req: &ImageTrustInput) -> ApiResult<Vec<String>> {
    if !KINDS.contains(&req.kind.as_str()) {
        return Err(ApiError::bad_request(
            "Solo se recuerda por mensaje, remitente, dominio o servidor.",
        ));
    }
    if req.values.is_empty() || req.values.len() > MAX_VALUES {
        return Err(ApiError::bad_request("Indica entre 1 y 100 valores."));
    }
    let mut out = Vec::with_capacity(req.values.len());
    for v in &req.values {
        let value = match req.kind.as_str() {
            "message" => {
                let id: Id = v
                    .trim()
                    .parse()
                    .map_err(|_| ApiError::not_found("Ese mensaje no existe."))?;
                udb.image_key(id)
                    .await?
                    .ok_or_else(|| ApiError::not_found("Ese mensaje no existe."))?
            }
            "sender" if !valid_email(v.trim()) => return Err(ApiError::bad_request("La dirección no es válida.")),
            "domain" | "host" if !buzon_sync::parse::valid_host(&normalize(&req.kind, v)) => {
                return Err(ApiError::bad_request("Ese nombre de dominio no es válido."))
            }
            kind => normalize(kind, v),
        };
        out.push(value);
    }
    Ok(out)
}

/// Remitentes, dominios y servidores cuyas imágenes se cargan solas.
#[utoipa::path(get, path = "/api/v1/images/trust", tag = "mail",
    responses((status = 200, body = [ImageRuleOut])))]
pub async fn list(State(st): State<Arc<AppState>>, cu: CurrentUser) -> ApiResult<Json<Vec<ImageRuleOut>>> {
    let udb = st.user_db(cu.user.id).await?;
    Ok(Json(udb.image_rules().await?.into_iter().map(Into::into).collect()))
}

/// Carga solas, a partir de ahora, las imágenes remotas de unos mensajes, remitentes,
/// dominios (y sus subdominios) o servidores.
#[utoipa::path(post, path = "/api/v1/images/trust", tag = "mail", request_body = ImageTrustInput,
    responses((status = 204), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn trust(
    State(st): State<Arc<AppState>>,
    cu: CurrentUser,
    Json(req): Json<ImageTrustInput>,
) -> ApiResult<StatusCode> {
    let udb = st.user_db(cu.user.id).await?;
    let list = values(&udb, &req).await?;
    udb.trust_images(&req.kind, &list).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Deja de cargar solas esas imágenes: vuelven a bloquearse hasta que las pidas.
#[utoipa::path(post, path = "/api/v1/images/untrust", tag = "mail", request_body = ImageTrustInput,
    responses((status = 204), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn untrust(
    State(st): State<Arc<AppState>>,
    cu: CurrentUser,
    Json(req): Json<ImageTrustInput>,
) -> ApiResult<StatusCode> {
    let udb = st.user_db(cu.user.id).await?;
    let list = values(&udb, &req).await?;
    udb.untrust_images(&req.kind, &list).await?;
    Ok(StatusCode::NO_CONTENT)
}
