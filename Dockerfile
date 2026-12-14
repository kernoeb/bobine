# syntax=docker/dockerfile:1

# The UI build is plain files, so it runs once on the build machine's platform.
FROM --platform=$BUILDPLATFORM oven/bun:1.4.5-alpine AS ui
WORKDIR /src
COPY package.json bun.lock ./
RUN bun install --frozen-lockfile
COPY ui ./ui
COPY scripts ./scripts
RUN bun scripts/build-ui.ts && test -f dist/index.html

FROM rust:1.99-alpine AS build
ARG TARGETPLATFORM
RUN apk add --no-cache musl-dev
WORKDIR /src
COPY Cargo.toml Cargo.lock build.rs ./
COPY src ./src
COPY --from=ui /src/dist ./dist
# Alpine's Rust targets musl and links statically, so the binary runs in scratch.
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,id=bobine-target-$TARGETPLATFORM,target=/src/target \
    cargo build --release --locked \
    && cp target/release/bobine /bobine \
    && mkdir -p /data

FROM scratch
COPY --from=build /bobine /bobine
# A fresh named volume copies this folder, owner included, so SQLite can write.
COPY --from=build --chown=10001:10001 /data /data
ENV BOBINE_DATA=/data \
    BOBINE_ADDR=0.0.0.0:8080
USER 10001:10001
VOLUME /data
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=5s --start-period=5s --retries=3 \
    CMD ["/bobine", "healthcheck"]
ENTRYPOINT ["/bobine"]
