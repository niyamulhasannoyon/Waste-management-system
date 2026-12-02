import { describe, it, expect, vi, afterEach } from 'vitest';
import { GET as adminUsersGet, POST as adminUsersPost } from '@/app/api/admin/users/route';
import { POST as googleAuthPost } from '@/app/api/auth/google/route';
import { isAllowedDevEmail } from '@/lib/dev-store';

describe('Phase 0 Security Baseline Regression Proofs (Web)', () => {
  const originalFetch = global.fetch;

  afterEach(() => {
    global.fetch = originalFetch;
    vi.restoreAllMocks();
  });

  it('F-05 baseline: /api/admin/users has no auth check and uses hardcoded Supabase anon fallback', async () => {
    let capturedUrl = '';
    let capturedHeaders: Record<string, string> = {};

    global.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      capturedUrl = String(input);
      capturedHeaders = (init?.headers as Record<string, string>) || {};
      return new Response(JSON.stringify([{ id: 'u1', phone: '01711-240100', role: 'admin' }]), {
        status: 200,
        headers: { 'Content-Type': 'application/json' },
      });
    }) as typeof fetch;

    const req = new Request('http://localhost:3000/api/admin/users');
    const res = await adminUsersGet(req);

    expect(res.status).toBe(200);
    expect(capturedUrl).toContain('wosjqtspcblftirykphs.supabase.co/rest/v1/users');
    expect(capturedHeaders.apikey).toMatch(/^eyJ/);

    // Unauthenticated POST defaults role to 'admin'
    let capturedPostBody: Record<string, unknown> = {};
    global.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (init?.method === 'POST') {
        capturedPostBody = JSON.parse(String(init.body));
        return new Response(JSON.stringify([{ id: 'u2', ...capturedPostBody }]), { status: 201 });
      }
      if (url.includes('users?phone=eq.')) {
        return new Response(JSON.stringify([]), { status: 200 });
      }
      return new Response(JSON.stringify([]), { status: 200 });
    }) as typeof fetch;

    const postReq = new Request('http://localhost:3000/api/admin/users', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ phone: '01715883299', full_name: 'Unauth Admin' }),
    });
    const postRes = await adminUsersPost(postReq);
    expect(postRes.status).toBe(200);
    expect(capturedPostBody.role).toBe('admin');
    expect(capturedPostBody.is_verified).toBe(true);
  });

  it('F-07 baseline: Dev Console authorization relies on a hardcoded client-side email allowlist', () => {
    expect(isAllowedDevEmail('niyamulhasanbd@gmail.com')).toBe(true);
    expect(isAllowedDevEmail('random@example.com')).toBe(false);
  });

  it('F-21/F-22 baseline: /api/auth/google allows direct Supabase session minting & defaults missing phone to 01715-883210', async () => {
    const fetchCalls: Array<{ url: string; method: string; body?: string }> = [];

    global.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      const method = init?.method || 'GET';
      fetchCalls.push({ url, method, body: init?.body ? String(init.body) : undefined });

      if (url.includes('oauth2.googleapis.com/tokeninfo')) {
        return new Response(
          JSON.stringify({
            iss: 'https://accounts.google.com',
            sub: 'google-sub-1',
            aud: process.env.GOOGLE_CLIENT_ID || process.env.NEXT_PUBLIC_GOOGLE_CLIENT_ID || '',
            email: 'citizen@example.com',
            email_verified: true,
            name: 'Google Citizen',
          }),
          { status: 200 },
        );
      }
      if (url.includes('/auth/firebase-login')) {
        return new Response('unavailable', { status: 503 });
      }
      if (url.includes('/rest/v1/users?')) {
        return new Response(JSON.stringify([]), { status: 200 });
      }
      if (url.endsWith('/rest/v1/users') && method === 'POST') {
        const parsed = JSON.parse(String(init?.body));
        return new Response(JSON.stringify([{ id: 'u-google-1', ...parsed }]), { status: 201 });
      }
      if (url.endsWith('/rest/v1/auth_sessions')) {
        return new Response('', { status: 201 });
      }
      return new Response('{}', { status: 200 });
    }) as typeof fetch;

    const req = new Request('http://localhost:3000/api/auth/google', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({
        idToken: 'fake-google-id-token',
        role: 'collector',
      }),
    });

    const res = await googleAuthPost(req);
    expect(res.status).toBe(200);
    const data = await res.json();
    expect(data.profile.user.phone).toBe('01715-883210');
    expect(data.profile.user.role).toBe('collector');
    expect(fetchCalls.some((c) => c.url.includes('/rest/v1/auth_sessions'))).toBe(true);
  });
});
