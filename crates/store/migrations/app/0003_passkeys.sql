-- Llaves de acceso (passkeys, WebAuthn) para entrar sin contraseña.
-- public_key: clave pública en DER (SubjectPublicKeyInfo); alg: algoritmo COSE (-7, -8 o -257).
CREATE TABLE passkeys (
    id             BLOB PRIMARY KEY NOT NULL,
    user_id        BLOB NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    credential_id  BLOB NOT NULL UNIQUE,
    public_key     BLOB NOT NULL,
    alg            INTEGER NOT NULL,
    sign_count     INTEGER NOT NULL DEFAULT 0,
    name           TEXT NOT NULL,
    created_at     INTEGER NOT NULL,
    last_used_at   INTEGER
);
CREATE INDEX passkeys_user ON passkeys (user_id);
