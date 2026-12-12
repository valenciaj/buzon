//! Asistente (Jev, de TypeSafe AI): sugerencias para «Por aprobar», reglas propuestas a
//! partir de lo ya decidido y etiquetas propuestas para el correo nuevo.
//!
//! Todo es opcional: hace falta que el servidor tenga Jev configurado y que el usuario lo
//! active en Ajustes. Solo sugiere; las decisiones las toma el usuario.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use buzon_store::assistant::is_public_domain;
use buzon_store::screening::RULE_KINDS;
use buzon_store::Id;

use crate::error::{ApiError, ApiResult, ErrorBody};
use crate::models::{RuleProposalDismiss, RuleProposalOut, SenderSuggestionOut, SuggestSendersInput};
use crate::session::CurrentUser;
use crate::{assistant, AppState};

/// Remitentes por petición, como una página de «Por aprobar».
const MAX_EMAILS: usize = 25;

fn off() -> ApiError {
    ApiError::conflict(
        "assistant_off",
        "El asistente está apagado. Actívalo en Ajustes › Apariencia (el servidor debe tener Jev configurado).",
    )
}

/// Qué haría el asistente con estos remitentes por aprobar. Pide a Jev lo que falte
/// (enviando solo el nombre, la dirección y el último asunto) y devuelve lo que haya.
/// Si Jev no responde a tiempo, esos remitentes se quedan sin sugerencia.
#[utoipa::path(post, path = "/api/v1/assistant/senders", tag = "assistant", request_body = SuggestSendersInput,
    responses((status = 200, body = Vec<SenderSuggestionOut>), (status = 400, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "Asistente apagado o no configurado")))]
pub async fn senders(
    State(st): State<Arc<AppState>>,
    cu: CurrentUser,
    Json(req): Json<SuggestSendersInput>,
) -> ApiResult<Json<Vec<SenderSuggestionOut>>> {
    if req.emails.len() > MAX_EMAILS {
        return Err(ApiError::bad_request(format!(
            "Como mucho {MAX_EMAILS} remitentes a la vez."
        )));
    }
    let udb = st.user_db(cu.user.id).await?;
    if !assistant::enabled(&st, &udb).await {
        return Err(off());
    }
    let emails: Vec<String> = req.emails.iter().map(|e| e.trim().to_lowercase()).collect();
    assistant::suggest_senders(&st, &udb, &emails).await;
    let found = udb.sender_suggestions(&emails).await?;
    Ok(Json(
        emails
            .iter()
            .filter_map(|e| found.get(e).cloned().map(Into::into))
            .collect(),
    ))
}

/// Reglas de remitentes que se deducen de lo que ya has decidido: varios remitentes de un
/// mismo dominio, o con el mismo buzón en dominios distintos, decididos igual. No propone
/// lo que ya cubren tus reglas, lo descartado ni los dominios de correo público.
#[utoipa::path(get, path = "/api/v1/assistant/rule-proposals", tag = "assistant",
    responses((status = 200, body = Vec<RuleProposalOut>),
        (status = 409, body = ErrorBody, description = "Asistente apagado o no configurado")))]
pub async fn rule_proposals(State(st): State<Arc<AppState>>, cu: CurrentUser) -> ApiResult<Json<Vec<RuleProposalOut>>> {
    let udb = st.user_db(cu.user.id).await?;
    if !assistant::enabled(&st, &udb).await {
        return Err(off());
    }
    let mut list = udb.rule_proposals().await?;
    // Jev reconoce más proveedores de correo público que la lista fija.
    if let Some(jev) = &st.jev {
        let hosts: Vec<String> = list
            .iter()
            .filter(|p| p.kind == "domain" && !is_public_domain(&p.pattern))
            .map(|p| p.pattern.clone())
            .collect();
        if !hosts.is_empty() {
            let public = jev.public_domains(&hosts).await;
            list.retain(|p| p.kind != "domain" || !public.contains(&p.pattern));
        }
    }
    Ok(Json(list.into_iter().map(Into::into).collect()))
}

/// No volver a proponer una regla.
#[utoipa::path(post, path = "/api/v1/assistant/rule-proposals/dismiss", tag = "assistant",
    request_body = RuleProposalDismiss, responses((status = 204), (status = 400, body = ErrorBody)))]
pub async fn dismiss_rule(
    State(st): State<Arc<AppState>>,
    cu: CurrentUser,
    Json(req): Json<RuleProposalDismiss>,
) -> ApiResult<StatusCode> {
    if !RULE_KINDS.contains(&req.kind.as_str()) || req.pattern.trim().is_empty() || req.pattern.len() > 256 {
        return Err(ApiError::bad_request("Esa regla no es válida."));
    }
    let udb = st.user_db(cu.user.id).await?;
    let pattern = buzon_store::screening::normalize(&req.kind, &req.pattern);
    udb.dismiss_rule_proposal(&req.kind, &pattern).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Descarta la etiqueta que el asistente propone para un hilo. Para aceptarla, ponla con
/// `POST /threads/labels`: la propuesta desaparece sola.
#[utoipa::path(delete, path = "/api/v1/threads/{id}/label-suggestion", tag = "assistant",
    params(("id" = String, Path, description = "Id del hilo")),
    responses((status = 204), (status = 404, body = ErrorBody)))]
pub async fn dismiss_label(
    State(st): State<Arc<AppState>>,
    cu: CurrentUser,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    let missing = || ApiError::not_found("Ese hilo no tiene etiqueta sugerida.");
    let id: Id = id.parse().map_err(|_| missing())?;
    let udb = st.user_db(cu.user.id).await?;
    if !udb.dismiss_label_suggestion(id).await? {
        return Err(missing());
    }
    Ok(StatusCode::NO_CONTENT)
}
