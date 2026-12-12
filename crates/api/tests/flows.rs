use std::sync::Arc;

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use axum::Router;
use buzon_api::AppState;
use buzon_store::crypto::MasterKey;
use buzon_store::mail::Flags;
use buzon_store::user::user_raw_dir;
use buzon_store::{AppDb, Id, UserDb};
use buzon_sync::parse::Envelope;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt;

struct T {
    dir: tempfile::TempDir,
    app: Router,
    state: Arc<AppState>,
}

async fn app() -> T {
    app_with(false).await
}

async fn app_with(allow_insecure_mail: bool) -> T {
    let dir = tempfile::tempdir().unwrap();
    let db = AppDb::open(&dir.path().join("app.db")).await.unwrap();
    let mut state = AppState::new(
        db,
        dir.path().to_path_buf(),
        MasterKey::generate(),
        true,
        Some("https://correo.test".into()),
    );
    state.allow_insecure_mail = allow_insecure_mail;
    state.allow_private_webhooks = allow_insecure_mail;
    let state = Arc::new(state);
    T {
        app: buzon_api::app(state.clone(), None),
        state,
        dir,
    }
}

struct Res {
    status: StatusCode,
    cookie: Option<String>,
    body: Value,
    headers: axum::http::HeaderMap,
    bytes: Vec<u8>,
}

impl T {
    async fn call(&self, method: &str, uri: &str, cookie: Option<&str>, body: Option<Value>) -> Res {
        let mut b = Request::builder().method(method).uri(uri);
        match cookie {
            // Los tokens de la API van en la cabecera Authorization.
            Some(c) if c.starts_with("bz_") => b = b.header(header::AUTHORIZATION, format!("Bearer {c}")),
            Some(c) => b = b.header(header::COOKIE, c),
            None => {}
        }
        let req = match body {
            Some(v) => b
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(v.to_string())),
            None if method == "GET" => b.body(Body::empty()),
            None => b
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from("{}")),
        }
        .unwrap();
        let res = self.app.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let cookie = res
            .headers()
            .get(header::SET_COOKIE)
            .map(|v| v.to_str().unwrap().split(';').next().unwrap().to_string());
        let headers = res.headers().clone();
        let bytes = res.into_body().collect().await.unwrap().to_bytes().to_vec();
        let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        Res {
            status,
            cookie,
            body,
            headers,
            bytes,
        }
    }

    async fn upload(&self, cookie: &str, name: Option<&str>, content_type: &str, data: &[u8]) -> Res {
        let mut b = Request::builder()
            .method("POST")
            .uri("/api/v1/uploads")
            .header(header::COOKIE, cookie)
            .header(header::CONTENT_TYPE, content_type);
        if let Some(n) = name {
            b = b.header("x-buzon-filename", n);
        }
        let res = self
            .app
            .clone()
            .oneshot(b.body(Body::from(data.to_vec())).unwrap())
            .await
            .unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes().to_vec();
        Res {
            status,
            cookie: None,
            body: serde_json::from_slice(&bytes).unwrap_or(Value::Null),
            headers: Default::default(),
            bytes,
        }
    }

    async fn setup(&self) -> String {
        let r = self
            .call(
                "POST",
                "/api/v1/setup",
                None,
                Some(json!({
                    "admin": {"username": "javier", "password": "una-contraseña-larga"},
                    "server": {"language": "es", "timezone": "Europe/Madrid"},
                    "preferences": {"theme": "dark", "font_size": 112.5},
                    "account": {
                        "name": "Personal", "email": "yo@ejemplo.es",
                        "imap_host": "imap.ejemplo.es", "imap_port": 993,
                        "smtp_host": "smtp.ejemplo.es", "smtp_port": 465,
                        "login": "yo@ejemplo.es", "password": "clave-del-buzon"
                    }
                })),
            )
            .await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.body);
        r.cookie.expect("cookie de sesión")
    }

    async fn invite_user(&self, admin: &str, username: &str) -> String {
        let inv = self
            .call("POST", "/api/v1/invitations", Some(admin), Some(json!({})))
            .await;
        let token = inv.body["url"]
            .as_str()
            .unwrap()
            .rsplit('/')
            .next()
            .unwrap()
            .to_string();
        let r = self
            .call(
                "POST",
                &format!("/api/v1/invite/{token}"),
                None,
                Some(json!({"username": username, "password": "otra-contraseña-larga"})),
            )
            .await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.body);
        r.cookie.unwrap()
    }
}

#[tokio::test]
async fn setup_runs_once_and_logs_in_the_admin() {
    let t = app().await;
    assert_eq!(
        t.call("GET", "/api/v1/setup", None, None).await.body["needs_setup"],
        true
    );
    let cookie = t.setup().await;
    assert_eq!(
        t.call("GET", "/api/v1/setup", None, None).await.body["needs_setup"],
        false
    );

    let me = t.call("GET", "/api/v1/me", Some(&cookie), None).await;
    assert_eq!(me.status, StatusCode::OK);
    assert_eq!(me.body["username"], "javier");
    assert_eq!(me.body["is_admin"], true);
    assert_eq!(me.body["preferences"]["theme"], "dark");
    assert_eq!(
        me.body["preferences"]["mode"], "focus",
        "Enfoque es el modo por defecto"
    );
    assert_eq!(me.body["preferences"]["font"], "atkinson");

    let accounts = t.call("GET", "/api/v1/accounts", Some(&cookie), None).await;
    assert_eq!(accounts.body.as_array().unwrap().len(), 1);
    assert!(
        !accounts.body.to_string().contains("clave-del-buzon"),
        "la contraseña del buzón no se devuelve nunca"
    );

    let again = t
        .call(
            "POST",
            "/api/v1/setup",
            None,
            Some(json!({
                "admin": {"username": "otro", "password": "una-contraseña-larga"},
                "server": {"language": "es"}
            })),
        )
        .await;
    assert_eq!(again.status, StatusCode::CONFLICT);
}

#[tokio::test]
async fn ids_are_base58_uuidv7() {
    let t = app().await;
    let cookie = t.setup().await;
    let me = t.call("GET", "/api/v1/me", Some(&cookie), None).await;
    let id = me.body["id"].as_str().unwrap();
    assert!(id.parse::<buzon_store::Id>().is_ok());
    assert!(!id.contains('-'));
}

#[tokio::test]
async fn mutating_requests_require_json() {
    let t = app().await;
    let req = Request::builder()
        .method("POST")
        .uri("/api/v1/auth/login")
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from("username=a&password=b"))
        .unwrap();
    let res = t.app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);
}

#[tokio::test]
async fn login_logout_and_lockout() {
    let t = app().await;
    t.setup().await;
    let ok = t
        .call(
            "POST",
            "/api/v1/auth/login",
            None,
            Some(json!({"username": "JAVIER", "password": "una-contraseña-larga"})),
        )
        .await;
    assert_eq!(ok.status, StatusCode::OK);
    let cookie = ok.cookie.unwrap();
    assert_eq!(
        t.call("POST", "/api/v1/auth/logout", Some(&cookie), None).await.status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        t.call("GET", "/api/v1/me", Some(&cookie), None).await.status,
        StatusCode::UNAUTHORIZED
    );

    for _ in 0..5 {
        let r = t
            .call(
                "POST",
                "/api/v1/auth/login",
                None,
                Some(json!({"username": "javier", "password": "mala"})),
            )
            .await;
        assert_eq!(r.status, StatusCode::UNAUTHORIZED);
        assert_eq!(r.body["error"], "invalid_credentials");
    }
    let locked = t
        .call(
            "POST",
            "/api/v1/auth/login",
            None,
            Some(json!({"username": "javier", "password": "una-contraseña-larga"})),
        )
        .await;
    assert_eq!(locked.status, StatusCode::LOCKED);
}

#[tokio::test]
async fn invitations_are_single_use_and_admin_only() {
    let t = app().await;
    let admin = t.setup().await;

    let inv = t
        .call(
            "POST",
            "/api/v1/invitations",
            Some(&admin),
            Some(json!({"note": "Para Ana"})),
        )
        .await;
    assert_eq!(inv.status, StatusCode::OK);
    let url = inv.body["url"].as_str().unwrap();
    assert!(url.starts_with("https://correo.test/invite/"));
    let token = url.rsplit('/').next().unwrap();
    let ttl = inv.body["expires_at"].as_i64().unwrap() - buzon_store::now();
    assert!((72 * 3600 - 5..=72 * 3600).contains(&ttl), "caduca a las 72 h");

    assert_eq!(
        t.call("GET", &format!("/api/v1/invite/{token}"), None, None).await.body["valid"],
        true
    );
    let body = json!({"username": "ana", "password": "otra-contraseña-larga"});
    let accepted = t
        .call("POST", &format!("/api/v1/invite/{token}"), None, Some(body.clone()))
        .await;
    assert_eq!(accepted.status, StatusCode::OK);
    assert_eq!(accepted.body["is_admin"], false);
    let ana = accepted.cookie.unwrap();

    let reused = t
        .call(
            "POST",
            &format!("/api/v1/invite/{token}"),
            None,
            Some(json!({"username": "eva", "password": "otra-contraseña-larga"})),
        )
        .await;
    assert_eq!(reused.status, StatusCode::GONE);
    assert_eq!(
        t.call("GET", &format!("/api/v1/invite/{token}"), None, None).await.body["valid"],
        false
    );

    assert_eq!(
        t.call("POST", "/api/v1/invitations", Some(&ana), Some(json!({})))
            .await
            .status,
        StatusCode::FORBIDDEN
    );

    let list = t.call("GET", "/api/v1/invitations", Some(&admin), None).await;
    assert_eq!(list.body[0]["status"], "used");
    assert!(
        !list.body.to_string().contains(token),
        "el token no se guarda ni se lista"
    );
}

#[tokio::test]
async fn invited_users_get_their_own_database() {
    let t = app().await;
    let admin = t.setup().await;
    let ana = t.invite_user(&admin, "ana").await;
    assert_eq!(
        t.call("GET", "/api/v1/accounts", Some(&ana), None)
            .await
            .body
            .as_array()
            .unwrap()
            .len(),
        0
    );
    assert_eq!(
        t.call("GET", "/api/v1/accounts", Some(&admin), None)
            .await
            .body
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn totp_is_required_once_enabled() {
    let t = app().await;
    let cookie = t.setup().await;
    let setup = t.call("POST", "/api/v1/me/totp/setup", Some(&cookie), None).await;
    assert_eq!(setup.status, StatusCode::OK);
    // Como haría la app del móvil: solo con la semilla en base32 que da la API.
    let secret = totp_rs::Secret::try_from_base32(setup.body["secret"].as_str().unwrap()).unwrap();
    let totp = totp_rs::Builder::new()
        .with_algorithm(totp_rs::Algorithm::SHA1)
        .with_digits(6)
        .with_step_duration(30)
        .with_secret(secret)
        .with_issuer(Some("Buzón"))
        .with_account_name("javier")
        .build()
        .unwrap();

    let bad = t
        .call(
            "POST",
            "/api/v1/me/totp/enable",
            Some(&cookie),
            Some(json!({"code": "000000"})),
        )
        .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
    let ok = t
        .call(
            "POST",
            "/api/v1/me/totp/enable",
            Some(&cookie),
            Some(json!({"code": totp.generate_current().to_string()})),
        )
        .await;
    assert_eq!(ok.status, StatusCode::OK);
    assert_eq!(ok.body["totp_enabled"], true);

    let creds = json!({"username": "javier", "password": "una-contraseña-larga"});
    let need = t.call("POST", "/api/v1/auth/login", None, Some(creds)).await;
    assert_eq!(need.body["error"], "totp_required");
    let with = t
        .call(
            "POST",
            "/api/v1/auth/login",
            None,
            Some(json!({
                "username": "javier", "password": "una-contraseña-larga", "totp": totp.generate_current().to_string()
            })),
        )
        .await;
    assert_eq!(with.status, StatusCode::OK);
}

/// Un autenticador falso con una clave P-256, como haría el navegador con una llave de acceso.
struct FakeAuthenticator {
    rng: ring::rand::SystemRandom,
    key: ring::signature::EcdsaKeyPair,
    cred_id: Vec<u8>,
    count: u32,
}

impl FakeAuthenticator {
    fn new() -> Self {
        use ring::signature::{EcdsaKeyPair, ECDSA_P256_SHA256_ASN1_SIGNING};
        let rng = ring::rand::SystemRandom::new();
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &rng).unwrap();
        let key = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8.as_ref(), &rng).unwrap();
        FakeAuthenticator {
            rng,
            key,
            cred_id: vec![1, 2, 3, 4, 5, 6, 7, 8],
            count: 0,
        }
    }

    fn spki(&self) -> Vec<u8> {
        use ring::signature::KeyPair;
        let mut spki = vec![
            0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08, 0x2a, 0x86, 0x48,
            0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00,
        ];
        spki.extend_from_slice(self.key.public_key().as_ref());
        spki
    }

    fn auth_data(&self, flags: u8, with_cred: bool) -> Vec<u8> {
        use sha2::Digest;
        let mut a = sha2::Sha256::digest(b"correo.test").to_vec();
        a.push(flags | if with_cred { 0x40 } else { 0 });
        a.extend_from_slice(&self.count.to_be_bytes());
        if with_cred {
            a.extend_from_slice(&[0; 16]);
            a.extend_from_slice(&(self.cred_id.len() as u16).to_be_bytes());
            a.extend_from_slice(&self.cred_id);
        }
        a
    }

    fn client_data(kind: &str, challenge: &str) -> Vec<u8> {
        json!({"type": kind, "challenge": challenge, "origin": "https://correo.test"})
            .to_string()
            .into_bytes()
    }

    fn create(&self, challenge: &str) -> Value {
        json!({
            "name": "Portátil",
            "id": b64(&self.cred_id),
            "client_data_json": b64(&Self::client_data("webauthn.create", challenge)),
            "authenticator_data": b64(&self.auth_data(0x05, true)),
            "public_key": b64(&self.spki()),
            "public_key_algorithm": -7,
        })
    }

    fn get(&mut self, challenge: &str) -> Value {
        use sha2::Digest;
        self.count += 1;
        let cd = Self::client_data("webauthn.get", challenge);
        let ad = self.auth_data(0x05, false);
        let mut msg = ad.clone();
        msg.extend_from_slice(&sha2::Sha256::digest(&cd));
        let sig = self.key.sign(&self.rng, &msg).unwrap();
        json!({
            "id": b64(&self.cred_id),
            "client_data_json": b64(&cd),
            "authenticator_data": b64(&ad),
            "signature": b64(sig.as_ref()),
        })
    }
}

