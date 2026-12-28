#!/usr/bin/env bash
# Build the package manager and install its binary into /usr/bin (or AELUM_BIN_DIR).
#
# Replaces the destination atomically with a same-directory rename, so the
# copy also works while the old binary is executing. Running instances keep
# the old binary until they are closed and opened again.
#
# Usage:
#   ./scripts/install-aelum-package-installer.sh          # release build
#   ./scripts/install-aelum-package-installer.sh --debug  # debug build
#   ./scripts/install-aelum-package-installer.sh --no-build
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

profile="release"
build=true

while [[ $# -gt 0 ]]; do
    case "$1" in
        --debug) profile="debug" ;;
        --release) profile="release" ;;
        --no-build) build=false ;;
        -h|--help)
            sed -n '2,11p' "$0" | sed 's/^# \?//'
            exit 0
            ;;
        *)
            echo "Unknown option: $1" >&2
            exit 2
            ;;
    esac
    shift
done

name="aelum-package-installer"

if $build; then
    cargo_args=(--bin "$name")
    if [[ "$profile" == "release" ]]; then
        cargo_args+=(--release)
    fi
    cargo build "${cargo_args[@]}"
fi

if [[ "$profile" == "release" ]]; then
    build_dir="$ROOT/target/release"
else
    build_dir="$ROOT/target/debug"
fi

src="$build_dir/$name"
if [[ ! -x "$src" ]]; then
    echo "Error: built binary not found: $src" >&2
    exit 1
fi

dest_dir="${AELUM_BIN_DIR:-/usr/bin}"
SUDO=()
if [[ ${EUID:-$(id -u)} -ne 0 ]]; then
    # Find the nearest existing ancestor so a new AELUM_BIN_DIR under a
    # writable directory does not require root.
    probe="$dest_dir"
    while [[ ! -e "$probe" && "$probe" != "/" ]]; do
        probe="$(dirname "$probe")"
    done
    if [[ ! -w "$probe" ]]; then
        command -v sudo >/dev/null 2>&1 || {
            echo "Error: $dest_dir is not writable and sudo is unavailable." >&2
            exit 1
        }
        SUDO=(sudo)
    fi
fi
as_root() {
    if [[ ${#SUDO[@]} -gt 0 ]]; then
        "${SUDO[@]}" "$@"
    else
        "$@"
    fi
}

as_root mkdir -p "$dest_dir"
# Copy to a temp name in the same directory, then rename over the old inode;
# writing directly onto a running executable fails with ETXTBSY.
tmp="$(as_root mktemp "$dest_dir/.$name.XXXXXX")"
if ! as_root install -m 0755 "$src" "$tmp"; then
    as_root rm -f "$tmp"
    echo "Error: failed to install $name" >&2
    exit 1
fi
if ! as_root mv -f "$tmp" "$dest_dir/$name"; then
    as_root rm -f "$tmp"
    echo "Error: failed to replace $dest_dir/$name" >&2
    exit 1
fi
echo "Installed $dest_dir/$name"
