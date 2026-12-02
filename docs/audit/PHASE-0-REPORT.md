# Clean Savar — Phase 0 Audit & Baseline Report

**Branch:** `hardening/phase-0-baseline`  
**Date:** 2026-12-02  
**Scope:** Baseline verification, §2 missing-file audit, `config.rs` audit, security/supply-chain scans, local exploit-proof regression tests (`F-01`..`F-09`, `F-21`..`F-23`), and endpoint authorization/IDOR matrix.

---

## 1. Summary

All §2 files (`config.rs`, `.env.example`, `.github/workflows/ci.yml`, `Cargo.lock`, `package-lock.json`) are present in git, though CI omits migrations `0004` and `0005`. Baseline quality gates are **red** before any code changes (`cargo fmt`, `cargo clippy`, 1 Rust unit test, 2 Rust integration tests, 1 Web Vitest test, `npm audit` 7 advisories, and 9 Flutter tests fail). Every P0 finding (`F-01`..`F-08`) plus `F-09` and newly discovered `F-21`..`F-24` were reproduced locally against an isolated local PostgreSQL 16 + PostGIS 3.7.0 test database (`clean_savar_test`) and mocked/in-process servers.

---

## 2. §2 Missing Files & `config.rs` Audit

| File | Present in Git? | Notes |
| --- | --- | --- |
| `apps/api/src/config.rs` | Yes | Audited below (multiple fail-closed gaps) |
| `.env.example` | Yes | Contains no real secrets; missing `FIREBASE_PROJECT_ID`, `SUPABASE_*` |
| `.github/workflows/ci.yml` | Yes | **Gap (`F-24`)**: applies only `0001`–`0003`, omitting `0004` and `0005`; uses `cargo test --locked \|\| cargo test` fallback |
| `apps/api/Cargo.lock` | Yes | Present and tracked |
| `apps/web/package-lock.json` | Yes | Present and tracked |

### `apps/api/src/config.rs` Audit Findings
1. **Production defaults do not fail closed:** `firebase_project_id` defaults to `"clean-savar"` (`L87-90`), `public_upload_base_url` defaults to `"http://localhost:8000/uploads"` (`L96-97`), and `cors_allowed_origins` defaults to `https://clean-savar.web.app,http://localhost:3000,http://127.0.0.1:3000` (`L103-108`) even when `APP_ENV=production`.
2. **Insecure CORS origins permitted in production:** `cors_allowed_origins` only rejects `"*"` (`L110-112`), allowing `http://` and `localhost` origins in `APP_ENV=production`.
3. **Silent parse fallbacks:** `parse_i64_val` (`L181-183`) and `parse_f64_val` (`L185-189`) silently fall back to defaults on invalid env values instead of failing closed at startup.
4. **Placeholder check incomplete:** `AUTH_SECRET` rejects `replace_with_` (`L67`), but does not reject the hardcoded dev secret string (`clean-savar-local-dev-only-secret-...`) if copied into production.
5. **Unnormalized/unvalidated bootstrap list:** `ADMIN_BOOTSTRAP_PHONES` (`L133-138`) is not validated at startup and remains active in `production`.
6. **Shuttle coupling:** `from_secrets_and_env` (`L166`) directly depends on `shuttle_runtime::SecretStore`.

---

## 3. Environment & Tooling Constraints Observed

- `docker` is not installed on this workstation; local `postgresql@16` with `postgis 3.7.0` and `pgcrypto 1.3` on `127.0.0.1:5432` was used via a dedicated isolated `clean_savar_test` database.
- Local `.env` and `Secrets.toml` point `DATABASE_URL` to a remote Supabase pooler (`aws-1-ap-southeast-1.pooler.supabase.com`); per Rule 4, **no commands or tests were run against `.env`, `Secrets.toml`, or any remote endpoint**. All Rust tests explicitly set `DATABASE_URL=postgres://niyamulhasan@127.0.0.1:5432/clean_savar_test`.
- `gitleaks`, `cargo-audit`, and `cargo-deny` binaries are not installed locally, and outbound Homebrew/HTTPS installs fail in this environment (`curl: (60)` local proxy cert). `apps/api/deny.toml` was added as required, and a full Python regex secret scan across tracked files + entire `git log --all -p` was executed and saved under `docs/audit/baseline/secret-scan.txt` (redacted metadata only).