fn b64(b: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b)
}

#[tokio::test]
async fn passkeys_log_in_without_password_or_totp() {
    let t = app().await;
    let cookie = t.setup().await;
    let mut auth = FakeAuthenticator::new();

    let opts = t.call("POST", "/api/v1/me/passkeys/options", Some(&cookie), None).await;
    assert_eq!(opts.status, StatusCode::OK, "{}", opts.body);
    assert_eq!(opts.body["rp"]["id"], "correo.test");
    let challenge = opts.body["challenge"].as_str().unwrap().to_string();

    let created = t
        .call(
            "POST",
            "/api/v1/me/passkeys",
            Some(&cookie),
            Some(auth.create(&challenge)),
        )
        .await;
    assert_eq!(created.status, StatusCode::OK, "{}", created.body);
    assert_eq!(created.body["name"], "Portátil");
    // El reto solo vale una vez.
    let again = t
        .call(
            "POST",
            "/api/v1/me/passkeys",
            Some(&cookie),
            Some(auth.create(&challenge)),
        )
        .await;
    assert_eq!(again.status, StatusCode::BAD_REQUEST);

    let list = t.call("GET", "/api/v1/me/passkeys", Some(&cookie), None).await;
    assert_eq!(list.body.as_array().unwrap().len(), 1);
    let opts = t.call("POST", "/api/v1/me/passkeys/options", Some(&cookie), None).await;
    assert_eq!(opts.body["excludeCredentials"].as_array().unwrap().len(), 1);

    let login = t.call("POST", "/api/v1/auth/passkey/options", None, None).await;
    assert_eq!(login.body["rpId"], "correo.test");
    let challenge = login.body["challenge"].as_str().unwrap().to_string();
    let assertion = auth.get(&challenge);
    let ok = t
        .call("POST", "/api/v1/auth/passkey/login", None, Some(assertion.clone()))
        .await;
    assert_eq!(ok.status, StatusCode::OK, "{}", ok.body);
    assert_eq!(ok.body["username"], "javier");
    assert!(ok.cookie.is_some());

    // Repetir la misma firma no vale.
    let replay = t
        .call("POST", "/api/v1/auth/passkey/login", None, Some(assertion))
        .await;
    assert_eq!(replay.status, StatusCode::UNAUTHORIZED);

    // Una firma de otra clave tampoco.
    let login = t.call("POST", "/api/v1/auth/passkey/options", None, None).await;
    let mut other = FakeAuthenticator::new();
    other.count = 10;
    let forged = other.get(login.body["challenge"].as_str().unwrap());
    let bad = t.call("POST", "/api/v1/auth/passkey/login", None, Some(forged)).await;
    assert_eq!(bad.status, StatusCode::UNAUTHORIZED);
    assert_eq!(bad.body["error"], "invalid_passkey");

    // Borrada la llave, ya no sirve.
    let id = list.body[0]["id"].as_str().unwrap();
    let del = t
        .call("DELETE", &format!("/api/v1/me/passkeys/{id}"), Some(&cookie), None)
        .await;
    assert_eq!(del.status, StatusCode::NO_CONTENT);
    let login = t.call("POST", "/api/v1/auth/passkey/options", None, None).await;
    let gone = auth.get(login.body["challenge"].as_str().unwrap());
    let r = t.call("POST", "/api/v1/auth/passkey/login", None, Some(gone)).await;
    assert_eq!(r.body["error"], "unknown_passkey");
}

