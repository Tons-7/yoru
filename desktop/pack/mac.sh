#!/usr/bin/env bash
set -euo pipefail

version="${1:-}"
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
root="$(cd "$here/../.." && pwd)"
out="${2:-$root/dist}"
id=app.yoru.Yoru
oldest=13.0
parts=(avutil swresample swscale avcodec avformat)

fail() {
    echo "$1" >&2
    exit 1
}

[ "$(uname -s)" = Darwin ] || fail "Yoru.app is made on a Mac."
[[ "$version" =~ ^[0-9]{4}\.[0-9]{2}\.[0-9]{2}(\.[0-9]+)?$ ]] || fail "Usage: mac.sh <yyyy.MM.dd version> [where to put it]"
[ -n "${YORU_FFMPEG:-}" ] || fail "Set YORU_FFMPEG to the folder pack/ffmpeg.sh made."
[ -d "$YORU_FFMPEG/licenses" ] || fail "This FFmpeg is not from pack/ffmpeg.sh: $YORU_FFMPEG"
[ -z "${YORU_CHECK_ONLY:-}" ] || fail "Unset YORU_CHECK_ONLY first."
machine="$(uname -m)"
case "$machine" in
arm64)
    arch=arm64
    chip="an Apple chip"
    ;;
x86_64)
    arch=amd64
    chip="an Intel chip"
    ;;
*) fail "There is no build for this Mac: $machine" ;;
esac
export MACOSX_DEPLOYMENT_TARGET="$oldest"
target="${CARGO_TARGET_DIR:-$root/desktop/target}"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

echo "==> the app"
(cd "$root/desktop" && CARGO_TARGET_DIR="$target" YORU_APP_VERSION="$version" cargo build --release --locked)
built="$target/release/yoru-desktop"

echo "==> the server"
server="${SERVER:-}"
if [ -z "$server" ]; then
    server="$work/yoru"
    OUT="$server" VERSION="$version" GOOS=darwin GOARCH="$arch" bash "$root/scripts/build.sh"
fi
[ "$(lipo -archs "$server")" = "$machine" ] || fail "The server is not for $machine: $server"

echo "==> Yoru.app"
app="$work/pack/Yoru.app"
inside="$app/Contents"
mkdir -p "$inside/MacOS" "$inside/Frameworks" "$inside/Resources/licenses"
cp "$built" "$inside/MacOS/yoru-desktop"
cp "$server" "$inside/MacOS/yoru"
chmod 755 "$inside/MacOS/yoru-desktop" "$inside/MacOS/yoru"
for part in "${parts[@]}"; do
    name="$(basename "$(otool -D "$YORU_FFMPEG/lib/lib$part.dylib" | tail -1)")"
    cp -L "$YORU_FFMPEG/lib/lib$part.dylib" "$inside/Frameworks/$name"
    chmod 644 "$inside/Frameworks/$name"
done

icons="$work/yoru.iconset"
drawing="$root/web/public/icon-512.png"
mkdir -p "$icons"
for size in 16 32 128 256; do
    double=$((size * 2))
    sips -z "$size" "$size" "$drawing" --out "$icons/icon_${size}x$size.png" >/dev/null
    sips -z "$double" "$double" "$drawing" --out "$icons/icon_${size}x$size@2x.png" >/dev/null
done
cp "$drawing" "$icons/icon_512x512.png"
iconutil -c icns -o "$inside/Resources/yoru.icns" "$icons"

cat >"$inside/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleName</key><string>Yoru</string>
	<key>CFBundleDisplayName</key><string>Yoru</string>
	<key>CFBundleIdentifier</key><string>$id</string>
	<key>CFBundleExecutable</key><string>yoru-desktop</string>
	<key>CFBundleIconFile</key><string>yoru</string>
	<key>CFBundlePackageType</key><string>APPL</string>
	<key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
	<key>CFBundleDevelopmentRegion</key><string>en</string>
	<key>CFBundleShortVersionString</key><string>$version</string>
	<key>CFBundleVersion</key><string>$version</string>
	<key>CFBundleURLTypes</key>
	<array>
		<dict>
			<key>CFBundleURLName</key><string>$id</string>
			<key>CFBundleTypeRole</key><string>Viewer</string>
			<key>CFBundleURLSchemes</key>
			<array><string>yoru</string></array>
		</dict>
	</array>
	<key>LSMinimumSystemVersion</key><string>$oldest</string>
	<key>LSApplicationCategoryType</key><string>public.app-category.entertainment</string>
	<key>NSHighResolutionCapable</key><true/>
	<key>NSSupportsAutomaticGraphicsSwitching</key><true/>
	<key>NSAppTransportSecurity</key>
	<dict>
		<key>NSAllowsLocalNetworking</key><true/>
	</dict>
	<key>NSLocalNetworkUsageDescription</key><string>Yoru finds your TV to play on it, and asks your router to open its download port.</string>
	<key>NSBonjourServices</key>
	<array><string>_googlecast._tcp</string></array>
