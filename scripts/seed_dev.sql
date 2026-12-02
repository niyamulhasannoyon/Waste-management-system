-- =============================================================================
-- Clean Savar — Development & Staging Sample Data (DO NOT RUN IN PRODUCTION)
-- =============================================================================
-- Usage:
--   psql "$DATABASE_URL" -v ON_ERROR_STOP=1 -f scripts/seed_dev.sql
--
-- All rows inserted here are tagged `is_demo = TRUE` and use deterministic UUIDs.

INSERT INTO users (id, phone, full_name, role, ward_id, is_verified, is_demo)
VALUES
('aaaa1111-1111-4111-8111-111111111101', '01711-240100', 'সাভার পৌরসভা অ্যাডমিন', 'admin', 3, TRUE, TRUE),
('aaaa1111-1111-4111-8111-111111111102', '01712-448910', 'মো. রফিকুল ইসলাম', 'collector', 3, TRUE, TRUE),
('aaaa1111-1111-4111-8111-111111111103', '01819-653241', 'মো. কামাল হোসেন', 'collector', 5, TRUE, TRUE),
('aaaa1111-1111-4111-8111-111111111104', '01754-812309', 'আবদুল মান্নান', 'collector', 4, TRUE, TRUE),
('aaaa1111-1111-4111-8111-111111111105', '01911-904522', 'মো. সোহেল মিয়া', 'collector', 8, TRUE, TRUE),
('aaaa1111-1111-4111-8111-111111111106', '01755-880001', 'সবুজ রিসাইক্লিং সাভার', 'partner', 5, TRUE, TRUE),
('aaaa1111-1111-4111-8111-111111111107', '01715-883210', 'রাফি আহমেদ', 'citizen', 5, TRUE, TRUE)
ON CONFLICT (phone) DO NOTHING;

INSERT INTO partners (id, user_id, organization_name, contact_phone, ward_id, is_verified, is_demo)
VALUES
('bbbb1111-1111-4111-8111-111111111101', 'aaaa1111-1111-4111-8111-111111111106', 'সবুজ রিসাইক্লিং সাভার', '01755-880001', 5, TRUE, TRUE)
ON CONFLICT (contact_phone) DO NOTHING;

INSERT INTO collector_vehicles (id, user_id, code, vehicle_type, driver_name_bn, driver_phone, ward_id, current_location, status, is_demo)
VALUES
('11111111-1111-4111-8111-111111111101', 'aaaa1111-1111-4111-8111-111111111102', 'SV-VAN-01', 'rickshaw_van', 'মো. রফিকুল ইসলাম', '01712-448910', 3, ST_SetSRID(ST_MakePoint(90.2549, 23.8495), 4326), 'available', TRUE),
('11111111-1111-4111-8111-111111111102', 'aaaa1111-1111-4111-8111-111111111103', 'SV-CMP-01', 'compactor', 'মো. কামাল হোসেন', '01819-653241', 5, ST_SetSRID(ST_MakePoint(90.2538, 23.8415), 4326), 'en_route', TRUE),
('11111111-1111-4111-8111-111111111103', 'aaaa1111-1111-4111-8111-111111111104', 'SV-VAN-04', 'rickshaw_van', 'আবদুল মান্নান', '01754-812309', 4, ST_SetSRID(ST_MakePoint(90.2575, 23.8461), 4326), 'available', TRUE),
('11111111-1111-4111-8111-111111111104', 'aaaa1111-1111-4111-8111-111111111105', 'SV-TRK-02', 'mini_truck', 'মো. সোহেল মিয়া', '01911-904522', 8, ST_SetSRID(ST_MakePoint(90.2681, 23.8440), 4326), 'available', TRUE),
('11111111-1111-4111-8111-111111111105', NULL, 'SV-CMP-03', 'compactor', 'জাহাঙ্গীর আলম', '01718-332760', 101, ST_SetSRID(ST_MakePoint(90.2695, 23.7962), 4326), 'offline', TRUE)
ON CONFLICT (code) DO NOTHING;