#[tokio::test]
async fn preferences_are_validated() {
    let t = app().await;
    let cookie = t.setup().await;
    let ok = t
        .call(
            "PUT",
            "/api/v1/me/preferences",
            Some(&cookie),
            Some(json!({"mode": "classic", "view": "per_account", "language": "en"})),
        )
        .await;
    assert_eq!(ok.status, StatusCode::OK);
    assert_eq!(ok.body["preferences"]["mode"], "classic");
    assert_eq!(ok.body["language"], "en");
    assert_eq!(ok.body["preferences"]["theme"], "dark", "lo no enviado no cambia");

    let bad = t
        .call(
            "PUT",
            "/api/v1/me/preferences",
            Some(&cookie),
            Some(json!({"font_size": 101})),
        )
        .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
    let bad_lang = t
        .call(
            "PUT",
            "/api/v1/me/preferences",
            Some(&cookie),
            Some(json!({"language": "fr"})),
        )
        .await;
    assert_eq!(bad_lang.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn openapi_and_viewer_are_public() {
    let t = app().await;
    let spec = t.call("GET", "/api/openapi.json", None, None).await;
    assert_eq!(spec.status, StatusCode::OK);
    assert!(spec.body["paths"]["/api/v1/auth/login"].is_object());
    assert!(spec.body["paths"]["/api/v1/invite/{token}"].is_object());
    // OpenAPI 3.1 exige descripción en todas las respuestas.
    assert_eq!(spec.body["openapi"], "3.1.0");
    for (path, ops) in spec.body["paths"].as_object().unwrap() {
        for (method, op) in ops.as_object().unwrap() {
            for (code, resp) in op["responses"].as_object().unwrap() {
                let d = resp["description"].as_str().unwrap_or_default();
                assert!(!d.is_empty(), "{method} {path} {code} sin descripción");
            }
        }
    }

    let req = Request::builder().uri("/api/docs").body(Body::empty()).unwrap();
    let res = t.app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
}

const RAW: &str = "From: Ana <ana@ejemplo.es>\r\nTo: yo@ejemplo.es\r\nSubject: Fotos\r\nMessage-ID: <f1@ejemplo.es>\r\n\
Date: Tue, 27 Oct 2026 10:00:00 +0000\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"B\"\r\n\r\n\
--B\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nTe paso las fotos.\r\n\
--B\r\nContent-Type: text/html; name=\"pagina.html\"\r\nContent-Disposition: attachment; filename=\"página.html\"\r\n\r\n\
<script>alert(1)</script>\r\n--B--\r\n";

/// Mete correo en la base de datos del usuario como lo haría la sincronización.
async fn seed_mail(t: &T, cookie: &str) -> (Id, Id) {
    seed_raw(t, cookie, RAW).await
}

async fn seed_raw(t: &T, cookie: &str, raw: &str) -> (Id, Id) {
    let me = t.call("GET", "/api/v1/me", Some(cookie), None).await;
    let user: Id = me.body["id"].as_str().unwrap().parse().unwrap();
    let accounts = t.call("GET", "/api/v1/accounts", Some(cookie), None).await;
    let account: Id = accounts.body[0]["id"].as_str().unwrap().parse().unwrap();
    assert_eq!(accounts.body[0]["state"], "off");
    assert_eq!(accounts.body[0]["imap_security"], "tls");

    let udb = UserDb::open(t.dir.path(), user).await.unwrap();
    let inbox = udb
        .upsert_mailbox(account, "INBOX", Some("/"), Some("inbox"))
        .await
        .unwrap();
    let msg_id = Id::new();
    let raw_dir = user_raw_dir(t.dir.path(), user);
    std::fs::create_dir_all(&raw_dir).unwrap();
    std::fs::write(raw_dir.join(format!("{msg_id}.eml")), raw).unwrap();
    let m = buzon_sync::parse::parse(
        raw.as_bytes(),
        Envelope {
            id: msg_id,
            account_id: account,
            mailbox_id: inbox.id,
            uid: 1,
            size: raw.len() as u32,
            flags: Flags::default(),
            fallback_date: 0,
        },
    );
    let thread = udb.insert_message(&m).await.unwrap();
    (thread, msg_id)
}

const NEWSLETTER: &str = "From: Tienda <ofertas@news.tienda.example>\r\nTo: yo@ejemplo.es\r\nSubject: Ofertas\r\n\
Message-ID: <n1@tienda.example>\r\nDate: Tue, 27 Oct 2026 10:00:00 +0000\r\nMIME-Version: 1.0\r\n\
Content-Type: text/html; charset=utf-8\r\n\r\n\
<p>Hola</p><img src=\"https://img.tienda.example/a.png\"><img src=\"https://img.tienda.example/b.png\">\
<img src=\"https://cdn.otro.example/c.png\">\r\n";

#[tokio::test]
async fn remembers_which_remote_images_to_load() {
    let t = app().await;
    let cookie = t.setup().await;
    let (thread, msg) = seed_raw(&t, &cookie, NEWSLETTER).await;
    let url = format!("/api/v1/threads/{thread}");
    let images = || async { t.call("GET", &url, Some(&cookie), None).await.body["messages"][0]["images"].clone() };
    let set = |path: &'static str, kind: &'static str, values: Value| {
        t.call(
            "POST",
            path,
            Some(&cookie),
            Some(json!({"kind": kind, "values": values})),
        )
    };

    let img = images().await;
    assert_eq!(img["trusted_by"], Value::Null);
    assert_eq!(
        img["hosts"],
        json!([
            {"host": "img.tienda.example", "images": 2, "trusted": false},
            {"host": "cdn.otro.example", "images": 1, "trusted": false},
        ])
    );

    // Por servidor: solo ese.
    let r = set("/api/v1/images/trust", "host", json!(["IMG.tienda.example"])).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.body);
    let img = images().await;
    assert_eq!(img["hosts"][0]["trusted"], true);
    assert_eq!(img["hosts"][1]["trusted"], false);

    // Por mensaje, remitente y dominio (que incluye los subdominios): todas.
    for (kind, value, by) in [
        ("message", msg.to_string(), "message"),
        ("sender", "Ofertas@news.tienda.example".into(), "sender"),
        ("domain", "tienda.example".into(), "domain"),
    ] {
        assert_eq!(
            set("/api/v1/images/trust", kind, json!([value])).await.status,
            StatusCode::NO_CONTENT
        );
        assert_eq!(images().await["trusted_by"]["kind"], by);
        assert_eq!(
            set("/api/v1/images/untrust", kind, json!([value])).await.status,
            StatusCode::NO_CONTENT
        );
        assert_eq!(images().await["trusted_by"], Value::Null);
    }

    let list = t.call("GET", "/api/v1/images/trust", Some(&cookie), None).await;
    assert_eq!(list.body.as_array().unwrap().len(), 1);
    assert_eq!(list.body[0]["kind"], "host");
    assert_eq!(list.body[0]["value"], "img.tienda.example");

    for (kind, values) in [
        ("todo", json!(["x"])),
        ("sender", json!(["no es correo"])),
        ("host", json!(["mal host"])),
        ("domain", json!(["a;b"])),
        ("host", json!([])),
    ] {
        assert_eq!(
            set("/api/v1/images/trust", kind, values).await.status,
            StatusCode::BAD_REQUEST,
            "{kind}"
        );
    }
    assert_eq!(
        set("/api/v1/images/trust", "message", json!([Id::new().to_string()]))
            .await
            .status,
        StatusCode::NOT_FOUND
    );

    // Lo de otra persona no cuenta.
    let ana = t.invite_user(&cookie, "ana").await;
    let other = t
        .call(
            "POST",
            "/api/v1/images/trust",
            Some(&ana),
            Some(json!({"kind": "message", "values": [msg.to_string()]})),
        )
        .await;
    assert_eq!(other.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn reads_threads_messages_and_attachments() {
    let t = app().await;
    let cookie = t.setup().await;
    let (thread, msg) = seed_mail(&t, &cookie).await;

    let mbs = t.call("GET", "/api/v1/mailboxes", Some(&cookie), None).await;
    assert_eq!(mbs.body[0]["role"], "inbox");
    assert_eq!(mbs.body[0]["unread"], 1);

    let page = t.call("GET", "/api/v1/threads?role=inbox", Some(&cookie), None).await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.body);
    assert_eq!(page.body["threads"][0]["id"], thread.to_base58());
    assert_eq!(page.body["threads"][0]["subject"], "Fotos");
    assert_eq!(page.body["threads"][0]["has_attachments"], true);
    assert_eq!(page.body["next_cursor"], Value::Null);
    let bad = t.call("GET", "/api/v1/threads?role=nada", Some(&cookie), None).await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);

    let detail = t
        .call("GET", &format!("/api/v1/threads/{thread}"), Some(&cookie), None)
        .await;
    let m = &detail.body["messages"][0];
    assert_eq!(m["from"]["name"], "Ana");
    assert_eq!(m["seen"], false);
    let url = m["attachments"][0]["url"].as_str().unwrap().to_string();
    assert_eq!(url, format!("/api/v1/messages/{msg}/attachments/0"));

    // Un adjunto HTML se descarga como binario, nunca se muestra.
    let file = t.call("GET", &url, Some(&cookie), None).await;
    assert_eq!(file.status, StatusCode::OK);
    assert_eq!(file.headers["content-type"], "application/octet-stream");
    assert_eq!(file.headers["x-content-type-options"], "nosniff");
    assert!(file.headers["content-disposition"]
        .to_str()
        .unwrap()
        .contains("p%C3%A1gina.html"));
    assert!(String::from_utf8_lossy(&file.bytes).contains("<script>"));
    let none = t
        .call(
            "GET",
            &format!("/api/v1/messages/{msg}/attachments/9"),
            Some(&cookie),
            None,
        )
        .await;
    assert_eq!(none.status, StatusCode::NOT_FOUND);

    let r = t
        .call(
            "PATCH",
            &format!("/api/v1/threads/{thread}"),
            Some(&cookie),
            Some(json!({"seen": true, "flagged": true})),
        )
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    let detail = t
        .call("GET", &format!("/api/v1/threads/{thread}"), Some(&cookie), None)
        .await;
    assert_eq!(detail.body["messages"][0]["seen"], true);
    assert_eq!(detail.body["messages"][0]["flagged"], true);

    // Otra persona no ve nada de esto.
    let ana = t.invite_user(&cookie, "ana").await;
    let other = t
        .call("GET", &format!("/api/v1/threads/{thread}"), Some(&ana), None)
        .await;
    assert_eq!(other.status, StatusCode::NOT_FOUND);
    assert_eq!(
        t.call("GET", &url, Some(&ana), None).await.status,
        StatusCode::NOT_FOUND
    );
    let anon = t.call("GET", "/api/v1/threads", None, None).await;
    assert_eq!(anon.status, StatusCode::UNAUTHORIZED);

    // Al borrar la cuenta se va su correo, también el original en disco.
    let account = t.call("GET", "/api/v1/accounts", Some(&cookie), None).await.body[0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let del = t
        .call("DELETE", &format!("/api/v1/accounts/{account}"), Some(&cookie), None)
        .await;
    assert_eq!(del.status, StatusCode::NO_CONTENT);
    let page = t.call("GET", "/api/v1/threads", Some(&cookie), None).await;
    assert_eq!(page.body["threads"].as_array().unwrap().len(), 0);
    assert_eq!(
        t.call("GET", &url, Some(&cookie), None).await.status,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn new_accounts_are_checked_against_the_server() {
    let t = app().await;
    let cookie = t.setup().await;
    let account = json!({
        "name": "Trabajo", "email": "yo@trabajo.es",
        "imap_host": "127.0.0.1", "imap_port": 1,
        "smtp_host": "127.0.0.1", "smtp_port": 1,
        "login": "yo", "password": "x"
    });
    let r = t
        .call("POST", "/api/v1/accounts", Some(&cookie), Some(account.clone()))
        .await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY, "{}", r.body);
    assert_eq!(r.body["error"], "mail_login_failed");

    let mut insecure = account.clone();
    insecure["imap_security"] = json!("none");
    insecure["verify"] = json!(false);
    let r = t.call("POST", "/api/v1/accounts", Some(&cookie), Some(insecure)).await;
    assert_eq!(
        r.status,
        StatusCode::BAD_REQUEST,
        "sin cifrar no se permite por defecto"
    );

    let mut unchecked = account.clone();
    unchecked["verify"] = json!(false);
    let r = t.call("POST", "/api/v1/accounts", Some(&cookie), Some(unchecked)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    let id = r.body["id"].as_str().unwrap().to_string();
    let list = t.call("GET", "/api/v1/accounts", Some(&cookie), None).await;
    assert_eq!(list.body.as_array().unwrap().len(), 2);

    // Editar: también se comprueba con el servidor antes de guardar.
    let url = format!("/api/v1/accounts/{id}");
    let mut edit = account;
    edit["name"] = json!("Oficina");
    edit["email"] = json!("javier@trabajo.es");
    edit["imap_host"] = json!("127.0.0.2");
    edit["password"] = json!("");
    let r = t.call("PUT", &url, Some(&cookie), Some(edit.clone())).await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY, "{}", r.body);
    edit["verify"] = json!(false);
    edit["auth_mech"] = json!("cram-md5");
    let r = t.call("PUT", &url, Some(&cookie), Some(edit.clone())).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.body);
    edit["auth_mech"] = json!("plain");
    let r = t.call("PUT", &url, Some(&cookie), Some(edit.clone())).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    assert_eq!(r.body["name"], "Oficina");
    assert_eq!(r.body["auth_mech"], "plain");
    assert_eq!(r.body["imap_host"], "127.0.0.2");
    assert!(r.body.get("password").is_none());
    // La identidad sigue a la dirección nueva.
    let ids = t.call("GET", "/api/v1/identities", Some(&cookie), None).await;
    let mine: Vec<&Value> = ids
        .body
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["account_id"] == id.as_str())
        .collect();
    assert!(
        !mine.is_empty() && mine.iter().all(|i| i["email"] == "javier@trabajo.es"),
        "{}",
        ids.body
    );
    edit["name"] = json!("");
    let r = t.call("PUT", &url, Some(&cookie), Some(edit)).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    let r = t
        .call("PUT", "/api/v1/accounts/3sNoExiste", Some(&cookie), Some(json!({})))
        .await;
    assert!(r.status.is_client_error());
}

/// Servidor SMTP mínimo: acepta un envío y devuelve el sobre y el mensaje recibidos.
async fn fake_smtp() -> (u16, tokio::sync::oneshot::Receiver<(Vec<String>, String)>) {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = tokio::sync::oneshot::channel();
    tokio::spawn(async move {
        let (sock, _) = listener.accept().await.unwrap();
        let (r, mut w) = sock.into_split();
        let mut r = BufReader::new(r);
        w.write_all(b"220 falso ESMTP\r\n").await.unwrap();
        let (mut rcpt, mut data) = (Vec::new(), String::new());
        let mut line = String::new();
        loop {
            line.clear();
            if r.read_line(&mut line).await.unwrap() == 0 {
                break;
            }
            let cmd = line.trim_end().to_ascii_uppercase();
            let reply: &[u8] = if cmd.starts_with("EHLO") {
                b"250-falso\r\n250 AUTH PLAIN LOGIN\r\n"
            } else if cmd.starts_with("AUTH") {
                b"235 vale\r\n"
            } else if cmd.starts_with("RCPT") {
                rcpt.push(line.trim_end()[8..].to_string());
                b"250 vale\r\n"
            } else if cmd == "DATA" {
                w.write_all(b"354 adelante\r\n").await.unwrap();
                loop {
                    line.clear();
                    r.read_line(&mut line).await.unwrap();
                    if line == ".\r\n" {
                        break;
                    }
                    data.push_str(&line);
                }
                b"250 encolado\r\n"
            } else if cmd == "QUIT" {
                w.write_all(b"221 adios\r\n").await.unwrap();
                break;
            } else {
                b"250 vale\r\n"
            };
            w.write_all(reply).await.unwrap();
        }
        let _ = tx.send((rcpt, data));
    });
    (port, rx)
}

#[tokio::test]
async fn identities_drafts_and_uploads() {
    let t = app().await;
    let cookie = t.setup().await;
    let ids = t.call("GET", "/api/v1/identities", Some(&cookie), None).await;
    assert_eq!(ids.status, StatusCode::OK, "{}", ids.body);
    let list = ids.body.as_array().unwrap();
    assert_eq!(list.len(), 1, "la cuenta trae su identidad");
    assert_eq!(list[0]["email"], "yo@ejemplo.es");
    assert_eq!(list[0]["is_default"], true);
    let first = list[0]["id"].as_str().unwrap().to_string();
    let account = list[0]["account_id"].as_str().unwrap().to_string();

    let alias = t
        .call(
            "POST",
            "/api/v1/identities",
            Some(&cookie),
            Some(
                json!({"account_id": account, "name": "Javier V.", "email": "hola@ejemplo.es",
                "signature": "Un saludo,\nJavier\n\n", "is_default": true}),
            ),
        )
        .await;
    assert_eq!(alias.status, StatusCode::OK, "{}", alias.body);
    assert_eq!(alias.body["signature"], "Un saludo,\nJavier");
    let alias_id = alias.body["id"].as_str().unwrap().to_string();
    let ids = t.call("GET", "/api/v1/identities", Some(&cookie), None).await;
    let defaults: Vec<_> = ids
        .body
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["is_default"] == true)
        .collect();
    assert_eq!(defaults.len(), 1);
    assert_eq!(defaults[0]["id"], alias_id.as_str());

    let bad = t
        .call(
            "POST",
            "/api/v1/identities",
            Some(&cookie),
            Some(json!({"account_id": account, "name": "", "email": "sin-arroba"})),
        )
        .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);

    let del = t
        .call("DELETE", &format!("/api/v1/identities/{alias_id}"), Some(&cookie), None)
        .await;
    assert_eq!(del.status, StatusCode::NO_CONTENT);
    let last = t
        .call("DELETE", &format!("/api/v1/identities/{first}"), Some(&cookie), None)
        .await;
    assert_eq!(last.status, StatusCode::CONFLICT);
    assert_eq!(last.body["error"], "last_identity");
    let ids = t.call("GET", "/api/v1/identities", Some(&cookie), None).await;
    assert_eq!(ids.body[0]["is_default"], true, "vuelve a ser la predeterminada");

    // Subidas: sin JSON solo si llevan la cabecera propia.
    let up = t
        .upload(&cookie, Some("men%C3%BA.pdf"), "application/pdf", b"%PDF-1.4")
        .await;
    assert_eq!(up.status, StatusCode::OK, "{}", up.body);
    assert_eq!(up.body["name"], "menú.pdf");
    assert_eq!(up.body["size"], 8);
    let upload_id = up.body["id"].as_str().unwrap().to_string();
    let csrf = t.upload(&cookie, None, "text/plain", b"hola").await;
    assert_eq!(csrf.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);

    let draft = json!({"to": [{"name": "Ana", "email": "ana@ejemplo.es"}], "subject": "Menú",
        "html": "<p>Hola</p>", "text": "Hola", "attachments": [upload_id]});
    let d = t
        .call("POST", "/api/v1/drafts", Some(&cookie), Some(draft.clone()))
        .await;
    assert_eq!(d.status, StatusCode::OK, "{}", d.body);
    assert_eq!(d.body["attachments"][0]["name"], "menú.pdf");
    let draft_id = d.body["id"].as_str().unwrap().to_string();
    let mut changed = draft;
    changed["subject"] = json!("Menú del viernes");
    let u = t
        .call(
            "PUT",
            &format!("/api/v1/drafts/{draft_id}"),
            Some(&cookie),
            Some(changed),
        )
        .await;
    assert_eq!(u.body["subject"], "Menú del viernes");
    let all = t.call("GET", "/api/v1/drafts", Some(&cookie), None).await;
    assert_eq!(all.body.as_array().unwrap().len(), 1);

    // Otra persona no ve ni toca los borradores.
    let ana = t.invite_user(&cookie, "ana").await;
    let other = t
        .call(
            "PUT",
            &format!("/api/v1/drafts/{draft_id}"),
            Some(&ana),
            Some(json!({})),
        )
        .await;
    assert_eq!(other.status, StatusCode::NOT_FOUND);

    let del = t
        .call("DELETE", &format!("/api/v1/drafts/{draft_id}"), Some(&cookie), None)
        .await;
    assert_eq!(del.status, StatusCode::NO_CONTENT);
    assert_eq!(
        t.call("GET", "/api/v1/drafts", Some(&cookie), None).await.body,
        json!([])
    );
    let user = t.call("GET", "/api/v1/me", Some(&cookie), None).await.body["id"]
        .as_str()
        .unwrap()
        .to_string();
    let file = t.dir.path().join("users").join(user).join("uploads").join(&upload_id);
    assert!(!file.exists(), "el adjunto se borra con el borrador");
}

