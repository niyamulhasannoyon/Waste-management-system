import fs from 'node:fs';
import path from 'node:path';
import { describe, it, expect, vi, afterEach } from 'vitest';
import { GET as adminUsersGet, POST as adminUsersPost } from '@/app/api/admin/users/route';
import { POST as googleAuthPost } from '@/app/api/auth/google/route';
import { isAllowedDevEmail } from '@/lib/dev-store';

describe('Phase 1 Security Hardening Regression Tests (Web)', () => {
  const originalFetch = global.fetch;

  afterEach(() => {
    global.fetch = originalFetch;
    vi.restoreAllMocks();
    vi.unstubAllEnvs();
  });

  it('F-05 fixed: /api/admin/users rejects unauthenticated requests (401) and proxies authenticated calls to Rust API', async () => {
    const fetchSpy = vi.fn();
    global.fetch = fetchSpy as typeof fetch;

    const unauthGet = await adminUsersGet(new Request('http://localhost:3000/api/admin/users'));
    expect(unauthGet.status).toBe(401);
    expect(fetchSpy).not.toHaveBeenCalled();

    const unauthPost = await adminUsersPost(
      new Request('http://localhost:3000/api/admin/users', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ phone: '01715883299', full_name: 'Unauth Admin' }),
      }),
    );
    expect(unauthPost.status).toBe(401);
    expect(fetchSpy).not.toHaveBeenCalled();

    let capturedUrl = '';
    let capturedAuth = '';
    global.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      capturedUrl = String(input);
      const h = init?.headers as Record<string, string>;
      capturedAuth = h?.Authorization || '';
      return new Response(JSON.stringify([{ id: 'u1', phone: '01711-240100', role: 'admin' }]), {
        status: 200,
        headers: { 'Content-Type': 'application/json' },
      });
    }) as typeof fetch;

    const authGet = await adminUsersGet(
      new Request('http://localhost:3000/api/admin/users?role=admin', {
        headers: { Authorization: 'Bearer cs_valid_admin_token' },
      }),
    );
    expect(authGet.status).toBe(200);
    expect(capturedUrl).toMatch(/\/api\/v1\/admin\/users\?role=admin$/);
    expect(capturedUrl).not.toContain('supabase.co');
    expect(capturedAuth).toBe('Bearer cs_valid_admin_token');
  });

  it('F-07 fixed: client email allowlist always returns false and /dev-admin layout calls notFound() in production', async () => {
    expect(isAllowedDevEmail('niyamulhasanbd@gmail.com')).toBe(false);
    expect(isAllowedDevEmail('random@example.com')).toBe(false);

    vi.stubEnv('NODE_ENV', 'production');
    const notFoundErr = new Error('NEXT_NOT_FOUND');
    vi.doMock('next/navigation', () => ({
      notFound: () => {
        throw notFoundErr;
      },
    }));
    const { default: DevAdminLayout } = await import('@/app/dev-admin/layout');
    expect(() => DevAdminLayout({ children: null })).toThrow(notFoundErr);
    vi.doUnmock('next/navigation');
  });

  it('F-21/F-22 fixed: /api/auth/google requires Firebase idToken and never touches Supabase or defaults phone', async () => {
    const fetchSpy = vi.fn();
    global.fetch = fetchSpy as typeof fetch;

    const missingTokenRes = await googleAuthPost(
      new Request('http://localhost:3000/api/auth/google', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ accessToken: 'raw-google-access-token', role: 'collector' }),
      }),
    );
    expect(missingTokenRes.status).toBe(401);
    expect(fetchSpy).not.toHaveBeenCalled();

    let forwardedUrl = '';
    let forwardedBody: Record<string, unknown> = {};
    global.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      forwardedUrl = String(input);
      forwardedBody = JSON.parse(String(init?.body || '{}'));
      return new Response(
        JSON.stringify({
          access_token: 'cs_tok',
          token_type: 'Bearer',
          expires_in_seconds: 3600,
          profile: { user: { id: 'u1', phone: '01715-883210', role: 'citizen' } },
        }),
        { status: 200 },
      );
    }) as typeof fetch;

    const validProxyRes = await googleAuthPost(
      new Request('http://localhost:3000/api/auth/google', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          idToken: 'firebase-rs256-id-token',
          phone: '01711-240100',
          role: 'admin',
          full_name: 'Citizen',
        }),
      }),
    );
    expect(validProxyRes.status).toBe(200);
    expect(forwardedUrl).toMatch(/\/auth\/firebase-login$/);
    expect(forwardedUrl).not.toContain('supabase.co');
    expect(forwardedBody.phone).toBeUndefined();
    expect(forwardedBody.role).toBeUndefined();
  });

  it('Build guard: no hardcoded JWTs, Firebase API keys, dev master keys, or Supabase URLs remain in web source', () => {
    const srcDir = path.resolve(__dirname, '..');
    const forbidden = [
      /eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}/,
      /AIza[0-9A-Za-z\-_]{35}/,
      /NEXT_PUBLIC_DEV_MASTER_KEY/,
      /savar-dev-2026/,
      /wosjqtspcblftirykphs\.supabase\.co/,
      /dev_token:/,
    ];

    const files: string[] = [];
    const walk = (dir: string) => {
      for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
        const full = path.join(dir, entry.name);
        if (entry.isDirectory()) {
          if (entry.name !== '__tests__' && entry.name !== 'node_modules') {
            walk(full);
          }
        } else if (/\.(ts|tsx|js|jsx)$/.test(entry.name)) {
          files.push(full);
        }
      }
    };
    walk(srcDir);

    const violations: string[] = [];
    for (const file of files) {
      const content = fs.readFileSync(file, 'utf8');
      for (const pat of forbidden) {
        if (pat.test(content)) {
          violations.push(`${path.relative(srcDir, file)} matched ${pat}`);
        }
      }
    }
    expect(violations).toEqual([]);

    // F-11: Verify no binary APK artifacts remain committed under apps/web/public
    const publicDir = path.resolve(srcDir, '..', 'public');
    const apkFiles: string[] = [];
    const walkPublic = (dir: string) => {
      if (!fs.existsSync(dir)) return;
      for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
        const full = path.join(dir, entry.name);
        if (entry.isDirectory()) {
          walkPublic(full);
        } else if (entry.name.toLowerCase().endsWith('.apk')) {
          apkFiles.push(path.relative(publicDir, full));
        }
      }
    };
    walkPublic(publicDir);
    expect(apkFiles).toEqual([]);

    const downloadPage = fs.readFileSync(
      path.join(srcDir, 'app', 'download', 'page.tsx'),
      'utf8',
    );
    expect(downloadPage).toContain('SHA256SUMS.txt');
    expect(downloadPage).not.toContain('href="/clean-savar.apk"');
  });
});
