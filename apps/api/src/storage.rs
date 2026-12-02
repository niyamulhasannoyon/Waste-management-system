use chrono::Utc;
use hmac::{Hmac, Mac};
use reqwest::Client;
use sha2::Sha256;
use std::time::Duration;
use tokio::fs;
use uuid::Uuid;

use crate::error::AppError;

type HmacSha256 = Hmac<Sha256>;

/// Validated storage configuration parsed at startup.
#[derive(Clone, Debug)]
pub enum StorageConfig {
    Local {
        upload_dir: String,
        public_upload_base_url: String,
    },
    Supabase {
        base_url: String,
        service_role_key: String,
        bucket: String,
        public_upload_base_url: String,
    },
    S3 {
        endpoint: String,
        bucket: String,
        region: String,
        access_key_id: String,
        secret_access_key: String,
        public_upload_base_url: String,
    },
}

/// Pluggable object storage backend for sanitized image assets.
#[derive(Clone)]
pub struct StorageBackend {
    inner: StorageInner,
}

#[derive(Clone)]
enum StorageInner {
    Local {
        upload_dir: String,
        public_upload_base_url: String,
    },
    Supabase {
        client: Client,
        base_url: String,
        service_role_key: String,
        bucket: String,
        public_upload_base_url: String,
    },
    S3 {
        client: Client,
        endpoint: String,
        bucket: String,
        region: String,
        access_key_id: String,
        secret_access_key: String,
        public_upload_base_url: String,
    },
}

impl StorageBackend {
    pub fn from_config(cfg: &StorageConfig) -> Self {
        let client = Client::builder()
            .timeout(Duration::from_secs(15))
            .build()
            .unwrap_or_else(|_| Client::new());

        let inner = match cfg {
            StorageConfig::Local {
                upload_dir,
                public_upload_base_url,
            } => StorageInner::Local {
                upload_dir: upload_dir.clone(),
                public_upload_base_url: public_upload_base_url.trim_end_matches('/').to_string(),
            },
            StorageConfig::Supabase {
                base_url,
                service_role_key,
                bucket,
                public_upload_base_url,
            } => StorageInner::Supabase {
                client,
                base_url: base_url.trim_end_matches('/').to_string(),
                service_role_key: service_role_key.clone(),
                bucket: bucket.trim_matches('/').to_string(),
                public_upload_base_url: public_upload_base_url.trim_end_matches('/').to_string(),
            },
            StorageConfig::S3 {
                endpoint,
                bucket,
                region,
                access_key_id,
                secret_access_key,
                public_upload_base_url,
            } => StorageInner::S3 {
                client,
                endpoint: endpoint.trim_end_matches('/').to_string(),
                bucket: bucket.trim_matches('/').to_string(),
                region: region.clone(),
                access_key_id: access_key_id.clone(),
                secret_access_key: secret_access_key.clone(),
                public_upload_base_url: public_upload_base_url.trim_end_matches('/').to_string(),
            },
        };

        Self { inner }
    }

    pub fn is_local(&self) -> bool {
        matches!(self.inner, StorageInner::Local { .. })
    }

    /// Store sanitized image bytes and return its public asset URL.
    pub async fn put_object(
        &self,
        object_key: &str,
        bytes: Vec<u8>,
        content_type: &str,
    ) -> Result<String, AppError> {
        validate_object_key(object_key)?;

        match &self.inner {
            StorageInner::Local {
                upload_dir,
                public_upload_base_url,
            } => {
                fs::create_dir_all(upload_dir).await.map_err(|e| {
                    AppError::Internal(format!("failed to prepare upload dir: {e}"))
                })?;
                let file_path = std::path::Path::new(upload_dir).join(object_key);
                fs::write(&file_path, &bytes).await.map_err(|e| {
                    AppError::Internal(format!("failed to write local upload: {e}"))
                })?;
                Ok(format!("{public_upload_base_url}/{object_key}"))
            }
            StorageInner::Supabase {
                client,
                base_url,
                service_role_key,
                bucket,
                public_upload_base_url,
            } => {
                let target = format!("{base_url}/storage/v1/object/{bucket}/{object_key}");
                let resp = client
                    .post(&target)
                    .header("Authorization", format!("Bearer {service_role_key}"))
                    .header("apikey", service_role_key.as_str())
                    .header("x-upsert", "true")
                    .header("Content-Type", content_type)
                    .body(bytes)
                    .send()
                    .await
                    .map_err(|e| {
                        AppError::Internal(format!("Supabase storage upload request failed: {e}"))
                    })?;

                if !resp.status().is_success() {
                    let status = resp.status();
                    let body = resp.text().await.unwrap_or_default();
                    return Err(AppError::Internal(format!(
                        "Supabase storage upload rejected ({status}): {body}"
                    )));
                }

                Ok(format!("{public_upload_base_url}/{object_key}"))
            }
            StorageInner::S3 {
                client,
                endpoint,
                bucket,
                region,
                access_key_id,
                secret_access_key,
                public_upload_base_url,
            } => {
                let path = format!("/{bucket}/{object_key}");
                let target = format!("{endpoint}{path}");
                let signed = sign_s3_request(
                    "PUT",
                    &target,
                    &path,
                    region,
                    access_key_id,
                    secret_access_key,
                    &bytes,
                    Some(content_type),
                )?;

                let mut req = client.put(&target);
                for (name, val) in signed {
                    req = req.header(name, val);
                }
                let resp = req
                    .header("Content-Type", content_type)
                    .body(bytes)
                    .send()
                    .await
                    .map_err(|e| AppError::Internal(format!("S3 upload request failed: {e}")))?;

                if !resp.status().is_success() {
                    let status = resp.status();
                    let body = resp.text().await.unwrap_or_default();
                    return Err(AppError::Internal(format!(
                        "S3 upload rejected ({status}): {body}"
                    )));
                }

                Ok(format!("{public_upload_base_url}/{object_key}"))
            }
        }
    }

