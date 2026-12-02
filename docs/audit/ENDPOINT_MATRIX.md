# Clean Savar — Endpoint Authorization & IDOR Matrix (Phase 1 Hardened)

Generated from live local integration tests against `clean_savar_test` (PostgreSQL 16 + PostGIS 3.7.0) via [security_baseline.rs](file:///Users/niyamulhasan/Desktop/Code/Waste%20management%20system/apps/api/tests/security_baseline.rs), [api_integration.rs](file:///Users/niyamulhasan/Desktop/Code/Waste%20management%20system/apps/api/tests/api_integration.rs), and [security-baseline.test.ts](file:///Users/niyamulhasan/Desktop/Code/Waste%20management%20system/apps/web/src/__tests__/security-baseline.test.ts).

## 1. Rust API Routes (`/api/v1/*` in `apps/api/src/routes/mod.rs`)

> **Axum extractor ordering (`F-23`) resolved:** Authenticated handlers extract `AuthUser` or `AdminUser` (`FromRequestParts<AppState>`) before `Json<T>` or `Multipart`, so unauthenticated/unauthorized requests fail closed with `401`/`403` before body parsing.

| Method | Path | Expected (Anon / Cit / Col / Par / Adm) | Actual Observed (Anon / Cit / Col / Par / Adm) | Phase 1 Status / Notes |
| --- | --- | --- | --- | --- |
| `GET` | `/api/v1/health` | `200 / 200 / 200 / 200 / 200` | `200 / 200 / 200 / 200 / 200` | **F-15 FIXED**: Lightweight liveness check (no DB round-trip) |
| `GET` | `/api/v1/ready` | `200 / 200 / 200 / 200 / 200` (`503` if DB/migrations missing) | Verified `200` against PostGIS + `wards_count >= 15` | **F-15 FIXED**: Database, PostGIS & migration readiness probe |
| `GET` | `/api/v1/openapi.json` | `200 / 200 / 200 / 200 / 200` | `200 / 200 / 200 / 200 / 200` | Public OpenAPI schema |
| `POST` | `/api/v1/auth/otp-login` | `403` in prod (`200` in dev-only `OTP_DEV_MODE`) | Verified (`403` in prod / `OTP_DEV_MODE=false`; IP rate-limited via Postgres `rate_limit_buckets`) | **F-08, F-14**: Disabled in production until SMS gateway is wired |
| `POST` | `/api/v1/auth/otp-verify` | `403` in prod (`401` bad OTP in dev) | Verified (`403` in prod; `401` on bad OTP in dev) | **F-08, F-14**: Disabled in production; delegates strictly to Firebase RS256 if `id_token` supplied |
| `POST` | `/api/v1/auth/phone-login` | `401` on unverified/bypass/forged token; `403` on Google email without pre-registered verified account | Verified (`401` on `dev_token:`, `app_verified:`, unsigned JWT; `403` on unlinked Google email / client admin phone override) | **F-01..F-04 FIXED**: Strict Firebase RS256 JWKS verification + server-only identity & role |
| `POST` | `/api/v1/auth/firebase-login` | Same as `/auth/phone-login` | Verified (`200` with RS256 mock-JWKS token) | **F-01..F-04 FIXED** |
| `GET` | `/api/v1/auth/me` | `401 / 200 / 200 / 200 / 200` | `401 / 200 / 200 / 200 / 200` | Filters `u.anonymized_at IS NULL` |
| `POST` | `/api/v1/auth/logout` | `401 / 204 / 204 / 204 / 204` | Verified (`204` for logged-in sessions) | Deletes active session hash |
| `POST` | `/api/v1/auth/erase` | `401 / 200 / 200 / 200 / 403` | Verified (`200` citizen, `401` after) | Admin self-erasure blocked (`403`) |
| `GET` / `POST` | `/api/v1/admin/users` | `401 / 403 / 403 / 403 / 200` | Verified (`401` anon, `403` non-admin, `200` admin; role update revokes target `auth_sessions`) | **F-04, F-05 FIXED**: Audited admin user management endpoint |
| `POST` | `/api/v1/admin/retention/purge` | `401 / 403 / 403 / 403 / 200` | `401 / 403 / 403 / 403 / 200` | Protected by `AdminUser` |
| `GET` | `/api/v1/wards` | `200 / 200 / 200 / 200 / 200` | `200 / 200 / 200 / 200 / 200` | Public reference data + ETag `304` |
| `GET` | `/api/v1/wards/resolve` | `200 / 200 / 200 / 200 / 200` | `200 / 200 / 200 / 200 / 200` | Public spatial lookup |
| `GET` | `/api/v1/analytics/public` | `200 / 200 / 200 / 200 / 200` | `200 / 200 / 200 / 200 / 200` | Non-PII aggregates |
| `GET` | `/api/v1/analytics/summary` | `401 / 403 / 403 / 403 / 200` | `401 / 403 / 403 / 403 / 200` | Protected by `AdminUser` |
| `GET` | `/api/v1/pickups` | `401 / 200 / 200 / 403 / 200` | `401 / 200 / 200 / 403 / 200` | Role-scoped; Partner denied |
| `POST` | `/api/v1/pickups` | `401 / 201 / 201 / 403 / 201` | `401 / 400* / 400* / 403 / 400*` | `*400` from invalid test `ward_id=999` after `AuthUser`; `201` verified for valid payload |
| `GET` | `/api/v1/pickups/track/:code` | `200(masked) / 200 / 200 / 200(masked) / 200` | `200 / 200 / 200 / 200 / 200` | Masked for anon & non-owner; `?phone=` verification requires valid client IP & device rate limit |
| `PATCH` | `/api/v1/pickups/:id/status` | `401 / 403 / 200(assigned) / 403 / 200` | `401 / 403 / 403* / 403 / 200` | `*403` for unassigned collector (IDOR blocked) |
| `GET` | `/api/v1/reports/public` | `200 / 200 / 200 / 200 / 200` | `200 / 200 / 200 / 200 / 200` | Strips reporter PII |
| `GET` | `/api/v1/reports` | `401 / 200 / 200 / 403 / 200` | `401 / 200 / 200 / 403 / 200` | Role-scoped |
| `POST` | `/api/v1/reports` | `401 / 201 / 201 / 403 / 201` | `401 / 400* / 400* / 403 / 400*` | `*400` from invalid test `ward_id=999` after `AuthUser`; `201` verified for valid payload |
| `GET` | `/api/v1/reports/track/:code` | `200(masked) / 200 / 200 / 200(masked) / 200` | `200 / 200 / 200 / 200 / 200` | Masked for anon & non-owner |
| `PATCH` | `/api/v1/reports/:id/status` | `401 / 403 / 200(assigned) / 403 / 200` | `401 / 403 / 404* / 403 / 404*` | `*404` on non-existent UUID after auth |
| `GET` | `/api/v1/dispatch/vehicles` | `401 / 403 / 200 / 403 / 200` | `401 / 403 / 200 / 403 / 200` | Collector scoped to own vehicle |
| `POST` | `/api/v1/dispatch/vehicles` | `401 / 403 / 403 / 403 / 200` | `401 / 403 / 403 / 403 / 400*` | `AdminUser` extractor runs before `Json` (`F-23` fixed) |
| `PATCH`/`PUT` | `/api/v1/dispatch/vehicles/:id` | `401 / 403 / 403 / 403 / 200` | `401 / 403 / 403 / 403 / 404*` | `AdminUser` extractor runs before `Json` |
| `PATCH` | `/api/v1/dispatch/vehicles/:id/location` | `401 / 403 / 200(own) / 403 / 200` | `401 / 403 / 403* / 403 / 200` | `*403` when targeting another collector's vehicle (IDOR blocked) |
| `POST` | `/api/v1/dispatch/assign` | `401 / 403 / 403 / 403 / 200` | `401 / 403 / 403 / 403 / 404*` | `AdminUser` extractor runs before `Json` (`F-23` fixed) |
| `POST` | `/api/v1/admin/message` | `401 / 403 / 403 / 403 / 200` | `401 / 403 / 403 / 403 / 404*` | `AdminUser` extractor runs before `Json` (`F-23` fixed) |
| `GET` | `/api/v1/workers/nearby` | `401 / 403 / 403 / 403 / 200` | `401 / 403 / 403 / 403 / 200` | Admin only |
| `PATCH`/`POST` | `/api/v1/collector/tasks/:id/complete` | `401 / 403 / 200(own) / 403 / 200` | `401 / 403 / 400* / 403 / 400*` | `AuthUser` runs before `Json` |
| `POST` | `/api/v1/collector/sync` | `401 / 403 / 200 / 403 / 200` | `401 / 403 / 400* / 403 / 400*` | `AuthUser` runs before `Json` |
| `GET` | `/api/v1/partner/lots` | `401 / 403 / 403 / 200 / 200` | `401 / 403 / 403 / 200 / 200` | Partner sees open + own claimed lots |
| `POST` | `/api/v1/partner/lots` | `401 / 403 / 403 / 403 / 201` | `401 / 403 / 403 / 403 / 400*` | `AdminUser` runs before `Json` (`F-23` fixed) |
| `POST` | `/api/v1/partner/lots/:id/claim` | `401 / 403 / 403 / 200 / 403` | `401 / 403 / 403 / 404* / 403` | Partner-only |
| `POST` | `/api/v1/partner/lots/:id/collect` | `401 / 403 / 403 / 200(own) / 200` | `401 / 403 / 403 / 404* / 404*` | Scoped to owner or admin |
| `GET` | `/api/v1/notifications` | `401 / 200 / 200 / 200 / 200` | `401 / 200 / 200 / 200 / 200` | Scoped `WHERE user_id = auth_user.user_id` |
| `PATCH` | `/api/v1/notifications/:id/read` | `401 / 200(own) / 200(own) / 200(own) / 200(own)` | `401 / 404* / 404* / 404* / 404*` | Scoped `WHERE id = $1 AND user_id = $2` |
| `POST` | `/api/v1/uploads/photo` | `401 / 201 / 201 / 403 / 201` | **`401 / 400* / 400* / 403 / 400*`** | **F-23 FIXED**: `AuthUser` extractor runs before `Multipart`; returns `401` (anon) and `403` (partner) before multipart boundary parse |

## 2. IDOR Checks Executed (`endpoint_authorization_and_idor_matrix_hardened`)

- **Pickups list isolation:** Citizen 2 `GET /api/v1/pickups` returned `200` and excluded Citizen 1's pickup (`pk_id`).
- **Reports list isolation:** Citizen 2 `GET /api/v1/reports` returned `200` and excluded Citizen 1's report (`dr_id`).
- **Pickup tracking masking:** Citizen 2 `GET /api/v1/pickups/track/{pk_code}` masked Citizen 1's `address_line`, `citizen_phone`, `landmark`, and rounded coordinates.
- **Report tracking masking:** Citizen 2 `GET /api/v1/reports/track/{dr_code}` masked Citizen 1's `landmark`, `reporter_phone`, `description_bn`, `photo_urls`, and rounded coordinates.
- **Pickup status update ownership:** Collector 1 `PATCH /api/v1/pickups/{pk_id}/status` (unassigned to Collector 1) returned `403`.
- **Vehicle location ownership:** Collector 1 (`SV-VAN-01`) `PATCH /api/v1/dispatch/vehicles/11111111-1111-4111-8111-111111111102/location` (`SV-CMP-01`) returned `403`.
- **Notifications ownership:** `PATCH /api/v1/notifications/{id}/read` filters by `user_id = $2` (`404` for non-owner).

## 3. Next.js Web API Routes & Dev Console (`apps/web/src/app/*`)

| Method | Path | Expected | Phase 1 Hardened Behavior | Status |
| --- | --- | --- | --- | --- |
| `GET` / `POST` | `/api/admin/users` | `401` (anon), `403` (non-admin), `200` (admin via Rust API) | Fails closed (`401`) without `Authorization: Bearer`; proxies to `${API_BASE}/admin/users` (zero Supabase keys) | **F-05 FIXED** |
| `POST` | `/api/auth/google` | Strict Rust Firebase proxy only | Accepts `{ id_token, full_name?, ward_id? }` and proxies to `${API_BASE}/auth/firebase-login`; zero Supabase writes, zero `AUTH_SECRET`, zero `body.phone` or default phone fallback | **F-21, F-22 FIXED** |
| `GET` | `/api/auth/google/callback` | OAuth callback relay | Kept for popup OAuth token/code relay to opener origin only | Audited |
| `POST` | `/api/auth/firebase-login` | Thin proxy forwarding verified token | Forwards `{ id_token, full_name, ward_id }` (omits `phone` & `role`); no hardcoded Render prod URL fallback | **F-03, F-16 FIXED** |
| `GET` | `/dev-admin/*` | Excluded from production builds | Server layout calls `notFound()` when `NODE_ENV === 'production'`; dev store stripped of master keys, email allowlist, and Supabase URL | **F-07 FIXED** |
