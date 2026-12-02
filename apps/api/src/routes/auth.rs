use axum::{
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    Json,
};
use chrono::{Duration, Utc};
use uuid::Uuid;

use crate::{
    auth::{
        constant_time_eq, extract_client_ip, extract_device_bucket, generate_otp_code,
        generate_session_token, hmac_hash_hex, require_auth, require_client_ip, AdminUser, Role,
    },
    db::{
        ensure_ward_exists, escape_ilike_pattern, mask_phone, normalize_bd_phone, record_audit_log,
        AppState,
    },
    error::{AppError, ErrorBody},
    firebase_auth::FirebaseClaims,
    models::auth::{
        AccountEraseResponse, AdminListUsersQuery, AdminProvisionUserRequest, AdminUserRecord,
        AuthenticatedProfile, FirebaseLoginRequest, OtpLoginRequest, OtpLoginResponse,
        OtpVerifyRequest, OtpVerifyResponse, PhoneLoginRequest, RetentionPurgeQuery,
        RetentionPurgeResponse, UserRecord,
    },
};

/// `POST /api/v1/auth/otp-login`
/// Development-only passwordless OTP challenge. Disabled in production (use Firebase Phone Auth).
#[utoipa::path(
    post,
    path = "/api/v1/auth/otp-login",
    tag = "Auth",
    request_body = OtpLoginRequest,
    responses(
        (status = 200, description = "OTP issued (dev only)", body = OtpLoginResponse),
        (status = 400, description = "Invalid phone or ward", body = ErrorBody),
        (status = 403, description = "Disabled in production", body = ErrorBody),
        (status = 429, description = "Rate limit exceeded", body = ErrorBody)
    )
)]
pub async fn otp_login(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<OtpLoginRequest>,
) -> Result<(StatusCode, Json<OtpLoginResponse>), AppError> {
    let ip = require_client_ip(&headers)?;
    state
        .rate_limiter
        .check("otp_login_global", 200, 900)
        .await?;
    state
        .rate_limiter
        .check(&format!("otp_login_ip:{ip}"), 20, 900)
        .await?;
    if let Some(dev) = extract_device_bucket(&headers) {
        state
            .rate_limiter
            .check(&format!("otp_login_dev:{dev}"), 10, 900)
            .await?;
    }

    if state.is_production || !state.otp_dev_mode {
        return Err(AppError::forbidden(
            "Passwordless SMS OTP is disabled; authenticate with Firebase Phone Auth.",
            "সরাসরি এসএমএস ওটিপি বন্ধ আছে; অনুগ্রহ করে ফায়ারবেস ফোন যাচাই ব্যবহার করুন।",
        ));
    }

    let phone = normalize_bd_phone(&payload.phone)?;
    state
        .rate_limiter
        .check(&format!("otp_login_phone:{phone}"), 5, 900)
        .await?;

    if let Some(ward_id) = payload.ward_id {
        ensure_ward_exists(&state.pool, ward_id).await?;
    }

    let pending_full_name = payload
        .full_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    if let Some(ref name) = pending_full_name {
        if name.chars().count() > 120 {
            return Err(AppError::validation(
                "Name cannot exceed 120 characters.",
                "নাম ১২০ অক্ষরের বেশি হওয়া যাবে না।",
            ));
        }
    }

    if let Some(ref r) = payload.role {
        let trimmed = r.trim();
        if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("citizen") {
            return Err(AppError::forbidden(
                "Privileged accounts cannot self-register via public OTP.",
                "কালেক্টর, অ্যাডমিন বা পার্টনার অ্যাকাউন্ট অনুমোদিতভাবে নির্ধারিত হতে হবে।",
            ));
        }
    }

    let mut tx = state.pool.begin().await?;

    let recent_otp: Option<Uuid> = sqlx::query_scalar(
        r#"
        SELECT id
        FROM otp_codes
        WHERE phone = $1
          AND created_at > NOW() - INTERVAL '30 seconds'
        LIMIT 1
        "#,
    )
    .bind(&phone)
    .fetch_optional(&mut *tx)
    .await?;

    if recent_otp.is_some() {
        return Err(AppError::too_many_requests(
            "Please wait 30 seconds before requesting another OTP.",
            "নতুন ওটিপি চাইতে অনুগ্রহ করে ৩০ সেকেন্ড অপেক্ষা করুন।",
        ));
    }

    sqlx::query(
        "UPDATE otp_codes SET consumed_at = NOW() WHERE phone = $1 AND consumed_at IS NULL",
    )
    .bind(&phone)
    .execute(&mut *tx)
    .await?;

    sqlx::query("DELETE FROM otp_codes WHERE expires_at < NOW() - INTERVAL '1 day'")
        .execute(&mut *tx)
        .await?;

    let otp = generate_otp_code();
    let otp_hash = hmac_hash_hex(&state.auth_secret, &format!("{phone}:{otp}"));
    let expires_at = Utc::now() + Duration::seconds(state.otp_ttl_seconds);

    sqlx::query(
        r#"
        INSERT INTO otp_codes (phone, otp_hash, pending_full_name, pending_ward_id, pending_role, expires_at)
        VALUES ($1, $2, $3, $4, 'citizen', $5)
        "#,
    )
    .bind(&phone)
    .bind(&otp_hash)
    .bind(&pending_full_name)
    .bind(payload.ward_id)
    .bind(expires_at)
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;
    tracing::info!(
        phone = %crate::db::mask_phone(&phone),
        "issued dev-only HMAC-hashed OTP challenge"
    );

    Ok((
        StatusCode::OK,
        Json(OtpLoginResponse {
            phone,
            expires_in_seconds: state.otp_ttl_seconds,
            message: "OTP challenge generated.",
            message_bn: "আপনার মোবাইলে ৬ সংখ্যার যাচাইকরণ কোড পাঠানো হয়েছে।",
            otp_preview: state.otp_dev_mode.then_some(otp),
        }),
    ))
}

