# Reproducible build matching the host stack (Arch: GTK 4.24, libadwaita 1.10).
FROM archlinux:latest

RUN pacman -Syu --noconfirm --needed \
        rust pkgconf gtk4 libadwaita polkit curl xz

WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY data ./data

RUN cargo build --release --locked

# GUI smoke test inside the container needs a display; run with:
#   docker run --rm -it -e DISPLAY=$DISPLAY -v /tmp/.X11-unix:/tmp/.X11-unix \
#     aelum-package-installer-build target/release/aelum-package-installer
