#!/usr/bin/env bash
set -eu
sdk=$1
out=$2
version=8.1.4
archive="ffmpeg-$version.tar.xz"
mkdir -p "$out"
cd "$out"
if [ ! -f "$archive" ]; then
    curl -fLsS --retry 3 "https://ffmpeg.org/releases/$archive" -o "$archive.tmp"
    mv "$archive.tmp" "$archive"
fi
echo "8155bdaf6640bfcec206d543a152832d1737a225eb64edf7d9e4f912f0f04bac  $archive" | shasum -a 256 -c
tar xf "$archive"
cd "ffmpeg-$version"
case "$sdk" in
    iphoneos) target=arm64-apple-ios15.0 ;;
    iphonesimulator) target=arm64-apple-ios15.0-simulator ;;
    *) exit 1 ;;
esac
./configure --target-os=darwin --arch=aarch64 --enable-cross-compile --enable-pic \
    --cc="$(xcrun --sdk "$sdk" -f clang)" --sysroot="$(xcrun --sdk "$sdk" --show-sdk-path)" \
    --extra-cflags="--target=$target" --extra-ldflags="--target=$target" \
    --disable-autodetect --disable-network --disable-doc --disable-debug --disable-everything \
    --disable-programs --disable-avdevice --disable-avfilter --disable-swresample \
    --enable-protocol=file,subfile --enable-demuxer=asf,ogg,mpegps,mpegvideo,mov \
    --enable-decoder=wmav2,wmv3,theora,mpeg1video,mpeg2video,mp2,h264 \
    --enable-encoder=mjpeg --enable-parser=mpegvideo,mpegaudio,h264 --prefix="$out/install"
make -j"$(sysctl -n hw.logicalcpu)" install >/dev/null
