#!/bin/sh
set -eu

version="__VERSION__"
base="https://github.com/Tons-7/yoru/releases/download/v$version"
macos="$(sw_vers -productVersion)"
if [ "${macos%%.*}" -lt 13 ]; then
  echo "Yoru: it needs macOS 13 or later, and this Mac has $macos; nothing was installed." >&2
  exit 1
fi
machine="$(uname -m)"
if [ "$(sysctl -n hw.optional.arm64 2>/dev/null || true)" = 1 ]; then
  machine=arm64
fi
case "$machine" in
  arm64) arch=arm64 ;;
  x86_64) arch=amd64 ;;
  *) echo "Yoru: there is no build for this Mac ($machine)." >&2; exit 1 ;;
esac
zip="Yoru-native-mac-$arch.zip"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

echo "Downloading Yoru $version for $arch..."
curl -fsSL -o "$tmp/$zip" "$base/$zip"
curl -fsSL -o "$tmp/SHA256SUMS.txt" "$base/SHA256SUMS.txt"
want="$(awk -v f="$zip" '$2 == f { print $1 }' "$tmp/SHA256SUMS.txt")"
got="$(shasum -a 256 "$tmp/$zip" | awk '{ print $1 }')"
if [ -z "$want" ] || [ "$want" != "$got" ]; then
  echo "Yoru: the download does not match the release's checksum; nothing was installed." >&2
  exit 1
fi
ditto -x -k "$tmp/$zip" "$tmp/app"

apps=/Applications
if [ ! -w "$apps" ]; then
  apps="$HOME/Applications"
  mkdir -p "$apps"
fi
settings="$HOME/Library/Application Support/Yoru"

plain_copy() {
  for pid in $(pgrep -x yoru 2>/dev/null); do
    program="$(lsof -a -p "$pid" -d txt -Fn 2>/dev/null | sed -n 's/^n//p' | head -n 1)"
    case "$program" in
      *.app/Contents/MacOS/*) ;;
      */yoru)
        if [ -f "${program%/*}/config.toml" ]; then
          printf '%s\n' "${program%/*}"
          return
        fi
        ;;
    esac
  done
}

older=""
if [ ! -f "$settings/config.toml" ]; then
  older="$(plain_copy || true)"
fi

runs() {
  pgrep -x yoru-desktop >/dev/null 2>&1 || pgrep -x yoru >/dev/null 2>&1
}

if runs; then
  echo "Stopping the running Yoru..."
  if pgrep -x yoru-desktop >/dev/null 2>&1; then
    osascript -e 'tell application id "app.yoru.Yoru" to quit' >/dev/null 2>&1 || pkill -TERM -x yoru-desktop || true
  fi
  pkill -INT -x yoru || true
  for _ in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15; do
    runs || break
    sleep 1
  done
  if runs; then
    echo "Yoru: it is still closing. Quit it, then run this again; nothing was changed." >&2
    exit 1
  fi
fi

rm -rf "$apps/.Yoru.new" "$apps/.Yoru.old"
mv "$tmp/app/Yoru.app" "$apps/.Yoru.new"
if [ -e "$apps/Yoru.app" ]; then
  mv "$apps/Yoru.app" "$apps/.Yoru.old"
fi
if ! mv "$apps/.Yoru.new" "$apps/Yoru.app"; then
  [ ! -e "$apps/.Yoru.old" ] || mv "$apps/.Yoru.old" "$apps/Yoru.app"
  echo "Yoru: it could not be put in $apps; nothing was changed." >&2
  exit 1
fi
rm -rf "$apps/.Yoru.old"
echo "Installed $apps/Yoru.app. Its files go in ~/Library/Application Support/Yoru."
if [ -n "$older" ]; then
  if "$apps/Yoru.app/Contents/MacOS/yoru" --carry "$older" "$settings"; then
    echo "Your settings came along. Downloaded episodes stay in $older, so keep that folder."
  else
    echo "Yoru: the settings in $older/config.toml couldn't be read, so Yoru starts with its usual ones." >&2
  fi
fi
if [ "$apps" != /Applications ] && [ -e /Applications/Yoru.app ]; then
  echo "An older Yoru is still in /Applications. Ask an administrator to delete it, or your Dock keeps opening it." >&2
  entry="$HOME/Library/LaunchAgents/app.yoru.plist"
  if [ -f "$entry" ] && grep -qF '>/Applications/Yoru.app/' "$entry"; then
    sed -i '' "s|>/Applications/Yoru.app/|>$apps/Yoru.app/|" "$entry"
  fi
fi
open "$apps/Yoru.app"
