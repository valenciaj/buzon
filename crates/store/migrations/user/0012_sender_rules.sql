-- Reglas del filtro de remitentes: aprueban o rechazan de antemano a quien escribe por
-- primera vez, por su dirección exacta, su dominio (y subdominios), un comodín o una regex.
-- bucket vacío: la bandeja que Buzón deduzca del mensaje.
CREATE TABLE sender_rules (
    id          BLOB PRIMARY KEY NOT NULL,
    kind        TEXT NOT NULL CHECK (kind IN ('email', 'domain', 'wildcard', 'regex')),
    pattern     TEXT NOT NULL,
    status      TEXT NOT NULL CHECK (status IN ('approved', 'blocked')),
    bucket      TEXT NOT NULL DEFAULT '',
    created_at  INTEGER NOT NULL,
    UNIQUE (kind, pattern)
);
