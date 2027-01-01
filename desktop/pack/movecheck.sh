#!/usr/bin/env bash
set -euo pipefail

version="${1:?Usage: movecheck.sh <version> <folder with the package>}"
out="$(cd "${2:?Usage: movecheck.sh <version> <folder with the package>}" && pwd)"
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
older=v2027.01.01
before=2026.01.01
goos="$(go env GOOS)"
goarch="$(go env GOARCH)"
work="$(mktemp -d)"
apps=/Applications/Yoru.app

case "$goos" in
darwin) package="Yoru-native-mac-$goarch.zip" ;;
linux) package=yoru-native-linux-x86_64.tar.gz ;;
*) echo "This check is for Mac and Linux." >&2; exit 1 ;;
esac
if [ "$goos" = darwin ] && [ -e "$apps" ]; then
    echo "$apps is there already; this check would replace it." >&2
    exit 1
fi

tidy() {
    git -C "$root" worktree remove --force "$work/older" 2>/dev/null || true
    rm -rf "$work"
}
trap tidy EXIT

echo "==> the older Yoru"
git -C "$root" fetch --quiet --depth 1 origin "refs/tags/$older"
git -C "$root" worktree add --quiet --detach "$work/older" FETCH_HEAD
mkdir -p "$work/older/web/dist"
cp -R "$root/web/dist/." "$work/older/web/dist/"
go -C "$root" build -o "$work/movecheck" ./scripts/movecheck
go -C "$root" build -o "$work/mover" ./scripts/mover
seed="$(openssl rand -hex 32)"
key="$("$work/movecheck" -seed "$seed")"
CGO_ENABLED=0 go -C "$work/older" build -trimpath \
    -ldflags "-s -w -X yoru/internal/update.signingKeyHex=$key -X yoru/internal/update.Version=$before" -o "$work/old" ./cmd/yoru

echo "==> a broken new one"
mkdir -p "$work/stub" "$work/broken" "$work/files" "$work/files-broken"
cat >"$work/stub/main.go" <<GO
package main

import "os"

func main() {
	os.Stderr.WriteString("$version is broken on purpose\n")
	os.Exit(3)
}
GO
go build -o "$work/stub/yoru" "$work/stub/main.go"
if [ "$goos" = darwin ]; then
    ditto -x -k "$out/$package" "$work/broken"
    cp "$work/stub/yoru" "$work/broken/Yoru.app/Contents/MacOS/yoru"
    ditto -c -k --norsrc --noextattr "$work/broken" "$work/files-broken/$package"
else
    tar -xzf "$out/$package" -C "$work/broken"
    cp "$work/stub/yoru" "$work/broken/yoru/yoru"
    tar -czf "$work/files-broken/$package" -C "$work/broken" yoru
fi
cp "$out/$package" "$work/files/"
for files in files files-broken; do
    "$work/mover" -root "$root" -package "$work/$files/$package" -version "$version" -target "$goos/$goarch" \
        -out "$work/$files/yoru-$version-$goos-$goarch.zip"
done

check() {
    name="$1"
    files="$2"
    shift 2
    echo "==> $name"
    mkdir -p "$work/$name"
    if ! "$work/movecheck" -seed "$seed" -old "$work/old" -files "$work/$files" -from "$before" -to "$version" -work "$work/$name" "$@"; then
        tail -n 60 "$work/$name/output.txt" >&2 || true
        find "$work/$name" -name update-problem.txt -exec cat {} + >&2
        exit 1
    fi
}

if [ "$goos" = darwin ]; then
    check app files -exe "$work/one/Yoru.app/Contents/MacOS/yoru"
    check app-broken files-broken -exe "$work/two/Yoru.app/Contents/MacOS/yoru" -back
    check plain files -exe "$work/three/yoru" -lands "$apps/Contents/MacOS/yoru"
    codesign --verify --deep --strict "$work/one/Yoru.app"
    codesign --verify --deep --strict "$apps"
    rm -rf "$apps"
else
    check folder files -exe "$work/one/yoru"
    check folder-broken files-broken -exe "$work/two/yoru" -back
fi
echo "every older Yoru moved"
