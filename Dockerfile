# syntax=docker/dockerfile:1

# ---- PWA (platform independent) -------------------------------------------
FROM --platform=$BUILDPLATFORM docker.io/library/node:26-alpine AS web
RUN apk add --no-cache brotli
WORKDIR /web
COPY web/package.json web/package-lock.json ./
RUN npm ci --no-audit --no-fund
COPY web/ ./
RUN npm run build \
    # Precompressed variants; the hub serves the one the browser accepts.
    && find dist -type f \( -name '*.html' -o -name '*.js' -o -name '*.css' -o -name '*.svg' \
         -o -name '*.webmanifest' \) -exec gzip -9 -k {} \; -exec brotli -q 11 -k {} \;

# ---- Hub -------------------------------------------------------------------
FROM docker.io/library/rust:1.100.1-slim AS build
WORKDIR /app
# rust-toolchain.toml pins the version.
COPY rust-toolchain.toml ./
RUN rustup toolchain install
COPY Cargo.toml Cargo.lock ./
COPY crates crates
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/app/target \
    cargo build --release --locked -p tapocam \
    && cp target/release/tapocam /tapocam

# ---- Runtime: distroless (glibc, no shell), non-root ------------------------
FROM gcr.io/distroless/cc-debian13:nonroot
COPY --from=build /tapocam /usr/local/bin/tapocam
COPY --from=web /web/dist /app/web
ENV TAPOCAM_WEB_DIR=/app/web \
    TAPOCAM_DATA_DIR=/data \
    TAPOCAM_HTTP=127.0.0.1:8080 \
    RUST_LOG=tapocam=info,tapo=info
VOLUME /data
# Host networking: HTTP on 127.0.0.1:8080 (behind a reverse proxy) and the
# WebRTC UDP port 8189 on the LAN address.
EXPOSE 8080/tcp 8189/udp
ENTRYPOINT ["/usr/local/bin/tapocam"]
