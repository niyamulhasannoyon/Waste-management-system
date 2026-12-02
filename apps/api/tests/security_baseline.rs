use axum::{
    http::{header, HeaderValue},
    response::IntoResponse,
    routing::get,
    Router,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use clean_savar_api::{
    build_router, config::AppConfig, db::AppState, firebase_auth::FirebaseVerifier,
    storage::StorageConfig,
};
use serde_json::{json, Value};
use sqlx::{postgres::PgPoolOptions, PgPool};
use std::{
    collections::HashMap,
    io::Write,
    net::SocketAddr,
    path::PathBuf,
    process::{Command, Stdio},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    task::JoinHandle,
};
use uuid::Uuid;

struct TestRsaKey {
    kid: String,
    pem_path: PathBuf,
    n_b64: String,
    e_b64: String,
}

impl Drop for TestRsaKey {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.pem_path);
    }
}

fn generate_test_rsa_key(kid: &str) -> TestRsaKey {
    let pem_path = std::env::temp_dir().join(format!(
        "cs-sec-rsa-{kid}-{}-{}.pem",
        std::process::id(),
        Uuid::new_v4()
    ));
    let status = Command::new("openssl")
        .args(["genrsa", "-out", pem_path.to_str().unwrap(), "2048"])
        .stderr(Stdio::null())
        .status()
        .expect("openssl genrsa");
    assert!(status.success());

    let mod_out = Command::new("openssl")
        .args([
            "rsa",
            "-in",
            pem_path.to_str().unwrap(),
            "-modulus",
            "-noout",
        ])
        .output()
        .expect("openssl modulus");
    assert!(mod_out.status.success());
    let mod_str = String::from_utf8(mod_out.stdout).unwrap();
    let hex_mod = mod_str.trim().strip_prefix("Modulus=").unwrap();
    let mod_bytes: Vec<u8> = (0..hex_mod.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex_mod[i..i + 2], 16).unwrap())
        .collect();

    TestRsaKey {
        kid: kid.to_string(),
        pem_path,
        n_b64: URL_SAFE_NO_PAD.encode(&mod_bytes),
        e_b64: URL_SAFE_NO_PAD.encode([0x01u8, 0x00, 0x01]),
    }
}

fn sign_rs256_jwt(key: &TestRsaKey, claims: Value) -> String {
    let header_json = json!({
        "alg": "RS256",
        "typ": "JWT",
        "kid": key.kid,
    });
    let header_b64 = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&header_json).unwrap());
    let payload_b64 = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&claims).unwrap());
    let signing_input = format!("{header_b64}.{payload_b64}");

    let mut child = Command::new("openssl")
        .args(["dgst", "-sha256", "-sign", key.pem_path.to_str().unwrap()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("openssl dgst");
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(signing_input.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    format!("{signing_input}.{}", URL_SAFE_NO_PAD.encode(&out.stdout))
}

async fn spawn_mock_jwks(key: &TestRsaKey) -> (String, JoinHandle<()>) {
    let body = json!({
        "keys": [{
            "kty": "RSA",
            "alg": "RS256",
            "use": "sig",
            "kid": key.kid,
            "n": key.n_b64,
            "e": key.e_b64,
        }]
    })
    .to_string();

    let app = Router::new().route(
        "/jwks",
        get(move || {
            let body = body.clone();
            async move {
                (
                    [
                        (
                            header::CONTENT_TYPE,
                            HeaderValue::from_static("application/json"),
                        ),
                        (
                            header::CACHE_CONTROL,
                            HeaderValue::from_static("public, max-age=300"),
                        ),
                    ],
                    body,
                )
                    .into_response()
            }
        }),
    );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let task = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("http://{addr}/jwks"), task)
}

struct TestServer {
    addr: SocketAddr,
    pool: PgPool,
    upload_dir: PathBuf,
    server_task: JoinHandle<()>,
    jwks_task: JoinHandle<()>,
    rsa_key: TestRsaKey,
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.server_task.abort();
        self.jwks_task.abort();
        let _ = std::fs::remove_dir_all(&self.upload_dir);
    }
}

