FROM debian:trixie-slim

ARG TARGETARCH
ENV DEBIAN_FRONTEND=noninteractive
ENV LANG=C.UTF-8
ENV MODE=setup
ENV RESOLUTION=1920x1080
ENV HTTP_PORT=8080
ENV FPS_TARGET=60
ENV JPEG_QUALITY=78
ENV AUTH_PASSWORD=""

WORKDIR /opt/rustx-src
COPY install.sh rustx rustx-update icons.tar.gz ./
COPY bin/ ./bin/

RUN apt-get update -y && \
    apt-get install -y --no-install-recommends curl ca-certificates && \
    bash /opt/rustx-src/install.sh -y --mode "${MODE}" --res "${RESOLUTION}" --port "${HTTP_PORT}" --fps "${FPS_TARGET}" --quality "${JPEG_QUALITY}" --user desk && \
    rm -rf /opt/rustx-src

USER desk
WORKDIR /home/desk
ENV HOME=/home/desk
ENV USER=desk

EXPOSE 8080
CMD ["/usr/local/bin/rustx-web-session"]