struct VerifiedSessionInput<'a> {
    phone: &'a str,
    full_name: Option<String>,
    ward_id: Option<i16>,
    ip: &'a str,
    audit_action: &'a str,
    email: Option<&'a str>,
}

/// Atomically create/update verified citizen/existing user record (never changing existing roles),
/// link existing pre-provisioned vehicle/partner rows for staff roles only, issue hashed Bearer session,
/// and write an audit trail record.
async fn create_verified_user_session(
    state: &AppState,
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    input: VerifiedSessionInput<'_>,
) -> Result<OtpVerifyResponse, AppError> {
    let safe_ward_id = input.ward_id.filter(|&w| w > 0);
    if let Some(w) = safe_ward_id {
        ensure_ward_exists(&state.pool, w).await?;
    }

    let existing_role: Option<String> =
        sqlx::query_scalar("SELECT role FROM users WHERE phone = $1 AND anonymized_at IS NULL")
            .bind(input.phone)
            .fetch_optional(&mut **tx)
            .await?;

    // First-admin bootstrap: allowed ONLY if ADMIN_BOOTSTRAP_PHONES contains this verified phone
    // AND no active verified admin exists yet in the database.
    let mut bootstrap_granted = false;
    let initial_insert_role = if state
        .admin_bootstrap_phones
        .iter()
        .any(|p| p == input.phone)
    {
        let admin_exists: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM users WHERE role = 'admin' AND is_verified = TRUE AND anonymized_at IS NULL)",
        )
        .fetch_one(&mut **tx)
        .await?;

        if !admin_exists {
            bootstrap_granted = true;
            Role::Admin.as_str()
        } else {
            Role::Citizen.as_str()
        }
    } else {
        Role::Citizen.as_str()
    };

    let clean_name = input.full_name.unwrap_or_default();

    // ON CONFLICT never modifies `users.role`: login cannot grant or escalate roles.
    let user = if existing_role.is_some() {
        sqlx::query_as::<_, UserRecord>(
            r#"
            UPDATE users
            SET full_name = CASE WHEN $2 <> '' THEN $2 ELSE users.full_name END,
                ward_id = COALESCE($3, users.ward_id),
                email = COALESCE($4, users.email),
                is_verified = TRUE,
                updated_at = NOW()
            WHERE phone = $1 AND anonymized_at IS NULL
            RETURNING id, phone, full_name, role, ward_id, is_verified, created_at
            "#,
        )
        .bind(input.phone)
        .bind(&clean_name)
        .bind(safe_ward_id)
        .bind(input.email)
        .fetch_one(&mut **tx)
        .await?
    } else {
        sqlx::query_as::<_, UserRecord>(
            r#"
            INSERT INTO users (phone, full_name, role, ward_id, email, is_verified)
            VALUES ($1, $2, $3, $4, $5, TRUE)
            RETURNING id, phone, full_name, role, ward_id, is_verified, created_at
            "#,
        )
        .bind(input.phone)
        .bind(&clean_name)
        .bind(initial_insert_role)
        .bind(safe_ward_id)
        .bind(input.email)
        .fetch_one(&mut **tx)
        .await?
    };

    if bootstrap_granted {
        record_audit_log(
            &mut **tx,
            Some(user.id),
            Some(user.role.as_str()),
            "admin_bootstrap_granted",
            Some("user"),
            Some(user.id),
            Some(input.ip),
            serde_json::json!({ "masked_phone": mask_phone(input.phone) }),
        )
        .await?;
    }

    // Link pre-provisioned fleet/partner rows ONLY if user already holds that staff role.
    let vehicle_id: Option<Uuid> = if user.role == Role::Collector.as_str() {
        let linked: Option<Uuid> =
            sqlx::query_scalar("SELECT id FROM collector_vehicles WHERE user_id = $1 LIMIT 1")
                .bind(user.id)
                .fetch_optional(&mut **tx)
                .await?;

        if linked.is_some() {
            linked
        } else {
            sqlx::query_scalar(
                "UPDATE collector_vehicles SET user_id = $1, updated_at = NOW() WHERE driver_phone = $2 AND user_id IS NULL RETURNING id",
            )
            .bind(user.id)
            .bind(input.phone)
            .fetch_optional(&mut **tx)
            .await?
        }
    } else {
        None
    };

    #[derive(sqlx::FromRow)]
    struct LinkedPartner {
        id: Uuid,
        organization_name: String,
    }

    let partner: Option<LinkedPartner> = if user.role == Role::Partner.as_str() {
        let linked = sqlx::query_as::<_, LinkedPartner>(
            "SELECT id, organization_name FROM partners WHERE user_id = $1 LIMIT 1",
        )
        .bind(user.id)
        .fetch_optional(&mut **tx)
        .await?;

        if linked.is_some() {
            linked
        } else {
            sqlx::query_as::<_, LinkedPartner>(
                "UPDATE partners SET user_id = $1 WHERE contact_phone = $2 AND user_id IS NULL RETURNING id, organization_name",
            )
            .bind(user.id)
            .bind(input.phone)
            .fetch_optional(&mut **tx)
            .await?
        }
    } else {
        None
    };

    let token = generate_session_token();
    let token_hash = hmac_hash_hex(&state.auth_secret, &token);
    let expires_at = Utc::now() + Duration::seconds(state.session_ttl_seconds);

    sqlx::query("DELETE FROM auth_sessions WHERE expires_at < NOW()")
        .execute(&mut **tx)
        .await?;

    sqlx::query(
        r#"
        INSERT INTO auth_sessions (user_id, token_hash, expires_at)
        VALUES ($1, $2, $3)
        "#,
    )
    .bind(user.id)
    .bind(&token_hash)
    .bind(expires_at)
    .execute(&mut **tx)
    .await?;

    record_audit_log(
        &mut **tx,
        Some(user.id),
        Some(user.role.as_str()),
        input.audit_action,
        Some("user"),
        Some(user.id),
        Some(input.ip),
        serde_json::json!({ "masked_phone": mask_phone(input.phone) }),
    )
    .await?;

    Ok(OtpVerifyResponse {
        access_token: token.clone(),
        token: Some(token),
        token_type: "Bearer",
        expires_in_seconds: state.session_ttl_seconds,
        profile: AuthenticatedProfile {
            user,
            vehicle_id,
            partner_id: partner.as_ref().map(|p| p.id),
            partner_name: partner.map(|p| p.organization_name),
        },
    })
}

