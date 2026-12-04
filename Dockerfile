ARG RUST_VERSION=1.100
ARG CARGO_CHEF_VERSION=0.1.78

# ── Chef 阶段 ─────────────────────────────────────────────────────────────────
FROM lukemathwalker/cargo-chef:${CARGO_CHEF_VERSION}-rust-${RUST_VERSION} AS chef
WORKDIR /app
SHELL ["/bin/bash", "-o", "pipefail", "-c"]

# ── Planner 阶段 ──────────────────────────────────────────────────────────────
FROM chef AS planner
COPY . .
RUN cargo chef prepare --recipe-path recipe.json

# ── Builder 阶段 ──────────────────────────────────────────────────────────────
FROM chef AS builder
COPY --from=planner /app/recipe.json recipe.json

RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/usr/local/cargo/git \
    cargo chef cook --release --locked --bin locos --recipe-path recipe.json

COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/usr/local/cargo/git \
    cargo build --release --locked --bin locos

# ── Runtime 阶段 ──────────────────────────────────────────────────────────────
FROM debian:trixie-slim AS runtime

ENV LOCO_ENV=production \
    APP_PORT=5150 \
    APP_BINDING=0.0.0.0 \
    TZ=Asia/Shanghai

WORKDIR /app

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates tzdata curl \
    && ln -snf /usr/share/zoneinfo/$TZ /etc/localtime && echo $TZ > /etc/timezone \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd -g 10001 app \
    && useradd -u 10001 -g 10001 -M -s /usr/sbin/nologin app \
    && mkdir -p /app/storages/logs /app/storages/uploads /app/storages/tmp \
    && chown -R 10001:10001 /app/storages \
    && ln -s /bin/locos /app/locos

COPY --chown=10001:10001 config/ /app/config/
COPY --from=builder --chown=10001:10001 /app/target/release/locos /bin/locos

USER 10001:10001
EXPOSE 5150

ENTRYPOINT ["/app/locos"]
CMD ["start", "--no-banner"]
