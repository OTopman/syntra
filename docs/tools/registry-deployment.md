# Hosting a Production Syntra Package Registry

Syntra ships with a zero-dependency, production-hardened package registry server (`syn registry serve`) supporting multi-tenant RBAC, scoped salted SHA-256 API tokens, TUF-lite Ed25519 root-signed sparse indices (`index.json.sig`), bounded concurrency, rate limiting, Prometheus metrics, and S3-compatible object storage (AWS S3, Cloudflare R2, GCS S3-interop, MinIO).

---

## 1. Generate the Registry Root Key & Admin Secret

Generate a dedicated Ed25519 root keypair for TUF-lite `index.json.sig` attestation:

```bash
syn keygen --out root.key
chmod 0600 root.key
```

Record the printed **64-hex public key** — consumers pin it once with `syn trust add --registry https://registry.example.com <ROOT_PUB_HEX>`. Keep `root.key` secret (mount read-only as a secret, never commit it to Git).

Generate a high-entropy bootstrap admin token:

```bash
export SYNTRA_REGISTRY_SERVER_TOKEN="$(openssl rand -hex 32)"
```

---

## 2. Deployment Options

### Option A: Docker Compose + Automatic HTTPS (Caddy) on any VPS

Ready-to-use manifests live in `deploy/registry/`:

```bash
export REGISTRY_DOMAIN="registry.example.com"
export SYNTRA_REGISTRY_SERVER_TOKEN="<your-admin-token>"
docker compose -f deploy/registry/docker-compose.yml up -d --build
```

To back storage with **Cloudflare R2 / AWS S3 / GCS S3-interop**, uncomment the `SYNTRA_STORAGE_URI` / `SYNTRA_S3_*` environment variables in `deploy/registry/docker-compose.yml` and mount `root.key` to `/run/secrets/root.key`.

### Option B: Fly.io + Cloudflare R2 / AWS S3

```bash
fly launch --config deploy/registry/fly.toml --no-deploy
fly secrets set \
  SYNTRA_REGISTRY_SERVER_TOKEN="<your-admin-token>" \
  SYNTRA_STORAGE_URI="s3://syntra-packages/prod" \
  SYNTRA_S3_ENDPOINT="https://<account-id>.r2.cloudflarestorage.com" \
  SYNTRA_S3_REGION="auto" \
  SYNTRA_S3_ACCESS_KEY="<access-key>" \
  SYNTRA_S3_SECRET_KEY="<secret-key>"
fly deploy --config deploy/registry/fly.toml
```

### Option C: Direct Binary Execution

```bash
syn registry serve \
  --bind 0.0.0.0:8787 \
  --storage s3://syntra-packages/prod \
  --s3-endpoint https://<account-id>.r2.cloudflarestorage.com \
  --s3-region auto \
  --root-sign-key /run/secrets/root.key \
  --token "$SYNTRA_REGISTRY_SERVER_TOKEN" \
  --workers 32 \
  --max-queue 256 \
  --rate-limit 600 \
  --trust-proxy
```

For native TLS without a reverse proxy, pass `--tls-cert fullchain.pem --tls-key privkey.pem` and omit `--trust-proxy`.

---

## 3. Onboarding Publishers, `@org` Scopes & Tokens

```bash
# 1. Create a user authorized to publish under `@acme`
syn registry user add alice --role user --org @acme \
  --registry https://registry.example.com \
  --token "$SYNTRA_REGISTRY_SERVER_TOKEN"

# 2. Mint a scoped, time-limited CI publishing token (`syn_tok_*`)
syn token create alice-ci --user alice \
  --scope publish --scope yank --scope owner \
  --days 90 \
  --registry https://registry.example.com \
  --token "$SYNTRA_REGISTRY_SERVER_TOKEN"

# 3. Delegate co-ownership and pin a teammate's Ed25519 signing key
syn owner add @acme/sdk bob --registry https://registry.example.com --token "$ALICE_TOKEN"
syn owner add-signer @acme/sdk <BOB_PUB_HEX> --registry https://registry.example.com --token "$ALICE_TOKEN"
```

---

## 4. Configuring Clients & Mirrors

Developers configure `~/.syntra/config.toml` once (or set `registry = "..."` in `Package.syn`):

```toml
[registry]
default = "https://registry.example.com"
mirrors = ["https://mirror-eu.example.com"]
```

Pin the registry's TUF-lite root public key:

```bash
syn trust add --registry https://registry.example.com <ROOT_PUB_HEX>
```

---

## 5. Observability & Incident Response

- **Health probe:** `GET /healthz` (verifies storage backend reachability; bypasses rate limiting).
- **Prometheus metrics:** `GET /metrics` (`syntra_registry_requests_total`, `syntra_registry_publish_total`, `syntra_registry_download_total`, `syntra_registry_rate_limited_total`, `syntra_registry_auth_failures_total`, `syntra_registry_active_workers`).
- **Audit log:** Append-only structured JSONL under `_meta/audit.jsonl` recording every admin, token, ownership, publish, yank, and advisory mutation.
- **Revoke a leaked API token:** `syn token revoke <tok_id> --registry https://registry.example.com` (immediate `401`).
- **Publish a security advisory:**
  ```bash
  syn registry advisory add @acme/sdk \
    --id SYN-2026-0001 --severity high --affected "<1.2.3" \
    --title "Describe vulnerability" --url "https://..." \
    --registry https://registry.example.com \
    --token "$SYNTRA_REGISTRY_SERVER_TOKEN"
  ```
  Downstream CI gates catch affected locked versions immediately via `syn audit --fail-on high`.
