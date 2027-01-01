# Multi-stage production Dockerfile for compiling and running a native Linux (epoll) Syntra service.
# Build from the Syntra repository root:
#   docker build -f deploy/production/Dockerfile \
#     --build-arg APP_DIR=examples/syntraride_realtime \
#     -t syntra-app:prod .

# ── Stage 1: Build the Linux `syn` compiler & runtime toolchain ──
FROM rust:1.88-bookworm AS toolchain

RUN apt-get update \
    && apt-get install -y --no-install-recommends clang-16 lld-16 pkg-config \
    && ln -sf /usr/bin/clang-16 /usr/local/bin/clang \
    && ln -sf /usr/bin/clang++-16 /usr/local/bin/clang++ \
    && ln -sf /usr/bin/lld-16 /usr/local/bin/lld \
    && ln -sf /usr/bin/ld.lld-16 /usr/local/bin/ld.lld \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /syntra
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY stdlib ./stdlib

RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/syntra/target \
    cargo build --release --bin syn \
    && install -m 0755 /syntra/target/release/syn /usr/local/bin/syn \
    && mkdir -p /usr/local/share/syntra/stdlib \
    && cp /syntra/stdlib/*.syn /usr/local/share/syntra/stdlib/

# ── Stage 2: Type-check & compile the Syntra app to a standalone native Linux binary ──
FROM toolchain AS app-builder

ARG APP_DIR=examples/syntraride_realtime
ARG ENTRY=src/main.syn
ARG BUILD_FLAGS=--release

WORKDIR /app
COPY ${APP_DIR}/ ./

RUN mkdir -p /out \
    && syn check ${ENTRY} \
    && syn build ${BUILD_FLAGS} ${ENTRY} -o /out/server \
    && chmod 0755 /out/server

# ── Stage 3: Minimal non-root Debian runtime (zero Rust, zero clang, zero source) ──
FROM debian:bookworm-slim AS runtime

RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        ca-certificates \
        curl \
        libsqlite3-0 \
        libssl3 \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 --create-home --home-dir /app syntra \
    && mkdir -p /app/data /app/db \
    && chown -R syntra:syntra /app

WORKDIR /app
COPY --from=app-builder --chown=syntra:syntra /out/server /app/server
COPY --from=app-builder --chown=syntra:syntra /app/db /app/db

USER syntra

ENV HOST=0.0.0.0 \
    PORT=8080 \
    WORKERS=4 \
    DB_PATH=/app/data/syntraride.db \
    SYNTRARIDE_ENV=production

EXPOSE 8080

HEALTHCHECK --interval=15s --timeout=3s --start-period=5s --retries=3 \
    CMD curl -fsS http://127.0.0.1:8080/health || exit 1

ENTRYPOINT ["/app/server"]
