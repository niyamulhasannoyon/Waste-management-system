-- Clean Savar Migration 0006: Lock Down Row Level Security & Shared Rate Limiter
-- Drops permissive USING(true)/WITH CHECK(true) policies from 0004,
-- enables RLS with zero anon/authenticated policies across all public tables,
-- revokes direct PostgREST privileges from anon/authenticated roles when present,
-- and adds a shared Postgres-backed rate-limiting table.

-- 1. Drop permissive policies created in 0004_google_auth_email_and_rls.sql
DROP POLICY IF EXISTS "Allow public read access to users" ON public.users;
DROP POLICY IF EXISTS "Allow user registration and upsert" ON public.users;
DROP POLICY IF EXISTS "Allow user update" ON public.users;
DROP POLICY IF EXISTS "Allow session access and creation" ON public.auth_sessions;

-- 2. Shared atomic rate-limit bucket store (cross-instance, restart-safe)
CREATE TABLE IF NOT EXISTS public.rate_limit_buckets (
    bucket_key    TEXT PRIMARY KEY,
    hits          INTEGER NOT NULL DEFAULT 1,
    window_start  TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_rate_limit_window_start
    ON public.rate_limit_buckets (window_start);

-- 3. Enable RLS on all public application tables (fail-closed: zero anon/authenticated policies)
DO $$
DECLARE
    tbl TEXT;
    target_tables TEXT[] := ARRAY[
        'wards',
        'users',
        'otp_codes',
        'auth_sessions',
        'collector_vehicles',
        'pickup_requests',
        'dump_reports',
        'partners',
        'recyclable_lots',
        'status_events',
        'task_completions',
        'notifications',
        'idempotency_keys',
        'audit_logs',
        'rate_limit_buckets'
    ];
BEGIN
    FOREACH tbl IN ARRAY target_tables LOOP
        IF to_regclass('public.' || tbl) IS NOT NULL THEN
            EXECUTE format('ALTER TABLE public.%I ENABLE ROW LEVEL SECURITY', tbl);
        END IF;
    END LOOP;
END $$;

-- 4. Revoke all direct schema/table/sequence/function privileges from Supabase PostgREST roles if present.
-- The Rust API connects exclusively using a dedicated server-side DB role.
DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'anon') THEN
        REVOKE ALL PRIVILEGES ON ALL TABLES IN SCHEMA public FROM anon;
        REVOKE ALL PRIVILEGES ON ALL SEQUENCES IN SCHEMA public FROM anon;
        REVOKE ALL PRIVILEGES ON ALL FUNCTIONS IN SCHEMA public FROM anon;
        ALTER DEFAULT PRIVILEGES IN SCHEMA public REVOKE ALL ON TABLES FROM anon;
        ALTER DEFAULT PRIVILEGES IN SCHEMA public REVOKE ALL ON SEQUENCES FROM anon;
        ALTER DEFAULT PRIVILEGES IN SCHEMA public REVOKE ALL ON FUNCTIONS FROM anon;
    END IF;

    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'authenticated') THEN
        REVOKE ALL PRIVILEGES ON ALL TABLES IN SCHEMA public FROM authenticated;
        REVOKE ALL PRIVILEGES ON ALL SEQUENCES IN SCHEMA public FROM authenticated;
        REVOKE ALL PRIVILEGES ON ALL FUNCTIONS IN SCHEMA public FROM authenticated;
        ALTER DEFAULT PRIVILEGES IN SCHEMA public REVOKE ALL ON TABLES FROM authenticated;
        ALTER DEFAULT PRIVILEGES IN SCHEMA public REVOKE ALL ON SEQUENCES FROM authenticated;
        ALTER DEFAULT PRIVILEGES IN SCHEMA public REVOKE ALL ON FUNCTIONS FROM authenticated;
    END IF;
END $$;
