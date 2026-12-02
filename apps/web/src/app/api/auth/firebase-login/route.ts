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

export async function POST(request: Request) {
  const apiBase = resolveApiBase();
  if (!apiBase) {
    return NextResponse.json(
      {
        error: {
          code: 'CONFIG_ERROR',
          message: 'INTERNAL_API_URL is not configured.',
        },
      },
      { status: 500 },
    );
  }

  try {
    const body = await request.json();
    const idToken = typeof (body.idToken ?? body.id_token) === 'string'
      ? String(body.idToken ?? body.id_token).trim()
      : '';
    const fullName = body.full_name || body.fullName;
    const rawWardId = body.ward_id ?? body.wardId;

    let resolvedWardId: number | undefined;
    if (rawWardId !== undefined && rawWardId !== null && rawWardId !== '') {
      const num = Number(rawWardId);
      if (!isNaN(num) && num > 0) {
        resolvedWardId = num;
      }
    }

    if (!idToken) {
      return NextResponse.json(
        {
          error: {
            code: 'VALIDATION_ERROR',
            message: 'Firebase ID token is required.',
            message_bn: 'ফায়ারবেস আইডি টোকেন প্রদান করুন।',
          },
        },
        { status: 400 },
      );
    }

    const apiRes = await fetch(`${apiBase}/auth/firebase-login`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({
        id_token: idToken,
        full_name: typeof fullName === 'string' ? fullName.trim() : undefined,
        ward_id: resolvedWardId,
      }),
      cache: 'no-store',
    });

    const data = await apiRes.json().catch(() => null);
    return NextResponse.json(
      data ?? { error: { code: 'AUTH_FAILED', message: 'Authentication failed.' } },
      { status: apiRes.status },
    );
  } catch (err: unknown) {
    console.error('Error in /api/auth/firebase-login:', err);
    return NextResponse.json(
      {
        error: {
          code: 'INTERNAL_ERROR',
          message: 'An unexpected error occurred during Firebase login.',
          message_bn: 'লগইন প্রক্রিয়া সম্পন্ন করা যায়নি। সার্ভার সমস্যা।',
        },
      },
      { status: 500 },
    );
  }
}
