//! Lo que guarda el asistente (Jev, de TypeSafe AI): sugerencias para «Por aprobar»,
//! etiquetas propuestas para hilos y reglas de remitentes deducidas de lo ya decidido.
//!
//! Aquí no se llama a ningún servicio: solo se guarda y se calcula lo que no necesita
//! la IA. Las reglas manuales siempre mandan: quien ya cumple una regla nunca llega a
//! «Por aprobar» y un hilo que un filtro ha etiquetado no recibe etiqueta sugerida.

use std::collections::{BTreeMap, HashMap, HashSet};

use sqlx::Row;

use crate::flow::BUCKETS;
use crate::mail::{b, id_of};
use crate::screening::{compile, normalize};
use crate::{now, Id, Result, UserDb};

/// Remitentes decididos que hacen falta, como mínimo, para proponer una regla.
pub const MIN_SENDERS: usize = 3;
/// Propuestas como mucho en cada lista.
pub const MAX_PROPOSALS: usize = 20;

/// Proveedores donde cada dirección es de una persona distinta: una regla por dominio
/// aprobaría o rechazaría a medio mundo. El asistente descarta además los que reconozca.
pub const PUBLIC_DOMAINS: [&str; 32] = [
    "gmail.com",
    "googlemail.com",
    "outlook.com",
    "outlook.es",
    "hotmail.com",
    "hotmail.es",
    "live.com",
    "msn.com",
    "yahoo.com",
    "yahoo.es",
    "ymail.com",
    "icloud.com",
    "me.com",
    "mac.com",
    "aol.com",
    "proton.me",
    "protonmail.com",
    "pm.me",
    "gmx.com",
    "gmx.es",
    "gmx.de",
    "gmx.net",
    "web.de",
    "mail.com",
    "zoho.com",
    "yandex.com",
    "yandex.ru",
    "tutanota.com",
    "tuta.io",
    "fastmail.com",
    "telefonica.net",
    "orange.es",
];

/// Lo que el asistente haría con un remitente que espera aprobación.
#[derive(Debug, Clone, PartialEq)]
pub struct SenderSuggestion {
    pub email: String,
    /// `approved` o `blocked`.
    pub status: String,
    /// Probabilidad de `status`, de 0 a 1.
    pub status_p: f64,
    /// `principal`, `news` o `receipts`.
    pub bucket: String,
    pub bucket_p: f64,
    /// Versión del modelo que respondió.
    pub model: String,
}

/// Etiqueta propuesta para un hilo.
#[derive(Debug, Clone, PartialEq)]
pub struct LabelSuggestion {
    pub thread: Id,
    pub label: Id,
    pub probability: f64,
}

/// Regla de remitentes que se deduce de lo ya decidido.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleProposal {
    /// `domain` o `wildcard`.
    pub kind: String,
    pub pattern: String,
    /// `approved` o `blocked`.
    pub status: String,
    /// Vacía si los aprobados van a bandejas distintas.
    pub bucket: String,
    /// Remitentes decididos que la cumplen (como mucho unos pocos de ejemplo).
    pub examples: Vec<String>,
    pub count: usize,
}

fn suggestion_from_row(r: &sqlx::sqlite::SqliteRow) -> Result<SenderSuggestion> {
    Ok(SenderSuggestion {
        email: r.try_get("email")?,
        status: r.try_get("status")?,
        status_p: r.try_get("status_p")?,
        bucket: r.try_get("bucket")?,
        bucket_p: r.try_get("bucket_p")?,
        model: r.try_get("model")?,
    })
}