INSERT INTO pickup_requests (
    id, tracking_code, user_id, citizen_name, citizen_phone, ward_id,
    address_line, landmark, waste_type, slot, schedule_type, estimated_bags,
    status, location, assigned_vehicle_id, notes, is_demo
)
VALUES
('22222222-2222-4222-8222-222222222201', 'CS-PK-02041', 'aaaa1111-1111-4111-8111-111111111107', 'রাফি আহমেদ', '01715-883210', 5,
 'বাসা ১৪, রোড ২, ব্যাংক টাউন', 'ব্যাংক টাউন ১নং গেটের পাশে', 'household', 'morning', 'one_time', 2,
 'assigned', ST_SetSRID(ST_MakePoint(90.2535, 23.8412), 4326), '11111111-1111-4111-8111-111111111102', 'গেটের দারোয়ানের কাছে রাখা আছে', TRUE),
('22222222-2222-4222-8222-222222222202', 'CS-PK-02042', NULL, 'সাদিয়া আফরিন', '01911-552104', 4,
 'বাড়ি ৮/বি, ব্যাংক কলোনি আবাসিক এলাকা', 'ব্যাংক কলোনি জামে মসজিদ থেকে ২০০ মিটার ভেতরে', 'recyclable', 'afternoon', 'recurring_weekly', 3,
 'pending', ST_SetSRID(ST_MakePoint(90.2571, 23.8458), 4326), NULL, 'প্লাস্টিক বোতল ও কার্টন আলাদা করা আছে', TRUE),
('22222222-2222-4222-8222-222222222203', 'CS-PK-02043', NULL, 'রাকিবুল হাসান', '01674-902311', 3,
 'দোকান ১২, সাভার সিটি সেন্টার সংলগ্ন', 'থানা রোড কাঁচাবাজার মোড়', 'organic', 'evening', 'one_time', 4,
 'collected', ST_SetSRID(ST_MakePoint(90.2546, 23.8492), 4326), '11111111-1111-4111-8111-111111111101', 'সবজি ও কাঁচাবাজারের বর্জ্য', TRUE)
ON CONFLICT (tracking_code) DO NOTHING;

INSERT INTO dump_reports (
    id, tracking_code, user_id, reporter_name, reporter_phone, ward_id,
    title_bn, description_bn, landmark, severity, status, location,
    photo_urls, assigned_vehicle_id, cleared_at, is_demo
)
VALUES
('33333333-3333-4333-8333-333333333301', 'CS-DR-01088', NULL, 'মাহবুব আলম', '01722-419022', 3,
 'থানা রোড কাঁচাবাজার মোড়ে খোলা ময়লার স্তূপ', 'দুই দিন ধরে বাজারের পচা সবজি ও পলিথিন জমে দুর্গন্ধ ছড়াচ্ছে।',
 'থানা রোড কাঁচাবাজার মোড়ের পশ্চিম পাশে', 'critical', 'verified', ST_SetSRID(ST_MakePoint(90.2546, 23.8492), 4326), '[]'::jsonb, NULL, NULL, TRUE),
('33333333-3333-4333-8333-333333333302', 'CS-DR-01089', NULL, 'তাসনিম তাবাসসুম', '01833-774512', 5,
 'পাকিজা ২নং গেট ড্রেন সংযোগ দখল', 'প্লাস্টিকের বোতল ও ওয়ান-টাইম কাপ জমে ড্রেনের মুখ বন্ধ হয়ে আছে।',
 'পাকিজা ২নং গেটের সামনে', 'high', 'dispatched', ST_SetSRID(ST_MakePoint(90.2528, 23.8409), 4326), '[]'::jsonb, '11111111-1111-4111-8111-111111111102', NULL, TRUE),
('33333333-3333-4333-8333-333333333303', 'CS-DR-01090', NULL, 'নুসরাত জাহান', '01798-330918', 6,
 'গেন্ডা পুকুরপাড়ে আবর্জনা', 'রাতের বেলা কেউ নির্মাণ বর্জ্য ও বস্তা ফেলে গেছে।',
 'গেন্ডা বাসস্ট্যান্ড সংলগ্ন পুকুরপাড় মোড়', 'medium', 'cleared', ST_SetSRID(ST_MakePoint(90.2568, 23.8375), 4326), '[]'::jsonb, '11111111-1111-4111-8111-111111111101', NOW(), TRUE)
