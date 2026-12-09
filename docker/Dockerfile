# Copyright (c) 2026 Interchouette-ITC
# SPDX-License-Identifier: BUSL-1.1

FROM rustlang/rust:nightly-slim AS rust-builder

RUN apt-get update && apt-get install -y --no-install-recommends \
  pkg-config \
  libssl-dev \
  ca-certificates \
  build-essential \
  curl \
  && rm -rf /var/lib/apt/lists/*

WORKDIR /app

COPY backend/Cargo.toml backend/Cargo.lock ./
COPY backend/crates ./crates
COPY backend/prompts ./prompts

RUN cargo build --release --locked -p open-trading-api -p open-trading-mcp

FROM rustlang/rust:nightly-slim AS wasm-builder

RUN apt-get update && apt-get install -y --no-install-recommends \
  pkg-config \
  libssl-dev \
  ca-certificates \
  curl \
  && curl https://rustwasm.github.io/wasm-pack/installer/init.sh -sSf | sh \
  && rustup target add wasm32-unknown-unknown \
  && rm -rf /var/lib/apt/lists/*

COPY backend/Cargo.toml /backend/Cargo.toml
COPY backend/crates /backend/crates
WORKDIR /wasm
COPY wasm/ ./
RUN wasm-pack build --target web --release --out-dir pkg . -- --locked

FROM node:24-slim AS nest-builder

WORKDIR /app/frontend

ENV SCARF_ANALYTICS=false

COPY frontend/package.json frontend/package-lock.json ./
COPY legal/ /app/legal
COPY --from=wasm-builder /wasm/pkg /app/wasm/pkg
RUN npm ci

COPY frontend/ ./

RUN npx nx build api --configuration=production

COPY desktop/scripts/install-nest-dist-deps.sh /app/desktop/scripts/install-nest-dist-deps.sh
RUN bash /app/desktop/scripts/install-nest-dist-deps.sh

FROM node:24-slim AS www-builder

WORKDIR /app/frontend

ENV SCARF_ANALYTICS=false

COPY frontend/package.json frontend/package-lock.json ./
COPY legal/ /app/legal
COPY --from=wasm-builder /wasm/pkg /app/wasm/pkg
RUN npm ci

COPY frontend/ ./
RUN npx nx build www --configuration=production

FROM postgres:19 AS runtime

ARG APP_VERSION=1.0.0

ARG POSTGREST_VERSION=12.2.3

RUN apt-get update && apt-get install -y --no-install-recommends \
  uuid-runtime \
  nginx \
  ca-certificates \
  curl \
  xz-utils \
  && curl -fsSL \
  "https://github.com/PostgREST/postgrest/releases/download/v${POSTGREST_VERSION}/postgrest-v${POSTGREST_VERSION}-linux-static-x64.tar.xz" \
  | tar xJ -C /usr/local/bin \
  && rm -rf /var/lib/apt/lists/*

COPY --from=node:24-slim /usr/local/bin/node /usr/local/bin/node

ENV POSTGRES_DB=open_trading \
  POSTGRES_USER=open_trading \
  DEBUG=0

RUN mkdir -p /etc/postgresql/certs \
  && openssl req -x509 -newkey rsa:4096 -nodes \
  -keyout /etc/postgresql/certs/server.key \
  -out /etc/postgresql/certs/server.crt \
  -days 365 \
  -subj "/CN=localhost" \
  && chmod 600 /etc/postgresql/certs/server.key \
  && chown -R postgres:postgres /etc/postgresql/certs

COPY docker/init.sql /docker-entrypoint-initdb.d/01-init.sql
COPY docker/bootstrap-roles.sql /docker/bootstrap-roles.sql
COPY docker/bootstrap-roles.sh /docker-entrypoint-initdb.d/02-bootstrap-roles.sh
RUN chmod +x /docker-entrypoint-initdb.d/02-bootstrap-roles.sh

COPY --from=rust-builder /app/target/release/open-trading-api /usr/local/bin/
COPY --from=rust-builder /app/target/release/open-trading-mcp /usr/local/bin/
COPY --from=rust-builder /app/prompts /app/prompts

COPY --from=nest-builder /app/frontend/dist/apps/api /app/nest
COPY --from=www-builder /app/frontend/dist/apps/www/browser /usr/share/nginx/html

COPY docker/nginx.conf /etc/nginx/nginx.conf
COPY docker/entrypoint.sh /usr/local/bin/entrypoint.sh
RUN chmod +x /usr/local/bin/entrypoint.sh

ENV ADDR=0.0.0.0 \
  PORT=2000 \
  MCP_ENABLED=true \
  MCP_BIN=/usr/local/bin/open-trading-mcp \
  BASE_HREF=/

LABEL org.opencontainers.image.title="OpenTrading" \
      org.opencontainers.image.description="Trading workstation for charting, signal analysis, and AI-assisted workflows." \
      org.opencontainers.image.url="https://github.com/Interchouette-ITC/open-trading" \
      org.opencontainers.image.source="https://github.com/Interchouette-ITC/open-trading" \
      org.opencontainers.image.vendor="Interchouette-ITC" \
      org.opencontainers.image.licenses="BUSL-1.1" \
      org.opencontainers.image.version="${APP_VERSION}"

VOLUME ["/var/lib/postgresql"]

EXPOSE 80

ENTRYPOINT ["/usr/local/bin/entrypoint.sh"]
