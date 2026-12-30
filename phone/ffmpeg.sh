#!/usr/bin/env bash
set -euo pipefail

source="${1:-}"
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
target="${2:-$here/target/ffmpeg}"
ndk="${ANDROID_NDK_HOME:-D:/android-sdk/ndk/30.0.16248370}"
jobs="${JOBS:-6}"
level=31

fail() {
    echo "$1" >&2
    exit 1
}

whole() {
    cygpath -m "$1" 2>/dev/null || echo "$1"
}

[ -n "$source" ] || fail "Usage: ffmpeg.sh <unpacked FFmpeg 9.1 source> [where to put it]"
[ -f "$source/configure" ] || fail "This is not the FFmpeg source: $source"
version="$(tr -d '\r\n' <"$source/RELEASE" 2>/dev/null || true)"
case "$version" in
9.1 | 9.1.*) ;;
*) fail "Yoru needs FFmpeg 9.1, this source is '$version'." ;;
esac

source="$(whole "$source")"
target="$(whole "$target")"
ndk="$(whole "$ndk")"
case "$source$target$ndk" in *" "*) fail "Use folders without spaces." ;; esac

tools="$ndk/toolchains/llvm/prebuilt/windows-x86_64/bin"
make="$ndk/prebuilt/windows-x86_64/bin/make.exe"
[ -x "$make" ] || fail "make is missing: $make"
[ -x "$tools/clang.exe" ] || fail "clang is missing: $tools/clang.exe"
command -v gcc >/dev/null || PATH="$PATH:/c/ProgramData/mingw64/mingw64/bin"
command -v gcc >/dev/null || fail "gcc for this PC is missing. FFmpeg builds small helpers with it."

cd "$source"
export TMPDIR="$source/tmp"
export TMP="$TMPDIR" TEMP="$TMPDIR"
mkdir -p "$TMPDIR"

clang="$tools/clang.exe --target=aarch64-linux-android$level"

./configure \
    --prefix="$target" \
    --target-os=android \
    --arch=aarch64 \
    --cpu=armv8-a \
    --enable-cross-compile \
    --cc="$clang" \
    --cxx="$tools/clang++.exe --target=aarch64-linux-android$level" \
    --ld="$clang" \
    --as="$clang" \
    --host-cc=gcc \
    --ar="$tools/llvm-ar.exe" \
    --nm="$tools/llvm-nm.exe" \
    --ranlib="$tools/llvm-ranlib.exe" \
    --strip="$tools/llvm-strip.exe" \
    --enable-shared \
    --disable-static \
    --enable-pic \
    --disable-programs \
    --disable-doc \
    --disable-debug \
    --disable-autodetect \
    --enable-zlib \
    --disable-everything \
    --disable-avdevice \
    --disable-avfilter \
    --enable-network \
    --enable-protocol=file,http,tcp \
    --enable-demuxer=matroska,mov,mpegts \
    --enable-parser=h264,hevc,av1,vp9,aac,aac_latm,opus,flac,ac3,vorbis,mpegaudio,dca \
    --enable-bsf=null,h264_mp4toannexb,hevc_mp4toannexb,extract_extradata,vp9_superframe_split \
    --enable-decoder=h264,hevc,vp9 \
    --enable-decoder=aac,aac_latm,opus,flac,ac3,eac3,vorbis,mp2,mp3,dca,truehd,alac \
    --enable-decoder=pcm_s16le,pcm_s16be,pcm_s24le,pcm_s24be,pcm_s32le,pcm_f32le \
    --enable-decoder=ass,ssa,subrip,srt,webvtt,movtext,pgssub \
    --extra-ldflags="-Wl,-z,max-page-size=16384"

grep -q '^#define CONFIG_GPL 0' config.h || fail "This would not be an LGPL build."
grep -q '^#define CONFIG_VERSION3 0' config.h || fail "This would not be LGPL 2.1."
grep -q '^#define CONFIG_NONFREE 0' config.h || fail "This would not be free to share."

nice -n 10 "$make" -j"$jobs"
"$make" install

for name in avutil swresample swscale avcodec avformat; do
    file="$target/lib/lib$name.so"
    [ -f "$file" ] || fail "$name was not made."
    "$tools/llvm-readelf.exe" -h "$file" | grep -q AArch64 || fail "$name is not for arm64."
    "$tools/llvm-readelf.exe" -Wl "$file" | awk '$1 == "LOAD" && $NF != "0x4000" { bad = 1 } END { exit bad }' ||
        fail "$name is not aligned to 16 KB."
done
mkdir -p "$target/licenses"
cp COPYING.LGPLv2.1 "$target/licenses/FFmpeg.txt"

echo "FFmpeg $version is in $target"
echo "Next: build.ps1 -Film -Ffmpeg $target"
