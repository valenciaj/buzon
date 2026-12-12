//! Asistente con Jev, el modelo de decisiones de TypeSafe AI: en vez de escribir texto,
//! elige entre opciones y dice con qué probabilidad.
//!
//! API: `POST https://api.typesafe.ai/v1/systemone` con `Authorization: Bearer <clave>` y
//! un JSON `{model, state, questions}`; responde `{model, answers, usage}`. Ver
//! <https://docs.typesafe.ai/api>.
//!
//! Reglas de la casa:
//! - Apagado salvo que el servidor tenga clave y el usuario lo active.
//! - Solo se envía lo mínimo: remitente y asunto (nunca el cuerpo ni los destinatarios).
//! - Sugiere; no decide. Solo pone etiquetas solo si el usuario elige el modo `auto`.
//! - Las reglas y filtros del usuario mandan.
//! - Si Jev falla o tarda, no pasa nada: se queda sin sugerencia.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use buzon_store::assistant::{LabelSuggestion, SenderSuggestion};
use buzon_store::organize::{apply_rules, RuleInput};
use buzon_store::{Id, UserDb};
use buzon_sync::HookEvent;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::Semaphore;

use crate::models::Assistant;
use crate::AppState;

/// Dirección de la API de TypeSafe.
pub const DEFAULT_URL: &str = "https://api.typesafe.ai/v1/systemone";
/// Alias del modelo estable más reciente.
pub const DEFAULT_MODEL: &str = "jev-latest";
/// Lo que se espera a Jev (suele tardar menos de medio segundo).
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(5);
/// Llamadas a la vez, para no saturar la cuenta de TypeSafe al llegar mucho correo.
const CONCURRENCY: usize = 4;
/// Por debajo de esto no se propone ninguna etiqueta.
pub const LABEL_MIN: f64 = 0.5;
/// En modo `auto`, desde aquí la etiqueta se pone sola.
pub const LABEL_AUTO: f64 = 0.85;
/// Etiquetas como mucho en una pregunta (Jev admite 255 opciones).
const MAX_LABELS: usize = 200;
/// Textos que se envían, recortados.
const MAX_TEXT: usize = 300;

/// Configuración de Jev.
#[derive(Debug, Clone)]
pub struct JevConfig {
    pub api_key: String,
    pub url: String,
    pub model: String,
    pub timeout: Duration,
}

