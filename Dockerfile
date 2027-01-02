# syntax=docker/dockerfile:1
# Multi-stage Docker build for S3-Hive distributed node (`s3-hive`, symlinked as `s3-fly-node`)
# Supports linux/amd64 and linux/arm64 multi-arch builds
FROM rust:1-bookworm AS builder

WORKDIR /app

# Copy workspace manifests & crates (s3-fly-desktop is excluded from server build)
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates

# Release builds pass the tag version; `s3-hive --version` reports it
ARG S3_HIVE_VERSION=""
ENV S3_HIVE_VERSION=${S3_HIVE_VERSION}

# Build the headless distributed node binary in release mode with BuildKit caches
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/app/target \
    cargo build --release --locked -p s3-hive --bin s3-hive \
    && cp /app/target/release/s3-hive /usr/local/bin/s3-hive

FROM debian:bookworm-slim AS runtime

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/*

COPY --from=builder /usr/local/bin/s3-hive /usr/local/bin/s3-hive
RUN ln -s /usr/local/bin/s3-hive /usr/local/bin/s3-fly-node

RUN mkdir -p /data
VOLUME ["/data"]
EXPOSE 9000

ENV S3_HIVE_BIND=0.0.0.0:9000
ENV S3_HIVE_DATA_DIR=/data

ENTRYPOINT ["/usr/local/bin/s3-hive"]