async fn resolve_verified_identity(
    state: &AppState,
    claims: &FirebaseClaims,
    payload: &PhoneLoginRequest,
    require_phone_provider: bool,
) -> Result<(String, Option<String>), AppError> {
    let provider = claims.sign_in_provider();

    if require_phone_provider && provider != Some("phone") {
        return Err(AppError::unauthorized(
            "Phone sign-in provider is required for this endpoint.",
            "এই লগইনের জন্য যাচাইকৃত মোবাইল ফোন প্রমাণীকরণ প্রয়োজন।",
        ));
    }

    match provider {
        Some("phone") => {
            let raw_phone = claims.extract_phone_number().ok_or_else(|| {
                AppError::unauthorized(
                    "Verified token is missing phone_number claim.",
                    "যাচাইকৃত টোকেনে মোবাইল নম্বর পাওয়া যায়নি।",
                )
            })?;
            let phone = normalize_bd_phone(&raw_phone)?;

            // If client supplied a phone string, ensure it never overrides or disagrees with the claim.
            if let Some(ref client_phone) = payload.phone {
                let trimmed = client_phone.trim();
                if !trimmed.is_empty() {
                    let normalized_client = normalize_bd_phone(trimmed)?;
                    if normalized_client != phone {
                        return Err(AppError::forbidden(
                            "Provided phone does not match verified Firebase phone claim.",
                            "প্রদত্ত মোবাইল নম্বর যাচাইকৃত ফায়ারবেস নম্বরের সাথে মিলছে না।",
                        ));
                    }
                }
            }

            let verified_email = claims
                .email
                .as_deref()
                .filter(|_| claims.email_verified == Some(true))
                .map(|e| e.trim().to_ascii_lowercase())
                .filter(|e| !e.is_empty());

            Ok((phone, verified_email))
        }
        Some("google.com") => {
            if claims.email_verified != Some(true) {
                return Err(AppError::unauthorized(
                    "Google account email is not verified.",
                    "আপনার Google অ্যাকাউন্টের ইমেইল যাচাইকৃত নয়।",
                ));
            }
            let email = claims
                .email
                .as_deref()
                .map(|e| e.trim().to_ascii_lowercase())
                .filter(|e| !e.is_empty())
                .ok_or_else(|| {
                    AppError::unauthorized(
                        "Google token is missing verified email claim.",
                        "Google টোকেনে যাচাইকৃত ইমেইল পাওয়া যায়নি।",
                    )
                })?;

            // Never accept client-supplied phone numbers with a Google token.
            if payload
                .phone
                .as_deref()
                .is_some_and(|p| !p.trim().is_empty())
            {
                return Err(AppError::forbidden(
                    "Phone numbers cannot be claimed using a Google token; verify your phone via Firebase Phone Auth.",
                    "Google টোকেন দিয়ে মোবাইল নম্বর দাবি করা যাবে না; অনুগ্রহ করে মোবাইল OTP যাচাই করুন।",
                ));
            }

            if let Some(linked_phone) = claims.extract_phone_number() {
                let phone = normalize_bd_phone(&linked_phone)?;
                return Ok((phone, Some(email)));
            }

            // Look up existing verified account by verified email only (never creates unverified-phone rows).
            let existing_phone: Option<String> = sqlx::query_scalar(
                "SELECT phone FROM users WHERE LOWER(email) = $1 AND is_verified = TRUE AND anonymized_at IS NULL LIMIT 1",
            )
            .bind(&email)
            .fetch_optional(&state.pool)
            .await?;

            let phone = existing_phone.ok_or_else(|| {
                AppError::forbidden(
                    "No verified Clean Savar profile linked to this Google email. Please verify your phone number via Firebase Phone Auth.",
                    "এই Google ইমেইলের সাথে নিবন্ধিত মোবাইল নম্বর পাওয়া যায়নি। প্রথমে মোবাইল নম্বর যাচাই করে লগইন করুন।",
                )
            })?;

            Ok((phone, Some(email)))
        }
        _ => Err(AppError::unauthorized(
            "Unsupported Firebase authentication provider.",
            "অসমর্থিত ফায়ারবেস প্রমাণীকরণ মাধ্যম।",
        )),
    }
}