/// Por qué no hay respuesta. Solo se registra: al usuario no le llega nunca.
#[derive(Debug, thiserror::Error)]
pub enum JevError {
    #[error("sin conexión o sin respuesta a tiempo: {0}")]
    Http(#[from] reqwest::Error),
    #[error("respondió {0}")]
    Status(u16),
    #[error("respuesta no válida: {0}")]
    Invalid(&'static str),
}

/// Respuesta a una pregunta.
#[derive(Debug, Clone, Deserialize)]
pub struct Answer {
    #[serde(rename = "type")]
    pub kind: String,
    pub choice: Option<String>,
    #[serde(default)]
    pub probabilities: HashMap<String, f64>,
    pub noul: Option<f64>,
}

#[derive(Debug, Deserialize)]
pub struct Reply {
    #[serde(default)]
    pub model: String,
    pub answers: HashMap<String, Answer>,
}

fn prob_ok(p: f64) -> bool {
    p.is_finite() && (0.0..=1.0).contains(&p)
}

impl Reply {
    /// La opción elegida y su probabilidad, si es una de las que se ofrecieron.
    fn choice(&self, q: &str, options: &[&str]) -> Result<(String, f64), JevError> {
        let a = self.answers.get(q).ok_or(JevError::Invalid("falta una respuesta"))?;
        let c = a.choice.as_deref().ok_or(JevError::Invalid("sin opción"))?;
        if a.kind != "choice" || !options.contains(&c) {
            return Err(JevError::Invalid("opción desconocida"));
        }
        let p = a.probabilities.get(c).copied().unwrap_or(0.0);
        if !prob_ok(p) || a.probabilities.values().any(|p| !prob_ok(*p)) {
            return Err(JevError::Invalid("probabilidad fuera de rango"));
        }
        Ok((c.to_string(), p))
    }

    fn noul(&self, q: &str) -> Result<f64, JevError> {
        let a = self.answers.get(q).ok_or(JevError::Invalid("falta una respuesta"))?;
        match a.noul {
            Some(p) if a.kind == "noul" && prob_ok(p) => Ok(p),
            _ => Err(JevError::Invalid("noul no válido")),
        }
    }
}

/// Recorta un texto que se va a enviar.
fn clip(s: &str) -> String {
    s.trim().chars().take(MAX_TEXT).collect()
}

/// Cliente de Jev.
pub struct Jev {
    cfg: JevConfig,
    http: reqwest::Client,
    slots: Semaphore,
    /// Dominios ya consultados: si son de correo público.
    public: Mutex<HashMap<String, bool>>,
}

impl Jev {
    pub fn new(cfg: JevConfig) -> Self {
        let http = reqwest::Client::builder()
            .timeout(cfg.timeout)
            .connect_timeout(cfg.timeout)
            .user_agent(concat!("Buzon/", env!("CARGO_PKG_VERSION")))
            .build()
            .unwrap_or_default();
        Jev {
            cfg,
            http,
            slots: Semaphore::new(CONCURRENCY),
            public: Mutex::new(HashMap::new()),
        }
    }

    /// Hace una pregunta a Jev.
    pub async fn ask(&self, state: Value, questions: Value) -> Result<Reply, JevError> {
        let _slot = self.slots.acquire().await.map_err(|_| JevError::Invalid("cerrado"))?;
        let res = self
            .http
            .post(&self.cfg.url)
            .bearer_auth(&self.cfg.api_key)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(json!({ "model": self.cfg.model, "state": state, "questions": questions }).to_string())
            .send()
            .await?;
        if !res.status().is_success() {
            return Err(JevError::Status(res.status().as_u16()));
        }
        let body = res.bytes().await?;
        let reply: Reply = serde_json::from_slice(&body).map_err(|_| JevError::Invalid("JSON inesperado"))?;
        Ok(reply)
    }

    /// Qué haría con alguien que escribe por primera vez: aprobarlo o no, y a qué bandeja.
    pub async fn screen_sender(
        &self,
        email: &str,
        name: &str,
        subject: &str,
        threads: i64,
    ) -> Result<SenderSuggestion, JevError> {
        let state = json!({
            "sender_name": clip(name),
            "sender_address": clip(email),
            "latest_subject": clip(subject),
            "conversations": threads,
        });
        let questions = json!({
            "decision": {
                "type": "choice",
                "instructions": "A new sender wrote to the user's inbox for the first time. Should the user \
                    let this sender's email in?",
                "criteria": {
                    "approve": "A real person, a company the user likely does business with, or a service \
                        the user signed up for (orders, accounts, newsletters they subscribed to).",
                    "block": "Unsolicited marketing, cold outreach, spam, scams or phishing."
                }
            },
            "bucket": {
                "type": "choice",
                "instructions": "If let in, where does this sender's email belong?",
                "criteria": {
                    "principal": "Personal or work conversations that deserve the user's attention.",
                    "news": "Newsletters, promotions, announcements, social and automatic notifications.",
                    "receipts": "Receipts, invoices, order and shipping confirmations, bills and payments."
                }
            }
        });
        let r = self.ask(state, questions).await?;
        let (decision, status_p) = r.choice("decision", &["approve", "block"])?;
        let (bucket, bucket_p) = r.choice("bucket", &["principal", "news", "receipts"])?;
        Ok(SenderSuggestion {
            email: email.to_lowercase(),
            status: if decision == "approve" { "approved" } else { "blocked" }.into(),
            status_p,
            bucket,
            bucket_p,
            model: r.model,
        })
    }

    /// Qué etiqueta del usuario le va a un mensaje. `None`: ninguna o no está segura.
    pub async fn pick_label(
        &self,
        from: &str,
        from_name: &str,
        subject: &str,
        labels: &[(Id, String)],
    ) -> Result<Option<(Id, f64)>, JevError> {
        let labels = &labels[..labels.len().min(MAX_LABELS)];
        if labels.is_empty() {
            return Ok(None);
        }
        let mut criteria = Map::new();
        for (i, (_, name)) in labels.iter().enumerate() {
            criteria.insert(
                format!("l{i}"),
                json!(format!("The user's label named \"{}\".", clip(name))),
            );
        }
        criteria.insert("none".into(), json!("None of the labels clearly fits this email."));
        let state = json!({ "sender_name": clip(from_name), "sender_address": clip(from), "subject": clip(subject) });
        let questions = json!({
            "label": {
                "type": "choice",
                "instructions": "The user files email under their own labels. Which label fits this email?",
                "criteria": criteria
            }
        });
        let keys: Vec<String> = criteria.keys().cloned().collect();
        let keys: Vec<&str> = keys.iter().map(String::as_str).collect();
        let r = self.ask(state, questions).await?;
        let (choice, p) = r.choice("label", &keys)?;
        let picked = choice
            .strip_prefix('l')
            .and_then(|i| i.parse::<usize>().ok())
            .and_then(|i| labels.get(i));
        Ok(picked.filter(|_| p >= LABEL_MIN).map(|(id, _)| (*id, p)))
    }

    /// De estos dominios, los que Jev cree de correo público (donde cada dirección es de
    /// alguien distinto). Lo que no sabe, por error o por tiempo, se da por no público.
    pub async fn public_domains(&self, hosts: &[String]) -> HashSet<String> {
        let mut out = HashSet::new();
        let mut ask = Vec::new();
        {
            let cache = self.public.lock().expect("mutex");
            for h in hosts {
                match cache.get(h) {
                    Some(true) => {
                        out.insert(h.clone());
                    }
                    Some(false) => {}
                    None => ask.push(h.clone()),
                }
            }
        }
        if ask.is_empty() {
            return out;
        }
        let mut questions = Map::new();
        for (i, h) in ask.iter().enumerate() {
            questions.insert(
                format!("d{i}"),
                json!({
                    "type": "noul",
                    "instructions": format!(
                        "Is \"{}\" a public email provider where unrelated people get their own addresses \
                         (like gmail.com), rather than one company or organization?",
                        clip(h)
                    ),
                }),
            );
        }
        match self.ask(json!({ "domains": ask }), Value::Object(questions)).await {
            Ok(r) => {
                let mut cache = self.public.lock().expect("mutex");
                for (i, h) in ask.iter().enumerate() {
                    if let Ok(p) = r.noul(&format!("d{i}")) {
                        cache.insert(h.clone(), p > 0.5);
                        if p > 0.5 {
                            out.insert(h.clone());
                        }
                    }
                }
            }
            Err(e) => tracing::warn!("asistente: dominios públicos: {e}"),
        }
        out
    }
}

/// Si el asistente está disponible y el usuario lo tiene encendido.
pub async fn enabled(st: &AppState, udb: &UserDb) -> bool {
    mode(st, udb).await != Assistant::Off
}

pub async fn mode(st: &AppState, udb: &UserDb) -> Assistant {
    if st.jev.is_none() {
        return Assistant::Off;
    }
    crate::prefs::load(udb).await.map(|p| p.assistant).unwrap_or_default()
}

/// Sugerencias para los remitentes por aprobar que aún no tienen. Devuelve cuántas se
/// han conseguido.
pub async fn suggest_senders(st: &AppState, udb: &UserDb, emails: &[String]) -> usize {
    let Some(jev) = &st.jev else { return 0 };
    let Ok(missing) = udb.pending_without_suggestion(emails).await else {
        return 0;
    };
    let asks = missing.iter().map(|email| async move {
        let Ok(Some((name, subject, threads))) = udb.sender_context(email).await else {
            return false;
        };
        match jev.screen_sender(email, &name, &subject, threads).await {
            Ok(s) => udb.save_sender_suggestion(&s).await.is_ok(),
            Err(e) => {
                tracing::warn!("asistente: remitente: {e}");
                false
            }
        }
    });
    futures::future::join_all(asks)
        .await
        .into_iter()
        .filter(|ok| *ok)
        .count()
}

/// Arranca la tarea que mira el correo nuevo.
pub fn start(st: Arc<AppState>) {
    if st.jev.is_none() {
        return;
    }
    tokio::spawn(async move {
        let mut rx = st.sync.subscribe_hooks();
        loop {
            match rx.recv().await {
                Ok(HookEvent::Received { user, message, .. }) => {
                    let st = st.clone();
                    tokio::spawn(async move { on_received(&st, user, message).await });
                }
                Ok(_) => {}
                Err(RecvError::Lagged(n)) => tracing::warn!("asistente: se saltó {n} avisos"),
                Err(RecvError::Closed) => return,
            }
        }
    });
}

/// Correo nuevo en la entrada: sugiere qué hacer con el remitente (si espera aprobación)
/// y qué etiqueta le va al hilo (si ningún filtro le pone una).
pub async fn on_received(st: &AppState, user: Id, message: Id) {
    let Some(jev) = &st.jev else { return };
    let Ok(udb) = st.user_db(user).await else { return };
    let mode = mode(st, &udb).await;
    if mode == Assistant::Off {
        return;
    }
    let Ok(Some(m)) = udb.message_brief(message).await else {
        return;
    };
    let Some(from) = &m.from else { return };
    let email = from.email.trim().to_lowercase();
    let pending = matches!(udb.sender(&email).await, Ok(Some(s)) if s.status == "pending");
    if pending {
        suggest_senders(st, &udb, std::slice::from_ref(&email)).await;
    }

    // Etiquetas: solo si el usuario tiene y ningún filtro suyo etiqueta este mensaje.
    let Ok(labels) = udb.labels().await else { return };
    if labels.is_empty() || udb.thread_labeled_or_suggested(m.thread).await.unwrap_or(true) {
        return;
    }
    let text = udb.message_text(message).await.unwrap_or_default();
    let rules = udb.rules().await.unwrap_or_default();
    let by_filter = apply_rules(
        &rules,
        &RuleInput {
            account_id: m.account,
            from: Some(from),
            to: &m.to,
            cc: &[],
            subject: &m.subject,
            text: &text,
        },
    );
    if !by_filter.labels.is_empty() {
        return;
    }
    let list: Vec<(Id, String)> = labels.into_iter().map(|l| (l.id, l.name)).collect();
    let name = from.name.as_deref().unwrap_or("");
    match jev.pick_label(&email, name, &m.subject, &list).await {
        Ok(Some((label, p))) => {
            if mode == Assistant::Auto && p >= LABEL_AUTO {
                if udb.label_threads(&[m.thread], &[label], &[]).await.is_ok() {
                    st.sync.emit(user, m.account);
                }
            } else {
                let s = LabelSuggestion {
                    thread: m.thread,
                    label,
                    probability: p,
                };
                if udb.save_label_suggestion(&s).await.is_ok() {
                    st.sync.emit(user, m.account);
                }
            }
        }
        Ok(None) => {}
        Err(e) => tracing::warn!("asistente: etiqueta: {e}"),
    }
}
