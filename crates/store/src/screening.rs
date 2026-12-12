//! Reglas del filtro de remitentes y la lista de remitentes decididos.
//!
//! Una regla aprueba o rechaza de antemano a quien escribe por primera vez, por su
//! dirección exacta, su dominio (con sus subdominios), un comodín (`*` y `?`) o una
//! expresión regular. Las regex usan el crate `regex`, que va en tiempo lineal (sin
//! retroceso), y además se limitan su longitud y el tamaño del autómata compilado.

use sqlx::Row;

use crate::flow::{Sender, BUCKETS};
use crate::mail::{b, id_of};
use crate::{map_unique, now, Id, Result, UserDb};

/// Cómo se compara el patrón con la dirección.
pub const RULE_KINDS: [&str; 4] = ["email", "domain", "wildcard", "regex"];
/// Lo que puede decidir una regla.
pub const RULE_STATUSES: [&str; 2] = ["approved", "blocked"];
/// Un patrón más largo no tiene sentido para una dirección (máx. 254 caracteres).
pub const MAX_PATTERN: usize = 256;
/// Tope del autómata de una regex, para que no se coma la memoria al compilarla.
const REGEX_SIZE: usize = 64 * 1024;
const REGEX_DFA: usize = 256 * 1024;
const REGEX_NEST: u32 = 16;
/// Reglas como mucho: cada correo de alguien nuevo las recorre todas.
pub const MAX_RULES: i64 = 500;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SenderRule {
    pub id: Id,
    pub kind: String,
    pub pattern: String,
    pub status: String,
    /// Vacía: la que Buzón deduzca del mensaje.
    pub bucket: String,
    pub created_at: i64,
}

/// Por qué no vale un patrón.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PatternError {
    Empty,
    TooLong,
    BadKind,
    BadEmail,
    BadDomain,
    /// Un comodín que lo cubre todo (`*`, `*@*`…) aprobaría o rechazaría a todo el mundo.
    MatchesAll,
    /// La regex no compila; lleva el motivo que da el crate.
    BadRegex(String),
    /// La regex compila a un autómata demasiado grande.
    RegexTooBig,
}

/// Un patrón ya comprobado, listo para comparar.
#[derive(Debug, Clone)]
pub enum Matcher {
    Email(String),
    Domain(String),
    Wildcard(Vec<char>),
    Regex(regex::Regex),
}

/// Deja el patrón como se guarda: sin espacios y, salvo en regex, en minúsculas.
pub fn normalize(kind: &str, pattern: &str) -> String {
    let p = pattern.trim();
    match kind {
        "regex" => p.to_string(),
        "domain" => p
            .trim_start_matches("*.")
            .trim_start_matches('@')
            .trim_start_matches('.')
            .to_lowercase(),
        _ => p.to_lowercase(),
    }
}

/// Comprueba un patrón ya normalizado y lo prepara para comparar.
pub fn compile(kind: &str, pattern: &str) -> std::result::Result<Matcher, PatternError> {
    if pattern.is_empty() {
        return Err(PatternError::Empty);
    }
    if pattern.chars().count() > MAX_PATTERN {
        return Err(PatternError::TooLong);
    }
    match kind {
        "email" => {
            let ok = pattern.split_once('@').is_some_and(|(u, d)| {
                !u.is_empty() && valid_domain(d) && !pattern.chars().any(|c| c.is_whitespace() || c == '*' || c == '?')
            });
            ok.then(|| Matcher::Email(pattern.to_string()))
                .ok_or(PatternError::BadEmail)
        }
        "domain" => valid_domain(pattern)
            .then(|| Matcher::Domain(pattern.to_string()))
            .ok_or(PatternError::BadDomain),
        "wildcard" => {
            if pattern.chars().any(char::is_whitespace) {
                return Err(PatternError::BadEmail);
            }
            // Hace falta algo más que comodines y una arroba: «*@*» lo cubre todo.
            if pattern.chars().filter(|c| !matches!(c, '*' | '?' | '@' | '.')).count() < 2 {
                return Err(PatternError::MatchesAll);
            }
            Ok(Matcher::Wildcard(pattern.chars().collect()))
        }
        "regex" => {
            let re = regex::RegexBuilder::new(pattern)
                .case_insensitive(true)
                .size_limit(REGEX_SIZE)
                .dfa_size_limit(REGEX_DFA)
                .nest_limit(REGEX_NEST)
                .build()
                .map_err(|e| match e {
                    regex::Error::CompiledTooBig(_) => PatternError::RegexTooBig,
                    other => PatternError::BadRegex(first_line(&other.to_string())),
                })?;
            // Una regex que vale para cualquier cosa (`.*`, `^`) no filtra nada.
            if re.is_match("") {
                return Err(PatternError::MatchesAll);
            }
            Ok(Matcher::Regex(re))
        }
        _ => Err(PatternError::BadKind),
    }
}

