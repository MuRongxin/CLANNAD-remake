#!/usr/bin/env bash
# Build a PIE executable for the APK's native-library directory (API 24+).
set -euo pipefail
out=$(mkdir -p "$1" && cd "$1" && pwd)
ndk=$(cd "$2" && pwd)
case "$(uname -s)" in
    MINGW*|MSYS*|CYGWIN*) host=windows-x86_64 ;;
    Darwin) host=darwin-x86_64 ;;
    *) host=linux-x86_64 ;;
esac
export PATH="$ndk/toolchains/llvm/prebuilt/$host/bin:$PATH"
recipe=$(sha256sum "$0" | cut -d' ' -f1)-$(sha256sum "$ndk/source.properties" | cut -d' ' -f1)
version=8.1.4
archive="ffmpeg-$version.tar.xz"
cd "$out"
if [[ ! -f $archive ]]; then
    curl --retry 3 -fsSL "https://ffmpeg.org/releases/$archive" -o "$archive.tmp"
    mv "$archive.tmp" "$archive"
fi
echo "8155bdaf6640bfcec206d543a152832d1737a225eb64edf7d9e4f912f0f04bac  $archive" | sha256sum -c --status
if [[ -f recipe && $(cat recipe) == "$recipe" && -f COPYING.LGPLv2.1 ]] && sha256sum -c --status helper.sha256 2>/dev/null; then exit 0; fi
build=$(mktemp -d "$out/build.XXXXXX")
trap 'rm -rf -- "$build"' EXIT
tar -xJf "$archive" -C "$build"
cd "$build/ffmpeg-$version"
./configure --target-os=android --arch=aarch64 --enable-cross-compile --enable-pic \
    --cc=aarch64-linux-android24-clang --ar=llvm-ar --nm=llvm-nm \
    --ranlib=llvm-ranlib --strip=llvm-strip --extra-ldflags=-Wl,-z,max-page-size=16384 \
    --disable-autodetect --disable-network --disable-doc --disable-debug --disable-everything \
    --disable-programs --enable-ffmpeg --disable-shared --enable-static \
    --enable-protocol=file,pipe,fd,subfile --enable-demuxer=asf,ogg,mpegps,mov --enable-muxer=wav,asf,null,rawvideo,mjpeg \
    --enable-decoder=wmav2,wmv3,theora,pcm_s16le,mpeg1video,mpeg2video,mp2,h264 --enable-encoder=pcm_s16le,rawvideo,mjpeg --enable-parser=mpegaudio,mpegvideo,h264 \
    --enable-filter=aresample,aformat,anull,atrim,scale,format,fps,trim,null,tpad
make -j"${CLANNAD_BUILD_JOBS:-4}" ffmpeg
cp ffmpeg "$out/libclannad_op_audio.so.tmp"
cp COPYING.LGPLv2.1 "$out/"
cd "$out"
mv libclannad_op_audio.so.tmp libclannad_op_audio.so
sha256sum libclannad_op_audio.so > helper.sha256
echo "$recipe" > recipe