/// `POST /api/v1/auth/phone-login`
/// Strictly verifies a Firebase Phone Auth RS256 ID token and extracts identity from verified claims only.
#[utoipa::path(
    post,
    path = "/api/v1/auth/phone-login",
    tag = "Auth",
    request_body = PhoneLoginRequest,
    responses(
        (status = 200, description = "Firebase phone ID token verified and session issued", body = OtpVerifyResponse),
        (status = 401, description = "Invalid or expired Firebase token", body = ErrorBody),
        (status = 403, description = "Forbidden or unverified identity", body = ErrorBody),
        (status = 429, description = "Rate limit exceeded", body = ErrorBody)
    )
)]
pub async fn phone_login(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<PhoneLoginRequest>,
) -> Result<Json<OtpVerifyResponse>, AppError> {
    login_with_firebase_inner(&state, &headers, payload, true).await
}

/// `POST /api/v1/auth/firebase-login`
/// Verifies a Firebase RS256 ID token (Phone Auth or verified-email Google Sign-In via Firebase).
#[utoipa::path(
    post,
    path = "/api/v1/auth/firebase-login",
    tag = "Auth",
    request_body = FirebaseLoginRequest,
    responses(
        (status = 200, description = "Firebase token verified and session issued", body = OtpVerifyResponse),
        (status = 401, description = "Invalid or expired Firebase token", body = ErrorBody),
        (status = 403, description = "Forbidden or unverified phone claim", body = ErrorBody),
        (status = 429, description = "Rate limit exceeded", body = ErrorBody)
    )
)]
pub async fn firebase_login(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<FirebaseLoginRequest>,
) -> Result<Json<OtpVerifyResponse>, AppError> {
    login_with_firebase_inner(&state, &headers, payload, false).await
}

async fn login_with_firebase_inner(
    state: &AppState,
    headers: &HeaderMap,
    payload: PhoneLoginRequest,
    require_phone_provider: bool,
) -> Result<Json<OtpVerifyResponse>, AppError> {
    let ip = require_client_ip(headers)?;
    state
        .rate_limiter
        .check("phone_login_global", 400, 900)
        .await?;
    state
        .rate_limiter
        .check(&format!("phone_login_ip:{ip}"), 40, 900)
        .await?;
    if let Some(dev) = extract_device_bucket(headers) {
        state
            .rate_limiter
            .check(&format!("phone_login_dev:{dev}"), 20, 900)
            .await?;
    }

    let id_token = payload
        .id_token
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            AppError::validation(
                "Firebase ID token is required.",
                "ফায়ারবেস আইডি টোকেন প্রদান করুন।",
            )
        })?;

    let claims = state
        .firebase_verifier
        .verify_id_token(id_token, state.otp_dev_mode)
        .await?;

    let (phone, verified_email) =
        resolve_verified_identity(state, &claims, &payload, require_phone_provider).await?;

    state
        .rate_limiter
        .check(&format!("phone_login_phone:{phone}"), 20, 900)
        .await?;

    let clean_name = payload
        .full_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| claims.name.filter(|n| !n.trim().is_empty()))
        .unwrap_or_else(|| "নাগরিক".to_string());

    if clean_name.chars().count() > 120 {
        return Err(AppError::validation(
            "Name cannot exceed 120 characters.",
            "নাম ১২০ অক্ষরের বেশি হওয়া যাবে না।",
        ));
    }

    let safe_ward_id = payload.ward_id.filter(|&w| w > 0);
    let mut tx = state.pool.begin().await?;

    let response = create_verified_user_session(
        state,
        &mut tx,
        VerifiedSessionInput {
            phone: &phone,
            full_name: Some(clean_name),
            ward_id: safe_ward_id,
            ip: &ip,
            audit_action: "firebase_verified_login",
            email: verified_email.as_deref(),
        },
    )
    .await?;

    tx.commit().await?;

    tracing::info!(
        phone = %crate::db::mask_phone(&phone),
        sub = %claims.sub,
        "Firebase ID token verified and session issued"
    );

    Ok(Json(response))
}

