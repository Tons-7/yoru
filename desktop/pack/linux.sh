#!/usr/bin/env bash
set -euo pipefail

version="${1:-}"
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
root="$(cd "$here/../.." && pwd)"
out="${2:-$root/dist}"
parts=(avutil swresample swscale avcodec avformat)

fail() {
    echo "$1" >&2
    exit 1
}

[ "$(uname -s)" = Linux ] || fail "This package is made on Linux."
[ "$(uname -m)" = x86_64 ] || fail "This package is for x86_64, this is $(uname -m)."
[[ "$version" =~ ^[0-9]{4}\.[0-9]{2}\.[0-9]{2}(\.[0-9]+)?$ ]] || fail "Usage: linux.sh <yyyy.MM.dd version> [where to put it]"
[ -n "${YORU_FFMPEG:-}" ] || fail "Set YORU_FFMPEG to the folder pack/ffmpeg.sh made."
[ -d "$YORU_FFMPEG/licenses" ] || fail "This FFmpeg is not from pack/ffmpeg.sh: $YORU_FFMPEG"
[ -z "${YORU_CHECK_ONLY:-}" ] || fail "Unset YORU_CHECK_ONLY first."
command -v readelf >/dev/null || fail "readelf is missing. Get it with: sudo apt install binutils"
target="${CARGO_TARGET_DIR:-$root/desktop/target}"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

echo "==> the app"
(cd "$root/desktop" && CARGO_TARGET_DIR="$target" YORU_APP_VERSION="$version" cargo build --release --locked)
built="$target/release/yoru-desktop"

echo "==> the server"
server="${SERVER:-}"
if [ -z "$server" ]; then
    server="$work/server"
    OUT="$server" VERSION="$version" GOOS=linux GOARCH=amd64 bash "$root/scripts/build.sh"
fi
readelf -h "$server" | grep -q X86-64 || fail "The server is not for x86_64 Linux: $server"

echo "==> the folder"
pack="$work/yoru"
mkdir -p "$pack/lib" "$pack/licenses"
cp "$built" "$pack/yoru-desktop"
cp "$server" "$pack/yoru"
for part in "${parts[@]}"; do
    name="$(readelf -d "$YORU_FFMPEG/lib/lib$part.so" | sed -n 's/.*SONAME.*\[\(.*\)\].*/\1/p')"
    cp -L "$YORU_FFMPEG/lib/lib$part.so" "$pack/lib/$name"
done
cp "$root/web/public/icon-192.png" "$root/web/public/icon-512.png" "$pack/"

plain() {
    tr -d '\r' <"$1"
}
plain "$here/linux/install.sh" >"$pack/install.sh"
plain "$here/linux/uninstall.sh" >"$pack/uninstall.sh"
plain "$root/LICENSE.md" >"$pack/licenses/LICENSE.md"
cp "$YORU_FFMPEG/licenses/"* "$pack/licenses/"
if [ -n "${SERVER_LICENSES:-}" ]; then
    plain "$SERVER_LICENSES" >"$pack/licenses/THIRD-PARTY.txt"
else
    plain "$root/scripts/THIRD-PARTY.txt" >"$pack/licenses/THIRD-PARTY.txt"
    plain "$root/internal/bt/LICENSE" >>"$pack/licenses/THIRD-PARTY.txt"
    echo "SERVER_LICENSES is not set: this copy lacks the licenses of the server's parts, so it is for testing only." >&2
fi
if [ -n "${APP_LICENSES:-}" ]; then
    plain "$APP_LICENSES" >"$pack/licenses/THIRD-PARTY-APP.txt"
else
    echo "APP_LICENSES is not set: this copy lacks the licenses of the app's parts, so it is for testing only." >&2
fi
find "$pack" -type d -exec chmod 755 {} +
find "$pack" -type f -exec chmod 644 {} +
chmod 755 "$pack/yoru" "$pack/yoru-desktop" "$pack/install.sh" "$pack/uninstall.sh"

