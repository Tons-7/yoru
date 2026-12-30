#!/bin/sh
set -eu

id=app.yoru.Yoru
data="${XDG_DATA_HOME:-$HOME/.local/share}"
to="$data/yoru"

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
rm -f "$to/yoru" "$to/yoru-desktop" "$to/README.txt" "$to/uninstall.sh"

if rmdir "$to" 2>/dev/null; then
    echo "Yoru is removed."
else
    echo "Yoru is removed. Your episodes and settings are still in $to."
fi
[ ! -d "$HOME/.yoru" ] || echo "Your watch history is still in $HOME/.yoru."
echo "Delete them yourself if you don't want them any more."
