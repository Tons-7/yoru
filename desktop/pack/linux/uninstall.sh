#!/bin/sh
set -eu

id=app.yoru.Yoru
data="${XDG_DATA_HOME:-$HOME/.local/share}"
to="$data/yoru"
own="$(cd "$(dirname "$0")" && pwd -P)"
if [ ! -f "$to/yoru-desktop" ] && [ -f "$own/yoru-desktop" ] && [ -f "$own/yoru" ]; then
    to="$own"
fi

fail() {
    echo "Yoru: $1" >&2
    exit 1
}

[ "$(id -u)" != 0 ] || fail "run this as yourself, without sudo."
[ -f "$to/yoru-desktop" ] || fail "it is not installed in $to."
for link in /proc/[0-9]*/exe; do
    case "$(readlink "$link" 2>/dev/null || true)" in
    "$to/yoru" | "$to/yoru-desktop") fail "it is still running. Choose Exit Yoru, then run this again." ;;
    esac
done

rm -f "$data/applications/$id.desktop"
for size in 192 256 512; do
    rm -f "$data/icons/hicolor/${size}x$size/apps/$id.png"
done
if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$data/applications" >/dev/null 2>&1 || true
fi
rm -rf "${to:?}/lib" "${to:?}/licenses"
rm -f "$to/yoru" "$to/yoru-desktop" "$to/README.txt" "$to/uninstall.sh" "$to/install.sh" \
    "$to/icon-192.png" "$to/icon-512.png"
if [ -n "${XDG_CACHE_HOME:-${HOME:-}}" ]; then
    rm -rf "${XDG_CACHE_HOME:-$HOME/.cache}/yoru-desktop"
fi
signin="${XDG_CONFIG_HOME:-$HOME/.config}/autostart/yoru.desktop"
if [ -f "$signin" ] && grep -qF "Exec=\"$to/yoru\"" "$signin"; then
    rm -f "$signin"
fi

if rmdir "$to" 2>/dev/null; then
    echo "Yoru is removed from $to."
else
    echo "Yoru is removed from $to. Your episodes and settings are still in $to."
fi
own="${XDG_CONFIG_HOME:-$HOME/.config}/yoru-desktop"
[ ! -d "$data/yoru-desktop" ] || echo "Your tabs are still in $data/yoru-desktop."
[ ! -d "$own" ] || echo "This computer's settings are still in $own."
[ ! -d "$HOME/.yoru" ] || echo "Your watch history is still in $HOME/.yoru."
echo "Delete them yourself if you don't want them any more."
