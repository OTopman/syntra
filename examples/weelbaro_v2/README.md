# Weelbaro v2 — Production Syntra Mobility API

**Weelbaro v2** is a modular, production-grade mobility backend ported from `weelbaro_api` onto the hardened **Syntra** native async stack (`epoll`/`kqueue`), backed by the 5 published Syntra ecosystem packages:

- [`OTopman/kestrel`](https://github.com/OTopman/kestrel) — 19-table type-safe ORM schema, SQLite WAL migrations, `.hidden()` password columns, soft-deletes, triggers, and 5 typed SQL queries (`db/schema.kestrel`, `db/queries.sql`)
- [`OTopman/syntra-redis`](https://github.com/OTopman/syntra-redis) — Redis Lua sliding-window rate limiter, distributed dispatch locks, and live `RedisSubscriber` Pub/Sub
- [`OTopman/syntra-jwt`](https://github.com/OTopman/syntra-jwt) — ES256 (NIST P-256) JWT authentication with live RFC 7517 JWKS verification
- [`OTopman/syntra-storage`](https://github.com/OTopman/syntra-storage) — AWS SigV4 trip receipt uploads & 15-minute presigned download URLs
- [`OTopman/syntra-telemetry`](https://github.com/OTopman/syntra-telemetry) — Bounded structured JSON logging, W3C `traceparent` OTLP tracing, and Prometheus `/metrics`

## Architecture & Modules

```text
examples/weelbaro_v2/
├── Package.syn                       # Pinned GitHub v0.1.0 dependencies
├── Package.lock                      # Content-hashed lockfile (`syn install`)
├── db/
│   ├── schema.kestrel                # 19 Weelbaro tables, enums, indexes, relations & triggers
│   ├── queries.sql                   # 5 typed SQL queries (daily commission, nearby requests, shared trips, financials)
│   └── migrations/0001_migration/    # Generated via `syn kestrel generate`
├── src/
│   ├── main.syn                      # Persistent server entry point (Swagger UI + WS + auto loopback)
│   ├── e2e.syn                       # Full-stack live E2E verification suite
│   ├── app.syn                       # WeelbaroApp composition root
│   ├── config.syn                    # Env-driven configuration
│   ├── generated/kestrel.syn         # Generated via `syn kestrel client`
│   ├── shared/http_utils.syn         # JSON parsing, kobo->NGN formatting, salted SHA-256 auth
│   ├── infra/                        # Database, Telemetry, Realtime WS/PubSub bridge, Loopback servers
│   └── modules/
│       ├── health/                   # /health, /api/v1/health/{live,ready}, /metrics, platform-stats
│       ├── auth/                     # /api/v1/users/{register,login,me,switch,emergency-contacts}
│       ├── vehicles/                 # /api/v1/vehicles, /api/v1/driver/{status,plan}, /api/v1/drivers/available
│       ├── pricing/                  # Solo Daily Flat (₦2,000 cap) vs Percentage (15%) + 7.5% VAT engine
│       ├── ride_request/             # Solo requests, nearby discovery, Redis-locked accept -> Trip promotion
│       ├── trip/                     # Shared carpool trips, bookings, ACID settlement, S3 receipts, telematics, reviews
│       ├── payment/                  # Wallet funding, immutable ledger txs, daily settlement summary
│       ├── reward/                   # Cashback reward wallet & FLAT/PERCENTAGE/FREE_RIDE promo vouchers
│       ├── communication/            # Safe-driving quick presets & trip-scoped live WebSocket chat
│       ├── company/                  # Corporate fleet accounts & employee allowances
│       └── bus_route/                # Fixed-fare Lagos corridor shuttle routes
├── Dockerfile                        # Multi-stage Linux x86_64 LLVM -O3 + ThinLTO native binary
├── Caddyfile                         # Auto-TLS / HTTP2 / WebSocket reverse proxy
└── docker-compose.yml                # Hardened non-root production Compose stack
```

## Quick Start

```bash
cd examples/weelbaro_v2

# 1. Install pinned GitHub ecosystem packages
syn install

# 2. Validate schema & regenerate typed Kestrel client (optional after schema edits)
syn kestrel check
syn kestrel client

# 3. Run full-stack automated E2E suite (interpreter or native --release)
syn run src/e2e.syn
syn build --release src/e2e.syn -o /tmp/weelbaro_e2e && /tmp/weelbaro_e2e

# 4. Run persistent API server with interactive Swagger UI (/docs) & live WebSocket (/ws/mobility)
syn run src/main.syn
```

Open Swagger UI at `http://127.0.0.1:8080/docs`, click **Authorize**, and paste either seeded demo Bearer token printed at startup (or call `POST /api/v1/users/login` with `tunde@weelbaro.com` / `weelbaro123`).

## Production Docker Deployment

```bash
docker compose -f examples/weelbaro_v2/docker-compose.yml up -d --build
```
