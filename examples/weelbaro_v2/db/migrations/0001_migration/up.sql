CREATE TABLE "users" (
    "id" TEXT PRIMARY KEY,
    "email" TEXT NOT NULL UNIQUE,
    "phone" TEXT NOT NULL UNIQUE,
    "first_name" TEXT NOT NULL,
    "last_name" TEXT NOT NULL,
    "password_hash" TEXT NOT NULL,
    "mode" TEXT NOT NULL DEFAULT 'passenger' CHECK ("mode" IN ('passenger', 'driver')),
    "role" TEXT NOT NULL DEFAULT 'passenger' CHECK ("role" IN ('passenger', 'driver', 'admin')),
    "status" TEXT NOT NULL DEFAULT 'active' CHECK ("status" IN ('active', 'suspended', 'closed')),
    "balance_kobo" INTEGER NOT NULL DEFAULT 0,
    "rating" REAL NOT NULL DEFAULT 5.0,
    "rating_count" INTEGER NOT NULL DEFAULT 0,
    "is_online" INTEGER NOT NULL DEFAULT 0,
    "is_available" INTEGER NOT NULL DEFAULT 0,
    "is_cash_enabled" INTEGER NOT NULL DEFAULT 1,
    "referral_code" TEXT NOT NULL UNIQUE,
    "active_vehicle_id" TEXT,
    "city" TEXT NOT NULL DEFAULT 'Lagos',
    "state" TEXT NOT NULL DEFAULT 'Lagos',
    "deleted_at" TEXT,
    "created_at" TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    "updated_at" TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

CREATE TRIGGER "trg_users_updated_at_updated_at" AFTER UPDATE ON "users" FOR EACH ROW WHEN NEW."updated_at" = OLD."updated_at" BEGIN UPDATE "users" SET "updated_at" = strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE "id" = NEW."id"; END;

CREATE TABLE "emergency_contacts" (
    "id" TEXT PRIMARY KEY,
    "user_id" TEXT NOT NULL REFERENCES "users" ("id") ON DELETE CASCADE,
    "name" TEXT NOT NULL,
    "phone" TEXT NOT NULL,
    "relationship" TEXT NOT NULL DEFAULT 'family',
    "is_primary" INTEGER NOT NULL DEFAULT 0,
    "created_at" TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

CREATE INDEX "idx_emergency_contacts_user" ON "emergency_contacts" ("user_id");

CREATE TABLE "vehicles" (
    "id" TEXT PRIMARY KEY,
    "owner_id" TEXT NOT NULL REFERENCES "users" ("id"),
    "driver_id" TEXT REFERENCES "users" ("id"),
    "make" TEXT NOT NULL,
    "model" TEXT NOT NULL,
    "year" TEXT NOT NULL,
    "color" TEXT NOT NULL,
    "seats" INTEGER NOT NULL DEFAULT 4,
    "plate_number" TEXT NOT NULL UNIQUE,
    "vehicle_type" TEXT NOT NULL DEFAULT 'car' CHECK ("vehicle_type" IN ('car', 'bus', 'tricycle', 'motorcycle')),
    "category" TEXT NOT NULL DEFAULT 'external' CHECK ("category" IN ('internal', 'external')),
    "status" TEXT NOT NULL DEFAULT 'reviewing' CHECK ("status" IN ('reviewing', 'approved', 'rejected')),
    "created_at" TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    "updated_at" TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

CREATE INDEX "idx_vehicles_driver_status" ON "vehicles" ("driver_id", "status");

CREATE TRIGGER "trg_vehicles_updated_at_updated_at" AFTER UPDATE ON "vehicles" FOR EACH ROW WHEN NEW."updated_at" = OLD."updated_at" BEGIN UPDATE "vehicles" SET "updated_at" = strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE "id" = NEW."id"; END;

CREATE TABLE "driver_plans" (
    "id" TEXT PRIMARY KEY,
    "driver_id" TEXT NOT NULL REFERENCES "users" ("id") ON DELETE CASCADE,
    "plan_date" TEXT NOT NULL,
    "plan" TEXT NOT NULL DEFAULT 'daily_flat' CHECK ("plan" IN ('daily_flat', 'percentage')),
    "created_at" TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

CREATE UNIQUE INDEX "uq_driver_plans_driver_date" ON "driver_plans" ("driver_id", "plan_date");

CREATE TABLE "bus_routes" (
    "id" TEXT PRIMARY KEY,
    "code" TEXT NOT NULL UNIQUE,
    "origin_name" TEXT NOT NULL,
    "destination_name" TEXT NOT NULL,
    "amount_kobo" INTEGER NOT NULL,
    "is_active" INTEGER NOT NULL DEFAULT 1,
    "created_at" TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

CREATE TABLE "ride_requests" (
    "id" TEXT PRIMARY KEY,
    "rider_id" TEXT NOT NULL REFERENCES "users" ("id"),
    "driver_id" TEXT REFERENCES "users" ("id"),
    "vehicle_id" TEXT REFERENCES "vehicles" ("id"),
    "status" TEXT NOT NULL DEFAULT 'searching' CHECK ("status" IN ('searching', 'assigned', 'cancelled', 'expired')),
    "origin_address" TEXT NOT NULL,
    "destination_address" TEXT NOT NULL,
    "origin_lat" REAL NOT NULL,
    "origin_lng" REAL NOT NULL,
    "dest_lat" REAL NOT NULL,
    "dest_lng" REAL NOT NULL,
    "distance_km" REAL NOT NULL,
    "estimated_duration_sec" INTEGER NOT NULL,
    "amount_kobo" INTEGER NOT NULL,
    "discount_kobo" INTEGER NOT NULL DEFAULT 0,
    "voucher_code" TEXT,
    "payment_method" TEXT NOT NULL DEFAULT 'wallet' CHECK ("payment_method" IN ('wallet', 'cash', 'reward')),
    "cancellation_reason" TEXT,
    "expires_at_ms" INTEGER NOT NULL,
    "created_at" TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    "updated_at" TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

CREATE INDEX "idx_ride_requests_status_created" ON "ride_requests" ("status", "created_at" DESC);

CREATE TRIGGER "trg_ride_requests_updated_at_updated_at" AFTER UPDATE ON "ride_requests" FOR EACH ROW WHEN NEW."updated_at" = OLD."updated_at" BEGIN UPDATE "ride_requests" SET "updated_at" = strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE "id" = NEW."id"; END;

CREATE TABLE "trips" (
    "id" TEXT PRIMARY KEY,
    "driver_id" TEXT NOT NULL REFERENCES "users" ("id"),
    "vehicle_id" TEXT NOT NULL REFERENCES "vehicles" ("id"),
    "request_id" TEXT UNIQUE REFERENCES "ride_requests" ("id"),
    "route_code" TEXT,
    "category" TEXT NOT NULL DEFAULT 'solo' CHECK ("category" IN ('solo', 'shared')),
    "origin_address" TEXT NOT NULL,
    "destination_address" TEXT NOT NULL,
    "seats" INTEGER NOT NULL DEFAULT 4,
    "seats_booked" INTEGER NOT NULL DEFAULT 0,
    "distance_km" REAL NOT NULL,
    "amount_per_seat_kobo" INTEGER NOT NULL,
    "status" TEXT NOT NULL DEFAULT 'pending' CHECK ("status" IN ('pending', 'at_pickup', 'in_transit', 'completed', 'cancelled')),
    "receipt_key" TEXT,
    "created_at" TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    "updated_at" TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

CREATE INDEX "idx_trips_driver_status" ON "trips" ("driver_id", "status");

CREATE INDEX "idx_trips_category_status" ON "trips" ("category", "status");

CREATE TRIGGER "trg_trips_updated_at_updated_at" AFTER UPDATE ON "trips" FOR EACH ROW WHEN NEW."updated_at" = OLD."updated_at" BEGIN UPDATE "trips" SET "updated_at" = strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE "id" = NEW."id"; END;

CREATE TRIGGER "trips_audit_insert" AFTER INSERT ON "trips" FOR EACH ROW BEGIN INSERT INTO audit_events (entity, entity_id, event_type) VALUES ('trip', NEW.id, 'created'); END;

CREATE TABLE "bookings" (
    "id" TEXT PRIMARY KEY,
    "trip_id" TEXT NOT NULL REFERENCES "trips" ("id") ON DELETE CASCADE,
    "passenger_id" TEXT NOT NULL REFERENCES "users" ("id"),
    "seats" INTEGER NOT NULL DEFAULT 1,
    "amount_kobo" INTEGER NOT NULL,
    "discount_kobo" INTEGER NOT NULL DEFAULT 0,
    "net_amount_kobo" INTEGER NOT NULL,
    "payment_method" TEXT NOT NULL DEFAULT 'wallet' CHECK ("payment_method" IN ('wallet', 'cash', 'reward')),
    "status" TEXT NOT NULL DEFAULT 'pending' CHECK ("status" IN ('pending', 'onboarded', 'completed', 'cancelled')),
    "origin_address" TEXT NOT NULL,
    "destination_address" TEXT NOT NULL,
    "settlement_reference" TEXT,
    "created_at" TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    "updated_at" TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

CREATE INDEX "idx_bookings_trip_status" ON "bookings" ("trip_id", "status");

CREATE INDEX "idx_bookings_passenger" ON "bookings" ("passenger_id");

CREATE TRIGGER "trg_bookings_updated_at_updated_at" AFTER UPDATE ON "bookings" FOR EACH ROW WHEN NEW."updated_at" = OLD."updated_at" BEGIN UPDATE "bookings" SET "updated_at" = strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE "id" = NEW."id"; END;

CREATE TABLE "driver_settlements" (
    "id" TEXT PRIMARY KEY,
    "reference" TEXT NOT NULL UNIQUE,
    "driver_id" TEXT NOT NULL REFERENCES "users" ("id"),
    "trip_id" TEXT NOT NULL UNIQUE REFERENCES "trips" ("id"),
    "gross_amount_kobo" INTEGER NOT NULL,
    "commission_kobo" INTEGER NOT NULL,
    "vat_kobo" INTEGER NOT NULL,
    "net_payout_kobo" INTEGER NOT NULL,
    "plan_used" TEXT NOT NULL DEFAULT 'daily_flat' CHECK ("plan_used" IN ('daily_flat', 'percentage')),
    "settlement_date" TEXT NOT NULL,
    "status" TEXT NOT NULL DEFAULT 'success' CHECK ("status" IN ('pending', 'success', 'failed')),
    "created_at" TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

CREATE INDEX "idx_settlements_driver_date" ON "driver_settlements" ("driver_id", "settlement_date");

CREATE TABLE "transactions" (
    "id" TEXT PRIMARY KEY,
    "reference" TEXT NOT NULL UNIQUE,
    "user_id" TEXT NOT NULL REFERENCES "users" ("id"),
    "trip_id" TEXT,
    "booking_id" TEXT,
    "settlement_reference" TEXT,
    "tx_type" TEXT NOT NULL CHECK ("tx_type" IN ('credit', 'debit')),
    "method" TEXT NOT NULL DEFAULT 'wallet' CHECK ("method" IN ('wallet', 'reward', 'cash', 'transfer', 'card')),
    "category" TEXT NOT NULL CHECK ("category" IN ('booking', 'settlement', 'commission', 'vat', 'deposit', 'withdraw', 'cashback', 'reward')),
    "status" TEXT NOT NULL DEFAULT 'success' CHECK ("status" IN ('pending', 'success', 'failed', 'refunded')),
    "amount_kobo" INTEGER NOT NULL,
    "balance_before_kobo" INTEGER NOT NULL,
    "balance_after_kobo" INTEGER NOT NULL,
    "narration" TEXT NOT NULL DEFAULT '',
    "created_at" TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

CREATE INDEX "idx_txs_user_created" ON "transactions" ("user_id", "created_at" DESC);

CREATE INDEX "idx_txs_trip" ON "transactions" ("trip_id");

CREATE TABLE "driver_breadcrumbs" (
    "id" INTEGER PRIMARY KEY AUTOINCREMENT,
    "trip_id" TEXT,
    "driver_id" TEXT NOT NULL REFERENCES "users" ("id"),
    "latitude" REAL NOT NULL,
    "longitude" REAL NOT NULL,
    "speed_kph" REAL NOT NULL DEFAULT 0.0,
    "bearing_deg" REAL NOT NULL DEFAULT 0.0,
    "recorded_at_ms" INTEGER NOT NULL,
    "created_at" TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

CREATE INDEX "idx_breadcrumbs_driver_time" ON "driver_breadcrumbs" ("driver_id", "recorded_at_ms" DESC);

CREATE TABLE "reviews" (
    "id" TEXT PRIMARY KEY,
    "trip_id" TEXT NOT NULL REFERENCES "trips" ("id"),
    "booking_id" TEXT,
    "sender_id" TEXT NOT NULL REFERENCES "users" ("id"),
    "receiver_id" TEXT NOT NULL REFERENCES "users" ("id"),
    "rating" INTEGER NOT NULL,
    "comment" TEXT NOT NULL DEFAULT '',
    "created_at" TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

CREATE INDEX "idx_reviews_receiver" ON "reviews" ("receiver_id");

CREATE TABLE "reward_wallets" (
    "id" TEXT PRIMARY KEY,
    "user_id" TEXT NOT NULL UNIQUE REFERENCES "users" ("id") ON DELETE CASCADE,
    "balance_kobo" INTEGER NOT NULL DEFAULT 0,
    "total_earned_kobo" INTEGER NOT NULL DEFAULT 0,
    "total_spent_kobo" INTEGER NOT NULL DEFAULT 0,
    "created_at" TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    "updated_at" TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

CREATE TRIGGER "trg_reward_wallets_updated_at_updated_at" AFTER UPDATE ON "reward_wallets" FOR EACH ROW WHEN NEW."updated_at" = OLD."updated_at" BEGIN UPDATE "reward_wallets" SET "updated_at" = strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE "id" = NEW."id"; END;

CREATE TABLE "vouchers" (
    "id" TEXT PRIMARY KEY,
    "code" TEXT NOT NULL UNIQUE,
    "description" TEXT NOT NULL DEFAULT '',
    "category" TEXT NOT NULL CHECK ("category" IN ('flat', 'percentage', 'free_ride')),
    "amount_value" INTEGER NOT NULL,
    "capped_at_kobo" INTEGER NOT NULL DEFAULT 0,
    "max_use" INTEGER NOT NULL DEFAULT 100,
    "used_count" INTEGER NOT NULL DEFAULT 0,
    "is_active" INTEGER NOT NULL DEFAULT 1,
    "created_at" TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

CREATE TABLE "voucher_redemptions" (
    "id" TEXT PRIMARY KEY,
    "user_id" TEXT NOT NULL REFERENCES "users" ("id"),
    "voucher_id" TEXT NOT NULL REFERENCES "vouchers" ("id"),
    "discount_kobo" INTEGER NOT NULL,
    "created_at" TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

CREATE INDEX "idx_redemptions_user_voucher" ON "voucher_redemptions" ("user_id", "voucher_id");

CREATE TABLE "chat_messages" (
    "id" TEXT PRIMARY KEY,
    "trip_id" TEXT NOT NULL REFERENCES "trips" ("id") ON DELETE CASCADE,
    "sender_id" TEXT NOT NULL REFERENCES "users" ("id"),
    "receiver_id" TEXT NOT NULL REFERENCES "users" ("id"),
    "sent_by" TEXT NOT NULL CHECK ("sent_by" IN ('driver', 'passenger')),
    "msg_type" TEXT NOT NULL DEFAULT 'text' CHECK ("msg_type" IN ('text', 'preset', 'location')),
    "content" TEXT NOT NULL,
    "is_read" INTEGER NOT NULL DEFAULT 0,
    "created_at" TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

CREATE INDEX "idx_chat_trip_created" ON "chat_messages" ("trip_id", "created_at");

CREATE TABLE "companies" (
    "id" TEXT PRIMARY KEY,
    "name" TEXT NOT NULL,
    "work_email" TEXT NOT NULL UNIQUE,
    "address" TEXT NOT NULL DEFAULT '',
    "balance_kobo" INTEGER NOT NULL DEFAULT 0,
    "status" TEXT NOT NULL DEFAULT 'active' CHECK ("status" IN ('active', 'pending', 'closed')),
    "manager_id" TEXT NOT NULL REFERENCES "users" ("id"),
    "created_at" TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    "updated_at" TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

CREATE TRIGGER "trg_companies_updated_at_updated_at" AFTER UPDATE ON "companies" FOR EACH ROW WHEN NEW."updated_at" = OLD."updated_at" BEGIN UPDATE "companies" SET "updated_at" = strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE "id" = NEW."id"; END;

CREATE TABLE "company_employees" (
    "id" TEXT PRIMARY KEY,
    "company_id" TEXT NOT NULL REFERENCES "companies" ("id") ON DELETE CASCADE,
    "user_id" TEXT REFERENCES "users" ("id"),
    "email" TEXT NOT NULL,
    "allowance_kobo" INTEGER NOT NULL DEFAULT 0,
    "spent_kobo" INTEGER NOT NULL DEFAULT 0,
    "created_at" TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

CREATE UNIQUE INDEX "uq_company_employee_email" ON "company_employees" ("company_id", "email");

CREATE TABLE "audit_events" (
    "id" INTEGER PRIMARY KEY AUTOINCREMENT,
    "entity" TEXT NOT NULL,
    "entity_id" TEXT NOT NULL,
    "event_type" TEXT NOT NULL,
    "created_at" TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