struct HttpResponse {
    status: u16,
    headers: HashMap<String, String>,
    body: String,
}

impl HttpResponse {
    fn json(&self) -> Value {
        serde_json::from_str(&self.body)
            .unwrap_or_else(|e| panic!("invalid JSON body ({e}): {}", self.body))
    }
}

async fn setup_test_db() -> PgPool {
    let database_url = std::env::var("DATABASE_URL")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .expect("DATABASE_URL must be set to local PostGIS test database");

    let pool = PgPoolOptions::new()
        .max_connections(5)
        .connect(&database_url)
        .await
        .expect("connect to local PostGIS test database");

    clean_savar_api::db::run_migrations(&pool)
        .await
        .expect("apply migrations");

    pool
}

fn prod_like_config(upload_dir: &std::path::Path) -> AppConfig {
    let upload_dir_str = upload_dir.to_string_lossy().into_owned();
    AppConfig {
        app_env: "production".to_string(),
        database_url: String::new(),
        db_max_connections: 5,
        db_acquire_timeout_secs: 5,
        db_statement_timeout_ms: 10_000,
        retention_purge_interval_hours: 0,
        bind_addr: "127.0.0.1:0".to_string(),
        upload_dir: upload_dir_str.clone(),
        public_upload_base_url: "https://cdn.cleansavar.example/uploads".to_string(),
        storage: StorageConfig::Local {
            upload_dir: upload_dir_str,
            public_upload_base_url: "https://cdn.cleansavar.example/uploads".to_string(),
        },
        max_upload_bytes: 5 * 1024 * 1024,
        cors_allowed_origins: vec!["https://clean-savar.example".to_string()],
        trusted_proxy_ips: vec![],
        auth_secret: "hardened-security-test-auth-secret-min-32-chars-2026".to_string(),
        otp_dev_mode: false,
        otp_ttl_seconds: 300,
        session_ttl_seconds: 3600,
        duplicate_radius_meters: 50.0,
        nearby_default_radius_meters: 5000.0,
        admin_bootstrap_phones: vec![],
        firebase_project_id: "clean-savar-prod".to_string(),
    }
}

