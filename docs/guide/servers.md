# Running on a server

## Any Linux server

- **Not as root.** Chromium's sandbox refuses root. Run as another user.
- **Install Chromium as the user that runs your program,** as it goes to that user's cache.
- **Install the system libraries and fonts** once, as the [quick start](quick-start.md#install) shows.
- **Unprivileged user namespaces** must be allowed, as the sandbox is built on them. If they are off, the launch fails and says so.

## Docker

Docker's default seccomp profile blocks user namespaces, so the sandbox cannot start. Pass a profile that allows them, or turn the filter off for this container, and give Chromium more shared memory:

```sh
docker run --security-opt seccomp=unconfined --shm-size 512m <image>
```

## More, for Rust

[Deploying](../../rust/DEPLOY.md) has a complete Dockerfile, how to spread reads over several machines, and settings for Fly.io.
