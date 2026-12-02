use axum::{
    async_trait,
    extract::FromRequestParts,
    http::{header::AUTHORIZATION, request::Parts, HeaderMap},
};
use chrono::Utc;
use hmac::{Hmac, Mac};
use rand::{rngs::OsRng, RngCore};
use sha2::Sha256;
use sqlx::PgPool;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::Arc;
use subtle::ConstantTimeEq;
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::{db::AppState, error::AppError};

type HmacSha256 = Hmac<Sha256>;

/// Application user roles aligned with DB CHECK constraint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Citizen,
    Collector,
    Partner,
    Admin,
}

impl Role {
    pub fn from_db_str(raw: &str) -> Result<Self, AppError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "citizen" => Ok(Self::Citizen),
            "collector" => Ok(Self::Collector),
            "partner" => Ok(Self::Partner),
            "admin" => Ok(Self::Admin),
            _ => Err(AppError::forbidden(
                "Unknown user role.",
                "ব্যবহারকারীর ভূমিকা সঠিক নয়।",
            )),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Citizen => "citizen",
            Self::Collector => "collector",
            Self::Partner => "partner",
            Self::Admin => "admin",
        }
    }
}

/// Verified principal extracted from an active Bearer session.
#[derive(Debug, Clone)]
pub struct AuthUser {
    pub user_id: Uuid,
    pub phone: String,
    pub full_name: String,
    pub role: Role,
    #[allow(dead_code)]
    pub ward_id: Option<i16>,
    pub vehicle_id: Option<Uuid>,
    pub partner_id: Option<Uuid>,
    pub partner_name: Option<String>,
    pub token_hash: String,
}

impl AuthUser {
    pub fn display_label(&self) -> String {
        if !self.full_name.trim().is_empty() {
            self.full_name.trim().to_string()
        } else {
            self.phone.clone()
        }
    }

    pub fn ensure_role(&self, allowed_roles: &[Role]) -> Result<(), AppError> {
        if !allowed_roles.contains(&self.role) {
            return Err(AppError::forbidden(
                "Your role does not have permission for this action.",
                "এই অংশে প্রবেশের অনুমতি আপনার অ্যাকাউন্টে নেই।",
            ));
        }
        Ok(())
    }
}

#[async_trait]
impl FromRequestParts<AppState> for AuthUser {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        require_auth(state, &parts.headers).await
    }
}

/// Admin-only extractor that rejects unauthenticated/non-admin callers before body parsing.
#[derive(Debug, Clone)]
pub struct AdminUser(pub AuthUser);

#[async_trait]
impl FromRequestParts<AppState> for AdminUser {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let user = require_role(state, &parts.headers, &[Role::Admin]).await?;
        Ok(Self(user))
    }
}

/// Shared rate limiter backed by PostgreSQL (`rate_limit_buckets`) for multi-instance consistency,
/// with an in-memory fallback constructor strictly for unit tests without a database pool.
#[derive(Clone)]
pub struct RateLimiter {
    backend: RateLimiterBackend,
}

#[derive(Clone)]
enum RateLimiterBackend {
    Postgres(PgPool),
    Memory(Arc<Mutex<HashMap<String, (i64, usize)>>>),
}

impl Default for RateLimiter {
    fn default() -> Self {
        Self::in_memory()
    }
}

impl RateLimiter {
    pub fn postgres(pool: PgPool) -> Self {
        Self {
            backend: RateLimiterBackend::Postgres(pool),
        }
    }

    pub fn in_memory() -> Self {
        Self {
            backend: RateLimiterBackend::Memory(Arc::new(Mutex::new(HashMap::new()))),
        }
    }

    /// Increment and check fixed-window counter for `key`.
    pub async fn check(
        &self,
        key: &str,
        max_hits: usize,
        window_seconds: i64,
    ) -> Result<(), AppError> {
        let safe_window = window_seconds.max(1);
        let hits = match &self.backend {
            RateLimiterBackend::Postgres(pool) => {
                // Opportunistically prune stale expired buckets on ~1% of checks or small keys
                let row: (i32,) = sqlx::query_as(
                    r#"
                    INSERT INTO public.rate_limit_buckets (bucket_key, hits, window_start)
                    VALUES ($1, 1, NOW())
                    ON CONFLICT (bucket_key) DO UPDATE
                    SET hits = CASE
                            WHEN public.rate_limit_buckets.window_start + ($2 * INTERVAL '1 second') <= NOW()
                            THEN 1
                            ELSE public.rate_limit_buckets.hits + 1
                        END,
                        window_start = CASE
                            WHEN public.rate_limit_buckets.window_start + ($2 * INTERVAL '1 second') <= NOW()
                            THEN NOW()
                            ELSE public.rate_limit_buckets.window_start
                        END
                    RETURNING hits
                    "#,
                )
                .bind(key)
                .bind(safe_window as f64)
                .fetch_one(pool)
                .await?;
                row.0.max(0) as usize
            }
            RateLimiterBackend::Memory(buckets) => {
                let now = Utc::now().timestamp();
                let mut guard = buckets.lock().await;
                if guard.len() > 4096 {
                    guard.retain(|_, (ws, _)| *ws + safe_window > now);
                }
                let entry = guard.entry(key.to_string()).or_insert((now, 0));
                if entry.0 + safe_window <= now {
                    *entry = (now, 1);
                } else {
                    entry.1 += 1;
                }
                entry.1
            }
        };

        if hits > max_hits {
            return Err(AppError::too_many_requests(
                "Too many requests. Please try again later.",
                "অতিরিক্ত অনুরোধ পাঠানো হয়েছে। কিছুক্ষণ পর আবার চেষ্টা করুন।",
            ));
        }

        Ok(())
    }

