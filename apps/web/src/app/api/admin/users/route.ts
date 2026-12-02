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

function getBearerAuthHeader(request: Request): string | null {
  const auth = request.headers.get('authorization');
  if (!auth || !auth.trim().toLowerCase().startsWith('bearer ')) {
    return null;
  }
  return auth.trim();
}

export async function GET(request: Request) {
  const authHeader = getBearerAuthHeader(request);
  if (!authHeader) {
    return NextResponse.json(
      {
        error: {
          code: 'UNAUTHORIZED',
          message: 'Authentication is required.',
          message_bn: 'এই কাজটি করতে অনুগ্রহ করে লগইন করুন।',
        },
      },
      { status: 401 },
    );
  }

  const apiBase = resolveApiBase();
  if (!apiBase) {
    return NextResponse.json(
      { error: { code: 'CONFIG_ERROR', message: 'INTERNAL_API_URL is not configured.' } },
      { status: 500 },
    );
  }

  try {
    const url = new URL(request.url);
    const upstreamUrl = `${apiBase}/admin/users${url.search}`;
    const res = await fetch(upstreamUrl, {
      method: 'GET',
      headers: {
        Authorization: authHeader,
        Accept: 'application/json',
      },
      cache: 'no-store',
    });

    const data = await res.json().catch(() => null);
    if (!res.ok) {
      return NextResponse.json(
        data ?? { error: { code: 'UPSTREAM_ERROR', message: 'Failed to fetch users.' } },
        { status: res.status },
      );
    }

    return NextResponse.json({ users: Array.isArray(data) ? data : [] }, { status: 200 });
  } catch (err) {
    console.error('Error proxying GET /api/admin/users:', err);
    return NextResponse.json(
      { error: { code: 'UPSTREAM_UNAVAILABLE', message: 'Failed to reach API server.' } },
      { status: 502 },
    );
  }
}

export async function POST(request: Request) {
  const authHeader = getBearerAuthHeader(request);
  if (!authHeader) {
    return NextResponse.json(
      {
        error: {
          code: 'UNAUTHORIZED',
          message: 'Authentication is required.',
          message_bn: 'এই কাজটি করতে অনুগ্রহ করে লগইন করুন।',
        },
      },
      { status: 401 },
    );
  }

  const apiBase = resolveApiBase();
  if (!apiBase) {
    return NextResponse.json(
      { error: { code: 'CONFIG_ERROR', message: 'INTERNAL_API_URL is not configured.' } },
      { status: 500 },
    );
  }

  try {
    const body = await request.json();
    const res = await fetch(`${apiBase}/admin/users`, {
      method: 'POST',
      headers: {
        Authorization: authHeader,
        'Content-Type': 'application/json',
        Accept: 'application/json',
      },
      body: JSON.stringify({
        phone: body.phone || body.phoneNumber,
        full_name: body.full_name || body.fullName,
        role: body.role,
        ward_id: body.ward_id ?? body.wardId ?? null,
        email: body.email ?? null,
        vehicle_id: body.vehicle_id ?? null,
        partner_id: body.partner_id ?? null,
      }),
      cache: 'no-store',
    });

    const data = await res.json().catch(() => null);
    if (!res.ok) {
      return NextResponse.json(
        data ?? { error: { code: 'UPSTREAM_ERROR', message: 'Failed to provision user.' } },
        { status: res.status },
      );
    }

    return NextResponse.json({ success: true, user: data }, { status: 200 });
  } catch (err) {
    console.error('Error proxying POST /api/admin/users:', err);
    return NextResponse.json(
      { error: { code: 'UPSTREAM_UNAVAILABLE', message: 'Failed to reach API server.' } },
      { status: 502 },
    );
  }
}

export async function PATCH(request: Request) {
  return POST(request);
}

export async function DELETE(request: Request) {
  const authHeader = getBearerAuthHeader(request);
  if (!authHeader) {
    return NextResponse.json(
      { error: { code: 'UNAUTHORIZED', message: 'Authentication is required.' } },
      { status: 401 },
    );
  }
  return NextResponse.json(
    {
      error: {
        code: 'METHOD_NOT_ALLOWED',
        message: 'Use POST /api/admin/users with role="citizen" to revoke privileged access.',
      },
    },
    { status: 405 },
  );
}
