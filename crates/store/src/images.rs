//! Imágenes remotas que se cargan solas, sin pulsar «Mostrar imágenes»: las de un
//! mensaje, las de un remitente, las de un dominio (y sus subdominios) o las que
//! vienen de un servidor concreto.

use std::collections::HashSet;

use sqlx::{QueryBuilder, Row, Sqlite};

use crate::mail::b;
use crate::{now, Id, Result, UserDb};

/// A qué se refiere cada cosa recordada.
pub const KINDS: [&str; 4] = ["message", "sender", "domain", "host"];

/// Algo de lo que te fías para cargar imágenes (sin los mensajes sueltos).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageRule {
    pub kind: String,
    pub value: String,
    pub created_at: i64,
}

/// Lo recordado que afecta a unos mensajes concretos, para decidir uno a uno.
#[derive(Debug, Clone, Default)]
pub struct ImageTrust {
    messages: HashSet<String>,
    senders: HashSet<String>,
    domains: HashSet<String>,
    hosts: HashSet<String>,
}

/// Cómo se guarda y se compara cada valor: sin espacios y en minúsculas (salvo el
/// Message-ID, que se guarda tal cual).
pub fn normalize(kind: &str, value: &str) -> String {
    let v = value.trim();
    match kind {
        "message" => v.to_string(),
        "domain" => v.trim_start_matches(['@', '.']).trim_end_matches('.').to_lowercase(),
        _ => v.trim_end_matches('.').to_lowercase(),
    }
}

/// El dominio de una dirección.
pub fn domain_of(email: &str) -> Option<String> {
    let (_, d) = email.trim().rsplit_once('@')?;
    let d = normalize("domain", d);
    (!d.is_empty()).then_some(d)
}

impl ImageTrust {
    /// Si se cargan todas las imágenes del mensaje y por qué: `message`, `sender` o `domain`,
    /// con lo recordado (el Message-ID, la dirección o el dominio).
    /// `key` es su Message-ID (o su id, si no tiene).
    pub fn covers(&self, key: &str, from: Option<&str>) -> Option<(&'static str, String)> {
        if self.messages.contains(key) {
            return Some(("message", key.to_string()));
        }
        let from = normalize("sender", from?);
        if self.senders.contains(&from) {
            return Some(("sender", from));
        }
        let domain = domain_of(&from)?;
        // El dominio y sus subdominios: fiarte de ejemplo.es incluye news.ejemplo.es.
        let mut d = domain.as_str();
        loop {
            if self.domains.contains(d) {
                return Some(("domain", d.to_string()));
            }
            match d.split_once('.') {
                Some((_, rest)) if rest.contains('.') => d = rest,
                _ => return None,
            }
        }
    }

    /// Si te fías de las imágenes de este servidor.
    pub fn host(&self, host: &str) -> bool {
        self.hosts.contains(host)
    }
}

/// Cómo se identifica un mensaje para recordar sus imágenes: su Message-ID, que es el
/// mismo aunque se mueva de carpeta; si no tiene, su id en Buzón.
pub fn message_key(id: Id, message_id: Option<&str>) -> String {
    match message_id.map(str::trim) {
        Some(m) if !m.is_empty() => m.to_string(),
        _ => id.to_string(),
    }
}

