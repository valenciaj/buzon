//! El flujo del modo Enfoque: filtro de remitentes, pilas, hilos pospuestos y notas.
//! Todo vive en Buzón; el servidor IMAP no se entera.

use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::Json;
use buzon_store::flow::{FlowChange, BUCKETS, STATUSES};
use buzon_store::screening::{self, KnownFilter, PatternError, MAX_RULES, RULE_KINDS, RULE_STATUSES};
use buzon_store::Id;
use serde::Deserialize;
use utoipa::IntoParams;

use crate::error::{ApiError, ApiResult, ErrorBody};
use crate::models::{
    FlowCountsOut, NoteInput, SenderDecision, SenderOut, SenderPage, SenderRuleCreated, SenderRuleInput, SenderRuleOut,
    SenderSummaryOut, ThreadsFlow,
};
use crate::routes::compose::valid_email;
use crate::routes::organize::{accounts_of, check_threads};
use crate::session::CurrentUser;
use crate::AppState;

/// Una nota no es un documento.
const MAX_NOTE: usize = 10_000;

#[derive(Deserialize, IntoParams)]
pub struct FlowParams {
    /// Solo esta cuenta. Sin ella, todas.
    pub account: Option<String>,
}

/// Cuántos hilos hay en cada bandeja y pila del modo Enfoque.
#[utoipa::path(get, path = "/api/v1/flow", tag = "flow", params(FlowParams),
    responses((status = 200, body = FlowCountsOut)))]
pub async fn counts(
    State(st): State<Arc<AppState>>,
    cu: CurrentUser,
    Query(p): Query<FlowParams>,
) -> ApiResult<Json<FlowCountsOut>> {
    let account = parse_account(p.account.as_deref())?;
    let udb = st.user_db(cu.user.id).await?;
    Ok(Json(udb.flow_counts(account).await?.into()))
}

#[derive(Deserialize, IntoParams)]
pub struct SenderParams {
    /// `pending`, `approved` o `blocked`. Sin él, todos.
    pub status: Option<String>,
    /// Solo quienes han escrito a esta cuenta. Sin ella, todas.
    pub account: Option<String>,
    /// Busca en la dirección y el nombre.
    pub q: Option<String>,
    /// Cuántos devolver (1 a 200). Sin él, todos.
    pub limit: Option<i64>,
    /// Cuántos saltarse, para paginar.
    pub offset: Option<i64>,
}

/// Remitentes con correo en la entrada, del que escribió último al primero. Con
/// `status=pending`, los que esperan aprobación. La cabecera `X-Total-Count` dice
/// cuántos hay en total con ese filtro, para paginar.
#[utoipa::path(get, path = "/api/v1/senders", tag = "flow", params(SenderParams),
    responses((status = 200, body = Vec<SenderSummaryOut>,
        headers(("X-Total-Count" = i64, description = "Total con ese filtro"))),
        (status = 400, body = ErrorBody)))]
pub async fn senders(
    State(st): State<Arc<AppState>>,
    cu: CurrentUser,
    Query(p): Query<SenderParams>,
) -> ApiResult<([(&'static str, String); 1], Json<Vec<SenderSummaryOut>>)> {
    if let Some(s) = &p.status {
        if !STATUSES.contains(&s.as_str()) {
            return Err(ApiError::bad_request("Ese estado no existe."));
        }
    }
    let account = parse_account(p.account.as_deref())?;
    let udb = st.user_db(cu.user.id).await?;
    let limit = p.limit.map_or(-1, |l| l.clamp(1, 200));
    let offset = p.offset.unwrap_or(0).max(0);
    let q: String = p.q.unwrap_or_default().chars().take(200).collect();
    let (total, list) = udb
        .senders_page(p.status.as_deref(), account, &q, limit, offset)
        .await?;
    Ok((
        [("x-total-count", total.to_string())],
        Json(list.into_iter().map(Into::into).collect()),
    ))
}

/// Aprueba o rechaza a un remitente, o cambia la bandeja a la que va su correo.
#[utoipa::path(put, path = "/api/v1/senders", tag = "flow", request_body = SenderDecision,
    responses((status = 200, body = SenderOut), (status = 400, body = ErrorBody)))]
