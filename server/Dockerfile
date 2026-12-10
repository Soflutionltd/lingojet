FROM rust:1-bookworm AS builder

RUN apt-get update && apt-get install -y --no-install-recommends \
    g++ \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /src

# Copy workspace manifests and crate sources
COPY Cargo.toml Cargo.lock build.rs ./
COPY src ./src
COPY include ./include
COPY vendor ./vendor
COPY examples ./examples
COPY bindings ./bindings
COPY server ./server

RUN cargo build --release --package lingojet-server --bin lingojet-server

FROM debian:bookworm-slim

RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates \
    curl \
    libstdc++6 \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 --home-dir /nonexistent --shell /usr/sbin/nologin lingojet \
    && mkdir -p /models \
    && chown -R lingojet:lingojet /models

COPY --from=builder /src/target/release/lingojet-server /usr/local/bin/lingojet-server

USER lingojet

ENV HOST=0.0.0.0
ENV PORT=4780
ENV LINGOJET_CACHE_DIR=/models
ENV LINGOJET_THREADS=6
ENV LINGOJET_MAX_CACHED_PAIRS=6
ENV LINGOJET_MAX_CONCURRENT=2

EXPOSE 4780

HEALTHCHECK --interval=30s --timeout=5s --start-period=15s --retries=3 \
  CMD curl -fsS http://127.0.0.1:4780/health || exit 1

CMD ["/usr/local/bin/lingojet-server"]
