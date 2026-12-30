FROM rust:bookworm

RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        meson ninja-build nasm pkg-config \
        zlib1g-dev libva-dev libasound2-dev libfontconfig1-dev \
        libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libxcb1-dev \
    && rm -rf /var/lib/apt/lists/*

RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        fonts-dejavu-core shellcheck desktop-file-utils xdg-utils xvfb xauth dbus \
    && rm -rf /var/lib/apt/lists/*

RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        libvulkan1 mesa-vulkan-drivers libegl1 libgl1-mesa-dri \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /yoru
