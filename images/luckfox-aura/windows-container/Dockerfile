# The container that runs tools/build_aura_image.py on Windows (tools/build-aura-image.cmd). It
# starts the build containers through the Docker of the computer.
FROM docker:28-cli AS docker
FROM python:3.13-slim-bookworm
RUN apt-get update -q && apt-get install -y -q --no-install-recommends git openssl \
    && rm -rf /var/lib/apt/lists/*
COPY --from=docker /usr/local/bin/docker /usr/local/bin/docker
COPY --from=docker /usr/local/libexec/docker/cli-plugins/docker-buildx /usr/local/libexec/docker/cli-plugins/
COPY run.sh /run.sh
# A new Docker volume takes the owner of this folder.
RUN mkdir /mnt/aura && chown 1000:1000 /mnt/aura
ENV HOME=/tmp AURA_VOLUME=aura-build
ENTRYPOINT ["sh", "/run.sh"]
