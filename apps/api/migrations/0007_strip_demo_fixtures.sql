-- Clean Savar (ক্লিন সাভার) — Remove seeded demo/test user, vehicle, partner, and sample records
-- Preserves canonical Savar Pourashava Ward & Union GIS geometry and metadata (wards 1-9, 101-106).
-- Development/staging environments can re-load demo fixtures explicitly via scripts/seed_dev.sql.

DELETE FROM status_events
WHERE id::text LIKE '66666666-%'
   OR entity_id::text LIKE '22222222-%'
   OR entity_id::text LIKE '33333333-%';

DELETE FROM notifications
WHERE is_demo = TRUE
   OR id::text LIKE '55555555-%';

DELETE FROM recyclable_lots
WHERE is_demo = TRUE
   OR id::text LIKE '44444444-%';

DELETE FROM dump_reports
WHERE is_demo = TRUE
   OR id::text LIKE '33333333-%';

DELETE FROM pickup_requests
WHERE is_demo = TRUE
   OR id::text LIKE '22222222-%';

DELETE FROM collector_vehicles
WHERE is_demo = TRUE
   OR id::text LIKE '11111111-%';

DELETE FROM partners
WHERE is_demo = TRUE
   OR id::text LIKE 'bbbb1111-%';

DELETE FROM users
WHERE is_demo = TRUE
   OR id::text LIKE 'aaaa1111-%';
