use std::{env, net::IpAddr};

use crate::{db::normalize_bd_phone, storage::StorageConfig};

const DEV_ONLY_FALLBACK_AUTH_SECRET: &str =
    "clean-savar-local-dev-only-secret-do-not-use-in-prod-2026";

/// Runtime configuration loaded from environment variables.
/// Fails closed if required secrets, database config, or production security settings are missing/insecure.
#[derive(Clone, Debug)]
pub struct AppConfig {
    pub app_env: String,
    pub database_url: String,
    pub db_max_connections: u32,
    pub db_acquire_timeout_secs: u64,
    pub db_statement_timeout_ms: u64,
    pub retention_purge_interval_hours: u64,
    pub bind_addr: String,
    pub upload_dir: String,
    pub public_upload_base_url: String,
    pub storage: StorageConfig,
    pub max_upload_bytes: usize,
    pub cors_allowed_origins: Vec<String>,
    pub trusted_proxy_ips: Vec<IpAddr>,
    pub auth_secret: String,
    pub otp_dev_mode: bool,
    pub otp_ttl_seconds: i64,
    pub session_ttl_seconds: i64,
    pub duplicate_radius_meters: f64,
    pub nearby_default_radius_meters: f64,
    pub admin_bootstrap_phones: Vec<String>,
    pub firebase_project_id: String,
}

impl AppConfig {
    pub fn is_production(&self) -> bool {
        matches!(self.app_env.as_str(), "production" | "prod")
    }

    /// Load configuration safely using a custom secret/environment variable lookup closure.
    pub fn from_lookup<F>(mut lookup: F) -> Result<Self, String>
    where
        F: FnMut(&str) -> Option<String>,
    {
        let app_env = lookup("APP_ENV")
            .unwrap_or_else(|| "development".to_string())
            .trim()
            .to_ascii_lowercase();
        if !matches!(
            app_env.as_str(),
            "development" | "dev" | "test" | "staging" | "production" | "prod"
        ) {
            return Err(format!("Unsupported APP_ENV value: '{app_env}'"));
        }

        let is_production = matches!(app_env.as_str(), "production" | "prod");
        let allow_dev_defaults = parse_bool_val(lookup("ALLOW_INSECURE_DEV_DEFAULTS"), false)?;
        let otp_dev_mode = parse_bool_val(lookup("OTP_DEV_MODE"), false)?;

        if is_production && cfg!(feature = "dev-auth") {
            return Err(
                "Cargo feature 'dev-auth' cannot be active when APP_ENV=production".to_string(),
            );
        }
        if is_production && allow_dev_defaults {
            return Err(
                "ALLOW_INSECURE_DEV_DEFAULTS cannot be enabled when APP_ENV=production".to_string(),
            );
        }
        if is_production && otp_dev_mode {
            return Err("OTP_DEV_MODE cannot be enabled when APP_ENV=production".to_string());
        }

        let database_url = match lookup("DATABASE_URL") {
            Some(val) if !val.trim().is_empty() => {
                let trimmed = val.trim().to_string();
                if is_production && trimmed.to_ascii_lowercase().contains("sslmode=disable") {
                    return Err("DATABASE_URL cannot use sslmode=disable in production".to_string());
                }
                trimmed
            }
            _ if allow_dev_defaults && !is_production => {
                tracing::warn!(
                    "ALLOW_INSECURE_DEV_DEFAULTS=true: falling back to local development DATABASE_URL"
                );
                "postgres://clean_savar:clean_savar_local_only_pw@localhost:5432/clean_savar"
                    .to_string()
            }
            _ => {
                return Err(
                    "DATABASE_URL must be set (or set ALLOW_INSECURE_DEV_DEFAULTS=true for local development)"
                        .to_string(),
                );
            }
        };

        let auth_secret = match lookup("AUTH_SECRET") {
            Some(val)
                if val.trim().len() >= 32
                    && !val.contains("replace_with_")
                    && val.trim() != DEV_ONLY_FALLBACK_AUTH_SECRET =>
            {
                val.trim().to_string()
            }
            Some(_) if !allow_dev_defaults || is_production => {
                return Err(
                    "AUTH_SECRET must be at least 32 characters and not a placeholder or dev-default value"
                        .to_string(),
                );
            }
            _ if allow_dev_defaults && !is_production => {
                tracing::warn!(
                    "ALLOW_INSECURE_DEV_DEFAULTS=true: using ephemeral local development AUTH_SECRET"
                );
                DEV_ONLY_FALLBACK_AUTH_SECRET.to_string()
            }
            _ => {
                return Err("AUTH_SECRET (minimum 32 characters) must be configured".to_string());
            }
        };

        let firebase_project_id = match lookup("FIREBASE_PROJECT_ID")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
        {
            Some(pid) => pid,
            None if !is_production && allow_dev_defaults => "clean-savar".to_string(),
            None => {
                return Err("FIREBASE_PROJECT_ID must be explicitly configured".to_string());
            }
        };

        let bind_addr = lookup("API_BIND_ADDR")
            .or_else(|| lookup("PORT").map(|p| format!("0.0.0.0:{p}")))
            .unwrap_or_else(|| "0.0.0.0:8080".to_string());
        let upload_dir = lookup("UPLOAD_DIR").unwrap_or_else(|| "./uploads".to_string());

        let storage_driver = match lookup("STORAGE_DRIVER")
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty())
        {
            Some(driver) => driver,
            None if !is_production => "local".to_string(),
            None => {
                return Err(
                    "STORAGE_DRIVER must be explicitly configured ('supabase' or 's3') in production"
                        .to_string(),
                );
            }
        };

