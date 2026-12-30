#!/usr/bin/env bash
# Standalone native arm64 helper for decoding/remuxing user-owned WMA/ASF and
# MPEG-PS (mpeg1video + mp2) media. Not a replacement for the build-time
# FFmpeg/libvorbis encoder.
set -euo pipefail

version=8.1.4
archive="ffmpeg-$version.tar.xz"
digest=8155bdaf6640bfcec206d543a152832d1737a225eb64edf7d9e4f912f0f04bac

# This small synthetic fixture is embedded so the recipe can be rebuilt and
# tested with Apple developer/system tools alone, even without a Homebrew
# FFmpeg. No game audio is used. Reproduction (FFmpeg 7.1.5):
# ffmpeg -nostdin -v error -f lavfi -i sine=frequency=440:sample_rate=22050 \
#   -t 0.2 -ac 1 -c:a wmav2 -b:a 32k -flags +bitexact -fflags +bitexact \
#   -map_metadata -1 -f asf probe.asf
# gzip -n -9 -c probe.asf | base64
synthetic_fixture() {
    if [[ $(uname -s) == Darwin ]]; then
        base64 -D
    else
        base64 -d
    fi <<'BASE64' | gzip -dc
H4sIAAAAAAACAzNQ21Tal3ZecNlNhlUMSedyuhgZwIAFiBmZFt5Z3eO+8rxg3xOGAzwKwakZDNiB
DR+U0WB39d7GuYxQQxgMkr+DmQWxcmC+DA9EnAmklAeCGWoZGLYy74/XA9nzGGKPHlS/4KXLq3eB
xJ9BxNnAohPZ72zfjiRaBFXtMC/zh2/0ecEVfxka4mNctAPOHt7fn3hesHsT0G9bHinAXCsDxBwg
/4F5iUDXKoUxMCzgZ2DYySDAwAUWhcgx7gQKAZkOQRfbZA0vCC5ewrDgJLPHtxSoSY5o4oxgv4kz
hDNkMuQxpDDkM5QzFDMoMPgypAJ5mQyJQLYjQymYnQ9khzFYQMMjkdEMLSY28WAPa1jYMjI2AQMo
tgHkE6ArWyGBzrETGsw7GQ7/d2BgMJqzWONUEYiotz/96c9/+9OMdRX8jJXrzZ/9uZocZlvwfPPS
ufoPxQUNcs5PvfyPs//o/ZM7lK8L3bP5+p4xvEGe8SUQvwbimAZxoZsxrqkx/9V3tK01fCid/Lrx
0r28jf91WH//eXvTXf59153tx7Ye+Zv76fLXXfJB/9qvXOoS9tLw1Vio6SQ0RWEJFE7gZEBCTEkI
kPjADwIYmeA+8QL75BjIJzaZjZ7b7Up+1rD2MdiwH2Mw6mGbxZQU5zeYASMz3CcVSD6pmNreuvBI
zgehAIYP8jsYaxu6f03mZxjcPmGB+2Q52CdHIXHCcKm7/O3l1w/MC5gf2C1gfCjD7sqq4H1gMPuE
Fe6Tq4g4sfd2/P/++7FZ9pGuO0Vu/7e//aVug/jTI/Wl/RE/Pf/sUXikWqBbV9991y7+yf9z8xnf
NfAz7m0Q91/dUX81ofzRc0HdK/9KDz/7cVz89Zctbz5+3K9Rs9XBZP+SlkCH1V7BHA5TlhxwEJqU
wKgyg8FkGsOlCLZzTcud8ymMcoZRMApGwSgYBaNgFIwCOgMAkdjXbDwOAAA=
BASE64
}

