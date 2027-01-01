CREATE TABLE "users" (
    "id" TEXT PRIMARY KEY,
    "email" TEXT NOT NULL UNIQUE,
    "full_name" TEXT NOT NULL,
    "role" TEXT NOT NULL DEFAULT 'rider' CHECK ("role" IN ('rider', 'driver', 'admin')),
    "wallet_cents" INTEGER NOT NULL DEFAULT 0,
    "password_hash" TEXT NOT NULL,
    "deleted_at" TEXT,
    "created_at" TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    "updated_at" TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

CREATE TRIGGER "trg_users_updated_at_updated_at" AFTER UPDATE ON "users" FOR EACH ROW WHEN NEW."updated_at" = OLD."updated_at" BEGIN UPDATE "users" SET "updated_at" = strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE "id" = NEW."id"; END;

CREATE TABLE "driver_profiles" (
    "id" TEXT PRIMARY KEY,
    "user_id" TEXT NOT NULL UNIQUE REFERENCES "users" ("id") ON DELETE CASCADE,
    "plate_no" TEXT NOT NULL UNIQUE,
    "vehicle" TEXT NOT NULL,
    "online" INTEGER NOT NULL DEFAULT 1,
    "rating" REAL NOT NULL DEFAULT 5.0
);

CREATE TABLE "rides" (
    "id" TEXT PRIMARY KEY,
    "rider_id" TEXT NOT NULL REFERENCES "users" ("id"),
    "driver_id" TEXT REFERENCES "users" ("id"),
    "pickup" TEXT NOT NULL,
    "dropoff" TEXT NOT NULL,
    "fare_cents" INTEGER NOT NULL,
    "status" TEXT NOT NULL DEFAULT 'requested' CHECK ("status" IN ('requested', 'completed', 'cancelled')),
    "receipt_key" TEXT,
    "created_at" TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    "updated_at" TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

CREATE INDEX "idx_rides_status_created" ON "rides" ("status", "created_at" DESC);

CREATE TRIGGER "trg_rides_updated_at_updated_at" AFTER UPDATE ON "rides" FOR EACH ROW WHEN NEW."updated_at" = OLD."updated_at" BEGIN UPDATE "rides" SET "updated_at" = strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE "id" = NEW."id"; END;

CREATE TRIGGER "rides_audit_insert" AFTER INSERT ON "rides" FOR EACH ROW BEGIN INSERT INTO audit_events (entity, entity_id, event_type) VALUES ('ride', NEW.id, 'created'); END;

CREATE TABLE "audit_events" (
    "id" INTEGER PRIMARY KEY AUTOINCREMENT,
    "entity" TEXT NOT NULL,
    "entity_id" TEXT NOT NULL,
    "event_type" TEXT NOT NULL,
    "created_at" TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