        if is_production && storage_driver == "local" {
            return Err(
                "STORAGE_DRIVER=local is disallowed in production because container/instance filesystems are ephemeral; configure 'supabase' or 's3'"
                    .to_string(),
            );
        }

        let supabase_url = lookup("SUPABASE_URL")
            .map(|s| s.trim().trim_end_matches('/').to_string())
            .filter(|s| !s.is_empty());
        let supabase_bucket = lookup("SUPABASE_STORAGE_BUCKET")
            .map(|s| s.trim().trim_matches('/').to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "reports".to_string());

        let public_upload_base_url = match lookup("PUBLIC_UPLOAD_BASE_URL")
            .map(|s| s.trim().trim_end_matches('/').to_string())
            .filter(|s| !s.is_empty())
        {
            Some(url) => {
                if is_production && !url.starts_with("https://") && !url.starts_with("/uploads") {
                    return Err(
                        "PUBLIC_UPLOAD_BASE_URL must use https:// (or relative /uploads) in production"
                            .to_string(),
                    );
                }
                if is_production && (url.contains("localhost") || url.contains("127.0.0.1")) {
                    return Err(
                        "PUBLIC_UPLOAD_BASE_URL cannot reference localhost/127.0.0.1 in production"
                            .to_string(),
                    );
                }
                url
            }
            None if storage_driver == "supabase" => {
                let sb_url = supabase_url.clone().ok_or_else(|| {
                    "SUPABASE_URL must be set when STORAGE_DRIVER=supabase".to_string()
                })?;
                format!("{sb_url}/storage/v1/object/public/{supabase_bucket}")
            }
            None if !is_production => "http://localhost:8080/uploads".to_string(),
            None => {
                return Err(
                    "PUBLIC_UPLOAD_BASE_URL must be explicitly configured in production"
                        .to_string(),
                );
            }
        };