pub async fn decide(
    State(st): State<Arc<AppState>>,
    cu: CurrentUser,
    Json(req): Json<SenderDecision>,
) -> ApiResult<Json<SenderOut>> {
    if !valid_email(req.email.trim()) {
        return Err(ApiError::bad_request("La dirección no es válida."));
    }
    if !STATUSES.contains(&req.status.as_str()) {
        return Err(ApiError::bad_request("Ese estado no existe."));
    }
    let bucket = req.bucket.unwrap_or_default();
    if !bucket.is_empty() && !BUCKETS.contains(&bucket.as_str()) {
        return Err(ApiError::bad_request("Esa bandeja no existe."));
    }
    let udb = st.user_db(cu.user.id).await?;
    let s = udb.decide_sender(&req.email, &req.status, &bucket).await?;
    for a in udb.accounts().await? {
        st.sync.emit(cu.user.id, a.id);
    }
    let _ = st.db.audit(Some(cu.user.id), "contact.screened", None).await;
    let data = serde_json::json!({ "email": s.email, "name": s.name, "status": s.status, "bucket": s.bucket });
    st.emit_hook(cu.user.id, "contact.screened", data).await;
    Ok(Json(s.into()))
}

#[derive(Deserialize, IntoParams)]
pub struct KnownParams {
    /// `pending`, `approved` o `blocked`. Sin él, todos.
    pub status: Option<String>,
    /// `principal`, `news` o `receipts`. Sin él, todas.
    pub bucket: Option<String>,
    /// Solo quienes han escrito a esta cuenta. Sin ella, todas.
    pub account: Option<String>,
    /// Busca en la dirección y el nombre.
    pub q: Option<String>,
    /// Cuántos devolver (1 a 200; 50 si no se dice).
    pub limit: Option<i64>,
    /// Cuántos saltarse, para paginar.
    pub offset: Option<i64>,
}

/// Todos los remitentes conocidos (tengan o no correo en la entrada), del último
/// decidido al primero. Para administrar a los aprobados y los rechazados.
#[utoipa::path(get, path = "/api/v1/senders/all", tag = "flow", params(KnownParams),
    responses((status = 200, body = SenderPage), (status = 400, body = ErrorBody)))]
pub async fn known(
    State(st): State<Arc<AppState>>,
    cu: CurrentUser,
    Query(p): Query<KnownParams>,
) -> ApiResult<Json<SenderPage>> {
    if let Some(s) = &p.status {
        if !STATUSES.contains(&s.as_str()) {
            return Err(ApiError::bad_request("Ese estado no existe."));
        }
    }
    if let Some(b) = &p.bucket {
        if !BUCKETS.contains(&b.as_str()) {
            return Err(ApiError::bad_request("Esa bandeja no existe."));
        }
    }
    let account = parse_account(p.account.as_deref())?;
    let limit = p.limit.unwrap_or(50).clamp(1, 200);
    let offset = p.offset.unwrap_or(0).max(0);
    let q: String = p.q.unwrap_or_default().chars().take(200).collect();
    let udb = st.user_db(cu.user.id).await?;
    let filter = KnownFilter {
        status: p.status.as_deref(),
        bucket: p.bucket.as_deref(),
        account,
        q: &q,
    };
    let (total, list) = udb.known_senders(&filter, limit, offset).await?;
    Ok(Json(SenderPage {
        total,
        senders: list.into_iter().map(Into::into).collect(),
    }))
}

/// Olvida lo decidido sobre un remitente: su próximo correo vuelve a pasar por el filtro
/// (y por las reglas). Lo que ya tiene en la entrada se queda en Principal.
#[utoipa::path(delete, path = "/api/v1/senders/{email}", tag = "flow",
    params(("email" = String, Path, description = "Dirección del remitente")),
    responses((status = 204), (status = 404, body = ErrorBody)))]