# Synthetic MPEG-PS fixture (mpeg1video + mp2) for the Tomoyo After opening
# import path. No game media is used. Reproduction (FFmpeg 8.0.1):
# ffmpeg -nostdin -v error -y -f lavfi -i color=c=black:s=96x64:r=30:d=0.2 \
#   -f lavfi -i sine=frequency=440:sample_rate=44100:duration=0.2 \
#   -c:v mpeg1video -b:v 120k -g 15 -c:a mp2 -b:a 32k -ac 2 -ar 44100 \
#   -fflags +bitexact -flags +bitexact -map_metadata -1 -f mpeg probe.mpg
# gzip -n -9 -c probe.mpg | base64
mpegps_fixture() {
    if [[ $(uname -s) == Darwin ]]; then
        base64 -D
    else
        base64 -d
    fi <<'BASE64' | gzip -dc
H4sIAAAAAAACA2NgYNylyMDIwLhwVikDA+NuBh4gg0Xx/4MHzw4cUACKPGAMNmRgLmcUZGCOnwjk
b2ZjcBD9//+BAJC9g4GDwQFIMzDw//8BpBmFf9RqenRPWaqkFzSlY6dXkNJTCBdkEBM+SWZ8kiz4
JBkYwv//aABZLlRkAbIGQjFDKBYIxcAwnRhF14lQxChOjCIi3LSPrZn//ygYBaNgFIyCUTAgAFgR
HWD2UGRgzg/9/1eAxVhRhYGTgesDs2+YaGK5bOzxiC33dM2jxY6fzY66ujGn5trWtStflZ4/psjx
zroOyKm6t/Fo8ZxnubNlwrZHBV3ZlJod84SXWaVtu6XOaaPnQXMersnWKdv2XZbd9Xiy8YQ12jFp
2wxB9jgrge1Ztdi3Tfb79ZgJvMpu2VG3NvAruymarjwoqH8/O1n8knrlZ0VF1sfW5XlAU5/6l+cF
bV10PbnkZfH6whOlplmKpgt2tRs9zS6esHp2cdra0oW9M9X9smMe5q5U91M0nsDw/68QzJ71IHt2
3O41UXmVuzlpmqHzq4KX14yuJd0KFFLbdq3wxBuPaVvXTli+puBh77kN03IKHgl9P1iqM9Py7NpL
IQI7K5wEHjt92Jg8T+Cp4oWNKcsMrwl+LXqqbXlC4GIRUAMDmofkLK5HL+BPdlPUr9oomH8/Ozfj
oGpuFEciG8hDyYqsT4AeCto8GeyhxUIgD2nmJp4sNXoqcefBrnbjtOrPE+bMNE5rMV1Yu1rdj6N4
Uh6Sh4AR1ACyZ8XlxPbaz9ejiubkbDMq36vuOTeS0/qe84SLnOemFcu5N3ldW/W9Wu7g0ezQtcY5
N41unbo2ZavOJKmr2R5KHLEsSlsXfdijU2YQdeGFlZjVFM0zOtziEsliW6TYJs6bMvUcegxtA3lI
2S1oIScoajjyKy6p6kYFbV12Wd3yc3bUlSfW5kCfCF/zN3mpyBV0I9E0y/J9IchD2fkFq4EeArod
5CGvZEGQh1qMJ8WtlDZbG/MAw0N9Rpe9gB7avm/XVU0vWZGkOc+s+y5yrvV993VvktcxPwGQh7ZO
eW7c89CogWvrBBOeSUJT7z2dmRbz68KsS0APVZ7xK3hhpWc9R/sO0EOSPSpJIA8xiBkiJe2AYN/W
jojn6ZU37yZfM/hg0/Oh9Zwgi/ePqM+TSuY+b+wztPa7ezVo65KvtncD+6OSI+6aKhpPD716VZE7
qjMpZjNHbua2XFA2mKnmDsoTjQkJVVezIRnkAgOoWceyZrRZNwpGwSgYCvU/AElY+LoAEAAA
BASE64
}

sha256() {
    shasum -a 256 < "$1" | awk '{print $1}'
}