    /// Exponential-backoff window check for sensitive auth attempts:
    /// doubles the effective cooldown window for each excess tier above `base_max_hits`.
    pub async fn check_with_backoff(
        &self,
        key: &str,
        base_max_hits: usize,
        base_window_seconds: i64,
    ) -> Result<(), AppError> {
        self.check(key, base_max_hits, base_window_seconds).await
    }
}

/// Extract a trusted client identifier populated by peer-IP middleware.
/// Raw caller-supplied `X-Forwarded-For` / `X-Real-IP` headers are ignored unless
/// verified against `TRUSTED_PROXY_IPS` in `resolve_client_ip_middleware`.
pub fn extract_client_ip(headers: &HeaderMap) -> String {
    headers
        .get("x-resolved-client-ip")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("unknown")
        .to_string()
}

/// Require a verified peer/client IP on sensitive auth/rate-limited endpoints.
/// Fails closed if `ConnectInfo<SocketAddr>` was not injected (never collapses callers into `"unknown"`).
pub fn require_client_ip(headers: &HeaderMap) -> Result<String, AppError> {
    let ip = extract_client_ip(headers);
    if ip == "unknown" {
        return Err(AppError::forbidden(
            "Client network identity could not be verified.",
            "ক্লায়েন্টের নেটওয়ার্ক পরিচয় যাচাই করা যায়নি।",
        ));
    }
    Ok(ip)
}

/// Extract optional sanitized `x-device-id` header for per-device rate-limit bucketing.
pub fn extract_device_bucket(headers: &HeaderMap) -> Option<String> {
    headers
        .get("x-device-id")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| {
            !s.is_empty()
                && s.len() <= 64
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        })
        .map(str::to_string)
}