impl UserDb {
    /// Guarda (o renueva) lo que el asistente sugiere para un remitente.
    pub async fn save_sender_suggestion(&self, s: &SenderSuggestion) -> Result<()> {
        if !["approved", "blocked"].contains(&s.status.as_str()) || !BUCKETS.contains(&s.bucket.as_str()) {
            return Ok(());
        }
        sqlx::query(
            "INSERT INTO sender_suggestions (email, status, status_p, bucket, bucket_p, model, created_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?) ON CONFLICT (email) DO UPDATE SET status = excluded.status, \
             status_p = excluded.status_p, bucket = excluded.bucket, bucket_p = excluded.bucket_p, \
             model = excluded.model, created_at = excluded.created_at",
        )
        .bind(s.email.trim().to_lowercase())
        .bind(&s.status)
        .bind(s.status_p.clamp(0.0, 1.0))
        .bind(&s.bucket)
        .bind(s.bucket_p.clamp(0.0, 1.0))
        .bind(&s.model)
        .bind(now())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Sugerencias de los remitentes que siguen por aprobar, por dirección.
    pub async fn sender_suggestions(&self, emails: &[String]) -> Result<HashMap<String, SenderSuggestion>> {
        let mut out = HashMap::new();
        for e in emails {
            let row = sqlx::query(
                "SELECT g.* FROM sender_suggestions g JOIN senders s ON s.email = g.email \
                 WHERE g.email = ? AND s.status = 'pending'",
            )
            .bind(e.trim())
            .fetch_optional(&self.pool)
            .await?;
            if let Some(r) = row {
                let s = suggestion_from_row(&r)?;
                out.insert(s.email.clone(), s);
            }
        }
        Ok(out)
    }

    /// De estas direcciones, las que esperan aprobación y aún no tienen sugerencia.
    pub async fn pending_without_suggestion(&self, emails: &[String]) -> Result<Vec<String>> {
        let mut out = Vec::new();
        for e in emails {
            let missing: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM senders WHERE email = ?1 AND status = 'pending') \
                 AND NOT EXISTS (SELECT 1 FROM sender_suggestions WHERE email = ?1)",
            )
            .bind(e.trim())
            .fetch_one(&self.pool)
            .await?;
            if missing {
                out.push(e.trim().to_lowercase());
            }
        }
        Ok(out)
    }

    /// Nombre y último asunto de un remitente, lo único que se le cuenta al asistente.
    pub async fn sender_context(&self, email: &str) -> Result<Option<(String, String, i64)>> {
        let row = sqlx::query(
            "SELECT s.name, \
             (SELECT m.subject FROM messages m WHERE m.from_addr = s.email COLLATE NOCASE ORDER BY m.date DESC LIMIT 1) AS subject, \
             (SELECT COUNT(DISTINCT m.thread_id) FROM messages m WHERE m.from_addr = s.email COLLATE NOCASE) AS threads \
             FROM senders s WHERE s.email = ?",
        )
        .bind(email.trim())
        .fetch_optional(&self.pool)
        .await?;
        row.map(|r| {
            Ok((
                r.try_get("name")?,
                r.try_get::<Option<String>, _>("subject")?.unwrap_or_default(),
                r.try_get("threads")?,
            ))
        })
        .transpose()
    }

    /// Guarda la etiqueta propuesta para un hilo, si el hilo y la etiqueta existen.
    pub async fn save_label_suggestion(&self, s: &LabelSuggestion) -> Result<()> {
        sqlx::query(
            "INSERT INTO label_suggestions (thread_id, label_id, probability, created_at) \
             SELECT ?1, ?2, ?3, ?4 WHERE EXISTS (SELECT 1 FROM threads WHERE id = ?1) \
             AND EXISTS (SELECT 1 FROM labels WHERE id = ?2) \
             AND NOT EXISTS (SELECT 1 FROM thread_labels WHERE thread_id = ?1) \
             ON CONFLICT (thread_id) DO UPDATE SET label_id = excluded.label_id, \
             probability = excluded.probability, created_at = excluded.created_at",
        )
        .bind(b(s.thread))
        .bind(b(s.label))
        .bind(s.probability.clamp(0.0, 1.0))
        .bind(now())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// La etiqueta propuesta para un hilo, si aún no la tiene.
    pub async fn label_suggestion(&self, thread: Id) -> Result<Option<LabelSuggestion>> {
        let row = sqlx::query(
            "SELECT g.label_id, g.probability FROM label_suggestions g WHERE g.thread_id = ? \
             AND NOT EXISTS (SELECT 1 FROM thread_labels tl WHERE tl.thread_id = g.thread_id AND tl.label_id = g.label_id)",
        )
        .bind(b(thread))
        .fetch_optional(&self.pool)
        .await?;
        row.map(|r| {
            Ok(LabelSuggestion {
                thread,
                label: id_of(&r, "label_id")?,
                probability: r.try_get("probability")?,
            })
        })
        .transpose()
    }

    /// Descarta la etiqueta propuesta. Devuelve si había una.
    pub async fn dismiss_label_suggestion(&self, thread: Id) -> Result<bool> {
        let r = sqlx::query("DELETE FROM label_suggestions WHERE thread_id = ?")
            .bind(b(thread))
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() > 0)
    }

    /// Si el hilo ya tiene alguna etiqueta o una propuesta (entonces no se le propone otra).
    pub async fn thread_labeled_or_suggested(&self, thread: Id) -> Result<bool> {
        Ok(sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM thread_labels WHERE thread_id = ?1) \
             OR EXISTS (SELECT 1 FROM label_suggestions WHERE thread_id = ?1)",
        )
        .bind(b(thread))
        .fetch_one(&self.pool)
        .await?)
    }

    /// Texto de un mensaje, para comprobar los filtros antes de sugerir nada.
    pub async fn message_text(&self, message: Id) -> Result<String> {
        let t: Option<Option<String>> = sqlx::query_scalar("SELECT text FROM message_bodies WHERE message_id = ?")
            .bind(b(message))
            .fetch_optional(&self.pool)
            .await?;
        Ok(t.flatten().unwrap_or_default())
    }

    /// No volver a proponer esta regla.
    pub async fn dismiss_rule_proposal(&self, kind: &str, pattern: &str) -> Result<()> {
        sqlx::query("INSERT OR IGNORE INTO rule_proposals_dismissed (kind, pattern, created_at) VALUES (?, ?, ?)")
            .bind(kind)
            .bind(pattern)
            .bind(now())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Reglas que se deducen de lo ya decidido: varios remitentes del mismo dominio (o
    /// con el mismo nombre de buzón en dominios distintos) decididos igual. No propone
    /// lo que ya cubren las reglas, lo descartado ni dominios de correo público.
    pub async fn rule_proposals(&self) -> Result<Vec<RuleProposal>> {
        let rows = sqlx::query("SELECT email, status, bucket FROM senders WHERE status IN ('approved', 'blocked')")
            .fetch_all(&self.pool)
            .await?;
        let decided: Vec<(String, String, String)> = rows
            .iter()
            .map(|r| Ok((r.try_get("email")?, r.try_get("status")?, r.try_get("bucket")?)))
            .collect::<Result<_>>()?;
        let dismissed: HashSet<(String, String)> = sqlx::query("SELECT kind, pattern FROM rule_proposals_dismissed")
            .fetch_all(&self.pool)
            .await?
            .iter()
            .map(|r| Ok((r.try_get("kind")?, r.try_get("pattern")?)))
            .collect::<Result<_>>()?;
        let rules = self.sender_rules().await?;
        let set = crate::screening::RuleSet::new(rules.clone());
        let existing: HashSet<(String, String)> = rules.into_iter().map(|r| (r.kind, r.pattern)).collect();

        let mut by_domain: BTreeMap<String, Vec<&(String, String, String)>> = BTreeMap::new();
        let mut by_local: BTreeMap<String, Vec<&(String, String, String)>> = BTreeMap::new();
        for d in &decided {
            if let Some((local, host)) = d.0.rsplit_once('@') {
                by_domain.entry(base_domain(host)).or_default().push(d);
                by_local.entry(local.to_string()).or_default().push(d);
            }
        }
        let mut out = Vec::new();
        let mut consider = |kind: &str, pattern: String, group: &[&(String, String, String)], local: bool| {
            if group.len() < MIN_SENDERS {
                return;
            }
            let status = &group[0].1;
            if group.iter().any(|g| &g.1 != status) {
                return;
            }
            let bucket = if status == "approved" && group.iter().all(|g| g.2 == group[0].2) {
                group[0].2.clone()
            } else {
                String::new()
            };
            // Mismo buzón en dominios distintos («newsletter@…»): solo si se rechazan o
            // van todos a Novedades o Recibos; «info@» aprobado en tres sitios no dice nada.
            if local {
                let hosts: HashSet<&str> = group
                    .iter()
                    .filter_map(|g| g.0.rsplit_once('@').map(|(_, h)| h))
                    .collect();
                if hosts.len() < MIN_SENDERS
                    || (status == "approved" && !matches!(bucket.as_str(), "news" | "receipts"))
                {
                    return;
                }
            }
            let pattern = normalize(kind, &pattern);
            if compile(kind, &pattern).is_err()
                || existing.contains(&(kind.to_string(), pattern.clone()))
                || dismissed.contains(&(kind.to_string(), pattern.clone()))
            {
                return;
            }
            // Ya lo deciden las reglas que hay.
            if group
                .iter()
                .all(|g| set.find(&g.0).is_some_and(|r| &r.status == status))
            {
                return;
            }
            out.push(RuleProposal {
                kind: kind.to_string(),
                pattern,
                status: status.clone(),
                bucket,
                examples: group.iter().take(3).map(|g| g.0.clone()).collect(),
                count: group.len(),
            });
        };
        for (host, group) in &by_domain {
            if !is_public_domain(host) {
                consider("domain", host.clone(), group, false);
            }
        }
        for (local, group) in &by_local {
            if local.chars().filter(|c| c.is_alphabetic()).count() >= 3 && !local.contains(['*', '?']) {
                consider("wildcard", format!("{local}@*"), group, true);
            }
        }
        out.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.pattern.cmp(&b.pattern)));
        out.truncate(MAX_PROPOSALS);
        Ok(out)
    }
}