/// `POST /api/v1/auth/otp-verify`
/// Verifies either a Firebase `id_token` or (in dev mode only) an HMAC SMS OTP challenge.
#[utoipa::path(
    post,
    path = "/api/v1/auth/otp-verify",
    tag = "Auth",
    request_body = OtpVerifyRequest,
    responses(
        (status = 200, description = "OTP or Firebase token verified and bearer token issued", body = OtpVerifyResponse),
        (status = 401, description = "Invalid or expired OTP/token", body = ErrorBody),
        (status = 403, description = "Disabled in production", body = ErrorBody),
        (status = 429, description = "Too many OTP attempts", body = ErrorBody)
    )
)]
pub async fn verify_otp(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<OtpVerifyRequest>,
) -> Result<Json<OtpVerifyResponse>, AppError> {
    if let Some(id_token) = payload.id_token.filter(|t| !t.trim().is_empty()) {
        return login_with_firebase_inner(
            &state,
            &headers,
            FirebaseLoginRequest {
                id_token: Some(id_token),
                access_token: None,
                phone: payload.phone,
                full_name: payload.full_name,
                ward_id: payload.ward_id.filter(|&w| w > 0),
                role: None,
            },
            false,
        )
        .await;
    }

    let ip = require_client_ip(&headers)?;
    state
        .rate_limiter
        .check("otp_verify_global", 200, 900)
        .await?;
    state
        .rate_limiter
        .check(&format!("otp_verify_ip:{ip}"), 30, 900)
        .await?;

    if state.is_production || !state.otp_dev_mode {
        return Err(AppError::forbidden(
            "Passwordless SMS OTP verification is disabled; authenticate with Firebase Phone Auth.",
            "সরাসরি এসএমএস ওটিপি যাচাই বন্ধ আছে; অনুগ্রহ করে ফায়ারবেস ফোন যাচাই ব্যবহার করুন।",
        ));
    }

    let raw_phone = payload
        .phone
        .as_deref()
        .ok_or_else(|| AppError::validation("Phone number is required.", "মোবাইল নম্বর প্রদান করুন।"))?;
    let phone = normalize_bd_phone(raw_phone)?;
    state
        .rate_limiter
        .check(&format!("otp_verify_phone:{phone}"), 10, 900)
        .await?;

    let raw_otp = payload
        .otp
        .as_deref()
        .ok_or_else(|| AppError::validation("OTP is required.", "ওটিপি প্রদান করুন।"))?;
    let otp_input = raw_otp.trim();
    if otp_input.len() != 6 || !otp_input.chars().all(|c| c.is_ascii_digit()) {
        return Err(AppError::validation(
            "OTP must be a 6-digit numeric code.",
            "৬ সংখ্যার সঠিক ওটিপি কোড দিন।",
        ));
    }

    let mut tx = state.pool.begin().await?;

    #[derive(sqlx::FromRow)]
    struct OtpRow {
        id: Uuid,
        otp_hash: String,
        pending_full_name: Option<String>,
        pending_ward_id: Option<i16>,
        attempts: i16,
    }

    let otp_row = sqlx::query_as::<_, OtpRow>(
        r#"
        SELECT id, otp_hash, pending_full_name, pending_ward_id, attempts
        FROM otp_codes
        WHERE phone = $1
          AND consumed_at IS NULL
          AND expires_at > NOW()
        ORDER BY created_at DESC
        LIMIT 1
        FOR UPDATE
        "#,
    )
    .bind(&phone)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| {
        AppError::unauthorized(
            "No active OTP found or OTP expired.",
            "সক্রিয় ওটিপি পাওয়া যায়নি বা মেয়াদ শেষ হয়েছে। নতুন ওটিপি নিন।",
        )
    })?;

    if otp_row.attempts >= 5 {
        sqlx::query("UPDATE otp_codes SET consumed_at = NOW() WHERE id = $1")
            .bind(otp_row.id)
            .execute(&mut *tx)
            .await?;
        record_audit_log(
            &mut *tx,
            None,
            None,
            "otp_lockout",
            Some("otp_code"),
            Some(otp_row.id),
            Some(&ip),
            serde_json::json!({ "masked_phone": mask_phone(&phone) }),
        )
        .await?;
        tx.commit().await?;
        return Err(AppError::too_many_requests(
            "Too many incorrect OTP attempts. Request a new OTP.",
            "অনেকবার ভুল ওটিপি দেওয়া হয়েছে। অনুগ্রহ করে নতুন ওটিপি নিন।",
        ));
    }

    let expected_hash = hmac_hash_hex(&state.auth_secret, &format!("{phone}:{otp_input}"));
    if !constant_time_eq(&otp_row.otp_hash, &expected_hash) {
        sqlx::query("UPDATE otp_codes SET attempts = attempts + 1 WHERE id = $1")
            .bind(otp_row.id)
            .execute(&mut *tx)
            .await?;
        record_audit_log(
            &mut *tx,
            None,
            None,
            "otp_failed",
            Some("otp_code"),
            Some(otp_row.id),
            Some(&ip),
            serde_json::json!({
                "masked_phone": mask_phone(&phone),
                "attempt": otp_row.attempts + 1,
            }),
        )
        .await?;
        tx.commit().await?;
        return Err(AppError::unauthorized(
            "Verification code does not match.",
            "প্রদত্ত ওটিপি কোডটি সঠিক নয়।",
        ));
    }

    sqlx::query("UPDATE otp_codes SET consumed_at = NOW() WHERE id = $1")
        .bind(otp_row.id)
        .execute(&mut *tx)
        .await?;

    let response = create_verified_user_session(
        &state,
        &mut tx,
        VerifiedSessionInput {
            phone: &phone,
            full_name: otp_row.pending_full_name,
            ward_id: otp_row.pending_ward_id,
            ip: &ip,
            audit_action: "otp_verified",
            email: None,
        },
    )
    .await?;

    tx.commit().await?;

    Ok(Json(response))
}

/// `GET /api/v1/admin/users` (Admin only)
#[utoipa::path(
    get,
    path = "/api/v1/admin/users",
    tag = "Admin",
    security(("bearerAuth" = [])),
    params(AdminListUsersQuery),
    responses(
        (status = 200, description = "Paginated users list", body = Vec<AdminUserRecord>),
        (status = 403, description = "Admin access required", body = ErrorBody)
    )
)]
pub async fn list_admin_users(
    AdminUser(_admin): AdminUser,
    State(state): State<AppState>,
    Query(query): Query<AdminListUsersQuery>,
) -> Result<Json<Vec<AdminUserRecord>>, AppError> {
    let role_filter = match query
        .role
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "all")
    {
        Some(raw) => {
            let role = Role::from_db_str(raw)?;
            Some(role.as_str().to_string())
        }
        None => None,
    };

    let search = query
        .q
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| format!("%{}%", escape_ilike_pattern(s)));

    let limit = query.limit.unwrap_or(50).clamp(1, 100);
    let page = query.page.unwrap_or(1).max(1);
    let offset = (page - 1) * limit;

    let rows = sqlx::query_as::<_, AdminUserRecord>(
        r#"
        SELECT id, phone, full_name, email, role, ward_id, is_verified, created_at, updated_at
        FROM users
        WHERE anonymized_at IS NULL
          AND ($1::TEXT IS NULL OR role = $1)
          AND (
              $2::TEXT IS NULL
              OR full_name ILIKE $2 ESCAPE '\'
              OR phone ILIKE $2 ESCAPE '\'
              OR COALESCE(email, '') ILIKE $2 ESCAPE '\'
          )
        ORDER BY created_at DESC
        LIMIT $3 OFFSET $4
        "#,
    )
    .bind(role_filter)
    .bind(search)
    .bind(limit)
    .bind(offset)
    .fetch_all(&state.pool)
    .await?;

    Ok(Json(rows))
}