        let storage = match storage_driver.as_str() {
            "local" => StorageConfig::Local {
                upload_dir: upload_dir.clone(),
                public_upload_base_url: public_upload_base_url.clone(),
            },
            "supabase" => {
                let base_url = supabase_url.ok_or_else(|| {
                    "SUPABASE_URL must be set when STORAGE_DRIVER=supabase".to_string()
                })?;
                if is_production && !base_url.starts_with("https://") {
                    return Err("SUPABASE_URL must use https:// in production".to_string());
                }
                let service_role_key = lookup("SUPABASE_SERVICE_ROLE_KEY")
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty() && !s.contains("replace_with_"))
                    .ok_or_else(|| {
                        "SUPABASE_SERVICE_ROLE_KEY must be configured when STORAGE_DRIVER=supabase"
                            .to_string()
                    })?;
                StorageConfig::Supabase {
                    base_url,
                    service_role_key,
                    bucket: supabase_bucket,
                    public_upload_base_url: public_upload_base_url.clone(),
                }
            }
            "s3" => {
                let endpoint = lookup("S3_ENDPOINT")
                    .map(|s| s.trim().trim_end_matches('/').to_string())
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| "S3_ENDPOINT must be set when STORAGE_DRIVER=s3".to_string())?;
                if is_production && !endpoint.starts_with("https://") {
                    return Err("S3_ENDPOINT must use https:// in production".to_string());
                }
                let bucket = lookup("S3_BUCKET")
                    .map(|s| s.trim().trim_matches('/').to_string())
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| "S3_BUCKET must be set when STORAGE_DRIVER=s3".to_string())?;
                let region = lookup("S3_REGION")
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "auto".to_string());
                let access_key_id = lookup("S3_ACCESS_KEY_ID")
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        "S3_ACCESS_KEY_ID must be set when STORAGE_DRIVER=s3".to_string()
                    })?;
                let secret_access_key = lookup("S3_SECRET_ACCESS_KEY")
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        "S3_SECRET_ACCESS_KEY must be set when STORAGE_DRIVER=s3".to_string()
                    })?;
                StorageConfig::S3 {
                    endpoint,
                    bucket,
                    region,
                    access_key_id,
                    secret_access_key,
                    public_upload_base_url: public_upload_base_url.clone(),
                }
            }
            other => {
                return Err(format!(
                    "Unsupported STORAGE_DRIVER '{other}'; expected 'local', 'supabase', or 's3'"
                ));
            }
        };

        let max_upload_bytes = match lookup("MAX_UPLOAD_BYTES")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
        {
            Some(raw) => raw
                .parse::<usize>()
                .map_err(|_| format!("Invalid MAX_UPLOAD_BYTES integer: '{raw}'"))?
                .clamp(64 * 1024, 15 * 1024 * 1024),
            None => 5 * 1024 * 1024,
        };

        let cors_allowed_origins: Vec<String> = match lookup("CORS_ALLOWED_ORIGINS")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
        {
            Some(raw) => raw
                .split(',')
                .map(|s| s.trim().trim_end_matches('/').to_string())
                .filter(|s| !s.is_empty())
                .collect(),
            None if !is_production => vec![
                "http://localhost:3000".to_string(),
                "http://127.0.0.1:3000".to_string(),
            ],
            None => {
                return Err(
                    "CORS_ALLOWED_ORIGINS must be explicitly configured in production".to_string(),
                );
            }
        };

        if cors_allowed_origins.is_empty() {
            return Err("CORS_ALLOWED_ORIGINS cannot be empty".to_string());
        }

        for origin in &cors_allowed_origins {
            if origin.contains('*') {
                return Err(format!(
                    "CORS_ALLOWED_ORIGINS cannot contain wildcard '*': '{origin}'"
                ));
            }
            if is_production {
                let lower = origin.to_ascii_lowercase();
                if !lower.starts_with("https://")
                    || lower.contains("localhost")
                    || lower.contains("127.0.0.1")
                {
                    return Err(format!(
                        "Insecure CORS origin rejected in production: '{origin}'"
                    ));
                }
            }
        }

        let trusted_proxy_ips: Vec<IpAddr> = lookup("TRUSTED_PROXY_IPS")
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| {
                s.parse::<IpAddr>()
                    .map_err(|_| format!("Invalid IP address in TRUSTED_PROXY_IPS: {s}"))
            })
            .collect::<Result<Vec<_>, _>>()?;

        let db_max_connections =
            parse_i64_val(lookup("DATABASE_MAX_CONNECTIONS"), 20)?.clamp(2, 100) as u32;
        let db_acquire_timeout_secs =
            parse_i64_val(lookup("DATABASE_ACQUIRE_TIMEOUT_SECS"), 5)?.clamp(1, 60) as u64;
        let db_statement_timeout_ms =
            parse_i64_val(lookup("DATABASE_STATEMENT_TIMEOUT_MS"), 10_000)?.clamp(500, 120_000)
                as u64;
        let retention_purge_interval_hours =
            parse_i64_val(lookup("RETENTION_PURGE_INTERVAL_HOURS"), 24)?.clamp(0, 720) as u64;

        let otp_ttl_seconds = parse_i64_val(lookup("OTP_TTL_SECONDS"), 300)?.clamp(60, 1800);
        let session_ttl_seconds =
            parse_i64_val(lookup("SESSION_TTL_SECONDS"), 604_800)?.clamp(300, 31_536_000);
        let duplicate_radius_meters =
            parse_f64_val(lookup("COMPLAINT_DUPLICATE_RADIUS_METERS"), 50.0)?.clamp(10.0, 500.0);
        let nearby_default_radius_meters =
            parse_f64_val(lookup("WORKERS_NEARBY_DEFAULT_RADIUS_METERS"), 5000.0)?
                .clamp(100.0, 50_000.0);

        let admin_bootstrap_phones = lookup("ADMIN_BOOTSTRAP_PHONES")
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|raw| {
                normalize_bd_phone(raw)
                    .map_err(|_| format!("Invalid phone number in ADMIN_BOOTSTRAP_PHONES: '{raw}'"))
            })
            .collect::<Result<Vec<_>, _>>()?;

        Ok(Self {
            app_env,
            database_url,
            db_max_connections,
            db_acquire_timeout_secs,
            db_statement_timeout_ms,
            retention_purge_interval_hours,
            bind_addr,
            upload_dir,
            public_upload_base_url,
            storage,
            max_upload_bytes,
            cors_allowed_origins,
            trusted_proxy_ips,
            auth_secret,
            otp_dev_mode,
            otp_ttl_seconds,
            session_ttl_seconds,
            duplicate_radius_meters,
            nearby_default_radius_meters,
            admin_bootstrap_phones,
            firebase_project_id,
        })
    }

    /// Load configuration safely from ambient environment variables.
    pub fn from_env() -> Result<Self, String> {
        Self::from_lookup(|k| env::var(k).ok())
    }

    /// Load configuration preferentially from Shuttle's SecretStore, falling back to environment variables.
    pub fn from_secrets_and_env(secrets: &shuttle_runtime::SecretStore) -> Result<Self, String> {
        Self::from_lookup(|k| secrets.get(k).or_else(|| env::var(k).ok()))
    }
}