/// El crate da el motivo en varias líneas con la regex dibujada; basta con la última.
fn first_line(s: &str) -> String {
    s.lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or(s)
        .trim()
        .trim_start_matches("error: ")
        .to_string()
}

fn valid_domain(d: &str) -> bool {
    d.contains('.')
        && !d.starts_with(['.', '-'])
        && !d.ends_with(['.', '-'])
        && !d.contains("..")
        && d.chars().all(|c| c.is_alphanumeric() || c == '.' || c == '-')
}

impl Matcher {
    /// `email` ya en minúsculas.
    pub fn matches(&self, email: &str) -> bool {
        match self {
            Matcher::Email(e) => e == email,
            Matcher::Domain(d) => email
                .rsplit_once('@')
                .is_some_and(|(_, host)| host == d || host.strip_suffix(d.as_str()).is_some_and(|h| h.ends_with('.'))),
            Matcher::Wildcard(p) => wildcard(p, &email.chars().collect::<Vec<_>>()),
            Matcher::Regex(re) => re.is_match(email),
        }
    }
}

/// `*` es cualquier cosa (también nada) y `?` un carácter. Sin retroceso exponencial:
/// solo se recuerda la última estrella.
fn wildcard(p: &[char], s: &[char]) -> bool {
    let (mut pi, mut si) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while si < s.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == s[si]) {
            pi += 1;
            si += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some((pi, si));
            pi += 1;
        } else if let Some((sp, ss)) = star {
            pi = sp + 1;
            si = ss + 1;
            star = Some((sp, ss + 1));
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|c| *c == '*')
}

/// Las reglas listas para comparar, de la más concreta a la menos: dirección, dominio
/// (el más largo antes), comodín y regex; a igualdad, rechazar gana a aprobar.
pub struct RuleSet(Vec<(SenderRule, Matcher)>);

impl RuleSet {
    pub fn new(rules: Vec<SenderRule>) -> Self {
        let mut v: Vec<_> = rules
            .into_iter()
            .filter_map(|r| compile(&r.kind, &r.pattern).ok().map(|m| (r, m)))
            .collect();
        v.sort_by_key(|(r, _)| {
            let rank = RULE_KINDS.iter().position(|k| *k == r.kind).unwrap_or(9);
            let longest = if r.kind == "domain" {
                -(r.pattern.len() as i64)
            } else {
                0
            };
            (rank, longest, r.status != "blocked")
        });
        RuleSet(v)
    }

    pub fn find(&self, email: &str) -> Option<&SenderRule> {
        let email = email.trim().to_lowercase();
        self.0.iter().find(|(_, m)| m.matches(&email)).map(|(r, _)| r)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// Qué remitentes conocidos se listan. `None` o vacío: sin filtrar por eso.
#[derive(Debug, Clone, Copy, Default)]
pub struct KnownFilter<'a> {
    pub status: Option<&'a str>,
    pub bucket: Option<&'a str>,
    /// Solo quienes han escrito a esta cuenta.
    pub account: Option<Id>,
    /// Busca en la dirección y el nombre.
    pub q: &'a str,
}

/// Un remitente ya conocido, para la lista de Ajustes.
#[derive(Debug, Clone)]
pub struct KnownSender {
    pub sender: Sender,
    /// Conversaciones suyas en cualquier carpeta.
    pub threads: i64,
    pub decided_at: Option<i64>,
}

fn rule_from_row(r: &sqlx::sqlite::SqliteRow) -> Result<SenderRule> {
    Ok(SenderRule {
        id: id_of(r, "id")?,
        kind: r.try_get("kind")?,
        pattern: r.try_get("pattern")?,
        status: r.try_get("status")?,
        bucket: r.try_get("bucket")?,
        created_at: r.try_get("created_at")?,
    })
}

impl UserDb {
    pub async fn sender_rules(&self) -> Result<Vec<SenderRule>> {
        let rows = sqlx::query("SELECT * FROM sender_rules ORDER BY created_at DESC, id DESC")
            .fetch_all(&self.pool)
            .await?;
        rows.iter().map(rule_from_row).collect()
    }