    /// Delete an uploaded asset by object key (best-effort idempotent).
    pub async fn delete_object(&self, object_key: &str) -> Result<(), AppError> {
        validate_object_key(object_key)?;

        match &self.inner {
            StorageInner::Local { upload_dir, .. } => {
                let file_path = std::path::Path::new(upload_dir).join(object_key);
                match fs::remove_file(&file_path).await {
                    Ok(()) => Ok(()),
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
                    Err(err) => Err(AppError::Internal(format!(
                        "failed to remove local upload '{object_key}': {err}"
                    ))),
                }
            }
            StorageInner::Supabase {
                client,
                base_url,
                service_role_key,
                bucket,
                ..
            } => {
                let target = format!("{base_url}/storage/v1/object/{bucket}/{object_key}");
                let resp = client
                    .delete(&target)
                    .header("Authorization", format!("Bearer {service_role_key}"))
                    .header("apikey", service_role_key.as_str())
                    .send()
                    .await
                    .map_err(|e| {
                        AppError::Internal(format!("Supabase storage delete failed: {e}"))
                    })?;

                if !resp.status().is_success() && resp.status().as_u16() != 404 {
                    let status = resp.status();
                    let body = resp.text().await.unwrap_or_default();
                    return Err(AppError::Internal(format!(
                        "Supabase storage delete rejected ({status}): {body}"
                    )));
                }
                Ok(())
            }
            StorageInner::S3 {
                client,
                endpoint,
                bucket,
                region,
                access_key_id,
                secret_access_key,
                ..
            } => {
                let path = format!("/{bucket}/{object_key}");
                let target = format!("{endpoint}{path}");
                let signed = sign_s3_request(
                    "DELETE",
                    &target,
                    &path,
                    region,
                    access_key_id,
                    secret_access_key,
                    &[],
                    None,
                )?;

                let mut req = client.delete(&target);
                for (name, val) in signed {
                    req = req.header(name, val);
                }
                let resp = req
                    .send()
                    .await
                    .map_err(|e| AppError::Internal(format!("S3 delete request failed: {e}")))?;

                if !resp.status().is_success() && resp.status().as_u16() != 404 {
                    let status = resp.status();
                    let body = resp.text().await.unwrap_or_default();
                    return Err(AppError::Internal(format!(
                        "S3 delete rejected ({status}): {body}"
                    )));
                }
                Ok(())
            }
        }
    }
}

/// Ensure object key is strictly a single safe `<uuid>.(jpg|png|webp)` segment.
pub fn validate_object_key(key: &str) -> Result<(), AppError> {
    let trimmed = key.trim();
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
    {
        return Err(AppError::validation(
            "Invalid object storage key.",
            "অবৈধ ফাইল কী পাওয়া গেছে।",
        ));
    }

    let valid_ext =
        trimmed.ends_with(".jpg") || trimmed.ends_with(".png") || trimmed.ends_with(".webp");
    let stem = trimmed.split('.').next().unwrap_or("");
    if !valid_ext || Uuid::parse_str(stem).is_err() {
        return Err(AppError::validation(
            "Object key must match uploaded UUID image format.",
            "ছবির ফাইল নামটি সঠিক UUID ফরম্যাটে নেই।",
        ));
    }

    Ok(())
}