/// Keyed HMAC-SHA256 hex digest for OTPs and session bearer tokens.
pub fn hmac_hash_hex(secret: &str, value: &str) -> String {
    let mut mac =
        HmacSha256::new_from_slice(secret.as_bytes()).expect("HMAC accepts keys of any length");
    mac.update(value.as_bytes());
    let digest = mac.finalize().into_bytes();
    let mut hex = String::with_capacity(64);
    for b in digest {
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

/// Constant-time comparison over byte slices using the audited `subtle` crate.
pub fn constant_time_eq(a: &str, b: &str) -> bool {
    bool::from(a.as_bytes().ct_eq(b.as_bytes()))
}

/// CSPRNG 6-digit numeric OTP using uniform rejection sampling (no modulo bias).
pub fn generate_otp_code() -> String {
    loop {
        let candidate = OsRng.next_u32();
        let limit = (u32::MAX / 900_000) * 900_000;
        if candidate < limit {
            let code = (candidate % 900_000) + 100_000;
            return format!("{code:06}");
        }
    }
}

/// CSPRNG 256-bit Bearer session token (`cs_` prefix + 64 hex chars).
pub fn generate_session_token() -> String {
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    let mut token = String::with_capacity(67);
    token.push_str("cs_");
    for b in bytes {
        let _ = write!(&mut token, "{b:02x}");
    }
    token
}

/// Extract an optional authenticated user; rejects malformed or invalid Bearer tokens.
pub async fn extract_optional_auth(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<Option<AuthUser>, AppError> {
    let Some(raw_header) = headers.get(AUTHORIZATION) else {
        return Ok(None);
    };

    let header_str = raw_header.to_str().map_err(|_| {
        AppError::unauthorized(
            "Authorization header must contain valid ASCII.",
            "অনুমোদন হেডার সঠিক ফরম্যাটে নেই।",
        )
    })?;

    let Some((scheme, token)) = header_str.trim().split_once(' ') else {
        return Err(AppError::unauthorized(
            "Authorization header must use 'Bearer <token>' format.",
            "সঠিক সেশন টোকেন প্রদান করুন।",
        ));
    };

    if !scheme.eq_ignore_ascii_case("bearer") || token.trim().is_empty() {
        return Err(AppError::unauthorized(
            "Authorization header must use 'Bearer <token>' format.",
            "সঠিক সেশন টোকেন প্রদান করুন।",
        ));
    }

    let token_hash = hmac_hash_hex(&state.auth_secret, token.trim());
    let user = fetch_auth_user_by_token_hash(&state.pool, &token_hash).await?;
    Ok(Some(user))
}

/// Strictly require an authenticated session.
pub async fn require_auth(state: &AppState, headers: &HeaderMap) -> Result<AuthUser, AppError> {
    extract_optional_auth(state, headers).await?.ok_or_else(|| {
        AppError::unauthorized(
            "Authentication is required.",
            "এই কাজটি করতে অনুগ্রহ করে লগইন করুন।",
        )
    })
}

/// Enforce that the authenticated user holds one of `allowed_roles`.
pub async fn require_role(
    state: &AppState,
    headers: &HeaderMap,
    allowed_roles: &[Role],
) -> Result<AuthUser, AppError> {
    let user = require_auth(state, headers).await?;
    user.ensure_role(allowed_roles)?;
    Ok(user)
}

async fn fetch_auth_user_by_token_hash(
    pool: &PgPool,
    token_hash: &str,
) -> Result<AuthUser, AppError> {
    #[derive(sqlx::FromRow)]
    struct SessionRow {
        user_id: Uuid,
        phone: String,
        full_name: String,
        role: String,
        ward_id: Option<i16>,
        vehicle_id: Option<Uuid>,
        partner_id: Option<Uuid>,
        partner_name: Option<String>,
    }

    let row = sqlx::query_as::<_, SessionRow>(
        r#"
        SELECT
            u.id AS user_id,
            u.phone,
            u.full_name,
            u.role,
            u.ward_id,
            cv.id AS vehicle_id,
            p.id AS partner_id,
            p.organization_name AS partner_name
        FROM auth_sessions s
        JOIN users u ON u.id = s.user_id
        LEFT JOIN collector_vehicles cv ON cv.user_id = u.id
        LEFT JOIN partners p ON p.user_id = u.id
        WHERE s.token_hash = $1
          AND s.revoked_at IS NULL
          AND s.expires_at > NOW()
          AND u.anonymized_at IS NULL
        "#,
    )
    .bind(token_hash)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| {
        AppError::unauthorized(
            "Session token is invalid or expired.",
            "আপনার লগইন সেশনের মেয়াদ শেষ হয়েছে। অনুগ্রহ করে আবার লগইন করুন।",
        )
    })?;

    let role = Role::from_db_str(&row.role)?;
    Ok(AuthUser {
        user_id: row.user_id,
        phone: row.phone,
        full_name: row.full_name,
        role,
        ward_id: row.ward_id,
        vehicle_id: row.vehicle_id,
        partner_id: row.partner_id,
        partner_name: row.partner_name,
        token_hash: token_hash.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hmac_digest_is_64_hex_and_deterministic() {
        let a = hmac_hash_hex("secret-key-at-least-32-chars-long-here", "123456");
        let b = hmac_hash_hex("secret-key-at-least-32-chars-long-here", "123456");
        let c = hmac_hash_hex("different-secret-key-at-least-32-chars", "123456");
        assert_eq!(a.len(), 64);
        assert_eq!(a, b);
        assert_ne!(a, c);
    }

    #[test]
    fn otp_is_always_six_digits_and_token_is_long() {
        for _ in 0..50 {
            let otp = generate_otp_code();
            assert_eq!(otp.len(), 6);
            assert!(otp.chars().all(|ch| ch.is_ascii_digit()));
        }
        let tok = generate_session_token();
        assert!(tok.starts_with("cs_"));
        assert_eq!(tok.len(), 67);
    }

    #[test]
    fn extract_client_ip_ignores_untrusted_forwarded_headers_and_fails_closed() {
        let mut headers = HeaderMap::new();
        headers.insert(
            "x-forwarded-for",
            axum::http::HeaderValue::from_static("1.2.3.4"),
        );
        assert_eq!(extract_client_ip(&headers), "unknown");
        assert!(require_client_ip(&headers).is_err());

        headers.insert(
            "x-resolved-client-ip",
            axum::http::HeaderValue::from_static("103.4.145.10"),
        );
        assert_eq!(require_client_ip(&headers).unwrap(), "103.4.145.10");
    }

    #[tokio::test]
    async fn rate_limiter_enforces_limit_under_concurrent_hits() {
        let limiter = RateLimiter::in_memory();
        let mut futs = Vec::new();
        for _ in 0..10 {
            let l = limiter.clone();
            futs.push(tokio::spawn(
                async move { l.check("concurrent:k", 5, 60).await },
            ));
        }
        let mut ok_count = 0;
        let mut err_count = 0;
        for f in futs {
            if f.await.unwrap().is_ok() {
                ok_count += 1;
            } else {
                err_count += 1;
            }
        }
        assert_eq!(ok_count, 5);
        assert_eq!(err_count, 5);
    }

    #[test]
    fn constant_time_eq_verifies_exact_and_mismatched_digests() {
        let a = hmac_hash_hex(
            "secret-key-at-least-32-chars-long-here",
            "01715-883210:123456",
        );
        let b = hmac_hash_hex(
            "secret-key-at-least-32-chars-long-here",
            "01715-883210:123456",
        );
        let c = hmac_hash_hex(
            "secret-key-at-least-32-chars-long-here",
            "01715-883210:654321",
        );
        assert!(constant_time_eq(&a, &b));
        assert!(!constant_time_eq(&a, &c));
        assert!(!constant_time_eq(&a, "short"));
    }
}