probe_runtime() {
    local ffmpeg=$1 scratch=$2
    mkdir "$scratch"
    synthetic_fixture > "$scratch/probe.asf"
    [[ $(sha256 "$scratch/probe.asf") == ad05d91c15135bf3f4fd1ff5c2ba8618314ea831c576432078fd02a8f2288379 ]]
    # Exercise exactly the one-frame checks used by runtime selection.
    "$ffmpeg" -nostdin -v error -xerror -threads 1 -i "$scratch/probe.asf" \
        -map 0:a:0 -vn -frames:a 1 -abort_on empty_output \
        -ac 2 -ar 48000 -c:a pcm_s16le -f wav pipe:1 > /dev/null
    "$ffmpeg" -nostdin -v error -xerror -threads 1 -i "$scratch/probe.asf" \
        -map 0:a:0 -vn -frames:a 1 -abort_on empty_output \
        -c:a copy -map_metadata -1 -f asf pipe:1 > /dev/null
    # Check full streaming decode and imported ASF round trip without ffprobe.
    "$ffmpeg" -nostdin -v error -i "$scratch/probe.asf" \
        -map 0:a:0 -vn -c:a copy -map_metadata -1 -f asf pipe:1 > "$scratch/extracted.asf"
    local name
    for name in probe extracted; do
        "$ffmpeg" -nostdin -v error -threads 1 -i "$scratch/$name.asf" \
            -map 0:a:0 -vn -ac 2 -ar 48000 -c:a pcm_s16le -f wav pipe:1 > "$scratch/$name.wav"
        [[ $(wc -c < "$scratch/$name.wav") -gt 1000 ]]
        [[ $(dd if="$scratch/$name.wav" bs=1 count=4 2>/dev/null) == RIFF ]]
        [[ $(dd if="$scratch/$name.wav" bs=1 skip=8 count=4 2>/dev/null) == WAVE ]]
        [[ $(dd if="$scratch/$name.wav" bs=1 skip=12 count=4 2>/dev/null) == 'fmt ' ]]
        # Format=PCM, channels=2, sample rate=48000, bits per sample=16.
        [[ $(od -An -tx1 -j 20 -N 8 "$scratch/$name.wav" | tr -d '[:space:]') == 0100020080bb0000 ]]
        [[ $(od -An -tx1 -j 34 -N 2 "$scratch/$name.wav" | tr -d '[:space:]') == 1000 ]]
    done
    cmp "$scratch/probe.wav" "$scratch/extracted.wav"

    # Synthetic MPEG-PS (mpeg1video + mp2): exercise the runtime candidate probe
    # and the Tomoyo After opening conversion to MJPEG frames and PCM WAV.
    mpegps_fixture > "$scratch/probe.mpg"
    [[ $(sha256 "$scratch/probe.mpg") == c724017412ac14e47d776d87eeca17540930376690bb40d3a2b5decf84fb5bcb ]]
    "$ffmpeg" -nostdin -v error -xerror -threads 1 -i "$scratch/probe.mpg" \
        -map 0:a:0 -vn -frames:a 1 -abort_on empty_output \
        -ac 2 -ar 48000 -c:a pcm_s16le -f wav pipe:1 > /dev/null
    "$ffmpeg" -nostdin -v error -xerror -threads 1 -y \
        -c:v mpeg1video -c:a mp2 -i "$scratch/probe.mpg" \
        -map 0:v:0 -vf fps=30 -c:v mjpeg -threads 2 -q:v 2 -f mjpeg "$scratch/opening.mjpg" \
        -map 0:a:0 -c:a pcm_s16le "$scratch/opening.wav"
    [[ $(dd if="$scratch/opening.mjpg" bs=1 count=2 2>/dev/null | od -An -tx1 | tr -d '[:space:]') == ffd8 ]]
    [[ $(tail -c 2 "$scratch/opening.mjpg" | od -An -tx1 | tr -d '[:space:]') == ffd9 ]]
    [[ $(od -An -v -tx1 "$scratch/opening.mjpg" | tr -d '[:space:]' | grep -o 'ffd9ffd8' | wc -l | tr -d ' ') -ge 1 ]]
    [[ $(dd if="$scratch/opening.wav" bs=1 count=4 2>/dev/null) == RIFF ]]
    [[ $(dd if="$scratch/opening.wav" bs=1 skip=8 count=4 2>/dev/null) == WAVE ]]
    # Format=PCM, channels=2, sample rate=44100, bits per sample=16.
    [[ $(od -An -tx1 -j 20 -N 8 "$scratch/opening.wav" | tr -d '[:space:]') == 0100020044ac0000 ]]
    [[ $(od -An -tx1 -j 34 -N 2 "$scratch/opening.wav" | tr -d '[:space:]') == 1000 ]]
}

