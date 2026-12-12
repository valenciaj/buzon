//! Llaves de acceso (passkeys): entrar con la huella, la cara o el PIN del dispositivo.

use sqlx::sqlite::SqliteRow;
use sqlx::Row;

use crate::{now, AppDb, Id, Result};

#[derive(Debug, Clone)]
pub struct Passkey {
    pub id: Id,
    pub user_id: Id,
    pub credential_id: Vec<u8>,
    pub public_key: Vec<u8>,
    pub alg: i64,
    pub sign_count: i64,
    pub name: String,
    pub created_at: i64,
    pub last_used_at: Option<i64>,
}

pub struct NewPasskey<'a> {
    pub user: Id,
    pub credential_id: &'a [u8],
    pub public_key: &'a [u8],
    pub alg: i64,
    pub sign_count: i64,
    pub name: &'a str,
}

const COLS: &str = "id, user_id, credential_id, public_key, alg, sign_count, name, created_at, last_used_at";

fn from_row(r: &SqliteRow) -> Result<Passkey> {
    Ok(Passkey {
        id: Id::from_slice(r.try_get::<&[u8], _>("id")?)?,
        user_id: Id::from_slice(r.try_get::<&[u8], _>("user_id")?)?,
        credential_id: r.try_get("credential_id")?,
        public_key: r.try_get("public_key")?,
        alg: r.try_get("alg")?,
        sign_count: r.try_get("sign_count")?,
        name: r.try_get("name")?,
        created_at: r.try_get("created_at")?,
        last_used_at: r.try_get("last_used_at")?,
    })
}

impl AppDb {
    pub async fn create_passkey(&self, p: NewPasskey<'_>) -> Result<Passkey> {
        let id = Id::new();
        sqlx::query(
            "INSERT INTO passkeys (id, user_id, credential_id, public_key, alg, sign_count, name, created_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(id.as_bytes().as_slice())
        .bind(p.user.as_bytes().as_slice())
        .bind(p.credential_id)
        .bind(p.public_key)
        .bind(p.alg)
        .bind(p.sign_count)
        .bind(p.name)
        .bind(now())
        .execute(&self.pool)
        .await?;
        Ok(self
            .passkey_by_credential(p.credential_id)
            .await?
            .expect("recién creada"))
    }

    pub async fn passkeys(&self, user: Id) -> Result<Vec<Passkey>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM passkeys WHERE user_id = ? ORDER BY created_at"
        )))
        .bind(user.as_bytes().as_slice())
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(from_row).collect()
    }

    pub async fn passkey_by_credential(&self, credential_id: &[u8]) -> Result<Option<Passkey>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM passkeys WHERE credential_id = ?"
        )))
        .bind(credential_id)
        .fetch_optional(&self.pool)
        .await?;
        row.as_ref().map(from_row).transpose()
    }

    /// Guarda el contador de firmas y la fecha del último uso.
    pub async fn touch_passkey(&self, id: Id, sign_count: i64) -> Result<()> {
        sqlx::query("UPDATE passkeys SET sign_count = ?, last_used_at = ? WHERE id = ?")
            .bind(sign_count)
            .bind(now())
            .bind(id.as_bytes().as_slice())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn delete_passkey(&self, user: Id, id: Id) -> Result<bool> {
        let r = sqlx::query("DELETE FROM passkeys WHERE id = ? AND user_id = ?")
            .bind(id.as_bytes().as_slice())
            .bind(user.as_bytes().as_slice())
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() > 0)
    }
}