pub async fn forget(
    State(st): State<Arc<AppState>>,
    cu: CurrentUser,
    Path(email): Path<String>,
) -> ApiResult<StatusCode> {
    let udb = st.user_db(cu.user.id).await?;
    if !udb.forget_sender(&email).await? {
        return Err(ApiError::not_found("No se sabe nada de ese remitente."));
    }
    for a in udb.accounts().await? {
        st.sync.emit(cu.user.id, a.id);
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Reglas del filtro de remitentes, de la más nueva a la más antigua.
#[utoipa::path(get, path = "/api/v1/sender-rules", tag = "flow",
    responses((status = 200, body = Vec<SenderRuleOut>)))]
pub async fn rules(State(st): State<Arc<AppState>>, cu: CurrentUser) -> ApiResult<Json<Vec<SenderRuleOut>>> {
    let udb = st.user_db(cu.user.id).await?;
    Ok(Json(udb.sender_rules().await?.into_iter().map(Into::into).collect()))
}

/// Error con un código propio, para que la interfaz lo explique en su idioma.
fn pattern_error(e: PatternError) -> ApiError {
    let (code, msg) = match e {
        PatternError::Empty => ("pattern_empty", "Escribe el patrón.".to_string()),
        PatternError::TooLong => (
            "pattern_too_long",
            format!("El patrón no puede pasar de {} caracteres.", screening::MAX_PATTERN),
        ),
        PatternError::BadKind => ("bad_kind", "Ese tipo de regla no existe.".into()),
        PatternError::BadEmail => (
            "bad_email",
            "Escribe una dirección completa, como ana@ejemplo.es.".into(),
        ),
        PatternError::BadDomain => ("bad_domain", "Escribe un dominio, como ejemplo.es.".into()),
        PatternError::MatchesAll => (
            "matches_all",
            "Ese patrón vale para cualquier dirección. Hazlo más concreto.".into(),
        ),
        PatternError::BadRegex(why) => ("bad_regex", format!("La expresión regular no es válida: {why}")),
        PatternError::RegexTooBig => (
            "regex_too_big",
            "La expresión regular es demasiado compleja. Simplifícala.".into(),
        ),
    };
    ApiError::new(StatusCode::BAD_REQUEST, code, msg)
}

/// Crea una regla y la aplica a quienes esperan en «Por aprobar». A partir de ahí, decide
/// sobre quien escriba por primera vez. Si varias coinciden, manda la más concreta
/// (dirección, dominio más largo, comodín, regex) y, a igualdad, rechazar.
#[utoipa::path(post, path = "/api/v1/sender-rules", tag = "flow", request_body = SenderRuleInput,
    responses((status = 201, body = SenderRuleCreated), (status = 400, body = ErrorBody), (status = 409, body = ErrorBody)))]
pub async fn create_rule(
    State(st): State<Arc<AppState>>,
    cu: CurrentUser,
    Json(req): Json<SenderRuleInput>,
) -> ApiResult<(StatusCode, Json<SenderRuleCreated>)> {
    if !RULE_KINDS.contains(&req.kind.as_str()) {
        return Err(pattern_error(PatternError::BadKind));
    }
    if !RULE_STATUSES.contains(&req.status.as_str()) {
        return Err(ApiError::bad_request("Una regla aprueba o rechaza."));
    }
    let bucket = req.bucket.unwrap_or_default();
    if !bucket.is_empty() && !BUCKETS.contains(&bucket.as_str()) {
        return Err(ApiError::bad_request("Esa bandeja no existe."));
    }
    let pattern = screening::normalize(&req.kind, &req.pattern);
    screening::compile(&req.kind, &pattern).map_err(pattern_error)?;
    let udb = st.user_db(cu.user.id).await?;
    if udb.count_sender_rules().await? >= MAX_RULES {
        return Err(ApiError::bad_request(format!(
            "Como mucho puedes tener {MAX_RULES} reglas."
        )));
    }
    let (rule, applied) = udb
        .add_sender_rule(&req.kind, &pattern, &req.status, &bucket)
        .await
        .map_err(|e| match e {
            buzon_store::Error::Duplicate => ApiError::conflict("duplicate", "Ya tienes esa regla."),
            e => e.into(),
        })?;
    if applied > 0 {
        for a in udb.accounts().await? {
            st.sync.emit(cu.user.id, a.id);
        }
    }
    let _ = st.db.audit(Some(cu.user.id), "sender_rule.created", None).await;
    Ok((
        StatusCode::CREATED,
        Json(SenderRuleCreated {
            rule: rule.into(),
            applied,
        }),
    ))
}

