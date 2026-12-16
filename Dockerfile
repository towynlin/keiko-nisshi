# Build on Debian 13 so glibc matches the runtime image.
FROM rust:1-trixie@sha256:df62ac7989cb1de3fe91497ed50fdb5148534baafcb75bdabef0a5f7b965f7a2 AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
RUN cargo build --release --locked -p keiko-server

# Runtime: distroless glibc + libgcc. No shell, no package manager.
# Pinned by digest; bump deliberately to pick up security rebuilds.
#
# Starts as root only because Fly mounts volumes root-owned: keiko-server
# chowns /data to uid 65532 (distroless `nonroot`) and drops root before
# serving. CA certificates aren't needed (rustls-acme uses webpki-roots).
FROM gcr.io/distroless/cc-debian13@sha256:d3060f1f46d2e4b2e11b5dfc1244df4402ec9f3e3cc2ecca5eae6bd1ee76890a
COPY --from=build /src/target/release/keiko-server /keiko-server
EXPOSE 8443
ENTRYPOINT ["/keiko-server"]
