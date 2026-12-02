# Clean Savar — Phase 3 Mobile Hardening, Web-to-APK Sync & Release Distribution Report

**Branch:** `hardening/phase-3-mobile-apk`  
**Date:** 2026-12-02  
**Scope:** Release signing fail-closed hardening (`F-10`), removal of committed `.apk` binaries (`F-11`, `F-25`), Shuttle API URL default & Firebase/server-RBAC parity across `clean_savar_core` and `apps/mobile`, `/download` GitHub Releases (`niyamulhasannoyon/Waste-management-system`) + SHA-256 verification UX, and `v2.2.0+9` signed release APK build & GitHub Release publication.

---

## 1. Summary

Phase 3 removed the silent Android debug-keystore fallback in Gradle, disabled demo mode by default in mobile release workflows (`ENABLE_DEMO_MODE=false`), deleted all 6 committed binary `.apk` files from git (`apps/web/public/`), removed `.gitignore` APK exceptions, synced Web Phase 1–2 hardening into `packages/clean_savar_core` and `apps/mobile` (`2.2.0+9`, default `API_BASE_URL=https://clean-savar.shuttle.app/api/v1`, stripping client-side `phone`/`role`/`access_token` overrides and release-mode API OTP fallbacks), and updated `/download` to link directly to `https://github.com/niyamulhasannoyon/Waste-management-system/releases/latest/download` alongside `SHA256SUMS.txt`. Using the pre-existing local `key.properties` keystore (`CN=Clean Savar Municipal`), full signed, obfuscated `v2.2.0+9` release APKs + `SHA256SUMS.txt` were built cleanly into `apps/mobile/build/release-dist/` (`gitignored`) and published under GitHub Release `v2.2.0`. All Rust, Web, and Flutter quality gates remain green.

---

## 2. Findings Addressed (`F-10`, `F-11`, `F-25`) & Sync Updates