/// Borra una regla. Lo que ya decidió se queda como está.
#[utoipa::path(delete, path = "/api/v1/sender-rules/{id}", tag = "flow",
    params(("id" = String, Path, description = "Id de la regla")),
    responses((status = 204), (status = 404, body = ErrorBody)))]
pub async fn delete_rule(
    State(st): State<Arc<AppState>>,
    cu: CurrentUser,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    let missing = || ApiError::not_found("Esa regla no existe.");
    let id: Id = id.parse().map_err(|_| missing())?;
    let udb = st.user_db(cu.user.id).await?;
    if !udb.delete_sender_rule(id).await? {
        return Err(missing());
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Mete o saca hilos de «Responder luego» y «Apartados», o los pospone.
#[utoipa::path(post, path = "/api/v1/threads/flow", tag = "flow", request_body = ThreadsFlow,
    responses((status = 204), (status = 400, body = ErrorBody)))]
pub async fn set_flow(
    State(st): State<Arc<AppState>>,
    cu: CurrentUser,
    Json(req): Json<ThreadsFlow>,
) -> ApiResult<StatusCode> {
    check_threads(&req.threads)?;
    if req.reply_later.is_none() && req.aside.is_none() && req.snooze_until.is_none() {
        return Err(ApiError::bad_request("No hay nada que cambiar."));
    }
    let snooze = match req.snooze_until {
        Some(0) => Some(None),
        Some(t) if t <= buzon_store::now() => return Err(ApiError::bad_request("Esa fecha ya ha pasado.")),
        Some(t) => Some(Some(t)),
        None => None,
    };
    let udb = st.user_db(cu.user.id).await?;
    udb.set_flow(
        &req.threads,
        FlowChange {
            reply_later: req.reply_later,
            aside: req.aside,
            snooze,
        },
    )
    .await?;
    for a in accounts_of(&udb, &req.threads).await? {
        st.sync.emit(cu.user.id, a);
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Guarda la nota privada de un hilo (vacía para quitarla).
#[utoipa::path(put, path = "/api/v1/threads/{id}/note", tag = "flow", request_body = NoteInput,
    params(("id" = String, Path, description = "Id del hilo")),
    responses((status = 204), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn set_note(
    State(st): State<Arc<AppState>>,
    cu: CurrentUser,
    Path(id): Path<String>,
    Json(req): Json<NoteInput>,
) -> ApiResult<StatusCode> {
    if req.note.chars().count() > MAX_NOTE {
        return Err(ApiError::bad_request("La nota es demasiado larga."));
    }
    let missing = || ApiError::not_found("Ese hilo no existe.");
    let id: Id = id.parse().map_err(|_| missing())?;
    let udb = st.user_db(cu.user.id).await?;
    if !udb.set_note(id, &req.note).await? {
        return Err(missing());
    }
    Ok(StatusCode::NO_CONTENT)
}

fn parse_account(a: Option<&str>) -> ApiResult<Option<Id>> {
    a.map(|a| {
        a.parse::<Id>()
            .map_err(|_| ApiError::not_found("Esa cuenta no existe."))
    })
    .transpose()
}
