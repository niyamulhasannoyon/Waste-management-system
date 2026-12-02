# Clean Savar — Phase 1 Hardening Report (Stop the Bleeding)

**Branch:** `hardening/phase-1-stop-bleeding`  
**Date:** 2026-12-02  
**Scope:** All P0 findings (`F-01`..`F-08`, `F-21`, `F-22`), plus `F-09`, `F-14` (prod OTP disablement), `F-23` (extractor auth ordering), and mobile/web client alignment.

---

## 1. Summary

Phase 1 eliminated all critical authentication bypasses, privilege-escalation vectors, open database/admin surfaces, wildcard CORS origins, and leaked Supabase/Firebase client fallbacks across the Rust API, Next.js web app, Postgres schema, and Flutter mobile client. Every Phase 0 exploit-proof regression test was inverted to assert strict denial (`401`/`403`/`429`) against the local `clean_savar_test` PostGIS database and unit suites. All Rust (`cargo fmt`, `cargo clippy`, 32 tests), Web (`tsc`, `eslint`, 57 Vitest tests, `next build`), and Mobile (`flutter analyze`, 18 Flutter tests) gates are now green.

---

## 2. Findings Addressed (`F-01`–`F-09`, `F-14`, `F-21`–`F-23`)

| ID | Severity | Status | Commit(s) | Verification / Test |
| --- | --- | --- | --- | --- |
| **F-01** | P0 | **Fixed** | `23314e6`, `8e96989` | `f01_dev_token_and_app_verified_bypass_rejected` (`security_baseline.rs`), `firebase_auth::tests::rejects_empty_or_malformed_token`, `security-baseline.test.ts`, `phone_auth_test.dart` (`Google sign-in fails closed...`) |
| **F-02** | P0 | **Fixed** | `23314e6` | `f02_unsigned_jwt_and_unverified_tokens_rejected` (`security_baseline.rs`), `firebase_auth::tests::verifies_valid_rs256_token_and_rejects_all_invalid_variants` |
| **F-03** | P0 | **Fixed** | `23314e6` | `f03_google_token_with_client_admin_phone_rejected` (`security_baseline.rs`), `auth-google-route.test.ts` |
| **F-04** | P0 | **Fixed** | `23314e6`, `8e96989` | `f04_login_never_escalates_role_and_admin_provisioning_revokes_sessions` (`security_baseline.rs`), `phone_auth_test.dart` (`Collector login rejects non-collector...` & `admin/pouro_admin`) |
| **F-05** | P0 | **Fixed** | `23314e6` | `security-baseline.test.ts` (`/api/admin/users` fails closed with `401` when unauthenticated; forwards strictly to Rust `GET/POST /api/v1/admin/users`) |
| **F-06** | P0 | **Fixed** | `1ceab9f` | `0006_lock_down_rls.sql` + `f06_rls_locked_down_with_zero_permissive_policies` (`security_baseline.rs`) |
| **F-07** | P0 | **Fixed** | `23314e6` | `dev-admin/layout.tsx` (`notFound()` in `NODE_ENV === 'production'`), `DevAuthGate.tsx` & `dev-store.ts` stripped of master key/email allowlist/Supabase URL, `security-baseline.test.ts` |
| **F-08** | P0/P1 | **Fixed** | `1ceab9f`, `23314e6` | `f08_missing_connect_info_fails_closed_instead_of_global_unknown_bucket`, `auth::tests::extract_client_ip_...`, `tests::trusted_proxy_xff_...`, Postgres `rate_limit_buckets` table |
| **F-09** | P1 | **Fixed** | `23314e6` | `f09_cors_rejects_unlisted_vercel_and_shuttle_origins` (`security_baseline.rs`), `config::tests::production_config_fails_closed_on_missing_or_insecure_values`, `render.yaml` |
| **F-14** | P1 | **Prod Gated** | `23314e6` | HMAC `/auth/otp-login` & `/auth/otp-verify` disabled in production (`OTP_DEV_MODE=false` / `is_production()`); verified in `api_integration.rs` |
| **F-21** | P0 | **Fixed** | `23314e6` | `security-baseline.test.ts`, `auth-google-route.test.ts` (`/api/auth/google` proxies strictly to Rust `/auth/firebase-login`; zero Supabase writes or `AUTH_SECRET` fallback) |
| **F-22** | P0 | **Fixed** | `23314e6` | `auth-google-route.test.ts` (`'01715-883210'` fallback and `body.phone` override removed) |
| **F-23** | P1 | **Fixed** | `23314e6` | `endpoint_authorization_and_idor_matrix_hardened` (`POST /uploads/photo`, `/dispatch/vehicles`, `/dispatch/assign`, `/admin/message`, `/partner/lots` return `401`/`403` before body/multipart parsing) |

