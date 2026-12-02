use axum::{extract::State, http::StatusCode, Json};
use serde::Serialize;
use utoipa::ToSchema;

use crate::db::AppState;

#[derive(Serialize, ToSchema)]
pub struct HealthResponse {
    #[schema(value_type = String)]
    pub status: &'static str,
    #[schema(value_type = String)]
    pub service: &'static str,
}

#[derive(Serialize, ToSchema)]
pub struct ReadyResponse {
    #[schema(value_type = String)]
    pub status: &'static str,
    #[schema(value_type = String)]
    pub service: &'static str,
    pub postgis_version: String,
    pub wards_count: i64,
}

/// Lightweight process liveness check (no database round-trip).
#[utoipa::path(
    get,
    path = "/api/v1/health",
    tag = "Health",
    responses(
        (status = 200, description = "API process liveness check", body = HealthResponse)
    )
)]
pub async fn health_check() -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok",
        service: "clean-savar-api",
    })
}

/// Readiness probe verifying database connectivity, PostGIS availability, and applied ward seed data.
#[utoipa::path(
    get,
    path = "/api/v1/ready",
    tag = "Health",
    responses(
        (status = 200, description = "Service and PostGIS readiness check", body = ReadyResponse),
        (status = 503, description = "Database unavailable or schema not ready", body = ReadyResponse)
    )
)]
pub async fn readiness_check(
    State(state): State<AppState>,
) -> Result<Json<ReadyResponse>, (StatusCode, Json<ReadyResponse>)> {
    let pg_res: Result<(String, i64), sqlx::Error> = sqlx::query_as(
        "SELECT PostGIS_Lib_Version(), (SELECT COUNT(*) FROM wards WHERE is_active = TRUE)",
    )
    .fetch_one(&state.pool)
    .await;

    match pg_res {
        Ok((postgis_version, wards_count)) if wards_count >= 15 => Ok(Json(ReadyResponse {
            status: "ready",
            service: "clean-savar-api",
            postgis_version,
            wards_count,
        })),
        Ok((postgis_version, wards_count)) => Err((
            StatusCode::SERVICE_UNAVAILABLE,
            Json(ReadyResponse {
                status: "not_ready",
                service: "clean-savar-api",
                postgis_version,
                wards_count,
            }),
        )),
        Err(_) => Err((
            StatusCode::SERVICE_UNAVAILABLE,
            Json(ReadyResponse {
                status: "unavailable",
                service: "clean-savar-api",
                postgis_version: String::new(),
                wards_count: 0,
            }),
        )),
    }
}
