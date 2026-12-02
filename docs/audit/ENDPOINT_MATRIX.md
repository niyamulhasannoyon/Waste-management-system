# Clean Savar — Endpoint Authorization & IDOR Matrix (Phase 0 Baseline)

Generated from live local integration tests against `clean_savar_test` (PostgreSQL 16 + PostGIS 3.7.0) via [security_baseline.rs](file:///Users/niyamulhasan/Desktop/Code/Waste%20management%20system/apps/api/tests/security_baseline.rs) and [security-baseline.test.ts](file:///Users/niyamulhasan/Desktop/Code/Waste%20management%20system/apps/web/src/__tests__/security-baseline.test.ts).

## 1. Rust API Routes (`/api/v1/*` in `apps/api/src/routes/mod.rs`)

> **Note on Axum extractor ordering (`F-23`):** Handlers that place `Json<T>` or `Multipart` before `require_role` evaluate body parsing before auth. With valid-shaped JSON, `require_role` returns `401`/`403`; with missing/malformed multipart (`POST /api/v1/uploads/photo` without `multipart/form-data`) or malformed JSON, unauthenticated callers receive `400`/`422` instead of `401`.

| Method | Path | Expected (Anon / Cit / Col / Par / Adm) | Actual Observed (Anon / Cit / Col / Par / Adm) | Notes / Gap |
| --- | --- | --- | --- | --- |
| `GET` | `/api/v1/health` | `200 / 200 / 200 / 200 / 200` | `200 / 200 / 200 / 200 / 200` | Public liveness+DB check (split `/ready` in Phase 2) |
| `GET` | `/api/v1/openapi.json` | `200 / 200 / 200 / 200 / 200` | `200 / 200 / 200 / 200 / 200` | Public OpenAPI schema |
| `POST` | `/api/v1/auth/otp-login` | `200 / 200 / 200 / 200 / 200` (403 on privileged role) | Verified (`403` when `role=collector`) | **F-08**: collapses to `"unknown"` bucket without `ConnectInfo`; **F-14**: no SMS gateway |
| `POST` | `/api/v1/auth/otp-verify` | `200 / 200 / 200 / 200 / 200` (401 bad OTP) | Verified (`401` on bad OTP) | Delegates to `firebase_login` if `id_token` supplied (**F-01..F-04**) |
| `POST` | `/api/v1/auth/phone-login` | `401` on unverified/bypass token | **`200` on `dev_token:`, unsigned JWT, client phone/role** | **P0 CRITICAL (F-01, F-02, F-03, F-04)** |
| `POST` | `/api/v1/auth/firebase-login` | `401` on unverified/bypass token | **`200` (alias of `phone_login`)** | **P0 CRITICAL (F-01, F-02, F-03, F-04)** |
| `GET` | `/api/v1/auth/me` | `401 / 200 / 200 / 200 / 200` | `401 / 200 / 200 / 200 / 200` | OK once valid session exists |
| `POST` | `/api/v1/auth/logout` | `401 / 204 / 204 / 204 / 204` | Verified (`204` for logged-in sessions) | OK |
| `POST` | `/api/v1/auth/erase` | `401 / 200 / 200 / 200 / 403` | Verified (`200` citizen, `401` after) | Admin self-erasure blocked (`403`); photos in storage not yet deleted |
| `POST` | `/api/v1/admin/retention/purge` | `401 / 403 / 403 / 403 / 200` | `401 / 403 / 403 / 403 / 200` | OK (manual only; **F-20** needs schedule) |
| `GET` | `/api/v1/wards` | `200 / 200 / 200 / 200 / 200` | `200 / 200 / 200 / 200 / 200` | Public reference data + ETag `304` |
| `GET` | `/api/v1/wards/resolve` | `200 / 200 / 200 / 200 / 200` | `200 / 200 / 200 / 200 / 200` | Public spatial lookup |
| `GET` | `/api/v1/analytics/public` | `200 / 200 / 200 / 200 / 200` | `200 / 200 / 200 / 200 / 200` | Non-PII aggregates |
| `GET` | `/api/v1/analytics/summary` | `401 / 403 / 403 / 403 / 200` | `401 / 403 / 403 / 403 / 200` | Protected by `require_role(Admin)` |
| `GET` | `/api/v1/pickups` | `401 / 200 / 200 / 403 / 200` | `401 / 200 / 200 / 403 / 200` | Role-scoped; Partner denied |
| `POST` | `/api/v1/pickups` | `401 / 201 / 201 / 403 / 201` | `401 / 400* / 400* / 403 / 400*` | `*400` from invalid test `ward_id=999` after auth; `201` verified for valid citizen payload |
| `GET` | `/api/v1/pickups/track/:code` | `200(masked) / 200 / 200 / 200(masked) / 200` | `200 / 200 / 200 / 200 / 200` | Masked for anon & non-owner (`address_line`, phone, coords) |
| `PATCH` | `/api/v1/pickups/:id/status` | `401 / 403 / 200(assigned) / 403 / 200` | `401 / 403 / 403* / 403 / 200` | `*403` for collector not assigned to that pickup (IDOR blocked) |
| `GET` | `/api/v1/reports/public` | `200 / 200 / 200 / 200 / 200` | `200 / 200 / 200 / 200 / 200` | Strips reporter PII |
| `GET` | `/api/v1/reports` | `401 / 200 / 200 / 403 / 200` | `401 / 200 / 200 / 403 / 200` | Role-scoped |
| `POST` | `/api/v1/reports` | `401 / 201 / 201 / 403 / 201` | `401 / 400* / 400* / 403 / 400*` | `*400` from invalid test `ward_id=999` after auth; `201` verified for valid citizen payload |
| `GET` | `/api/v1/reports/track/:code` | `200(masked) / 200 / 200 / 200(masked) / 200` | `200 / 200 / 200 / 200 / 200` | Masked for anon & non-owner |
| `PATCH` | `/api/v1/reports/:id/status` | `401 / 403 / 200(assigned) / 403 / 200` | `401 / 403 / 404* / 403 / 404*` | `*404` on non-existent UUID; collector ownership checked in handler |
| `GET` | `/api/v1/dispatch/vehicles` | `401 / 403 / 200 / 403 / 200` | `401 / 403 / 200 / 403 / 200` | Collector scoped to own vehicle |
| `POST` | `/api/v1/dispatch/vehicles` | `401 / 403 / 403 / 403 / 200` | `401 / 403 / 403 / 403 / 400*` | `*400` from empty `code` after admin auth; `422` on `{}` before auth (**F-23**) |
| `PATCH`/`PUT` | `/api/v1/dispatch/vehicles/:id` | `401 / 403 / 403 / 403 / 200` | `401 / 403 / 403 / 403 / 404*` | `*404` on non-existent UUID |
| `PATCH` | `/api/v1/dispatch/vehicles/:id/location` | `401 / 403 / 200(own) / 403 / 200` | `401 / 403 / 403* / 403 / 200` | `*403` when collector 1 targets collector 2's vehicle (IDOR blocked) |
| `POST` | `/api/v1/dispatch/assign` | `401 / 403 / 403 / 403 / 200` | `401 / 403 / 403 / 403 / 404*` | `*404` on non-existent UUID; `422` on `{}` before auth (**F-23**) |
| `POST` | `/api/v1/admin/message` | `401 / 403 / 403 / 403 / 200` | `401 / 403 / 403 / 403 / 404*` | `*404` on non-existent UUID; `422` on `{}` before auth (**F-23**) |
| `GET` | `/api/v1/workers/nearby` | `401 / 403 / 403 / 403 / 200` | `401 / 403 / 403 / 403 / 200` | Admin only |
| `PATCH`/`POST` | `/api/v1/collector/tasks/:id/complete` | `401 / 403 / 200(own) / 403 / 200` | `401 / 403 / 400* / 403 / 400*` | `*400` missing `idempotency-key` header after role check |
| `POST` | `/api/v1/collector/sync` | `401 / 403 / 200 / 403 / 200` | `401 / 403 / 400* / 403 / 400*` | `*400` empty `items: []` after role check |
| `GET` | `/api/v1/partner/lots` | `401 / 403 / 403 / 200 / 200` | `401 / 403 / 403 / 200 / 200` | Partner sees open + own claimed lots |
| `POST` | `/api/v1/partner/lots` | `401 / 403 / 403 / 403 / 201` | `401 / 403 / 403 / 403 / 400*` | `*400` invalid `ward_id=999` after admin auth; `422` on `{}` before auth (**F-23**) |
| `POST` | `/api/v1/partner/lots/:id/claim` | `401 / 403 / 403 / 200 / 403` | `401 / 403 / 403 / 404* / 403` | Partner-only; `*404` on non-existent UUID |
| `POST` | `/api/v1/partner/lots/:id/collect` | `401 / 403 / 403 / 200(own) / 200` | `401 / 403 / 403 / 404* / 404*` | `*404` on non-existent UUID |
| `GET` | `/api/v1/notifications` | `401 / 200 / 200 / 200 / 200` | `401 / 200 / 200 / 200 / 200` | Scoped `WHERE user_id = auth_user.user_id` |
| `PATCH` | `/api/v1/notifications/:id/read` | `401 / 200(own) / 200(own) / 200(own) / 200(own)` | `401 / 404* / 404* / 404* / 404*` | Scoped `WHERE id = $1 AND user_id = $2` |
| `POST` | `/api/v1/uploads/photo` | `401 / 201 / 201 / 403 / 201` | **`400 / 400 / 400 / 400 / 400`** | **F-23**: `Multipart` extractor runs before `require_role` (returns `400` to anon/partner without boundary) |

## 2. IDOR Checks Executed (`endpoint_authorization_and_idor_matrix_baseline`)

- **Pickups list isolation:** Citizen 2 `GET /api/v1/pickups` returned `200` and excluded Citizen 1's pickup (`pk_id`).
- **Reports list isolation:** Citizen 2 `GET /api/v1/reports` returned `200` and excluded Citizen 1's report (`dr_id`).
- **Pickup tracking masking:** Citizen 2 `GET /api/v1/pickups/track/{pk_code}` masked Citizen 1's `address_line`, `citizen_phone`, `landmark`, and rounded coordinates.
- **Report tracking masking:** Citizen 2 `GET /api/v1/reports/track/{dr_code}` masked Citizen 1's `landmark`, `reporter_phone`, `description_bn`, `photo_urls`, and rounded coordinates.
- **Pickup status update ownership:** Collector 1 `PATCH /api/v1/pickups/{pk_id}/status` (unassigned to Collector 1) returned `403`.
- **Vehicle location ownership:** Collector 1 (`SV-VAN-01`) `PATCH /api/v1/dispatch/vehicles/11111111-1111-4111-8111-111111111102/location` (`SV-CMP-01`) returned `403`.
- **Notifications ownership:** `PATCH /api/v1/notifications/{id}/read` filters by `user_id = $2` (`404` for non-owner).

## 3. Next.js Web API Routes (`apps/web/src/app/api/*`)

| Method | Path | Expected | Actual Observed | Finding |
| --- | --- | --- | --- | --- |
| `GET` / `POST` / `PATCH` / `DELETE` | `/api/admin/users` | `401` (anon), `403` (non-admin), `200` (admin via Rust API) | **`200` for unauthenticated `GET`/`POST`** via hardcoded Supabase anon key; `POST` defaults `role: 'admin'`, `is_verified: true` | **F-05 (P0)** |
| `POST` | `/api/auth/google` | Removed or strict Rust BFF only | **`200` direct Supabase `users`/`auth_sessions` write** using hardcoded `AUTH_SECRET` fallback & defaults missing phone to `01715-883210` | **F-21, F-22 (P0)** |
| `GET` | `/api/auth/google/callback` | Safe OAuth callback (if OAuth retained) | Relays token/code via `postMessage` to `window.location.origin` | Review in Phase 1 |
| `POST` | `/api/auth/firebase-login` | Thin proxy forwarding verified token only | Trusts `body.phone` over `decodedToken.phone_number`; falls back to hardcoded Render URL in prod | **F-03, F-16** |
