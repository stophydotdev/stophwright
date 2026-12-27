# Deploying the Rust library

The library needs a Chromium it can start, or the address of one that runs elsewhere. A `Pool` sizes itself from the cores and memory it finds, a container's limits included.

## Any Linux server

- Run as a user other than root. Chromium's sandbox refuses root.
- Allow unprivileged user namespaces, which the sandbox is built on. When they are off, the launch fails and names the kernel setting.
- Run `stophwright install` as the user the service runs as, or set `STOPHWRIGHT_CHROME`.
- Install the shared libraries and fonts Chromium needs. The [Dockerfile below](#docker) lists them for Debian.
- Run the service under something that ends its whole process tree, such as a container or systemd.

## Docker

A complete image, for a program named `app`:

```dockerfile
FROM rust:1.100.1-bookworm AS build
WORKDIR /src
COPY . .
RUN cargo build --release && cp target/release/app /usr/local/bin/ \
    && cargo install stophwright --features cli --locked && stophwright install

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends \
        ca-certificates fonts-liberation libasound2 libatk-bridge2.0-0 libatk1.0-0 \
        libatspi2.0-0 libcairo2 libcups2 libdbus-1-3 libdrm2 libexpat1 libgbm1 libglib2.0-0 \
        libnspr4 libnss3 libpango-1.0-0 libx11-6 libxcb1 libxcomposite1 libxdamage1 libxext6 \
        libxfixes3 libxkbcommon0 libxrandr2 \
    && rm -rf /var/lib/apt/lists/* && useradd --create-home app
COPY --from=build /usr/local/bin/app /usr/local/bin/app
COPY --from=build --chown=app /root/.cache/stophwright /home/app/.cache/stophwright
USER app
ENTRYPOINT ["app"]
```

Docker's default seccomp profile blocks user namespaces, so the sandbox cannot start. Pass a profile that allows them, or turn the filter off for this container, and give Chromium more shared memory:

```sh
docker run --security-opt seccomp=unconfined --shm-size 512m <image>
```

Do not pass `--no-sandbox` for pages you do not trust.

## More than one machine

`Pool::capacity()` is how many reads a machine runs at once: its cores times `Settings::per_core`, 3 by default. More reads wait. `Pool::resume` waits a second at most: on a full machine it fails with `ErrorKind::Busy`. Answer that with HTTP 503, so the load balancer tries another machine.

## Where Chromium cannot run

Keep the browser on a machine that can run it. Put its `cdp_url()` behind a `wss://` address that checks who asks, keep the path of the URL secret, and call `Browser::connect` from your code.

## Fly.io

Suspend idle machines instead of keeping one running: a suspended machine resumes with its browser already started. For one core, where capacity is 3:

```toml
[http_service]
  auto_stop_machines = "suspend"
  auto_start_machines = true
  min_machines_running = 0

  [http_service.concurrency]
    type = "requests"
    soft_limit = 2 # Pool::capacity() - 1
    hard_limit = 3 # Pool::capacity()
```

Fly advises suspend only for machines with 2 GB of memory or less. After a resume the pool checks that its browser still answers, and replaces it if not.