---

## 3. Quality Gate Evidence (Re-run on `hardening/phase-1-stop-bleeding`)

- **Rust (`apps/api`):**
  - `cargo fmt --all -- --check` -> PASS (`exit 0`)
  - `cargo clippy --all-targets -- -D warnings` -> PASS (`exit 0`)
  - `DATABASE_URL="postgres://niyamulhasan@127.0.0.1:5432/clean_savar_test" NO_PROXY="127.0.0.1,localhost" no_proxy="127.0.0.1,localhost" http_proxy="" https_proxy="" HTTP_PROXY="" HTTPS_PROXY="" cargo test --locked -- --test-threads=1` -> PASS: **20** unit tests + **4** `api_integration` + **8** `security_baseline` = **32 passed, 0 failed**.
- **Web (`apps/web`, Node v22.22.2):**
  - `npm run typecheck` -> PASS (`tsc --noEmit`)
  - `npm run lint` -> PASS (`eslint .`)
  - `npm test` -> PASS: **8** test files, **57 passed, 0 failed**.
  - `npm run build` -> PASS (`next build`, 20/20 static pages + dynamic `/api/*` routes built cleanly).
- **Core & Mobile (`packages/clean_savar_core`, `apps/mobile`):**
  - `packages/clean_savar_core`: `flutter analyze --no-pub` -> PASS (`No issues found!`; no `test/` directory exists yet).
  - `apps/mobile`: `flutter analyze --no-fatal-infos --no-pub` -> PASS (0 errors/warnings; 5 pre-existing Flutter 3.47 deprecation `info` notices).
  - `apps/mobile`: `flutter test --no-pub` (with proxy env cleared) -> PASS: **18 passed, 0 failed** (`phone_auth_test.dart` + `widget_test.dart`).
- **Exit-criteria grep:** Clean across all tracked source and config files (`apps/`, `packages/`, `render.yaml`, `.env.example`).

---

## 4. Human-Only Actions Checklist (Mandatory Phase 1 Deliverable)

> **Important:** The agent cannot perform credential rotations, external dashboard edits, or history rewrites unilaterally. Complete every item below before considering the production environment clean.

### A. Credential & Key Rotation (Assume All Prior Prod Credentials Exposed)
1. **Rotate Supabase Database Password & Connection Strings:**
   - Rotate the PostgreSQL password in Supabase Dashboard (`Settings -> Database`), update `DATABASE_URL` in Render, Shuttle (`Secrets.toml`), Railway, and local `.env`, and verify `?sslmode=require`.
2. **Rotate Supabase API Keys & Inspect Audit Logs:**
   - Rotate Supabase `anon` and `service_role` keys in Supabase Dashboard (`Settings -> API`).
   - Audit Supabase Auth / Postgres logs and `public.users` / `public.auth_sessions` for unauthorized admin/collector/partner accounts created under the prior permissive `0004` RLS policies or unauthenticated `/api/admin/users` endpoint.
   - Apply `apps/api/migrations/0006_lock_down_rls.sql` to the remote database via the controlled migration pipeline (`cargo run --bin migrate`).
3. **Rotate Backend Session Signing Secret (`AUTH_SECRET`):**
   - Generate a fresh 64+ hex random `AUTH_SECRET` (`openssl rand -hex 32`) and update all backend hosts (invalidating all previously minted sessions/tokens).
4. **Rotate / Restrict Firebase & Google OAuth Credentials:**
   - Restrict Google/Firebase Browser & Android API keys in Google Cloud Console (`APIs & Services -> Credentials`) by HTTP referrer (`CORS_ALLOWED_ORIGINS`), Android package name + SHA-1/SHA-256 release signing certificate fingerprint, and specific enabled APIs (Identity Toolkit / Firebase Auth only).
   - Remove unused OAuth client secrets or rotate `GOOGLE_CLIENT_SECRET` if legacy OAuth web flow is kept; verify authorized redirect URIs contain only real production domains (no `localhost` in prod OAuth client).
5. **Rotate Deployment & Storage Credentials:**
   - Rotate Shuttle deploy keys, Render/Railway/Vercel deploy/API tokens, and any storage/CDN upload keys if shared in previous logs or screenshots.