#[tokio::test]
async fn sends_replies_through_smtp() {
    let t = app_with(true).await;
    let cookie = t.setup().await;
    let (_, original) = seed_mail(&t, &cookie).await;
    let (port, received) = fake_smtp().await;
    let acc = t
        .call(
            "POST",
            "/api/v1/accounts",
            Some(&cookie),
            Some(json!({
                "name": "Pruebas", "email": "yo@pruebas.es",
                "imap_host": "127.0.0.1", "imap_port": 1, "imap_security": "none",
                "smtp_host": "127.0.0.1", "smtp_port": port, "smtp_security": "none",
                "login": "yo", "password": "x", "verify": false
            })),
        )
        .await;
    assert_eq!(acc.status, StatusCode::OK, "{}", acc.body);
    let ids = t.call("GET", "/api/v1/identities", Some(&cookie), None).await;
    let identity = ids
        .body
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["email"] == "yo@pruebas.es")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let up = t.upload(&cookie, Some("notas.txt"), "text/plain", b"apuntes").await;
    let upload_id = up.body["id"].as_str().unwrap().to_string();

    let none = t
        .call(
            "POST",
            "/api/v1/send",
            Some(&cookie),
            Some(json!({"identity_id": identity, "subject": "x"})),
        )
        .await;
    assert_eq!(none.status, StatusCode::BAD_REQUEST);

    let r = t
        .call(
            "POST",
            "/api/v1/send",
            Some(&cookie),
            Some(json!({
                "identity_id": identity,
                "to": [{"name": "Ana", "email": "ana@ejemplo.es"}],
                "bcc": [{"email": "oculto@ejemplo.es"}],
                "subject": "Re: Fotos",
                "html": "<p>¡Gracias!</p><script>alert(1)</script>",
                "text": "¡Gracias!",
                "reply_to": original.to_base58(),
                "attachments": [upload_id],
            })),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    assert!(r.body["message_id"].as_str().unwrap().ends_with("@pruebas.es"));

    let book = t.call("GET", "/api/v1/contacts", Some(&cookie), None).await;
    assert!(book
        .body
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["email"] == "ana@ejemplo.es" && c["source"] == "sent"));

    let (rcpt, data) = received.await.unwrap();
    assert_eq!(rcpt.len(), 2, "{rcpt:?}");
    assert!(data.contains("In-Reply-To: <f1@ejemplo.es>"), "{data}");
    assert!(data.contains("notas.txt"));
    assert!(!data.contains("oculto@"));
    assert!(!data.contains("<script>"), "el HTML sale saneado");
    assert!(
        !data.contains("Disposition-Notification-To"),
        "sin confirmación si no se pide"
    );
    let sent = &t.state.counters.mails_sent;
    assert_eq!(
        sent.load(std::sync::atomic::Ordering::Relaxed),
        1,
        "cuenta para /metrics"
    );

    let thread = t.call("GET", "/api/v1/threads?role=inbox", Some(&cookie), None).await;
    let detail = t
        .call(
            "GET",
            &format!("/api/v1/threads/{}", thread.body["threads"][0]["id"].as_str().unwrap()),
            Some(&cookie),
            None,
        )
        .await;
    assert_eq!(detail.body["messages"][0]["answered"], true, "{}", detail.body);

    // Si el servidor no responde, se avisa y no se pierde nada.
    let mut dead = t
        .call(
            "POST",
            "/api/v1/drafts",
            Some(&cookie),
            Some(json!({"identity_id": identity, "to": [{"email": "ana@ejemplo.es"}]})),
        )
        .await
        .body;
    let draft_id = dead["id"].take();
    let r = t
        .call(
            "POST",
            "/api/v1/send",
            Some(&cookie),
            Some(json!({"identity_id": identity, "to": [{"email": "ana@ejemplo.es"}], "draft_id": draft_id})),
        )
        .await;
    assert_eq!(r.status, StatusCode::BAD_GATEWAY, "{}", r.body);
    assert_eq!(r.body["error"], "smtp_failed");
    assert_eq!(
        t.call("GET", "/api/v1/drafts", Some(&cookie), None)
            .await
            .body
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn organizes_searches_and_labels_threads() {
    let t = app().await;
    let cookie = t.setup().await;
    let (thread, _) = seed_mail(&t, &cookie).await;
    let me = t.call("GET", "/api/v1/me", Some(&cookie), None).await;
    let user: Id = me.body["id"].as_str().unwrap().parse().unwrap();
    let account: Id = t.call("GET", "/api/v1/accounts", Some(&cookie), None).await.body[0]["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let udb = UserDb::open(t.dir.path(), user).await.unwrap();
    udb.upsert_mailbox(account, "Archivo", None, Some("archive"))
        .await
        .unwrap();
    udb.upsert_mailbox(account, "Papelera", None, Some("trash"))
        .await
        .unwrap();
    let list = |q: &str| format!("/api/v1/threads?{q}");

    // Buscar.
    let found = t.call("GET", &list("q=fotos"), Some(&cookie), None).await;
    assert_eq!(found.status, StatusCode::OK, "{}", found.body);
    assert_eq!(found.body["threads"][0]["id"], thread.to_base58());
    for (q, n) in [
        ("q=de%3Aana%20te%20paso", 1),
        ("q=de%3Aluis", 0),
        ("q=tiene%3Aadjunto%20es%3Anoleido", 1),
    ] {
        let r = t.call("GET", &list(q), Some(&cookie), None).await;
        assert_eq!(r.body["threads"].as_array().unwrap().len(), n, "{q}");
    }

    // Etiquetas.
    let bad = t
        .call(
            "POST",
            "/api/v1/labels",
            Some(&cookie),
            Some(json!({"name": "Casa", "color": "verde"})),
        )
        .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
    let label = t
        .call(
            "POST",
            "/api/v1/labels",
            Some(&cookie),
            Some(json!({"name": "Casa", "color": "#2F9A72"})),
        )
        .await;
    assert_eq!(label.status, StatusCode::OK, "{}", label.body);
    assert_eq!(label.body["color"], "#2f9a72");
    let label_id = label.body["id"].as_str().unwrap().to_string();
    let dup = t
        .call(
            "POST",
            "/api/v1/labels",
            Some(&cookie),
            Some(json!({"name": "casa", "color": "#000000"})),
        )
        .await;
    assert_eq!(dup.status, StatusCode::CONFLICT);
    let r = t
        .call(
            "POST",
            "/api/v1/threads/labels",
            Some(&cookie),
            Some(json!({"threads": [thread.to_base58()], "add": [label_id]})),
        )
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    let by_label = t
        .call("GET", &list(&format!("label={label_id}")), Some(&cookie), None)
        .await;
    assert_eq!(by_label.body["threads"][0]["labels"][0], label_id.as_str());
    let by_name = t.call("GET", &list("q=etiqueta%3Acasa"), Some(&cookie), None).await;
    assert_eq!(by_name.body["threads"].as_array().unwrap().len(), 1);
    let none = t.call("GET", &list("q=etiqueta%3Anada"), Some(&cookie), None).await;
    assert_eq!(none.body["threads"].as_array().unwrap().len(), 0);
    let detail = t
        .call("GET", &format!("/api/v1/threads/{thread}"), Some(&cookie), None)
        .await;
    assert_eq!(detail.body["labels"][0], label_id.as_str());
    assert_eq!(
        t.call("GET", "/api/v1/labels", Some(&cookie), None).await.body[0]["threads"],
        1
    );

    // Leído y destacado, varios a la vez.
    let r = t
        .call(
            "POST",
            "/api/v1/threads/flags",
            Some(&cookie),
            Some(json!({"threads": [thread.to_base58()], "seen": true, "flagged": true})),
        )
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    let page = t.call("GET", &list("role=inbox"), Some(&cookie), None).await;
    assert_eq!(page.body["threads"][0]["unread"], 0);
    assert_eq!(page.body["threads"][0]["flagged"], true);

    // Archivar, sin carpeta de spam, a la papelera y borrar para siempre.
    let mv = |to: &str| json!({"threads": [thread.to_base58()], "from_role": "inbox", "to_role": to});
    let r = t
        .call("POST", "/api/v1/threads/move", Some(&cookie), Some(mv("archive")))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    assert_eq!(r.body["moved"], 1);
    assert_eq!(
        t.call("GET", &list("role=inbox"), Some(&cookie), None).await.body["threads"],
        json!([])
    );
    assert_eq!(
        t.call("GET", &list("role=archive"), Some(&cookie), None).await.body["threads"][0]["id"],
        thread.to_base58()
    );
    let r = t
        .call(
            "POST",
            "/api/v1/threads/move",
            Some(&cookie),
            Some(json!({"threads": [thread.to_base58()], "to_role": "junk"})),
        )
        .await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    assert_eq!(r.body["error"], "missing_folder");
    let r = t
        .call(
            "POST",
            "/api/v1/threads/move",
            Some(&cookie),
            Some(json!({"threads": [thread.to_base58()], "to_role": "sent"})),
        )
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "a Enviados no se mueve");

    // Lo recién movido espera a que el servidor lo confirme antes de volver a moverse,
    // así que para la prueba se da por confirmado.
    sqlx_confirm(&udb).await;
    let r = t
        .call(
            "POST",
            "/api/v1/threads/move",
            Some(&cookie),
            Some(json!({"threads": [thread.to_base58()], "to_role": "trash"})),
        )
        .await;
    assert_eq!(r.body["moved"], 1);
    let r = t
        .call(
            "POST",
            "/api/v1/threads/delete",
            Some(&cookie),
            Some(json!({"threads": [thread.to_base58()]})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    assert_eq!(r.body["deleted"], 1);
    assert_eq!(
        t.call("GET", &format!("/api/v1/threads/{thread}"), Some(&cookie), None)
            .await
            .status,
        StatusCode::NOT_FOUND
    );

    // Otra persona no puede tocar nada de esto.
    let ana = t.invite_user(&cookie, "ana").await;
    let r = t
        .call(
            "PUT",
            &format!("/api/v1/labels/{label_id}"),
            Some(&ana),
            Some(json!({"name": "Mía", "color": "#000000"})),
        )
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
}

/// Da por confirmados en el servidor los mensajes movidos (como haría la sincronización).
async fn sqlx_confirm(udb: &UserDb) {
    for mb in udb.mailboxes(None).await.unwrap() {
        for t in udb
            .threads(&buzon_store::mail::ThreadQuery {
                mailbox: Some(mb.mailbox.id),
                limit: 100,
                ..Default::default()
            })
            .await
            .unwrap()
        {
            let th = udb.thread(t.id).await.unwrap().unwrap();
            for m in th.messages.iter().filter(|m| m.uid == 0) {
                udb.confirm_move_for_tests(m.id, 99).await.unwrap();
            }
        }
    }
}

#[tokio::test]
async fn rules_and_address_book() {
    let t = app().await;
    let cookie = t.setup().await;
    let label = t
        .call(
            "POST",
            "/api/v1/labels",
            Some(&cookie),
            Some(json!({"name": "Facturas", "color": "#c4683a"})),
        )
        .await;
    let label_id = label.body["id"].as_str().unwrap().to_string();

    let empty = t
        .call(
            "POST",
            "/api/v1/rules",
            Some(&cookie),
            Some(json!({"name": "Todo", "mark_read": true})),
        )
        .await;
    assert_eq!(empty.status, StatusCode::BAD_REQUEST, "sin condiciones no");
    let nothing = t
        .call(
            "POST",
            "/api/v1/rules",
            Some(&cookie),
            Some(json!({"name": "Nada", "from_has": "x"})),
        )
        .await;
    assert_eq!(nothing.status, StatusCode::BAD_REQUEST, "sin acciones no");
    let rule = t
        .call(
            "POST",
            "/api/v1/rules",
            Some(&cookie),
            Some(json!({"name": "Luz", "from_has": "@luz.es", "subject_has": "factura",
                "label_id": label_id, "mark_read": true, "move_to": "archive"})),
        )
        .await;
    assert_eq!(rule.status, StatusCode::OK, "{}", rule.body);
    assert_eq!(rule.body["enabled"], true);
    assert_eq!(rule.body["move_to"], "archive");
    let id = rule.body["id"].as_str().unwrap().to_string();
    let mut changed = rule.body.clone();
    changed["enabled"] = json!(false);
    let r = t
        .call("PUT", &format!("/api/v1/rules/{id}"), Some(&cookie), Some(changed))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    assert_eq!(r.body["enabled"], false);
    assert_eq!(
        t.call("GET", "/api/v1/rules", Some(&cookie), None)
            .await
            .body
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let del = t
        .call("DELETE", &format!("/api/v1/rules/{id}"), Some(&cookie), None)
        .await;
    assert_eq!(del.status, StatusCode::NO_CONTENT);

    // Libreta.
    let c = t
        .call(
            "POST",
            "/api/v1/contacts",
            Some(&cookie),
            Some(json!({"name": "Ana", "email": "ana@ejemplo.es"})),
        )
        .await;
    assert_eq!(c.status, StatusCode::OK, "{}", c.body);
    assert_eq!(c.body["source"], "manual");
    let dup = t
        .call(
            "POST",
            "/api/v1/contacts",
            Some(&cookie),
            Some(json!({"email": "ANA@ejemplo.es"})),
        )
        .await;
    assert_eq!(dup.status, StatusCode::CONFLICT);
    let bad = t
        .call("POST", "/api/v1/contacts", Some(&cookie), Some(json!({"email": "ana"})))
        .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
    let imp = t
        .call(
            "POST",
            "/api/v1/contacts/import",
            Some(&cookie),
            Some(json!({"vcard": "BEGIN:VCARD\nFN:Luis\nEMAIL:luis@ejemplo.es\nEND:VCARD\nBEGIN:VCARD\nFN:Ana G\nEMAIL:ana@ejemplo.es\nEND:VCARD\n"})),
        )
        .await;
    assert_eq!(imp.body, json!({"added": 1, "existing": 1}));
    let list = t.call("GET", "/api/v1/contacts?q=ejemplo", Some(&cookie), None).await;
    assert_eq!(list.body.as_array().unwrap().len(), 2);
    let sug = t
        .call("GET", "/api/v1/contacts/suggest?q=lu", Some(&cookie), None)
        .await;
    assert_eq!(sug.body[0]["email"], "luis@ejemplo.es");
    let id = c.body["id"].as_str().unwrap();
    let r = t
        .call(
            "PUT",
            &format!("/api/v1/contacts/{id}"),
            Some(&cookie),
            Some(json!({"name": "Ana García", "email": "ana@ejemplo.es", "phone": "600"})),
        )
        .await;
    assert_eq!(r.body["name"], "Ana García");
    assert_eq!(
        t.call("DELETE", &format!("/api/v1/contacts/{id}"), Some(&cookie), None)
            .await
            .status,
        StatusCode::NO_CONTENT
    );
}

#[tokio::test]
async fn focus_flow_screener_piles_and_notes() {
    let t = app().await;
    let cookie = t.setup().await;
    let (thread, msg) = seed_mail(&t, &cookie).await;
    let me = t.call("GET", "/api/v1/me", Some(&cookie), None).await;
    let user: Id = me.body["id"].as_str().unwrap().parse().unwrap();
    let udb = UserDb::open(t.dir.path(), user).await.unwrap();
    // El correo llegó después de la primera descarga: su remitente espera aprobación.
    let from = udb.thread(thread).await.unwrap().unwrap().messages[0]
        .from
        .clone()
        .unwrap();
    assert!(udb.screen_sender(&from, "principal", true).await.unwrap());
    let ids = |r: &Res| -> Vec<String> {
        r.body["threads"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x["id"].as_str().unwrap().to_string())
            .collect()
    };
    let view = |v: &str| format!("/api/v1/threads?view={v}");
    let tid = thread.to_base58();

    let r = t.call("GET", &view("screener"), Some(&cookie), None).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    assert_eq!(ids(&r), std::slice::from_ref(&tid));
    assert!(ids(&t.call("GET", &view("principal"), Some(&cookie), None).await).is_empty());
    assert_eq!(
        t.call("GET", &view("nada"), Some(&cookie), None).await.status,
        StatusCode::BAD_REQUEST
    );
    let pending = t
        .call("GET", "/api/v1/senders?status=pending", Some(&cookie), None)
        .await;
    assert_eq!(pending.body[0]["email"], from.email);
    assert_eq!(pending.body[0]["last_thread"], tid);
    assert_eq!(pending.headers["x-total-count"], "1");
    let page = t
        .call(
            "GET",
            "/api/v1/senders?status=pending&limit=1&offset=1",
            Some(&cookie),
            None,
        )
        .await;
    assert_eq!(
        (page.body.as_array().unwrap().len(), &page.headers["x-total-count"]),
        (0, &"1".parse().unwrap())
    );
    let found = t
        .call("GET", "/api/v1/senders?status=pending&q=zzz", Some(&cookie), None)
        .await;
    assert_eq!(found.headers["x-total-count"], "0");
    let counts = t.call("GET", "/api/v1/flow", Some(&cookie), None).await;
    assert_eq!(counts.body["screener"], 1, "{}", counts.body);

    // Aprobar, a Novedades.
    let bad = json!({"email": from.email, "status": "quizá"});
    assert_eq!(
        t.call("PUT", "/api/v1/senders", Some(&cookie), Some(bad)).await.status,
        StatusCode::BAD_REQUEST
    );
    let ok = t
        .call(
            "PUT",
            "/api/v1/senders",
            Some(&cookie),
            Some(json!({"email": from.email, "status": "approved", "bucket": "news"})),
        )
        .await;
    assert_eq!(ok.status, StatusCode::OK, "{}", ok.body);
    assert_eq!(ok.body["bucket"], "news");
    assert_eq!(
        ids(&t.call("GET", &view("news"), Some(&cookie), None).await),
        std::slice::from_ref(&tid)
    );
    let detail = t
        .call("GET", &format!("/api/v1/threads/{tid}"), Some(&cookie), None)
        .await;
    assert_eq!(detail.body["sender"]["status"], "approved");
    assert_eq!(detail.body["messages"][0]["trackers"], json!([]));

    // Pilas y pospuestos.
    let flow = |body: serde_json::Value| t.call("POST", "/api/v1/threads/flow", Some(&cookie), Some(body));
    assert_eq!(flow(json!({"threads": [tid]})).await.status, StatusCode::BAD_REQUEST);
    assert_eq!(
        flow(json!({"threads": [tid], "reply_later": true})).await.status,
        StatusCode::NO_CONTENT
    );
    let rl = t.call("GET", &view("reply_later"), Some(&cookie), None).await;
    assert_eq!(ids(&rl), std::slice::from_ref(&tid));
    assert_eq!(rl.body["threads"][0]["reply_later"], true);
    assert!(ids(&t.call("GET", &view("news"), Some(&cookie), None).await).is_empty());
    assert_eq!(
        flow(json!({"threads": [tid], "snooze_until": 1})).await.status,
        StatusCode::BAD_REQUEST
    );
    let later = buzon_store::now() + 86_400;
    assert_eq!(
        flow(json!({"threads": [tid], "snooze_until": later})).await.status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        ids(&t.call("GET", &view("snoozed"), Some(&cookie), None).await),
        std::slice::from_ref(&tid)
    );
    assert!(ids(&t.call("GET", &view("reply_later"), Some(&cookie), None).await).is_empty());
    assert_eq!(
        flow(json!({"threads": [tid], "snooze_until": 0, "reply_later": false}))
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        ids(&t.call("GET", &view("news"), Some(&cookie), None).await),
        std::slice::from_ref(&tid)
    );

    // Nota privada.
    for (id, status) in [
        (tid.clone(), StatusCode::NO_CONTENT),
        (Id::new().to_base58(), StatusCode::NOT_FOUND),
    ] {
        let url = format!("/api/v1/threads/{id}/note");
        let r = t
            .call("PUT", &url, Some(&cookie), Some(json!({"note": "Llevar vino"})))
            .await;
        assert_eq!(r.status, status);
    }
    let detail = t
        .call("GET", &format!("/api/v1/threads/{tid}"), Some(&cookie), None)
        .await;
    assert_eq!(detail.body["note"], "Llevar vino");
    assert_eq!(
        t.call("GET", &view("news"), Some(&cookie), None).await.body["threads"][0]["has_note"],
        true
    );
    let _ = msg;
}

#[tokio::test]
async fn sender_rules_and_known_senders() {
    let t = app().await;
    let cookie = t.setup().await;
    let (thread, _) = seed_mail(&t, &cookie).await;
    let me = t.call("GET", "/api/v1/me", Some(&cookie), None).await;
    let user: Id = me.body["id"].as_str().unwrap().parse().unwrap();
    let udb = UserDb::open(t.dir.path(), user).await.unwrap();
    let from = udb.thread(thread).await.unwrap().unwrap().messages[0]
        .from
        .clone()
        .unwrap();
    assert!(udb.screen_sender(&from, "principal", true).await.unwrap());
    let domain = from.email.rsplit_once('@').unwrap().1.to_string();
    let rule = |body: Value| t.call("POST", "/api/v1/sender-rules", Some(&cookie), Some(body));

    // Patrones malos, con su código para que la interfaz los traduzca.
    for (kind, pattern, code) in [
        ("domain", "localhost", "bad_domain"),
        ("email", "ana", "bad_email"),
        ("wildcard", "*@*", "matches_all"),
        ("regex", "(a", "bad_regex"),
        ("regex", r"(a)\1", "bad_regex"),
        ("regex", ".*", "matches_all"),
        ("regex", r"(\w{50}){50}", "regex_too_big"),
        ("glob", "x", "bad_kind"),
    ] {
        let r = rule(json!({"kind": kind, "pattern": pattern, "status": "approved"})).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{kind} {pattern}");
        assert_eq!(r.body["error"], code, "{kind} {pattern}: {}", r.body);
    }
    let long = "a".repeat(300);
    let r = rule(json!({"kind": "regex", "pattern": long, "status": "approved"})).await;
    assert_eq!(r.body["error"], "pattern_too_long");
    let r = rule(json!({"kind": "domain", "pattern": "x.es", "status": "maybe"})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);

    // Aprobar el dominio a Novedades decide a quien esperaba.
    let r = rule(json!({"kind": "domain", "pattern": format!("@{}", domain.to_uppercase()), "status": "approved", "bucket": "news"})).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.body);
    assert_eq!(r.body["applied"], 1);
    assert_eq!(r.body["rule"]["pattern"], domain);
    let id = r.body["rule"]["id"].as_str().unwrap().to_string();
    let r = rule(json!({"kind": "domain", "pattern": domain, "status": "blocked"})).await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    let r = rule(json!({"kind": "regex", "pattern": r"^promo[0-9]*@", "status": "blocked"})).await;
    assert_eq!((r.status, r.body["applied"].as_u64()), (StatusCode::CREATED, Some(0)));
    let list = t.call("GET", "/api/v1/sender-rules", Some(&cookie), None).await;
    assert_eq!(list.body.as_array().unwrap().len(), 2);
    assert_eq!(list.body[0]["kind"], "regex");

    // La lista de Ajustes: aprobados, búsqueda y página.
    let all = t
        .call("GET", "/api/v1/senders/all?status=approved", Some(&cookie), None)
        .await;
    assert_eq!(all.status, StatusCode::OK, "{}", all.body);
    assert_eq!(all.body["total"], 1);
    assert_eq!(all.body["senders"][0]["email"], from.email.to_lowercase());
    assert_eq!(all.body["senders"][0]["bucket"], "news");
    assert_eq!(all.body["senders"][0]["threads"], 1);
    let none = t
        .call("GET", "/api/v1/senders/all?status=blocked&q=zz", Some(&cookie), None)
        .await;
    assert_eq!(none.body["total"], 0);
    for (query, total) in [("bucket=news", 1), ("bucket=receipts", 0)] {
        let r = t
            .call("GET", &format!("/api/v1/senders/all?{query}"), Some(&cookie), None)
            .await;
        assert_eq!(r.body["total"], total, "{query}");
    }
    assert_eq!(
        t.call("GET", "/api/v1/senders/all?bucket=x", Some(&cookie), None)
            .await
            .status,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        t.call("GET", "/api/v1/senders/all?status=x", Some(&cookie), None)
            .await
            .status,
        StatusCode::BAD_REQUEST
    );

    // Olvidar y borrar la regla.
    let url = format!("/api/v1/senders/{}", from.email.to_lowercase().replace('@', "%40"));
    assert_eq!(
        t.call("DELETE", &url, Some(&cookie), None).await.status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        t.call("DELETE", &url, Some(&cookie), None).await.status,
        StatusCode::NOT_FOUND
    );
    let url = format!("/api/v1/sender-rules/{id}");
    assert_eq!(
        t.call("DELETE", &url, Some(&cookie), None).await.status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        t.call("DELETE", &url, Some(&cookie), None).await.status,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn api_tokens_have_scopes_and_can_be_revoked() {
    let t = app().await;
    let admin = t.setup().await;

    for bad in [
        json!({"name": "x", "scopes": []}),
        json!({"name": "x", "scopes": ["root"]}),
        json!({"name": "", "scopes": ["mail:read"]}),
        json!({"name": "x", "scopes": ["mail:read"], "expires_days": 0}),
    ] {
        let r = t.call("POST", "/api/v1/tokens", Some(&admin), Some(bad)).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.body);
    }
    let r = t
        .call(
            "POST",
            "/api/v1/tokens",
            Some(&admin),
            Some(json!({"name": "Script", "scopes": ["mail:read", "mail:read"], "expires_days": 30})),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.body);
    let token = r.body["token"].as_str().unwrap().to_string();
    assert!(token.starts_with("bz_"));
    assert!(token.starts_with(r.body["prefix"].as_str().unwrap()));
    assert_eq!(r.body["scopes"], json!(["mail:read"]));
    let id = r.body["id"].as_str().unwrap().to_string();

    // Lee, pero no cambia nada ni entra en lo que es solo de la web.
    assert_eq!(
        t.call("GET", "/api/v1/threads", Some(&token), None).await.status,
        StatusCode::OK
    );
    assert_eq!(
        t.call("GET", "/api/v1/mailboxes", Some(&token), None).await.status,
        StatusCode::OK
    );
    let r = t
        .call(
            "POST",
            "/api/v1/threads/flags",
            Some(&token),
            Some(json!({"threads": [], "seen": true})),
        )
        .await;
    assert_eq!(
        (r.status, r.body["error"].as_str()),
        (StatusCode::FORBIDDEN, Some("scope_required"))
    );
    for (m, uri) in [
        ("GET", "/api/v1/me"),
        ("GET", "/api/v1/tokens"),
        ("GET", "/api/v1/invitations"),
        ("POST", "/api/v1/auth/logout"),
    ] {
        let r = t.call(m, uri, Some(&token), None).await;
        assert_eq!(
            (r.status, r.body["error"].as_str()),
            (StatusCode::FORBIDDEN, Some("session_required")),
            "{uri}"
        );
    }
    let r = t.call("GET", "/api/v1/threads", Some("bz_noexiste"), None).await;
    assert_eq!(
        (r.status, r.body["error"].as_str()),
        (StatusCode::UNAUTHORIZED, Some("invalid_token"))
    );

    let list = t.call("GET", "/api/v1/tokens", Some(&admin), None).await.body;
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert!(list[0]["last_used_at"].is_i64());
    assert!(list[0].get("token").is_none(), "el token no se vuelve a mostrar");

    assert_eq!(
        t.call("DELETE", &format!("/api/v1/tokens/{id}"), Some(&admin), None)
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        t.call("GET", "/api/v1/threads", Some(&token), None).await.status,
        StatusCode::UNAUTHORIZED
    );

    // Límite por minuto, por token.
    let tok = Id::new();
    for _ in 0..buzon_api::session::RATE_LIMIT {
        assert!(t.state.rate_ok(tok, 120));
    }
    assert!(!t.state.rate_ok(tok, 150));
    assert!(t.state.rate_ok(Id::new(), 150), "otro token tiene su propio límite");
    assert!(t.state.rate_ok(tok, 180), "minuto nuevo");

    // La especificación explica cómo autenticarse con token.
    let spec = t.call("GET", "/api/openapi.json", None, None).await.body;
    assert_eq!(spec["components"]["securitySchemes"]["token"]["scheme"], "bearer");
}

/// Servidor HTTP mínimo que apunta lo que le llega y responde con los códigos dados, en orden.
async fn fake_hook(codes: Vec<u16>) -> (u16, tokio::sync::mpsc::UnboundedReceiver<Hit>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(async move {
        let mut codes = codes.into_iter();
        loop {
            let (mut s, _) = listener.accept().await.unwrap();
            let mut buf = Vec::new();
            let mut chunk = [0u8; 4096];
            let (head, body) = loop {
                let n = s.read(&mut chunk).await.unwrap();
                buf.extend_from_slice(&chunk[..n]);
                let text = String::from_utf8_lossy(&buf).to_string();
                if let Some((head, body)) = text.split_once("\r\n\r\n") {
                    let len: usize = head
                        .lines()
                        .find_map(|l| {
                            l.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .map(|v| v.trim().parse().unwrap())
                        })
                        .unwrap_or(0);
                    if body.len() >= len || n == 0 {
                        break (head.to_string(), body.to_string());
                    }
                }
            };
            let headers = head
                .lines()
                .skip(1)
                .filter_map(|l| l.split_once(':'))
                .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
                .collect();
            let code = codes.next().unwrap_or(200);
            let _ = s
                .write_all(format!("HTTP/1.1 {code} X\r\ncontent-length: 0\r\nconnection: close\r\n\r\n").as_bytes())
                .await;
            let _ = tx.send((headers, body));
        }
    });
    (port, rx)
}

type Hit = (Vec<(String, String)>, String);

async fn wait(rx: &mut tokio::sync::mpsc::UnboundedReceiver<Hit>) -> Hit {
    tokio::time::timeout(std::time::Duration::from_secs(10), rx.recv())
        .await
        .expect("el webhook no llega")
        .unwrap()
}

/// Historial de envíos, cuando ya no queda ninguno sin intentar.
async fn deliveries(t: &T, admin: &str, hook: &str) -> Value {
    let uri = format!("/api/v1/webhooks/{hook}/deliveries");
    for _ in 0..50 {
        let list = t.call("GET", &uri, Some(admin), None).await.body;
        if list
            .as_array()
            .unwrap()
            .iter()
            .all(|d| d["attempts"].as_i64() > Some(0))
        {
            return list;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("el envío no termina");
}

#[tokio::test]
async fn webhooks_are_signed_queued_and_redelivered() {
    let t = app_with(true).await;
    buzon_api::hooks::start(t.state.clone());
    let admin = t.setup().await;
    let (port, mut hits) = fake_hook(vec![500, 200, 200]).await;

    let r = t
        .call(
            "POST",
            "/api/v1/webhooks",
            Some(&admin),
            Some(json!({"url": "https://a.example/", "events": ["nada"]})),
        )
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    let r = t
        .call(
            "POST",
            "/api/v1/webhooks",
            Some(&admin),
            Some(json!({"url": format!("http://127.0.0.1:{port}/hook"), "events": ["contact.screened"], "description": "n8n"})),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.body);
    let secret = r.body["secret"].as_str().unwrap().to_string();
    assert!(secret.starts_with("whsec_"));
    let hook = r.body["id"].as_str().unwrap().to_string();

    // Un evento al que no está suscrito no sale.
    let r = t
        .call(
            "POST",
            "/api/v1/threads/labels",
            Some(&admin),
            Some(json!({"threads": [Id::new()], "add": []})),
        )
        .await;
    assert!(r.status.is_success() || r.status == StatusCode::NOT_FOUND, "{}", r.body);

    let r = t
        .call(
            "PUT",
            "/api/v1/senders",
            Some(&admin),
            Some(json!({"email": "ana@ejemplo.es", "status": "approved", "bucket": "news"})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);

    let (headers, body) = wait(&mut hits).await;
    let h = |k: &str| {
        headers
            .iter()
            .find(|(n, _)| n == k)
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    };
    assert_eq!(h("buzon-event"), "contact.screened");
    let sig = h("buzon-signature");
    let (ts, v1) = sig.split_once(',').unwrap();
    let ts: i64 = ts.strip_prefix("t=").unwrap().parse().unwrap();
    assert_eq!(
        v1.strip_prefix("v1=").unwrap(),
        buzon_api::hooks::signature(secret.as_bytes(), ts, &body)
    );
    let payload: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(payload["event"], "contact.screened");
    assert_eq!(payload["data"]["email"], "ana@ejemplo.es");
    assert_eq!(payload["data"]["bucket"], "news");

    // Respondió 500: queda pendiente de reintento.
    let list = deliveries(&t, &admin, &hook).await;
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(
        (list[0]["status"].as_str(), list[0]["response"].as_i64()),
        (Some("pending"), Some(500))
    );
    assert!(list[0]["next_at"].as_i64().unwrap() > ts);
    let failed = t.call("GET", "/api/v1/webhooks", Some(&admin), None).await.body;
    assert_eq!(failed[0]["description"], "n8n");

    // Reenviar: mismo contenido, envío nuevo.
    let d = list[0]["id"].as_str().unwrap();
    let r = t
        .call(
            "POST",
            &format!("/api/v1/webhooks/deliveries/{d}/redeliver"),
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.body);
    let (_, again) = wait(&mut hits).await;
    assert_eq!(again, body);
    // La prueba llega aunque no esté suscrito a `ping`.
    assert_eq!(
        t.call("POST", &format!("/api/v1/webhooks/{hook}/test"), Some(&admin), None)
            .await
            .status,
        StatusCode::ACCEPTED
    );
    let (headers, _) = wait(&mut hits).await;
    assert!(headers.iter().any(|(k, v)| k == "buzon-event" && v == "ping"));
    let list = deliveries(&t, &admin, &hook).await;
    let statuses: Vec<_> = list
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["status"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(statuses.iter().filter(|s| *s == "ok").count(), 2, "{list}");

    // Pausado: no se pone nada en cola.
    let r = t
        .call(
            "PUT",
            &format!("/api/v1/webhooks/{hook}"),
            Some(&admin),
            Some(json!({"active": false})),
        )
        .await;
    assert_eq!(r.body["active"], false);
    t.call(
        "PUT",
        "/api/v1/senders",
        Some(&admin),
        Some(json!({"email": "luis@ejemplo.es", "status": "blocked"})),
    )
    .await;
    assert_eq!(deliveries(&t, &admin, &hook).await.as_array().unwrap().len(), 3);

    // Con token: hace falta el permiso `webhooks`.
    let tok = |scopes: Value| {
        t.call(
            "POST",
            "/api/v1/tokens",
            Some(&admin),
            Some(json!({"name": "x", "scopes": scopes})),
        )
    };
    let reader = tok(json!(["mail:read"])).await.body["token"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        t.call("GET", "/api/v1/webhooks", Some(&reader), None).await.status,
        StatusCode::FORBIDDEN
    );
    let hooks = tok(json!(["webhooks"])).await.body["token"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        t.call("GET", "/api/v1/webhooks", Some(&hooks), None).await.status,
        StatusCode::OK
    );

    assert_eq!(
        t.call("DELETE", &format!("/api/v1/webhooks/{hook}"), Some(&admin), None)
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    assert!(t
        .call("GET", "/api/v1/webhooks", Some(&admin), None)
        .await
        .body
        .as_array()
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn scheduled_sends_can_be_undone_and_followed_up() {
    let t = app_with(true).await;
    buzon_api::start_background(t.state.clone());
    let cookie = t.setup().await;
    let (port, received) = fake_smtp().await;
    let acc = t
        .call(
            "POST",
            "/api/v1/accounts",
            Some(&cookie),
            Some(json!({
                "name": "Pruebas", "email": "yo@pruebas.es",
                "imap_host": "127.0.0.1", "imap_port": 1, "imap_security": "none",
                "smtp_host": "127.0.0.1", "smtp_port": port, "smtp_security": "none",
                "login": "yo", "password": "x", "verify": false
            })),
        )
        .await;
    assert_eq!(acc.status, StatusCode::OK, "{}", acc.body);
    let ids = t.call("GET", "/api/v1/identities", Some(&cookie), None).await;
    let identity = ids
        .body
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["email"] == "yo@pruebas.es")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let now = buzon_store::now();
    let mail = |subject: &str, send_at: i64| {
        json!({
            "identity_id": identity, "to": [{"email": "ana@ejemplo.es"}],
            "subject": subject, "text": "Hola", "send_at": send_at, "follow_up_days": 3,
            "read_receipt": true,
        })
    };

    for bad in [
        json!({"identity_id": identity, "subject": "x", "send_at": now + 60}),
        json!({"identity_id": identity, "to": [{"email": "ana@ejemplo.es"}], "send_at": now + 400 * 86400}),
        json!({"identity_id": identity, "to": [{"email": "ana@ejemplo.es"}], "send_at": now + 60, "follow_up_days": 90}),
    ] {
        let r = t.call("POST", "/api/v1/send", Some(&cookie), Some(bad)).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.body);
    }

    // Programado para mañana: se puede cancelar y vuelve a Borradores.
    let r = t
        .call("POST", "/api/v1/send", Some(&cookie), Some(mail("Mañana", now + 86400)))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    assert!(r.body["message_id"].is_null());
    let later = r.body["scheduled_id"].as_str().unwrap().to_string();
    let list = t.call("GET", "/api/v1/scheduled", Some(&cookie), None).await.body;
    assert_eq!(
        (list[0]["subject"].as_str(), list[0]["follow_up_days"].as_i64()),
        (Some("Mañana"), Some(3))
    );
    assert!(t
        .call("GET", "/api/v1/drafts", Some(&cookie), None)
        .await
        .body
        .as_array()
        .unwrap()
        .is_empty());
    let r = t
        .call(
            "POST",
            &format!("/api/v1/scheduled/{later}/cancel"),
            Some(&cookie),
            None,
        )
        .await;
    assert_eq!(
        (r.status, r.body["send_at"].is_null()),
        (StatusCode::OK, true),
        "{}",
        r.body
    );
    let back = t.call("GET", "/api/v1/drafts", Some(&cookie), None).await.body;
    assert_eq!(
        (back[0]["subject"].as_str(), back[0]["read_receipt"].as_bool()),
        (Some("Mañana"), Some(true))
    );
    let r = t
        .call(
            "POST",
            &format!("/api/v1/scheduled/{later}/cancel"),
            Some(&cookie),
            None,
        )
        .await;
    assert_eq!(r.status, StatusCode::CONFLICT);

    // «Deshacer envío»: sale a los pocos segundos si nadie lo cancela.
    let r = t
        .call(
            "POST",
            "/api/v1/send",
            Some(&cookie),
            Some(mail("Presupuesto", now + 1)),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    let (rcpt, data) = tokio::time::timeout(std::time::Duration::from_secs(10), received)
        .await
        .expect("el envío programado no sale")
        .unwrap();
    assert_eq!(rcpt.len(), 1);
    assert!(data.contains("Subject: Presupuesto"), "{data}");
    assert!(
        data.contains("Disposition-Notification-To: "),
        "pide confirmación de lectura: {data}"
    );
    for _ in 0..50 {
        if t.call("GET", "/api/v1/scheduled", Some(&cookie), None)
            .await
            .body
            .as_array()
            .unwrap()
            .is_empty()
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert!(t
        .call("GET", "/api/v1/scheduled", Some(&cookie), None)
        .await
        .body
        .as_array()
        .unwrap()
        .is_empty());

    // Seguimiento: espera respuesta, aún sin vencer.
    let f = t.call("GET", "/api/v1/followups", Some(&cookie), None).await.body;
    assert_eq!(f.as_array().unwrap().len(), 1, "{f}");
    assert_eq!(
        (f[0]["subject"].as_str(), f[0]["to"][0]["email"].as_str()),
        (Some("Presupuesto"), Some("ana@ejemplo.es"))
    );
    assert!(f[0]["due_at"].as_i64().unwrap() >= now + 3 * 86400);
    assert!(t
        .call("GET", "/api/v1/followups?due=true", Some(&cookie), None)
        .await
        .body
        .as_array()
        .unwrap()
        .is_empty());
    let id = f[0]["id"].as_str().unwrap();
    assert_eq!(
        t.call("DELETE", &format!("/api/v1/followups/{id}"), Some(&cookie), None)
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    assert!(t
        .call("GET", "/api/v1/followups", Some(&cookie), None)
        .await
        .body
        .as_array()
        .unwrap()
        .is_empty());
}

/// Servidor de tokens de OAuth2 falso: contesta en orden y devuelve el cuerpo de cada petición.
async fn fake_token_server(replies: Vec<(u16, Value)>) -> (u16, tokio::sync::mpsc::UnboundedReceiver<String>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(async move {
        let mut replies = replies.into_iter();
        loop {
            let (mut s, _) = listener.accept().await.unwrap();
            let mut buf = Vec::new();
            let mut chunk = [0u8; 4096];
            let body = loop {
                let n = s.read(&mut chunk).await.unwrap();
                buf.extend_from_slice(&chunk[..n]);
                let text = String::from_utf8_lossy(&buf).to_string();
                if let Some((head, body)) = text.split_once("\r\n\r\n") {
                    let len: usize = head
                        .lines()
                        .find_map(|l| {
                            l.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .map(|v| v.trim().parse().unwrap())
                        })
                        .unwrap_or(0);
                    if body.len() >= len || n == 0 {
                        break body.to_string();
                    }
                }
            };
            let (code, json) = replies.next().unwrap_or((500, json!({})));
            let json = json.to_string();
            let _ = s
                .write_all(
                    format!(
                        "HTTP/1.1 {code} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{json}",
                        json.len()
                    )
                    .as_bytes(),
                )
                .await;
            let _ = tx.send(body);
        }
    });
    (port, rx)
}

fn query_param(url: &str, key: &str) -> String {
    url.split_once('?')
        .unwrap()
        .1
        .split('&')
        .find_map(|kv| kv.strip_prefix(&format!("{key}=")))
        .unwrap()
        .to_string()
}

#[tokio::test]
async fn gmail_accounts_connect_with_oauth2_and_refresh_tokens() {
    use buzon_sync::oauth::{fake_id_token, pkce_challenge};
    use buzon_sync::{Auth, OAuthApp, Provider};

    let id_token = fake_id_token("ana@gmail.com");
    let (port, mut hits) = fake_token_server(vec![
        (
            200,
            json!({"access_token": "at1", "refresh_token": "rt1", "expires_in": 3600, "id_token": id_token}),
        ),
        (
            200,
            json!({"access_token": "at2", "refresh_token": "rt2", "expires_in": 3600}),
        ),
        (
            200,
            json!({"access_token": "at3", "refresh_token": "rt3", "id_token": id_token}),
        ),
        (400, json!({"error": "invalid_grant"})),
    ])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let db = AppDb::open(&dir.path().join("app.db")).await.unwrap();
    let mut state = AppState::new(
        db,
        dir.path().to_path_buf(),
        MasterKey::generate(),
        true,
        Some("https://correo.test".into()),
    );
    let mut google = OAuthApp::google("cliente".into(), "secreto".into());
    google.token_url = format!("http://127.0.0.1:{port}/token");
    state.oauth.insert(Provider::Google, Arc::new(google));
    let state = Arc::new(state);
    let t = T {
        app: buzon_api::app(state.clone(), None),
        state,
        dir,
    };
    let admin = t.setup().await;
    let other = t.invite_user(&admin, "lucia").await;

    let p = t.call("GET", "/api/v1/oauth/providers", Some(&admin), None).await;
    assert_eq!(p.body, json!({"providers": ["google"]}));
    let r = t
        .call("POST", "/api/v1/oauth/microsoft/start", Some(&admin), Some(json!({})))
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);

    let start = |cookie: String| {
        let t = &t;
        async move {
            let r = t
                .call(
                    "POST",
                    "/api/v1/oauth/google/start",
                    Some(&cookie),
                    Some(json!({"login_hint": "ana@gmail.com"})),
                )
                .await;
            assert_eq!(r.status, StatusCode::OK, "{}", r.body);
            r.body["url"].as_str().unwrap().to_string()
        }
    };
    let back = |r: Res| r.headers[header::LOCATION].to_str().unwrap().to_string();

    let url = start(admin.clone()).await;
    assert!(url.starts_with("https://accounts.google.com/"), "{url}");
    let (state_param, challenge) = (query_param(&url, "state"), query_param(&url, "code_challenge"));

    // Un `state` desconocido, o de otro usuario, no sirve.
    let r = t
        .call("GET", "/api/v1/oauth/callback?code=c&state=nada", Some(&admin), None)
        .await;
    assert_eq!(r.status, StatusCode::SEE_OTHER);
    assert!(back(r).starts_with("/settings/accounts?oauth_error="));
    let other_url = start(other.clone()).await;
    let r = t
        .call(
            "GET",
            &format!(
                "/api/v1/oauth/callback?code=c&state={}",
                query_param(&other_url, "state")
            ),
            Some(&admin),
            None,
        )
        .await;
    assert!(back(r).contains("oauth_error="));
    // Sin sesión, a iniciarla.
    let r = t
        .call(
            "GET",
            &format!("/api/v1/oauth/callback?code=c&state={state_param}"),
            None,
            None,
        )
        .await;
    assert_eq!(back(r), "/login");

    let r = t
        .call(
            "GET",
            &format!("/api/v1/oauth/callback?code=c0d1go&state={state_param}"),
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(back(r), "/settings/accounts?oauth=ok");
    let body = hits.recv().await.unwrap();
    assert!(
        body.contains("grant_type=authorization_code") && body.contains("code=c0d1go"),
        "{body}"
    );
    assert!(body.contains("redirect_uri=https%3A%2F%2Fcorreo.test%2Fapi%2Fv1%2Foauth%2Fcallback"));
    let verifier = query_param(&format!("?{body}"), "code_verifier");
    assert_eq!(pkce_challenge(&verifier), challenge);

    // El `state` es de un solo uso.
    let r = t
        .call(
            "GET",
            &format!("/api/v1/oauth/callback?code=c0d1go&state={state_param}"),
            Some(&admin),
            None,
        )
        .await;
    assert!(back(r).contains("oauth_error="));

    let accounts = t.call("GET", "/api/v1/accounts", Some(&admin), None).await.body;
    let acc = accounts
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["auth"] == "google")
        .expect("cuenta de Gmail");
    assert_eq!(
        (
            acc["email"].as_str(),
            acc["login"].as_str(),
            acc["imap_host"].as_str(),
            acc["smtp_port"].as_u64()
        ),
        (
            Some("ana@gmail.com"),
            Some("ana@gmail.com"),
            Some("imap.gmail.com"),
            Some(465)
        )
    );
    assert_eq!(accounts[0]["auth"], "password");

    // El token de acceso se renueva con el de renovación, y se guarda el nuevo.
    let me = t.call("GET", "/api/v1/me", Some(&admin), None).await.body;
    let user: Id = me["id"].as_str().unwrap().parse().unwrap();
    let udb = t.state.user_db(user).await.unwrap();
    let account_id: Id = acc["id"].as_str().unwrap().parse().unwrap();
    let account = udb.account(account_id).await.unwrap().unwrap();
    let secrets = t.state.secrets_for(user);
    assert_eq!(
        udb.account_password(account_id, &secrets).await.unwrap().as_deref(),
        Some("rt1")
    );
    let creds = t.state.creds(user, &account).await.unwrap();
    let auth = t.state.sync.auth(&udb, account_id, &creds).await.unwrap();
    assert!(matches!(auth, Auth::XOAuth2(ref a) if a == "at2"));
    let body = hits.recv().await.unwrap();
    assert!(
        body.contains("grant_type=refresh_token") && body.contains("refresh_token=rt1"),
        "{body}"
    );
    assert!(body.contains("client_secret=secreto"));
    assert_eq!(
        udb.account_password(account_id, &secrets).await.unwrap().as_deref(),
        Some("rt2")
    );
    // Mientras no caduque, no se vuelve a pedir.
    let auth = t.state.sync.auth(&udb, account_id, &creds).await.unwrap();
    assert!(matches!(auth, Auth::XOAuth2(ref a) if a == "at2"));
    assert!(hits.try_recv().is_err());

    // Volver a conectar la misma dirección no duplica la cuenta.
    let url = start(admin.clone()).await;
    let r = t
        .call(
            "GET",
            &format!("/api/v1/oauth/callback?code=otro&state={}", query_param(&url, "state")),
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(back(r), "/settings/accounts?oauth=ok");
    hits.recv().await.unwrap();
    let accounts = t.call("GET", "/api/v1/accounts", Some(&admin), None).await.body;
    assert_eq!(accounts.as_array().unwrap().len(), 2);
    assert_eq!(
        udb.account_password(account_id, &secrets).await.unwrap().as_deref(),
        Some("rt3")
    );

    // Si se retira el permiso, el error lo dice claro.
    let err = t
        .state
        .sync
        .auth(&udb, account_id, &creds)
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("vuelve a conectar"), "{err}");

    // Los tokens de la API no pueden conectar cuentas.
    let tok = t
        .call(
            "POST",
            "/api/v1/tokens",
            Some(&admin),
            Some(json!({"name": "script", "scopes": ["mail:read", "mail:write", "mail:send"]})),
        )
        .await;
    let tok = tok.body["token"].as_str().unwrap().to_string();
    let r = t
        .call("POST", "/api/v1/oauth/google/start", Some(&tok), Some(json!({})))
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN, "{}", r.body);
}

#[tokio::test]
async fn metrics_need_their_token() {
    let t = app().await;
    t.setup().await;
    assert_eq!(
        t.call("GET", "/metrics", None, None).await.status,
        StatusCode::NOT_FOUND
    );

    let dir = tempfile::tempdir().unwrap();
    let db = AppDb::open(&dir.path().join("app.db")).await.unwrap();
    let mut state = AppState::new(db, dir.path().to_path_buf(), MasterKey::generate(), true, None);
    state.metrics_token = Some("secreto-de-grafana".into());
    let state = Arc::new(state);
    let t = T {
        app: buzon_api::app(state.clone(), None),
        state,
        dir,
    };
    t.setup().await;
    let get = |auth: Option<&str>| {
        let mut b = Request::builder().uri("/metrics");
        if let Some(a) = auth {
            b = b.header(header::AUTHORIZATION, a);
        }
        t.app.clone().oneshot(b.body(Body::empty()).unwrap())
    };
    for bad in [None, Some("Bearer otro"), Some("secreto-de-grafana")] {
        assert_eq!(get(bad).await.unwrap().status(), StatusCode::UNAUTHORIZED, "{bad:?}");
    }
    let res = get(Some("Bearer secreto-de-grafana")).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert!(res.headers()[header::CONTENT_TYPE]
        .to_str()
        .unwrap()
        .starts_with("text/plain; version=0.0.4"));
    let text = String::from_utf8(res.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap();
    for line in [
        "# TYPE buzon_users gauge",
        "buzon_users 1",
        "buzon_accounts{state=\"error\"} 0",
        "buzon_scheduled_sends 0",
        "buzon_webhook_queue 0",
        "# TYPE buzon_mails_sent_total counter",
        "buzon_mails_sent_total 0",
        "buzon_webhook_deliveries_total{result=\"failed\"} 0",
    ] {
        assert!(text.lines().any(|l| l == line), "falta «{line}»:\n{text}");
    }
}

#[tokio::test]
async fn live_events_end_when_the_server_stops() {
    let t = app().await;
    let cookie = t.setup().await;
    let req = Request::builder()
        .uri("/api/v1/events")
        .header(header::COOKIE, &cookie)
        .body(Body::empty())
        .unwrap();
    let res = t.app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = tokio::spawn(res.into_body().collect());
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert!(!body.is_finished(), "el flujo sigue abierto mientras no se para");

    // Si no terminara, el apagado esperaría a esta conexión para siempre.
    t.state.stop();
    tokio::time::timeout(std::time::Duration::from_secs(2), body)
        .await
        .expect("el flujo termina al parar")
        .unwrap()
        .unwrap();
}

// ---------- Asistente (Jev) ----------

/// Jev falso: responde como la API de TypeSafe (`POST /v1/systemone`) y apunta cada
/// petición (cabecera de autorización y cuerpo). `delay` simula un Jev lento y `code`
/// uno que falla.
async fn fake_jev(
    delay: std::time::Duration,
    code: u16,
) -> (String, tokio::sync::mpsc::UnboundedReceiver<(String, Value)>) {
    use axum::routing::post;
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let handler = move |headers: axum::http::HeaderMap, body: String| {
        let tx = tx.clone();
        async move {
            tokio::time::sleep(delay).await;
            let req: Value = serde_json::from_str(&body).unwrap();
            let auth = headers[header::AUTHORIZATION].to_str().unwrap().to_string();
            let _ = tx.send((auth, req.clone()));
            let text = req["state"].to_string().to_lowercase();
            let mut answers = serde_json::Map::new();
            for (k, q) in req["questions"].as_object().unwrap() {
                let a = match (k.as_str(), q["type"].as_str().unwrap()) {
                    ("decision", _) => {
                        let c = if text.contains("promo") { "block" } else { "approve" };
                        json!({"type": "choice", "choice": c, "confidence": 0.9,
                            "probabilities": {c: 0.92, if c == "block" { "approve" } else { "block" }: 0.08}})
                    }
                    ("bucket", _) => json!({"type": "choice", "choice": "news", "confidence": 0.8,
                        "probabilities": {"news": 0.81, "principal": 0.1, "receipts": 0.09}}),
                    ("label", _) => {
                        let c = if text.contains("fotos") { "l0" } else { "none" };
                        json!({"type": "choice", "choice": c, "confidence": 0.9, "probabilities": {c: 0.9}})
                    }
                    (_, "noul") => {
                        let p = if q["instructions"].as_str().unwrap().contains("correo-publico") {
                            0.95
                        } else {
                            0.05
                        };
                        json!({"type": "noul", "noul": p})
                    }
                    _ => json!({}),
                };
                answers.insert(k.clone(), a);
            }
            let reply = json!({"model": "jev-1.14.0", "answers": answers,
                "usage": {"input_tokens": 50, "output_tokens": 1}});
            (StatusCode::from_u16(code).unwrap(), reply.to_string())
        }
    };
    let router = Router::new().route("/v1/systemone", post(handler));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    (format!("http://127.0.0.1:{port}/v1/systemone"), rx)
}

async fn app_jev(url: &str, timeout_ms: u64) -> T {
    let dir = tempfile::tempdir().unwrap();
    let db = AppDb::open(&dir.path().join("app.db")).await.unwrap();
    let mut state = AppState::new(
        db,
        dir.path().to_path_buf(),
        MasterKey::generate(),
        true,
        Some("https://correo.test".into()),
    );
    state.jev = Some(Arc::new(buzon_api::assistant::Jev::new(
        buzon_api::assistant::JevConfig {
            api_key: "ts_prueba".into(),
            url: url.into(),
            model: "jev-latest".into(),
            timeout: std::time::Duration::from_millis(timeout_ms),
        },
    )));
    let state = Arc::new(state);
    T {
        app: buzon_api::app(state.clone(), None),
        state,
        dir,
    }
}

#[tokio::test]
async fn assistant_is_off_without_jev() {
    let t = app().await;
    let cookie = t.setup().await;
    let me = t.call("GET", "/api/v1/me", Some(&cookie), None).await;
    assert_eq!(me.body["assistant_available"], false);
    assert_eq!(me.body["preferences"]["assistant"], "off");
    let r = t
        .call(
            "PUT",
            "/api/v1/me/preferences",
            Some(&cookie),
            Some(json!({"assistant": "suggest"})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK);
    // Aunque el usuario lo active, sin Jev en el servidor no hace nada.
    let r = t
        .call(
            "POST",
            "/api/v1/assistant/senders",
            Some(&cookie),
            Some(json!({"emails": ["ana@ejemplo.es"]})),
        )
        .await;
    assert_eq!(
        (r.status, r.body["error"].as_str()),
        (StatusCode::CONFLICT, Some("assistant_off"))
    );
    let r = t
        .call("GET", "/api/v1/assistant/rule-proposals", Some(&cookie), None)
        .await;
    assert_eq!(r.status, StatusCode::CONFLICT);
}

#[tokio::test]
async fn assistant_suggests_senders_rules_and_labels() {
    let (url, mut seen) = fake_jev(std::time::Duration::ZERO, 200).await;
    let t = app_jev(&url, 3000).await;
    let cookie = t.setup().await;
    let me = t.call("GET", "/api/v1/me", Some(&cookie), None).await;
    assert_eq!(me.body["assistant_available"], true);
    let user: Id = me.body["id"].as_str().unwrap().parse().unwrap();
    let (thread, msg) = seed_mail(&t, &cookie).await;
    let udb = t.state.user_db(user).await.unwrap();
    let from = udb.thread(thread).await.unwrap().unwrap().messages[0]
        .from
        .clone()
        .unwrap();
    assert!(udb.screen_sender(&from, "principal", true).await.unwrap());

    // Apagado por defecto: no se llama a Jev.
    let emails = json!({"emails": [from.email]});
    let r = t
        .call("POST", "/api/v1/assistant/senders", Some(&cookie), Some(emails.clone()))
        .await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    buzon_api::assistant::on_received(&t.state, user, msg).await;
    assert!(seen.try_recv().is_err());

    let r = t
        .call(
            "PUT",
            "/api/v1/me/preferences",
            Some(&cookie),
            Some(json!({"assistant": "suggest"})),
        )
        .await;
    assert_eq!(r.body["preferences"]["assistant"], "suggest");
    let r = t
        .call("POST", "/api/v1/assistant/senders", Some(&cookie), Some(emails.clone()))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    assert_eq!(r.body[0]["email"], "ana@ejemplo.es");
    assert_eq!(
        (r.body[0]["status"].as_str(), r.body[0]["bucket"].as_str()),
        (Some("approved"), Some("news"))
    );
    assert!((r.body[0]["status_p"].as_f64().unwrap() - 0.92).abs() < 1e-9);
    // Solo se envía lo mínimo: remitente y asunto; nunca el cuerpo.
    let (auth, req) = seen.recv().await.unwrap();
    assert_eq!(auth, "Bearer ts_prueba");
    assert_eq!(req["model"], "jev-latest");
    assert_eq!(req["state"]["sender_address"], "ana@ejemplo.es");
    assert_eq!(req["state"]["latest_subject"], "Fotos");
    assert!(!req.to_string().contains("Te paso las fotos"));
    // Ya guardada: no se vuelve a preguntar.
    let r = t
        .call("POST", "/api/v1/assistant/senders", Some(&cookie), Some(emails))
        .await;
    assert_eq!(r.body.as_array().unwrap().len(), 1);
    assert!(seen.try_recv().is_err());
    let many: Vec<String> = (0..26).map(|i| format!("x{i}@y.es")).collect();
    let r = t
        .call(
            "POST",
            "/api/v1/assistant/senders",
            Some(&cookie),
            Some(json!({"emails": many})),
        )
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);

    // Etiquetas: sugerida en modo «suggest», descartable.
    let label = t
        .call(
            "POST",
            "/api/v1/labels",
            Some(&cookie),
            Some(json!({"name": "Familia", "color": "#2F9A72"})),
        )
        .await;
    let label_id = label.body["id"].as_str().unwrap().to_string();
    buzon_api::assistant::on_received(&t.state, user, msg).await;
    let (_, req) = seen.recv().await.unwrap();
    assert_eq!(
        req["questions"]["label"]["criteria"]["l0"],
        "The user's label named \"Familia\"."
    );
    assert!(!req.to_string().contains("Te paso las fotos"));
    let tid = thread.to_base58();
    let detail = t
        .call("GET", &format!("/api/v1/threads/{tid}"), Some(&cookie), None)
        .await;
    assert_eq!(detail.body["suggested_label"]["label"], label_id.as_str());
    assert_eq!(detail.body["labels"], json!([]));
    let dismiss = format!("/api/v1/threads/{tid}/label-suggestion");
    assert_eq!(
        t.call("DELETE", &dismiss, Some(&cookie), None).await.status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        t.call("DELETE", &dismiss, Some(&cookie), None).await.status,
        StatusCode::NOT_FOUND
    );
    let detail = t
        .call("GET", &format!("/api/v1/threads/{tid}"), Some(&cookie), None)
        .await;
    assert_eq!(detail.body["suggested_label"], Value::Null);

    // Modo «auto»: con mucha seguridad, la etiqueta se pone sola.
    t.call(
        "PUT",
        "/api/v1/me/preferences",
        Some(&cookie),
        Some(json!({"assistant": "auto"})),
    )
    .await;
    buzon_api::assistant::on_received(&t.state, user, msg).await;
    let _ = seen.recv().await.unwrap();
    let detail = t
        .call("GET", &format!("/api/v1/threads/{tid}"), Some(&cookie), None)
        .await;
    assert_eq!(detail.body["labels"], json!([label_id]));

    // Los filtros del usuario mandan: si uno etiqueta el mensaje, no se pregunta a Jev.
    t.call(
        "POST",
        "/api/v1/threads/labels",
        Some(&cookie),
        Some(json!({"threads": [tid], "remove": [label_id]})),
    )
    .await;
    let r = t
        .call(
            "POST",
            "/api/v1/rules",
            Some(&cookie),
            Some(json!({"name": "Ana", "from_has": "ana@", "label_id": label_id})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    buzon_api::assistant::on_received(&t.state, user, msg).await;
    assert!(seen.try_recv().is_err());

    // Reglas propuestas a partir de lo decidido; sin dominios de correo público.
    for e in ["a@tienda.example", "b@tienda.example", "c@mail.tienda.example"] {
        udb.decide_sender(e, "blocked", "").await.unwrap();
    }
    for e in [
        "a@correo-publico.example",
        "b@correo-publico.example",
        "c@correo-publico.example",
    ] {
        udb.decide_sender(e, "approved", "").await.unwrap();
    }
    let r = t
        .call("GET", "/api/v1/assistant/rule-proposals", Some(&cookie), None)
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    let patterns: Vec<&str> = r
        .body
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["pattern"].as_str().unwrap())
        .collect();
    assert_eq!(patterns, ["tienda.example"]);
    assert_eq!(
        (r.body[0]["status"].as_str(), r.body[0]["count"].as_u64()),
        (Some("blocked"), Some(3))
    );
    let r = t
        .call(
            "POST",
            "/api/v1/assistant/rule-proposals/dismiss",
            Some(&cookie),
            Some(json!({"kind": "domain", "pattern": "tienda.example"})),
        )
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    let r = t
        .call("GET", "/api/v1/assistant/rule-proposals", Some(&cookie), None)
        .await;
    assert_eq!(r.body, json!([]));
    // La respuesta sobre dominios públicos queda guardada: no se vuelve a preguntar.
    while seen.try_recv().is_ok() {}
    t.call("GET", "/api/v1/assistant/rule-proposals", Some(&cookie), None)
        .await;
    assert!(seen.try_recv().is_err());
}

#[tokio::test]
async fn assistant_failures_never_break_anything() {
    for (delay, code, timeout) in [(2000, 200, 200), (0, 500, 3000), (0, 401, 3000)] {
        let (url, _seen) = fake_jev(std::time::Duration::from_millis(delay), code).await;
        let t = app_jev(&url, timeout).await;
        let cookie = t.setup().await;
        let me = t.call("GET", "/api/v1/me", Some(&cookie), None).await;
        let user: Id = me.body["id"].as_str().unwrap().parse().unwrap();
        let (thread, msg) = seed_mail(&t, &cookie).await;
        let udb = t.state.user_db(user).await.unwrap();
        let from = udb.thread(thread).await.unwrap().unwrap().messages[0]
            .from
            .clone()
            .unwrap();
        udb.screen_sender(&from, "principal", true).await.unwrap();
        t.call(
            "PUT",
            "/api/v1/me/preferences",
            Some(&cookie),
            Some(json!({"assistant": "auto"})),
        )
        .await;
        t.call(
            "POST",
            "/api/v1/labels",
            Some(&cookie),
            Some(json!({"name": "Familia", "color": "#2F9A72"})),
        )
        .await;
        let started = std::time::Instant::now();
        let r = t
            .call(
                "POST",
                "/api/v1/assistant/senders",
                Some(&cookie),
                Some(json!({"emails": [from.email]})),
            )
            .await;
        assert_eq!(
            (r.status, r.body.clone()),
            (StatusCode::OK, json!([])),
            "{delay} {code}"
        );
        assert!(started.elapsed() < std::time::Duration::from_millis(1500));
        buzon_api::assistant::on_received(&t.state, user, msg).await;
        let detail = t
            .call(
                "GET",
                &format!("/api/v1/threads/{}", thread.to_base58()),
                Some(&cookie),
                None,
            )
            .await;
        assert_eq!(detail.status, StatusCode::OK);
        assert_eq!(
            (detail.body["labels"].clone(), detail.body["suggested_label"].clone()),
            (json!([]), Value::Null)
        );
        // El remitente sigue esperando: el usuario decide.
        let s = udb.sender(&from.email).await.unwrap().unwrap();
        assert_eq!(s.status, "pending");
        let r = t
            .call("GET", "/api/v1/assistant/rule-proposals", Some(&cookie), None)
            .await;
        assert_eq!(r.status, StatusCode::OK);
    }
}
