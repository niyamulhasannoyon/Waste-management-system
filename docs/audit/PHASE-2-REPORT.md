# Clean Savar — Phase 2 Infrastructure, Storage, Migrations & Supply Chain Report

**Branch:** `hardening/phase-2-infra-storage`  
**Date:** 2026-12-02  
**Scope:** Persistent photo storage & erasure cleanup (`F-12`), demo seed separation (`F-13`), Docker/pool/migration reproducibility & liveness/readiness split (`F-15`), scheduled PII retention purge (`F-20`), CI migration/security pipeline fixes (`F-24`), and Web dependency vulnerability remediation (`F-17`).

---

## 1. Summary

Phase 2 hardened runtime infrastructure, persistence, and CI supply-chain reproducibility. Ephemeral local-disk uploads are now rejected in production unless configured with `STORAGE_DRIVER=supabase` or `STORAGE_DRIVER=s3` (AWS SigV4), and user erasure/retention purges delete associated uploaded photos from storage. Demo fixtures from `0002` are stripped cleanly by migration `0007` (preserving all 15 canonical Savar wards) and moved to an opt-in `scripts/seed_dev.sql`. Database migrations now run exclusively via the `migrate` binary with a Postgres advisory lock, connection pools enforce bounded acquire/statement timeouts, `/health` and `/ready` are split, background retention cleanup is scheduled, `Dockerfile` / `.github/workflows/ci.yml` pin `Cargo.lock` and apply all migrations, and `npm audit` across all 540 Web packages reports **0 vulnerabilities**.

---

## 2. Findings Addressed (`F-12`, `F-13`, `F-15`, `F-17`, `F-20`, `F-24`)

