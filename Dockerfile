# syntax=docker/dockerfile:1
FROM rust:1.100.1-alpine3.23 AS build
RUN apk add --no-cache bash build-base libjpeg-turbo-static
WORKDIR /src
COPY . .
ENV MUSL_TURBOJPEG_DIR=/usr/lib
ENV RUSTFLAGS="-C target-feature=+crt-static -D warnings"
RUN target="$(rustc -vV | awk '/^host:/ {print $2}')" && \
    cargo build --locked --workspace --bins --release --target "$target" && \
    mkdir /bundle && \
    for bin in $(bash rustx-update --list); do \
        cp "target/$target/release/$bin" /bundle/ || exit 1; \
    done

# The release workflow exports this stage on native amd64 and arm64 runners.
FROM scratch AS bundle
COPY --from=build /bundle/ /

FROM debian:trixie-slim
ENV LANG=C.UTF-8
ENV MODE=setup
ENV RESOLUTION=1920x1080
ENV HTTP_PORT=8080
ENV FPS_TARGET=60
ENV JPEG_QUALITY=78
RUN --mount=type=bind,source=.,target=/src \
    --mount=type=bind,from=bundle,source=/,target=/bundle \
    RUSTX_BIN_DIR=/bundle bash /src/install.sh -y --no-start --mode setup && \
    rm -rf /var/lib/apt/lists/* && \
    install -d -m 1777 /tmp/.X11-unix

COPY docker-entrypoint.sh /usr/local/bin/rustx-docker-entrypoint
USER desk
WORKDIR /home/desk
ENV HOME=/home/desk
ENV USER=desk

EXPOSE 8080
CMD ["bash", "/usr/local/bin/rustx-docker-entrypoint"]
