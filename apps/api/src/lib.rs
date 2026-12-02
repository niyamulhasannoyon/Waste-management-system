pub mod auth;
pub mod config;
pub mod db;
pub mod error;
pub mod firebase_auth;
pub mod models;
pub mod openapi;
pub mod routes;
pub mod storage;

use axum::{
    extract::{ConnectInfo, DefaultBodyLimit, Request, State},
    http::{
        header::{AUTHORIZATION, CONTENT_TYPE},
        HeaderName, HeaderValue, Method,
    },
    middleware::{self, Next},
    response::Response,
    Router,
};
use std::net::{IpAddr, SocketAddr};
use tower_http::{
    cors::{AllowOrigin, CorsLayer},
    services::ServeDir,
    trace::TraceLayer,
};

use crate::{config::AppConfig, db::AppState};

/// Build the full Axum router with strict CORS allowlist, static upload serving,
/// trusted-proxy IP extraction, and security headers.
pub fn build_router(state: AppState, cfg: &AppConfig) -> Router {
    let allowed_origins: Vec<String> = cfg
        .cors_allowed_origins
        .iter()
        .map(|o| o.trim().trim_end_matches('/').to_string())
        .filter(|o| !o.is_empty() && !o.contains('*'))
        .collect();

    let cors = CorsLayer::new()
        .allow_origin(AllowOrigin::predicate(
            move |origin: &HeaderValue, _parts: &axum::http::request::Parts| {
                let Ok(origin_str) = origin.to_str() else {
                    return false;
                };
                let clean = origin_str.trim().trim_end_matches('/');
                allowed_origins.iter().any(|allowed| allowed == clean)
            },
        ))
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PATCH,
            Method::PUT,
            Method::OPTIONS,
        ])
        .allow_headers([
            AUTHORIZATION,
            CONTENT_TYPE,
            HeaderName::from_static("idempotency-key"),
            HeaderName::from_static("x-device-id"),
        ]);

    let mut router = Router::new().nest("/api/v1", routes::api_router());

    if state.storage.is_local() {
        let uploads_service = Router::new()
            .fallback_service(ServeDir::new(&cfg.upload_dir))
            .layer(middleware::from_fn(upload_security_headers));
        router = router.nest("/uploads", uploads_service);
    }

    router
        .layer(DefaultBodyLimit::max(cfg.max_upload_bytes + 512 * 1024))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            resolve_client_ip_middleware,
        ))
        .layer(middleware::from_fn(global_security_headers))
        .layer(TraceLayer::new_for_http())
        .layer(cors)
        .with_state(state)
}

/// Resolve client IP using `ConnectInfo<SocketAddr>` and rightmost-untrusted `X-Forwarded-For`
/// parsing when the peer IP is in `TRUSTED_PROXY_IPS`. Never trusts forwarded headers from untrusted peers.
pub fn resolve_peer_client_ip(
    peer_ip: IpAddr,
    trusted_proxy_ips: &[IpAddr],
    headers: &axum::http::HeaderMap,
) -> IpAddr {
    if !trusted_proxy_ips.contains(&peer_ip) {
        return peer_ip;
    }

    headers
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .and_then(|list| {
            list.split(',')
                .rev()
                .map(str::trim)
                .filter_map(|s| s.parse::<IpAddr>().ok())
                .find(|ip| !trusted_proxy_ips.contains(ip))
        })
        .or_else(|| {
            headers
                .get("x-real-ip")
                .and_then(|v| v.to_str().ok())
                .map(str::trim)
                .and_then(|s| s.parse::<IpAddr>().ok())
                .filter(|ip| !trusted_proxy_ips.contains(ip))
        })
        .unwrap_or(peer_ip)
}

async fn resolve_client_ip_middleware(
    State(state): State<AppState>,
    mut req: Request,
    next: Next,
) -> Response {
    req.headers_mut().remove("x-resolved-client-ip");
    if let Some(addr) = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|c| c.0)
    {
        let resolved = resolve_peer_client_ip(addr.ip(), &state.trusted_proxy_ips, req.headers());
        if let Ok(val) = HeaderValue::from_str(&resolved.to_string()) {
            req.headers_mut()
                .insert(HeaderName::from_static("x-resolved-client-ip"), val);
        }
    }
    next.run(req).await
}

async fn global_security_headers(req: Request, next: Next) -> Response {
    let mut res = next.run(req).await;
    let headers = res.headers_mut();
    headers.insert(
        HeaderName::from_static("x-content-type-options"),
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        HeaderName::from_static("x-frame-options"),
        HeaderValue::from_static("DENY"),
    );
    headers.insert(
        HeaderName::from_static("referrer-policy"),
        HeaderValue::from_static("no-referrer"),
    );
    res
}

async fn upload_security_headers(req: Request, next: Next) -> Response {
    let mut res = next.run(req).await;
    let headers = res.headers_mut();
    headers.insert(
        HeaderName::from_static("content-security-policy"),
        HeaderValue::from_static("default-src 'none'; sandbox"),
    );
    headers.insert(
        HeaderName::from_static("cache-control"),
        HeaderValue::from_static("public, max-age=86400"),
    );
    res
}

/// Wait for SIGINT or SIGTERM to trigger graceful server shutdown.
pub async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sig.recv().await;
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }

    tracing::info!("Shutting down Clean Savar API gracefully");
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderMap;

    #[test]
    fn trusted_proxy_xff_picks_rightmost_untrusted_and_ignores_spoofing() {
        let trusted: Vec<IpAddr> = vec!["10.0.0.1".parse().unwrap(), "10.0.0.2".parse().unwrap()];
        let mut headers = HeaderMap::new();
        headers.insert(
            "x-forwarded-for",
            HeaderValue::from_static("1.1.1.1, 203.0.113.50, 10.0.0.2"),
        );

        // Untrusted direct peer cannot spoof XFF
        let direct_ip: IpAddr = "198.51.100.7".parse().unwrap();
        assert_eq!(
            resolve_peer_client_ip(direct_ip, &trusted, &headers),
            direct_ip
        );

        // Trusted proxy strips trusted hops from right and returns rightmost untrusted IP
        let proxy_ip: IpAddr = "10.0.0.1".parse().unwrap();
        assert_eq!(
            resolve_peer_client_ip(proxy_ip, &trusted, &headers),
            "203.0.113.50".parse::<IpAddr>().unwrap()
        );
    }
}
