#!/usr/bin/env bash
set -euo pipefail

source="${1:-}"
processor="${2:-arm64}"
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
target="${3:-$here/target/ffmpeg/$processor}"
ndk="${ANDROID_NDK_HOME:-D:/android-sdk/ndk/30.0.16248370}"
jobs="${JOBS:-$(nproc)}"
level=31

fail() {
    echo "$1" >&2
    exit 1
}

whole() {
    cygpath -m "$1" 2>/dev/null || echo "$1"
}

[ -n "$source" ] || fail "Usage: ffmpeg.sh <unpacked FFmpeg 9.1 source> [arm64 or x86_64] [where to put it]"
[ -f "$source/configure" ] || fail "This is not the FFmpeg source: $source"
version="$(tr -d '\r\n' <"$source/RELEASE" 2>/dev/null || true)"
case "$version" in
9.1 | 9.1.*) ;;
*) fail "Yoru needs FFmpeg 9.1, this source is '$version'." ;;
esac

case "$processor" in
arm64)
    triple=aarch64-linux-android
    machine=AArch64
    kind=(--arch=aarch64 --cpu=armv8-a)
    ;;
x86_64)
    triple=x86_64-linux-android
    machine=X86-64
    kind=(--arch=x86_64 --disable-x86asm)
    ;;
*) fail "Yoru runs on arm64 and x86_64, not on '$processor'." ;;
esac

mkdir -p "$target"
source="$(whole "$(cd "$source" && pwd)")"
target="$(whole "$(cd "$target" && pwd)")"
ndk="$(whole "$ndk")"
case "$source$target$ndk" in *" "*) fail "Use folders without spaces." ;; esac

tools="$ndk/toolchains/llvm/prebuilt/windows-x86_64/bin"
make="$ndk/prebuilt/windows-x86_64/bin/make.exe"
[ -x "$make" ] || fail "make is missing: $make"
[ -x "$tools/clang.exe" ] || fail "clang is missing: $tools/clang.exe"
command -v gcc >/dev/null || PATH="$PATH:/c/ProgramData/mingw64/mingw64/bin"
command -v gcc >/dev/null || fail "gcc for this PC is missing. FFmpeg builds small helpers with it."

build="$source-$processor"
rm -rf "$build"
cp -r "$source" "$build"
mkdir -p "$build/tmp"
patch -d "$build" -p1 --binary <"$here/ffmpeg-10-bit.patch"
cd "$build"
export TMPDIR="$build/tmp"
export TMP="$TMPDIR" TEMP="$TMPDIR"

clang="$tools/clang.exe --target=$triple$level"

./configure \
    --prefix="$target" \
    --target-os=android \
    "${kind[@]}" \
    --enable-cross-compile \
    --cc="$clang" \
    --cxx="$tools/clang++.exe --target=$triple$level" \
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
    --enable-jni \
    --enable-mediacodec \
    --disable-everything \
    --disable-avdevice \
    --disable-avfilter \
    --enable-network \
    --enable-protocol=file,http,tcp \
    --enable-demuxer=matroska,mov,mpegts \
    --enable-parser=h264,hevc,av1,vp9,aac,aac_latm,opus,flac,ac3,vorbis,mpegaudio,dca \
    --enable-bsf=null,h264_mp4toannexb,hevc_mp4toannexb,extract_extradata,vp9_superframe_split \
    --enable-decoder=h264,hevc,vp9 \
    --enable-decoder=h264_mediacodec,hevc_mediacodec,vp9_mediacodec,av1_mediacodec \
    --enable-decoder=aac,aac_latm,opus,flac,ac3,eac3,vorbis,mp2,mp3,dca,truehd,alac \
    --enable-decoder=pcm_s16le,pcm_s16be,pcm_s24le,pcm_s24be,pcm_s32le,pcm_f32le \
    --enable-decoder=ass,ssa,subrip,srt,webvtt,movtext,pgssub \
    --extra-ldflags="-Wl,-z,max-page-size=16384"

grep -q '^#define CONFIG_GPL 0' config.h || fail "This would not be an LGPL build."
grep -q '^#define CONFIG_VERSION3 0' config.h || fail "This would not be LGPL 2.1."
grep -q '^#define CONFIG_NONFREE 0' config.h || fail "This would not be free to share."

needed() {
    for name in $2; do
        grep -qx "#define CONFIG_${name}_$1 1" config.h config_components.h || fail "$name $1 was left out."
    done
}
needed PROTOCOL "FILE HTTP TCP"
needed DEMUXER "MATROSKA MOV MPEGTS"
needed PARSER "H264 HEVC AV1 VP9 AAC AAC_LATM OPUS FLAC AC3 VORBIS MPEGAUDIO DCA"
needed BSF "NULL H264_MP4TOANNEXB HEVC_MP4TOANNEXB EXTRACT_EXTRADATA VP9_SUPERFRAME_SPLIT"
needed DECODER "H264_MEDIACODEC HEVC_MEDIACODEC VP9_MEDIACODEC AV1_MEDIACODEC"
needed DECODER "H264 HEVC VP9 AAC AAC_LATM OPUS FLAC AC3 EAC3 VORBIS MP2 MP3 DCA TRUEHD ALAC"
needed DECODER "PCM_S16LE PCM_S16BE PCM_S24LE PCM_S24BE PCM_S32LE PCM_F32LE"
needed DECODER "ASS SSA SUBRIP SRT WEBVTT MOVTEXT PGSSUB"
grep -q '^#define CONFIG_ZLIB 1' config.h || fail "zlib was left out."

"$make" -j"$jobs"
"$make" install-libs
for name in swresample swscale avcodec avformat; do
    "$make" "install-lib$name-headers"
done
mkdir -p "$target/include/libavutil"
cp libavutil/*.h "$target/include/libavutil/"

for name in avutil swresample swscale avcodec avformat; do
    file="$target/lib/lib$name.so"
    [ -f "$file" ] || fail "$name was not made."
    "$tools/llvm-readelf.exe" -h "$file" | grep -q "$machine" || fail "$name is not for $processor."
    "$tools/llvm-readelf.exe" -Wl "$file" | awk '$1 == "LOAD" && $NF != "0x4000" { bad = 1 } END { exit bad }' ||
        fail "$name is not aligned to 16 KB."
done
mkdir -p "$target/licenses"
cp COPYING.LGPLv2.1 "$target/licenses/FFmpeg.txt"
cd "$here"
rm -rf "$build"

echo "FFmpeg $version for $processor is in $target"
echo "Next: build.ps1 -Film -For $processor"