/// Extract a verified object key from either `/uploads/<key>` or `<public_base>/<key>`.
pub fn extract_object_key_from_url(url: &str, public_upload_base_url: &str) -> Option<String> {
    let trimmed = url.trim();
    let base = public_upload_base_url.trim().trim_end_matches('/');
    let key = if let Some(rest) = trimmed.strip_prefix("/uploads/") {
        rest
    } else if !base.is_empty() {
        trimmed.strip_prefix(base)?.strip_prefix('/')?
    } else {
        return None;
    };

    validate_object_key(key).ok()?;
    Some(key.to_string())
}

#[allow(clippy::too_many_arguments)]
fn sign_s3_request(
    method: &str,
    full_url: &str,
    canonical_uri: &str,
    region: &str,
    access_key_id: &str,
    secret_access_key: &str,
    payload: &[u8],
    content_type: Option<&str>,
) -> Result<Vec<(String, String)>, AppError> {
    let parsed = reqwest::Url::parse(full_url)
        .map_err(|e| AppError::Internal(format!("Invalid S3 endpoint URL: {e}")))?;
    let host = parsed
        .host_str()
        .ok_or_else(|| AppError::Internal("S3 endpoint URL missing host".to_string()))?;
    let host_header = match parsed.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_string(),
    };

    let now = Utc::now();
    let amz_date = now.format("%Y%m%dT%H%M%SZ").to_string();
    let date_stamp = now.format("%Y%m%d").to_string();
    let payload_hash = hex::encode_sha256(payload);

    let (canonical_headers, signed_headers) = match content_type {
        Some(ct) => (
            format!(
                "content-type:{ct}\nhost:{host_header}\nx-amz-content-sha256:{payload_hash}\nx-amz-date:{amz_date}\n"
            ),
            "content-type;host;x-amz-content-sha256;x-amz-date",
        ),
        None => (
            format!("host:{host_header}\nx-amz-content-sha256:{payload_hash}\nx-amz-date:{amz_date}\n"),
            "host;x-amz-content-sha256;x-amz-date",
        ),
    };

    let canonical_request = format!(
        "{method}\n{canonical_uri}\n\n{canonical_headers}\n{signed_headers}\n{payload_hash}"
    );
    let canonical_request_hash = hex::encode_sha256(canonical_request.as_bytes());
    let scope = format!("{date_stamp}/{region}/s3/aws4_request");
    let string_to_sign = format!("AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{canonical_request_hash}");

    let k_date = hmac_sha256(
        format!("AWS4{secret_access_key}").as_bytes(),
        date_stamp.as_bytes(),
    )?;
    let k_region = hmac_sha256(&k_date, region.as_bytes())?;
    let k_service = hmac_sha256(&k_region, b"s3")?;
    let k_signing = hmac_sha256(&k_service, b"aws4_request")?;
    let signature = hex::encode(&hmac_sha256(&k_signing, string_to_sign.as_bytes())?);

    let authorization = format!(
        "AWS4-HMAC-SHA256 Credential={access_key_id}/{scope}, SignedHeaders={signed_headers}, Signature={signature}"
    );

    Ok(vec![
        ("Host".to_string(), host_header),
        ("x-amz-date".to_string(), amz_date),
        ("x-amz-content-sha256".to_string(), payload_hash),
        ("Authorization".to_string(), authorization),
    ])
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> Result<Vec<u8>, AppError> {
    let mut mac = HmacSha256::new_from_slice(key)
        .map_err(|e| AppError::Internal(format!("HMAC error: {e}")))?;
    mac.update(data);
    Ok(mac.finalize().into_bytes().to_vec())
}

mod hex {
    use sha2::{Digest, Sha256};

    pub fn encode(bytes: &[u8]) -> String {
        let mut out = String::with_capacity(bytes.len() * 2);
        for b in bytes {
            use std::fmt::Write as _;
            let _ = write!(&mut out, "{b:02x}");
        }
        out
    }

