# Builds and tests BridgeCraft on Linux, and builds the Windows .exe with MinGW. See README.md.
# 1.99.1 is the Rust that release.yml uses.
FROM rust:1.99.1-trixie@sha256:8a4e90c7946b74626488b1446f712c0fe0ed1a596cbd3d871684bc9c5433ae07

# mingw-w64: `ring` compiles C, and the `windows` crates need dlltool. CI installs poppler-utils as well.
RUN apt-get update -q && apt-get install -yq --no-install-recommends mingw-w64 poppler-utils \
    && rm -rf /var/lib/apt/lists/*
RUN rustup component add clippy && rustup target add x86_64-pc-windows-gnu wasm32-unknown-unknown

# The version CI's cargo-deny action uses.
RUN set -eu; name=cargo-deny-0.22.2-x86_64-unknown-linux-musl; cd /tmp; \
    curl -fsSLO "https://github.com/EmbarkStudios/cargo-deny/releases/download/0.22.2/$name.tar.gz"; \
    echo "9f831cfb5d03a5093c0810091a7bd3b5e4724a1288cbe5718d8ce8cef2590adf  $name.tar.gz" | sha256sum --check; \
    tar xzf "$name.tar.gz"; install "$name/cargo-deny" /usr/local/bin/; rm -rf "$name" "$name.tar.gz"

# A new volume takes its owner from the folder it is mounted on.
RUN useradd --uid 1000 --create-home dev && mkdir /cargo /target && chown dev:dev /cargo /target
ENV CARGO_HOME=/cargo CARGO_TARGET_DIR=/target
USER dev
