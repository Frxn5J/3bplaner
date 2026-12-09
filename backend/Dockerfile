# syntax=docker/dockerfile:1

# ---- build ----
FROM rust:1-bookworm AS build
WORKDIR /app

# Build the dependencies first, so editing the code does not recompile them every deploy.
COPY Cargo.toml Cargo.lock ./
RUN mkdir src && echo "fn main() {}" > src/main.rs \
    && cargo build --release \
    && rm -rf src target/release/deps/backend*

COPY src ./src
# COPY keeps the files' old timestamps, which are older than the placeholder built above:
# without touching, cargo would think it is up to date and ship the empty program.
RUN touch src/*.rs && cargo build --release

# ---- run ----
FROM debian:bookworm-slim
# ca-certificates: the catalog sync talks to an https site. curl: used by the container healthcheck.
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 --home-dir /data app \
    && mkdir /data && chown app /data

COPY --from=build /app/target/release/backend /usr/local/bin/backend

USER app
ENV HOST=0.0.0.0 \
    PORT=3100 \
    DATABASE_PATH=/data/3bplaner.db \
    RUST_LOG=info
VOLUME /data
EXPOSE 3100
CMD ["backend"]
