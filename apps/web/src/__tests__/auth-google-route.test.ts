import { beforeEach, describe, expect, it, vi } from 'vitest';
import { POST } from '@/app/api/auth/google/route';

describe('POST /api/auth/google Firebase proxy enforcement', () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it('forwards only Firebase id_token, full_name, and ward_id to Rust /auth/firebase-login', async () => {
    let sentBody: Record<string, unknown> = {};
    const fetchMock = vi.fn(async (_url: string, init?: RequestInit) => {
      sentBody = JSON.parse(String(init?.body || '{}'));
      return new Response(
        JSON.stringify({
          access_token: 'cs_tok_1',
          token_type: 'Bearer',
          expires_in_seconds: 3600,
          profile: {
            user: {
              id: 'user-1',
              phone: '01733-919156',
              full_name: 'সাধারণ নাগরিক',
              role: 'citizen',
              ward_id: 3,
              is_verified: true,
              created_at: '2026-11-01T00:00:00Z',
            },
            vehicle_id: null,
            partner_id: null,
            partner_name: null,
          },
        }),
        { status: 200, headers: { 'Content-Type': 'application/json' } },
      );
    });
    vi.stubGlobal('fetch', fetchMock);

    const req = new Request('http://localhost/api/auth/google', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({
        idToken: 'valid-firebase-google-id-token',
        phone: '01711-240100',
        fullName: 'সাধারণ নাগরিক',
        wardId: 3,
        role: 'admin',
      }),
    });

    const res = await POST(req);
    const json = await res.json();

    expect(res.status).toBe(200);
    expect(json.profile.user.role).toBe('citizen');
    expect(sentBody).toEqual({
      id_token: 'valid-firebase-google-id-token',
      full_name: 'সাধারণ নাগরিক',
      ward_id: 3,
    });

    vi.unstubAllGlobals();
  });

  it('rejects requests without a Firebase idToken (401)', async () => {
    const req = new Request('http://localhost/api/auth/google', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({
        accessToken: 'raw-access-token',
        phone: '01799-000111',
        role: 'admin',
      }),
    });

    const res = await POST(req);
    expect(res.status).toBe(401);
  });
});
