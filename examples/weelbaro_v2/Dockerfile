# ==============================================================================
# Weelbaro v2 Production Multi-Stage Dockerfile (Syntra Linux epoll Native Binary)
# Build from the syntra repository root:
#   docker build -f examples/weelbaro_v2/Dockerfile -t weelbaro-v2:latest .
# ==============================================================================

FROM rust:1.88-bookworm AS toolchain

RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        clang-16 lld-16 pkg-config libsqlite3-dev libssl-dev ca-certificates git \
    && ln -sf /usr/bin/clang-16 /usr/local/bin/clang \
    && ln -sf /usr/bin/lld-16 /usr/local/bin/lld \
    && ln -sf /usr/bin/ld.lld-16 /usr/local/bin/ld.lld \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /syntra
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY stdlib ./stdlib

RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/syntra/target \
    cargo build --release -p syntra_cli --bin syn \
    && install -m 0755 target/release/syn /usr/local/bin/syn \
    && mkdir -p /usr/local/share/syntra \
    && cp -R stdlib /usr/local/share/syntra/stdlib

FROM toolchain AS app-builder

WORKDIR /app
COPY examples/weelbaro_v2/ ./

RUN mkdir -p /out \
    && syn install \
    && syn check src/main.syn \
    && syn build --release src/main.syn -o /out/weelbaro_server \
    && chmod 0755 /out/weelbaro_server

FROM debian:bookworm-slim AS runtime

RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        ca-certificates curl libsqlite3-0 libssl3 \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 --create-home --shell /usr/sbin/nologin weelbaro

WORKDIR /app
COPY --from=app-builder /out/weelbaro_server /app/weelbaro_server
COPY --from=app-builder /app/db/migrations /app/db/migrations

RUN mkdir -p /app/data && chown -R weelbaro:weelbaro /app

USER weelbaro

ENV HOST=0.0.0.0 \
    PORT=8080 \
    WORKERS=4 \
    DB_PATH=/app/data/weelbaro_v2.db \
    MIGRATIONS_DIR=/app/db/migrations \
    SERVICE_NAME=weelbaro-v2-api \
    APP_ENV=production

EXPOSE 8080

HEALTHCHECK --interval=15s --timeout=3s --start-period=5s --retries=3 \
    CMD curl -sf http://127.0.0.1:${PORT}/api/v1/health/ready || exit 1

ENTRYPOINT ["/app/weelbaro_server"]