/// `POST /api/v1/admin/users` (Admin only)
/// Audited staff/user provisioning endpoint. Only admins can assign `collector`, `partner`, or `admin`
/// roles, link a vehicle/partner explicitly, and invalidate active sessions when a role changes.
#[utoipa::path(
    post,
    path = "/api/v1/admin/users",
    tag = "Admin",
    security(("bearerAuth" = [])),
    request_body = AdminProvisionUserRequest,
    responses(
        (status = 200, description = "User provisioned or role updated", body = AdminUserRecord),
        (status = 400, description = "Validation error", body = ErrorBody),
        (status = 403, description = "Admin access required", body = ErrorBody)
    )
)]
pub async fn provision_admin_user(
    AdminUser(admin): AdminUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<AdminProvisionUserRequest>,
) -> Result<Json<AdminUserRecord>, AppError> {
    let ip = extract_client_ip(&headers);
    let phone = normalize_bd_phone(&payload.phone)?;

    let full_name = payload.full_name.trim();
    if full_name.chars().count() < 2 || full_name.chars().count() > 120 {
        return Err(AppError::validation(
            "Full name must be 2–120 characters.",
            "পূর্ণ নাম ২ থেকে ১২০ অক্ষরের মধ্যে হতে হবে।",
        ));
    }

    let target_role = Role::from_db_str(&payload.role)?;
    if let Some(ward_id) = payload.ward_id {
        ensure_ward_exists(&state.pool, ward_id).await?;
    }

    let clean_email = payload
        .email
        .as_deref()
        .map(|e| e.trim().to_ascii_lowercase())
        .filter(|e| !e.is_empty());

    let mut tx = state.pool.begin().await?;

    let existing_role: Option<String> = sqlx::query_scalar(
        "SELECT role FROM users WHERE phone = $1 AND anonymized_at IS NULL FOR UPDATE",
    )
    .bind(&phone)
    .fetch_optional(&mut *tx)
    .await?;

    let user = sqlx::query_as::<_, AdminUserRecord>(
        r#"
        INSERT INTO users (phone, full_name, email, role, ward_id, is_verified)
        VALUES ($1, $2, $3, $4, $5, TRUE)
        ON CONFLICT (phone) DO UPDATE
        SET full_name = EXCLUDED.full_name,
            email = COALESCE(EXCLUDED.email, users.email),
            role = EXCLUDED.role,
            ward_id = COALESCE(EXCLUDED.ward_id, users.ward_id),
            is_verified = TRUE,
            updated_at = NOW()
        RETURNING id, phone, full_name, email, role, ward_id, is_verified, created_at, updated_at
        "#,
    )
    .bind(&phone)
    .bind(full_name)
    .bind(&clean_email)
    .bind(target_role.as_str())
    .bind(payload.ward_id)
    .fetch_one(&mut *tx)
    .await?;

    let role_changed = existing_role.as_deref() != Some(target_role.as_str());
    if role_changed {
        sqlx::query(
            "UPDATE auth_sessions SET revoked_at = NOW() WHERE user_id = $1 AND revoked_at IS NULL",
        )
        .bind(user.id)
        .execute(&mut *tx)
        .await?;
    }

    if let Some(vid) = payload.vehicle_id {
        if target_role != Role::Collector {
            return Err(AppError::validation(
                "vehicle_id can only be linked to a collector account.",
                "গাড়ি কেবল কালেক্টর অ্যাকাউন্টের সাথে যুক্ত করা যাবে।",
            ));
        }
        let updated = sqlx::query(
            "UPDATE collector_vehicles SET user_id = $1, driver_phone = $2, updated_at = NOW() WHERE id = $3",
        )
        .bind(user.id)
        .bind(&phone)
        .bind(vid)
        .execute(&mut *tx)
        .await?;
        if updated.rows_affected() == 0 {
            return Err(AppError::not_found(
                "Vehicle not found.",
                "নির্বাচিত গাড়িটি পাওয়া যায়নি।",
            ));
        }
    }

    if let Some(pid) = payload.partner_id {
        if target_role != Role::Partner {
            return Err(AppError::validation(
                "partner_id can only be linked to a partner account.",
                "প্রতিষ্ঠান কেবল পার্টনার অ্যাকাউন্টের সাথে যুক্ত করা যাবে।",
            ));
        }
        let updated =
            sqlx::query("UPDATE partners SET user_id = $1, contact_phone = $2 WHERE id = $3")
                .bind(user.id)
                .bind(&phone)
                .bind(pid)
                .execute(&mut *tx)
                .await?;
        if updated.rows_affected() == 0 {
            return Err(AppError::not_found(
                "Partner organization not found.",
                "রিসাইক্লিং প্রতিষ্ঠানটি পাওয়া যায়নি।",
            ));
        }
    }

    record_audit_log(
        &mut *tx,
        Some(admin.user_id),
        Some(admin.role.as_str()),
        "admin_user_provisioned",
        Some("user"),
        Some(user.id),
        Some(&ip),
        serde_json::json!({
            "masked_phone": mask_phone(&phone),
            "previous_role": existing_role,
            "new_role": user.role,
            "sessions_revoked": role_changed,
            "vehicle_id": payload.vehicle_id,
            "partner_id": payload.partner_id,
        }),
    )
    .await?;

    tx.commit().await?;

    Ok(Json(user))
}

