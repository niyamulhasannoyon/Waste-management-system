use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

use jsonwebtoken::{decode, decode_header, Algorithm, DecodingKey, Validation};
use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex, RwLock};

use crate::error::AppError;

pub const GOOGLE_JWKS_URL: &str =
    "https://www.googleapis.com/service_accounts/v1/jwk/securetoken@system.gserviceaccount.com";
const DEFAULT_JWKS_CACHE_TTL: Duration = Duration::from_secs(6 * 3600);
const MIN_JWKS_CACHE_TTL: Duration = Duration::from_secs(60);
const MAX_JWKS_CACHE_TTL: Duration = Duration::from_secs(24 * 3600);
const UNKNOWN_KID_REFRESH_COOLDOWN: Duration = Duration::from_secs(60);
const MAX_CLOCK_SKEW_SECS: i64 = 60;

#[derive(Debug, Clone, Deserialize)]
struct JwkKey {
    kid: String,
    n: String,
    e: String,
    #[serde(default)]
    alg: Option<String>,
    #[serde(default)]
    kty: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct JwksResponse {
    keys: Vec<JwkKey>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct FirebaseIdentities {
    #[serde(default)]
    pub phone: Vec<String>,
    #[serde(default)]
    pub email: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct FirebaseIdentitiesHolder {
    #[serde(default)]
    pub identities: Option<FirebaseIdentities>,
    #[serde(default)]
    pub sign_in_provider: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct FirebaseClaims {
    pub sub: String,
    pub aud: String,
    pub iss: String,
    pub exp: i64,
    pub iat: i64,
    #[serde(default)]
    pub auth_time: Option<i64>,
    #[serde(default)]
    pub phone_number: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub email_verified: Option<bool>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub firebase: Option<FirebaseIdentitiesHolder>,
}

impl FirebaseClaims {
    /// Extracts the verified phone number from either top-level `phone_number`
    /// or nested `firebase.identities.phone`.
    pub fn extract_phone_number(&self) -> Option<String> {
        if let Some(ref p) = self.phone_number {
            if !p.trim().is_empty() {
                return Some(p.trim().to_string());
            }
        }
        if let Some(ref fb) = self.firebase {
            if let Some(ref ids) = fb.identities {
                if let Some(first) = ids.phone.first() {
                    if !first.trim().is_empty() {
                        return Some(first.trim().to_string());
                    }
                }
            }
        }
        None
    }

    pub fn sign_in_provider(&self) -> Option<&str> {
        self.firebase
            .as_ref()
            .and_then(|fb| fb.sign_in_provider.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }
}

type JwkKeyMap = HashMap<String, (String, String)>;

#[derive(Debug, Clone)]
struct JwksCacheState {
    expires_at: Instant,
    last_refresh_at: Option<Instant>,
    keys: JwkKeyMap,
}

#[derive(Clone)]
pub struct FirebaseVerifier {
    project_id: String,
    jwks_url: String,
    is_production: bool,
    client: reqwest::Client,
    cache: Arc<RwLock<JwksCacheState>>,
    refresh_lock: Arc<Mutex<()>>,
}

impl FirebaseVerifier {
    pub fn new(project_id: impl Into<String>) -> Self {
        Self::with_jwks_url(project_id, GOOGLE_JWKS_URL, true)
    }

    pub fn with_jwks_url(
        project_id: impl Into<String>,
        jwks_url: impl Into<String>,
        is_production: bool,
    ) -> Self {
        let pid = project_id.into().trim().to_string();
        let url = jwks_url.into().trim().to_string();
        Self {
            project_id: pid,
            jwks_url: url,
            is_production,
            client: reqwest::Client::builder()
                .timeout(Duration::from_secs(10))
                .build()
                .unwrap_or_default(),
            cache: Arc::new(RwLock::new(JwksCacheState {
                expires_at: Instant::now(),
                last_refresh_at: None,
                keys: HashMap::new(),
            })),
            refresh_lock: Arc::new(Mutex::new(())),
        }
    }

    pub fn project_id(&self) -> &str {
        &self.project_id
    }

    async fn get_key_for_kid(&self, kid: &str) -> Result<Option<(String, String)>, AppError> {
        let now = Instant::now();
        {
            let guard = self.cache.read().await;
            if now < guard.expires_at && !guard.keys.is_empty() {
                if let Some(pair) = guard.keys.get(kid) {
                    return Ok(Some(pair.clone()));
                }
                // Unknown kid while cache is still fresh: rate-limit forced refreshes.
                if guard.last_refresh_at.is_some_and(|t| {
                    now.saturating_duration_since(t) < UNKNOWN_KID_REFRESH_COOLDOWN
                }) {
                    return Ok(None);
                }
            }
        }

        // Single-flight refresh lock so concurrent misses perform one upstream fetch.
        let _refresh_guard = self.refresh_lock.lock().await;
        let now_locked = Instant::now();
        {
            let guard = self.cache.read().await;
            if now_locked < guard.expires_at && !guard.keys.is_empty() {
                if let Some(pair) = guard.keys.get(kid) {
                    return Ok(Some(pair.clone()));
                }
                if guard.last_refresh_at.is_some_and(|t| {
                    now_locked.saturating_duration_since(t) < UNKNOWN_KID_REFRESH_COOLDOWN
                }) {
                    return Ok(None);
                }
            }
        }

        let res = self.client.get(&self.jwks_url).send().await.map_err(|e| {
            tracing::error!(error = %e, "Failed to fetch Firebase JWKS public keys");
            AppError::unauthorized(
                "Unable to verify Firebase authentication certificate.",
                "ফায়ারবেস যাচাইকরণ সার্টিফিকেট সংগ্রহ করা যায়নি।",
            )
        })?;

        if !res.status().is_success() {
            tracing::error!(status = %res.status(), "Firebase JWKS endpoint returned error status");
            return Err(AppError::unauthorized(
                "Unable to verify Firebase authentication certificate.",
                "ফায়ারবেস যাচাইকরণ সার্টিফিকেট সংগ্রহ করা যায়নি।",
            ));
        }

        let ttl = parse_cache_control_max_age(
            res.headers()
                .get(reqwest::header::CACHE_CONTROL)
                .and_then(|v| v.to_str().ok()),
        );

        let jwks = res.json::<JwksResponse>().await.map_err(|e| {
            tracing::error!(error = %e, "Failed to parse Firebase JWKS JSON");
            AppError::unauthorized(
                "Invalid Firebase authentication certificate format.",
                "ফায়ারবেস সার্টিফিকেট ফরম্যাট সঠিক নয়।",
            )
        })?;

        let mut key_map = HashMap::new();
        for key in jwks.keys {
            if key.kty.as_deref().is_some_and(|k| k != "RSA") {
                continue;
            }
            if key.alg.as_deref().is_some_and(|a| a != "RS256") {
                continue;
            }
            if !key.kid.trim().is_empty() {
                key_map.insert(key.kid, (key.n, key.e));
            }
        }

        let matched = key_map.get(kid).cloned();
        let fetched_at = Instant::now();
        {
            let mut guard = self.cache.write().await;
            guard.expires_at = fetched_at + ttl;
            guard.last_refresh_at = Some(fetched_at);
            guard.keys = key_map;
        }

        Ok(matched)
    }

    /// Strictly verifies a Firebase RS256 ID token against Google securetoken JWKS.
    pub async fn verify_id_token(
        &self,
        id_token: &str,
        allow_dev_mode: bool,
    ) -> Result<FirebaseClaims, AppError> {
        if self.project_id.is_empty() {
            return Err(AppError::Internal(
                "FIREBASE_PROJECT_ID is not configured".to_string(),
            ));
        }

        let trimmed = id_token.trim();
        if trimmed.is_empty() {
            return Err(AppError::validation(
                "Firebase ID token is required.",
                "ফায়ারবেস আইডি টোকেন প্রদান করুন।",
            ));
        }

        #[cfg(feature = "dev-auth")]
        if !self.is_production && allow_dev_mode {
            if let Some(claims) = try_parse_dev_auth_token(trimmed, &self.project_id) {
                return Ok(claims);
            }
        }
        #[cfg(not(feature = "dev-auth"))]
        let _ = (allow_dev_mode, self.is_production);

        let header = decode_header(trimmed).map_err(|_| {
            AppError::unauthorized(
                "Malformed Firebase ID token header.",
                "ফায়ারবেস আইডি টোকেনটি সঠিক ফরম্যাটে নেই।",
            )
        })?;

        if header.alg != Algorithm::RS256 {
            return Err(AppError::unauthorized(
                "Unsupported token signing algorithm.",
                "অসমর্থিত টোকেন স্বাক্ষর পদ্ধতি।",
            ));
        }

        let kid = header
            .kid
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                AppError::unauthorized(
                    "Firebase token header missing key ID.",
                    "টোকেন হেডারে key ID পাওয়া যায়নি।",
                )
            })?;

        let (n, e) = self.get_key_for_kid(kid).await?.ok_or_else(|| {
            AppError::unauthorized(
                "Unknown Firebase signing key ID.",
                "টোকেনের স্বাক্ষর কী যাচাই করা যায়নি।",
            )
        })?;

        let decoding_key = DecodingKey::from_rsa_components(&n, &e).map_err(|_| {
            AppError::unauthorized(
                "Invalid Firebase signing key material.",
                "টোকেনের স্বাক্ষর কী সঠিক নয়।",
            )
        })?;

        let expected_iss = format!("https://securetoken.google.com/{}", self.project_id);
        let mut validation = Validation::new(Algorithm::RS256);
        validation.set_audience(&[&self.project_id]);
        validation.set_issuer(&[expected_iss]);
        validation.validate_exp = true;
        validation.leeway = 30;
        validation.set_required_spec_claims(&["exp", "iat", "aud", "iss", "sub"]);

        let token_data =
            decode::<FirebaseClaims>(trimmed, &decoding_key, &validation).map_err(|err| {
                tracing::warn!(error = %err, "Firebase ID token verification failed");
                AppError::unauthorized(
                    "Invalid or expired Firebase ID token.",
                    "ফায়ারবেস আইডি টোকেনটি অবৈধ বা মেয়াদোত্তীর্ণ।",
                )
            })?;

        let claims = token_data.claims;
        if claims.sub.trim().is_empty() || claims.sub.len() > 128 {
            return Err(AppError::unauthorized(
                "Firebase token contains invalid subject UID.",
                "টোকেন ইউজার আইডি সঠিক নয়।",
            ));
        }

        let now = chrono::Utc::now().timestamp();
        if claims.iat <= 0 || claims.iat > now + MAX_CLOCK_SKEW_SECS {
            return Err(AppError::unauthorized(
                "Firebase token issued-at timestamp is invalid.",
                "টোকেন ইস্যুর সময় সঠিক নয়।",
            ));
        }

        let auth_time = claims.auth_time.ok_or_else(|| {
            AppError::unauthorized(
                "Firebase token missing auth_time claim.",
                "টোকেনে প্রমাণীকরণের সময় পাওয়া যায়নি।",
            )
        })?;
        if auth_time <= 0 || auth_time > now + MAX_CLOCK_SKEW_SECS || auth_time > claims.exp {
            return Err(AppError::unauthorized(
                "Firebase token auth_time is invalid.",
                "টোকেন প্রমাণীকরণের সময় সঠিক নয়।",
            ));
        }

        Ok(claims)
    }
}

#[cfg(feature = "dev-auth")]
fn try_parse_dev_auth_token(trimmed: &str, project_id: &str) -> Option<FirebaseClaims> {
    let rest = trimmed.strip_prefix("dev_token:")?;
    let parts: Vec<&str> = rest.split(':').collect();
    let phone = parts.first().copied().filter(|s| !s.is_empty())?;
    let uid = parts.get(1).copied().unwrap_or("dev-auth-uid");
    let now = chrono::Utc::now().timestamp();
    Some(FirebaseClaims {
        sub: uid.to_string(),
        aud: project_id.to_string(),
        iss: format!("https://securetoken.google.com/{project_id}"),
        exp: now + 3600,
        iat: now,
        auth_time: Some(now),
        phone_number: Some(phone.to_string()),
        email: None,
        email_verified: None,
        name: Some("নাগরিক".to_string()),
        firebase: Some(FirebaseIdentitiesHolder {
            identities: Some(FirebaseIdentities {
                phone: vec![phone.to_string()],
                email: vec![],
            }),
            sign_in_provider: Some("phone".to_string()),
        }),
    })
}

fn parse_cache_control_max_age(header: Option<&str>) -> Duration {
    let Some(raw) = header else {
        return DEFAULT_JWKS_CACHE_TTL;
    };
    for part in raw.split(',') {
        let trimmed = part.trim().to_ascii_lowercase();
        if let Some(secs_str) = trimmed.strip_prefix("max-age=") {
            if let Ok(secs) = secs_str.trim().parse::<u64>() {
                return Duration::from_secs(secs).clamp(MIN_JWKS_CACHE_TTL, MAX_JWKS_CACHE_TTL);
            }
        }
    }
    DEFAULT_JWKS_CACHE_TTL
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        http::{header, HeaderValue},
        response::IntoResponse,
        routing::get,
        Router,
    };
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
    use jsonwebtoken::{encode, EncodingKey, Header};
    use std::io::Write;
    use std::process::{Command, Stdio};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::net::TcpListener;

    struct TestRsaKey {
        kid: String,
        pem_path: std::path::PathBuf,
        n_b64: String,
        e_b64: String,
    }

    impl Drop for TestRsaKey {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.pem_path);
        }
    }

