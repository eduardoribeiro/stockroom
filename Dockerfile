# syntax=docker/dockerfile:1

# ---- 1. frontend ----
FROM node:22-alpine AS frontend
RUN corepack enable
WORKDIR /src/frontend
COPY frontend/package.json frontend/pnpm-lock.yaml ./
RUN --mount=type=cache,target=/root/.local/share/pnpm/store pnpm install --frozen-lockfile
COPY frontend/ ./
RUN pnpm build

# ---- 2. backend (embeds frontend/dist via rust-embed) ----
FROM rust:1-bookworm AS backend
WORKDIR /src
COPY backend/ backend/
COPY --from=frontend /src/frontend/dist frontend/dist
WORKDIR /src/backend
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/backend/target \
    cargo build --release --locked && cp target/release/stockroom /stockroom

# ---- 3. runtime ----
FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 --home /data stockroom \
    && mkdir /data && chown stockroom /data
COPY --from=backend /stockroom /usr/local/bin/stockroom
USER stockroom
ENV DATABASE_URL=sqlite:///data/stockroom.db \
    STOCKROOM_BIND=0.0.0.0:8080 \
    STOCKROOM_SEED_DEMO=false
VOLUME /data
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=3s CMD curl -fsS http://127.0.0.1:8080/api/v1/health || exit 1
ENTRYPOINT ["stockroom"]
