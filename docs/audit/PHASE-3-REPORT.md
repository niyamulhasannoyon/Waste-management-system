# Clean Savar — Phase 3 Mobile Hardening, Web-to-APK Sync & Release Distribution Report

**Branch:** `hardening/phase-3-mobile-apk`  
**Date:** 2026-12-02  
**Scope:** Release signing fail-closed hardening (`F-10`), removal of committed `.apk` binaries (`F-11`, `F-25`), Shuttle API URL default & Firebase/server-RBAC parity across `clean_savar_core` and `apps/mobile`, `/download` GitHub Releases + SHA-256 verification UX, and `v2.1.0+8` release APK build.

---

## 1. Summary

Phase 3 removed the silent Android debug-keystore fallback in Gradle, disabled demo mode by default in mobile release workflows (`ENABLE_DEMO_MODE=false`), deleted all 6 committed binary `.apk` files from git (`apps/web/public/`), removed `.gitignore` APK exceptions, synced Web Phase 1–2 hardening into `packages/clean_savar_core` and `apps/mobile` (`2.1.0+8`, default `API_BASE_URL=https://clean-savar.shuttle.app/api/v1`, stripping client-side `phone`/`role`/`access_token` overrides and release-mode API OTP fallbacks), and updated `/download` to link directly to GitHub Releases alongside `SHA256SUMS.txt`. Using the pre-existing local `key.properties` keystore (`CN=Clean Savar Municipal`), full signed, obfuscated `v2.1.0+8` release APKs + `SHA256SUMS.txt` were built cleanly into `apps/mobile/build/release-dist/` (`gitignored`). All Rust, Web, and Flutter quality gates remain green.

---

## 2. Findings Addressed (`F-10`, `F-11`, `F-25`) & Sync Updates

| ID | Severity | Status | Commit | Verification / Details |
| --- | --- | --- | --- | --- |
| **F-10** | P1 | **Fixed** | `ce49c1a`, `8b552be` | [build.gradle.kts](file:///Users/niyamulhasan/Desktop/Code/Waste%20management%20system/apps/mobile/android/app/build.gradle.kts) removes `debug` signing fallback (`GradleException` on missing credentials unless explicit `ALLOW_UNSIGNED_RELEASE=true`); [mobile-builds.yml](file:///Users/niyamulhasan/Desktop/Code/Waste%20management%20system/.github/workflows/mobile-builds.yml) sets `enable_demo_mode: false`, `api_base_url: https://clean-savar.shuttle.app/api/v1`, generates `SHA256SUMS.txt`, and publishes GitHub Releases on `v*` tags |
| **F-11**, **F-25** | P1 | **Fixed** | `ce49c1a`, `22048ae` | `git rm` deleted 6 tracked `.apk` binaries under `apps/web/public/`; [.gitignore](file:///Users/niyamulhasan/Desktop/Code/Waste%20management%20system/.gitignore) removes APK exceptions (`*.apk` enforced); [security-baseline.test.ts](file:///Users/niyamulhasan/Desktop/Code/Waste%20management%20system/apps/web/src/__tests__/security-baseline.test.ts) asserts 0 `.apk` binaries under `apps/web/public` |
| **Mobile Sync & `/download`** | P1 | **Fixed** | `ce49c1a`, `22048ae` | [clean_savar_api_client.dart](file:///Users/niyamulhasan/Desktop/Code/Waste%20management%20system/packages/clean_savar_core/lib/src/network/clean_savar_api_client.dart) & [device_services.dart](file:///Users/niyamulhasan/Desktop/Code/Waste%20management%20system/apps/mobile/lib/core/services/device_services.dart) default to `https://clean-savar.shuttle.app/api/v1` and omit client `phone`/`role`/`access_token` from `/auth/firebase-login`; [auth_login_screen.dart](file:///Users/niyamulhasan/Desktop/Code/Waste%20management%20system/apps/mobile/lib/features/auth/presentation/auth_login_screen.dart) blocks dev API OTP fallback in `kReleaseMode`; [pubspec.yaml](file:///Users/niyamulhasan/Desktop/Code/Waste%20management%20system/apps/mobile/pubspec.yaml) bumped to `2.1.0+8`; [download/page.tsx](file:///Users/niyamulhasan/Desktop/Code/Waste%20management%20system/apps/web/src/app/download/page.tsx) serves GitHub Release URLs + `SHA256SUMS.txt` verification |

---

## 3. Signed Release Build Artifacts & Checksums (`v2.1.0+8`, Gitignored)

Built locally under `apps/mobile/build/release-dist/` using:
- `--obfuscate`, `--split-debug-info`, `API_BASE_URL=https://clean-savar.shuttle.app/api/v1`, `ENABLE_DEMO_MODE=false`
- Verified release signing certificate via `keytool -printcert`:
  - `Owner / Issuer`: `CN=Clean Savar Municipal, OU=Waste Management, O=Savar Municipality, L=Savar, ST=Dhaka, C=BD`
  - `SHA-256`: `4C:AD:C7:BE:06:2F:1E:B1:EB:8D:D4:1D:48:55:93:0D:48:37:80:B9:94:3E:E1:1C:00:F9:73:D8:8B:02:7C:D0`

| Artifact | Size | SHA-256 |
| --- | --- | --- |
| `clean-savar-universal-release.apk` | `25.7 MB` (`24M`) | `6b02d42bc01a9de57b97c99cd0801e864f9de716f08b4f4d4e12d35172940fa0` |
| `clean-savar-arm64-v8a-release.apk` | `10.6 MB` (`10M`) | `84f8bef9f846a3decbc280ce0acfe8fca157d918f161e994a4926504d0f434a5` |
| `clean-savar-armeabi-v7a-release.apk` | `10.2 MB` (`9.7M`) | `81491cc64aa46254a90ac142dbb93d3d82c2669bee711124c49cf26d0437eb7f` |
| `clean-savar-x86_64-release.apk` | `10.9 MB` (`10M`) | `7eaa01f4ad1e2c14f33aec77c5d89aa8d0143f3c933f7a44c08759597b6997d` |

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

1. **Publish the APK Release on GitHub:** After merging the hardening branches into `main`, either upload the files in `apps/mobile/build/release-dist/` (`clean-savar-*-release.apk` + `SHA256SUMS.txt`) to GitHub Release tag `v2.1.0`, **or** add GitHub Actions secrets (`KEYSTORE_BASE64`, `KEY_ALIAS`, `KEY_PASSWORD`, `STORE_PASSWORD`) and push tag `v2.1.0` so `.github/workflows/mobile-builds.yml` builds and publishes them automatically — `/download` already points to `releases/latest/download/`.
2. **Verify Firebase Android SHA-256:** Ensure release certificate SHA-1 (`2C:5B:B3:...`) and SHA-256 (`4C:AD:C7:...`) are registered in Firebase Console -> Android App settings so Google Sign-In works in the signed release APK.
3. **Remove Local Stale Untracked Root APKs & Service Account JSON:** Delete the old Nov 14 `clean-savar*.apk` copies in the repo root and rotate/delete `apps/web/serviceAccountKey.json`, plus complete the Phase 1 §4 credential rotations before go-live.