fn parse_bool_val(val: Option<String>, default: bool) -> Result<bool, String> {
    match val
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
    {
        Some(s) if matches!(s.as_str(), "1" | "true" | "yes" | "on") => Ok(true),
        Some(s) if matches!(s.as_str(), "0" | "false" | "no" | "off") => Ok(false),
        Some(other) => Err(format!("Invalid boolean configuration value: '{other}'")),
        None => Ok(default),
    }
}

fn parse_i64_val(val: Option<String>, default: i64) -> Result<i64, String> {
    match val.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
        Some(raw) => raw
            .parse::<i64>()
            .map_err(|_| format!("Invalid integer configuration value: '{raw}'")),
        None => Ok(default),
    }
}

fn parse_f64_val(val: Option<String>, default: f64) -> Result<f64, String> {
    match val.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
        Some(raw) => raw
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite())
            .ok_or_else(|| format!("Invalid floating-point configuration value: '{raw}'")),
        None => Ok(default),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn prod_env() -> HashMap<&'static str, &'static str> {
        HashMap::from([
            ("APP_ENV", "production"),
            (
                "DATABASE_URL",
                "postgres://u:p@db.internal:5432/clean_savar",
            ),
            (
                "AUTH_SECRET",
                "prod-secret-key-at-least-32-chars-random-value-2026",
            ),
            ("FIREBASE_PROJECT_ID", "clean-savar-prod"),
            ("STORAGE_DRIVER", "supabase"),
            ("SUPABASE_URL", "https://sb.cleansavar.gov.bd"),
            (
                "SUPABASE_SERVICE_ROLE_KEY",
                "test-service-role-key-at-least-32-chars",
            ),
            ("SUPABASE_STORAGE_BUCKET", "reports"),
            (
                "PUBLIC_UPLOAD_BASE_URL",
                "https://cdn.cleansavar.gov.bd/uploads",
            ),
            ("CORS_ALLOWED_ORIGINS", "https://cleansavar.gov.bd"),
        ])
    }

    #[test]
    fn production_config_accepts_strict_values() {
        let env = prod_env();
        let cfg = AppConfig::from_lookup(|k| env.get(k).map(|v| (*v).to_string()))
            .expect("strict production config should pass");
        assert!(cfg.is_production());
        assert_eq!(cfg.firebase_project_id, "clean-savar-prod");
    }

    #[test]
    fn production_config_fails_closed_on_missing_or_insecure_values() {
        for missing_key in [
            "DATABASE_URL",
            "AUTH_SECRET",
            "FIREBASE_PROJECT_ID",
            "STORAGE_DRIVER",
            "SUPABASE_SERVICE_ROLE_KEY",
            "CORS_ALLOWED_ORIGINS",
        ] {
            let mut env = prod_env();
            env.remove(missing_key);
            assert!(
                AppConfig::from_lookup(|k| env.get(k).map(|v| (*v).to_string())).is_err(),
                "missing {missing_key} must fail closed"
            );
        }

        let mut local_storage = prod_env();
        local_storage.insert("STORAGE_DRIVER", "local");
        assert!(
            AppConfig::from_lookup(|k| local_storage.get(k).map(|v| (*v).to_string())).is_err(),
            "local storage driver must fail closed in production"
        );

        let mut bad_cors = prod_env();
        bad_cors.insert("CORS_ALLOWED_ORIGINS", "http://localhost:3000");
        assert!(AppConfig::from_lookup(|k| bad_cors.get(k).map(|v| (*v).to_string())).is_err());

        let mut wildcard_cors = prod_env();
        wildcard_cors.insert("CORS_ALLOWED_ORIGINS", "https://*.vercel.app");
        assert!(
            AppConfig::from_lookup(|k| wildcard_cors.get(k).map(|v| (*v).to_string())).is_err()
        );

        let mut dev_secret = prod_env();
        dev_secret.insert("AUTH_SECRET", DEV_ONLY_FALLBACK_AUTH_SECRET);
        assert!(AppConfig::from_lookup(|k| dev_secret.get(k).map(|v| (*v).to_string())).is_err());

        let mut otp_dev = prod_env();
        otp_dev.insert("OTP_DEV_MODE", "true");
        assert!(AppConfig::from_lookup(|k| otp_dev.get(k).map(|v| (*v).to_string())).is_err());
    }
}
