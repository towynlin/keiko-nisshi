# Web bundle (keiko-web). The rust image has no wasm32 target, so use
# wolfi-base with rustup, and trunk's static (musl) release binary pinned by checksum.
# trunk fetches the wasm-bindgen and wasm-opt versions it needs.
FROM cgr.dev/chainguard/wolfi-base:latest@sha256:cfff18f50a493b2187d38f35387a4ba2c906ecbc9fc80c3434fdb526837ed063 AS web
ARG RUST_VERSION=1.100.1
ARG TRUNK_VERSION=0.22.2
ARG TRUNK_SHA256_AMD64=4a90216d93c553f3d8b7401fce0dee588e0fb1eb1c6a379ebac81fabe820f25b
ARG TRUNK_SHA256_ARM64=3485963cc854763d098a9702b5c98834fa7bfed7240a457ef00a5612b403c9e1
ARG TARGETARCH
RUN apk add --no-cache rustup build-base curl
RUN rustup-init -y -q --profile minimal --default-toolchain "$RUST_VERSION" -t wasm32-unknown-unknown
RUN case "$TARGETARCH" in \
      arm64) arch=aarch64 sum="$TRUNK_SHA256_ARM64" ;; \
      *) arch=x86_64 sum="$TRUNK_SHA256_AMD64" ;; \
    esac \
 && curl -fsSLo /tmp/trunk.tgz "https://github.com/trunk-rs/trunk/releases/download/v$TRUNK_VERSION/trunk-$arch-unknown-linux-musl.tar.gz" \
 && echo "$sum  /tmp/trunk.tgz" | sha256sum -c - \
 && tar -xzf /tmp/trunk.tgz -C /usr/local/bin trunk
ENV PATH=/root/.cargo/bin:$PATH
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY seed ./seed
RUN cd crates/keiko-web && trunk build --release --locked

# Build on Wolfi so glibc matches the runtime image. Chainguard images are
# signed and ship SBOMs; the public tier has only `latest`, so pin by digest.
FROM cgr.dev/chainguard/rust:latest@sha256:c14892ef6be91f7da7c4a62fe23dcbd98fa0d7486ef3b02869c84e8070a30ab0 AS build
WORKDIR /home/nonroot/src
COPY --chown=nonroot:nonroot Cargo.toml Cargo.lock ./
COPY --chown=nonroot:nonroot crates ./crates
# build.rs embeds the bundle into the binary.
COPY --from=web --chown=nonroot:nonroot /src/crates/keiko-web/dist ./crates/keiko-web/dist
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
