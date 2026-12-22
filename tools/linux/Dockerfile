# Linux verification image for Aiden's Wayland and X11 clients: the pinned nightly
# toolchain, a headless Weston to run windows on, Mesa's software Vulkan
# (lavapipe) and GL (llvmpipe) so wgpu renders without a GPU, xkbcommon,
# and the shell Aiden starts by default. The web view engines are the
# runtime libraries only (the host loads them at run time): WPE WebKit with
# WPEBackend-fdo, and WebKitGTK 4.1 (the fallback). Sway, wlrctl and grim
# drive web views with real seat input (headless Weston has no seat).
#
# The X11 stage runs Aiden on Xvfb under Openbox, an EWMH/ICCCM window
# manager that honors _MOTIF_WM_HINTS (no frame for a client-side decorated
# window), _NET_WM_MOVERESIZE and _NET_WM_STATE. The host loads libxcb and
# libxkbcommon-x11 at run time; lavapipe's X11 WSI and Mesa's EGL/GLX link
# the xcb extension libraries listed with them (ldd on libvulkan_lvp.so and
# libEGL_mesa.so.0), named here so the X11 run does not depend on sway
# pulling them in. xdotool injects real X input (XTEST), xprop / xwininfo /
# xdpyinfo read window properties and geometry, xclip drives the
# CLIPBOARD selection, ImageMagick's `import` shoots the root window and jq
# reads the control channel's JSON replies.
#
# The build context only needs rust-toolchain.toml; tools/linux/verify.sh
# builds the image from a context holding just that and runs it.
FROM debian:trixie AS display-runtime

ENV DEBIAN_FRONTEND=noninteractive \
	LANG=C.UTF-8 \
	RUSTUP_HOME=/usr/local/rustup \
	CARGO_HOME=/usr/local/cargo \
	PATH=/usr/local/cargo/bin:$PATH

RUN apt-get update && apt-get install -y --no-install-recommends \
		build-essential \
		ca-certificates \
		curl \
		git \
		weston \
		libwayland-client0 \
		libwayland-cursor0 \
		libxkbcommon0 \
		xkb-data \
		mesa-vulkan-drivers \
		libvulkan1 \
		vulkan-tools \
		libegl1 \
		libegl-mesa0 \
		libgl1-mesa-dri \
		adwaita-icon-theme \
		fonts-dejavu-core \
		zsh \
		socat \
		procps \
		libwpewebkit-2.0-1 \
		libwpebackend-fdo-1.0-1 \
		libwebkit2gtk-4.1-0 \
		sway \
		wlrctl \
		grim \
		xvfb \
		openbox \
		x11-utils \
		xdotool \
		xclip \
		imagemagick \
		jq \
		libxcb1 \
		libx11-xcb1 \
		libxcb-dri3-0 \
		libxcb-present0 \
		libxcb-randr0 \
		libxcb-sync1 \
		libxcb-xfixes0 \
		libxcb-shm0 \
		libxshmfence1 \
		libxkbcommon-x11-0 \
	&& rm -rf /var/lib/apt/lists/*

FROM display-runtime AS smoke
COPY --from=oven/bun:1.4.5 /usr/local/bin/bun /usr/local/bin/bun
ARG SMOKE_UID=1000
ARG SMOKE_GID=1000
RUN (getent group "$SMOKE_GID" || groupadd -g "$SMOKE_GID" smoke) \
	&& useradd -m -s /bin/bash -u "$SMOKE_UID" -g "$SMOKE_GID" smoke
USER smoke

FROM display-runtime AS verify
RUN curl -sSf https://sh.rustup.rs | sh -s -- -y --no-modify-path --profile minimal --default-toolchain none

# The toolchain rust-toolchain.toml pins, installed once into the image.
COPY rust-toolchain.toml /opt/toolchain/rust-toolchain.toml
RUN cd /opt/toolchain && rustup toolchain install && rustup show active-toolchain

WORKDIR /src