---

## 4. Baseline Quality Gate & Scan Results

All full logs are saved under `docs/audit/baseline/`:

| Gate | Status | Key Output / Failure | Evidence File |
| --- | --- | --- | --- |
| `cargo fmt --all -- --check` | **FAIL** | Formatting diffs in `migrate.rs`, `server.rs`, `config.rs`, `db.rs`, `firebase_auth.rs` | `docs/audit/baseline/rust-fmt.txt` |
| `cargo clippy --all-targets -- -D warnings` | **FAIL** | 3 errors (`type_complexity`, `collapsible_if` in `firebase_auth.rs`; `too_many_arguments` in `routes/auth.rs`) | `docs/audit/baseline/rust-clippy.txt` |
| `cargo test --locked --lib` | **FAIL** | 16 passed, **1 failed** (`db::tests::validates_uploaded_photo_urls_only`: expected `/uploads/...`, got `http://localhost:8080/uploads/...`) | `docs/audit/baseline/rust-unit-tests.txt` |
| `cargo test --locked --test api_integration` | **FAIL** | 2 passed, **2 failed** (`otp_rbac_pickup_masking...` got `403`, `phone_login_verifies...` got `415` due to arg order bug in test) | `docs/audit/baseline/rust-integration-tests.txt` |
| `apps/web` `typecheck` & `lint` & `build` | **PASS** | `tsc --noEmit`, `eslint .`, `next build` all exit 0 | `docs/audit/baseline/web-checks.txt` |
| `apps/web` `npm test` | **FAIL** | 49 passed, **1 failed** (`src/__tests__/rbac.test.tsx:134` `isDeveloperUser` mismatch) | `docs/audit/baseline/web-checks.txt` |
| `apps/web` `npm audit --omit=dev` | **FAIL** | 7 vulnerabilities (1 moderate, 5 high, 1 critical: `websocket-driver`, `postcss`/`next`, `@grpc/grpc-js`/`firebase`) | `docs/audit/baseline/web-npm-audit.txt` |
| `clean_savar_core` `flutter analyze --no-pub` | **PASS** | 0 issues | `docs/audit/baseline/flutter-core-analyze.txt` |
| `apps/mobile` `flutter analyze --no-pub` | **WARN** | 5 deprecation `info` items (0 errors) | `docs/audit/baseline/flutter-mobile-analyze.txt` |
| `apps/mobile` `flutter test --no-pub` | **FAIL** | 9 passed, **9 failed** (role/demo/widget expectation drift; requires `http_proxy=""` locally for dart VM service WS) | `docs/audit/baseline/flutter-mobile-test.txt` |
| Secret & history scan | **FINDINGS** | 45 history matches + tracked hardcoded Supabase URLs/anon JWT, Google API key, `dev_token:`, `NEXT_PUBLIC_DEV_MASTER_KEY`, plus `AUTH_SECRET` fallback in `google/route.ts` | `docs/audit/baseline/secret-scan.txt` |
| `gitleaks` / `cargo-audit` / `cargo-deny` | **NOT INSTALLED** | Binaries absent locally; `apps/api/deny.toml` created for CI/local use once available | `apps/api/deny.toml` |

---

## 5. Reproduced Findings & New Findings Discovered

