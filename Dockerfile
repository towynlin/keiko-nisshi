# Build
FROM rust:1-bookworm AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
RUN cargo build --release --locked -p keiko-server

# Runtime: sqlite3 is included for `fly ssh console -C "sqlite3 ..."` queries.
FROM debian:bookworm-slim
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates sqlite3 \
 && rm -rf /var/lib/apt/lists/*
COPY --from=build /src/target/release/keiko-server /usr/local/bin/keiko-server
EXPOSE 8443
CMD ["keiko-server"]