/// `GET /api/v1/auth/me`
#[utoipa::path(
    get,
    path = "/api/v1/auth/me",
    tag = "Auth",
    security(("bearerAuth" = [])),
    responses(
        (status = 200, description = "Authenticated user profile", body = AuthenticatedProfile),
        (status = 401, description = "Unauthorized", body = ErrorBody)
    )
)]
pub async fn me(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<AuthenticatedProfile>, AppError> {
    let auth_user = require_auth(&state, &headers).await?;

    let user = sqlx::query_as::<_, UserRecord>(
        "SELECT id, phone, full_name, role, ward_id, is_verified, created_at FROM users WHERE id = $1",
    )
    .bind(auth_user.user_id)
    .fetch_one(&state.pool)
    .await?;

    Ok(Json(AuthenticatedProfile {
        user,
        vehicle_id: auth_user.vehicle_id,
        partner_id: auth_user.partner_id,
        partner_name: auth_user.partner_name,
    }))
}

/// `POST /api/v1/auth/logout`
#[utoipa::path(
    post,
    path = "/api/v1/auth/logout",
    tag = "Auth",
    security(("bearerAuth" = [])),
    responses(
        (status = 204, description = "Session revoked"),
        (status = 401, description = "Unauthorized", body = ErrorBody)
    )
)]
pub async fn logout(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<StatusCode, AppError> {
    let auth_user = require_auth(&state, &headers).await?;
    let ip = extract_client_ip(&headers);

    sqlx::query("UPDATE auth_sessions SET revoked_at = NOW() WHERE token_hash = $1")
        .bind(&auth_user.token_hash)
        .execute(&state.pool)
        .await?;

    record_audit_log(
        &state.pool,
        Some(auth_user.user_id),
        Some(auth_user.role.as_str()),
        "session_logout",
        Some("user"),
        Some(auth_user.user_id),
        Some(&ip),
        serde_json::json!({}),
    )
    .await?;

    Ok(StatusCode::NO_CONTENT)
}

/// `POST /api/v1/auth/erase`
#[utoipa::path(
    post,
    path = "/api/v1/auth/erase",
    tag = "Auth",
    security(("bearerAuth" = [])),
    responses(
        (status = 200, description = "Account anonymized and active sessions revoked", body = AccountEraseResponse),
        (status = 403, description = "Forbidden for admin self-erasure", body = ErrorBody)
    )
)]
pub async fn erase_account(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<AccountEraseResponse>, AppError> {
    let auth_user = require_auth(&state, &headers).await?;
    if auth_user.role == Role::Admin {
        return Err(AppError::forbidden(
            "Administrator accounts cannot self-erase directly.",
            "অ্যাডমিন অ্যাকাউন্ট সরাসরি মুছে ফেলা যাবে না; আগে দায়িত্ব হস্তান্তর করুন।",
        ));
    }

    let ip = extract_client_ip(&headers);
    let mut tx = state.pool.begin().await?;

    sqlx::query(
        "UPDATE collector_vehicles SET user_id = NULL, updated_at = NOW() WHERE user_id = $1",
    )
    .bind(auth_user.user_id)
    .execute(&mut *tx)
    .await?;
    sqlx::query("UPDATE partners SET user_id = NULL WHERE user_id = $1")
        .bind(auth_user.user_id)
        .execute(&mut *tx)
        .await?;

    let anonymized_pickups = sqlx::query(
        r#"
        UPDATE pickup_requests
        SET citizen_name = 'Anonymous',
            citizen_phone = '00000-000000',
            address_line = 'Anonymized',
            landmark = '',
            notes = '',
            location = w.centroid,
            anonymized_at = NOW(),
            updated_at = NOW()
        FROM wards w
        WHERE w.id = pickup_requests.ward_id
          AND pickup_requests.user_id = $1
          AND pickup_requests.anonymized_at IS NULL
        "#,
    )
    .bind(auth_user.user_id)
    .execute(&mut *tx)
    .await?
    .rows_affected();

    let pending_report_photos: Vec<serde_json::Value> = sqlx::query_scalar(
        r#"
        SELECT photo_urls
        FROM dump_reports
        WHERE user_id = $1
          AND anonymized_at IS NULL
        "#,
    )
    .bind(auth_user.user_id)
    .fetch_all(&mut *tx)
    .await?;

    let anonymized_reports = sqlx::query(
        r#"
        UPDATE dump_reports
        SET reporter_name = '',
            reporter_phone = '00000-000000',
            photo_urls = '[]'::jsonb,
            location = w.centroid,
            anonymized_at = NOW(),
            updated_at = NOW()
        FROM wards w
        WHERE w.id = dump_reports.ward_id
          AND dump_reports.user_id = $1
          AND dump_reports.anonymized_at IS NULL
        "#,
    )
    .bind(auth_user.user_id)
    .execute(&mut *tx)
    .await?
    .rows_affected();

    sqlx::query("DELETE FROM notifications WHERE user_id = $1")
        .bind(auth_user.user_id)
        .execute(&mut *tx)
        .await?;

    sqlx::query("DELETE FROM otp_codes WHERE phone = $1")
        .bind(&auth_user.phone)
        .execute(&mut *tx)
        .await?;

    sqlx::query(
        "UPDATE auth_sessions SET revoked_at = NOW() WHERE user_id = $1 AND revoked_at IS NULL",
    )
    .bind(auth_user.user_id)
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        r#"
        UPDATE users
        SET phone = LEFT('del-' || REPLACE(id::text, '-', ''), 20),
            full_name = 'মুছে ফেলা ব্যবহারকারী',
            email = NULL,
            is_verified = FALSE,
            anonymized_at = NOW(),
            updated_at = NOW()
        WHERE id = $1
        "#,
    )
    .bind(auth_user.user_id)
    .execute(&mut *tx)
    .await?;

    record_audit_log(
        &mut *tx,
        Some(auth_user.user_id),
        Some(auth_user.role.as_str()),
        "account_erased",
        Some("user"),
        Some(auth_user.user_id),
        Some(&ip),
        serde_json::json!({
            "anonymized_pickups": anonymized_pickups,
            "anonymized_reports": anonymized_reports,
        }),
    )
    .await?;

    tx.commit().await?;

    delete_report_photo_arrays(&state, &pending_report_photos).await;

    Ok(Json(AccountEraseResponse {
        erased_user_id: auth_user.user_id,
        anonymized_pickups,
        anonymized_reports,
        message: "Personal data has been anonymized and active sessions revoked.",
        message_bn: "আপনার ব্যক্তিগত তথ্য নিরাপদভাবে মুছে ফেলা হয়েছে এবং সেশন বাতিল করা হয়েছে।",
    }))
}