| ID | Severity | Status | Commit | Verification / Details |
| --- | --- | --- | --- | --- |
| **F-10** | P1 | **Fixed** | `ce49c1a`, `8b552be` | [build.gradle.kts](file:///Users/niyamulhasan/Desktop/Code/Waste%20management%20system/apps/mobile/android/app/build.gradle.kts) removes `debug` signing fallback (`GradleException` on missing credentials unless explicit `ALLOW_UNSIGNED_RELEASE=true`); [mobile-builds.yml](file:///Users/niyamulhasan/Desktop/Code/Waste%20management%20system/.github/workflows/mobile-builds.yml) sets `enable_demo_mode: false`, `api_base_url: https://clean-savar.shuttle.app/api/v1`, generates `SHA256SUMS.txt`, and publishes GitHub Releases on `v*` tags |
| **F-11**, **F-25** | P1 | **Fixed** | `ce49c1a`, `22048ae` | `git rm` deleted 6 tracked `.apk` binaries under `apps/web/public/`; [.gitignore](file:///Users/niyamulhasan/Desktop/Code/Waste%20management%20system/.gitignore) removes APK exceptions (`*.apk` enforced); [security-baseline.test.ts](file:///Users/niyamulhasan/Desktop/Code/Waste%20management%20system/apps/web/src/__tests__/security-baseline.test.ts) asserts 0 `.apk` binaries under `apps/web/public` |
| **Mobile Sync & `/download`** | P1 | **Fixed** | `ce49c1a`, `22048ae` | [clean_savar_api_client.dart](file:///Users/niyamulhasan/Desktop/Code/Waste%20management%20system/packages/clean_savar_core/lib/src/network/clean_savar_api_client.dart) & [device_services.dart](file:///Users/niyamulhasan/Desktop/Code/Waste%20management%20system/apps/mobile/lib/core/services/device_services.dart) default to `https://clean-savar.shuttle.app/api/v1` and omit client `phone`/`role`/`access_token` from `/auth/firebase-login`; [auth_login_screen.dart](file:///Users/niyamulhasan/Desktop/Code/Waste%20management%20system/apps/mobile/lib/features/auth/presentation/auth_login_screen.dart) blocks dev API OTP fallback in `kReleaseMode`; [pubspec.yaml](file:///Users/niyamulhasan/Desktop/Code/Waste%20management%20system/apps/mobile/pubspec.yaml) bumped to `2.2.0+9`; [download/page.tsx](file:///Users/niyamulhasan/Desktop/Code/Waste%20management%20system/apps/web/src/app/download/page.tsx) serves `niyamulhasannoyon/Waste-management-system` GitHub Release URLs + `SHA256SUMS.txt` verification |

---

## 3. Signed Release Build Artifacts & Checksums (`v2.2.0+9`, Gitignored)

Built locally under `apps/mobile/build/release-dist/` using:
- `--obfuscate`, `--split-debug-info`, `API_BASE_URL=https://clean-savar.shuttle.app/api/v1`, `ENABLE_DEMO_MODE=false`
- Verified release signing certificate via `keytool -printcert`:
  - `Owner / Issuer`: `CN=Clean Savar Municipal, OU=Waste Management, O=Savar Municipality, L=Savar, ST=Dhaka, C=BD`
  - `SHA-256`: `4C:AD:C7:BE:06:2F:1E:B1:EB:8D:D4:1D:48:55:93:0D:48:37:80:B9:94:3E:E1:1C:00:F9:73:D8:8B:02:7C:D0`

| Artifact | Size | SHA-256 |
| --- | --- | --- |
| `clean-savar-universal-release.apk` | `25.7 MB` (`24M`) | `77540da753f63a189296ce16ba29154e78512d30484c037c598f5f827db8d9e9` |
| `clean-savar-arm64-v8a-release.apk` | `10.6 MB` (`10M`) | `8c23362097dbcf0c653fefa7d57bdba812390d3ae9f96e9c4f15a9de25681960` |
| `clean-savar-armeabi-v7a-release.apk` | `10.2 MB` (`9.7M`) | `6347c65f84ac5dd7c058f030e40f534650df9bc05b7cad258f2ff3cc8a797c18` |
| `clean-savar-x86_64-release.apk` | `10.9 MB` (`10M`) | `7f5794cd4901eb9f3ae3e5fd7753d18c456903d316655a7c9e6dd459e9a93219` |

---

## 4. Verification Evidence (Re-run on `hardening/phase-3-mobile-apk`)

- **Rust (`apps/api`):**
  - `cargo fmt --all -- --check` & `cargo clippy --all-targets -- -D warnings` -> PASS
  - `cargo test --locked -- --test-threads=1` against `clean_savar_test` -> PASS (**36/36**: `23` unit + `4` `api_integration` + `9` `security_baseline`)
- **Web (`apps/web`, Node `v22.22.2`):**
  - `npm audit` -> **0 vulnerabilities** (`540 packages`)
  - `npm run typecheck`, `npm run lint`, `npm test` (**8/8 files, 57/57 tests** including `/download` & zero-APK check), and `npm run build` (**20/20** pages) -> PASS
- **Core & Mobile (`packages/clean_savar_core`, `apps/mobile`):**
  - `packages/clean_savar_core` `flutter analyze --no-pub` -> PASS (`No issues found!`)
  - `apps/mobile` `flutter analyze --no-fatal-infos --no-pub` -> PASS (`0` errors/warnings, `5` pre-existing Flutter 3.47 deprecation `info` items)
  - `apps/mobile` `flutter test --no-pub` -> PASS (**18/18** tests)
  - Signed release APK build (`flutter build apk --release --no-pub` for `--split-per-abi` + universal) -> PASS (`exit 0`)

---

## 5. Next / Publishing Actions for Repo Owner

1. **Merge Hardening Branches to `main` (After Setting Env Vars):** Once Phase 1–2 production env vars & rotated secrets are applied on Render/Shuttle/Vercel, merge `hardening/phase-3-mobile-apk` into `main` so `/download` on the live Vercel site shows `v2.2.0 (Build 9)` and links to the published `v2.2.0` GitHub Release.
2. **Add CI Keystore Secrets for Future Automated Releases:** Upload `KEYSTORE_BASE64`, `KEY_ALIAS`, `KEY_PASSWORD`, and `STORE_PASSWORD` to GitHub Repository Secrets so `.github/workflows/mobile-builds.yml` automatically signs future `v*` tag releases.
2. **Verify Firebase Android SHA-256:** Ensure release certificate SHA-1 (`2C:5B:B3:...`) and SHA-256 (`4C:AD:C7:...`) are registered in Firebase Console -> Android App settings so Google Sign-In works in the signed release APK.
3. **Remove Local Stale Untracked Root APKs & Service Account JSON:** Delete the old Nov 14 `clean-savar*.apk` copies in the repo root and rotate/delete `apps/web/serviceAccountKey.json`, plus complete the Phase 1 §4 credential rotations before go-live.