impl UserDb {
    /// La clave con que se recuerdan las imágenes de un mensaje. `None` si no existe.
    pub async fn image_key(&self, message: Id) -> Result<Option<String>> {
        let row: Option<Option<String>> = sqlx::query_scalar("SELECT message_id FROM messages WHERE id = ?")
            .bind(b(message))
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.map(|mid| message_key(message, mid.as_deref())))
    }

    /// Recuerda que se carguen las imágenes de estos mensajes, remitentes, dominios o servidores.
    pub async fn trust_images(&self, kind: &str, values: &[String]) -> Result<()> {
        let t = now();
        let mut tx = self.pool.begin().await?;
        for v in values {
            let v = normalize(kind, v);
            if v.is_empty() {
                continue;
            }
            sqlx::query("INSERT INTO image_trust (kind, value, created_at) VALUES (?, ?, ?) ON CONFLICT DO NOTHING")
                .bind(kind)
                .bind(v)
                .bind(t)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Deja de cargar solas esas imágenes. Devuelve cuántas cosas se han olvidado.
    pub async fn untrust_images(&self, kind: &str, values: &[String]) -> Result<u64> {
        let mut gone = 0;
        for v in values {
            gone += sqlx::query("DELETE FROM image_trust WHERE kind = ? AND value = ?")
                .bind(kind)
                .bind(normalize(kind, v))
                .execute(&self.pool)
                .await?
                .rows_affected();
        }
        Ok(gone)
    }

    /// Remitentes, dominios y servidores de los que te fías, de lo más nuevo a lo más antiguo.
    /// Los mensajes sueltos no se listan: se ven en el propio mensaje.
    pub async fn image_rules(&self) -> Result<Vec<ImageRule>> {
        let rows = sqlx::query(
            "SELECT kind, value, created_at FROM image_trust WHERE kind <> 'message' \
             ORDER BY created_at DESC, kind, value",
        )
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|r| {
                Ok(ImageRule {
                    kind: r.try_get("kind")?,
                    value: r.try_get("value")?,
                    created_at: r.try_get("created_at")?,
                })
            })
            .collect()
    }

    /// Lo recordado que hace falta para unos mensajes (por su clave, ver [`message_key`]).
    pub async fn image_trust(&self, keys: &[String]) -> Result<ImageTrust> {
        let mut q: QueryBuilder<Sqlite> =
            QueryBuilder::new("SELECT kind, value FROM image_trust WHERE kind <> 'message'");
        if !keys.is_empty() {
            q.push(" OR (kind = 'message' AND value IN (");
            let mut sep = q.separated(", ");
            for k in keys {
                sep.push_bind(k);
            }
            q.push("))");
        }
        let mut trust = ImageTrust::default();
        for r in q.build().fetch_all(&self.pool).await? {
            let kind: String = r.try_get("kind")?;
            let value: String = r.try_get("value")?;
            match kind.as_str() {
                "message" => trust.messages.insert(value),
                "sender" => trust.senders.insert(value),
                "domain" => trust.domains.insert(value),
                _ => trust.hosts.insert(value),
            };
        }
        Ok(trust)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::organize::tests::db;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[tokio::test]
    async fn remembers_by_message_sender_domain_and_host() {
        let (_dir, db, _) = db().await;
        let nada = db.image_trust(&s(&["<a@x>"])).await.unwrap();
        assert_eq!(nada.covers("<a@x>", Some("ana@ejemplo.es")), None);

        db.trust_images("message", &s(&["<a@x>"])).await.unwrap();
        db.trust_images("sender", &s(&[" Ana@Ejemplo.es "])).await.unwrap();
        db.trust_images("domain", &s(&["@Tienda.example"])).await.unwrap();
        db.trust_images("host", &s(&["IMG.cdn.example", "img.cdn.example"]))
            .await
            .unwrap();

        let t = db.image_trust(&s(&["<a@x>", "<b@x>"])).await.unwrap();
        let by = |key: &str, from: Option<&str>| t.covers(key, from);
        let rule = |k: &'static str, v: &str| Some((k, v.to_string()));
        assert_eq!(by("<a@x>", None), rule("message", "<a@x>"));
        assert_eq!(by("<b@x>", Some("ANA@ejemplo.es")), rule("sender", "ana@ejemplo.es"));
        assert_eq!(by("<b@x>", Some("luis@ejemplo.es")), None);
        assert_eq!(
            by("<b@x>", Some("pedidos@tienda.example")),
            rule("domain", "tienda.example")
        );
        assert_eq!(
            by("<b@x>", Some("news@mail.tienda.example")),
            rule("domain", "tienda.example")
        );
        assert_eq!(t.covers("<b@x>", Some("x@otratienda.example")), None);
        assert!(t.host("img.cdn.example"));
        assert!(!t.host("cdn.example"));

        // Los mensajes sueltos no se cargan si no se piden.
        assert!(db.image_trust(&[]).await.unwrap().covers("<a@x>", None).is_none());

        let rules = db.image_rules().await.unwrap();
        let mut got: Vec<_> = rules.iter().map(|r| (r.kind.as_str(), r.value.as_str())).collect();
        got.sort();
        assert_eq!(
            got,
            [
                ("domain", "tienda.example"),
                ("host", "img.cdn.example"),
                ("sender", "ana@ejemplo.es")
            ]
        );

        assert_eq!(db.untrust_images("sender", &s(&["ANA@ejemplo.es"])).await.unwrap(), 1);
        assert_eq!(db.untrust_images("sender", &s(&["ana@ejemplo.es"])).await.unwrap(), 0);
        let t = db.image_trust(&[]).await.unwrap();
        assert_eq!(t.covers("<b@x>", Some("ana@ejemplo.es")), None);
    }

    #[test]
    fn message_key_prefers_message_id() {
        let id = Id::new();
        assert_eq!(message_key(id, Some("<a@x>")), "<a@x>");
        assert_eq!(message_key(id, Some(" ")), id.to_string());
        assert_eq!(message_key(id, None), id.to_string());
        assert_eq!(domain_of("Ana@Ejemplo.ES"), Some("ejemplo.es".into()));
        assert_eq!(domain_of("sin-arroba"), None);
    }
}
