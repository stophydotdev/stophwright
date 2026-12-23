# The scale bench and Chromium in one image, to run it on a machine of a set size.
# From the repository root:
#   docker build -f rust/examples/scale/Dockerfile -t stophwright-scale .
#   docker run --rm --security-opt seccomp=unconfined --cpus 1 --memory 2g --memory-swap 2g \
#     --shm-size 512m stophwright-scale reads --header --reads 200 --concurrency 10 --browsers 1 \
#     --contexts 10 --block fast,images,fonts,media
# Docker's default seccomp profile blocks the user namespaces Chromium's sandbox needs; a Fly
# Machine, a Firecracker VM, applies none, so unconfined keeps the sandbox as it runs there.

FROM rust:1.100.1-bookworm AS build
WORKDIR /src
COPY rust .
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --features cli --example scale --bin stophwright \
    && cp target/release/examples/scale target/release/stophwright /usr/local/bin/ \
    && HOME=/root stophwright install

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends \
        ca-certificates fonts-liberation libasound2 libatk-bridge2.0-0 libatk1.0-0 \
        libatspi2.0-0 libcairo2 libcups2 libdbus-1-3 libdrm2 libexpat1 libgbm1 libglib2.0-0 \
        libnspr4 libnss3 libpango-1.0-0 libx11-6 libxcb1 libxcomposite1 libxdamage1 libxext6 \
        libxfixes3 libxkbcommon0 libxrandr2 \
    && rm -rf /var/lib/apt/lists/*
COPY --from=build /root/.cache/stophwright /opt/stophwright
COPY --from=build /usr/local/bin/scale /usr/local/bin/scale
RUN ln -s /opt/stophwright/chromium-*/chrome /usr/local/bin/chromium \
    && ! ldd /usr/local/bin/chromium | grep "not found" \
    && useradd --create-home bench
ENV STOPHWRIGHT_CHROME=/usr/local/bin/chromium
USER bench
ENTRYPOINT ["scale"]
CMD ["reads", "--header"]