echo "==> checks"
programs=("$pack/yoru-desktop" "$pack/lib/"*)
needed="$(readelf -d "${programs[@]}" | sed -n 's/.*NEEDED.*\[\(.*\)\].*/\1/p' | sort -u)"
outside=""
for name in $needed; do
    [ -f "$pack/lib/$name" ] || outside="$outside $name"
done
for name in $outside; do
    case "$name" in
    libav* | libsw* | libdav1d* | libva*) fail "$name is not in the package." ;;
    esac
done
glibc="$(readelf -V "${programs[@]}" "$pack/yoru" | grep -o 'GLIBC_[0-9.]*' | sed 's/GLIBC_//' | sort -Vu | tail -1)"
[ -n "$glibc" ] || fail "The oldest fitting glibc could not be found."
readelf -d "$pack/yoru-desktop" | grep -E 'R(UN)?PATH' | grep -F "[\$ORIGIN/lib]" >/dev/null ||
    fail "The app looks for libraries outside its own folder."
found="$(env -u LD_LIBRARY_PATH ldd "$pack/yoru-desktop")"
grep -F "libavcodec.so" <<<"$found" >/dev/null || fail "The player is not in the app."
for part in "${parts[@]}"; do
    elsewhere="$(grep -F "lib$part.so" <<<"$found" | grep -vF "=> $pack/lib/" || true)"
    [ -z "$elsewhere" ] || fail "Not taken from the package: $elsewhere"
done
[ "$(env -u LD_LIBRARY_PATH "$pack/yoru-desktop" --version)" = "$version" ] || fail "The app does not start or has the wrong version."

cat >"$pack/README.txt" <<TEXT
Yoru $version for Linux, 64-bit Intel and AMD

Run it from this folder:
    ./yoru-desktop

Or put it in your apps, with yoru: links, for your user only:
    ./install.sh

To keep the settings and downloads of an older Yoru in another folder:
    ./install.sh /folder/of/the/older/yoru

To remove it: ~/.local/share/yoru/uninstall.sh

It needs glibc $glibc or newer and these libraries, which most desktops have:
   $outside

It draws with Vulkan (libvulkan.so.1 and your graphics driver) or OpenGL
(libEGL.so.1), in a Wayland or X11 session. Decoding on the graphics card needs
libva.so.2, libva-drm.so.2 and your card's VAAPI driver; for NVIDIA cards that is
nvidia-vaapi-driver. Without them the processor decodes.

On a system that is too old for the app, ./yoru still works in your browser.

On Debian and Ubuntu:
    sudo apt install libfontconfig1 libasound2 libxkbcommon0 libxkbcommon-x11-0 \\
        libxcb1 libwayland-client0 libvulkan1 mesa-vulkan-drivers libva-drm2
On newer Ubuntu and Debian libasound2 is called libasound2t64.

Choosing a folder or file needs a desktop portal with a file picker, such as
xdg-desktop-portal-gtk. Japanese titles and subtitles need a Japanese font, such
as Noto Sans CJK:
    sudo apt install xdg-desktop-portal-gtk fonts-noto-cjk

The licenses are in the folder licenses. FFmpeg's files in lib are LGPL, and you
may replace them with your own build of the same version.
TEXT

mkdir -p "$out"
file="$(cd "$out" && pwd)/yoru-native-linux-x86_64.tar.gz"
tar --owner=0 --group=0 --numeric-owner -C "$work" -czf "$file" yoru
mkdir "$work/again"
tar -xzf "$file" -C "$work/again"
[ "$(env -u LD_LIBRARY_PATH "$work/again/yoru/yoru-desktop" --version)" = "$version" ] || fail "The packed app does not start."

echo "made $file ($(du -h "$file" | awk '{ print $1 }')), for glibc $glibc and newer"
echo "from the system:$outside"