ON CONFLICT (tracking_code) DO NOTHING;

INSERT INTO recyclable_lots (
    id, lot_code, ward_id, material_type, estimated_kg, pickup_hub_bn,
    status, claimed_partner_id, claimed_partner_name, is_demo
)
VALUES
('44444444-4444-4444-8444-444444444401', 'CS-LOT-00401', 5, 'plastic', 185.50, 'ব্যাংক টাউন সেকেন্ডারি ট্রান্সফার স্টেশন', 'open', NULL, NULL, TRUE),
('44444444-4444-4444-8444-444444444402', 'CS-LOT-00402', 3, 'paper_cardboard', 310.00, 'থানা রোড রিসোর্স কালেকশন পয়েন্ট', 'claimed', 'bbbb1111-1111-4111-8111-111111111101', 'সবুজ রিসাইক্লিং সাভার', TRUE),
('44444444-4444-4444-8444-444444444403', 'CS-LOT-00403', 4, 'metal_ewaste', 74.25, 'ব্যাংক কলোনি ওয়ার্ড হাব', 'open', NULL, NULL, TRUE)
ON CONFLICT (lot_code) DO NOTHING;

INSERT INTO status_events (id, entity_type, entity_id, pickup_id, from_status, to_status, actor_label, note_bn)
VALUES
('66666666-6666-4666-8666-666666666601', 'pickup', '22222222-2222-4222-8222-222222222201', '22222222-2222-4222-8222-222222222201', NULL, 'pending', 'রাফি আহমেদ', 'নাগরিকের পিকআপ রিকোয়েস্ট গ্রহণ করা হয়েছে'),
('66666666-6666-4666-8666-666666666602', 'pickup', '22222222-2222-4222-8222-222222222201', '22222222-2222-4222-8222-222222222201', 'pending', 'assigned', 'সাভার পৌরসভা অপস', 'কম্প্যাক্টর SV-CMP-01 নির্ধারণ করা হয়েছে')
ON CONFLICT (id) DO NOTHING;

INSERT INTO status_events (id, entity_type, entity_id, dump_report_id, from_status, to_status, actor_label, note_bn)
VALUES
('66666666-6666-4666-8666-666666666603', 'dump_report', '33333333-3333-4333-8333-333333333301', '33333333-3333-4333-8333-333333333301', NULL, 'reported', 'মাহবুব আলম', 'ছবি ও লোকেশনসহ ময়লার রিপোর্ট জমা হয়েছে'),
('66666666-6666-4666-8666-666666666604', 'dump_report', '33333333-3333-4333-8333-333333333301', '33333333-3333-4333-8333-333333333301', 'reported', 'verified', 'সাভার পৌরসভা অপস', 'হটস্পট যাচাই সম্পন্ন হয়েছে'),
('66666666-6666-4666-8666-666666666605', 'dump_report', '33333333-3333-4333-8333-333333333303', '33333333-3333-4333-8333-333333333303', NULL, 'reported', 'নুসরাত জাহান', 'ছবি ও লোকেশনসহ ময়লার রিপোর্ট জমা হয়েছে'),
('66666666-6666-4666-8666-666666666606', 'dump_report', '33333333-3333-4333-8333-333333333303', '33333333-3333-4333-8333-333333333303', 'reported', 'cleared', 'মাঠপর্যায় সংগ্রহকারী', 'গেন্ডা পুকুরপাড় পরিষ্কার সম্পন্ন হয়েছে')
ON CONFLICT (id) DO NOTHING;

INSERT INTO notifications (id, user_id, title_bn, body_bn, entity_type, entity_id, is_demo)
VALUES
('55555555-5555-4555-8555-555555555501', 'aaaa1111-1111-4111-8111-111111111107', 'কালেক্টর নির্ধারিত হয়েছে', 'আপনার পিকআপ CS-PK-02041 এর জন্য SV-CMP-01 নির্ধারণ করা হয়েছে।', 'pickup', '22222222-2222-4222-8222-222222222201', TRUE)
ON CONFLICT (id) DO NOTHING;