async fn spawn_server(pool: PgPool, with_connect_info: bool) -> TestServer {
    let upload_dir =
        std::env::temp_dir().join(format!("clean-savar-sec-uploads-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&upload_dir).expect("create temp upload dir");

    let rsa_key = generate_test_rsa_key("sec-key-1");
    let (jwks_url, jwks_task) = spawn_mock_jwks(&rsa_key).await;

    let cfg = prod_like_config(&upload_dir);
    let state = AppState::from_parts_with_jwks_url(pool.clone(), &cfg, &jwks_url);
    let app = build_router(state, &cfg);

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind ephemeral port");
    let addr = listener.local_addr().expect("local addr");

    let server_task = tokio::spawn(async move {
        if with_connect_info {
            let make_svc = app.into_make_service_with_connect_info::<SocketAddr>();
            let _ = axum::serve(listener, make_svc).await;
        } else {
            let _ = axum::serve(listener, app).await;
        }
    });

    TestServer {
        addr,
        pool,
        upload_dir,
        server_task,
        jwks_task,
        rsa_key,
    }
}

fn phone_claims(project_id: &str, phone_e164: &str, sub: &str) -> Value {
    let now = chrono::Utc::now().timestamp();
    json!({
        "sub": sub,
        "aud": project_id,
        "iss": format!("https://securetoken.google.com/{project_id}"),
        "exp": now + 3600,
        "iat": now - 5,
        "auth_time": now - 5,
        "phone_number": phone_e164,
        "firebase": {
            "identities": { "phone": [phone_e164] },
            "sign_in_provider": "phone"
        }
    })
}

fn decode_chunked_body(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut pos = 0;
    while pos < raw.len() {
        let Some(crlf_rel) = raw[pos..].windows(2).position(|w| w == b"\r\n") else {
            break;
        };
        let size_line = std::str::from_utf8(&raw[pos..pos + crlf_rel]).unwrap_or("");
        let hex_part = size_line.split(';').next().unwrap_or("").trim();
        let Ok(chunk_len) = usize::from_str_radix(hex_part, 16) else {
            break;
        };
        pos += crlf_rel + 2;
        if chunk_len == 0 || pos + chunk_len > raw.len() {
            break;
        }
        out.extend_from_slice(&raw[pos..pos + chunk_len]);
        pos += chunk_len + 2;
    }
    out
}

async fn send_http(
    addr: SocketAddr,
    method: &str,
    path: &str,
    bearer: Option<&str>,
    extra_headers: &[(&str, &str)],
    body: Option<Value>,
) -> HttpResponse {
    let mut stream = TcpStream::connect(addr)
        .await
        .expect("connect to test server");

    let mut req = format!("{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n");
    if let Some(tok) = bearer {
        req.push_str(&format!("Authorization: Bearer {tok}\r\n"));
    }
    for (k, v) in extra_headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    if let Some(payload) = body {
        let encoded = payload.to_string();
        req.push_str("Content-Type: application/json\r\n");
        req.push_str(&format!(
            "Content-Length: {}\r\n\r\n{}",
            encoded.len(),
            encoded
        ));
    } else {
        req.push_str("\r\n");
    }

    stream.write_all(req.as_bytes()).await.expect("write req");
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.expect("read resp");

    let header_end = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("HTTP header separator");

    let head_str = String::from_utf8_lossy(&raw[..header_end]);
    let mut lines = head_str.split("\r\n");
    let status_line = lines.next().expect("status line");
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .expect("status code");

    let mut headers = HashMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }

    let raw_body = &raw[header_end + 4..];
    let is_chunked = headers
        .get("transfer-encoding")
        .is_some_and(|v| v.to_ascii_lowercase().contains("chunked"));
    let decoded_body = if is_chunked {
        decode_chunked_body(raw_body)
    } else {
        raw_body.to_vec()
    };

    HttpResponse {
        status,
        headers,
        body: String::from_utf8_lossy(&decoded_body).into_owned(),
    }
}

fn unsigned_jwt(payload: Value) -> String {
    let header_b64 = URL_SAFE_NO_PAD.encode(r#"{"alg":"none","typ":"JWT"}"#);
    let payload_b64 = URL_SAFE_NO_PAD.encode(payload.to_string().as_bytes());
    format!("{header_b64}.{payload_b64}.unverified_sig")
}

async fn cleanup_user_by_id(pool: &PgPool, user_id: Uuid) {
    let _ = sqlx::query("DELETE FROM audit_logs WHERE actor_user_id = $1 OR entity_id = $1")
        .bind(user_id)
        .execute(pool)
        .await;
    let _ = sqlx::query("DELETE FROM auth_sessions WHERE user_id = $1")
        .bind(user_id)
        .execute(pool)
        .await;
    let _ = sqlx::query("DELETE FROM users WHERE id = $1")
        .bind(user_id)
        .execute(pool)
        .await;
}

/// F-01 (P0) Fixed: `dev_token:` and `app_verified:` bypass tokens are strictly rejected with 401.
#[tokio::test]
async fn f01_dev_token_and_app_verified_bypass_rejected() {
    let pool = setup_test_db().await;
    let server = spawn_server(pool, true).await;

    for tok in [
        "dev_token:+8801711240100:bypass-admin-uid",
        "app_verified:+8801711240100:bypass-admin-uid",
    ] {
        let res = send_http(
            server.addr,
            "POST",
            "/api/v1/auth/phone-login",
            None,
            &[],
            Some(json!({ "idToken": tok, "full_name": "Bypass Test" })),
        )
        .await;
        assert_eq!(res.status, 401, "F-01 fixed: {tok} must be rejected");
    }
}

/// F-02 (P0) Fixed: Unsigned JWT (`alg=none`) and non-Firebase tokens are rejected.
#[tokio::test]
async fn f02_unsigned_jwt_and_unverified_tokens_rejected() {
    let verifier = FirebaseVerifier::new("clean-savar-prod");
    let exp = chrono::Utc::now().timestamp() + 3600;
    let forged = unsigned_jwt(json!({
        "sub": "forged-sub-123",
        "email": "niyamulhasanbd@gmail.com",
        "aud": "clean-savar-prod",
        "iss": "https://securetoken.google.com/clean-savar-prod",
        "exp": exp,
        "iat": exp - 3600,
        "auth_time": exp - 3600
    }));

    assert!(
        verifier.verify_id_token(&forged, false).await.is_err(),
        "F-02 fixed: unsigned JWT must fail verification"
    );
}

/// F-03 (P0) Fixed: A Google-provider token without a verified phone claim + client-supplied admin
/// phone must be rejected with 401/403 (cannot hijack seeded admin account).
#[tokio::test]
async fn f03_google_token_with_client_admin_phone_rejected() {
    let pool = setup_test_db().await;
    let server = spawn_server(pool, true).await;

    let now = chrono::Utc::now().timestamp();
    let google_jwt = sign_rs256_jwt(
        &server.rsa_key,
        json!({
            "sub": "google-sub-no-phone",
            "aud": "clean-savar-prod",
            "iss": "https://securetoken.google.com/clean-savar-prod",
            "exp": now + 3600,
            "iat": now - 5,
            "auth_time": now - 5,
            "email": "random.citizen@example.com",
            "email_verified": true,
            "firebase": {
                "identities": { "email": ["random.citizen@example.com"] },
                "sign_in_provider": "google.com"
            }
        }),
    );

    // /phone-login strictly requires phone provider -> 401
    let res_phone = send_http(
        server.addr,
        "POST",
        "/api/v1/auth/phone-login",
        None,
        &[],
        Some(json!({
            "idToken": google_jwt,
            "phone": "01711-240100"
        })),
    )
    .await;
    assert_eq!(res_phone.status, 401);

    // /firebase-login rejects Google token attempting to claim a phone number -> 403
    let res_fb = send_http(
        server.addr,
        "POST",
        "/api/v1/auth/firebase-login",
        None,
        &[],
        Some(json!({
            "idToken": google_jwt,
            "phone": "01711-240100"
        })),
    )
    .await;
    assert_eq!(res_fb.status, 403);
}

/// F-04 (P0) Fixed: Self-registration cannot grant `collector`/`admin` roles, does not auto-link
/// unassigned vehicles, and admin provisioning via `POST /api/v1/admin/users` revokes prior sessions.
#[tokio::test]
async fn f04_login_never_escalates_role_and_admin_provisioning_revokes_sessions() {
    let pool = setup_test_db().await;
    let server = spawn_server(pool, true).await;

    let uniq = Uuid::new_v4().as_u128() % 1_000_000;
    let new_phone = format!("01799{uniq:06}");
    let new_e164 = format!("+88{new_phone}");

    // 1. Verified citizen signs in passing `role: "collector"` -> strictly gets `citizen` and no vehicle
    let cit_jwt = sign_rs256_jwt(
        &server.rsa_key,
        phone_claims("clean-savar-prod", &new_e164, "uid-f04-1"),
    );
    let res = send_http(
        server.addr,
        "POST",
        "/api/v1/auth/phone-login",
        None,
        &[],
        Some(json!({
            "idToken": cit_jwt,
            "full_name": "Self Citizen",
            "role": "collector"
        })),
    )
    .await;
    assert_eq!(res.status, 200);
    let body = res.json();
    assert_eq!(body["profile"]["user"]["role"], "citizen");
    assert!(body["profile"]["vehicle_id"].is_null());
    let uid = Uuid::parse_str(body["profile"]["user"]["id"].as_str().unwrap()).unwrap();
    let cit_tok = body["access_token"].as_str().unwrap().to_string();

    // 2. Citizen cannot call POST /api/v1/admin/users -> 403
    let forbidden_prov = send_http(
        server.addr,
        "POST",
        "/api/v1/admin/users",
        Some(&cit_tok),
        &[],
        Some(json!({
            "phone": new_phone,
            "full_name": "Escalated",
            "role": "admin"
        })),
    )
    .await;
    assert_eq!(forbidden_prov.status, 403);

    // 3. Provisioned test admin promotes user to `collector` via audited POST /api/v1/admin/users
    let adm_uniq = Uuid::new_v4().as_u128() % 1_000_000;
    let adm_phone = format!("01789-{adm_uniq:06}");
    let adm_digits: String = adm_phone.chars().filter(|c| c.is_ascii_digit()).collect();
    let adm_e164 = format!("+88{adm_digits}");
    let adm_uid: Uuid = sqlx::query_scalar(
        "INSERT INTO users (phone, full_name, role, ward_id, is_verified) VALUES ($1, 'Test Admin', 'admin', 5, TRUE) RETURNING id",
    )
    .bind(&adm_phone)
    .fetch_one(&server.pool)
    .await
    .expect("seed ephemeral test admin");

    let adm_jwt = sign_rs256_jwt(
        &server.rsa_key,
        phone_claims("clean-savar-prod", &adm_e164, "uid-seeded-admin"),
    );
    let adm_login = send_http(
        server.addr,
        "POST",
        "/api/v1/auth/phone-login",
        None,
        &[],
        Some(json!({ "idToken": adm_jwt })),
    )
    .await;
    assert_eq!(adm_login.status, 200);
    let adm_tok = adm_login.json()["access_token"]
        .as_str()
        .unwrap()
        .to_string();

    let prov = send_http(
        server.addr,
        "POST",
        "/api/v1/admin/users",
        Some(&adm_tok),
        &[],
        Some(json!({
            "phone": new_phone,
            "full_name": "Provisioned Collector",
            "role": "collector"
        })),
    )
    .await;
    assert_eq!(prov.status, 200);
    assert_eq!(prov.json()["role"], "collector");

    // 4. Prior citizen session token must be revoked immediately after role change!
    let me_after = send_http(
        server.addr,
        "GET",
        "/api/v1/auth/me",
        Some(&cit_tok),
        &[],
        None,
    )
    .await;
    assert_eq!(me_after.status, 401);

    let _ = send_http(
        server.addr,
        "POST",
        "/api/v1/auth/logout",
        Some(&adm_tok),
        &[],
        None,
    )
    .await;
    cleanup_user_by_id(&server.pool, uid).await;
    cleanup_user_by_id(&server.pool, adm_uid).await;
}

/// F-06 (P0) Fixed: Permissive `USING(true)` / `WITH CHECK(true)` RLS policies are dropped and
/// RLS is enabled across all public tables.
#[tokio::test]
async fn f06_rls_locked_down_with_zero_permissive_policies() {
    let pool = setup_test_db().await;

    let permissive_count: i64 = sqlx::query_scalar(
        r#"
        SELECT COUNT(*)
        FROM pg_policies
        WHERE schemaname = 'public'
        "#,
    )
    .fetch_one(&pool)
    .await
    .expect("query pg_policies");
    assert_eq!(
        permissive_count, 0,
        "F-06 fixed: zero permissive public RLS policies allowed"
    );

    let rls_disabled_tables: i64 = sqlx::query_scalar(
        r#"
        SELECT COUNT(*)
        FROM pg_class c
        JOIN pg_namespace n ON n.oid = c.relnamespace
        WHERE n.nspname = 'public'
          AND c.relkind = 'r'
          AND c.relname IN ('users', 'auth_sessions', 'pickup_requests', 'dump_reports', 'audit_logs', 'rate_limit_buckets')
          AND NOT c.relrowsecurity
        "#,
    )
    .fetch_one(&pool)
    .await
    .expect("check relrowsecurity");
    assert_eq!(rls_disabled_tables, 0);
}

/// F-08 (P0/P1) Fixed: Without `ConnectInfo<SocketAddr>`, sensitive endpoints fail closed (403)
/// instead of sharing a global `"unknown"` rate-limit bucket; with `ConnectInfo`, Postgres-backed
/// rate limiting isolates distinct clients properly.
#[tokio::test]
async fn f08_missing_connect_info_fails_closed_instead_of_global_unknown_bucket() {
    let pool = setup_test_db().await;
    let server = spawn_server(pool, false).await;

    let res = send_http(
        server.addr,
        "POST",
        "/api/v1/auth/phone-login",
        None,
        &[("X-Forwarded-For", "203.0.113.77")],
        Some(json!({ "idToken": "anything" })),
    )
    .await;
    assert_eq!(
        res.status, 403,
        "F-08 fixed: missing ConnectInfo must fail closed rather than using 'unknown' bucket"
    );
}

/// F-09 (P1) Fixed: Arbitrary `*.vercel.app` and `*.shuttle.app` origins are NOT allowed by CORS.
#[tokio::test]
async fn f09_cors_rejects_unlisted_vercel_and_shuttle_origins() {
    let pool = setup_test_db().await;
    let server = spawn_server(pool, true).await;

    for evil_origin in [
        "https://evil-phishing-clone.vercel.app",
        "https://evil-clone.shuttle.app",
        "https://clean-savar.vercel.app",
    ] {
        let res = send_http(
            server.addr,
            "GET",
            "/api/v1/health",
            None,
            &[("Origin", evil_origin)],
            None,
        )
        .await;
        assert_eq!(res.status, 200);
        assert!(
            !res.headers.contains_key("access-control-allow-origin"),
            "F-09 fixed: unlisted origin {evil_origin} must not get ACAO header"
        );
    }

    let allowed = send_http(
        server.addr,
        "GET",
        "/api/v1/health",
        None,
        &[("Origin", "https://clean-savar.example")],
        None,
    )
    .await;
    assert_eq!(
        allowed
            .headers
            .get("access-control-allow-origin")
            .map(String::as_str),
        Some("https://clean-savar.example")
    );
}

/// F-13 (P1) Fixed: Production migrations strip demo user/vehicle/partner fixtures while
/// keeping all 15 canonical Savar Pourashava ward/union geographies intact.
#[tokio::test]
async fn f13_demo_accounts_stripped_while_wards_preserved() {
    let pool = setup_test_db().await;

    let wards_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM wards WHERE is_active = TRUE")
        .fetch_one(&pool)
        .await
        .expect("count canonical wards");
    assert!(
        wards_count >= 15,
        "All 15 official Savar wards/unions must remain active: {wards_count}"
    );

    let demo_users: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM users WHERE is_demo = TRUE OR id::text LIKE 'aaaa1111-%'",
    )
    .fetch_one(&pool)
    .await
    .expect("count demo users");
    assert_eq!(
        demo_users, 0,
        "F-13: zero demo users allowed after migration 0007"
    );

    let demo_vehicles: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM collector_vehicles WHERE is_demo = TRUE OR id::text LIKE '11111111-%'",
    )
    .fetch_one(&pool)
    .await
    .expect("count demo vehicles");
    assert_eq!(
        demo_vehicles, 0,
        "F-13: zero demo vehicles allowed after migration 0007"
    );
}

