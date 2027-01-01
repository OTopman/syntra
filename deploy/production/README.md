# Syntra Production Deployment Template (Linux `epoll` + Caddy Reverse Proxy)

Deploy any Syntra service as a standalone native Linux executable behind Caddy (automatic TLS 1.3, HTTP/2 & HTTP/3, WebSocket upgrades, security headers, compression, and healthchecks).

## Quick Start (Local Docker Verification)

```bash
cp deploy/production/.env.example deploy/production/.env
docker compose -f deploy/production/docker-compose.yml up -d --build
curl -i http://127.0.0.1:8080/health
```

## Production HTTPS Deployment

1. Point your domain's DNS A/AAAA record to your server.
2. In `deploy/production/.env`:
   ```env
   SITE_ADDRESS=api.yourdomain.com
   HTTP_PORT=80
   HTTPS_PORT=443
   ```
3. Launch with external Postgres + Redis (or point `REDIS_HOST` / `S3_HOST` / `DATABASE_URL` at managed cloud services):
   ```bash
   docker compose -f deploy/production/docker-compose.yml --profile infra up -d --build
   ```

## Soak & Memory/FD Leak Verification

```bash
python3 deploy/production/soak_test.py --container <api-container-name> --url http://127.0.0.1:8080
```