    fn generate_test_rsa_key(kid: &str) -> TestRsaKey {
        let pem_path =
            std::env::temp_dir().join(format!("cs-test-rsa-{kid}-{}.pem", std::process::id()));
        let status = Command::new("openssl")
            .args(["genrsa", "-out", pem_path.to_str().unwrap(), "2048"])
            .stderr(Stdio::null())
            .status()
            .expect("run openssl genrsa");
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

    async fn spawn_mock_jwks(
        key: &TestRsaKey,
        cache_control: &'static str,
    ) -> (String, Arc<AtomicUsize>, tokio::task::JoinHandle<()>) {
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_clone = hits.clone();
        let body = serde_json::json!({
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
                let hits = hits_clone.clone();
                let body = body.clone();
                async move {
                    hits.fetch_add(1, Ordering::SeqCst);
                    (
                        [
                            (
                                header::CONTENT_TYPE,
                                HeaderValue::from_static("application/json"),
                            ),
                            (
                                header::CACHE_CONTROL,
                                HeaderValue::from_static(cache_control),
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

        (format!("http://{addr}/jwks"), hits, task)
    }

    fn sign_claims_with_kid(key: &TestRsaKey, kid: &str, claims: &FirebaseClaims) -> String {
        let header_json = serde_json::json!({
            "alg": "RS256",
            "typ": "JWT",
            "kid": kid,
        });
        let header_b64 = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&header_json).unwrap());
        let payload_b64 = URL_SAFE_NO_PAD.encode(serde_json::to_vec(claims).unwrap());
        let signing_input = format!("{header_b64}.{payload_b64}");

        let mut child = Command::new("openssl")
            .args(["dgst", "-sha256", "-sign", key.pem_path.to_str().unwrap()])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("spawn openssl dgst");
        child
            .stdin
            .as_mut()
            .unwrap()
            .write_all(signing_input.as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success());
        let sig_b64 = URL_SAFE_NO_PAD.encode(&out.stdout);
        format!("{signing_input}.{sig_b64}")
    }

    fn sign_claims(key: &TestRsaKey, claims: &FirebaseClaims) -> String {
        sign_claims_with_kid(key, &key.kid, claims)
    }

    fn base_claims(project_id: &str, now: i64) -> FirebaseClaims {
        FirebaseClaims {
            sub: "firebase-uid-123".to_string(),
            aud: project_id.to_string(),
            iss: format!("https://securetoken.google.com/{project_id}"),
            exp: now + 3600,
            iat: now - 5,
            auth_time: Some(now - 5),
            phone_number: Some("+8801715883210".to_string()),
            email: None,
            email_verified: None,
            name: Some("সাভার নাগরিক".to_string()),
            firebase: Some(FirebaseIdentitiesHolder {
                identities: Some(FirebaseIdentities {
                    phone: vec!["+8801715883210".to_string()],
                    email: vec![],
                }),
                sign_in_provider: Some("phone".to_string()),
            }),
        }
    }

    #[tokio::test]
    async fn verifies_valid_rs256_token_and_rejects_all_invalid_variants() {
        let key = generate_test_rsa_key("kid-valid-1");
        let (jwks_url, hits, task) = spawn_mock_jwks(&key, "public, max-age=300").await;
        let verifier = FirebaseVerifier::with_jwks_url("clean-savar-prod", &jwks_url, true);
        let now = chrono::Utc::now().timestamp();

        // 1. Valid token passes and caches JWKS across calls
        let valid_tok = sign_claims(&key, &base_claims("clean-savar-prod", now));
        let verified = verifier
            .verify_id_token(&valid_tok, true)
            .await
            .expect("valid RS256 token should verify");
        assert_eq!(verified.sub, "firebase-uid-123");
        assert_eq!(verified.sign_in_provider(), Some("phone"));
        assert_eq!(hits.load(Ordering::SeqCst), 1);

        // Second call uses cache (still 1 HTTP hit)
        verifier
            .verify_id_token(&valid_tok, false)
            .await
            .expect("cached JWKS verification");
        assert_eq!(hits.load(Ordering::SeqCst), 1);

        // 2. Rejects dev_token and app_verified bypass strings unconditionally
        assert!(verifier
            .verify_id_token("dev_token:+8801711240100:uid", true)
            .await
            .is_err());
        assert!(verifier
            .verify_id_token("app_verified:+8801711240100:uid", true)
            .await
            .is_err());

        // 3. Expired token
        let mut expired = base_claims("clean-savar-prod", now);
        expired.exp = now - 120;
        expired.iat = now - 600;
        expired.auth_time = Some(now - 600);
        assert!(verifier
            .verify_id_token(&sign_claims(&key, &expired), false)
            .await
            .is_err());

        // 4. Wrong audience
        let mut wrong_aud = base_claims("clean-savar-prod", now);
        wrong_aud.aud = "other-firebase-project".to_string();
        assert!(verifier
            .verify_id_token(&sign_claims(&key, &wrong_aud), false)
            .await
            .is_err());

        // 5. Wrong issuer
        let mut wrong_iss = base_claims("clean-savar-prod", now);
        wrong_iss.iss = "https://accounts.google.com".to_string();
        assert!(verifier
            .verify_id_token(&sign_claims(&key, &wrong_iss), false)
            .await
            .is_err());

        // 6. Future iat beyond skew
        let mut future_iat = base_claims("clean-savar-prod", now);
        future_iat.iat = now + 600;
        assert!(verifier
            .verify_id_token(&sign_claims(&key, &future_iat), false)
            .await
            .is_err());

        // 7. Empty sub
        let mut empty_sub = base_claims("clean-savar-prod", now);
        empty_sub.sub = "   ".to_string();
        assert!(verifier
            .verify_id_token(&sign_claims(&key, &empty_sub), false)
            .await
            .is_err());

        // 8. Tampered signature
        let mut parts: Vec<String> = valid_tok.split('.').map(str::to_string).collect();
        parts[2] = URL_SAFE_NO_PAD.encode(b"tampered-signature-bytes");
        assert!(verifier
            .verify_id_token(&parts.join("."), false)
            .await
            .is_err());

        // 9. alg=none unsigned JWT
        let alg_none = format!(
            "{}.{}.",
            URL_SAFE_NO_PAD.encode(r#"{"alg":"none","kid":"kid-valid-1"}"#),
            URL_SAFE_NO_PAD
                .encode(serde_json::to_vec(&base_claims("clean-savar-prod", now)).unwrap())
        );
        assert!(verifier.verify_id_token(&alg_none, false).await.is_err());

        // 10. alg=HS256 signed with public key material
        let hs256_tok = encode(
            &Header {
                alg: Algorithm::HS256,
                kid: Some(key.kid.clone()),
                ..Default::default()
            },
            &base_claims("clean-savar-prod", now),
            &EncodingKey::from_secret(key.n_b64.as_bytes()),
        )
        .unwrap();
        assert!(verifier.verify_id_token(&hs256_tok, false).await.is_err());

        // 11. Unknown kid (bounded refresh rate: cooldown prevents repeated JWKS fetches!)
        let unknown_kid_tok = sign_claims_with_kid(
            &key,
            "nonexistent-kid-999",
            &base_claims("clean-savar-prod", now),
        );
        assert!(verifier
            .verify_id_token(&unknown_kid_tok, false)
            .await
            .is_err());
        assert!(verifier
            .verify_id_token(&unknown_kid_tok, false)
            .await
            .is_err());
        assert_eq!(hits.load(Ordering::SeqCst), 1);

        task.abort();
    }

    #[test]
    fn extracts_phone_from_nested_firebase_identities() {
        let claims = FirebaseClaims {
            sub: "user-nested-456".to_string(),
            aud: "clean-savar".to_string(),
            iss: "https://securetoken.google.com/clean-savar".to_string(),
            exp: 1800000000,
            iat: 1700000000,
            auth_time: Some(1700000000),
            phone_number: None,
            email: None,
            email_verified: None,
            name: None,
            firebase: Some(FirebaseIdentitiesHolder {
                identities: Some(FirebaseIdentities {
                    phone: vec!["+8801715883210".to_string()],
                    email: vec![],
                }),
                sign_in_provider: Some("phone".to_string()),
            }),
        };

        assert_eq!(
            claims.extract_phone_number(),
            Some("+8801715883210".to_string())
        );
    }

    #[tokio::test]
    async fn rejects_empty_or_malformed_token() {
        let verifier = FirebaseVerifier::new("clean-savar");
        assert!(verifier.verify_id_token("", false).await.is_err());
        assert!(verifier.verify_id_token("not-a-jwt", false).await.is_err());
    }
}