    pub async fn sender_rule_set(&self) -> Result<RuleSet> {
        Ok(RuleSet::new(self.sender_rules().await?))
    }

    pub async fn count_sender_rules(&self) -> Result<i64> {
        Ok(sqlx::query_scalar("SELECT COUNT(*) FROM sender_rules")
            .fetch_one(&self.pool)
            .await?)
    }

    /// Guarda una regla (el patrón ya comprobado con [`compile`]) y la aplica a quienes
    /// esperan en «Por aprobar». Devuelve la regla y a cuántos ha decidido.
    pub async fn add_sender_rule(
        &self,
        kind: &str,
        pattern: &str,
        status: &str,
        bucket: &str,
    ) -> Result<(SenderRule, u64)> {
        let bucket = if status == "approved" && BUCKETS.contains(&bucket) {
            bucket
        } else {
            ""
        };
        let rule = SenderRule {
            id: Id::new(),
            kind: kind.to_string(),
            pattern: pattern.to_string(),
            status: status.to_string(),
            bucket: bucket.to_string(),
            created_at: now(),
        };
        sqlx::query(
            "INSERT INTO sender_rules (id, kind, pattern, status, bucket, created_at) VALUES (?, ?, ?, ?, ?, ?)",
        )
        .bind(b(rule.id))
        .bind(&rule.kind)
        .bind(&rule.pattern)
        .bind(&rule.status)
        .bind(&rule.bucket)
        .bind(rule.created_at)
        .execute(&self.pool)
        .await
        .map_err(map_unique)?;
        // Los que esperan se deciden con todas las reglas, por si otra más concreta manda.
        let set = self.sender_rule_set().await?;
        let pending: Vec<String> = sqlx::query_scalar("SELECT email FROM senders WHERE status = 'pending'")
            .fetch_all(&self.pool)
            .await?;
        let mut applied = 0;
        for email in pending {
            if let Some(r) = set.find(&email) {
                sqlx::query(
                    "UPDATE senders SET status = ?, bucket = CASE WHEN ? = '' THEN bucket ELSE ? END, decided_at = ? \
                     WHERE email = ? AND status = 'pending'",
                )
                .bind(&r.status)
                .bind(&r.bucket)
                .bind(&r.bucket)
                .bind(now())
                .bind(&email)
                .execute(&self.pool)
                .await?;
                applied += 1;
            }
        }
        Ok((rule, applied))
    }

    pub async fn delete_sender_rule(&self, id: Id) -> Result<bool> {
        let r = sqlx::query("DELETE FROM sender_rules WHERE id = ?")
            .bind(b(id))
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() > 0)
    }