/// Phase 1 Endpoint & Authorization Matrix verification against hardened router + PostGIS.
#[tokio::test]
async fn endpoint_authorization_and_idor_matrix_hardened() {
    let pool = setup_test_db().await;
    let server = spawn_server(pool, true).await;

    let uniq = Uuid::new_v4().as_u128() % 1_000_000;
    let cit_phone = format!("01781-{uniq:06}");
    let col_phone = format!("01782-{uniq:06}");
    let par_phone = format!("01783-{uniq:06}");
    let adm_phone = format!("01784-{uniq:06}");

    let seed_user = |phone: &str, role: &str, name: &str| {
        let pool = server.pool.clone();
        let phone = phone.to_string();
        let role = role.to_string();
        let name = name.to_string();
        async move {
            let uid: Uuid = sqlx::query_scalar(
                r#"
                INSERT INTO users (phone, full_name, role, ward_id, is_verified)
                VALUES ($1, $2, $3, 5, TRUE)
                RETURNING id
                "#,
            )
            .bind(phone)
            .bind(name)
            .bind(role)
            .fetch_one(&pool)
            .await
            .expect("seed ephemeral matrix test user");
            uid
        }
    };

    let cit_uid = seed_user(&cit_phone, "citizen", "Matrix Citizen").await;
    let col_uid = seed_user(&col_phone, "collector", "Matrix Collector").await;
    let par_uid = seed_user(&par_phone, "partner", "Matrix Partner").await;
    let adm_uid = seed_user(&adm_phone, "admin", "Matrix Admin").await;

    let col_veh_code = format!("TST-VAN-{}", uniq % 100_000);
    let col_veh_id: Uuid = sqlx::query_scalar(
        r#"
        INSERT INTO collector_vehicles (user_id, code, vehicle_type, driver_name_bn, driver_phone, ward_id, current_location, status)
        VALUES ($1, $2, 'rickshaw_van', 'Matrix Collector', $3, 5, ST_SetSRID(ST_MakePoint(90.2535, 23.8412), 4326), 'available')
        RETURNING id
        "#,
    )
    .bind(col_uid)
    .bind(&col_veh_code)
    .bind(&col_phone)
    .fetch_one(&server.pool)
    .await
    .expect("seed collector vehicle for matrix test");

    let par_org_id: Uuid = sqlx::query_scalar(
        r#"
        INSERT INTO partners (user_id, organization_name, contact_phone, ward_id, is_verified)
        VALUES ($1, 'Matrix Recycling Partner', $2, 5, TRUE)
        RETURNING id
        "#,
    )
    .bind(par_uid)
    .bind(&par_phone)
    .fetch_one(&server.pool)
    .await
    .expect("seed verified partner org for matrix test");

    let login_role = |phone_formatted: &str, uid_tag: &'static str| {
        let addr = server.addr;
        let digits: String = phone_formatted
            .chars()
            .filter(|c| c.is_ascii_digit())
            .collect();
        let phone_e164 = format!("+88{digits}");
        let tok = sign_rs256_jwt(
            &server.rsa_key,
            phone_claims("clean-savar-prod", &phone_e164, uid_tag),
        );
        async move {
            let res = send_http(
                addr,
                "POST",
                "/api/v1/auth/phone-login",
                None,
                &[],
                Some(json!({ "idToken": tok })),
            )
            .await;
            assert_eq!(
                res.status, 200,
                "login failed for {phone_e164}: {}",
                res.body
            );
            let b = res.json();
            (
                b["access_token"].as_str().unwrap().to_string(),
                Uuid::parse_str(b["profile"]["user"]["id"].as_str().unwrap()).unwrap(),
            )
        }
    };

    let (cit_tok, _cit_id) = login_role(&cit_phone, "m-cit").await;
    let (col_tok, _col_id) = login_role(&col_phone, "m-col").await;
    let (par_tok, _par_id) = login_role(&par_phone, "m-par").await;
    let (adm_tok, _adm_id) = login_role(&adm_phone, "m-adm").await;

    let fake_uuid = Uuid::new_v4();
    let routes: Vec<(&str, String, Option<Value>, [u16; 5])> = vec![
        (
            "GET",
            "/api/v1/health".into(),
            None,
            [200, 200, 200, 200, 200],
        ),
        (
            "GET",
            "/api/v1/openapi.json".into(),
            None,
            [200, 200, 200, 200, 200],
        ),
        (
            "GET",
            "/api/v1/auth/me".into(),
            None,
            [401, 200, 200, 200, 200],
        ),
        (
            "GET",
            "/api/v1/admin/users".into(),
            None,
            [401, 403, 403, 403, 200],
        ),
        (
            "POST",
            "/api/v1/admin/users".into(),
            Some(json!({})),
            [401, 403, 403, 403, 422],
        ),
        (
            "GET",
            "/api/v1/analytics/public".into(),
            None,
            [200, 200, 200, 200, 200],
        ),
        (
            "GET",
            "/api/v1/analytics/summary".into(),
            None,
            [401, 403, 403, 403, 200],
        ),
        (
            "POST",
            "/api/v1/admin/retention/purge".into(),
            None,
            [401, 403, 403, 403, 200],
        ),
        (
            "GET",
            "/api/v1/wards".into(),
            None,
            [200, 200, 200, 200, 200],
        ),
        (
            "GET",
            "/api/v1/pickups".into(),
            None,
            [401, 200, 200, 403, 200],
        ),
        (
            "GET",
            "/api/v1/reports".into(),
            None,
            [401, 200, 200, 403, 200],
        ),
        (
            "GET",
            "/api/v1/dispatch/vehicles".into(),
            None,
            [401, 403, 200, 403, 200],
        ),
        (
            "POST",
            "/api/v1/dispatch/vehicles".into(),
            Some(json!({})),
            [401, 403, 403, 403, 422],
        ),
        (
            "POST",
            "/api/v1/dispatch/assign".into(),
            Some(json!({})),
            [401, 403, 403, 403, 422],
        ),
        (
            "POST",
            "/api/v1/admin/message".into(),
            Some(json!({})),
            [401, 403, 403, 403, 422],
        ),
        (
            "GET",
            "/api/v1/workers/nearby?lat=23.8483&lng=90.2602".into(),
            None,
            [401, 403, 403, 403, 200],
        ),
        (
            "GET",
            "/api/v1/partner/lots".into(),
            None,
            [401, 403, 403, 200, 200],
        ),
        (
            "POST",
            "/api/v1/partner/lots".into(),
            Some(json!({})),
            [401, 403, 403, 403, 422],
        ),
        (
            "POST",
            format!("/api/v1/partner/lots/{fake_uuid}/claim"),
            Some(json!({})),
            [401, 403, 403, 404, 403],
        ),
        (
            "GET",
            "/api/v1/notifications".into(),
            None,
            [401, 200, 200, 200, 200],
        ),
        (
            "POST",
            "/api/v1/uploads/photo".into(),
            None,
            [401, 400, 400, 400, 400],
        ),
    ];

    let roles: [(&str, Option<&str>); 5] = [
        ("anon", None),
        ("citizen", Some(&cit_tok)),
        ("collector", Some(&col_tok)),
        ("partner", Some(&par_tok)),
        ("admin", Some(&adm_tok)),
    ];

    for (method, path, body, expected) in &routes {
        for (idx, (rname, tok)) in roles.iter().enumerate() {
            let resp = send_http(server.addr, method, path, *tok, &[], body.clone()).await;
            assert_eq!(
                resp.status, expected[idx],
                "matrix mismatch for {method} {path} as {rname}: body={}",
                resp.body
            );
        }
    }

    for tok in [&cit_tok, &col_tok, &par_tok, &adm_tok] {
        let _ = send_http(
            server.addr,
            "POST",
            "/api/v1/auth/logout",
            Some(tok),
            &[],
            None,
        )
        .await;
    }

    let _ = sqlx::query("DELETE FROM partners WHERE id = $1")
        .bind(par_org_id)
        .execute(&server.pool)
        .await;
    let _ = sqlx::query("DELETE FROM collector_vehicles WHERE id = $1")
        .bind(col_veh_id)
        .execute(&server.pool)
        .await;
    for uid in [cit_uid, col_uid, par_uid, adm_uid] {
        cleanup_user_by_id(&server.pool, uid).await;
    }
}
