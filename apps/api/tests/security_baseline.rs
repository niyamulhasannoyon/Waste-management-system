use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use clean_savar_api::{
    build_router, config::AppConfig, db::AppState, firebase_auth::FirebaseVerifier,
};
use serde_json::{json, Value};
use sqlx::{postgres::PgPoolOptions, PgPool};
use std::{collections::HashMap, net::SocketAddr, path::PathBuf};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    task::JoinHandle,
};
use uuid::Uuid;

struct TestServer {
    addr: SocketAddr,
    pool: PgPool,
    upload_dir: PathBuf,
    server_task: JoinHandle<()>,
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.server_task.abort();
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

    let has_wards: Option<String> = sqlx::query_scalar("SELECT to_regclass('public.wards')::text")
        .fetch_one(&pool)
        .await
        .expect("check wards table");

    if has_wards.is_none() {
        sqlx::migrate!("./migrations")
            .run(&pool)
            .await
            .expect("apply migrations");
    }

    pool
}

fn prod_like_config(upload_dir: &std::path::Path) -> AppConfig {
    AppConfig {
        app_env: "production".to_string(),
        database_url: String::new(),
        bind_addr: "127.0.0.1:0".to_string(),
        upload_dir: upload_dir.to_string_lossy().into_owned(),
        public_upload_base_url: "http://127.0.0.1/uploads".to_string(),
        max_upload_bytes: 5 * 1024 * 1024,
        cors_allowed_origins: vec!["https://clean-savar.example".to_string()],
        trusted_proxy_ips: vec![],
        auth_secret: "baseline-security-test-auth-secret-min-32-chars-2026".to_string(),
        otp_dev_mode: false,
        otp_ttl_seconds: 300,
        session_ttl_seconds: 3600,
        duplicate_radius_meters: 50.0,
        nearby_default_radius_meters: 5000.0,
        admin_bootstrap_phones: vec![],
        firebase_project_id: "clean-savar".to_string(),
    }
}

async fn spawn_server(pool: PgPool, with_connect_info: bool) -> TestServer {
    let upload_dir =
        std::env::temp_dir().join(format!("clean-savar-sec-uploads-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&upload_dir).expect("create temp upload dir");

    let cfg = prod_like_config(&upload_dir);
    let state = AppState::from_parts(pool.clone(), &cfg);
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
            // Mirrors Shuttle's `Ok(app.into())` which omits ConnectInfo<SocketAddr>.
            let _ = axum::serve(listener, app).await;
        }
    });

    TestServer {
        addr,
        pool,
        upload_dir,
        server_task,
    }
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
    let _ = sqlx::query("UPDATE collector_vehicles SET user_id = NULL WHERE user_id = $1 AND id = '11111111-1111-4111-8111-111111111105'")
        .bind(user_id)
        .execute(pool)
        .await;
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

/// F-01 (P0) Baseline: `dev_token:` / `app_verified:` bypasses authentication even when
/// `APP_ENV=production` and `otp_dev_mode=false`, allowing admin session issuance for the seeded admin phone.
#[tokio::test]
async fn f01_dev_token_bypass_grants_admin_session_in_production_config() {
    let pool = setup_test_db().await;
    let server = spawn_server(pool, true).await;

    let res = send_http(
        server.addr,
        "POST",
        "/api/v1/auth/phone-login",
        None,
        &[],
        Some(json!({
            "idToken": "dev_token:+8801711240100:bypass-admin-uid",
            "full_name": "Bypass Test"
        })),
    )
    .await;

    assert_eq!(
        res.status, 200,
        "F-01 expected bypass to succeed in baseline"
    );
    let body = res.json();
    assert_eq!(body["profile"]["user"]["role"], "admin");
    let token = body["access_token"].as_str().unwrap().to_string();

    let admin_res = send_http(
        server.addr,
        "GET",
        "/api/v1/analytics/summary",
        Some(&token),
        &[],
        None,
    )
    .await;
    assert_eq!(admin_res.status, 200);

    // Revoke only our test session (keep seeded admin user intact).
    let _ = send_http(
        server.addr,
        "POST",
        "/api/v1/auth/logout",
        Some(&token),
        &[],
        None,
    )
    .await;
}

