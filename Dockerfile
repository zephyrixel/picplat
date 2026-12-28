FROM oven/bun:1 AS frontend
WORKDIR /app
COPY package.json bun.lock ./
RUN bun install --frozen-lockfile
COPY index.html vite.config.ts tsconfig.json ./
COPY web ./web
RUN bun run build

FROM rust:1-bookworm AS backend
WORKDIR /app
COPY Cargo.toml Cargo.lock ./
COPY src ./src
RUN cargo build --release

FROM debian:bookworm-slim
ARG INSTALL_FFMPEG=false
RUN packages="ca-certificates curl"; \
    if [ "$INSTALL_FFMPEG" = "true" ]; then packages="$packages ffmpeg"; fi; \
    apt-get update && apt-get install -y --no-install-recommends $packages && \
    rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY --from=backend /app/target/release/picplat /app/picplat
COPY --from=frontend /app/web/dist /app/web/dist
ENV HOST=0.0.0.0 PORT=3000 RUST_LOG=info
EXPOSE 3000
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 CMD ["curl", "--fail", "http://localhost:3000/api/health"]
CMD ["/app/picplat"]