    /// Remitentes ya conocidos, del último decidido al primero. Devuelve el total con
    /// ese filtro y la página pedida.
    pub async fn known_senders(&self, f: &KnownFilter<'_>, limit: i64, offset: i64) -> Result<(i64, Vec<KnownSender>)> {
        let like = crate::like_pattern(f.q);
        macro_rules! filter {
            () => {
                " WHERE (?1 IS NULL OR status = ?1) AND (?5 IS NULL OR bucket = ?5) \
                 AND (email LIKE ?2 ESCAPE '\\' OR name LIKE ?2 ESCAPE '\\') \
                 AND (?6 IS NULL OR EXISTS (SELECT 1 FROM messages ma WHERE ma.from_addr = senders.email COLLATE NOCASE \
                      AND ma.account_id = ?6))"
            };
        }
        let total: i64 = sqlx::query_scalar(concat!(
            "SELECT COUNT(*) FROM senders",
            filter!(),
            " AND ?3 IS NOT NULL AND ?4 IS NOT NULL"
        ))
        .bind(f.status)
        .bind(&like)
        .bind(limit)
        .bind(offset)
        .bind(f.bucket)
        .bind(f.account.map(b))
        .fetch_one(&self.pool)
        .await?;
        let rows = sqlx::query(concat!(
            "SELECT email, name, status, bucket, decided_at, \
             (SELECT COUNT(DISTINCT m.thread_id) FROM messages m WHERE m.from_addr = senders.email COLLATE NOCASE) AS threads \
             FROM senders",
            filter!(),
            " ORDER BY COALESCE(decided_at, created_at) DESC, email LIMIT ?3 OFFSET ?4"
        ))
        .bind(f.status)
        .bind(&like)
        .bind(limit)
        .bind(offset)
        .bind(f.bucket)
        .bind(f.account.map(b))
        .fetch_all(&self.pool)
        .await?;
        let list = rows
            .iter()
            .map(|r| {
                Ok(KnownSender {
                    sender: Sender {
                        email: r.try_get("email")?,
                        name: r.try_get("name")?,
                        status: r.try_get("status")?,
                        bucket: r.try_get("bucket")?,
                    },
                    threads: r.try_get("threads")?,
                    decided_at: r.try_get("decided_at")?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok((total, list))
    }

    /// Olvida lo decidido sobre un remitente: su próximo correo vuelve a pasar por el
    /// filtro (y por las reglas). Devuelve si se conocía.
    pub async fn forget_sender(&self, email: &str) -> Result<bool> {
        let r = sqlx::query("DELETE FROM senders WHERE email = ?")
            .bind(email.trim())
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(kind: &str, p: &str) -> Matcher {
        compile(kind, &normalize(kind, p)).unwrap()
    }

    #[test]
    fn kinds_match() {
        assert!(m("email", " Ana@Ejemplo.es ").matches("ana@ejemplo.es"));
        assert!(!m("email", "ana@ejemplo.es").matches("ana@ejemplo.es.evil"));
        let d = m("domain", "@Ejemplo.es");
        assert!(d.matches("x@ejemplo.es") && d.matches("x@mail.ejemplo.es"));
        assert!(!d.matches("x@noejemplo.es") && !d.matches("x@ejemplo.es.com"));
        assert!(m("domain", "*.ejemplo.es").matches("x@ejemplo.es"));
        let w = m("wildcard", "news*@*.tienda.?s");
        assert!(w.matches("news-oct@mail.tienda.es") && !w.matches("info@mail.tienda.es"));
        assert!(m("wildcard", "*@facturas.*").matches("no-reply@facturas.luz.es"));
        let r = m("regex", r"^(info|ventas)@.+\.com$");
        assert!(
            r.matches("ventas@x.com") && r.matches("INFO@y.com".to_lowercase().as_str()) && !r.matches("ana@x.com")
        );
    }

    #[test]
    fn bad_patterns_are_rejected() {
        let e = |k: &str, p: &str| compile(k, &normalize(k, p)).unwrap_err();
        assert_eq!(e("email", "ana"), PatternError::BadEmail);
        assert_eq!(e("email", "a*@x.es"), PatternError::BadEmail);
        assert_eq!(e("domain", "localhost"), PatternError::BadDomain);
        assert_eq!(e("domain", "a..b"), PatternError::BadDomain);
        assert_eq!(e("wildcard", "*@*"), PatternError::MatchesAll);
        assert_eq!(e("regex", ".*"), PatternError::MatchesAll);
        assert_eq!(e("regex", ""), PatternError::Empty);
        assert_eq!(e("regex", &"a".repeat(MAX_PATTERN + 1)), PatternError::TooLong);
        assert!(matches!(e("regex", "(a"), PatternError::BadRegex(_)));
        // Sin retroceso: ni referencias hacia atrás ni lookaround.
        assert!(matches!(e("regex", r"(a)\1"), PatternError::BadRegex(_)));
        assert!(matches!(e("regex", "(?=a)b"), PatternError::BadRegex(_)));
        // Repeticiones anidadas que inflan el autómata.
        assert_eq!(e("regex", r"(\w{50}){50}"), PatternError::RegexTooBig);
        assert_eq!(e("other", "x"), PatternError::BadKind);
    }

    #[test]
    fn catastrophic_patterns_stay_fast() {
        // En motores con retroceso esto tarda una eternidad; aquí, nada.
        let r = m("regex", "^(a+)+$");
        let w = m("wildcard", "a*a*a*a*a*a*a*a*b");
        let input = format!("{}@x.es", "a".repeat(200));
        let t = std::time::Instant::now();
        assert!(!r.matches(&input) && !w.matches(&input));
        assert!(t.elapsed().as_millis() < 200);
    }

    #[test]
    fn the_most_specific_rule_wins() {
        let rule = |kind: &str, p: &str, status: &str| SenderRule {
            id: Id::new(),
            kind: kind.into(),
            pattern: normalize(kind, p),
            status: status.into(),
            bucket: String::new(),
            created_at: 0,
        };
        let set = RuleSet::new(vec![
            rule("regex", r"@tienda\.es$", "approved"),
            rule("domain", "tienda.es", "blocked"),
            rule("domain", "mail.tienda.es", "approved"),
            rule("email", "jefa@tienda.es", "approved"),
            rule("wildcard", "*@otro.es", "approved"),
            rule("wildcard", "spam*@otro.es", "blocked"),
        ]);
        assert_eq!(set.find("Jefa@Tienda.es").unwrap().kind, "email");
        assert_eq!(set.find("x@tienda.es").unwrap().status, "blocked");
        assert_eq!(set.find("x@mail.tienda.es").unwrap().status, "approved");
        assert_eq!(set.find("spam1@otro.es").unwrap().status, "blocked");
        assert_eq!(set.find("ana@otro.es").unwrap().status, "approved");
        assert!(set.find("ana@nadie.es").is_none());
    }

    #[tokio::test]
    async fn rules_screen_new_senders_and_the_waiting_ones() {
        use crate::mail::Addr;
        let (_d, db, _acc) = crate::organize::tests::db().await;
        let addr = |e: &str| Addr {
            name: None,
            email: e.into(),
        };
        // Alguien espera antes de que exista la regla.
        assert!(db
            .screen_sender(&addr("pedidos@tienda.es"), "principal", true)
            .await
            .unwrap());
        assert!(db
            .screen_sender(&addr("ana@amiga.es"), "principal", true)
            .await
            .unwrap());
        let (rule, applied) = db
            .add_sender_rule("domain", "tienda.es", "approved", "receipts")
            .await
            .unwrap();
        assert_eq!((applied, rule.bucket.as_str()), (1, "receipts"));
        let s = db.sender("pedidos@tienda.es").await.unwrap().unwrap();
        assert_eq!((s.status.as_str(), s.bucket.as_str()), ("approved", "receipts"));
        assert!(matches!(
            db.add_sender_rule("domain", "tienda.es", "blocked", "").await,
            Err(crate::Error::Duplicate)
        ));

        // Los nuevos pasan por las reglas; aunque sean de la primera descarga.
        db.add_sender_rule("regex", r"^promo", "blocked", "news").await.unwrap();
        assert!(!db.screen_sender(&addr("Promo@Spam.es"), "news", false).await.unwrap());
        let s = db.sender("promo@spam.es").await.unwrap().unwrap();
        assert_eq!((s.status.as_str(), s.bucket.as_str()), ("blocked", "news"));
        assert!(!db
            .screen_sender(&addr("envios@mail.tienda.es"), "principal", true)
            .await
            .unwrap());
        assert_eq!(
            db.sender("envios@mail.tienda.es").await.unwrap().unwrap().bucket,
            "receipts"
        );

        // Lista de Ajustes: filtra por estado y busca; olvidar devuelve al filtro.
        let f = |status: Option<&'static str>, q: &'static str| KnownFilter {
            status,
            q,
            ..Default::default()
        };
        let (total, list) = db.known_senders(&f(Some("approved"), "TIENDA"), 50, 0).await.unwrap();
        assert_eq!((total, list.len()), (2, 2));
        let (total, _) = db.known_senders(&f(Some("blocked"), ""), 50, 0).await.unwrap();
        assert_eq!(total, 1);
        let (total, page) = db.known_senders(&f(None, ""), 1, 1).await.unwrap();
        assert_eq!((total, page.len()), (4, 1));
        assert_eq!(db.known_senders(&f(None, "%"), 50, 0).await.unwrap().0, 0);
        let receipts = KnownFilter {
            bucket: Some("receipts"),
            ..f(Some("approved"), "")
        };
        assert_eq!(db.known_senders(&receipts, 50, 0).await.unwrap().0, 2);
        let other = KnownFilter {
            account: Some(Id::new()),
            ..f(None, "")
        };
        assert_eq!(db.known_senders(&other, 50, 0).await.unwrap().0, 0);
        assert!(db.forget_sender("ana@amiga.es").await.unwrap());
        assert!(!db.forget_sender("ana@amiga.es").await.unwrap());
        assert!(db
            .screen_sender(&addr("ana@amiga.es"), "principal", true)
            .await
            .unwrap());

        assert!(db.delete_sender_rule(rule.id).await.unwrap());
        assert_eq!(db.sender_rules().await.unwrap().len(), 1);
    }
}