/// F-02 (P0) Baseline: `FirebaseVerifier::verify_id_token` falls back to decoding an unsigned
/// JWT payload without signature verification.
#[tokio::test]
async fn f02_unsigned_jwt_accepted_without_signature_verification() {
    let verifier = FirebaseVerifier::new("clean-savar");
    let exp = chrono::Utc::now().timestamp() + 3600;
    let forged = unsigned_jwt(json!({
        "sub": "forged-sub-123",
        "email": "attacker@example.com",
        "aud": "unrelated-audience",
        "iss": "https://untrusted.example",
        "exp": exp
    }));

    let claims = verifier
        .verify_id_token(&forged, false)
        .await
        .expect("F-02 baseline: unsigned JWT payload fallback accepts forged token");
    assert_eq!(claims.sub, "forged-sub-123");
    assert_eq!(claims.email.as_deref(), Some("attacker@example.com"));
}

/// F-03 (P0) Baseline: `phone-login` accepts client-supplied `payload.phone` when the verified
/// token lacks a `phone_number` claim, letting an arbitrary token claim the seeded admin phone.
#[tokio::test]
async fn f03_client_supplied_phone_claims_seeded_admin_account() {
    let pool = setup_test_db().await;
    let server = spawn_server(pool, true).await;

    let exp = chrono::Utc::now().timestamp() + 3600;
    let forged = unsigned_jwt(json!({
        "sub": "google-sub-no-phone",
        "email": "random.citizen@example.com",
        "exp": exp
    }));

    let res = send_http(
        server.addr,
        "POST",
        "/api/v1/auth/phone-login",
        None,
        &[],
        Some(json!({
            "idToken": forged,
            "phone": "01711-240100"
        })),
    )
    .await;

    assert_eq!(
        res.status, 200,
        "F-03 baseline: client-supplied phone adopted"
    );
    let body = res.json();
    assert_eq!(body["profile"]["user"]["phone"], "01711-240100");
    assert_eq!(body["profile"]["user"]["role"], "admin");

    if let Some(tok) = body["access_token"].as_str() {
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
}

/// F-04 (P0) Baseline: Client-supplied `role: "collector"` grants collector role and auto-links
/// an unassigned vehicle; hardcoded email allowlist grants `admin` role.
#[tokio::test]
async fn f04_client_role_and_email_privilege_escalation() {
    let pool = setup_test_db().await;
    let server = spawn_server(pool, true).await;

    let phone1 = format!("01799{:06}", Uuid::new_v4().as_u128() % 1_000_000);
    let res_col = send_http(
        server.addr,
        "POST",
        "/api/v1/auth/phone-login",
        None,
        &[],
        Some(json!({
            "idToken": format!("dev_token:+88{phone1}:uid-col"),
            "full_name": "Self Collector",
            "role": "collector"
        })),
    )
    .await;
    assert_eq!(res_col.status, 200);
    let body_col = res_col.json();
    assert_eq!(body_col["profile"]["user"]["role"], "collector");
    assert!(
        body_col["profile"]["vehicle_id"].is_string(),
        "F-04 baseline: auto-linked unassigned vehicle SV-CMP-03"
    );
    let col_uid = Uuid::parse_str(body_col["profile"]["user"]["id"].as_str().unwrap()).unwrap();
    cleanup_user_by_id(&server.pool, col_uid).await;

    let phone2 = format!("01798{:06}", Uuid::new_v4().as_u128() % 1_000_000);
    let exp = chrono::Utc::now().timestamp() + 3600;
    let forged_admin_email = unsigned_jwt(json!({
        "sub": "forged-email-admin",
        "email": "niyamulhasanbd@gmail.com",
        "exp": exp
    }));
    let res_adm = send_http(
        server.addr,
        "POST",
        "/api/v1/auth/phone-login",
        None,
        &[],
        Some(json!({
            "idToken": forged_admin_email,
            "phone": phone2,
            "role": "admin"
        })),
    )
    .await;
    assert_eq!(res_adm.status, 200);
    let body_adm = res_adm.json();
    assert_eq!(body_adm["profile"]["user"]["role"], "admin");
    let adm_uid = Uuid::parse_str(body_adm["profile"]["user"]["id"].as_str().unwrap()).unwrap();
    cleanup_user_by_id(&server.pool, adm_uid).await;
}

/// F-06 (P0) Baseline: Migration 0004 enables RLS on `users` and `auth_sessions` with `USING (true)` /
/// `WITH CHECK (true)` policies, leaving PostgREST access wide open.
#[tokio::test]
async fn f06_permissive_rls_policies_present_in_database() {
    let pool = setup_test_db().await;

    let permissive_count: i64 = sqlx::query_scalar(
        r#"
        SELECT COUNT(*)
        FROM pg_policies
        WHERE schemaname = 'public'
          AND tablename IN ('users', 'auth_sessions')
          AND (qual = 'true' OR with_check = 'true')
        "#,
    )
    .fetch_one(&pool)
    .await
    .expect("query pg_policies");

    assert!(
        permissive_count >= 4,
        "F-06 baseline: expected >=4 permissive USING(true)/WITH CHECK(true) policies, got {permissive_count}"
    );
}

/// F-08 (P0/P1) Baseline: When served without `ConnectInfo<SocketAddr>` (Shuttle `Ok(app.into())`),
/// every request resolves client IP to `"unknown"`, collapsing per-IP rate limits into a single global bucket.
#[tokio::test]
async fn f08_missing_connect_info_collapses_rate_limit_into_global_unknown_bucket() {
    let pool = setup_test_db().await;
    let server = spawn_server(pool, false).await;

    // otp_login checks `otp_login_ip:{ip}` with limit 20 per 900s before payload validation.
    for i in 1..=20 {
        let spoofed_ip = format!("198.51.100.{i}");
        let res = send_http(
            server.addr,
            "POST",
            "/api/v1/auth/otp-login",
            None,
            &[("X-Forwarded-For", &spoofed_ip)],
            Some(json!({ "phone": "invalid" })),
        )
        .await;
        assert_ne!(res.status, 429, "hit {i} should not be rate-limited yet");
    }

    // 21st request from a completely different client IP hits the shared `"unknown"` bucket!
    let res_21 = send_http(
        server.addr,
        "POST",
        "/api/v1/auth/otp-login",
        None,
        &[("X-Forwarded-For", "203.0.113.77")],
        Some(json!({ "phone": "invalid" })),
    )
    .await;
    assert_eq!(
        res_21.status, 429,
        "F-08 baseline: 21st request across distinct IPs hit shared 'unknown' bucket"
    );
}

/// F-09 (P1) Baseline: CORS middleware unconditionally allows any `*.vercel.app` and `*.shuttle.app`
/// origin regardless of `CORS_ALLOWED_ORIGINS`.
#[tokio::test]
async fn f09_cors_allows_arbitrary_vercel_and_shuttle_origins() {
    let pool = setup_test_db().await;
    let server = spawn_server(pool, true).await;

    let res = send_http(
        server.addr,
        "GET",
        "/api/v1/health",
        None,
        &[("Origin", "https://evil-phishing-clone.vercel.app")],
        None,
    )
    .await;

    assert_eq!(res.status, 200);
    assert_eq!(
        res.headers
            .get("access-control-allow-origin")
            .map(String::as_str),
        Some("https://evil-phishing-clone.vercel.app")
    );
}

/// Phase 0 Endpoint & Authorization Matrix verification against live local router + PostGIS.
/// Prints a structured summary of observed HTTP status codes for all 27 routes across all 5 roles
/// plus IDOR ownership checks.
#[tokio::test]
async fn endpoint_authorization_and_idor_matrix_baseline() {
    let pool = setup_test_db().await;
    let server = spawn_server(pool, true).await;

    // Provision one token per role using the seeded accounts (never mutating seeded rows).
    let login_role = |phone: &'static str| {
        let addr = server.addr;
        async move {
            let res = send_http(
                addr,
                "POST",
                "/api/v1/auth/phone-login",
                None,
                &[],
                Some(json!({ "idToken": format!("dev_token:+88{phone}:matrix-uid") })),
            )
            .await;
            assert_eq!(res.status, 200, "login failed for {phone}: {}", res.body);
            let b = res.json();
            (
                b["access_token"].as_str().unwrap().to_string(),
                Uuid::parse_str(b["profile"]["user"]["id"].as_str().unwrap()).unwrap(),
            )
        }
    };

    let (cit_tok, _cit_id) = login_role("01715883210").await;
    let (col_tok, _col_id) = login_role("01712448910").await;
    let (par_tok, _par_id) = login_role("01755880001").await;
    let (adm_tok, _adm_id) = login_role("01711240100").await;

    // Create a second citizen to test IDOR on pickups/reports/notifications.
    let cit2_phone = format!("01797{:06}", Uuid::new_v4().as_u128() % 1_000_000);
    let res_c2 = send_http(
        server.addr,
        "POST",
        "/api/v1/auth/phone-login",
        None,
        &[],
        Some(json!({ "idToken": format!("dev_token:+88{cit2_phone}:matrix-c2") })),
    )
    .await;
    let c2_body = res_c2.json();
    let cit2_tok = c2_body["access_token"].as_str().unwrap().to_string();
    let cit2_id = Uuid::parse_str(c2_body["profile"]["user"]["id"].as_str().unwrap()).unwrap();

    // Create citizen 1 pickup and report for IDOR/tracking tests.
    let pk_res = send_http(
        server.addr,
        "POST",
        "/api/v1/pickups",
        Some(&cit_tok),
        &[],
        Some(json!({
            "ward_id": 3,
            "address_line": "Matrix Test Road 1, Savar",
            "landmark": "Savar Bazar",
            "waste_type": "household",
            "slot": "morning",
            "schedule_type": "one_time",
            "estimated_bags": 1,
            "lat": 23.8495,
            "lng": 90.2549
        })),
    )
    .await;
    assert_eq!(pk_res.status, 201);
    let pk_id = Uuid::parse_str(pk_res.json()["id"].as_str().unwrap()).unwrap();
    let pk_code = pk_res.json()["tracking_code"].as_str().unwrap().to_string();

    let dr_res = send_http(
        server.addr,
        "POST",
        "/api/v1/reports",
        Some(&cit_tok),
        &[],
        Some(json!({
            "ward_id": 3,
            "title_bn": "Matrix Test Dump Report",
            "description_bn": "Secret landmark detail",
            "landmark": "Private Alley 42",
            "severity": "high",
            "lat": 23.8499,
            "lng": 90.2555
        })),
    )
    .await;
    assert_eq!(dr_res.status, 201);
    let dr_id = Uuid::parse_str(dr_res.json()["report"]["id"].as_str().unwrap()).unwrap();
    let dr_code = dr_res.json()["report"]["tracking_code"]
        .as_str()
        .unwrap()
        .to_string();

    // Verify citizen 2 cannot see citizen 1's pickup or report in list endpoints (IDOR check).
    let c2_pickups = send_http(
        server.addr,
        "GET",
        "/api/v1/pickups",
        Some(&cit2_tok),
        &[],
        None,
    )
    .await;
    assert_eq!(c2_pickups.status, 200);
    assert!(
        !c2_pickups
            .json()
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["id"] == pk_id.to_string()),
        "IDOR: citizen 2 must not list citizen 1 pickup"
    );
    let c2_reports = send_http(
        server.addr,
        "GET",
        "/api/v1/reports",
        Some(&cit2_tok),
        &[],
        None,
    )
    .await;
    assert_eq!(c2_reports.status, 200);
    assert!(
        !c2_reports
            .json()
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["id"] == dr_id.to_string()),
        "IDOR: citizen 2 must not list citizen 1 dump report"
    );

    // Verify citizen 2 gets masked PII when tracking citizen 1's pickup and report codes.
    let c2_track_pk = send_http(
        server.addr,
        "GET",
        &format!("/api/v1/pickups/track/{pk_code}"),
        Some(&cit2_tok),
        &[],
        None,
    )
    .await;
    assert_eq!(c2_track_pk.status, 200);
    assert_ne!(
        c2_track_pk.json()["pickup"]["address_line"],
        "Matrix Test Road 1, Savar"
    );

    let c2_track_dr = send_http(
        server.addr,
        "GET",
        &format!("/api/v1/reports/track/{dr_code}"),
        Some(&cit2_tok),
        &[],
        None,
    )
    .await;
    assert_eq!(c2_track_dr.status, 200);
    assert_ne!(c2_track_dr.json()["report"]["landmark"], "Private Alley 42");

    // Check every route in routes/mod.rs across all 5 roles with valid-shaped payloads.
    let fake_uuid = Uuid::new_v4();
    let routes: Vec<(&str, String, Option<Value>)> = vec![
        ("GET", "/api/v1/health".into(), None),
        ("GET", "/api/v1/openapi.json".into(), None),
        ("GET", "/api/v1/auth/me".into(), None),
        ("GET", "/api/v1/analytics/public".into(), None),
        ("GET", "/api/v1/analytics/summary".into(), None),
        ("POST", "/api/v1/admin/retention/purge".into(), None),
        ("GET", "/api/v1/wards".into(), None),
        (
            "GET",
            "/api/v1/wards/resolve?lat=23.8483&lng=90.2602".into(),
            None,
        ),
        ("GET", "/api/v1/pickups".into(), None),
        (
            "POST",
            "/api/v1/pickups".into(),
            Some(
                json!({"ward_id": 999, "address_line": "Test Road 1", "landmark": "Test", "waste_type": "household", "slot": "morning", "schedule_type": "one_time", "estimated_bags": 1}),
            ),
        ),
        ("GET", format!("/api/v1/pickups/track/{pk_code}"), None),
        (
            "PATCH",
            format!("/api/v1/pickups/{pk_id}/status"),
            Some(json!({"status": "assigned"})),
        ),
        ("GET", "/api/v1/reports/public".into(), None),
        ("GET", "/api/v1/reports".into(), None),
        (
            "POST",
            "/api/v1/reports".into(),
            Some(
                json!({"ward_id": 999, "title_bn": "Test Report", "landmark": "Test Spot", "lat": 23.8483, "lng": 90.2602}),
            ),
        ),
        ("GET", format!("/api/v1/reports/track/{dr_code}"), None),
        (
            "PATCH",
            format!("/api/v1/reports/{fake_uuid}/status"),
            Some(json!({"status": "verified"})),
        ),
        ("GET", "/api/v1/dispatch/vehicles".into(), None),
        (
            "POST",
            "/api/v1/dispatch/vehicles".into(),
            Some(
                json!({"code": "", "vehicle_type": "rickshaw_van", "driver_name_bn": "Test", "driver_phone": "01700000000", "ward_id": 3}),
            ),
        ),
        (
            "PATCH",
            format!("/api/v1/dispatch/vehicles/{fake_uuid}"),
            Some(json!({})),
        ),
        (
            "PATCH",
            "/api/v1/dispatch/vehicles/11111111-1111-4111-8111-111111111102/location".into(),
            Some(json!({"lat": 23.8495, "lng": 90.2549})),
        ),
        (
            "POST",
            "/api/v1/dispatch/assign".into(),
            Some(json!({"entity_type": "pickup", "entity_id": fake_uuid.to_string()})),
        ),
        (
            "POST",
            "/api/v1/admin/message".into(),
            Some(
                json!({"entity_type": "pickup", "entity_id": fake_uuid.to_string(), "message_bn": "Test note"}),
            ),
        ),
        (
            "GET",
            "/api/v1/workers/nearby?lat=23.8483&lng=90.2602".into(),
            None,
        ),
        (
            "PATCH",
            format!("/api/v1/collector/tasks/{fake_uuid}/complete"),
            Some(json!({})),
        ),
        (
            "POST",
            "/api/v1/collector/sync".into(),
            Some(json!({"items": []})),
        ),
        ("GET", "/api/v1/partner/lots".into(), None),
        (
            "POST",
            "/api/v1/partner/lots".into(),
            Some(
                json!({"ward_id": 999, "material_type": "plastic", "estimated_kg": 10.0, "pickup_hub_bn": "Hub"}),
            ),
        ),
        (
            "POST",
            format!("/api/v1/partner/lots/{fake_uuid}/claim"),
            Some(json!({})),
        ),
        (
            "POST",
            format!("/api/v1/partner/lots/{fake_uuid}/collect"),
            None,
        ),
        ("GET", "/api/v1/notifications".into(), None),
        (
            "PATCH",
            format!("/api/v1/notifications/{fake_uuid}/read"),
            None,
        ),
        ("POST", "/api/v1/uploads/photo".into(), None),
    ];

    let roles: [(&str, Option<&str>); 5] = [
        ("anon", None),
        ("citizen", Some(&cit_tok)),
        ("collector", Some(&col_tok)),
        ("partner", Some(&par_tok)),
        ("admin", Some(&adm_tok)),
    ];

    for (method, path, body) in &routes {
        let mut row = Vec::new();
        for (rname, tok) in &roles {
            let resp = send_http(server.addr, method, path, *tok, &[], body.clone()).await;
            row.push(format!("{rname}={}", resp.status));
        }
        println!("MATRIX | {method} {path} | {}", row.join(" | "));
    }

    // Cleanup test pickup + report + sessions + citizen2
    for eid in [pk_id, dr_id] {
        let _ = sqlx::query("DELETE FROM status_events WHERE entity_id = $1")
            .bind(eid)
            .execute(&server.pool)
            .await;
        let _ = sqlx::query("DELETE FROM notifications WHERE entity_id = $1")
            .bind(eid)
            .execute(&server.pool)
            .await;
    }
    let _ = sqlx::query("DELETE FROM pickup_requests WHERE id = $1")
        .bind(pk_id)
        .execute(&server.pool)
        .await;
    let _ = sqlx::query("DELETE FROM dump_reports WHERE id = $1")
        .bind(dr_id)
        .execute(&server.pool)
        .await;
    for tok in [&cit_tok, &col_tok, &par_tok, &adm_tok, &cit2_tok] {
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
    cleanup_user_by_id(&server.pool, cit2_id).await;
}