    pub fn encode_sha256(data: &[u8]) -> String {
        let digest = Sha256::digest(data);
        encode(&digest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::Bytes,
        extract::{Path as AxumPath, State},
        http::{HeaderMap, StatusCode},
        routing::{post, put},
        Router,
    };
    use std::sync::{Arc, Mutex};
    use tokio::net::TcpListener;

    #[test]
    fn validates_and_extracts_object_keys_safely() {
        let key = format!("{}.jpg", Uuid::new_v4());
        assert!(validate_object_key(&key).is_ok());
        assert!(validate_object_key("../etc/passwd.jpg").is_err());
        assert!(validate_object_key("not-a-uuid.jpg").is_err());

        let base = "https://cdn.cleansavar.gov.bd/reports";
        assert_eq!(
            extract_object_key_from_url(&format!("{base}/{key}"), base).as_deref(),
            Some(key.as_str())
        );
        assert_eq!(
            extract_object_key_from_url(&format!("/uploads/{key}"), base).as_deref(),
            Some(key.as_str())
        );
        assert!(extract_object_key_from_url("https://evil.example/a.jpg", base).is_none());
    }

    #[tokio::test]
    async fn supabase_storage_put_and_delete_roundtrip() {
        type RecordedCalls = Arc<Mutex<Vec<(String, String, Vec<u8>)>>>;
        let calls: RecordedCalls = Arc::new(Mutex::new(Vec::new()));
        let app = Router::new().route(
            "/storage/v1/object/:bucket/:key",
            post({
                let calls = Arc::clone(&calls);
                move |AxumPath((bucket, key)): AxumPath<(String, String)>,
                      headers: HeaderMap,
                      body: Bytes| {
                    let calls = Arc::clone(&calls);
                    async move {
                        assert_eq!(
                            headers.get("authorization").and_then(|v| v.to_str().ok()),
                            Some("Bearer sb-service-role-secret")
                        );
                        calls.lock().unwrap().push((
                            "POST".to_string(),
                            format!("{bucket}/{key}"),
                            body.to_vec(),
                        ));
                        StatusCode::OK
                    }
                }
            })
            .delete({
                let calls = Arc::clone(&calls);
                move |AxumPath((bucket, key)): AxumPath<(String, String)>| {
                    let calls = Arc::clone(&calls);
                    async move {
                        calls.lock().unwrap().push((
                            "DELETE".to_string(),
                            format!("{bucket}/{key}"),
                            vec![],
                        ));
                        StatusCode::OK
                    }
                }
            }),
        );

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let key = format!("{}.png", Uuid::new_v4());
        let backend = StorageBackend::from_config(&StorageConfig::Supabase {
            base_url: format!("http://{addr}"),
            service_role_key: "sb-service-role-secret".to_string(),
            bucket: "reports".to_string(),
            public_upload_base_url: "https://cdn.cleansavar.gov.bd/reports".to_string(),
        });

        let url = backend
            .put_object(&key, b"pngdata".to_vec(), "image/png")
            .await
            .expect("upload succeeds");
        assert_eq!(url, format!("https://cdn.cleansavar.gov.bd/reports/{key}"));

        backend.delete_object(&key).await.expect("delete succeeds");

        let recorded = calls.lock().unwrap();
        assert_eq!(recorded.len(), 2);
        assert_eq!(recorded[0].0, "POST");
        assert_eq!(recorded[0].1, format!("reports/{key}"));
        assert_eq!(recorded[1].0, "DELETE");
        assert_eq!(recorded[1].1, format!("reports/{key}"));
        server.abort();
    }

    #[tokio::test]
    async fn s3_storage_signs_requests_and_roundtrips() {
        let auth_headers: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let app = Router::new().route(
            "/:bucket/:key",
            put({
                let auth_headers = Arc::clone(&auth_headers);
                move |headers: HeaderMap, _body: Bytes| {
                    let auth_headers = Arc::clone(&auth_headers);
                    async move {
                        let auth = headers
                            .get("authorization")
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or("")
                            .to_string();
                        auth_headers.lock().unwrap().push(auth);
                        StatusCode::OK
                    }
                }
            })
            .delete({
                let auth_headers = Arc::clone(&auth_headers);
                move |State(_s): State<()>, headers: HeaderMap| {
                    let auth_headers = Arc::clone(&auth_headers);
                    async move {
                        let auth = headers
                            .get("authorization")
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or("")
                            .to_string();
                        auth_headers.lock().unwrap().push(auth);
                        StatusCode::NO_CONTENT
                    }
                }
            }),
        );

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let key = format!("{}.jpg", Uuid::new_v4());
        let backend = StorageBackend::from_config(&StorageConfig::S3 {
            endpoint: format!("http://{addr}"),
            bucket: "clean-savar-uploads".to_string(),
            region: "auto".to_string(),
            access_key_id: "AKIATESTKEY".to_string(),
            secret_access_key: "super-secret-s3-key".to_string(),
            public_upload_base_url: "https://media.cleansavar.gov.bd".to_string(),
        });

        let url = backend
            .put_object(&key, b"jpegbytes".to_vec(), "image/jpeg")
            .await
            .expect("s3 put succeeds");
        assert_eq!(url, format!("https://media.cleansavar.gov.bd/{key}"));

        backend
            .delete_object(&key)
            .await
            .expect("s3 delete succeeds");

        let captured = auth_headers.lock().unwrap();
        assert_eq!(captured.len(), 2);
        assert!(captured[0].starts_with("AWS4-HMAC-SHA256 Credential=AKIATESTKEY/"));
        assert!(captured[1].starts_with("AWS4-HMAC-SHA256 Credential=AKIATESTKEY/"));
        server.abort();
    }
}