### B. Android Signing Keystore & Mobile Distribution Setup (For Phase 3 APK Release)
6. **Generate Production Android Release Keystore (Keep Offline / CI Secrets Only):**
   - Run `keytool -genkey -v -keystore clean-savar-release.jks -keyalg RSA -keysize 2048 -validity 10000 -alias clean-savar` outside the git repository.
   - Configure GitHub Actions / local `key.properties` secrets (`KEYSTORE_BASE64`, `KEY_ALIAS`, `KEYSTORE_PASSWORD`, `KEY_PASSWORD`) and register the new **SHA-1 / SHA-256** fingerprint in Firebase Console (`Project Settings -> Your Android App`) so Google/Phone Sign-In works in release APKs.

### C. Production Environment Configuration (`APP_ENV=production`)
7. **Set Required Strict Production Env Vars (API Will Fail Closed Otherwise):**
   - `APP_ENV=production`
   - `FIREBASE_PROJECT_ID=<your-firebase-project-id>` (must match Web/Mobile `firebase_options` & `.env`)
   - `CORS_ALLOWED_ORIGINS=https://<your-exact-web-domain>` (comma-separated HTTPS origins only; no wildcards, no `localhost`)
   - `PUBLIC_UPLOAD_BASE_URL=https://<your-storage-or-api-upload-base>` (HTTPS only; no `localhost`)
   - `TRUSTED_PROXIES=<exact-reverse-proxy-ip-or-cidr>` (required behind Render/Cloudflare/Vercel/Nginx so `X-Forwarded-For` resolves real client IP instead of failing closed)
   - `OTP_DEV_MODE=false`
   - `ADMIN_BOOTSTRAP_PHONES=` (leave empty once initial admin user exists in DB)
8. **Set Web Production Env Vars (Vercel):**
   - `CLEAN_SAVAR_API_URL=https://<your-api-domain>/api/v1` (server proxy target)
   - `NEXT_PUBLIC_API_URL=https://<your-api-domain>/api/v1`
   - `NEXT_PUBLIC_FIREBASE_*` (real web config for the active Firebase project; never fall back to dev strings)
   - Remove `NEXT_PUBLIC_DEV_MASTER_KEY` from Vercel production environment variables.

### D. Git History Scrubbing (Requires Explicit Owner Coordination)
9. **Decide & Execute Git History Cleanup (After Key Rotation):**
   - Because Phase 0 secret scanning detected 45 historical credential/key matches in prior commits and ~79 MB of tracked binary `.apk` blobs in git history (`.apk` removal scheduled in Phase 2/3), run `git filter-repo` / BFG Repo-Cleaner on a coordinated maintenance window **only after** all keys above are rotated and force-push permissions are coordinated across collaborators.

---

## 5. Decisions Needed Before Phase 2

1. **Object Storage Target for Uploads (`F-12`):** Render free tier and Shuttle use ephemeral local disks. Which persistent S3-compatible / GCS / Supabase Storage bucket setup do you want wired into `apps/api/src/routes/uploads.rs` in Phase 2?
2. **APK Hosting / Distribution Channel (`F-11`, `F-25` + User APK Request):** Since Phase 3 will remove committed `.apk` binaries from git (`apps/web/public/` and repo root) and `/download` needs the latest hardened APK from `apps/mobile`, do you prefer **(a) GitHub Releases (`github.com/.../releases/latest/download/...`) with SHA-256 verification** on `/download` (Recommended), or **(b) a dedicated S3/R2/Supabase Storage release bucket URL** configured via `NEXT_PUBLIC_APK_DOWNLOAD_URL`?

---

## 6. Next Phase Plan (Phase 2 — Production Infrastructure, Storage, Migrations & Supply Chain)

- Configure persistent object storage for photo uploads (`F-12`) and delete orphaned photos on account erasure (`POST /api/v1/auth/erase`).
- Remove seeded demo accounts/vehicles from automatic runtime migrations (`F-13`) into an explicit dev-only seed CLI/SQL script.
- Pin Rust Dockerfile with `Cargo.lock` + `--locked`, run migrations via dedicated job/command instead of `init_pool()` (`F-15`), split `/health` liveness vs `/ready` readiness, add pool acquire/statement timeouts, and add scheduled retention purge execution (`F-20`).
- Fix `.github/workflows/ci.yml` (`F-24`) to run all migrations (`0001`–`0006`+), remove `|| cargo test`, enforce `npm audit` / `cargo audit` / `cargo deny` / `gitleaks`, and upgrade vulnerable `apps/web` packages cleanly (`F-17`).
- Proceed to Phase 3 release APK hardening (`build.gradle.kts` strict release signing failure, `ENABLE_DEMO_MODE=false` release workflow, sync web updates into mobile, remove tracked APKs from repo, build & wire the release APK for `/download`).
