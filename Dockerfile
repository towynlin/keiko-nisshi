# Build on Wolfi so glibc matches the runtime image. Chainguard images are
# signed and ship SBOMs; the public tier has only `latest`, so pin by digest.
FROM cgr.dev/chainguard/rust:latest@sha256:c14892ef6be91f7da7c4a62fe23dcbd98fa0d7486ef3b02869c84e8070a30ab0 AS build
WORKDIR /home/nonroot/src
COPY --chown=nonroot:nonroot Cargo.toml Cargo.lock ./
COPY --chown=nonroot:nonroot crates ./crates
COPY --chown=nonroot:nonroot seed ./seed
RUN cargo build --release --locked -p keiko-server

# Runtime: Wolfi glibc + libgcc. No shell, no package manager.
# Pinned by digest; bump deliberately to pick up security rebuilds.
FROM cgr.dev/chainguard/glibc-dynamic:latest@sha256:a6de5304f0918018c49bb04bc21f39e6ca8495b5dca2db3a4afe2ae85b466763
# The image defaults to uid 65532. Start as root only because Fly mounts
# volumes root-owned: keiko-server chowns /data to 65532 (`nonroot`) and
# drops root before serving. CA certificates aren't needed (rustls-acme uses
# webpki-roots).
USER root
COPY --from=build /home/nonroot/src/target/release/keiko-server /keiko-server
EXPOSE 8443
ENTRYPOINT ["/keiko-server"]