| ID | Severity | Status | Commit | Verification / Test |
| --- | --- | --- | --- | --- |
| **F-12** | P1 | **Fixed** | `e29a21e` | `apps/api/src/storage.rs` (`Local`/`Supabase`/`S3` SigV4); `production_config_fails_closed_on_missing_or_insecure_values` (rejects `STORAGE_DRIVER=local` in prod); `supabase_storage_put_and_delete_roundtrip`, `s3_storage_signs_requests_and_roundtrips`, and `otp_rbac_pickup_masking_and_account_erasure_work_end_to_end` (verifies `POST /auth/erase` deletes uploaded photo assets) |
| **F-13** | P1 | **Fixed** | `a8a5cb6`, `e29a21e` | [0007_strip_demo_fixtures.sql](file:///Users/niyamulhasan/Desktop/Code/Waste%20management%20system/apps/api/migrations/0007_strip_demo_fixtures.sql), [seed_dev.sql](file:///Users/niyamulhasan/Desktop/Code/Waste%20management%20system/scripts/seed_dev.sql), `f13_demo_accounts_stripped_while_wards_preserved` (`security_baseline.rs`) |
| **F-15** | P1 | **Fixed** | `e29a21e`, `f1ec7fd` | `init_pool_with_config` (acquire timeout `5s`, statement timeout `10s`, idle `300s`), `run_migrations` + Postgres advisory lock in `src/bin/migrate.rs` only; `/health` (liveness) vs `/ready` (PostGIS + schema check) verified in `health_openapi_and_security_headers_work_against_postgis`; `apps/api/Dockerfile` & root `Dockerfile` pin `Cargo.lock` + `--locked` and build both `clean-savar-api` and `clean-savar-migrate`; `render.yaml` sets `preDeployCommand: clean-savar-migrate` |
| **F-17** | P1 | **Fixed** | `c36530b` | Removed unused `firebase-admin` package & dead `src/lib/firebase-admin.ts`; added patched overrides (`@grpc/grpc-js >=1.14.7`, `postcss >=8.5.34`, `websocket-driver >=0.8.3`) and ran `npm audit fix` -> `npm audit` and `npm audit --omit=dev` both return **0 vulnerabilities** across 540 packages |
| **F-20** | P1 | **Fixed** | `e29a21e` | Shared `execute_retention_purge` (clears expired `dump_reports.photo_urls`, deletes storage objects, calls `purge_expired_pii($1)`, writes `audit_logs`) + periodic `spawn_retention_purge_task` wired into `server.rs` and `main.rs` via `RETENTION_PURGE_INTERVAL_HOURS` |
| **F-24** | P1 | **Fixed** | `f1ec7fd` | [ci.yml](file:///Users/niyamulhasan/Desktop/Code/Waste%20management%20system/.github/workflows/ci.yml) loops sorted `apps/api/migrations/*.sql`, removes `|| cargo test` fallback (`--locked`), removes `cargo generate-lockfile`, adds `cargo deny check`, and enforces strict `npm audit --omit=dev --audit-level=high` |

---

## 3. Verification Evidence (Re-run on `hardening/phase-2-infra-storage`)

- **Rust (`apps/api`):**
  - `cargo fmt --all -- --check` -> PASS (`exit 0`)
  - `cargo clippy --all-targets -- -D warnings` -> PASS (`exit 0`)
  - `cargo run --locked --bin migrate` against `clean_savar_test` -> Applied `0007_strip_demo_fixtures.sql` under advisory lock; `Seeded wards count: 15`, `19` public tables verified.
  - `DATABASE_URL="postgres://niyamulhasan@127.0.0.1:5432/clean_savar_test" NO_PROXY="127.0.0.1,localhost" no_proxy="127.0.0.1,localhost" http_proxy="" https_proxy="" HTTP_PROXY="" HTTPS_PROXY="" cargo test --locked -- --test-threads=1` -> PASS: **23** unit tests + **4** `api_integration` + **9** `security_baseline` = **36 passed, 0 failed**.
- **Web (`apps/web`, Node `v22.22.2`):**
  - `npm audit` & `npm audit --omit=dev` -> **0 vulnerabilities** (`540 packages` audited)
  - `npm run typecheck` -> PASS (`tsc --noEmit`)
  - `npm run lint` -> PASS (`eslint .`)
  - `npm test` -> PASS: **8** test files, **57 passed, 0 failed**
  - `npm run build` -> PASS (`next build`, `20/20` static + dynamic routes built cleanly)
- **Core & Mobile (`packages/clean_savar_core`, `apps/mobile`):**
  - `packages/clean_savar_core` `flutter analyze --no-pub` -> PASS (`No issues found!`)
  - `apps/mobile` `flutter analyze --no-fatal-infos --no-pub` -> PASS (`0` errors/warnings; `5` pre-existing Flutter 3.47 deprecation `info` notices)
  - `apps/mobile` `flutter test --no-pub` -> PASS: **18 passed, 0 failed**.

---

## 4. Production Deployment Additions Required (`APP_ENV=production`)

When deploying Phase 2 backend builds, set one of these storage configurations in Render / Shuttle / Railway:
- **Option A — Supabase Storage (`STORAGE_DRIVER=supabase`, recommended):**
  - `STORAGE_DRIVER=supabase`
  - `SUPABASE_URL=https://<your-project>.supabase.co`
  - `SUPABASE_SERVICE_ROLE_KEY=<rotated-service-role-key>`
  - `SUPABASE_STORAGE_BUCKET=reports`
  - `PUBLIC_UPLOAD_BASE_URL=https://<your-project>.supabase.co/storage/v1/object/public/reports`
- **Option B — S3-Compatible (`STORAGE_DRIVER=s3`, e.g. Cloudflare R2 / AWS S3):**
  - `STORAGE_DRIVER=s3`, `S3_ENDPOINT=https://...`, `S3_BUCKET=...`, `S3_REGION=auto`, `S3_ACCESS_KEY_ID=...`, `S3_SECRET_ACCESS_KEY=...`, `PUBLIC_UPLOAD_BASE_URL=https://...`
- **Migrations:** Run `clean-savar-migrate` (handled automatically on Render via `preDeployCommand: clean-savar-migrate` in `render.yaml`) before starting API workers.

---

## 5. Next Phase Plan (Phase 3 — Mobile Hardening, Web-to-APK Sync & Release APK Build)

On `hardening/phase-3-mobile-apk`:
1. **Android Build & CI Hardening (`F-10`):**
   - Remove the debug keystore fallback in [build.gradle.kts](file:///Users/niyamulhasan/Desktop/Code/Waste%20management%20system/apps/mobile/android/app/build.gradle.kts) so missing release signing config fails closed (except debug builds).
   - Change `.github/workflows/mobile-builds.yml` `enable_demo_mode` default to `false` and remove hardcoded Render URL defaults without explicit input/secret.
2. **Sync Web Security/Feature Behavior into Mobile App:**
   - Ensure mobile `pubspec.yaml` / build version (`2.1.0` / build `8+`) reflects Phase 1–2 hardening (Google Sign-In strictly through Firebase Auth `signInWithCredential`, zero `dev_token:`/`app_verified:`, strict server RBAC roles matching web portals, consistent API error & tracking UX).
3. **Eliminate Committed `.apk` Binaries from Repo (`F-11`, `F-25`) & Release Latest APK for `/download`:**
   - Remove committed `.apk` binaries from git (`clean-savar*.apk` in repo root and `apps/web/public/`, `apps/web/public/downloads/`) and remove `.apk` un-ignore exceptions from `.gitignore`.
   - Update `/download` (`apps/web/src/app/download/page.tsx`) to link to the configurable GitHub Releases APK URL (`NEXT_PUBLIC_APK_DOWNLOAD_URL` / GitHub Releases `latest/download`) + SHA-256 verification instructions & real live API feedback rather than `dev-store.ts` local counters.
   - Build a clean local release APK artifact (`flutter build apk --release --dart-define=ENABLE_DEMO_MODE=false`) for inspection/release publishing and verify whether a release `key.properties` keystore is available on disk before signing.
