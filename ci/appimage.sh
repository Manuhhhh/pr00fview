#!/usr/bin/env bash
# Package the committed HEAD as a Linux AppImage in target/appimage/.
# It builds in Debian bookworm so the result runs on glibc 2.35 and newer.
set -euo pipefail

linuxdeploy_tag=1-alpha-20251107-1
linuxdeploy_sha256=c20cd71e3a4e3b80c3483cef793cda3f4e990aca14014d23c544ca3ce1270b4d

if [ "${1:-}" != --inside ]; then
    cd "$(dirname "$0")/.."
    command -v docker >/dev/null || { echo 'appimage: docker is required' >&2; exit 1; }
    if [ -n "$(git status --porcelain)" ]; then
        echo 'appimage: uncommitted changes are NOT packaged; building HEAD' >&2
    fi
    out=$PWD/target/appimage
    rm -rf "$out/src" "$out/AppDir" "$out"/Pr00fview-*.AppImage "$out/SHA256SUMS"
    mkdir -p "$out/src"
    # -m: fresh timestamps, so the cached target never hides a source change.
    git archive HEAD | tar -xm -C "$out/src"
    # Read everything from the extracted tree, never from the working copy.
    rust=$(sed -n 's/^channel *= *"\(.*\)"/\1/p' "$out/src/rust-toolchain.toml")
    version=$(sed -n '/^\[workspace\.package\]/,/^\[/s/^version *= *"\(.*\)"/\1/p' "$out/src/Cargo.toml")
    [ -n "$rust" ] && [ -n "$version" ] || { echo 'appimage: cannot read the Rust or package version' >&2; exit 1; }
    docker run --rm -e OWNER="$(id -u):$(id -g)" -e VERSION="$version" -v "$out:/work" \
        "rust:$rust-bookworm" bash /work/src/ci/appimage.sh --inside
    echo "appimage: $out/Pr00fview-$version-x86_64.AppImage"
    # The updater installs only releases whose sums are signed.
    if [ -n "${PR00FVIEW_SIGNING_KEY:-}" ]; then
        rm -f "$out/SHA256SUMS.sig"
        ssh-keygen -Y sign -f "$PR00FVIEW_SIGNING_KEY" -n pr00fview-release "$out/SHA256SUMS"
    else
        echo 'appimage: PR00FVIEW_SIGNING_KEY is not set, SHA256SUMS is not signed' >&2
    fi
    exit
fi

# Container side: everything lives under /work (target/appimage on the host).
trap 'chown -R "$OWNER" /work' EXIT
apt-get update -qq
DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends \
    pkg-config build-essential file \
    libfreetype-dev libfontconfig-dev libxkbcommon-dev libxkbcommon-x11-dev \
    libwayland-dev libx11-dev libx11-xcb-dev libxcb1-dev >/dev/null

tool=/work/linuxdeploy-$linuxdeploy_tag.AppImage
# Cached only once it matches, so an interrupted download is fetched again.
if ! echo "$linuxdeploy_sha256  $tool" | sha256sum -c - >/dev/null 2>&1; then
    curl -fsSL -o "$tool.part" \
        "https://github.com/linuxdeploy/linuxdeploy/releases/download/$linuxdeploy_tag/linuxdeploy-x86_64.AppImage"
    echo "$linuxdeploy_sha256  $tool.part" | sha256sum -c -
    mv "$tool.part" "$tool"
fi
chmod +x "$tool"

cd /work/src
CARGO_HOME=/work/cargo CARGO_TARGET_DIR=/work/target PATH=/usr/local/cargo/bin:$PATH \
    cargo build --locked --release -p pr00fview

cd /work
cat >pr00fview.desktop <<DESKTOP
[Desktop Entry]
Type=Application
Name=Pr00fview
Comment=Review code written by agents
Exec=pr00fview
Icon=pr00fview
Terminal=false
Categories=Development;
StartupWMClass=pr00fview
DESKTOP
# libxkbcommon stays on the host: an older copy cannot read newer Compose files (dead keys).
APPIMAGE_EXTRACT_AND_RUN=1 ARCH=x86_64 LINUXDEPLOY_OUTPUT_VERSION="$VERSION" "$tool" \
    --appdir AppDir --executable target/release/pr00fview --desktop-file pr00fview.desktop \
    --icon-file src/assets/pr00fview.svg --exclude-library 'libxkbcommon*' --output appimage
sha256sum "Pr00fview-$VERSION-x86_64.AppImage" >SHA256SUMS
