import { NextResponse } from 'next/server';

export const runtime = 'nodejs';

function resolveApiBase(): string | null {
  const configured = process.env.INTERNAL_API_URL || process.env.NEXT_PUBLIC_API_URL;
  if (configured && configured.trim().length > 0) {
    return configured.trim().replace(/\/$/, '');
  }
  if (process.env.NODE_ENV === 'production') {
    return null;
  }
  return 'http://localhost:8080/api/v1';
}

/**
 * Thin proxy forwarding Firebase ID tokens (from Firebase Google/Phone Auth) to the Rust API.
 * Holds zero database credentials, never accepts client-supplied phone/role identity, and never mints sessions locally.
 */
export async function POST(request: Request) {
  const apiBase = resolveApiBase();
  if (!apiBase) {
    return NextResponse.json(
      { error: { code: 'CONFIG_ERROR', message: 'INTERNAL_API_URL is not configured.' } },
      { status: 500 },
    );
  }

  try {
    const body = await request.json();
    const idToken = typeof (body.idToken ?? body.id_token) === 'string'
      ? String(body.idToken ?? body.id_token).trim()
      : '';

    if (!idToken) {
      return NextResponse.json(
        {
          error: {
            code: 'UNAUTHORIZED',
            message: 'A verified Firebase ID token is required. Direct OAuth/access-token database writes are disabled.',
            message_bn: 'যাচাইকৃত ফায়ারবেস আইডি টোকেন আবশ্যক।',
          },
        },
        { status: 401 },
      );
    }

    const fullName = body.full_name || body.fullName;
    const rawWardId = body.ward_id ?? body.wardId;
    const numWard = Number(rawWardId);
    const wardId = rawWardId !== undefined && rawWardId !== null && rawWardId !== '' && !isNaN(numWard) && numWard > 0
      ? numWard
      : undefined;

    const apiRes = await fetch(`${apiBase}/auth/firebase-login`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({
        id_token: idToken,
        full_name: typeof fullName === 'string' ? fullName.trim() : undefined,
        ward_id: wardId,
      }),
      cache: 'no-store',
    });

    const data = await apiRes.json().catch(() => null);
    return NextResponse.json(
      data ?? { error: { code: 'AUTH_FAILED', message: 'Authentication failed.' } },
      { status: apiRes.status },
    );
  } catch (err) {
    console.error('Error in /api/auth/google proxy:', err);
    return NextResponse.json(
      {
        error: {
          code: 'UPSTREAM_UNAVAILABLE',
          message: 'Unable to reach authentication service.',
          message_bn: 'অথেনটিকেশন সার্ভারের সাথে সংযোগ করা যায়নি।',
        },
      },
      { status: 502 },
    );
  }
}