async fn delete_report_photo_arrays(state: &AppState, photo_arrays: &[serde_json::Value]) {
    for entry in photo_arrays {
        if let Some(items) = entry.as_array() {
            for item in items {
                if let Some(url) = item.as_str() {
                    if let Some(key) = crate::storage::extract_object_key_from_url(
                        url,
                        &state.public_upload_base_url,
                    ) {
                        if let Err(err) = state.storage.delete_object(&key).await {
                            tracing::warn!(object_key = %key, error = ?err, "failed to delete anonymized report image from storage");
                        }
                    }
                }
            }
        }
    }
}

/// Shared PII retention & storage purge executor used by both the admin endpoint and the
/// background scheduler (`F-20`, `F-12`).
pub async fn execute_retention_purge(
    state: &AppState,
    retention_days: i32,
    ip: Option<&str>,
    actor_user_id: Option<Uuid>,
    actor_role: Option<&str>,
    audit_action: &str,
) -> Result<RetentionPurgeResponse, AppError> {
    let days = retention_days.clamp(30, 3650);

    let expired_photos: Vec<serde_json::Value> = sqlx::query_scalar(
        r#"
        SELECT photo_urls
        FROM dump_reports
        WHERE anonymized_at IS NULL
          AND status IN ('cleared', 'rejected')
          AND COALESCE(retention_until, created_at + make_interval(days => $1)) <= NOW()
        "#,
    )
    .bind(days)
    .fetch_all(&state.pool)
    .await?;

    let _ = sqlx::query(
        r#"
        UPDATE dump_reports
        SET photo_urls = '[]'::jsonb
        WHERE anonymized_at IS NULL
          AND status IN ('cleared', 'rejected')
          AND COALESCE(retention_until, created_at + make_interval(days => $1)) <= NOW()
        "#,
    )
    .bind(days)
    .execute(&state.pool)
    .await?;

    let result = sqlx::query_as::<_, RetentionPurgeResponse>(
        "SELECT purged_otps, purged_sessions, purged_idempotency, anonymized_pickups, anonymized_reports FROM purge_expired_pii($1)",
    )
    .bind(days)
    .fetch_one(&state.pool)
    .await?;

    delete_report_photo_arrays(state, &expired_photos).await;

    record_audit_log(
        &state.pool,
        actor_user_id,
        actor_role,
        audit_action,
        None,
        None,
        ip,
        serde_json::json!({
            "retention_days": days,
            "purged_otps": result.purged_otps,
            "purged_sessions": result.purged_sessions,
            "purged_idempotency": result.purged_idempotency,
            "anonymized_pickups": result.anonymized_pickups,
            "anonymized_reports": result.anonymized_reports,
        }),
    )
    .await?;

    Ok(result)
}

/// Spawn a periodic background worker executing `execute_retention_purge` every `interval_hours`.
pub fn spawn_retention_purge_task(state: AppState, interval_hours: u64) {
    if interval_hours == 0 {
        return;
    }
    let period = std::time::Duration::from_secs(interval_hours.saturating_mul(3600));
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(period);
        // Skip immediate startup tick so worker boot stays fast; first scheduled sweep runs after 1 period.
        ticker.tick().await;
        loop {
            ticker.tick().await;
            match execute_retention_purge(
                &state,
                365,
                None,
                None,
                Some("system_scheduler"),
                "scheduled_retention_purge",
            )
            .await
            {
                Ok(res) => {
                    tracing::info!(
                        purged_otps = res.purged_otps,
                        purged_sessions = res.purged_sessions,
                        anonymized_pickups = res.anonymized_pickups,
                        anonymized_reports = res.anonymized_reports,
                        "Scheduled PII retention purge completed"
                    );
                }
                Err(err) => {
                    tracing::error!(error = ?err, "Scheduled PII retention purge failed");
                }
            }
        }
    });
}

/// `POST /api/v1/admin/retention/purge` (Admin only)
#[utoipa::path(
    post,
    path = "/api/v1/admin/retention/purge",
    tag = "Admin",
    security(("bearerAuth" = [])),
    params(RetentionPurgeQuery),
    responses(
        (status = 200, description = "Expired PII anonymized/purged", body = RetentionPurgeResponse),
        (status = 403, description = "Admin access required", body = ErrorBody)
    )
)]
pub async fn purge_retention(
    AdminUser(admin): AdminUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<RetentionPurgeQuery>,
) -> Result<Json<RetentionPurgeResponse>, AppError> {
    let ip = extract_client_ip(&headers);
    let days = query.retention_days.unwrap_or(365).clamp(30, 3650);
    let result = execute_retention_purge(
        &state,
        days,
        Some(&ip),
        Some(admin.user_id),
        Some(admin.role.as_str()),
        "retention_purge",
    )
    .await?;

    Ok(Json(result))
}