</dict>
</plist>
PLIST
plutil -lint "$inside/Info.plist" >/dev/null

plain() {
    tr -d '\r' <"$1"
}
plain "$root/LICENSE.md" >"$inside/Resources/LICENSE.md"
cp "$YORU_FFMPEG/licenses/"* "$inside/Resources/licenses/"
if [ -n "${SERVER_LICENSES:-}" ]; then
    plain "$SERVER_LICENSES" >"$inside/Resources/THIRD-PARTY.txt"
else
    plain "$root/scripts/THIRD-PARTY.txt" >"$inside/Resources/THIRD-PARTY.txt"
    plain "$root/internal/bt/LICENSE" >>"$inside/Resources/THIRD-PARTY.txt"
    echo "SERVER_LICENSES is not set: this copy lacks the licenses of the server's parts, so it is for testing only." >&2
fi
if [ -n "${APP_LICENSES:-}" ]; then
    plain "$APP_LICENSES" >"$inside/Resources/THIRD-PARTY-APP.txt"
else
    echo "APP_LICENSES is not set: this copy lacks the licenses of the app's parts, so it is for testing only." >&2
fi

echo "==> checks"
otool -l "$inside/MacOS/yoru-desktop" | grep "path @executable_path/../Frameworks " >/dev/null ||
    fail "The app does not look in Frameworks."
for file in "$inside/MacOS/yoru-desktop" "$inside/MacOS/yoru" "$inside/Frameworks/"*.dylib; do
    [ "$(lipo -archs "$file")" = "$machine" ] || fail "$(basename "$file") is not for $machine."
    first=2
    case "$file" in *.dylib) first=3 ;; esac
    for needed in $(otool -L "$file" | tail -n "+$first" | awk '{ print $1 }'); do
        case "$needed" in
        /usr/lib/* | /System/Library/*) ;;
        @rpath/*) [ -f "$inside/Frameworks/${needed#@rpath/}" ] || fail "$needed is not in Yoru.app." ;;
        *) fail "$(basename "$file") needs $needed, which other Macs don't have." ;;
        esac
    done
    needs="$(vtool -show-build "$file" | awk '$1 == "minos" || $1 == "version" { if (!got) print $2; got = 1 }')"
    [ "$(printf '%s\n%s\n' "$needs" "$oldest" | sort -t. -k1,1n -k2,2n | tail -1)" = "$oldest" ] ||
        fail "$(basename "$file") needs macOS $needs, not $oldest."
done

for file in "$inside/Frameworks/"*.dylib "$inside/MacOS/yoru"; do
    codesign --force --sign - --timestamp=none "$file"
done
codesign --force --sign - --timestamp=none --identifier "$id" "$app"
codesign --verify --deep --strict "$app"
[ "$("$inside/MacOS/yoru-desktop" --version)" = "$version" ] || fail "Yoru.app does not start or has the wrong version."

cat >"$work/pack/Read me first.txt" <<TEXT
Yoru $version for Mac

For macOS ${oldest%%.*} or later, on a Mac with $chip.

INSTALL
1. Have an older Yoru? Quit it first (Command Q).
2. Drag Yoru.app into Applications. If it asks, choose Replace.
3. Open Terminal, paste this line and press Return:

pkill -INT -x yoru; sleep 3; xattr -dr com.apple.quarantine /Applications/Yoru.app && open /Applications/Yoru.app

Yoru opens. From now on, open it like any other app.

WHY THE LINE
Yoru is not signed with a paid Apple account, so macOS blocks it once per
download. The line closes what is left of an older Yoru, allows this one and
opens it.

WITHOUT TERMINAL
Open Yoru, choose Done, then go to System Settings > Privacy & Security, scroll
down and choose Open Anyway.

YOUR OLDER YORU
Your list, settings and downloads stay and show up in the new one. To go back,
install the older Yoru again the way you did before.
TEXT

mkdir -p "$out"
zip="$(cd "$out" && pwd)/Yoru-native-mac-$arch.zip"
rm -f "$zip"
ditto -c -k --norsrc --noextattr "$work/pack" "$zip"
mkdir "$work/again"
ditto -x -k "$zip" "$work/again"
codesign --verify --deep --strict "$work/again/Yoru.app"
[ "$("$work/again/Yoru.app/Contents/MacOS/yoru-desktop" --version)" = "$version" ] || fail "The zipped app does not start."

echo "made $zip ($(du -h "$zip" | awk '{ print $1 }'))"
