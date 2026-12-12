use std::path::{Path, PathBuf};

use serde::Deserialize;

/// Configuración del servidor. Se lee de un fichero TOML (`--config` o `BUZON_CONFIG`).
#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Dirección donde escucha. En producción, solo local: nginx hace de proxy.
    pub listen: String,
    /// Carpeta de datos: `app.db`, `users/` y adjuntos.
    pub data_dir: PathBuf,
    /// Frontend compilado (`web/dist`). Si no existe, solo se sirve la API.
    pub web_dir: Option<PathBuf>,
    /// Fichero con la clave maestra (64 caracteres hex). Se crea si no existe.
    pub master_key_file: Option<PathBuf>,
    /// URL pública, por ejemplo `https://correo.ejemplo.es`.
    pub public_url: Option<String>,
    /// Cookie de sesión solo por HTTPS.
    pub cookie_secure: bool,
    /// Permite cuentas IMAP/SMTP sin cifrar. Solo para pruebas locales.
    pub allow_insecure_mail: bool,
    /// Permite webhooks a la red local (y sin HTTPS). Útil para n8n o Home Assistant en casa.
    pub allow_private_webhooks: bool,
    /// Token para leer `GET /metrics` (Prometheus/Grafana). Sin él, las métricas están apagadas.
    pub metrics_token: Option<String>,
    /// Aplicaciones OAuth2 para conectar Gmail y Outlook sin contraseña.
    pub oauth: OAuthConfig,
    /// Asistente con Jev (TypeSafe AI). Sin clave, apagado.
    pub jev: Option<JevSection>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JevSection {
    /// Clave de la API de TypeSafe (https://console.typesafe.ai). Vacía: apagado.
    #[serde(default)]
    pub api_key: String,
    /// Fichero con la clave, para no dejarla en este fichero. Gana a `api_key`.
    pub api_key_file: Option<PathBuf>,
    /// Dirección de la API. Por defecto, la de TypeSafe.
    pub url: Option<String>,
    /// Modelo. Por defecto `jev-latest`.
    pub model: Option<String>,
    /// Lo que se espera a Jev, en milisegundos (100 a 30000; 5000 por defecto).
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct OAuthConfig {
    pub google: Option<OAuthClient>,
    pub microsoft: Option<OAuthClient>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OAuthClient {
    pub client_id: String,
    pub client_secret: String,
    /// Solo Microsoft: `common`, `organizations`, `consumers` o el id de la organización.
    pub tenant: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            listen: "127.0.0.1:8080".into(),
            data_dir: PathBuf::from("data"),
            web_dir: Some(PathBuf::from("web/dist")),
            master_key_file: None,
            public_url: None,
            cookie_secure: true,
            allow_insecure_mail: false,
            allow_private_webhooks: false,
            metrics_token: None,
            oauth: OAuthConfig::default(),
            jev: None,
        }
    }
}

impl Config {
    pub fn load(path: Option<&Path>) -> anyhow::Result<Self> {
        match path {
            Some(p) => {
                let text =
                    std::fs::read_to_string(p).map_err(|e| anyhow::anyhow!("no se pudo leer {}: {e}", p.display()))?;
                Ok(toml::from_str(&text)?)
            }
            None => Ok(Config::default()),
        }
    }

    pub fn master_key_path(&self) -> PathBuf {
        self.master_key_file
            .clone()
            .unwrap_or_else(|| self.data_dir.join("master.key"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn example_config_parses() {
        let text = include_str!("../../../deploy/config.example.toml");
        let c: Config = toml::from_str(text).unwrap();
        assert_eq!(c.listen, "127.0.0.1:8080");
        assert!(c.cookie_secure);
        assert!(!c.allow_insecure_mail);
        assert!(!c.allow_private_webhooks);
        assert!(c.oauth.google.is_none() && c.oauth.microsoft.is_none());
        assert!(c.jev.is_none());
    }

    #[test]
    fn jev_section_parses() {
        let c: Config = toml::from_str("[jev]\napi_key = \"ts_x\"\ntimeout_ms = 2000\n").unwrap();
        let j = c.jev.unwrap();
        assert_eq!((j.api_key.as_str(), j.timeout_ms, j.url), ("ts_x", Some(2000), None));
    }

    #[test]
    fn oauth_sections_parse() {
        let c: Config = toml::from_str(
            "[oauth.google]\nclient_id = \"g\"\nclient_secret = \"s\"\n\
             [oauth.microsoft]\nclient_id = \"m\"\nclient_secret = \"t\"\ntenant = \"consumers\"\n",
        )
        .unwrap();
        assert_eq!(c.oauth.google.unwrap().client_id, "g");
        assert_eq!(c.oauth.microsoft.unwrap().tenant.as_deref(), Some("consumers"));
    }
}
