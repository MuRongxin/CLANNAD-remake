# macOS WMA/ASF and MPEG-PS runtime helper

This optional standalone native arm64 FFmpeg executable handles playback
(decoding to stereo 48 kHz PCM WAV), stream-copy extraction of ASF/WMA2
audio, and opening import conversion from the player's own authorized media.
Alongside the main story's WMA/ASF/Theora openings and memories, it converts
the Tomoyo After opening `mov/op00.mpg` (MPEG-PS: mpeg1video + mp2) into
MJPEG frames and PCM WAV. It does not include or fetch any game audio or
video. It is not the full FFmpeg/libvorbis encoder needed for the separate
build-time media import.

On a native Apple Silicon Mac, with Xcode Command Line Tools installed, run:

```sh
bash packaging/macos/build-audio-helper.sh target/macos-audio-helper
```

The recipe uses the selected Apple SDK/Clang and system tools; it does not
install Homebrew packages or download a prebuilt FFmpeg binary. The first
build downloads the pinned official FFmpeg 8.1.4 source archive
(`ffmpeg-8.1.4.tar.xz`, SHA-256
`8155bdaf6640bfcec206d543a152832d1737a225eb64edf7d9e4f912f0f04bac`).
To build offline, first place that exact archive in the output directory or
next to the recipe. A cached archive is always checked; a corrupt cache
must be replaced manually. Only the verified source is reused; FFmpeg is
rebuilt. `CLANNAD_BUILD_JOBS` sets the build concurrency (default 4).
The recipe uses a private temporary subdirectory and an exclusive lock.
If a build is forcibly terminated and leaves a lock, verify no other build
is running before manually removing the stale lock. Always wait for a
successful invocation before using the output directory.

The recipe builds with LGPL 2.1-or-later components, FFmpeg libraries
statically linked into the **separate helper process**, and network
support, autodetected external libraries, GPL and nonfree options disabled.
Only the runtime components are enabled: ASF/Ogg/MPEG-PS demuxers;
WMA2/WMV3/Theora/PCM and MPEG-1/MPEG-2 video/MP2 decoders; PCM/rawvideo/MJPEG
encoders; WAV/ASF/null/rawvideo/MJPEG muxers; MPEG audio/video parsers; and
the resample/format/scale/fps filters. The MPEG/MJPEG components are LGPL;
the GPL, nonfree and version-3 options remain disabled.
It rejects non-arm64 executables and non-system Mach-O dynamic library
references. The minimum deployment target is 11.0; this target is not an
assertion of testing on Big Sur or all subsequent releases.

Verify that the following matching output files are present:

- `ffmpeg` — native arm64 helper;
- `COPYING.LGPLv2.1` — FFmpeg license;
- `source.name` — exact basename of the corresponding source archive;
- `ffmpeg-8.1.4.tar.xz` — verified complete upstream source archive;
- `BUILD-INFO.txt` — source/archive and helper hashes, SDK/compiler,
  build configuration, license and dependency output and self-test
  evidence. The helper hash describes the executable before app signing.

Keep the matching source archive, LGPL license, this build recipe
(`build-audio-helper.sh`) and build evidence with any redistributed
helper. The upstream source archive already contains the complete
upstream build system and license notices. These files concern the
standalone FFmpeg helper only; they do not grant redistribution rights
for any game content.

The self-test uses two embedded synthetic fixtures, not game media: a
0.2-second 440 Hz WMA2/ASF tone and a short MPEG-1 video plus 440 Hz MP2
MPEG-PS clip. It exercises the same one-frame streaming decode and
ASF stream-copy probes as the runtime, decodes the entire ASF fixture,
remuxes it to another ASF and compares both decoded WAV streams. It then
runs the runtime decode probe on the MPEG-PS fixture and the Tomoyo After
opening conversion (mpeg1video + mp2 to MJPEG frames and PCM WAV), checking
the JPEG frame boundaries and PCM WAV header. It does not require external
FFmpeg at test time. To test the same fixture and probe logic on Linux
without building a Mac executable (host FFmpeg must support WMA2, ASF,
MPEG-PS with mpeg1video/mp2, MJPEG and PCM):

```sh
scratch=$(mktemp -d)
bash -c 'source packaging/macos/build-audio-helper.sh; probe_runtime "$(command -v ffmpeg)" "$1/probe"' _ "$scratch"
status=$?
rm -r -- "$scratch"
test "$status" -eq 0
```

The portable test is not an Apple native build or Finder acceptance
test. On Apple Silicon, also perform the local app packaging checks
(Mach-O minimum macOS version, signatures, helper placement and source
archive integrity), verify the helper is selected from an unpacked app
without Homebrew on PATH, and perform any authorized audio playback/import
tests against locally supplied media. Do not publish game media or
a game application bundle without the appropriate permissions.
