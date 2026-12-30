#!/bin/sh
set -eu

id=app.yoru.Yoru
from="$(cd "$(dirname "$0")" && pwd -P)"

say() {
    echo "Yoru: $1" >&2
}

fail() {
    say "$1"
    exit 1
}

[ "$(id -u)" != 0 ] || fail "run this as yourself, without sudo. It only changes your own home folder."
[ -n "${HOME:-}" ] || fail "your home folder is not known."
data="${XDG_DATA_HOME:-$HOME/.local/share}"
to="$data/yoru"
case "$to" in
/*) ;;
*) fail "XDG_DATA_HOME has to be a whole path." ;;
esac
case "$to" in
*[\"\\\`\$%]*) fail "Yoru can't be put in this folder: $to" ;;
esac
[ "$from" != "$to" ] || fail "it is installed already. Run install.sh from the folder you unpacked."
[ -x "$from/yoru-desktop" ] && [ -x "$from/yoru" ] && [ -d "$from/lib" ] || fail "some files are missing. Unpack Yoru again."
[ "$(uname -m)" = x86_64 ] || fail "this copy is for 64-bit Intel and AMD PCs, not $(uname -m)."

told="$(ldd "$from/yoru-desktop" "$from"/lib/*.so.* 2>&1 || true)"
missing="$(printf '%s\n' "$told" | awk '/=> not found/ { print $1 }' | sort -u | tr '\n' ' ')"
if [ -n "$missing" ]; then
    say "these libraries are missing: $missing"
    fail "install them with your system's package manager, then run this again. README.txt has their names."
fi
if printf '%s\n' "$told" | grep -q "GLIBC_.*not found"; then
    fail "this system is too old for this copy. README.txt says what it needs."
fi

running=""
for link in /proc/[0-9]*/exe; do
    case "$(readlink "$link" 2>/dev/null || true)" in
    "$to/yoru" | "$to/yoru-desktop") running=yes ;;
    esac
done
[ -z "$running" ] || fail "it is still running. Choose Exit Yoru, then run this again."

mkdir -p "$to"
rm -rf "$to/lib.new"
cp -R "$from/lib" "$to/lib.new"
for file in yoru yoru-desktop uninstall.sh README.txt; do
    cp "$from/$file" "$to/$file.new"
done
rm -rf "${to:?}/lib" "${to:?}/licenses"
mv "$to/lib.new" "$to/lib"
cp -R "$from/licenses" "$to/licenses"
for file in yoru yoru-desktop uninstall.sh README.txt; do
    mv -f "$to/$file.new" "$to/$file"
done

for size in 192 512; do
    icons="$data/icons/hicolor/${size}x$size/apps"
    mkdir -p "$icons"
    cp "$from/icon-$size.png" "$icons/$id.png"
done
program="$to/yoru-desktop"
case "$program" in
*[!A-Za-z0-9/._+-]*) program="\"$program\"" ;;
esac
mkdir -p "$data/applications"
cat>"$data/applications/$id.desktop" <<ENTRY
[Desktop Entry]
Type=Application
Name=Yoru
Comment=Watch and download anime
Exec=$program %u
Icon=$id
Terminal=false
Categories=AudioVideo;Video;Player;
MimeType=x-scheme-handler/yoru;
StartupWMClass=$id
StartupNotify=true
ENTRY

if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$data/applications" >/dev/null 2>&1 || true
fi
if command -v xdg-mime >/dev/null 2>&1; then
    xdg-mime default "$id.desktop" x-scheme-handler/yoru >/dev/null 2>&1 || true
fi

if ! ldconfig -p 2>/dev/null | grep -q -e 'libvulkan\.so\.1' -e 'libEGL\.so\.1' &&
    ! /sbin/ldconfig -p 2>/dev/null | grep -q -e 'libvulkan\.so\.1' -e 'libEGL\.so\.1'; then
    say "no graphics library found. If Yoru doesn't open, install your graphics driver and the Vulkan loader."
fi

echo "Installed Yoru in $to. You find it in your apps as Yoru."
echo "To remove it: sh \"$to/uninstall.sh\""
