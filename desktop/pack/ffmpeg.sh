#!/usr/bin/env bash
set -euo pipefail

source="${1:-}"
dav1d="${2:-}"
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
target="${3:-$here/../target/ffmpeg}"
system="$(uname -s)"
machine="$(uname -m)"

fail() {
    echo "$1" >&2
    exit 1
}

need() {
    command -v "$1" >/dev/null || fail "$1 is missing. $2"
}

[ -n "$source" ] && [ -n "$dav1d" ] ||
    fail "Usage: ffmpeg.sh <unpacked FFmpeg 9.1 source> <unpacked dav1d source> [where to put it]"
[ -f "$source/configure" ] || fail "This is not the FFmpeg source: $source"
[ -f "$dav1d/meson.build" ] || fail "This is not the dav1d source: $dav1d"
version="$(tr -d '\r\n' <"$source/RELEASE" 2>/dev/null || true)"
case "$version" in
9.1 | 9.1.*) ;;
*) fail "Yoru needs FFmpeg 9.1, this source is '$version'." ;;
esac

case "$system" in
Darwin)
    jobs="${JOBS:-$(sysctl -n hw.ncpu)}"
    export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-13.0}"
    how="Get it with: brew install meson ninja nasm pkgconf"
    ;;
Linux)
    jobs="${JOBS:-$(nproc)}"
    how="Get it with: sudo apt install meson ninja-build nasm pkg-config zlib1g-dev libva-dev"
    ;;
*) fail "This is for Mac and Linux. This system is $system." ;;
esac
need make "$how"
need cc "$how"
need pkg-config "$how"
need meson "$how"
need ninja "$how"
[ "$machine" != x86_64 ] || need nasm "$how"

mkdir -p "$target"
source="$(cd "$source" && pwd -P)"
dav1d="$(cd "$dav1d" && pwd -P)"
target="$(cd "$target" && pwd -P)"
case "$source$dav1d$target" in *[[:space:]]*) fail "Use folders without spaces." ;; esac
[ -z "$(ls -A "$target")" ] || fail "This folder is not empty: $target"

own="$source/yoru-dav1d"
rm -rf "$own"
meson setup "$own/build" "$dav1d" \
    --prefix="$own" \
    --libdir=lib \
    --buildtype=release \
    --default-library=static \
    -Db_staticpic=true \
    -Denable_tools=false \
    -Denable_tests=false
ninja -C "$own/build" -j "$jobs" install
[ -f "$own/lib/libdav1d.a" ] || fail "dav1d was not made."

options=(
    --enable-shared
    --disable-static
    --enable-pic
    --disable-programs
    --disable-doc
    --disable-debug
    --disable-autodetect
    --enable-zlib
    --enable-libdav1d
    --disable-everything
    --disable-avdevice
    --disable-avfilter
    --enable-network
    --enable-protocol=file,http,tcp,crypto,data
    --enable-demuxer=matroska,mov,mpegts,mpegps,avi,ogg,asf,flv,hls
    --enable-parser=h264,hevc,av1,vp8,vp9,mpegvideo,mpeg4video,h263,vc1,mjpeg
    --enable-parser=aac,aac_latm,opus,flac,ac3,vorbis,mpegaudio,dca,mlp,dvbsub,dvdsub
    --enable-bsf=null,h264_mp4toannexb,hevc_mp4toannexb,extract_extradata,vp9_superframe_split,av1_frame_split
    --enable-decoder=h264,hevc,libdav1d,av1,vp8,vp9,mpeg1video,mpeg2video,mpeg4,h263,flv,theora,mjpeg,png
    --enable-decoder=msmpeg4v1,msmpeg4v2,msmpeg4v3,wmv1,wmv2,wmv3,vc1
    --enable-decoder=aac,aac_latm,opus,flac,ac3,eac3,vorbis,mp1,mp2,mp3,dca,truehd,mlp,alac,tta,wavpack
    --enable-decoder=wmav1,wmav2,wmapro,wmalossless,adpcm_ms,adpcm_ima_wav
    --enable-decoder=pcm_u8,pcm_s16le,pcm_s16be,pcm_s24le,pcm_s24be,pcm_s32le,pcm_f32le,pcm_f64le
    --enable-decoder=pcm_alaw,pcm_mulaw,pcm_bluray,pcm_dvd
    --enable-decoder=ass,ssa,subrip,srt,webvtt,movtext,text,pgssub,dvdsub,dvbsub,xsub
)
hardware=""
if [ "$system" = Darwin ]; then
    hardware="VideoToolbox"
    options+=(
        --install-name-dir=@rpath
        --enable-videotoolbox
        --enable-audiotoolbox
        --enable-securetransport
        --enable-protocol=https,tls
        --enable-hwaccel=h264_videotoolbox,hevc_videotoolbox,vp9_videotoolbox,av1_videotoolbox,mpeg2_videotoolbox
    )
