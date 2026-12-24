# The container that builds the gige-bridge program for the Aura, with the versions of the CI job
# `linux`. zig links against an old glibc, and the v4l2 bindings need libclang.
FROM rust:1.100.1-slim-bookworm
RUN apt-get update -q && DEBIAN_FRONTEND=noninteractive apt-get install -y -q \
      --no-install-recommends git libclang-dev python3-pip \
    && rm -rf /var/lib/apt/lists/* \
    && pip install --break-system-packages --no-cache-dir cargo-zigbuild==0.24.1 ziglang==0.17.1 \
    && rustup target add aarch64-unknown-linux-gnu