All baseline exploit-proof tests in [security_baseline.rs](file:///Users/niyamulhasan/Desktop/Code/Waste%20management%20system/apps/api/tests/security_baseline.rs) (8/8 passed) and [security-baseline.test.ts](file:///Users/niyamulhasan/Desktop/Code/Waste%20management%20system/apps/web/src/__tests__/security-baseline.test.ts) (3/3 passed) currently **PASS** against the unhardened code:

| ID | Severity | Reproduced? | Evidence / Test |
| --- | --- | --- | --- |
| **F-01** | P0 | **Yes** | `f01_dev_token_bypass_grants_admin_session_in_production_config` (`dev_token:+8801711240100:...` yields `200` admin session even with `APP_ENV=production` and `otp_dev_mode=false`) |
| **F-02** | P0 | **Yes** | `f02_unsigned_jwt_accepted_without_signature_verification` (`alg:none` unsigned JWT accepted by `FirebaseVerifier::verify_id_token`) |
| **F-03** | P0 | **Yes** | `f03_client_supplied_phone_claims_seeded_admin_account` (JWT without `phone_number` + `phone: "01711-240100"` returns admin session) |
| **F-04** | P0 | **Yes** | `f04_client_role_and_email_privilege_escalation` (`role: "collector"` grants collector + links `SV-CMP-03`; hardcoded email grants `admin`) |
| **F-05** | P0 | **Yes** | `F-05 baseline` in `security-baseline.test.ts` (`/api/admin/users` `GET`/`POST` succeed with no auth using hardcoded Supabase anon key; `POST` defaults `role: 'admin'`) |
| **F-06** | P0 | **Yes** | `f06_permissive_rls_policies_present_in_database` (4 permissive `USING (true)` / `WITH CHECK (true)` policies confirmed in `pg_policies`) |
| **F-07** | P0 | **Yes** | `F-07 baseline` in `security-baseline.test.ts` + inspection of `DevAuthGate.tsx` (`NEXT_PUBLIC_DEV_MASTER_KEY` / `'savar-dev-2026'` fallback + hardcoded email list) |
| **F-08** | P0/P1 | **Yes** | `f08_missing_connect_info_collapses_rate_limit_into_global_unknown_bucket` (without `ConnectInfo`, 21st request across distinct `X-Forwarded-For` IPs hits `429` on `"unknown"`) |
| **F-09** | P1 | **Yes** | `f09_cors_allows_arbitrary_vercel_and_shuttle_origins` (`https://evil-phishing-clone.vercel.app` receives `access-control-allow-origin`) |
| **F-21** *(New)* | P0 | **Yes** | `apps/web/src/app/api/auth/google/route.ts:33-35` has a hardcoded fallback `AUTH_SECRET` and mints sessions directly into Supabase `auth_sessions` & `users` (allowing `collector`/`partner` role assignment). Verified in `security-baseline.test.ts`. |
| **F-22** *(New)* | P0 | **Yes** | `apps/web/src/app/api/auth/google/route.ts:148` defaults missing phone numbers to `'01715-883210'`, causing account collision/hijack on Google login without phone. Verified in `security-baseline.test.ts`. |
| **F-23** *(New)* | P1 | **Yes** | Axum `Multipart` (`POST /api/v1/uploads/photo`) and `Json` extractors (`POST /dispatch/vehicles`, `/dispatch/assign`, `/admin/message`, `/partner/lots`) parse/buffer bodies *before* `require_role` executes, returning `400`/`422` to unauthenticated callers instead of `401`. Observed in endpoint matrix test. |
| **F-24** *(New)* | P1 | **Yes** | `.github/workflows/ci.yml` applies only migrations `0001`–`0003`, skipping `0004` and `0005`. |
| **F-25** *(New)* | P1 | **Yes** | Tracked `clean-savar*.apk` files also exist in the repository root (3 APKs totaling ~79 MB) in addition to `apps/web/public/`. |

---

## 6. Residual Risk & Next Phase Plan

- **Current state:** No application production behavior was altered in Phase 0; only `apps/api/deny.toml`, baseline tests (`apps/api/tests/security_baseline.rs`, `apps/web/src/__tests__/security-baseline.test.ts`), and `docs/audit/` artifacts were added.
- **Ready for Phase 1:** Upon your confirmation, Phase 1 will branch `hardening/phase-1-stop-bleeding` and systematically fix all P0s (`F-01`..`F-08`, `F-21`, `F-22`) plus `F-09`, inverting the baseline tests to assert denial (`401`/`403`/`429`) and delivering the §4 human-only action checklist.

### Decisions Requested Before Phase 1
1. **Dev Console (`F-07`):** Should `/dev-admin` be **(a) removed from production builds** (`notFound()` in prod + build-excluded, recommended for immediate Phase 1 hardening) or **(b) rebuilt as `/admin` features** backed by real Rust API endpoints?
2. **Google Sign-In (`F-02`, `F-21`, `F-22`):** Should Google Sign-In be **routed strictly through Firebase Auth** (so the single Rust Firebase ID token verifier handles everything, recommended) or kept as a separate Google OAuth flow without phone auto-login?
3. **HMAC OTP endpoints (`/auth/otp-login`, `/auth/otp-verify`) (`F-14`):** Since no SMS gateway is wired, should we **remove/disable the HMAC OTP endpoints in production** (`F-14`) or keep them gated behind a non-prod feature flag until an SMS provider is chosen?
