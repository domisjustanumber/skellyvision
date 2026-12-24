# The container for the LuckFox Aura SDK. The SDK needs Python 2 (repo, and the U-Boot packing), which
# newer Ubuntu releases do not have. The packages are those of the SDK Quick Start, and the tools of
# the image checks. The CI job `aura` and tools/build_aura_image.py use this file.
FROM ubuntu:22.04
ARG UID
ARG GID
RUN apt-get update -q && DEBIAN_FRONTEND=noninteractive apt-get install -y -q \
      --no-install-recommends git ssh make gcc gcc-multilib g++-multilib expect g++ \
      gawk texinfo libssl-dev bison flex fakeroot cmake unzip gperf autoconf pkg-config \
      lz4 gettext libtool automake autoconf-archive python2 python3 python-is-python3 \
      scons device-tree-compiler libncurses-dev bc rsync cpio file wget squashfs-tools \
      xz-utils bzip2 curl patch perl ca-certificates locales time \
      xxd e2fsprogs dosfstools mtools zstd \
    && rm -rf /var/lib/apt/lists/* \
    && locale-gen en_US.UTF-8 \
    && groupadd -o -g "$GID" builder && useradd -o -m -u "$UID" -g "$GID" builder
ENV LANG=en_US.UTF-8
USER builder
