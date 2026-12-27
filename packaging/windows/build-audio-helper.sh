#!/usr/bin/env bash
# Build the portable OP00 audio reader on Linux/MinGW or in a native MSYS2 MINGW64 shell.
set -euo pipefail
outdir=${1:-target/windows-audio-helper}
mkdir -p "$outdir"
outdir=$(cd "$outdir" && pwd)
version=8.1.4
archive="ffmpeg-$version.tar.xz"
digest=8155bdaf6640bfcec206d543a152832d1737a225eb64edf7d9e4f912f0f04bac
recipe=$(sha256sum "$0" | cut -d' ' -f1)
repo_archive=$(cd "$(dirname "$0")" && pwd)/$archive
cd "$outdir"
if [[ ! -f $archive && -f $repo_archive ]]; then cp "$repo_archive" "$archive"; fi
if [[ ! -f $archive ]]; then
    curl -fsSL --retry 3 "https://ffmpeg.org/releases/$archive" -o "$archive.tmp"
    mv "$archive.tmp" "$archive"
fi
echo "$digest  $archive" | sha256sum --check --status
if [[ -f recipe.sha256 && $(cat recipe.sha256) == "$recipe" && -f source.name && -f COPYING.LGPLv2.1 ]] &&
   sha256sum --check --status ffmpeg.sha256 2>/dev/null; then
    exit 0
fi
build=$(mktemp -d "$outdir/build.XXXXXX")
trap 'rm -rf -- "$build"' EXIT
tar -xJf "$archive" -C "$build"
cd "$build/ffmpeg-$version"
cross=()
if [[ $(uname -s) == Linux ]]; then
    cross=(--enable-cross-compile --cross-prefix=x86_64-w64-mingw32-)
fi
./configure "${cross[@]}" --target-os=mingw32 --arch=x86_64 --disable-autodetect \
    --disable-everything --disable-network --disable-doc --disable-debug --disable-x86asm \
    --disable-programs --enable-ffmpeg --disable-shared --enable-static --extra-ldflags=-static \
    --enable-protocol=file,pipe,subfile --enable-demuxer=asf,ogg,mpegps,mov --enable-muxer=wav,asf,null,rawvideo,mjpeg \
    --enable-decoder=wmav2,wmv3,theora,pcm_s16le,mpeg1video,mpeg2video,mp2,h264 --enable-encoder=pcm_s16le,rawvideo,mjpeg \
    --enable-parser=mpegaudio,mpegvideo,h264 \
    --enable-filter=aresample,aformat,anull,atrim,scale,format,fps,trim,null,tpad
make -j"${CLANNAD_BUILD_JOBS:-4}" ffmpeg.exe
cp COPYING.LGPLv2.1 "$outdir/"
cp ffmpeg.exe "$outdir/ffmpeg.exe.tmp"
cd "$outdir"
mv ffmpeg.exe.tmp ffmpeg.exe
sha256sum ffmpeg.exe > ffmpeg.sha256
echo "$archive" > source.name
echo "$recipe" > recipe.sha256
