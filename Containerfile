# Production image: one Rust binary plus built assets, on Debian slim.
# Build:  podman build -t rizzy-hub .
# Run:    see deploy/quadlet/ (or README) - the hub talks to the host's rootless Podman socket.

FROM docker.io/library/node:22-bookworm AS assets
WORKDIR /app
COPY package.json package-lock.json vite.config.ts tsconfig.json ./
RUN npm ci
COPY resources ./resources
COPY public ./public
RUN npm run build

FROM docker.io/library/rust:1-bookworm AS binary
WORKDIR /app
COPY Cargo.toml Cargo.lock build.rs rustfmt.toml ./
COPY crates ./crates
COPY src ./src
COPY database ./database
COPY resources/views ./resources/views
COPY tests ./tests
RUN cargo build --release --locked --bin rizzy-hub

FROM docker.io/library/debian:trixie-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends podman openssh-client ca-certificates tini \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY --from=binary /app/target/release/rizzy-hub /usr/local/bin/rizzy-hub
COPY --from=assets /app/public ./public
COPY resources/views ./resources/views
RUN mkdir -p storage/app/private storage/logs
ENV APP_ENV=production \
    APP_DEBUG=false \
    SERVER_HOST=0.0.0.0 \
    CONTAINER_HOST=unix:///run/podman/podman.sock
EXPOSE 8000
VOLUME ["/app/storage"]
ENTRYPOINT ["/usr/bin/tini", "--"]
CMD ["sh", "-c", "rizzy-hub migrate --force && exec rizzy-hub"]
