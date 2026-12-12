-- Asistente (Jev, de TypeSafe AI): sugerencias que el usuario acepta o descarta.
-- Solo se guardan sugerencias; nada se decide solo salvo que el usuario lo active.

-- Qué haría el asistente con un remitente que espera en «Por aprobar».
CREATE TABLE sender_suggestions (
    email       TEXT PRIMARY KEY NOT NULL COLLATE NOCASE,
    -- approved o blocked, y su probabilidad (0 a 1).
    status      TEXT NOT NULL,
    status_p    REAL NOT NULL,
    -- principal, news o receipts, y su probabilidad.
    bucket      TEXT NOT NULL,
    bucket_p    REAL NOT NULL,
    model       TEXT NOT NULL DEFAULT '',
    created_at  INTEGER NOT NULL
);

-- Etiqueta que el asistente propone para un hilo. Se borra al etiquetarlo o descartarla.
CREATE TABLE label_suggestions (
    thread_id    BLOB PRIMARY KEY NOT NULL REFERENCES threads (id) ON DELETE CASCADE,
    label_id     BLOB NOT NULL REFERENCES labels (id) ON DELETE CASCADE,
    probability  REAL NOT NULL,
    created_at   INTEGER NOT NULL
);

-- Reglas propuestas que el usuario no quiere: no se vuelven a proponer.
CREATE TABLE rule_proposals_dismissed (
    kind        TEXT NOT NULL,
    pattern     TEXT NOT NULL,
    created_at  INTEGER NOT NULL,
    PRIMARY KEY (kind, pattern)
);
