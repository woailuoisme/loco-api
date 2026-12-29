# 供 CNB 原生多架构流水线（amd64 + arm64:v8）使用的构建镜像
FROM rust:1.101-trixie

RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        cmake \
        lld \
    && rm -rf /var/lib/apt/lists/*

# 启用 lld 加速 thin-LTO 链接（原生 amd64 / arm64 均适用）
ENV RUSTFLAGS="-C link-arg=-fuse-ld=lld"
