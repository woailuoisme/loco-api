ARG RUST_VERSION=1.101
ARG CARGO_CHEF_VERSION=0.1.79

# ── Chef 阶段 ─────────────────────────────────────────────────────────────────
FROM  lukemathwalker/cargo-chef:${CARGO_CHEF_VERSION}-rust-${RUST_VERSION} AS chef
WORKDIR /app
SHELL ["/bin/bash", "-o", "pipefail", "-c"]

# ── Planner 阶段 ──────────────────────────────────────────────────────────────
FROM chef AS planner
COPY Cargo.toml Cargo.lock ./
COPY .cargo/ .cargo/
COPY migration/ migration/
COPY src/ src/
RUN cargo chef prepare --recipe-path recipe.json

# ── Builder 阶段 ──────────────────────────────────────────────────────────────
FROM chef AS builder
COPY --from=planner /app/recipe.json recipe.json

RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/usr/local/cargo/git \
    cargo chef cook --release --locked --bin locos --recipe-path recipe.json

COPY Cargo.toml Cargo.lock ./
COPY .cargo/ .cargo/
COPY migration/ migration/
COPY locales/ locales/
COPY src/ src/
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/usr/local/cargo/git \
    cargo build --release --locked --bin locos \
    && mkdir -p /tmp/storages/logs /tmp/storages/uploads /tmp/storages/tmp

# ── Runtime 阶段 ──────────────────────────────────────────────────────────────
# distroless cc-debian13:nonroot 自带 glibc、libgcc_s、ca-certificates、tzdata（无 shell，UID 65532）
FROM gcr.io/distroless/cc-debian13:nonroot AS runtime

ENV LOCO_ENV=production \
    APP_PORT=5150 \
    APP_BINDING=0.0.0.0 \
    TZ=Asia/Shanghai

WORKDIR /app

COPY --from=builder --chown=65532:65532 /tmp/storages /app/storages
COPY --chown=65532:65532 config/ /app/config/
COPY --from=builder --chown=65532:65532 /app/target/release/locos /app/locos

USER 65532:65532
EXPOSE 5150

ENTRYPOINT ["/app/locos"]
CMD ["start", "--no-banner"]