/// El dominio que se registra: `mail.tienda.es` → `tienda.es`, `x.shop.co.uk` → `shop.co.uk`.
pub fn base_domain(host: &str) -> String {
    let parts: Vec<&str> = host.split('.').collect();
    let n = parts.len();
    if n <= 2 {
        return host.to_string();
    }
    let second = parts[n - 2];
    let take =
        if parts[n - 1].len() == 2 && ["co", "com", "org", "net", "gob", "gov", "edu", "ac", "nom"].contains(&second) {
            3
        } else {
            2
        };
    parts[n.saturating_sub(take)..].join(".")
}

/// Dominio de correo público (o subdominio suyo).
pub fn is_public_domain(host: &str) -> bool {
    let host = host.trim().to_lowercase();
    PUBLIC_DOMAINS
        .iter()
        .any(|d| host == *d || host.strip_suffix(d).is_some_and(|h| h.ends_with('.')))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mail::Addr;

    #[tokio::test]
    async fn suggestions_are_kept_only_while_pending() {
        let (_d, db, _acc) = crate::organize::tests::db().await;
        let addr = |e: &str| Addr {
            name: Some("Tienda".into()),
            email: e.into(),
        };
        assert!(db
            .screen_sender(&addr("ofertas@tienda.es"), "news", true)
            .await
            .unwrap());
        let emails = vec!["ofertas@tienda.es".to_string(), "nadie@x.es".to_string()];
        assert_eq!(
            db.pending_without_suggestion(&emails).await.unwrap(),
            vec!["ofertas@tienda.es"]
        );
        db.save_sender_suggestion(&SenderSuggestion {
            email: "Ofertas@Tienda.es".into(),
            status: "approved".into(),
            status_p: 1.4,
            bucket: "news".into(),
            bucket_p: 0.8,
            model: "jev-1.14.0".into(),
        })
        .await
        .unwrap();
        assert!(db.pending_without_suggestion(&emails).await.unwrap().is_empty());
        let got = db.sender_suggestions(&emails).await.unwrap();
        let s = &got["ofertas@tienda.es"];
        assert_eq!((s.bucket.as_str(), s.status_p), ("news", 1.0));
        // Algo raro de la IA no se guarda.
        db.save_sender_suggestion(&SenderSuggestion {
            bucket: "spam".into(),
            ..s.clone()
        })
        .await
        .unwrap();
        assert_eq!(
            db.sender_suggestions(&emails).await.unwrap()["ofertas@tienda.es"].bucket,
            "news"
        );
        // Una vez decidido, deja de sugerirse.
        db.decide_sender("ofertas@tienda.es", "approved", "news").await.unwrap();
        assert!(db.sender_suggestions(&emails).await.unwrap().is_empty());
        let (name, _, _) = db.sender_context("ofertas@tienda.es").await.unwrap().unwrap();
        assert_eq!(name, "Tienda");
    }

    #[tokio::test]
    async fn label_suggestion_goes_away_when_labeled() {
        let (_d, db, acc) = crate::organize::tests::db().await;
        let mb = db.upsert_mailbox(acc, "INBOX", None, Some("inbox")).await.unwrap();
        let m = crate::organize::tests::msg(acc, mb.id, 1, "<a@x>", "Factura de octubre", "luz@x.es", "hola");
        let thread = db.insert_message(&m).await.unwrap();
        let label = db.save_label(None, "Casa", "#888888").await.unwrap();
        assert!(!db.thread_labeled_or_suggested(thread).await.unwrap());
        db.save_label_suggestion(&LabelSuggestion {
            thread,
            label,
            probability: 0.9,
        })
        .await
        .unwrap();
        assert!(db.thread_labeled_or_suggested(thread).await.unwrap());
        assert_eq!(db.label_suggestion(thread).await.unwrap().unwrap().label, label);
        assert_eq!(db.message_text(m.id).await.unwrap(), "hola");
        db.label_threads(&[thread], &[label], &[]).await.unwrap();
        assert!(db.label_suggestion(thread).await.unwrap().is_none());
        db.label_threads(&[thread], &[], &[label]).await.unwrap();
        assert!(!db.thread_labeled_or_suggested(thread).await.unwrap());
        // Etiqueta inexistente: no se guarda.
        db.save_label_suggestion(&LabelSuggestion {
            thread,
            label: Id::new(),
            probability: 0.9,
        })
        .await
        .unwrap();
        assert!(db.label_suggestion(thread).await.unwrap().is_none());
        db.save_label_suggestion(&LabelSuggestion {
            thread,
            label,
            probability: 0.9,
        })
        .await
        .unwrap();
        assert!(db.dismiss_label_suggestion(thread).await.unwrap());
        assert!(!db.dismiss_label_suggestion(thread).await.unwrap());
    }

    #[tokio::test]
    async fn rules_are_proposed_from_past_decisions() {
        let (_d, db, _acc) = crate::organize::tests::db().await;
        for e in ["a@tienda.es", "b@tienda.es", "c@mail.tienda.es"] {
            db.decide_sender(e, "approved", "receipts").await.unwrap();
        }
        for e in ["x@spam.biz", "y@spam.biz", "z@spam.biz"] {
            db.decide_sender(e, "blocked", "").await.unwrap();
        }
        // Mezcla: no se propone nada para este dominio.
        for (e, s) in [
            ("1@mix.es", "approved"),
            ("2@mix.es", "blocked"),
            ("3@mix.es", "approved"),
        ] {
            db.decide_sender(e, s, "").await.unwrap();
        }
        for e in ["ana@gmail.com", "luis@gmail.com", "eva@gmail.com"] {
            db.decide_sender(e, "approved", "").await.unwrap();
        }
        for e in ["newsletter@uno.es", "newsletter@dos.es", "newsletter@tres.es"] {
            db.decide_sender(e, "approved", "news").await.unwrap();
        }
        for e in ["info@uno.com", "info@dos.com", "info@tres.com"] {
            db.decide_sender(e, "approved", "principal").await.unwrap();
        }
        let p = db.rule_proposals().await.unwrap();
        let find = |pattern: &str| p.iter().find(|r| r.pattern == pattern);
        assert_eq!(find("spam.biz").unwrap().status, "blocked");
        // c@mail.tienda.es cuenta para tienda.es: la regla vale también para subdominios.
        let t = find("tienda.es").unwrap();
        assert_eq!((t.count, t.bucket.as_str(), t.kind.as_str()), (3, "receipts", "domain"));
        assert!(find("mix.es").is_none());
        assert!(find("gmail.com").is_none());
        let n = find("newsletter@*").unwrap();
        assert_eq!((n.kind.as_str(), n.bucket.as_str(), n.count), ("wildcard", "news", 3));
        assert!(find("info@*").is_none());

        // Lo que ya cubre una regla y lo descartado no se vuelve a proponer.
        db.add_sender_rule("domain", "spam.biz", "blocked", "").await.unwrap();
        db.dismiss_rule_proposal("wildcard", "newsletter@*").await.unwrap();
        let p = db.rule_proposals().await.unwrap();
        assert!(!p.iter().any(|r| r.pattern == "spam.biz" || r.pattern == "newsletter@*"));
        assert_eq!(base_domain("x.shop.co.uk"), "shop.co.uk");
        assert_eq!(base_domain("mail.tienda.es"), "tienda.es");
        assert!(is_public_domain("Gmail.com") && is_public_domain("eu.proton.me") && !is_public_domain("tienda.es"));
    }
}
