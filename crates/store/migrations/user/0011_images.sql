-- Imágenes remotas que se cargan solas: las de un mensaje (por su Message-ID, o por su id
-- si no tiene), las de un remitente, las de un dominio (y sus subdominios) o las que vienen
-- de un servidor.
CREATE TABLE image_trust (
    kind        TEXT NOT NULL CHECK (kind IN ('message', 'sender', 'domain', 'host')),
    value       TEXT NOT NULL,
    created_at  INTEGER NOT NULL,
    PRIMARY KEY (kind, value)
);