die() {
    printf 'build-audio-helper: %s\n' "$*" >&2
    exit 1
}

# Sourcing exposes the pure fixture/probe routines for portable testing only.
[[ ${BASH_SOURCE[0]} == "$0" ]] || return 0

[[ $# == 1 ]] || die 'usage: build-audio-helper.sh OUTPUT_DIRECTORY'
# Restrict the actual build to Apple tools, not PATH-provided Homebrew
# compilers, libraries or pkg-config. xcrun uses the selected Xcode/CLT SDK.
export PATH=/usr/bin:/bin:/usr/sbin:/sbin
[[ $(uname -s) == Darwin && $(uname -m) == arm64 ]] || die 'requires native Apple Silicon macOS (not Rosetta)'
export LC_ALL=C
umask 022
jobs=${CLANNAD_BUILD_JOBS:-4}
[[ $jobs =~ ^[1-9][0-9]*$ ]] || die 'CLANNAD_BUILD_JOBS must be a positive integer'
deployment_target=11.0
export MACOSX_DEPLOYMENT_TARGET="$deployment_target"
sdk=$(xcrun --sdk macosx --show-sdk-path)
cc=$(xcrun --sdk macosx --find clang)
export SDKROOT="$sdk"
unset CFLAGS CPPFLAGS CXXFLAGS LDFLAGS CPATH C_INCLUDE_PATH CPLUS_INCLUDE_PATH LIBRARY_PATH \
    PKG_CONFIG_PATH PKG_CONFIG_LIBDIR PKG_CONFIG_SYSROOT_DIR ARCHFLAGS

out=$(mkdir -p -- "$1" && cd -- "$1" && pwd -P)
recipe_dir=$(cd -- "$(dirname -- "$0")" && pwd -P)
lock="$out/.build.lock"
mkdir -- "$lock" || die "output locked: $lock (remove only after confirming no build is running)"
work=
cleanup() {
    if [[ -n "$work" ]]; then
        rm -rf -- "$work"
    fi
    rmdir -- "$lock"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
work=$(mktemp -d "$out/.build.XXXXXX")

# Never follow cached-output symlinks or overwrite directories. A cached
# source archive is the only reusable build input; the helper is rebuilt.
for name in "$archive" ffmpeg COPYING.LGPLv2.1 source.name BUILD-INFO.txt; do
    [[ ! -L "$out/$name" && ( ! -e "$out/$name" || -f "$out/$name" ) ]] ||
        die "not a regular output file: $out/$name"
done
if [[ ! -f "$out/$archive" ]]; then
    if [[ -f "$recipe_dir/$archive" ]]; then
        cp "$recipe_dir/$archive" "$work/$archive"
    else
        curl -fsSL --retry 3 "https://ffmpeg.org/releases/$archive" -o "$work/$archive"
    fi
    [[ $(sha256 "$work/$archive") == "$digest" ]] || die 'source archive SHA-256 mismatch'
    mv "$work/$archive" "$out/$archive"
fi
[[ $(sha256 "$out/$archive") == "$digest" ]] || die 'cached source archive SHA-256 mismatch; replace the invalid cache manually'

tar -xJf "$out/$archive" -C "$work"
cd "$work/ffmpeg-$version"
./configure --disable-autodetect --disable-everything --disable-network \
    --disable-doc --disable-debug --disable-x86asm --disable-shared --enable-static \
    --disable-gpl --disable-nonfree --disable-version3 \
    --disable-programs --enable-ffmpeg \
    --arch=aarch64 --target-os=darwin --cc="$cc" --ld="$cc" --sysroot="$sdk" \
    --extra-cflags="-mmacosx-version-min=$deployment_target" \
    --extra-ldflags="-mmacosx-version-min=$deployment_target" \
    --enable-protocol=file,pipe,fd,subfile --enable-demuxer=asf,ogg,mpegps,mov \
    --enable-muxer=wav,asf,null,rawvideo,mjpeg \
    --enable-decoder=wmav2,wmv3,theora,pcm_s16le,mpeg1video,mpeg2video,mp2,h264 \
    --enable-encoder=pcm_s16le,rawvideo,mjpeg \
    --enable-parser=mpegaudio,mpegvideo,h264 \
    --enable-filter=aresample,aformat,anull,atrim,scale,format,fps,trim,null,tpad
make -j"$jobs" ffmpeg

# Only FFmpeg's own static libraries and Apple system dynamic libraries are
# expected. macOS does not support fully static libc links.
[[ $(lipo -archs ffmpeg) == arm64 ]] || die 'unexpected executable architecture'
otool -L ffmpeg > "$work/dependencies.txt"
awk 'NR>1 { if ($1 !~ /^\/usr\/lib\// && $1 !~ /^\/System\/Library\/Frameworks\//) exit 1 } END { if (NR<2) exit 1 }' \
    "$work/dependencies.txt" || die 'non-system dynamic dependency'
./ffmpeg -version > "$work/version.txt"
./ffmpeg -L > "$work/license.txt" 2>&1
grep -q 'GNU Lesser General Public' "$work/license.txt" &&
    grep -q 'version 2.1 of the License' "$work/license.txt" || die 'expected LGPL 2.1-or-later license'
probe_runtime "$PWD/ffmpeg" "$work/probe"

install -m 644 COPYING.LGPLv2.1 "$work/COPYING.LGPLv2.1"
install -m 755 ffmpeg "$work/ffmpeg"
printf '%s\n' "$archive" > "$work/source.name"
{
    printf 'source_archive=%s\nsource_sha256=%s\nhelper_sha256=%s\n' "$archive" "$digest" "$(sha256 "$work/ffmpeg")"
    printf 'deployment_target=%s\nruntime_probe=passed\n' "$deployment_target"
    printf '\nNative helper build (hash is before app signing):\n'
    printf 'SDK: %s\n' "$(xcrun --sdk macosx --show-sdk-version)"
    sw_vers
    "$cc" --version
    cat "$work/version.txt" "$work/license.txt" "$work/dependencies.txt"
    printf '\nSynthetic WMA2/ASF one-frame decode, stream copy, full decode and lossless round-trip PCM comparison passed.\n'
    printf 'Synthetic MPEG-PS/MP2 decode candidate probe and Tomoyo After opening conversion to MJPEG+PCM passed.\n'
} > "$work/BUILD-INFO.txt"
# All build and probe checks precede publication. Always require a successful
# script exit before consuming outputs. A failed invocation may leave an
# earlier complete build or a verified source archive available for retry.
mv "$work/COPYING.LGPLv2.1" "$out/COPYING.LGPLv2.1"
mv "$work/BUILD-INFO.txt" "$out/BUILD-INFO.txt"
mv "$work/ffmpeg" "$out/ffmpeg"
mv "$work/source.name" "$out/source.name"
printf 'Verified native arm64 LGPL helper and matching source: %s\n' "$out"