elif pkg-config --exists libva libva-drm; then
    hardware="VAAPI"
    read -r -a va_flags <<<"$(pkg-config --cflags libva libva-drm)"
    cc -O2 -fPIC -Wall -Werror ${va_flags[@]+"${va_flags[@]}"} -c "$here/va.c" -o "$own/va.o"
    ar rcs "$own/lib/libyoru_va.a" "$own/va.o"
    for name in libva libva-drm; do
        printf 'Name: %s\nDescription: opened when needed\nVersion: %s\nCflags: %s\nLibs: -L%s -lyoru_va -ldl -lpthread\n' \
            "$name" "$(pkg-config --modversion "$name")" "${va_flags[*]:-}" "$own/lib" >"$own/lib/pkgconfig/$name.pc"
    done
    options+=(
        --enable-vaapi
        --enable-hwaccel=h264_vaapi,hevc_vaapi,vp9_vaapi,av1_vaapi,mpeg2_vaapi,vc1_vaapi
    )
fi
if [ "$system" = Linux ]; then
    options+=("--extra-ldsoflags=-Wl,-rpath,'\\\$\\\$\\\$\\\$ORIGIN'")
    [ "${HTTPS:-0}" != 1 ] || options+=(--enable-gnutls --enable-protocol=https,tls)
fi

cd "$source"
[ ! -f ffbuild/config.mak ] || make distclean >/dev/null
PKG_CONFIG_PATH="$own/lib/pkgconfig${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}" \
    ./configure --prefix="$target" --pkg-config-flags=--static "${options[@]}"

setting() {
    grep -q "^#define $1$" config.h config_components.h
}

setting "CONFIG_GPL 0" || fail "This would not be an LGPL build."
setting "CONFIG_VERSION3 0" || fail "This would not be LGPL 2.1."
setting "CONFIG_NONFREE 0" || fail "This would not be free to share."
setting "HAVE_THREADS 1" || fail "This would use one core only."
setting "CONFIG_LIBDAV1D_DECODER 1" || fail "This would not play AV1."
case "$hardware" in
VideoToolbox)
    setting "CONFIG_HEVC_VIDEOTOOLBOX_HWACCEL 1" || fail "VideoToolbox was left out."
    setting "CONFIG_HTTPS_PROTOCOL 1" || fail "HTTPS was left out."
    ;;
VAAPI) setting "CONFIG_HEVC_VAAPI_HWACCEL 1" || fail "VAAPI was left out." ;;
esac

make -j "$jobs"
make install

for name in avutil swresample swscale avcodec avformat; do
    if [ "$system" = Darwin ]; then
        file="$target/lib/lib$name.dylib"
        [ -f "$file" ] || fail "$name was not made."
        otool -D "$file" | tail -1 | grep -q "^@rpath/lib$name\.[0-9]*\.dylib$" || fail "$name has the wrong name inside."
        otool -L "$file" | tail -n +2 | awk '{ print $1 }' |
            grep -v -e '^@rpath/' -e '^/usr/lib/' -e '^/System/Library/' && fail "$name needs a library of this Mac only."
        [ "$(lipo -archs "$file")" = "$machine" ] || fail "$name is not for $machine."
    else
        file="$target/lib/lib$name.so"
        [ -f "$file" ] || fail "$name was not made."
        readelf -d "$file" | grep -q "SONAME.*\[lib$name\.so\.[0-9]*\]" || fail "$name has the wrong name inside."
        readelf -d "$file" | grep -qF "[\$ORIGIN]" || fail "$name does not look for the others beside itself."
        readelf -d "$file" | grep NEEDED | grep -q -e dav1d -e libva && fail "$name needs a library not every PC has."
    fi
done

mkdir -p "$target/licenses"
cp COPYING.LGPLv2.1 "$target/licenses/FFmpeg.txt"
cp "$dav1d/COPYING" "$target/licenses/dav1d.txt"
{
    echo "FFmpeg $version, unchanged, from https://ffmpeg.org/releases/ffmpeg-$version.tar.xz"
    echo "dav1d, unchanged, from https://downloads.videolan.org/pub/videolan/dav1d/"
    echo "Yoru uses them as separate files. To use your own build, make it like this and replace them:"
    echo
    printf './configure --pkg-config-flags=--static'
    printf ' %q' "${options[@]}"
    echo
} >"$target/licenses/FFmpeg source.txt"

echo "FFmpeg $version is in $target${hardware:+, with $hardware}"
echo "Next: export YORU_FFMPEG=$target"
