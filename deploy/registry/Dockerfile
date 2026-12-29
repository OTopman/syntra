# Multi-stage production Dockerfile for the Syntra Package Registry (`syn registry serve`)
FROM rust:1.86-bookworm AS builder

WORKDIR /build
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY stdlib ./stdlib

RUN cargo build --release --bin syn

FROM debian:bookworm-slim AS runtime

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --create-home --home-dir /var/lib/syntra-registry syntra

COPY --from=builder /build/target/release/syn /usr/local/bin/syn
COPY --from=builder /build/stdlib /usr/local/share/syntra/stdlib

USER syntra
WORKDIR /var/lib/syntra-registry

ENV SYNTRA_BIND=0.0.0.0:8787 \
    SYNTRA_STORAGE_DIR=/var/lib/syntra-registry/data \
    SYNTRA_WORKERS=32 \
    SYNTRA_MAX_QUEUE=256 \
    SYNTRA_RATE_LIMIT=600

EXPOSE 8787

HEALTHCHECK --interval=30s --timeout=5s --start-period=5s --retries=3 \
    CMD curl -fsS http://127.0.0.1:8787/healthz || exit 1

ENTRYPOINT ["/bin/sh", "-c", "exec syn registry serve \
  --bind \"$SYNTRA_BIND\" \
  --dir \"$SYNTRA_STORAGE_DIR\" \
  ${SYNTRA_STORAGE_URI:+--storage \"$SYNTRA_STORAGE_URI\"} \
  ${SYNTRA_S3_ENDPOINT:+--s3-endpoint \"$SYNTRA_S3_ENDPOINT\"} \
  ${SYNTRA_S3_REGION:+--s3-region \"$SYNTRA_S3_REGION\"} \
  ${SYNTRA_ROOT_SIGN_KEY:+--root-sign-key \"$SYNTRA_ROOT_SIGN_KEY\"} \
  --workers \"$SYNTRA_WORKERS\" \
  --max-queue \"$SYNTRA_MAX_QUEUE\" \
  --rate-limit \"$SYNTRA_RATE_LIMIT\" \
  ${SYNTRA_TRUST_PROXY:+--trust-proxy}"]
